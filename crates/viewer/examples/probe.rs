use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use eframe::egui::{self, vec2};
use flightscope::recording::{CameraMove, Preset};
use flightscope::{Action, FlightScope};
use flightscope_core::GapThreshold;

const FULL_SIZE: Step = Step::Size(1920.0, 1080.0);

#[derive(Parser)]
#[command(about = "Drive the real window for screenshots and timing")]
struct Cli {
    #[command(subcommand)]
    mode: Mode,
}

#[derive(Subcommand)]
enum Mode {
    /// Save pictures of every state of the window.
    Screenshots {
        folder: PathBuf,
        #[arg(long)]
        large: Option<PathBuf>,
        #[arg(long)]
        sparse: Option<PathBuf>,
    },
    /// Time from the start of the program until a recording is on screen.
    Start { file: PathBuf },
    /// Time between frames during playback, camera moves, resizing and background work.
    Frames {
        file: PathBuf,
        #[arg(long, default_value_t = 600)]
        frames: usize,
    },
    /// Time from opening a file until it is on screen.
    Loading {
        file: PathBuf,
        #[arg(long, default_value_t = 10)]
        repeats: usize,
    },
    /// Frames and processor time while nothing happens.
    Idle {
        #[arg(long, default_value_t = 10)]
        seconds: u64,
    },
    /// Play, look around, seek and visit the gap at a pace that can be filmed.
    Tour,
}

#[derive(Clone, Copy, PartialEq)]
enum Motion {
    Still,
    Orbit,
    Pan,
    Zoom,
    Resize,
    Reindex,
    ResizeAndReindex,
}

enum Step {
    Size(f32, f32),
    Open(Option<PathBuf>),
    Loaded,
    Do(Action),
    Settle(usize),
    Shoot(PathBuf),
    Play(f64),
    Time {
        name: &'static str,
        frames: usize,
        motion: Motion,
    },
    Move {
        frames: usize,
        motion: Motion,
    },
    ReportLoads,
    Idle(Duration),
    Close,
}

struct Playing {
    speed: f64,
    from_ms: i64,
    since: Instant,
}

struct Probe {
    app: FlightScope,
    steps: VecDeque<Step>,
    started: Instant,
    opened: Instant,
    loads: Vec<f64>,
    previous: Option<Instant>,
    intervals: Vec<f64>,
    cpu: Vec<f64>,
    playing: Option<Playing>,
    waited: usize,
    drawn: Arc<AtomicUsize>,
}

fn main() -> eframe::Result {
    let started = Instant::now();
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
            Ok(Box::new(Probe {
                app: FlightScope::new(cc),
                steps: steps.into(),
                started,
                opened: started,
                loads: Vec::new(),
                previous: None,
                intervals: Vec::new(),
                cpu: Vec::new(),
                playing: None,
                waited: 0,
                drawn: Arc::default(),
            }))
        }),
    )
}

fn script(mode: Mode) -> Vec<Step> {
    match mode {
        Mode::Screenshots {
            folder,
            large,
            sparse,
        } => screenshots(&folder, large, sparse),
        Mode::Start { file } => vec![
            Step::Open(Some(file)),
            Step::Loaded,
            Step::ReportLoads,
            Step::Close,
        ],
        Mode::Frames { file, frames } => {
            let time = |name, motion| Step::Time {
                name,
                frames,
                motion,
            };
            vec![
                FULL_SIZE,
                Step::Open(Some(file)),
                Step::Loaded,
                Step::Settle(60),
                Step::Play(1.0),
                time("playback 1x", Motion::Still),
                Step::Play(1000.0),
                time("playback 1000x", Motion::Still),
                time("playback 1000x and orbit", Motion::Orbit),
                time("playback 1000x and pan", Motion::Pan),
                time("playback 1000x and zoom", Motion::Zoom),
                time("playback 1000x and reindexing", Motion::Reindex),
                Step::Settle(30),
                time("playback 1000x and resizing", Motion::Resize),
                time("reindexing while resizing", Motion::ResizeAndReindex),
                Step::Close,
            ]
        }
        Mode::Loading { file, repeats } => {
            let mut steps = vec![FULL_SIZE, Step::Settle(60)];
            for _ in 0..repeats {
                steps.extend([
                    Step::Open(Some(file.clone())),
                    Step::Loaded,
                    Step::Settle(10),
                ]);
            }
            steps.extend([Step::ReportLoads, Step::Close]);
            steps
        }
        Mode::Idle { seconds } => vec![
            Step::Open(None),
            Step::Loaded,
            Step::Settle(60),
            Step::Idle(Duration::from_secs(seconds)),
        ],
        Mode::Tour => tour(),
    }
}

