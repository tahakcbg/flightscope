use std::error::Error;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui_wgpu::{RenderState, RendererOptions};
use eframe::wgpu;
use egui_kittest::wgpu::{create_render_state, default_wgpu_setup};
use flightscope::recording::Recording;
use flightscope::route::Route;
use flightscope::scene::{SceneRenderer, SceneView};
use flightscope_core::{GapThreshold, JobControl};
use glam::Vec2;

const FRAMES: usize = 300;
const LOADS: usize = 10;
const WARMUP: usize = 30;
const SIZE: [u32; 2] = [1616, 640];

fn main() -> Result<(), Box<dyn Error>> {
    let path: PathBuf = std::env::args_os()
        .nth(1)
        .ok_or("usage: scene_cost <file.csv>")?
        .into();
    let mut loads = Vec::with_capacity(LOADS);
    let mut newest = None;
    for _ in 0..LOADS {
        drop(newest.take());
        let started = Instant::now();
        newest = Some(Recording::load(
            Some(&path),
            GapThreshold::default(),
            &JobControl::default(),
        )?);
        loads.push(started.elapsed());
    }
    let recording = newest.ok_or("no import ran")?;
    report("load recording", loads);
    let route = &recording.route;
    let state = create_render_state(default_wgpu_setup(), RendererOptions::PREDICTABLE);
    let info = state.adapter.get_info();
    println!("adapter         {} ({:?})", info.name, info.backend);
    println!("target          {} x {} px, 4 samples", SIZE[0], SIZE[1]);
    println!("route points    {}", route.points().len());

    let (device, queue) = (&state.device, &state.queue);
    let mut renderer = SceneRenderer::new(device);
    let started = Instant::now();
    renderer.upload(device, queue, route)?;
    queue.submit([]);
    device.poll(wgpu::PollType::wait_indefinitely())?;
    println!("route upload    {:?}", started.elapsed());
    renderer.prepare_targets(device, SIZE);

    for (name, zoom) in [("overview", 1.0), ("zoomed 40x", 40.0)] {
        measure(name, zoom, &state, &renderer, route)?;
    }
    Ok(())
}

fn measure(
    name: &str,
    zoom: f32,
    state: &RenderState,
    renderer: &SceneRenderer,
    route: &Route,
) -> Result<(), Box<dyn Error>> {
    let (device, queue) = (&state.device, &state.queue);
    let viewport = Vec2::new(SIZE[0] as f32, SIZE[1] as f32);
    let mut camera = route.overview(viewport);
    camera.zoom(zoom);
    let drawn = match route.coarsest_faithful(&camera, viewport) {
        Some(level) => route.details()[level].points.len(),
        None => route.points().len(),
    };
    println!("{name}: {drawn} points drawn");
    let mut frames = Vec::with_capacity(FRAMES);
    let mut picks = Vec::with_capacity(FRAMES);
    for frame in 0..WARMUP + FRAMES {
        camera.orbit(0.01, 0.0);
        let view = SceneView {
            camera,
            size: SIZE,
            pixels_per_point: 1.0,
            played: (frame * route.points().len() / FRAMES) as u32,
            grid_step: 20.0,
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        renderer.encode(queue, &mut encoder, route, &view);
        let started = Instant::now();
        queue.submit([encoder.finish()]);
        device.poll(wgpu::PollType::wait_indefinitely())?;
        let drawn = started.elapsed();

        let pointer = viewport * Vec2::new((frame as f32 * 0.137).fract(), 0.4);
        let started = Instant::now();
        std::hint::black_box(route.pick(&camera, viewport, pointer, 12.0));
        let picked = started.elapsed();
        if frame >= WARMUP {
            frames.push(drawn);
            picks.push(picked);
        }
    }
    report("submit to done", frames);
    report("pick", picks);
    Ok(())
}

fn report(name: &str, mut times: Vec<Duration>) {
    times.sort_unstable();
    let at = |share: f64| times[((times.len() - 1) as f64 * share).round() as usize];
    println!(
        "{name:<15} n={} p50 {:?}  p95 {:?}  max {:?}",
        times.len(),
        at(0.5),
        at(0.95),
        at(1.0)
    );
}
