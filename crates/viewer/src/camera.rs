use std::f32::consts::{FRAC_PI_2, TAU};

use glam::camera::rh::proj::directx;
use glam::{Mat4, Vec2, Vec3};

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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    target: Vec3,
    distance: f32,
    yaw: f32,
    pitch: f32,
    projection: Projection,
    scene_radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projected {
    pub position: Vec2,
    pub depth: f32,
}

impl Camera {
    pub fn fitted(points: impl Iterator<Item = Vec3>, scene_radius: f32, viewport: Vec2) -> Self {
        let camera = Self {
            target: Vec3::ZERO,
            distance: scene_radius,
            yaw: DEFAULT_YAW,
            pitch: DEFAULT_PITCH,
            projection: Projection::Perspective,
            scene_radius: scene_radius.max(1.0),
        };
        camera.framing(points, viewport)
    }

    pub fn top_down(points: impl Iterator<Item = Vec3>, scene_radius: f32, viewport: Vec2) -> Self {
        let camera = Self {
            target: Vec3::ZERO,
            distance: scene_radius,
            yaw: -FRAC_PI_2,
            pitch: FRAC_PI_2,
            projection: Projection::Orthographic,
            scene_radius: scene_radius.max(1.0),
        };
        camera.framing(points, viewport)
    }

    fn framing(mut self, points: impl Iterator<Item = Vec3>, viewport: Vec2) -> Self {
        let [right, up, back] = self.basis();
        let usable = (viewport - 2.0 * FIT_PADDING).max(viewport * 0.7);
        let tangent = usable * HALF_FOV.tan() / viewport.y.max(1.0);
        let mut high = Vec2::NEG_INFINITY;
        let mut low = Vec2::NEG_INFINITY;
        for point in points {
            let offset = Vec2::new(point.dot(right), point.dot(up)) / tangent;
            let toward = match self.projection {
                Projection::Perspective => point.dot(back),
                Projection::Orthographic => 0.0,
            };
            high = high.max(offset + toward);
            low = low.max(toward - offset);
        }
        if high.is_finite() && low.is_finite() {
            let center = (high - low) * 0.5 * tangent;
            self.target = right * center.x + up * center.y;
            self.distance = ((high + low) * 0.5).max_element();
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
        let depth = match self.projection {
            Projection::Perspective => depth,
            Projection::Orthographic => self.distance,
        };
        2.0 * HALF_FOV.tan() * depth / viewport.y.max(1.0)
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

    pub fn depth_of(&self, point: Vec3) -> f32 {
        (self.eye() - point).dot(self.basis()[2])
    }

    pub fn project(&self, point: Vec3, viewport: Vec2) -> Option<Projected> {
        let [right, up, _] = self.basis();
        let depth = self.depth_of(point);
        if self.projection == Projection::Perspective && depth < self.near() {
            return None;
        }
        let offset = point - self.target;
        let scale = self.world_per_pixel(depth, viewport);
        let position = viewport * 0.5 + Vec2::new(offset.dot(right), -offset.dot(up)) / scale;
        Some(Projected { position, depth })
    }

    pub fn ray(&self, pixel: Vec2, viewport: Vec2) -> (Vec3, Vec3) {
        let [right, up, back] = self.basis();
        let scale = self.world_per_pixel(self.distance, viewport);
        let centered = (pixel - viewport * 0.5) * scale;
        let through = self.target + right * centered.x - up * centered.y;
        match self.projection {
            Projection::Perspective => {
                let eye = self.eye();
                (eye, (through - eye).normalize_or(-back))
            }
            Projection::Orthographic => (through + back * self.distance, -back),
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

    fn overview(extent: Vec3, viewport: Vec2) -> Camera {
        Camera::fitted(corners(extent), extent.length(), viewport)
    }

    fn top_down(extent: Vec3, viewport: Vec2) -> Camera {
        Camera::top_down(corners(extent), extent.length(), viewport)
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
                let (origin, direction) = camera.ray(projected.position, VIEWPORT);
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
