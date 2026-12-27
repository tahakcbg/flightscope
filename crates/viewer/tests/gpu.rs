use std::fmt::Write;
use std::sync::Arc;

use eframe::egui_wgpu::{RenderState, RendererOptions};
use eframe::wgpu;
use egui_kittest::wgpu::{create_render_state, default_wgpu_setup};
use flightscope::buffers::RouteBuffers;
use flightscope::route::{Layer, Route};
use flightscope::scene::{Coloring, PIXEL_ERROR, SceneRenderer, SceneView};
use flightscope_core::{Flight, FlightLog, GapThreshold, JobControl, SAMPLE_FLIGHT, import};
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

fn is_data(pixel: [u8; 3]) -> bool {
    is_route(pixel) || is_gap_mark(pixel)
}

fn state() -> RenderState {
    create_render_state(default_wgpu_setup(), RendererOptions::PREDICTABLE)
}

struct Scene {
    route: Route,
    buffers: RouteBuffers,
}

impl Scene {
    fn new(state: &RenderState, log: FlightLog) -> Self {
        let control = JobControl::default();
        let flight = Flight::new(Arc::new(log), GapThreshold::default());
        let (route, geometry) = Route::new(&flight, &control).unwrap();
        let buffers =
            RouteBuffers::upload(&state.device, &flight, &route, &geometry, &control).unwrap();
        Self { route, buffers }
    }

    fn sample(state: &RenderState) -> Self {
        let control = JobControl::default();
        Self::new(state, import(SAMPLE_FLIGHT, &control).unwrap())
    }

    fn of_rows(state: &RenderState, rows: &str) -> Self {
        let csv = format!("time_ms,east_m,north_m,altitude_m,speed_mps\n{rows}");
        Self::new(
            state,
            import(csv.as_bytes(), &JobControl::default()).unwrap(),
        )
    }

    /// Laps with a gap every 5,000 samples, enough of them for several levels of detail.
    fn laps(state: &RenderState, count: i64) -> Self {
        let mut rows = String::new();
        for index in 0..count {
            let angle = index as f64 * 0.004;
            let wave = 1.0 + 0.04 * (angle * 0.37).sin();
            let (east, north) = (angle.cos() * 100.0 * wave, angle.sin() * 60.0 * wave);
            let time = index * 100 + index / 5_000 * 60_000;
            writeln!(rows, "{time},{east},{north},{},5", angle.sin() * 9.0).unwrap();
        }
        Self::of_rows(state, &rows)
    }

    fn view(&self, played: usize) -> SceneView {
        SceneView {
            camera: self.route.top_down(viewport()),
            size: SIZE,
            pixels_per_point: 1.0,
            played: played as u32,
            playhead: self.point(played),
            grid_step: 20.0,
            pixel_error: PIXEL_ERROR,
            selection: None,
            coloring: Coloring::Flown,
            scale: [0.0, 1.0],
        }
    }

    fn point(&self, sample: usize) -> Vec3 {
        if self.route.is_empty() {
            return Vec3::ZERO;
        }
        self.route.position(sample)
    }

    fn pixel(&self, view: &SceneView, sample: usize) -> Vec2 {
        pixel(view, self.point(sample))
    }

    fn draw(&self, state: &RenderState, renderer: &mut SceneRenderer, view: &SceneView) -> Image {
        renderer.invalidate();
        renderer.show(state, &self.route, &self.buffers, view);
        read(state, renderer.target().unwrap())
    }

    fn draw_once(&self, state: &RenderState, view: &SceneView) -> Image {
        self.draw(state, &mut SceneRenderer::new(&state.device), view)
    }
}

