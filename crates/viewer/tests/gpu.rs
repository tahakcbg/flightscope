use std::fmt::Write;
use std::sync::Arc;

use eframe::egui_wgpu::{RenderState, RendererOptions};
use eframe::wgpu;
use egui_kittest::wgpu::{create_render_state, default_wgpu_setup};
use flightscope::recording::Recording;
use flightscope::route::Route;
use flightscope::scene::{SceneRenderer, SceneView};
use flightscope_core::{Flight, GapThreshold, JobControl, import};
use glam::{Vec2, Vec3};

const SIZE: [u32; 2] = [960, 640];

struct Image {
    pixels: Vec<u8>,
}

impl Image {
    fn at(&self, position: Vec2) -> [u8; 3] {
        let (x, y) = (position.x as usize, position.y as usize);
        let offset = (y * SIZE[0] as usize + x) * 4;
        [
            self.pixels[offset],
            self.pixels[offset + 1],
            self.pixels[offset + 2],
        ]
    }

    fn any_near(&self, position: Vec2, matches: fn([u8; 3]) -> bool) -> bool {
        (-2..=2).any(|dx| {
            (-2..=2).any(|dy| matches(self.at(position + Vec2::new(dx as f32, dy as f32))))
        })
    }

    fn count(&self, matches: fn([u8; 3]) -> bool) -> usize {
        self.pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| matches([pixel[0], pixel[1], pixel[2]]))
            .count()
    }
}

fn is_route([red, green, blue]: [u8; 3]) -> bool {
    blue > 80 && green > 70 && red < 100 && blue - red > 40
}

fn is_flown([red, green, blue]: [u8; 3]) -> bool {
    is_route([red, green, blue]) && blue > 170
}

fn is_gap_mark([red, green, blue]: [u8; 3]) -> bool {
    red > 180 && green > 110 && blue < 110
}

fn state() -> RenderState {
    create_render_state(default_wgpu_setup(), RendererOptions::PREDICTABLE)
}

fn sample() -> Recording {
    Recording::load(None, GapThreshold::default(), &JobControl::default()).unwrap()
}

fn viewport() -> Vec2 {
    Vec2::new(SIZE[0] as f32, SIZE[1] as f32)
}

fn view(route: &Route, played: u32) -> SceneView {
    SceneView {
        camera: route.top_down(viewport()),
        size: SIZE,
        pixels_per_point: 1.0,
        played,
        grid_step: 20.0,
    }
}

fn draw(
    state: &RenderState,
    renderer: &mut SceneRenderer,
    route: &Route,
    view: &SceneView,
) -> Image {
    renderer.upload(&state.device, &state.queue, route).unwrap();
    renderer.show(state, route, view);
    read(state, renderer.target().unwrap())
}

fn read(state: &RenderState, texture: &wgpu::Texture) -> Image {
    let bytes_per_row = SIZE[0] * 4;
    let buffer = state.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(bytes_per_row * SIZE[1]),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = state.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: None,
            },
        },
        texture.size(),
    );
    state.queue.submit([encoder.finish()]);
    buffer.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
    state
        .device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    Image {
        pixels: buffer.get_mapped_range(..).unwrap().to_vec(),
    }
}

fn pixel(view: &SceneView, [x, y, z, _]: [f32; 4]) -> Vec2 {
    view.camera
        .project(Vec3::new(x, y, z), viewport())
        .unwrap()
        .position
}

#[test]
#[ignore = "needs a GPU adapter"]
fn the_route_is_drawn_everywhere_except_across_the_gap() {
    let state = state();
    let recording = sample();
    let route = &recording.route;
    let view = view(route, 300);
    let image = draw(&state, &mut SceneRenderer::new(&state.device), route, &view);
    let points = route.points();

    for index in (0..points.len()).filter(|index| !(195..=206).contains(index)) {
        assert!(
            image.any_near(pixel(&view, points[index]), is_route),
            "sample {index}"
        );
    }
    let last = pixel(&view, points[200]);
    let recovered = pixel(&view, points[201]);
    for step in 15..=85 {
        let chord = last.lerp(recovered, step as f32 / 100.0);
        assert!(
            !image.any_near(chord, is_route),
            "a line crosses the gap at {step}%"
        );
    }
    let center = pixel(&view, [0.0, 0.0, 0.0, 0.0]);
    let radius = |point: Vec2| (point - center).length();
    let (from, to) = ((last - center).to_angle(), (recovered - center).to_angle());
    for step in 15..=85 {
        let share = step as f32 / 100.0;
        let angle = from + (to - from) * share;
        let reach = radius(last) + (radius(recovered) - radius(last)) * share;
        for offset in -12..=12 {
            let position = center + Vec2::from_angle(angle) * (reach + offset as f32 * 2.0);
            assert!(
                !is_route(image.at(position)),
                "an arc crosses the gap at {step}%"
            );
        }
    }
    assert!(image.any_near(last + Vec2::new(5.0, 0.0), is_gap_mark));
    assert!(image.count(is_gap_mark) > 40);
}

#[test]
#[ignore = "needs a GPU adapter"]
fn the_flown_part_is_brighter() {
    let state = state();
    let recording = sample();
    let route = &recording.route;
    let view = view(route, 100);
    let image = draw(&state, &mut SceneRenderer::new(&state.device), route, &view);
    let points = route.points();
    assert!(image.any_near(pixel(&view, points[50]), is_flown));
    assert!(!image.any_near(pixel(&view, points[150]), is_flown));

    let untouched = SceneView { played: 0, ..view };
    let image = draw(
        &state,
        &mut SceneRenderer::new(&state.device),
        route,
        &untouched,
    );
    assert_eq!(image.count(is_flown), 0);
}

