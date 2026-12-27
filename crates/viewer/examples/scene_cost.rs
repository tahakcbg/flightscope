use std::error::Error;
use std::hint::black_box;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use clap::Parser;
use eframe::egui_wgpu::{RenderState, RendererOptions};
use eframe::wgpu;
use egui_kittest::wgpu::{create_render_state, default_wgpu_setup};
use flightscope::buffers::RouteBuffers;
use flightscope::camera::Camera;
use flightscope::recording::{Recording, Source};
use flightscope::route::{Layer, Route};
use flightscope::scene::{Coloring, PIXEL_ERROR, Place, SceneRenderer, SceneView};
use flightscope_core::log::HEADER;
use flightscope_core::{ExportError, GapThreshold, ImportError, JobControl, export_interval};
use glam::{Vec2, Vec3};

const FRAMES: usize = 200;
const WARMUP: usize = 30;
const PICKS: usize = 500;
const SIZE: [u32; 2] = [1616, 640];
const REACH: f32 = 12.0;

#[derive(Parser)]
#[command(about = "Measure the 3D view off screen, one JSON object per line")]
struct Cli {
    file: PathBuf,
    #[arg(long, default_value_t = 10)]
    repeats: usize,
}

type Failure = Box<dyn Error + Send + Sync>;
type Outcome<T = bool> = Result<T, Failure>;

struct Report {
    data: String,
}

impl Report {
    fn times(&self, op: &str, mut micros: Vec<f64>) {
        if micros.is_empty() {
            return;
        }
        micros.sort_by(f64::total_cmp);
        let at = |share: f64| micros[((micros.len() - 1) as f64 * share).round() as usize];
        println!(
            r#"{{"data":"{}","op":"{op}","n":{},"min_us":{:.4},"p50_us":{:.4},"p95_us":{:.4},"p99_us":{:.4},"max_us":{:.4}}}"#,
            self.data,
            micros.len(),
            at(0.0),
            at(0.5),
            at(0.95),
            at(0.99),
            at(1.0)
        );
    }
}

fn repeat<T>(count: usize, mut work: impl FnMut(usize) -> T) -> Vec<f64> {
    (0..count)
        .map(|round| {
            let started = Instant::now();
            let made = black_box(work(round));
            let elapsed = started.elapsed();
            drop(made);
            elapsed.as_secs_f64() * 1e6
        })
        .collect()
}

fn try_repeat<T, E>(count: usize, work: impl Fn() -> Result<T, E>) -> Result<Vec<f64>, E> {
    let mut failure = None;
    let micros = repeat(count, |_| work().map_err(|error| failure = Some(error)));
    failure.map_or(Ok(micros), Err)
}

/// Times from cancelling a job at different moments until its thread has stopped. Jobs that end
/// before they are cancelled are left out. The work returns whether it was cancelled.
fn stops(typical_us: f64, work: impl Fn(&JobControl) -> Outcome + Sync) -> Outcome<Vec<f64>> {
    const MOMENTS: u32 = 40;
    let mut micros = Vec::new();
    for moment in 0..MOMENTS {
        let control = JobControl::default();
        let share = f64::from(moment) / f64::from(MOMENTS);
        let (cancelled, ended) = std::thread::scope(|scope| {
            let worker = scope.spawn(|| (work(&control), Instant::now()));
            std::thread::sleep(Duration::from_secs_f64(typical_us * share / 1e6));
            let cancelled = Instant::now();
            control.cancel();
            (cancelled, worker.join())
        });
        let (was_cancelled, stopped) = ended.map_err(|_| "a cancelled job crashed")?;
        if was_cancelled? {
            micros.push((stopped - cancelled).as_secs_f64() * 1e6);
        }
    }
    Ok(micros)
}

fn median(micros: &[f64]) -> f64 {
    let mut sorted = micros.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[sorted.len() / 2]
}

