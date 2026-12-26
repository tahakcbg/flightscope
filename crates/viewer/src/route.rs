use flightscope_core::{Channel, Flight};
use glam::{DVec3, Vec2, Vec3};

use crate::camera::{Camera, Projection};
use crate::detail::Detail;
use crate::format::nice_step;

const BLOCK: usize = 128;
const MAX_PIXEL_ERROR: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkerKind {
    LastValid,
    FirstRecovered,
    Isolated,
}

#[derive(Clone, Copy, Debug)]
struct Block {
    center: Vec3,
    radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Floor {
    pub min: DVec3,
    pub max: DVec3,
    pub is_datum: bool,
}

#[derive(Debug)]
pub struct Route {
    origin: DVec3,
    half_extent: Vec3,
    points: Vec<[f32; 4]>,
    markers: Vec<[f32; 4]>,
    details: Vec<Detail>,
    blocks: Vec<Block>,
    floor: Floor,
}

impl Route {
    pub fn new(flight: &Flight) -> Self {
        let log = flight.log();
        let east = log.channel(Channel::East);
        let north = log.channel(Channel::North);
        let altitude = log.channel(Channel::Altitude);
        let position = |index: usize| DVec3::new(east[index], north[index], altitude[index]);

        let (min, max) = (0..log.len()).map(position).fold(
            (DVec3::INFINITY, DVec3::NEG_INFINITY),
            |(min, max), point| (min.min(point), max.max(point)),
        );
        let (min, max) = if log.is_empty() {
            (DVec3::ZERO, DVec3::ZERO)
        } else {
            (min, max)
        };
        let floor = Floor::below(min, max);
        let low = min.min(floor.min);
        let high = max.max(floor.max);
        let origin = (low + high) * 0.5;

        let mut markers = Vec::new();
        let mut previous_connected = false;
        let points: Vec<[f32; 4]> = (0..log.len())
            .map(|index| {
                let point = (position(index) - origin).as_vec3();
                let connected = flight.is_connected(index);
                let mut mark = |kind: MarkerKind| {
                    markers.push([point.x, point.y, point.z, f32::from(kind as u8)]);
                };
                if !connected && index + 1 < log.len() {
                    mark(MarkerKind::LastValid);
                }
                if !previous_connected && index > 0 {
                    mark(MarkerKind::FirstRecovered);
                }
                if !connected && !previous_connected {
                    mark(MarkerKind::Isolated);
                }
                previous_connected = connected;
                [point.x, point.y, point.z, f32::from(u8::from(connected))]
            })
            .collect();
        let half_extent = ((high - low) * 0.5).as_vec3();
        let details = Detail::levels(&points, half_extent.length() * 2.0);
        let blocks = points.chunks(BLOCK).map(Block::around).collect();
        Self {
            origin,
            half_extent,
            points,
            markers,
            details,
            blocks,
            floor,
        }
    }

    pub fn points(&self) -> &[[f32; 4]] {
        &self.points
    }

    pub fn details(&self) -> &[Detail] {
        &self.details
    }

    pub fn coarsest_faithful(&self, camera: &Camera, viewport: Vec2) -> Option<usize> {
        let nearest = self
            .blocks
            .iter()
            .map(|block| (camera.depth_of(block.center), block.radius))
            .filter(|(depth, radius)| depth + radius > 0.0)
            .map(|(depth, radius)| depth - radius)
            .fold(f32::INFINITY, f32::min);
        let allowed = camera.world_per_pixel(nearest, viewport) * MAX_PIXEL_ERROR;
        self.details
            .iter()
            .rposition(|detail| detail.error <= allowed)
    }

    pub fn markers(&self) -> &[[f32; 4]] {
        &self.markers
    }

    pub fn floor(&self) -> &Floor {
        &self.floor
    }

    pub fn origin(&self) -> DVec3 {
        self.origin
    }

    pub fn half_extent(&self) -> Vec3 {
        self.half_extent
    }

    pub fn overview(&self, viewport: Vec2) -> Camera {
        Camera::fitted(self.outline(), self.half_extent.length(), viewport)
    }

