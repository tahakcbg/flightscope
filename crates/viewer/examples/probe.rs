use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use eframe::egui::{self, vec2};
use flightscope::recording::{CameraMove, Preset};
use flightscope::{Action, FlightScope};

#[derive(Parser)]
#[command(about = "Drive the real window for screenshots and frame timing")]
struct Cli {
    #[command(subcommand)]
    mode: Mode,
}

#[derive(Subcommand)]
enum Mode {
    Screenshots {
        folder: PathBuf,
        #[arg(long)]
        large: Option<PathBuf>,
    },
    Playback {
        file: PathBuf,
        #[arg(long, default_value_t = 1200)]
        frames: usize,
        #[arg(long)]
        orbit: bool,
    },
    Loading {
        file: PathBuf,
        #[arg(long, default_value_t = 10)]
        repeats: usize,
    },
    Idle {
        #[arg(long, default_value_t = 10)]
        seconds: u64,
    },
}

enum Step {
    Size(f32, f32),
    Open(Option<PathBuf>),
    Do(Action),
    Settle(usize),
    Shoot(PathBuf),
    StartTiming { orbit: bool, playing: bool },
    CollectWhileBusy,
    Collect(usize),
    Report(&'static str),
    Rest(Duration),
    Close,
}

struct Probe {
    app: FlightScope,
    steps: VecDeque<Step>,
    orbit: bool,
    previous: Option<Instant>,
    intervals: Vec<f64>,
    cpu: Vec<f64>,
    settled: usize,
    frames: Arc<AtomicUsize>,
}

fn main() -> eframe::Result {
    let steps = script(Cli::parse().mode);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("FlightScope probe")
            .with_inner_size([1440.0, 900.0])
            .with_active(true),
        ..Default::default()
    };
    eframe::run_native(
        "FlightScope probe",
        options,
        Box::new(move |cc| {
            if let Some(state) = &cc.wgpu_render_state {
                let info = state.adapter.get_info();
                println!("adapter      {} ({:?})", info.name, info.backend);
            }
            Ok(Box::new(Probe {
                app: FlightScope::new(cc),
                steps: steps.into(),
                orbit: false,
                previous: None,
                intervals: Vec::new(),
                cpu: Vec::new(),
                settled: 0,
                frames: Arc::default(),
            }))
        }),
    )
}

fn script(mode: Mode) -> Vec<Step> {
    match mode {
        Mode::Screenshots { folder, large } => screenshots(&folder, large),
        Mode::Playback {
            file,
            frames,
            orbit,
        } => vec![
            Step::Size(1920.0, 1080.0),
            Step::Open(Some(file)),
            Step::Settle(30),
            Step::Do(Action::SetSpeed(1000.0)),
            Step::StartTiming {
                orbit,
                playing: true,
            },
            Step::Collect(frames),
            Step::Report("playback"),
            Step::Close,
        ],
        Mode::Loading { file, repeats } => {
            let mut steps = vec![Step::Size(1920.0, 1080.0), Step::Settle(30)];
            steps.push(Step::StartTiming {
                orbit: false,
                playing: false,
            });
            for _ in 0..repeats {
                steps.push(Step::Open(Some(file.clone())));
                steps.push(Step::CollectWhileBusy);
            }
            steps.push(Step::Report("loading"));
            steps.push(Step::Close);
            steps
        }
        Mode::Idle { seconds } => vec![
            Step::Open(None),
            Step::Settle(30),
            Step::Rest(Duration::from_secs(seconds)),
        ],
    }
}

fn screenshots(folder: &std::path::Path, large: Option<PathBuf>) -> Vec<Step> {
    let shoot = |name: &str| Step::Shoot(folder.join(format!("{name}.png")));
    let mut steps = vec![
        Step::Size(1440.0, 900.0),
        Step::Settle(8),
        shoot("empty"),
        Step::Open(None),
        Step::Settle(8),
        shoot("sample-start"),
        Step::Do(Action::Seek(22_500)),
        Step::Settle(4),
        shoot("sample-gap"),
        Step::Do(Action::FirstRecovered),
        Step::Settle(4),
        shoot("sample-recovered"),
        Step::Do(Action::Seek(35_050)),
        Step::Do(Action::ZoomTimeAtCursor(20.0)),
        Step::Settle(4),
        shoot("sample-estimated"),
        Step::Do(Action::ShowAll),
        Step::Do(Action::Select(18_000, 27_000)),
        Step::Do(Action::Frame(Preset::TopDown)),
        Step::Settle(4),
        shoot("sample-top-down"),
        Step::Do(Action::Frame(Preset::Overview)),
        Step::Do(Action::MoveCamera(CameraMove::Orbit {
            yaw: 0.9,
            pitch: -0.35,
        })),
        Step::Do(Action::MoveCamera(CameraMove::Zoom(1.8))),
        Step::Do(Action::ToggleHelp),
        Step::Settle(4),
        shoot("shortcuts"),
        Step::Do(Action::ToggleHelp),
        Step::Do(Action::ClearSelection),
        Step::Size(960.0, 640.0),
        Step::Settle(12),
        shoot("compact"),
        Step::Do(Action::Frame(Preset::Overview)),
        Step::Do(Action::Seek(22_500)),
        Step::Size(1920.0, 1000.0),
        Step::Settle(12),
        shoot("wide"),
        Step::Open(Some("does-not-exist.csv".into())),
        Step::Settle(8),
        shoot("error"),
    ];
    if let Some(large) = large {
        steps.extend([
            Step::Size(1440.0, 900.0),
            Step::Settle(8),
            Step::Open(Some(large)),
            shoot("loading"),
            Step::Settle(12),
            Step::Do(Action::Seek(40_000_000)),
            Step::Settle(4),
            shoot("million"),
        ]);
    }
    steps.push(Step::Close);
    steps
}