fn main() -> Outcome<()> {
    let cli = Cli::parse();
    let report = Report {
        data: cli
            .file
            .file_stem()
            .ok_or("not a file")?
            .to_string_lossy()
            .into_owned(),
    };
    let state = create_render_state(default_wgpu_setup(), RendererOptions::PREDICTABLE);
    let info = state.adapter.get_info();
    println!(
        r#"{{"data":"{}","op":"setup","adapter":"{}","backend":"{:?}","target":{SIZE:?},"samples_per_pixel":4}}"#,
        report.data, info.name, info.backend
    );

    let control = JobControl::default();
    let threshold = GapThreshold::default();
    let load = |gpu| Recording::load(Source::File(cli.file.clone()), threshold, gpu, &control);
    let recording = load(Some(&state.device))?;
    report.times("load_without_gpu", try_repeat(cli.repeats, || load(None))?);
    let wait = || state.device.poll(wgpu::PollType::wait_indefinitely());
    let loads = try_repeat(cli.repeats, || {
        let loaded = load(Some(&state.device))?;
        wait()?;
        Ok::<_, Failure>(loaded)
    })?;
    let stopped = stops(median(&loads), |control| {
        match Recording::load(
            Source::File(cli.file.clone()),
            threshold,
            Some(&state.device),
            control,
        ) {
            Err(ImportError::Cancelled) => Ok(true),
            result => Ok(result.map(|_| false)?),
        }
    });
    report.times("load", loads);
    report.times("cancel_load", stopped?);
    let route = &recording.route;
    let flight = &recording.flight;
    report.times(
        "route",
        try_repeat(cli.repeats, || Route::new(flight, &control))?,
    );
    let changed = GapThreshold::from_millis(700).ok_or("a zero threshold")?;
    let changes = try_repeat(cli.repeats, || {
        let changed = recording.with_threshold(changed, Some(&state.device), &control)?;
        wait()?;
        Ok::<_, Failure>(changed)
    })?;
    let stopped = stops(median(&changes), |control| {
        let changed = recording.with_threshold(changed, Some(&state.device), control);
        Ok(changed.is_err())
    });
    report.times("threshold_change", changes);
    report.times("cancel_threshold_change", stopped?);
    if let Some(bounds) = recording.log().bounds() {
        let folder = tempfile::tempdir()?;
        let target = folder.path().join("export.csv");
        let export = |control: &JobControl| export_interval(flight.log(), bounds, &target, control);
        let exports = try_repeat(cli.repeats.min(5), || export(&control))?;
        let stopped = stops(median(&exports), |control| match export(control) {
            Err(ExportError::Cancelled) => Ok(true),
            result => Ok(result.map(|_| false)?),
        });
        report.times("cancel_export", stopped?);
        report.times("export", exports);
    }
    let (_, geometry) = Route::new(flight, &control)?;
    report.times(
        "gpu_upload",
        try_repeat(cli.repeats, || {
            let buffers = RouteBuffers::upload(&state.device, flight, route, &geometry, &control)
                .map_err(|error| format!("{error:?}"))?;
            wait()?;
            Ok::<_, Failure>(buffers)
        })?,
    );

    let viewport = Vec2::new(SIZE[0] as f32, SIZE[1] as f32);
    report.times(
        "frame_camera",
        repeat(1000, |_| route.overview(black_box(viewport))),
    );
    let mut camera = route.overview(viewport);
    for (name, zoom) in [("overview", 1.0), ("zoom40", 40.0)] {
        let mut camera = route.overview(viewport);
        camera.zoom(zoom);
        let picks = repeat(PICKS, |round| {
            camera.orbit(0.01, 0.0);
            let across = (round as f32 * 0.137).fract();
            let lens = camera.lens(viewport);
            route.pick(&lens, viewport * Vec2::new(across, 0.4), REACH, PIXEL_ERROR)
        });
        report.times(&format!("pick_{name}"), picks);
    }
    let selections = repeat(PICKS, |_| {
        camera.orbit(0.01, 0.0);
        route.visible(Layer::Line, &camera.lens(viewport), 8.0, PIXEL_ERROR)
    });
    report.times("lod_select", selections);

    let Some(Ok(buffers)) = &recording.buffers else {
        return Err("the route could not be uploaded".into());
    };
    let levels = |levels: &[flightscope::buffers::Vertices]| {
        levels.iter().map(|level| level.len()).collect::<Vec<_>>()
    };
    println!(
        r#"{{"data":"{}","op":"sizes","samples":{},"gaps":{},"route_gpu_bytes":{},"line_levels":{:?},"mark_levels":{:?}}}"#,
        report.data,
        route.len(),
        flight.gap_count(),
        buffers.size(),
        levels(&buffers.lines),
        levels(&buffers.marks)
    );

    let overview = route.overview(viewport);
    let mut near = overview;
    near.zoom(40.0);
    let bench = Bench {
        report: &report,
        state: &state,
        recording: &recording,
        buffers,
        selection: None,
        coloring: Coloring::Flown,
        scale: [0.0, 1.0],
    };
    let orbit = |camera: &mut Camera, _: usize| camera.orbit(0.01, 0.0);
    let pan = |camera: &mut Camera, frame: usize| {
        let step = if frame % 100 < 50 { 6.0 } else { -6.0 };
        camera.pan(Vec2::new(step, step), viewport);
    };
    let zoom = |camera: &mut Camera, frame: usize| {
        camera.zoom(if frame % 100 < 50 { 1.08 } else { 1.0 / 1.08 });
    };
    bench.frames("gpu_overview", overview, PIXEL_ERROR, orbit)?;
    bench.frames("gpu_zoom40", near, PIXEL_ERROR, orbit)?;
    bench.frames("gpu_pan40", near, PIXEL_ERROR, pan)?;
    bench.frames("gpu_zooming", overview, PIXEL_ERROR, zoom)?;
    bench.frames("gpu_every_sample", overview, 0.0, orbit)?;
    if route.len() > 2 {
        let place = |played: usize| -> Place { (played as u32, route.position(played)) };
        let third = route.len() / 3;
        let selected = Bench {
            selection: Some([place(third), place(2 * third)]),
            ..bench
        };
        selected.styled_frames("interval", overview, orbit)?;
        for (name, coloring) in [("altitude", Coloring::Altitude), ("speed", Coloring::Speed)] {
            let scale = recording.scale(coloring).map(|value| value as f32);
            let colored = Bench {
                coloring,
                scale,
                ..bench
            };
            colored.styled_frames(name, overview, orbit)?;
        }
    }
    let header = tempfile::NamedTempFile::new()?;
    std::fs::write(&header, HEADER.join(","))?;
    let empty = Recording::load(
        Source::File(header.path().to_owned()),
        threshold,
        Some(&state.device),
        &control,
    )?;
    let Some(Ok(buffers)) = &empty.buffers else {
        return Err("the empty route could not be uploaded".into());
    };
    let floor = Bench {
        recording: &empty,
        buffers,
        ..bench
    };
    floor.frames("gpu_floor", empty.route.overview(viewport), 0.0, orbit)?;
    Ok(())
}