    pub fn top_down(&self, viewport: Vec2) -> Camera {
        Camera::top_down(self.outline(), self.half_extent.length(), viewport)
    }

    fn outline(&self) -> impl Iterator<Item = Vec3> {
        let low = self.local(self.floor.min);
        let high = self.local(self.floor.max);
        let corners = [low, low.with_x(high.x), low.with_y(high.y), high];
        self.points
            .iter()
            .map(|&[x, y, z, _]| Vec3::new(x, y, z))
            .chain(corners)
    }

    pub fn local(&self, point: DVec3) -> Vec3 {
        (point - self.origin).as_vec3()
    }

    pub fn pick(&self, camera: &Camera, viewport: Vec2, pixel: Vec2, reach: f32) -> Option<usize> {
        let (ray_origin, direction) = camera.ray(pixel, viewport);
        let mut best: Option<(f32, f32, usize)> = None;
        for (ordinal, block) in self.blocks.iter().enumerate() {
            let farthest = camera.depth_of(block.center) + block.radius;
            let allowance = match camera.projection() {
                Projection::Perspective if farthest <= 0.0 => continue,
                _ => camera.world_per_pixel(farthest, viewport) * reach,
            };
            let miss = (block.center - ray_origin).cross(direction).length();
            if miss - block.radius > allowance * 1.001 {
                continue;
            }
            let start = ordinal * BLOCK;
            let end = (start + BLOCK).min(self.points.len());
            for (offset, &[x, y, z, _]) in self.points[start..end].iter().enumerate() {
                let Some(projected) = camera.project(Vec3::new(x, y, z), viewport) else {
                    continue;
                };
                let distance = projected.position.distance(pixel);
                if distance > reach {
                    continue;
                }
                let candidate = (distance.floor(), projected.depth, start + offset);
                if best.is_none_or(|best| (candidate.0, candidate.1) < (best.0, best.1)) {
                    best = Some(candidate);
                }
            }
        }
        best.map(|(_, _, index)| index)
    }
}

impl Block {
    fn around(points: &[[f32; 4]]) -> Self {
        let position = |&[x, y, z, _]: &[f32; 4]| Vec3::new(x, y, z);
        let (min, max) = points
            .iter()
            .map(position)
            .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(min, max), point| {
                (min.min(point), max.max(point))
            });
        let center = (min + max) * 0.5;
        let radius = points
            .iter()
            .map(|point| position(point).distance(center))
            .fold(0.0, f32::max);
        Self { center, radius }
    }
}

impl Floor {
    fn below(min: DVec3, max: DVec3) -> Self {
        let extent = (max - min).truncate().max_element().max(1.0);
        let step = nice_step(extent / 8.0);
        let height = max.z - min.z;
        let is_datum = min.z >= 0.0 && min.z <= extent.max(height);
        let level = if is_datum {
            0.0
        } else {
            let step = nice_step((height * 0.25).max(extent * 0.05));
            (min.z / step - 0.25).floor() * step
        };
        let snap_down = |value: f64| (value / step - 0.25).floor() * step;
        let snap_up = |value: f64| (value / step + 0.25).ceil() * step;
        Self {
            min: DVec3::new(snap_down(min.x), snap_down(min.y), level),
            max: DVec3::new(snap_up(max.x), snap_up(max.y), level),
            is_datum,
        }
    }