fn viewport() -> Vec2 {
    Vec2::new(SIZE[0] as f32, SIZE[1] as f32)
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

fn pixel(view: &SceneView, point: Vec3) -> Vec2 {
    view.camera.project(point, viewport()).unwrap().position
}

#[test]
#[ignore = "needs a GPU adapter"]
fn the_route_is_drawn_everywhere_except_across_the_gap() {
    let state = state();
    let scene = Scene::sample(&state);
    let view = scene.view(300);
    let image = scene.draw_once(&state, &view);

    for index in (0..scene.route.len()).filter(|index| !(195..=206).contains(index)) {
        assert!(
            image.any_near(scene.pixel(&view, index), is_route),
            "sample {index}"
        );
    }
    let last = scene.pixel(&view, 200);
    let recovered = scene.pixel(&view, 201);
    for step in 15..=85 {
        let chord = last.lerp(recovered, step as f32 / 100.0);
        assert!(
            !image.any_near(chord, is_route),
            "a line crosses the gap at {step}%"
        );
    }
    let center = pixel(&view, Vec3::ZERO);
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
    let scene = Scene::sample(&state);
    let view = scene.view(100);
    let image = scene.draw_once(&state, &view);
    assert!(image.any_near(scene.pixel(&view, 50), is_flown));
    assert!(!image.any_near(scene.pixel(&view, 150), is_flown));

    let image = scene.draw_once(&state, &scene.view(0));
    assert_eq!(image.count(is_flown), 0);
}

#[test]
#[ignore = "needs a GPU adapter"]
fn the_ground_shadow_is_not_mistaken_for_the_route() {
    let state = state();
    let scene = Scene::sample(&state);
    let route = &scene.route;
    let view = SceneView {
        camera: route.overview(viewport()),
        ..scene.view(300)
    };
    let image = scene.draw_once(&state, &view);
    let floor = route.local(route.floor().min).z;
    let on_screen: Vec<Vec2> = (0..route.len())
        .map(|index| scene.pixel(&view, index))
        .collect();
    let mut checked = 0;
    for index in 0..route.len() {
        let shadow = pixel(&view, scene.point(index).with_z(floor));
        if on_screen.iter().all(|point| point.distance(shadow) > 12.0) {
            assert!(!image.any_near(shadow, is_route), "{shadow}");
            checked += 1;
        }
    }
    assert!(checked > 300, "{checked}");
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
        let scene = Scene::of_rows(&state, rows);
        let view = scene.view(0);
        let image = scene.draw(&state, &mut renderer, &view);
        assert!(image.any_near(scene.pixel(&view, 0), is_route), "{rows:?}");
    }
    let empty = Scene::of_rows(&state, "");
    let image = empty.draw(&state, &mut renderer, &empty.view(0));
    assert_eq!(image.count(is_route), 0);
}

#[test]
#[ignore = "needs a GPU adapter"]
fn the_flown_part_ends_at_the_aircraft_between_two_samples() {
    let state = state();
    let scene = Scene::of_rows(&state, "0,0,0,5,1\n500,100,0,5,1\n1000,100,60,5,1\n");
    let mut view = scene.view(0);
    let [start, end] = [0, 1].map(|sample| scene.point(sample));
    for share in [0.25, 0.5, 0.8] {
        view.playhead = start.lerp(end, share);
        let image = scene.draw_once(&state, &view);
        let at = |share| pixel(&view, start.lerp(end, share));
        assert!(image.any_near(at(share - 0.04), is_flown), "{share}");
        assert!(!image.any_near(at(share + 0.04), is_flown), "{share}");
    }
}

fn vertex_count(scene: &Scene, layer: Layer, view: &SceneView) -> u32 {
    let lens = view.camera.lens(viewport());
    let runs = scene.route.visible(layer, &lens, 0.0, view.pixel_error);
    runs.iter()
        .map(|run| run.vertices.end - run.vertices.start)
        .sum()
}

/// Compares a scene with the same one drawn from every sample. Whatever either of them shows
/// has to be in the other one within two pixels.
fn check_simplified(
    state: &RenderState,
    scene: &Scene,
    layer: Layer,
    simple: &SceneView,
    matches: fn([u8; 3]) -> bool,
    may_cover: fn([u8; 3]) -> bool,
) {
    let full = SceneView {
        pixel_error: 0.0,
        ..*simple
    };
    let [few, all] = [simple, &full].map(|view| vertex_count(scene, layer, view));
    assert!(few * 4 < all * 3, "{few} of {all}");
    let images = [simple, &full].map(|view| scene.draw_once(state, view));
    for (one, other) in [(0, 1), (1, 0)] {
        let count = images[one].count(matches);
        assert!(count > 300, "{count} pixels in image {one}");
        for y in 3..SIZE[1] - 3 {
            for x in 3..SIZE[0] - 3 {
                let position = Vec2::new(x as f32, y as f32);
                assert!(
                    !matches(images[one].at(position))
                        || images[other].any_near(position, may_cover),
                    "{position} in image {one}"
                );
            }
        }
    }
}