#[derive(Clone, Copy)]
struct Bench<'a> {
    report: &'a Report,
    state: &'a RenderState,
    recording: &'a Recording,
    buffers: &'a RouteBuffers,
    selection: Option<[Place; 2]>,
    coloring: Coloring,
    scale: [f32; 2],
}

impl Bench<'_> {
    /// Times the first frame, which uploads what the style needs, apart from the ones after it.
    fn styled_frames(
        &self,
        name: &str,
        camera: Camera,
        change: impl Fn(&mut Camera, usize),
    ) -> Outcome<()> {
        let route = &self.recording.route;
        let view = self.view(camera, 0, PIXEL_ERROR);
        let device = &self.state.device;
        let prepared = try_repeat(1, || {
            self.buffers
                .prepare(device, &self.recording.flight, route, &view);
            device.poll(wgpu::PollType::wait_indefinitely())
        })?;
        self.report.times(&format!("prepare_{name}"), prepared);
        self.frames(&format!("gpu_{name}"), camera, PIXEL_ERROR, change)
    }

    fn view(&self, camera: Camera, played: usize, pixel_error: f32) -> SceneView {
        let route = &self.recording.route;
        SceneView {
            camera,
            size: SIZE,
            pixels_per_point: 1.0,
            played: played as u32,
            playhead: if route.is_empty() {
                Vec3::ZERO
            } else {
                route.position(played)
            },
            grid_step: 20.0,
            pixel_error,
            selection: self.selection,
            coloring: self.coloring,
            scale: self.scale,
        }
    }

    /// Times from submitting a frame until the GPU has finished it, and encoding separately.
    fn frames(
        &self,
        name: &str,
        mut camera: Camera,
        pixel_error: f32,
        change: impl Fn(&mut Camera, usize),
    ) -> Outcome<()> {
        let route = &self.recording.route;
        let last = route.len().saturating_sub(1);
        let mut renderer = SceneRenderer::new(&self.state.device);
        renderer.prepare_targets(&self.state.device, SIZE);
        let (mut encoded, mut finished) = (Vec::new(), Vec::new());
        for frame in 0..WARMUP + FRAMES {
            change(&mut camera, frame);
            let measured = frame.saturating_sub(WARMUP);
            let played = last * measured / (FRAMES - 1);
            let view = self.view(camera, played, pixel_error);
            let (device, queue) = (&self.state.device, &self.state.queue);
            let started = Instant::now();
            let mut encoder = device.create_command_encoder(&Default::default());
            renderer.encode(queue, &mut encoder, route, self.buffers, &view);
            let commands = encoder.finish();
            let encode = started.elapsed();
            let started = Instant::now();
            queue.submit([commands]);
            device.poll(wgpu::PollType::wait_indefinitely())?;
            if frame >= WARMUP {
                encoded.push(encode.as_secs_f64() * 1e6);
                finished.push(started.elapsed().as_secs_f64() * 1e6);
            }
        }
        self.report.times(&format!("{name}_encode"), encoded);
        self.report.times(name, finished);
        Ok(())
    }
}