impl Probe {
    fn sample_frame(&mut self, frame: &eframe::Frame) {
        let now = Instant::now();
        if let Some(previous) = self.previous.replace(now) {
            self.intervals
                .push(now.duration_since(previous).as_secs_f64() * 1000.0);
        }
        if let Some(seconds) = frame.info().cpu_usage {
            self.cpu.push(f64::from(seconds) * 1000.0);
        }
    }

    fn step(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some(step) = self.steps.pop_front() else {
            return;
        };
        match step {
            Step::Size(width, height) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(width, height)));
            }
            Step::Open(None) => self.app.open_sample(ctx),
            Step::Open(Some(path)) => self.app.open_path(ctx, path),
            Step::Do(action) => self.app.queue(action),
            Step::Settle(frames) => {
                self.settled += 1;
                if self.app.is_busy() || self.settled < frames {
                    self.steps.push_front(Step::Settle(frames));
                } else {
                    self.settled = 0;
                }
            }
            Step::Shoot(path) => ctx.request_screenshot(move |shot| {
                let [width, height] = shot.resolution().map(|side| side as u32);
                let bytes: Vec<u8> = shot.pixels().iter().flat_map(|p| p.to_array()).collect();
                match image::save_buffer(&path, &bytes, width, height, image::ColorType::Rgba8) {
                    Ok(()) => println!("wrote {} ({width} x {height})", path.display()),
                    Err(error) => eprintln!("{}: {error}", path.display()),
                }
            }),
            Step::StartTiming { orbit, playing } => {
                self.orbit = orbit;
                self.previous = None;
                self.intervals.clear();
                self.cpu.clear();
                if playing {
                    self.app.queue(Action::TogglePlayback);
                }
            }
            Step::CollectWhileBusy => {
                self.sample_frame(frame);
                if self.app.is_busy() {
                    self.steps.push_front(Step::CollectWhileBusy);
                }
            }
            Step::Collect(remaining) => {
                self.sample_frame(frame);
                if self.orbit {
                    self.app.queue(Action::MoveCamera(CameraMove::Orbit {
                        yaw: 0.004,
                        pitch: 0.0,
                    }));
                }
                if remaining > 0 {
                    self.steps.push_front(Step::Collect(remaining - 1));
                }
            }
            Step::Report(name) => self.report(ctx, frame, name),
            Step::Rest(duration) => {
                let frames = Arc::clone(&self.frames);
                frames.store(0, Ordering::Relaxed);
                std::thread::spawn(move || {
                    std::thread::sleep(duration);
                    let drawn = frames.load(Ordering::Relaxed);
                    println!("idle         {drawn} frames in {duration:?}");
                    std::process::exit(0);
                });
                return;
            }
            Step::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
        ctx.request_repaint();
    }

    fn report(&mut self, ctx: &egui::Context, frame: &eframe::Frame, name: &str) {
        let scale = ctx.pixels_per_point();
        let size = ctx.content_rect().size() * scale;
        println!("surface      {} x {} px at {scale}x", size.x, size.y);
        if let Some(surface) = frame.wgpu_surface_config() {
            println!("surface cfg  {surface:?}");
        }
        for (label, samples) in [
            ("frame interval", &mut self.intervals),
            ("CPU per frame", &mut self.cpu),
        ] {
            if samples.is_empty() {
                continue;
            }
            samples.sort_by(f64::total_cmp);
            let at = |share: f64| samples[((samples.len() - 1) as f64 * share).round() as usize];
            println!(
                "{name} {label}: n={} p50 {:.2} ms  p95 {:.2} ms  max {:.2} ms",
                samples.len(),
                at(0.5),
                at(0.95),
                at(1.0)
            );
        }
    }
}

impl eframe::App for Probe {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.frames.fetch_add(1, Ordering::Relaxed);
        self.app.ui(ui, frame);
        let ctx = ui.ctx().clone();
        self.step(&ctx, frame);
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        input.events.retain(|event| {
            !matches!(
                event,
                egui::Event::PointerMoved(_)
                    | egui::Event::PointerButton { .. }
                    | egui::Event::MouseMoved(_)
                    | egui::Event::MouseWheel { .. }
            )
        });
    }

    fn on_exit(&mut self) {
        self.app.on_exit();
    }
}