fn tour() -> Vec<Step> {
    let hold = |frames| Step::Move {
        frames,
        motion: Motion::Still,
    };
    vec![
        Step::Open(None),
        Step::Loaded,
        hold(90),
        Step::Play(2.0),
        hold(240),
        Step::Move {
            frames: 240,
            motion: Motion::Orbit,
        },
        Step::Do(Action::TogglePlayback),
        Step::Do(Action::Seek(19_000)),
        hold(60),
        Step::Do(Action::LastValid),
        hold(90),
        Step::Do(Action::Seek(22_500)),
        hold(120),
        Step::Do(Action::FirstRecovered),
        hold(90),
        Step::Do(Action::ZoomTimeAtCursor(6.0)),
        hold(120),
        Step::Do(Action::ShowAll),
        Step::Do(Action::Frame(Preset::TopDown)),
        hold(120),
        Step::Close,
    ]
}

fn screenshots(
    folder: &std::path::Path,
    large: Option<PathBuf>,
    sparse: Option<PathBuf>,
) -> Vec<Step> {
    let shoot = |name: &str| Step::Shoot(folder.join(format!("{name}.png")));
    let mut steps = vec![
        Step::Size(1440.0, 900.0),
        Step::Settle(8),
        shoot("empty"),
        Step::Open(None),
        Step::Loaded,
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
        Step::Do(Action::Frame(Preset::Overview)),
        Step::Size(960.0, 640.0),
        Step::Settle(12),
        shoot("compact"),
        Step::Do(Action::Seek(22_500)),
        Step::Size(1920.0, 1000.0),
        Step::Settle(12),
        shoot("wide"),
        Step::Open(Some("does-not-exist.csv".into())),
        Step::Settle(8),
        shoot("error"),
    ];
    if let Some(sparse) = sparse {
        steps.extend([
            Step::Open(Some(sparse)),
            Step::Loaded,
            Step::Settle(12),
            shoot("sparse"),
        ]);
    }
    if let Some(large) = large {
        steps.extend([
            Step::Size(1440.0, 900.0),
            Step::Settle(8),
            Step::Open(Some(large)),
            shoot("loading"),
            Step::Loaded,
            Step::Settle(12),
            Step::Do(Action::Seek(40_000_000)),
            Step::Settle(4),
            shoot("million"),
            Step::Do(Action::ZoomTimeAtCursor(200.0)),
            Step::Settle(4),
            shoot("million-zoomed"),
        ]);
    }
    steps.push(Step::Close);
    steps
}

fn quantiles(samples: &mut [f64]) -> String {
    samples.sort_by(f64::total_cmp);
    let at = |share: f64| {
        let place = (samples.len() as f64 * share).ceil() as usize;
        samples[place.clamp(1, samples.len()) - 1]
    };
    format!(
        "{{\"n\":{},\"p50\":{:.3},\"p95\":{:.3},\"p99\":{:.3},\"max\":{:.3}}}",
        samples.len(),
        at(0.5),
        at(0.95),
        at(0.99),
        at(1.0)
    )
}

fn milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn fail(message: &str) -> ! {
    eprintln!("probe failed: {message}");
    std::process::exit(1)
}

/// Processor time of this process so far, in seconds.
fn processor_seconds() -> Option<f64> {
    let id = std::process::id().to_string();
    let output = Command::new("ps")
        .args(["-o", "time=", "-p", &id])
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    text.trim().split(':').try_fold(0.0, |total, part| {
        part.parse::<f64>().ok().map(|value| total * 60.0 + value)
    })
}

impl Probe {
    fn cursor(&self) -> i64 {
        self.app.session().map_or(0, |session| session.cursor_ms())
    }

