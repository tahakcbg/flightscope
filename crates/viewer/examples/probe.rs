use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use eframe::egui::{self, vec2};
use flightscope::recording::{CameraMove, Preset, Source};
use flightscope::scene::Coloring;
use flightscope::{Action, FlightScope};
use flightscope_core::GapThreshold;

const STALL_MS: f64 = 250.0;
const FULL_SIZE: Step = Step::Size(1920.0, 1080.0);

#[derive(Parser)]
#[command(about = "Drive the real window for screenshots and timing")]
struct Cli {
    /// Where to place the window, to choose a display.
    #[arg(long, num_args = 2, value_names = ["X", "Y"], allow_negative_numbers = true)]
    at: Option<Vec<f32>>,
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
    /// Time between frames during playback while you drag an edge of the window.
    Drag {
        #[arg(long, default_value_t = 2000)]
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
    Scrub,
    ZoomTime,
    Gaps,
    Hover,
}

enum Step {
    Size(f32, f32),
    Open(Source),
    Loaded,
    Do(Action),
    Settle(usize),
    Shoot(PathBuf),
    Play(f64),
    Stop,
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
    pointer: Option<egui::Pos2>,
}

fn main() -> eframe::Result {
    let started = Instant::now();
    let cli = Cli::parse();
    let steps = script(cli.mode);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("FlightScope probe")
        .with_inner_size([1440.0, 900.0])
        .with_active(true);
    if let Some(&[x, y]) = cli.at.as_deref() {
        viewport = viewport.with_position([x, y]);
    }
    let options = eframe::NativeOptions {
        viewport,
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
                pointer: None,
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
            Step::Open(Source::File(file)),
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
                Step::Open(Source::File(file)),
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
                time("playback 1000x and zooming the plots", Motion::ZoomTime),
                time("playback 1000x and hovering", Motion::Hover),
                Step::Do(Action::Color(Coloring::Altitude)),
                Step::Settle(30),
                time("playback 1000x by altitude and orbit", Motion::Orbit),
                Step::Do(Action::Color(Coloring::Speed)),
                Step::Settle(30),
                time("playback 1000x by speed and orbit", Motion::Orbit),
                Step::Do(Action::Color(Coloring::Flown)),
                Step::Stop,
                time("scrubbing", Motion::Scrub),
                time("going from gap to gap", Motion::Gaps),
                Step::Play(1000.0),
                Step::Settle(30),
                time("playback 1000x and resizing", Motion::Resize),
                time("reindexing while resizing", Motion::ResizeAndReindex),
                Step::Close,
            ]
        }
        Mode::Drag { frames } => vec![
            Step::Open(Source::Demo),
            Step::Loaded,
            Step::Play(1.0),
            Step::Settle(30),
            Step::Time {
                name: "dragging by hand",
                frames,
                motion: Motion::Still,
            },
            Step::Close,
        ],
        Mode::Loading { file, repeats } => {
            let mut steps = vec![FULL_SIZE, Step::Settle(60)];
            for _ in 0..repeats {
                steps.extend([
                    Step::Open(Source::File(file.clone())),
                    Step::Loaded,
                    Step::Settle(10),
                ]);
            }
            steps.extend([Step::ReportLoads, Step::Close]);
            steps
        }
        Mode::Idle { seconds } => vec![
            Step::Open(Source::Sample),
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
        hold(120),
        Step::Open(Source::Demo),
        Step::Loaded,
        hold(90),
        Step::Play(50.0),
        hold(180),
        Step::Move {
            frames: 240,
            motion: Motion::Orbit,
        },
        Step::Stop,
        Step::Do(Action::Seek(170_000)),
        hold(150),
        Step::Do(Action::LastValid),
        hold(90),
        Step::Do(Action::FirstRecovered),
        hold(90),
        Step::Do(Action::Select(96_000, 131_000)),
        hold(120),
        Step::Do(Action::ZoomToSelection),
        hold(90),
        Step::Do(Action::ShowAll),
        Step::Do(Action::ClearSelection),
        Step::Do(Action::Color(Coloring::Altitude)),
        hold(120),
        Step::Do(Action::Color(Coloring::Flown)),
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
        Step::Open(Source::Demo),
        Step::Loaded,
        Step::Do(Action::Seek(118_000)),
        Step::Settle(8),
        shoot("demo"),
        Step::Do(Action::Seek(170_000)),
        Step::Settle(4),
        shoot("demo-gap"),
        Step::Do(Action::FirstRecovered),
        Step::Settle(4),
        shoot("demo-recovered"),
        Step::Do(Action::Select(96_000, 131_000)),
        Step::Do(Action::Seek(110_000)),
        Step::Settle(4),
        shoot("demo-interval"),
        Step::Do(Action::ClearSelection),
        Step::Do(Action::Frame(Preset::TopDown)),
        Step::Settle(4),
        shoot("demo-top-down"),
        Step::Do(Action::Frame(Preset::Overview)),
        Step::Do(Action::Color(Coloring::Speed)),
        Step::Settle(4),
        shoot("demo-speed"),
        Step::Do(Action::Color(Coloring::Flown)),
        Step::Do(Action::ToggleHelp),
        Step::Settle(8),
        shoot("shortcuts"),
        Step::Do(Action::ToggleHelp),
        Step::Open(Source::Sample),
        Step::Loaded,
        Step::Do(Action::Seek(42_000)),
        Step::Settle(8),
        shoot("sample"),
        Step::Do(Action::Seek(35_050)),
        Step::Do(Action::ZoomTimeAtCursor(20.0)),
        Step::Settle(4),
        shoot("sample-estimated"),
        Step::Open(Source::Demo),
        Step::Loaded,
        Step::Size(960.0, 640.0),
        Step::Do(Action::Seek(170_000)),
        Step::Settle(12),
        shoot("compact"),
        Step::Size(1920.0, 1000.0),
        Step::Settle(12),
        shoot("wide"),
        Step::Open(Source::File("does-not-exist.csv".into())),
        Step::Settle(8),
        shoot("error"),
    ];
    if let Some(sparse) = sparse {
        steps.extend([
            Step::Open(Source::File(sparse)),
            Step::Loaded,
            Step::Settle(12),
            shoot("sparse"),
        ]);
    }
    if let Some(large) = large {
        steps.extend([
            Step::Size(1440.0, 900.0),
            Step::Settle(8),
            Step::Open(Source::File(large)),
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
    steps.extend([Step::Settle(8), Step::Close]);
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
            Step::Open(source) => {
                self.opened = Instant::now();
                self.app.open(ctx, source);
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
            Step::Stop => {
                if self.playing.take().is_some() {
                    self.app.queue(Action::TogglePlayback);
                }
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
        let speed = self.playing.as_ref().map_or(0.0, |playing| {
            (cursor - playing.from_ms) as f64 / milliseconds(now - playing.since)
        });
        let stalls = self.intervals.iter().filter(|ms| **ms > STALL_MS).count();
        let size = ctx.content_rect().size() * ctx.pixels_per_point();
        println!(
            "{{\"op\":\"{name}\",\"surface\":[{},{}],\"speed\":{speed:.3},\"stalls\":{stalls},\"interval_ms\":{},\"cpu_ms\":{}}}",
            size.x,
            size.y,
            quantiles(&mut self.intervals),
            quantiles(&mut self.cpu),
        );
        if let Some(playing) = &self.playing
            && (speed / playing.speed - 1.0).abs() > 0.05
        {
            fail(&format!("{name} ran at {speed:.3}x"));
        }
        self.previous = None;
        self.intervals.clear();
        self.cpu.clear();
        self.pointer = None;
        self.app.queue(Action::ShowAll);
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
        let sweep = 1.0 - (count % 240).abs_diff(120) as f32 / 120.0;
        match motion {
            Motion::Scrub => {
                let bounds = self.app.session().and_then(|s| s.recording.log().bounds());
                let (start, end) = bounds.unwrap_or_default();
                let along = ((end - start) as f64 * f64::from(sweep)) as i64;
                self.app.queue(Action::Seek(start + along));
            }
            Motion::ZoomTime => {
                let factor = if is_first_half { 1.06 } else { 1.0 / 1.06 };
                self.app.queue(Action::ZoomTimeAtCursor(factor));
            }
            Motion::Gaps => self.app.queue(Action::NextGap),
            Motion::Hover => {
                let area = ctx.content_rect();
                let across = area.width() * 0.7 * sweep;
                let down = area.height() * if is_first_half { 0.35 } else { 0.7 };
                self.pointer = Some(area.min + vec2(40.0 + across, down));
            }
            _ => {}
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
        input
            .events
            .extend(self.pointer.map(egui::Event::PointerMoved));
    }

    fn on_exit(&mut self) {
        self.app.on_exit();
    }
}
