use std::f32::consts::{FRAC_PI_2, TAU};

use glam::camera::rh::proj::directx;
use glam::{Mat4, Vec2, Vec3};

use crate::tree::Sphere;

const HALF_FOV: f32 = 0.31;
const DEFAULT_YAW: f32 = -1.05;
const DEFAULT_PITCH: f32 = 0.52;
const MIN_PITCH: f32 = -1.45;
const FIT_PADDING: Vec2 = Vec2::new(64.0, 40.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Projection {
    Perspective,
    Orthographic,
}

/// Where the viewer stands for a level view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    East,
    North,
    West,
    South,
}

impl Side {
    pub const ALL: [Self; 4] = [Self::East, Self::North, Self::West, Self::South];

    pub const fn name(self) -> &'static str {
        match self {
            Self::East => "east",
            Self::North => "north",
            Self::West => "west",
            Self::South => "south",
        }
    }

    pub const fn direction(self) -> Vec3 {
        match self {
            Self::East => Vec3::X,
            Self::North => Vec3::Y,
            Self::West => Vec3::NEG_X,
            Self::South => Vec3::NEG_Y,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    target: Vec3,
    distance: f32,
    yaw: f32,
    pitch: f32,
    projection: Projection,
    scene_radius: f32,
}

/// What decides how far away a preset has to stand: the outer corners of a scene as seen along
/// the axes of the view, towards the viewer. It is much smaller than the scene.
#[derive(Debug)]
pub struct Silhouette {
    sides: [Vec<Vec2>; 2],
}

/// Finds a silhouette in parts that can be worked out separately.
#[derive(Clone, Debug)]
pub struct SilhouetteBuilder {
    basis: [Vec3; 3],
    reach: f32,
    sides: [Vec<Vec2>; 2],
}

impl SilhouetteBuilder {
    const COLUMNS: usize = 8192;
    const EMPTY: Vec2 = Vec2::NEG_INFINITY;

    /// `reach` is a distance from the origin that no point exceeds.
    pub fn new(camera: &Camera, reach: f32) -> Self {
        Self {
            basis: camera.basis(),
            reach: reach.max(f32::MIN_POSITIVE),
            sides: [0; 2].map(|_| vec![Self::EMPTY; Self::COLUMNS + 2]),
        }
    }

    pub fn add(&mut self, point: Vec3) {
        let [right, up, back] = self.basis;
        let toward = point.dot(back);
        for (columns, axis) in self.sides.iter_mut().zip([right, up]) {
            keep_outermost(columns, Vec2::new(point.dot(axis), toward), self.reach);
        }
    }

    pub fn merge(&mut self, other: &Self) {
        for (columns, others) in self.sides.iter_mut().zip(&other.sides) {
            for &corner in others.iter().filter(|&&corner| corner != Self::EMPTY) {
                keep_outermost(columns, corner, self.reach);
            }
        }
    }

    pub fn finish(self) -> Silhouette {
        Silhouette {
            sides: self.sides.map(|mut corners| {
                corners.retain(|&corner| corner != Self::EMPTY);
                corners.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
                upper_hull(&corners)
            }),
        }
    }
}

/// Keeps the point nearest to the viewer in each column, and the first and last of them all.
fn keep_outermost(columns: &mut [Vec2], corner: Vec2, reach: f32) {
    let last = columns.len() - 1;
    let share = (corner.x / reach * 0.5 + 0.5).clamp(0.0, 1.0);
    let column = 1 + (share * (last - 2) as f32) as usize;
    if corner.y > columns[column].y {
        columns[column] = corner;
    }
    if columns[0].x == f32::NEG_INFINITY || corner.x < columns[0].x {
        columns[0] = corner;
    }
    if corner.x > columns[last].x {
        columns[last] = corner;
    }
}

fn upper_hull(sorted: &[Vec2]) -> Vec<Vec2> {
    let mut hull: Vec<Vec2> = Vec::new();
    for &corner in sorted {
        while let [.., before, last] = hull[..]
            && (last - before)
                .as_dvec2()
                .perp_dot((corner - before).as_dvec2())
                >= 0.0
        {
            hull.pop();
        }
        hull.push(corner);
    }
    hull
}

fn support(corners: &[Vec2], direction: Vec2) -> f32 {
    corners
        .iter()
        .map(|corner| corner.dot(direction))
        .fold(f32::NEG_INFINITY, f32::max)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projected {
    pub position: Vec2,
    pub depth: f32,
}

impl Camera {
    pub fn preset(projection: Projection, scene_radius: f32) -> Self {
        let (yaw, pitch) = match projection {
            Projection::Perspective => (DEFAULT_YAW, DEFAULT_PITCH),
            Projection::Orthographic => (-FRAC_PI_2, FRAC_PI_2),
        };
        Self {
            target: Vec3::ZERO,
            distance: scene_radius,
            yaw,
            pitch,
            projection,
            scene_radius: scene_radius.max(1.0),
        }
    }

    /// Fits a scene that is centred on the origin into a viewport, seen from a slant.
    pub fn fitted(silhouette: &Silhouette, scene_radius: f32, viewport: Vec2) -> Self {
        Self::preset(Projection::Perspective, scene_radius).framing(silhouette, viewport)
    }

    /// The same, seen from straight above.
    pub fn top_down(silhouette: &Silhouette, scene_radius: f32, viewport: Vec2) -> Self {
        Self::preset(Projection::Orthographic, scene_radius).framing(silhouette, viewport)
    }

    /// A box around the origin seen level from one side.
    pub fn from_side(side: Side, half_extent: Vec3, viewport: Vec2) -> Self {
        let radius = half_extent.length();
        let direction = side.direction();
        let camera = Self {
            yaw: direction.y.atan2(direction.x),
            pitch: 0.0,
            ..Self::preset(Projection::Orthographic, radius)
        };
        let mut silhouette = SilhouetteBuilder::new(&camera, radius);
        silhouette.add(half_extent);
        silhouette.add(-half_extent);
        camera.framing(&silhouette.finish(), viewport)
    }

    fn framing(mut self, silhouette: &Silhouette, viewport: Vec2) -> Self {
        let [right, up, _] = self.basis();
        let usable = (viewport - 2.0 * FIT_PADDING).max(viewport * 0.7);
        let tangent = usable * HALF_FOV.tan() / viewport.y.max(1.0);
        let toward = match self.projection {
            Projection::Perspective => 1.0,
            Projection::Orthographic => 0.0,
        };
        let [across, along] = &silhouette.sides;
        let slope = tangent.recip();
        let reach = |sign: f32| {
            Vec2::new(
                support(across, Vec2::new(slope.x * sign, toward)),
                support(along, Vec2::new(slope.y * sign, toward)),
            )
        };
        let (high, low) = (reach(1.0), reach(-1.0));
        if high.is_finite() && low.is_finite() {
            let center = (high - low) * 0.5 * tangent;
            self.target = right * center.x + up * center.y;
            let nearest = support(across, Vec2::new(0.0, toward));
            self.distance = ((high + low) * 0.5).max_element().max(nearest / 0.98);
        }
        self.distance = self.clamped_distance(self.distance);
        self
    }

    fn clamped_distance(&self, distance: f32) -> f32 {
        distance.clamp(self.scene_radius * 0.002, self.scene_radius * 12.0)
    }

    fn basis(&self) -> [Vec3; 3] {
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        let back = Vec3::new(cos_pitch * cos_yaw, cos_pitch * sin_yaw, sin_pitch);
        let right = Vec3::new(-sin_yaw, cos_yaw, 0.0);
        [right, back.cross(right), back]
    }

    pub fn eye(&self) -> Vec3 {
        self.target + self.basis()[2] * self.distance
    }

    pub fn right(&self) -> Vec3 {
        self.basis()[0]
    }

    pub fn up(&self) -> Vec3 {
        self.basis()[1]
    }

    pub fn back(&self) -> Vec3 {
        self.basis()[2]
    }

    pub fn distance(&self) -> f32 {
        self.distance
    }

    pub fn projection(&self) -> Projection {
        self.projection
    }

    pub fn orbit(&mut self, yaw: f32, pitch: f32) {
        self.projection = Projection::Perspective;
        self.yaw = (self.yaw + yaw).rem_euclid(TAU);
        self.pitch = (self.pitch + pitch).clamp(MIN_PITCH, FRAC_PI_2);
    }

    pub fn pan(&mut self, pixels: Vec2, viewport: Vec2) {
        let [right, up, _] = self.basis();
        let scale = self.world_per_pixel(self.distance, viewport);
        let target = self.target + (up * pixels.y - right * pixels.x) * scale;
        self.target = target.clamp_length_max(self.scene_radius * 2.0);
    }

    pub fn zoom(&mut self, factor: f32) {
        if factor.is_finite() && factor > 0.0 {
            self.distance = self.clamped_distance(self.distance / factor);
        }
    }

    pub fn world_per_pixel(&self, depth: f32, viewport: Vec2) -> f32 {
        self.lens(viewport).world_per_pixel(depth)
    }

    pub fn lens(&self, viewport: Vec2) -> Lens {
        let [right, up, back] = self.basis();
        Lens {
            right,
            up,
            back,
            target: self.target,
            eye: self.target + back * self.distance,
            viewport,
            projection: self.projection,
            distance: self.distance,
            near: self.near(),
            slope: 2.0 * HALF_FOV.tan() / viewport.y.max(1.0),
        }
    }

    fn near(&self) -> f32 {
        let reach = self.scene_radius * 4.0;
        (self.distance - reach).max(self.distance * 0.01)
    }

    pub fn view_projection(&self, viewport: Vec2) -> Mat4 {
        let aspect = viewport.x / viewport.y.max(1.0);
        let reach = self.scene_radius * 4.0;
        let projection = match self.projection {
            Projection::Perspective => {
                directx::perspective(2.0 * HALF_FOV, aspect, self.near(), self.distance + reach)
            }
            Projection::Orthographic => {
                let half_height = self.distance * HALF_FOV.tan();
                let half_width = half_height * aspect;
                directx::orthographic(
                    -half_width,
                    half_width,
                    -half_height,
                    half_height,
                    -reach,
                    self.distance + reach,
                )
            }
        };
        projection * self.view()
    }

    fn view(&self) -> Mat4 {
        let [right, up, back] = self.basis();
        let eye = self.eye();
        Mat4::from_cols_array(&[
            right.x,
            up.x,
            back.x,
            0.0,
            right.y,
            up.y,
            back.y,
            0.0,
            right.z,
            up.z,
            back.z,
            0.0,
            -right.dot(eye),
            -up.dot(eye),
            -back.dot(eye),
            1.0,
        ])
    }

    pub fn project(&self, point: Vec3, viewport: Vec2) -> Option<Projected> {
        self.lens(viewport).project(point)
    }
}

/// A camera and a viewport size with everything that follows from them worked out once.
#[derive(Clone, Copy, Debug)]
pub struct Lens {
    right: Vec3,
    up: Vec3,
    back: Vec3,
    target: Vec3,
    eye: Vec3,
    viewport: Vec2,
    projection: Projection,
    distance: f32,
    near: f32,
    slope: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Hidden,
    Partial,
    Whole,
}

impl Lens {
    pub fn depth_of(&self, point: Vec3) -> f32 {
        (self.eye - point).dot(self.back)
    }

    pub fn is_behind(&self, depth: f32) -> bool {
        self.projection == Projection::Perspective && depth < self.near
    }

    pub fn world_per_pixel(&self, depth: f32) -> f32 {
        let depth = match self.projection {
            Projection::Perspective => depth,
            Projection::Orthographic => self.distance,
        };
        self.slope * depth
    }

    /// The largest displacement in the scene that moves nothing on screen by more than a number
    /// of pixels. Perspective stretches displacements along the view towards the corners.
    pub fn hidden_error(&self, depth: f32, pixels: f32) -> f32 {
        let stretch = match self.projection {
            Projection::Perspective => {
                let corner = self.viewport * 0.5 * self.slope;
                (1.0 + corner.length_squared()).sqrt()
            }
            Projection::Orthographic => 1.0,
        };
        self.world_per_pixel(depth.max(self.near)) * pixels / stretch
    }

    pub fn project(&self, point: Vec3) -> Option<Projected> {
        let depth = self.depth_of(point);
        if self.is_behind(depth) {
            return None;
        }
        let offset = point - self.target;
        let scale = self.world_per_pixel(depth);
        let position =
            self.viewport * 0.5 + Vec2::new(offset.dot(self.right), -offset.dot(self.up)) / scale;
        Some(Projected { position, depth })
    }

    pub fn ray(&self, pixel: Vec2) -> (Vec3, Vec3) {
        let centered = (pixel - self.viewport * 0.5) * self.world_per_pixel(self.distance);
        let through = self.target + self.right * centered.x - self.up * centered.y;
        match self.projection {
            Projection::Perspective => (self.eye, (through - self.eye).normalize_or(-self.back)),
            Projection::Orthographic => (through + self.back * self.distance, -self.back),
        }
    }

    /// Whether a sphere can touch the viewport grown by a margin in pixels.
    pub fn visibility(&self, sphere: &Sphere, margin: f32) -> Visibility {
        let offset = sphere.center - self.target;
        let across = Vec2::new(offset.dot(self.right), offset.dot(self.up)).abs();
        let edge = (self.viewport * 0.5 + margin) * self.slope;
        let radius = sphere.radius + (self.eye.length() + sphere.center.length()) * 1e-6;
        let inside = match self.projection {
            Projection::Perspective => {
                let depth = self.depth_of(sphere.center);
                let sides = (edge * depth - across) / (Vec2::ONE + edge * edge).map(f32::sqrt);
                sides.min_element().min(depth - self.near)
            }
            Projection::Orthographic => (edge * self.distance - across).min_element(),
        };
        if inside < -radius {
            Visibility::Hidden
        } else if inside >= radius {
            Visibility::Whole
        } else {
            Visibility::Partial
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const VIEWPORT: Vec2 = Vec2::new(1280.0, 720.0);

    fn corners(extent: Vec3) -> impl Iterator<Item = Vec3> {
        (0..8).map(move |corner| {
            let sign = |bit: i32| if corner & bit == 0 { -1.0 } else { 1.0 };
            extent * Vec3::new(sign(1), sign(2), sign(4))
        })
    }

    fn silhouette(projection: Projection, points: &[Vec3], reach: f32) -> Silhouette {
        let mut builder = SilhouetteBuilder::new(&Camera::preset(projection, reach), reach);
        points.iter().for_each(|&point| builder.add(point));
        builder.finish()
    }

    fn overview(extent: Vec3, viewport: Vec2) -> Camera {
        let points: Vec<Vec3> = corners(extent).collect();
        let silhouette = silhouette(Projection::Perspective, &points, extent.length());
        Camera::fitted(&silhouette, extent.length(), viewport)
    }

    fn top_down(extent: Vec3, viewport: Vec2) -> Camera {
        let points: Vec<Vec3> = corners(extent).collect();
        let silhouette = silhouette(Projection::Orthographic, &points, extent.length());
        Camera::top_down(&silhouette, extent.length(), viewport)
    }

    fn clip_to_pixel(camera: &Camera, point: Vec3) -> Vec2 {
        let ndc = camera.view_projection(VIEWPORT).project_point3(point);
        Vec2::new(ndc.x + 1.0, 1.0 - ndc.y) * 0.5 * VIEWPORT
    }

    proptest! {
        #[test]
        fn cpu_projection_matches_the_gpu_matrix(
            yaw in -3.0f32..3.0,
            pitch in -1.4f32..1.5,
            zoom in 0.5f32..3.0,
            point in prop::array::uniform3(-40.0f32..40.0),
            top in any::<bool>(),
        ) {
            let extent = Vec3::new(120.0, 70.0, 10.0);
            let mut camera = if top {
                top_down(extent, VIEWPORT)
            } else {
                overview(extent, VIEWPORT)
            };
            if !top {
                camera.orbit(yaw, pitch - camera.pitch);
            }
            camera.zoom(zoom);
            let point = Vec3::from(point);
            if let Some(projected) = camera.project(point, VIEWPORT) {
                let expected = clip_to_pixel(&camera, point);
                prop_assert!((projected.position - expected).length() < 0.25);
                let (origin, direction) = camera.lens(VIEWPORT).ray(projected.position);
                let miss = (point - origin).cross(direction).length();
                prop_assert!(miss < 0.05, "ray misses by {miss}");
            }
        }

        #[test]
        fn camera_inputs_never_leave_the_valid_range(
            moves in prop::collection::vec(
                (any::<f32>(), -1e4f32..1e4, -1e6f32..1e6, 1e-9f32..1e9), 1..30
            ),
        ) {
            let mut camera = overview(Vec3::new(120.0, 70.0, 10.0), VIEWPORT);
            for (factor, orbit, pan, zoom) in moves {
                camera.zoom(factor);
                camera.zoom(zoom);
                camera.orbit(orbit, orbit);
                camera.pan(Vec2::new(pan, -pan), VIEWPORT);
                prop_assert!(camera.view_projection(VIEWPORT).is_finite());
                prop_assert!(camera.pitch <= FRAC_PI_2 && camera.pitch >= MIN_PITCH);
                prop_assert!(camera.distance >= camera.scene_radius * 0.0019);
                prop_assert!(camera.target.length() <= camera.scene_radius * 2.001);
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn a_silhouette_frames_like_the_whole_scene(
            points in prop::collection::vec(prop::array::uniform3(-50.0f32..50.0), 1..3_000),
            squash in prop::array::uniform3(prop_oneof![Just(1.0f32), Just(0.01), Just(0.0)]),
            size in (500.0f32..3000.0, 200.0f32..1000.0),
            parts in 1usize..5,
        ) {
            let viewport = Vec2::from(size);
            let points: Vec<Vec3> = points
                .into_iter()
                .map(|point| Vec3::from(point) * Vec3::from(squash))
                .collect();
            let reach = points.iter().map(|point| point.length()).fold(0.0, f32::max);
            for projection in [Projection::Perspective, Projection::Orthographic] {
                let mut whole = SilhouetteBuilder::new(&Camera::preset(projection, reach), reach);
                for part in points.chunks(points.len().div_ceil(parts)) {
                    let mut builder = SilhouetteBuilder::new(&Camera::preset(projection, reach), reach);
                    part.iter().for_each(|&point| builder.add(point));
                    whole.merge(&builder);
                }
                let camera = Camera::preset(projection, reach);
                let [right, up, back] = camera.basis();
                let every = |axis: Vec3| {
                    points.iter().map(|point| Vec2::new(point.dot(axis), point.dot(back))).collect()
                };
                let exact = Silhouette { sides: [every(right), every(up)] };
                let exact = camera.framing(&exact, viewport);
                let framed = camera.framing(&whole.finish(), viewport);
                prop_assert!(framed.distance <= exact.distance * 1.000_01);
                let usable = (viewport - 2.0 * FIT_PADDING).max(viewport * 0.7);
                for &point in &points {
                    let position = framed.project(point, viewport).unwrap().position;
                    let excess = (position - viewport * 0.5).abs() - usable * 0.5;
                    prop_assert!(excess.max_element() < 1.0, "{point} is {excess} outside");
                }
            }
        }
    }

    #[test]
    fn a_route_along_the_line_of_sight_stays_in_front_of_the_camera() {
        let back = Camera::preset(Projection::Perspective, 50.0).back();
        let points: Vec<Vec3> = (-50..=50).map(|metre| back * metre as f32).collect();
        let mut silhouette =
            SilhouetteBuilder::new(&Camera::preset(Projection::Perspective, 50.0), 50.0);
        points.iter().for_each(|&point| silhouette.add(point));
        let camera = Camera::fitted(&silhouette.finish(), 50.0, VIEWPORT);
        assert!(
            points
                .iter()
                .all(|&point| camera.project(point, VIEWPORT).is_some())
        );
    }

    #[test]
    fn fitting_frames_the_route_tightly_and_completely() {
        for viewport in [Vec2::new(1600.0, 400.0), Vec2::new(400.0, 900.0)] {
            for extent in [Vec3::new(120.0, 70.0, 10.0), Vec3::new(1.0, 1.0, 500.0)] {
                for camera in [overview(extent, viewport), top_down(extent, viewport)] {
                    let positions: Vec<Vec2> = corners(extent)
                        .map(|corner| camera.project(corner, viewport).unwrap().position)
                        .collect();
                    let low = positions.iter().copied().reduce(Vec2::min).unwrap();
                    let high = positions.iter().copied().reduce(Vec2::max).unwrap();
                    assert!(low.min_element() >= 0.0, "{low} in {viewport}");
                    assert!(
                        (viewport - high).min_element() >= 0.0,
                        "{high} in {viewport}"
                    );
                    let coverage = ((high - low) / viewport).max_element();
                    assert!(coverage > 0.65, "{extent} covers {coverage} of {viewport}");
                }
            }
        }
        assert!(top_down(Vec3::ZERO, VIEWPORT).distance.is_finite());
        assert!(overview(Vec3::ZERO, VIEWPORT).distance > 0.0);
    }

    #[test]
    fn the_top_view_points_north_up_and_east_right() {
        let camera = top_down(Vec3::new(100.0, 100.0, 10.0), VIEWPORT);
        let at = |point| camera.project(point, VIEWPORT).unwrap().position;
        let origin = at(Vec3::ZERO);
        assert!(at(Vec3::X).x > origin.x && (at(Vec3::X).y - origin.y).abs() < 1e-2);
        assert!(at(Vec3::Y).y < origin.y && (at(Vec3::Y).x - origin.x).abs() < 1e-2);
        assert!(at(Vec3::Z * 5.0).distance(origin) < 1e-2);
    }
}
