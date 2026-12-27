use std::fmt::Write;
use std::process::Command;
use std::sync::Arc;

use eframe::egui_wgpu::{RenderState, RendererOptions};
use eframe::wgpu;
use egui_kittest::wgpu::{create_render_state, default_wgpu_setup};
use flightscope::buffers::RouteBuffers;
use flightscope::route::Route;
use flightscope::scene::{Coloring, PIXEL_ERROR, SceneRenderer, SceneView};
use flightscope_core::{Flight, GapThreshold, JobControl, import};
use glam::Vec2;

const ROUNDS: u64 = 20;

/// Bytes in use on the device where wgpu can tell. Metal buffers only count towards the
/// footprint of the process, so nothing else may run in this one.
fn memory_in_use(state: &RenderState) -> Option<u64> {
    state
        .device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    if let Some(report) = state.device.generate_allocator_report() {
        return Some(report.total_allocated_bytes);
    }
    let id = std::process::id().to_string();
    let output = Command::new("/usr/bin/top")
        .args(["-l", "1", "-stats", "mem", "-pid", &id])
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let value = text.trim().lines().last()?.trim_end_matches(['+', '-']);
    let (digits, unit) = value.split_at_checked(value.len().checked_sub(1)?)?;
    let shift = match unit {
        "K" => 10,
        "M" => 20,
        "G" => 30,
        _ => return None,
    };
    digits.parse::<u64>().ok().map(|count| count << shift)
}

#[test]
#[ignore = "needs a GPU adapter"]
fn replacing_recordings_does_not_accumulate_memory() {
    let state = create_render_state(default_wgpu_setup(), RendererOptions::PREDICTABLE);
    let control = JobControl::default();
    let mut csv = "time_ms,east_m,north_m,altitude_m,speed_mps\n".to_owned();
    for index in 0..250_000 {
        let (north, east) = (f64::from(index) * 0.01).sin_cos();
        writeln!(csv, "{},{east},{north},5,1", index * 100).unwrap();
    }
    let flight = Flight::new(
        Arc::new(import(csv.as_bytes(), &control).unwrap()),
        GapThreshold::default(),
    );
    let mut renderer = SceneRenderer::new(&state.device);
    let mut replace = || {
        let (route, geometry) = Route::new(&flight, &control).unwrap();
        let buffers =
            RouteBuffers::upload(&state.device, &flight, &route, &geometry, &control).unwrap();
        let view = SceneView {
            camera: route.overview(Vec2::new(960.0, 640.0)),
            size: [960, 640],
            pixels_per_point: 1.0,
            played: 0,
            playhead: route.position(0),
            grid_step: 1.0,
            pixel_error: PIXEL_ERROR,
            selection: None,
            coloring: Coloring::Flown,
            scale: [0.0, 1.0],
        };
        renderer.invalidate();
        renderer.show(&state, &route, &buffers, &view);
        buffers.size()
    };
    let mut size = 0;
    for _ in 0..ROUNDS {
        size = replace();
    }
    let Some(before) = memory_in_use(&state) else {
        panic!("this platform does not report GPU memory, so nothing was checked");
    };
    for _ in 0..ROUNDS {
        replace();
    }
    let after = memory_in_use(&state).unwrap();
    assert!(
        after < before + size * ROUNDS / 4,
        "{before} became {after}"
    );
}