#[test]
#[ignore = "needs a GPU adapter"]
fn the_ground_shadow_is_not_mistaken_for_the_route() {
    let state = state();
    let recording = sample();
    let route = &recording.route;
    let view = SceneView {
        camera: route.overview(viewport()),
        ..view(route, 300)
    };
    let image = draw(&state, &mut SceneRenderer::new(&state.device), route, &view);
    let floor = route.local(route.floor().min).z;
    let on_screen: Vec<Vec2> = route
        .points()
        .iter()
        .map(|&point| pixel(&view, point))
        .collect();
    let mut checked = 0;
    for &[x, y, _, _] in route.points() {
        let shadow = pixel(&view, [x, y, floor, 0.0]);
        if on_screen.iter().all(|point| point.distance(shadow) > 12.0) {
            assert!(!image.any_near(shadow, is_route), "{shadow}");
            checked += 1;
        }
    }
    assert!(checked > 300, "{checked}");
}

fn small_route(rows: &str) -> Route {
    let csv = format!("time_ms,east_m,north_m,altitude_m,speed_mps\n{rows}");
    let log = import(csv.as_bytes(), &JobControl::default()).unwrap();
    Route::new(&Flight::new(Arc::new(log), GapThreshold::default()))
}

#[test]
#[ignore = "needs a GPU adapter"]
fn isolated_and_stationary_samples_stay_visible() {
    let state = state();
    let mut renderer = SceneRenderer::new(&state.device);
    for rows in [
        "0,5,5,5,0\n",
        "0,5,5,5,0\n100,5,5,5,0\n200,5,5,5,0\n",
        "0,5,5,0,0\n100,5,5,0,0\n",
    ] {
        let route = small_route(rows);
        let view = view(&route, 0);
        let image = draw(&state, &mut renderer, &route, &view);
        assert!(
            image.any_near(pixel(&view, route.points()[0]), is_route),
            "{rows:?}"
        );
    }
    let empty = small_route("");
    let view = view(&empty, 0);
    let image = draw(&state, &mut renderer, &empty, &view);
    assert_eq!(image.count(is_route), 0);
}

#[test]
#[ignore = "needs a GPU adapter"]
fn a_reduced_route_still_covers_every_sample_and_no_gap() {
    let state = state();
    let mut rows = String::new();
    for index in (0..6_000).filter(|index| !(2_000..2_400).contains(index)) {
        let (north, east) = (f64::from(index) * 0.001).sin_cos();
        writeln!(
            rows,
            "{},{},{},5,1",
            index * 100,
            east * 100.0,
            north * 60.0
        )
        .unwrap();
    }
    let route = small_route(&rows);
    let mut view = view(&route, 0);
    assert!(route.coarsest_faithful(&view.camera, viewport()).is_some());
    view.played = 1_234;
    let image = draw(
        &state,
        &mut SceneRenderer::new(&state.device),
        &route,
        &view,
    );
    let [last, recovered] = [1_999, 2_000].map(|index| pixel(&view, route.points()[index]));
    for (index, &point) in route.points().iter().enumerate() {
        let position = pixel(&view, point);
        let is_under_a_marker = position.distance(last).min(position.distance(recovered)) < 9.0;
        assert!(
            is_under_a_marker || image.any_near(position, is_route),
            "sample {index}"
        );
    }
    for step in 15..=85 {
        assert!(!image.any_near(last.lerp(recovered, step as f32 / 100.0), is_route));
    }
    assert!(image.any_near(pixel(&view, route.points()[1_200]), is_flown));
    assert!(!image.any_near(pixel(&view, route.points()[1_270]), is_flown));

    view.camera.zoom(400.0);
    assert_eq!(route.coarsest_faithful(&view.camera, viewport()), None);
}

#[test]
#[ignore = "needs a GPU adapter"]
fn unchanged_views_and_sizes_reuse_the_same_texture() {
    let state = state();
    let recording = sample();
    let route = &recording.route;
    let mut renderer = SceneRenderer::new(&state.device);
    let mut view = view(route, 0);
    draw(&state, &mut renderer, route, &view);
    let target = renderer.target().unwrap().clone();
    let id = renderer.show(&state, route, &view);
    view.played = 200;
    assert_eq!(renderer.show(&state, route, &view), id);
    assert_eq!(renderer.target(), Some(&target));
    view.size = [640, 480];
    assert_eq!(renderer.show(&state, route, &view), id);
    assert_ne!(renderer.target(), Some(&target));
}

#[test]
#[ignore = "needs a GPU adapter"]
fn repeated_uploads_do_not_accumulate_buffers() {
    let state = state();
    let recording = sample();
    let route = &recording.route;
    let mut renderer = SceneRenderer::new(&state.device);
    let view = view(route, 0);
    let settled = |state: &RenderState| {
        state
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        state
            .device
            .generate_allocator_report()
            .map(|report| report.total_allocated_bytes)
    };
    draw(&state, &mut renderer, route, &view);
    let before = settled(&state);
    for _ in 0..50 {
        draw(&state, &mut renderer, route, &view);
    }
    assert!(settled(&state) <= before);
}