    pub fn level(&self) -> f64 {
        self.min.z
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;
    use std::sync::Arc;

    use flightscope_core::{GapThreshold, JobControl, SAMPLE_FLIGHT, import};
    use proptest::prelude::*;

    use super::*;

    fn route(csv: &[u8]) -> Route {
        let log = import(csv, &JobControl::default()).unwrap();
        Route::new(&Flight::new(Arc::new(log), GapThreshold::default()))
    }

    fn from_rows(rows: &[(i64, [f64; 3])]) -> Route {
        let mut csv = "time_ms,east_m,north_m,altitude_m,speed_mps\n".to_owned();
        for (time, [east, north, altitude]) in rows {
            writeln!(csv, "{time},{east},{north},{altitude},0").unwrap();
        }
        route(csv.as_bytes())
    }

    fn kinds(route: &Route) -> Vec<u8> {
        route.markers.iter().map(|marker| marker[3] as u8).collect()
    }

    #[test]
    fn the_sample_route_breaks_once_and_marks_both_edges() {
        let route = route(SAMPLE_FLIGHT);
        let breaks: Vec<usize> = (0..route.points.len())
            .filter(|&index| route.points[index][3] == 0.0)
            .collect();
        assert_eq!(breaks, [200, 551]);
        assert_eq!(
            kinds(&route),
            [
                MarkerKind::LastValid as u8,
                MarkerKind::FirstRecovered as u8
            ]
        );
        assert_eq!(route.markers[0][..3], route.points[200][..3]);
        assert_eq!(route.markers[1][..3], route.points[201][..3]);
        assert!(route.floor.is_datum);
    }

    #[test]
    fn samples_between_two_gaps_stay_visible() {
        let rows = [(0, [0.0; 3]), (1000, [5.0; 3]), (2000, [9.0; 3])];
        let isolated = MarkerKind::Isolated as u8;
        let count = |route: &Route| {
            kinds(route)
                .iter()
                .filter(|&&kind| kind == isolated)
                .count()
        };
        assert_eq!(count(&from_rows(&rows)), 3);
        assert_eq!(count(&from_rows(&rows[..1])), 1);
        assert_eq!(kinds(&from_rows(&rows[..1])), [isolated]);
        assert!(from_rows(&[]).points.is_empty());
    }

    #[test]
    fn the_floor_sits_below_negative_and_distant_altitudes() {
        for altitude in [-40.0, 9_000.0, -1e9, 9e8] {
            let route = from_rows(&[
                (0, [0.0, 0.0, altitude]),
                (100, [50.0, 0.0, altitude + 5.0]),
            ]);
            assert!(route.floor.level() <= altitude, "{altitude}");
            assert!(!route.floor.is_datum);
            assert!(route.half_extent.is_finite());
        }
    }

    #[test]
    fn coordinates_far_from_the_datum_keep_centimetre_detail() {
        let route = from_rows(&[
            (0, [500_000.00, 4_000_000.00, 10.0]),
            (100, [500_000.01, 4_000_000.02, 10.0]),
        ]);
        let [a, b] = [route.points[0], route.points[1]];
        assert!((b[0] - a[0] - 0.01).abs() < 1e-4);
        assert!((b[1] - a[1] - 0.02).abs() < 1e-4);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn picking_matches_a_full_scan(
            points in prop::collection::vec(prop::array::uniform3(-50.0f64..50.0), 1..700),
            pixel in (0.0f32..900.0, 0.0f32..600.0),
            orbit in (-3.0f32..3.0, -1.0f32..1.0),
            zoom in 0.3f32..30.0,
            top in any::<bool>(),
        ) {
            let rows: Vec<_> = points
                .into_iter()
                .enumerate()
                .map(|(index, point)| (index as i64 * 100, point))
                .collect();
            let route = from_rows(&rows);
            let viewport = Vec2::new(900.0, 600.0);
            let mut camera = route.overview(viewport);
            camera.orbit(orbit.0, orbit.1);
            if top {
                camera = route.top_down(viewport);
            }
            camera.zoom(zoom);
            let pixel = Vec2::new(pixel.0, pixel.1);
            let reach = 14.0;
            let expected = route
                .points
                .iter()
                .enumerate()
                .filter_map(|(index, &[x, y, z, _])| {
                    let projected = camera.project(Vec3::new(x, y, z), viewport)?;
                    let distance = projected.position.distance(pixel);
                    (distance <= reach).then_some((distance.floor(), projected.depth, index))
                })
                .min_by(|a, b| a.partial_cmp(b).unwrap())
                .map(|(_, _, index)| index);
            prop_assert_eq!(route.pick(&camera, viewport, pixel, reach), expected);
        }
    }
}