    fn step(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some(step) = self.steps.pop_front() else {
            return;
        };
        match step {
            Step::Size(width, height) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(width, height)));
            }
            Step::Open(path) => {
                self.opened = Instant::now();
                match path {
                    Some(path) => self.app.open_path(ctx, path),
                    None => self.app.open_sample(ctx),
                }
            }
            Step::Loaded if self.app.is_busy() => self.steps.push_front(Step::Loaded),
            Step::Loaded => {
                let rows = self
                    .app
                    .session()
                    .map_or(0, |session| session.recording.log().len());
                if rows == 0 || self.app.notices().next().is_some() {
                    fail(self.app.notices().next().unwrap_or("nothing was loaded"));
                }
                self.loads.push(milliseconds(self.opened.elapsed()));
            }
            Step::Do(action) => self.app.queue(action),
            Step::Settle(frames) => {
                self.waited += 1;
                if self.app.is_busy() || self.waited < frames {
                    self.steps.push_front(Step::Settle(frames));
                } else {
                    self.waited = 0;
                }
            }
            Step::Shoot(path) => ctx.request_screenshot(move |shot| {
                let [width, height] = shot.resolution().map(|side| side as u32);
                let bytes: Vec<u8> = shot.pixels().iter().flat_map(|p| p.to_array()).collect();
                match image::save_buffer(&path, &bytes, width, height, image::ColorType::Rgba8) {
                    Ok(()) => println!("wrote {} ({width} x {height})", path.display()),
                    Err(error) => fail(&format!("{}: {error}", path.display())),
                }
            }),
            Step::Play(speed) => {
                if self.playing.is_none() {
                    self.app.queue(Action::TogglePlayback);
                }
                self.app.queue(Action::SetSpeed(speed));
                self.playing = Some(Playing {
                    speed,
                    from_ms: 0,
                    since: Instant::now(),
                });
            }
            Step::Move { frames, motion } => {
                self.animate(ctx, motion);
                if frames > 0 {
                    let frames = frames - 1;
                    self.steps.push_front(Step::Move { frames, motion });
                }
            }
            Step::Time {
                name,
                frames,
                motion,
            } => self.time(ctx, frame, name, frames, motion),
            Step::ReportLoads => println!(
                "{{\"op\":\"file on screen\",\"since_start_ms\":{:.1},\"load_ms\":{}}}",
                milliseconds(self.started.elapsed()),
                quantiles(&mut self.loads)
            ),
            Step::Idle(duration) => {
                self.watch_idling(duration);
                return;
            }
            Step::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
        ctx.request_repaint();
    }

    fn time(
        &mut self,
        ctx: &egui::Context,
        frame: &eframe::Frame,
        name: &'static str,
        frames: usize,
        motion: Motion,
    ) {
        let now = Instant::now();
        let cursor = self.cursor();
        if let Some(previous) = self.previous.replace(now) {
            self.intervals.push(milliseconds(now - previous));
            self.cpu.extend(
                frame
                    .info()
                    .cpu_usage
                    .map(|seconds| f64::from(seconds) * 1000.0),
            );
        } else if let Some(playing) = &mut self.playing {
            (playing.from_ms, playing.since) = (cursor, now);
        }
        self.animate(ctx, motion);
        if self.intervals.len() < frames {
            self.steps.push_front(Step::Time {
                name,
                frames,
                motion,
            });
            return;
        }
        let Some(playing) = &self.playing else {
            fail("nothing was playing");
        };
        let recorded = (cursor - playing.from_ms) as f64;
        let speed = recorded / milliseconds(now - playing.since);
        if (speed / playing.speed - 1.0).abs() > 0.05 {
            fail(&format!("{name} ran at {speed:.3}x"));
        }
        let size = ctx.content_rect().size() * ctx.pixels_per_point();
        println!(
            "{{\"op\":\"{name}\",\"surface\":[{},{}],\"speed\":{speed:.3},\"interval_ms\":{},\"cpu_ms\":{}}}",
            size.x,
            size.y,
            quantiles(&mut self.intervals),
            quantiles(&mut self.cpu),
        );
        self.previous = None;
        self.intervals.clear();
        self.cpu.clear();
        self.app.queue(Action::Frame(Preset::Overview));
    }

    fn animate(&mut self, ctx: &egui::Context, motion: Motion) {
        let count = self.intervals.len();
        let is_first_half = count % 240 < 120;
        let sign = if is_first_half { 1.0 } else { -1.0 };
        if matches!(motion, Motion::Reindex | Motion::ResizeAndReindex) {
            let threshold = GapThreshold::from_millis(500 + count as u64);
            self.app
                .queue(Action::SetThreshold(threshold.unwrap_or_default()));
        }
        if matches!(motion, Motion::Resize | Motion::ResizeAndReindex) {
            let side = 120.0 - (count % 240).abs_diff(120) as f32;
            let size = vec2(1200.0 + side * 3.0, 760.0 + side);
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
        }
        let change = match motion {
            Motion::Orbit => CameraMove::Orbit {
                yaw: 0.004,
                pitch: 0.0,
            },
            Motion::Pan => CameraMove::Pan(glam::Vec2::new(2.0 * sign, 0.0)),
            Motion::Zoom => CameraMove::Zoom(if is_first_half { 1.03 } else { 1.0 / 1.03 }),
            _ => return,
        };
        self.app.queue(Action::MoveCamera(change));
    }

    fn watch_idling(&self, duration: Duration) {
        let drawn = Arc::clone(&self.drawn);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(1));
            let (frames, seconds) = (drawn.load(Ordering::Relaxed), processor_seconds());
            std::thread::sleep(duration);
            let frames = drawn.load(Ordering::Relaxed) - frames;
            let used = processor_seconds()
                .zip(seconds)
                .map(|(end, start)| end - start);
            println!(
                "{{\"op\":\"idle\",\"seconds\":{},\"frames\":{frames},\"processor_seconds\":{}}}",
                duration.as_secs(),
                used.map_or("null".to_owned(), |used| format!("{used:.2}")),
            );
            std::process::exit(0);
        });
    }
}

impl eframe::App for Probe {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.drawn.fetch_add(1, Ordering::Relaxed);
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