#[test]
#[ignore = "needs a GPU adapter"]
fn simplified_routes_look_like_the_full_ones() {
    let state = state();
    let mut rows = String::new();
    for index in 0..60_000 {
        let (sin, cos) = (f64::from(index) * 1e-4).sin_cos();
        let radius = 100.0 + 0.25 * (f64::from(index) * 0.2).sin();
        writeln!(
            rows,
            "{},{},{},5,5",
            index * 100,
            cos * radius,
            sin * radius
        )
        .unwrap();
    }
    let scene = Scene::of_rows(&state, &rows);
    for camera in [
        scene.route.top_down(viewport()),
        scene.route.overview(viewport()),
    ] {
        let mut view = SceneView {
            camera,
            ..scene.view(59_999)
        };
        let centred = viewport() * 0.5 - scene.pixel(&view, 0);
        view.camera.pan(centred, viewport());
        view.camera.zoom(3.0);
        check_simplified(&state, &scene, Layer::Line, &view, is_flown, is_data);
        let half = SceneView {
            played: 30_000,
            playhead: scene.point(30_000),
            ..view
        };
        check_simplified(&state, &scene, Layer::Line, &half, is_flown, is_flown);
    }
}

#[test]
#[ignore = "needs a GPU adapter"]
fn thinned_marks_look_like_all_of_them() {
    let state = state();
    let mut rows = String::new();
    for index in 0..60_000 {
        let angle = f64::from(index) * 2.399_963;
        let radius = 38.0 + f64::from(index % 20_000) * 2e-5;
        let (east, north) = (angle.cos() * radius, angle.sin() * radius * 0.6);
        writeln!(rows, "{},{east},{north},{},5", index * 9_000, radius * 0.2).unwrap();
    }
    let scene = Scene::of_rows(&state, &rows);
    for (camera, zoom) in [
        (scene.route.top_down(viewport()), 1.5),
        (scene.route.overview(viewport()), 1.0),
    ] {
        let mut view = SceneView {
            camera,
            ..scene.view(0)
        };
        let centred = viewport() * 0.5 - scene.pixel(&view, 0);
        view.camera.pan(centred, viewport());
        view.camera.zoom(zoom);
        check_simplified(&state, &scene, Layer::Marks, &view, is_data, is_data);
    }
}

#[test]
#[ignore = "needs a GPU adapter"]
fn unchanged_views_and_sizes_reuse_the_same_texture() {
    let state = state();
    let scene = Scene::sample(&state);
    let mut renderer = SceneRenderer::new(&state.device);
    let mut view = scene.view(0);
    let id = renderer.show(&state, &scene.route, &scene.buffers, &view);
    let target = renderer.target().unwrap().clone();
    view.played = 200;
    view.playhead = scene.point(200);
    assert_eq!(
        renderer.show(&state, &scene.route, &scene.buffers, &view),
        id
    );
    assert_eq!(renderer.target(), Some(&target));
    view.size = [640, 480];
    assert_eq!(
        renderer.show(&state, &scene.route, &scene.buffers, &view),
        id
    );
    assert_ne!(renderer.target(), Some(&target));
}

#[test]
#[ignore = "needs a GPU adapter"]
fn replaced_recordings_and_sizes_leave_nothing_behind() {
    let state = state();
    let mut renderer = SceneRenderer::new(&state.device);
    let small = Scene::sample(&state);
    let expected = small.draw(&state, &mut renderer, &small.view(120));
    for round in 1..=6 {
        let large = Scene::laps(&state, 20_000 * round);
        let mut view = large.view(0);
        view.size = [640 + 64 * round as u32, 480];
        renderer.show(&state, &large.route, &large.buffers, &view);
        drop(large);
        let image = small.draw(&state, &mut renderer, &small.view(120));
        assert!(image.pixels == expected.pixels, "round {round}");
    }
}
