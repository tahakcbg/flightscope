use std::ops::Range;
use std::sync::Arc;

use flightscope_core::{Cancelled, Channel, Flight, FlightLog, JobControl, parallel};
use glam::{DVec3, Vec2, Vec3};

use crate::camera::{Camera, Lens, Projection, Side, Silhouette, SilhouetteBuilder};
use crate::detail::{ISOLATED, Level, PIECE_VERTICES, Pieces, Vertex, hides_repeats};
use crate::format::nice_step;
use crate::tree::Tree;

const SCAN_ROWS: usize = 1 << 16;

/// Multiplies the pixel error allowed for marks. Crowded ones merge into areas, so their edges may
/// be further off than a line.
const MARK_ERROR: f32 = 2.0;

const FEW_GAPS: usize = 48;

/// Vertices that the GPU skips faster than the CPU can tell whether they are visible.
const SMALL_RUN: u32 = 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Floor {
    pub min: DVec3,
    pub max: DVec3,
    pub is_datum: bool,
}

/// The parts of a route that do not depend on where its gaps are.
#[derive(Debug)]
struct Shape {
    log: Arc<FlightLog>,
    origin: DVec3,
    half_extent: Vec3,
    floor: Floor,
    tree: Tree,
    slanted: Silhouette,
    above: Silhouette,
}

#[derive(Debug)]
struct Outline {
    error: f32,
    hides_repeats: bool,
    starts: Vec<u32>,
}

#[derive(Debug)]
pub struct Route {
    shape: Arc<Shape>,
    lines: Vec<Outline>,
    marks: Vec<Outline>,
    mark_count: usize,
    has_lines: bool,
    has_lone_points: bool,
    is_sparse: bool,
    spacing: f32,
}

/// Vertices for the GPU, needed only until they are uploaded. The line at full detail is not
/// among them because it is written straight from the log.
#[derive(Debug, Default)]
pub struct Geometry {
    pub lines: Vec<Vec<Vertex>>,
    pub marks: Vec<Vec<Vertex>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Line,
    /// The line with every lap, however many lie on top of each other.
    Laps,
    Shadow,
    Marks,
}

/// Consecutive vertices to draw from one level of detail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub detail: usize,
    pub vertices: Range<u32>,
}

impl Route {
    pub fn new(flight: &Flight, control: &JobControl) -> Result<(Self, Geometry), Cancelled> {
        let shape = Arc::new(Shape::new(Arc::clone(flight.log()), control)?);
        Self::around(shape, flight, control)
    }

    pub fn with_gaps_of(
        &self,
        flight: &Flight,
        control: &JobControl,
    ) -> Result<(Self, Geometry), Cancelled> {
        Self::around(Arc::clone(&self.shape), flight, control)
    }

    fn around(
        shape: Arc<Shape>,
        flight: &Flight,
        control: &JobControl,
    ) -> Result<(Self, Geometry), Cancelled> {
        let extent = shape.half_extent.length() * 2.0;
        let mut geometry = Geometry::default();
        let outlines = |levels: Vec<Level>, vertices: &mut Vec<Vec<Vertex>>| {
            let outline = |level: Level| {
                vertices.push(level.vertices);
                Outline {
                    error: level.error,
                    hides_repeats: hides_repeats(level.error, extent),
                    starts: level.starts,
                }
            };
            levels.into_iter().map(outline).collect()
        };
        let pieces = shape.pieces(flight);
        let lines = outlines(pieces.line_levels(extent, control)?, &mut geometry.lines);
        let marks = pieces.mark_levels(extent, control)?;
        let mark_count = marks[0]
            .vertices
            .iter()
            .map(|mark| mark[3].count_ones() as usize)
            .sum();
        let has_lone_points = marks[0].vertices.iter().any(|mark| mark[3] & ISOLATED != 0);
        let marks = outlines(marks, &mut geometry.marks);
        let route = Self {
            has_lines: flight.gap_count() + 1 < flight.log().len(),
            has_lone_points,
            is_sparse: flight.gap_count() > FEW_GAPS && flight.gap_count() * 2 > flight.log().len(),
            spacing: shape.typical_spacing(),
            shape: Arc::clone(&shape),
            lines,
            marks,
            mark_count,
        };
        Ok((route, geometry))
    }

    pub fn len(&self) -> usize {
        self.shape.log.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn position(&self, sample: usize) -> Vec3 {
        self.shape.position(sample)
    }

    /// The number of line vertices at full detail, and a way to make each of them.
    pub fn every_vertex<'a>(
        &'a self,
        flight: &'a Flight,
    ) -> (usize, impl Fn(usize) -> Vertex + Sync + 'a) {
        let pieces = self.shape.pieces(flight);
        let count = pieces.order.len() * PIECE_VERTICES;
        (count, move |index| pieces.line_vertex(index))
    }

    pub fn has_lines(&self) -> bool {
        self.has_lines
    }

    /// Whether any sample has a gap on both sides.
    pub fn has_lone_points(&self) -> bool {
        self.has_lone_points
    }

    /// Whether more than half of the intervals are gaps, so that the route is mostly a cloud of
    /// points. Never true for a few gaps.
    pub fn is_sparse(&self) -> bool {
        self.is_sparse
    }

    /// The usual distance between samples that follow each other.
    pub fn spacing(&self) -> f32 {
        self.spacing
    }

    /// The line in order of time, and how far off it may be.
    pub fn trail(&self, flight: &Flight) -> (Vec<Vertex>, f32) {
        let extent = self.shape.half_extent.length() * 2.0;
        self.shape.pieces(flight).trail(extent)
    }

    /// How many symbols the marks consist of. One sample can carry up to three.
    pub fn mark_count(&self) -> usize {
        self.mark_count
    }

    pub fn floor(&self) -> &Floor {
        &self.shape.floor
    }

    pub fn origin(&self) -> DVec3 {
        self.shape.origin
    }

    pub fn half_extent(&self) -> Vec3 {
        self.shape.half_extent
    }

    pub fn overview(&self, viewport: Vec2) -> Camera {
        let radius = self.shape.half_extent.length();
        Camera::fitted(&self.shape.slanted, radius, viewport)
    }

    pub fn top_down(&self, viewport: Vec2) -> Camera {
        let radius = self.shape.half_extent.length();
        Camera::top_down(&self.shape.above, radius, viewport)
    }

    pub fn from_side(&self, side: Side, viewport: Vec2) -> Camera {
        Camera::from_side(side, self.shape.half_extent, viewport)
    }

    /// The largest displacement that stays below one pixel wherever the route is.
    pub fn hidden_error(&self, lens: &Lens) -> f32 {
        lens.hidden_error(self.shape.tree.nearest_depth(lens), 1.0)
    }

    pub fn local(&self, point: DVec3) -> Vec3 {
        (point - self.shape.origin).as_vec3()
    }

    /// Finds a recorded sample near a pixel. Where laps lie within the error of each other only
    /// the ones that are drawn can be found, which are the earliest.
    pub fn pick(&self, lens: &Lens, pixel: Vec2, reach: f32, pixel_error: f32) -> Option<usize> {
        let tree = &self.shape.tree;
        let nearest = tree.nearest_depth(lens);
        let details = [Layer::Line, Layer::Marks]
            .map(|layer| (layer, self.detail_for(layer, lens, nearest, pixel_error)));
        let is_present = |slots: Range<usize>| {
            details
                .iter()
                .any(|&(layer, detail)| !self.vertices_of(layer, detail, slots.clone()).is_empty())
        };
        tree.pick(lens, pixel, reach, is_present, |sample| {
            self.position(sample)
        })
    }

    fn detail_for(&self, layer: Layer, lens: &Lens, depth: f32, pixel_error: f32) -> usize {
        let allowed = match layer {
            Layer::Line | Layer::Laps | Layer::Shadow => lens.hidden_error(depth, pixel_error),
            Layer::Marks => lens.hidden_error(depth, pixel_error * MARK_ERROR),
        };
        let coarsest = |levels: &[Outline]| {
            levels.iter().rposition(|level| {
                level.error <= allowed && !(layer == Layer::Laps && level.hides_repeats)
            })
        };
        match layer {
            Layer::Line | Layer::Laps | Layer::Shadow => {
                coarsest(&self.lines).map_or(0, |level| level + 1)
            }
            Layer::Marks => coarsest(&self.marks).unwrap_or(0),
        }
    }

    /// What has to be drawn of a layer, simplified by no more than an error in pixels.
    pub fn visible(&self, layer: Layer, lens: &Lens, margin: f32, pixel_error: f32) -> Vec<Run> {
        let mut runs: Vec<Run> = Vec::new();
        if layer != Layer::Marks && !self.has_lines {
            return runs;
        }
        let floor = (layer == Layer::Shadow).then(|| self.local(self.floor().min).z);
        let detail_for = |depth| self.detail_for(layer, lens, depth, pixel_error);
        let is_small = |detail, slots| {
            let vertices = self.vertices_of(layer, detail, slots);
            vertices.end - vertices.start <= SMALL_RUN
        };
        let tree = &self.shape.tree;
        tree.visible(
            lens,
            floor,
            margin,
            detail_for,
            is_small,
            |detail, slots| {
                let vertices = self.vertices_of(layer, detail, slots);
                match runs.last_mut() {
                    Some(last) if last.detail == detail && last.vertices.end == vertices.start => {
                        last.vertices.end = vertices.end;
                    }
                    _ if vertices.is_empty() => {}
                    _ => runs.push(Run { detail, vertices }),
                }
            },
        );
        runs
    }

    fn vertices_of(&self, layer: Layer, detail: usize, slots: Range<usize>) -> Range<u32> {
        let outline = match (layer, detail.checked_sub(1)) {
            (Layer::Marks, _) => &self.marks[detail],
            (_, Some(level)) => &self.lines[level],
            (_, None) => {
                let [start, end] = [slots.start, slots.end].map(|slot| slot * PIECE_VERTICES);
                return start as u32..end as u32;
            }
        };
        outline.starts[slots.start]..outline.starts[slots.end]
    }

    /// The length on screen of the route between two places on it, or nothing if that takes
    /// more than a few samples to find out.
    pub fn pixels_between(&self, lens: &Lens, from: (u32, Vec3), to: (u32, Vec3)) -> Option<f32> {
        const MAX_SAMPLES: u32 = 64;
        let (from, to) = if from.0 <= to.0 {
            (from, to)
        } else {
            (to, from)
        };
        if to.0 - from.0 > MAX_SAMPLES {
            return None;
        }
        let between = (from.0 + 1..=to.0).map(|sample| self.position(sample as usize));
        let mut last = lens.project(from.1)?.position;
        let mut length = 0.0;
        for point in between.chain([to.1]) {
            let next = lens.project(point)?.position;
            length += last.distance(next);
            last = next;
        }
        Some(length)
    }
}

impl Shape {
    fn new(log: Arc<FlightLog>, control: &JobControl) -> Result<Self, Cancelled> {
        let ranges = || {
            (0..log.len())
                .step_by(SCAN_ROWS)
                .map(|start| start..log.len().min(start + SCAN_ROWS))
                .collect()
        };
        let wider = |(min, max): (DVec3, DVec3), (lower, higher): (DVec3, DVec3)| {
            (min.min(lower), max.max(higher))
        };
        let (min, max) = parallel::map(
            ranges(),
            || (),
            |(), range: Range<usize>| {
                range
                    .map(|sample| recorded(&log, sample))
                    .map(|point| (point, point))
                    .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), wider)
            },
        )
        .into_iter()
        .reduce(wider)
        .unwrap_or_default();
        let floor = Floor::below(min, max);
        let (low, high) = (min.min(floor.min), max.max(floor.max));
        let origin = (low + high) * 0.5;
        let half_extent = ((high - low) * 0.5).as_vec3();
        let position = |sample| local(&log, origin, sample);
        let tree = Tree::new(log.len(), half_extent, position, control)?;

        let reach = half_extent.length();
        let mut slanted =
            SilhouetteBuilder::new(&Camera::preset(Projection::Perspective, reach), reach);
        let mut above =
            SilhouetteBuilder::new(&Camera::preset(Projection::Orthographic, reach), reach);
        let (low, high) = (floor.min - origin, floor.max - origin);
        for corner in [low, low.with_x(high.x), low.with_y(high.y), high] {
            slanted.add(corner.as_vec3());
            above.add(corner.as_vec3());
        }
        let parts = parallel::map(
            ranges(),
            || (),
            |(), range: Range<usize>| {
                let mut part =
                    SilhouetteBuilder::new(&Camera::preset(Projection::Perspective, reach), reach);
                range.for_each(|sample| part.add(position(sample)));
                part
            },
        );
        parts.iter().for_each(|part| slanted.merge(part));
        Ok(Self {
            origin,
            half_extent,
            floor,
            tree,
            slanted: slanted.finish(),
            above: above.finish(),
            log,
        })
    }

    fn typical_spacing(&self) -> f32 {
        const PROBES: usize = 255;
        let last = self.log.len().saturating_sub(1);
        let mut steps: Vec<f32> = (0..last)
            .step_by((last / PROBES).max(1))
            .map(|sample| self.position(sample).distance(self.position(sample + 1)))
            .collect();
        steps.sort_unstable_by(f32::total_cmp);
        steps.get(steps.len() / 2).copied().unwrap_or(0.0)
    }

    fn position(&self, sample: usize) -> Vec3 {
        local(&self.log, self.origin, sample)
    }

    fn pieces<'a>(&'a self, flight: &'a Flight) -> Pieces<'a, impl Fn(usize) -> Vec3 + Sync> {
        Pieces {
            flight,
            order: self.tree.order(),
            groups: self.tree.groups(),
            position: |sample| self.position(sample),
        }
    }
}

fn recorded(log: &FlightLog, sample: usize) -> DVec3 {
    DVec3::new(
        log.channel(Channel::East)[sample],
        log.channel(Channel::North)[sample],
        log.channel(Channel::Altitude)[sample],
    )
}

fn local(log: &FlightLog, origin: DVec3, sample: usize) -> Vec3 {
    (recorded(log, sample) - origin).as_vec3()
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
    use crate::detail::{FIRST_RECOVERED, LAST_VALID, point_of};
    use crate::tree::PIECE;

    const VIEWPORT: Vec2 = Vec2::new(900.0, 600.0);

    struct Built {
        flight: Flight,
        route: Route,
        geometry: Geometry,
    }

    fn build(csv: &[u8]) -> Built {
        let control = JobControl::default();
        let log = import(csv, &control).unwrap();
        let flight = Flight::new(Arc::new(log), GapThreshold::default());
        let (route, geometry) = Route::new(&flight, &control).unwrap();
        Built {
            flight,
            route,
            geometry,
        }
    }

    fn from_rows(rows: &[(i64, [f64; 3])]) -> Built {
        let mut csv = "time_ms,east_m,north_m,altitude_m,speed_mps\n".to_owned();
        for (time, [east, north, altitude]) in rows {
            writeln!(csv, "{time},{east},{north},{altitude},0").unwrap();
        }
        build(csv.as_bytes())
    }

    fn kinds(built: &Built) -> Vec<u32> {
        built.geometry.marks[0].iter().map(|mark| mark[3]).collect()
    }

    fn drawn(route: &Route, layer: Layer, camera: &Camera, pixel_error: f32) -> Vec<Run> {
        route.visible(layer, &camera.lens(VIEWPORT), 0.0, pixel_error)
    }

    #[test]
    fn the_sample_route_breaks_once_and_marks_both_edges() {
        let built = build(SAMPLE_FLIGHT);
        let (count, vertex) = built.route.every_vertex(&built.flight);
        let mut breaks: Vec<usize> = (0..count)
            .filter(|index| index % PIECE_VERTICES < PIECE)
            .map(vertex)
            .filter(|vertex| vertex[3] & 1 == 0)
            .map(|vertex| vertex[3] as usize >> 1)
            .collect();
        breaks.sort_unstable();
        breaks.dedup();
        assert_eq!(breaks, [200, 551]);
        assert_eq!(built.geometry.marks[0].len(), 2);
        for (kind, sample) in [(LAST_VALID, 200), (FIRST_RECOVERED, 201)] {
            let mark = built.geometry.marks[0].iter().find(|mark| mark[3] == kind);
            assert_eq!(point_of(mark.unwrap()), built.route.position(sample));
        }
        assert!(built.route.floor().is_datum);
    }

    #[test]
    fn samples_between_two_gaps_carry_every_mark_that_applies() {
        let rows = [(0, [0.0; 3]), (1000, [5.0; 3]), (2000, [9.0; 3])];
        let built = from_rows(&rows);
        assert_eq!(
            kinds(&built),
            [
                LAST_VALID | ISOLATED,
                LAST_VALID | FIRST_RECOVERED | ISOLATED,
                FIRST_RECOVERED | ISOLATED,
            ]
        );
        assert_eq!(built.route.mark_count(), 7);
        assert!(!built.route.has_lines());
        assert_eq!(kinds(&from_rows(&rows[..1])), [ISOLATED]);

        let empty = from_rows(&[]);
        let camera = empty.route.overview(VIEWPORT);
        assert!(empty.route.is_empty() && kinds(&empty).is_empty());
        for layer in [Layer::Line, Layer::Shadow, Layer::Marks] {
            assert!(drawn(&empty.route, layer, &camera, 0.5).is_empty());
        }
    }

    #[test]
    fn a_whole_route_is_drawn_once_without_seams() {
        let rows: Vec<_> = (0..9_000)
            .map(|step| {
                let (north, east) = (f64::from(step) * 0.01).sin_cos();
                (i64::from(step) * 100, [east * 50.0, north * 50.0, 3.0])
            })
            .collect();
        let built = from_rows(&rows);
        let mut camera = built.route.top_down(VIEWPORT);
        let (count, _) = built.route.every_vertex(&built.flight);
        let everything = drawn(&built.route, Layer::Line, &camera, 0.0);
        assert_eq!(
            everything,
            [Run {
                detail: 0,
                vertices: 0..count as u32
            }]
        );
        let simplified = drawn(&built.route, Layer::Line, &camera, 0.5);
        assert_eq!(simplified.len(), 1);
        let level = &built.geometry.lines[simplified[0].detail - 1];
        assert_eq!(simplified[0].vertices, 0..level.len() as u32);
        assert!(level.len() < 4_500, "{}", level.len());

        camera.zoom(60.0);
        camera.pan(Vec2::new(-20_000.0, 0.0), VIEWPORT);
        for layer in [Layer::Line, Layer::Shadow, Layer::Marks] {
            assert!(drawn(&built.route, layer, &camera, 0.5).is_empty());
        }
    }

    #[test]
    fn the_floor_sits_below_negative_and_distant_altitudes() {
        for altitude in [-40.0, 9_000.0, -1e9, 9e8] {
            let route = from_rows(&[
                (0, [0.0, 0.0, altitude]),
                (100, [50.0, 0.0, altitude + 5.0]),
            ])
            .route;
            assert!(route.floor().level() <= altitude, "{altitude}");
            assert!(!route.floor().is_datum);
            assert!(route.half_extent().is_finite());
        }
    }

    #[test]
    fn coordinates_far_from_the_datum_keep_centimetre_detail() {
        let route = from_rows(&[
            (0, [500_000.00, 4_000_000.00, 10.0]),
            (100, [500_000.01, 4_000_000.02, 10.0]),
        ])
        .route;
        let [a, b] = [route.position(0), route.position(1)];
        assert!((b.x - a.x - 0.01).abs() < 1e-4);
        assert!((b.y - a.y - 0.02).abs() < 1e-4);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn searches_match_a_full_scan(
            points in prop::collection::vec(prop::array::uniform3(-50.0f64..50.0), 2..2_500),
            spread in prop_oneof![Just(1.0), Just(0.01), Just(0.0)],
            pixel in (0.0f32..900.0, 0.0f32..600.0),
            orbit in (-3.0f32..3.0, -1.0f32..1.0),
            zoom in 0.3f32..400.0,
            top in any::<bool>(),
        ) {
            let mut at = [0.0; 3];
            let rows: Vec<_> = points
                .into_iter()
                .enumerate()
                .map(|(index, step)| {
                    for (at, step) in at.iter_mut().zip(step) {
                        *at = if spread == 1.0 { step } else { *at + step * spread };
                    }
                    (index as i64 * 100, at)
                })
                .collect();
            let route = from_rows(&rows).route;
            let mut camera = route.overview(VIEWPORT);
            camera.orbit(orbit.0, orbit.1);
            if top {
                camera = route.top_down(VIEWPORT);
            }
            camera.zoom(zoom);
            let lens = camera.lens(VIEWPORT);
            let pixel = Vec2::new(pixel.0, pixel.1);
            let reach = 14.0;
            let expected = (0..route.len())
                .filter_map(|index| {
                    let projected = lens.project(route.position(index))?;
                    let distance = projected.position.distance(pixel);
                    (distance <= reach).then_some((distance.floor(), projected.depth, index))
                })
                .min_by(|a, b| a.partial_cmp(b).unwrap())
                .map(|(_, _, index)| index);
            prop_assert_eq!(route.pick(&lens, pixel, reach, 0.0), expected);

            let flight = Flight::new(Arc::clone(&route.shape.log), GapThreshold::default());
            let (_, vertex) = route.every_vertex(&flight);
            let runs = route.visible(Layer::Line, &lens, 0.0, 0.0);
            prop_assert!(runs.windows(2).all(|pair| pair[0].vertices.end < pair[1].vertices.start));
            let mut is_drawn = vec![false; route.len()];
            for index in runs.into_iter().flat_map(|run| run.vertices) {
                is_drawn[vertex(index as usize)[3] as usize >> 1] = true;
            }
            for (index, is_drawn) in is_drawn.into_iter().enumerate() {
                let is_on_screen = lens.project(route.position(index)).is_some_and(|at| {
                    at.position.cmpge(Vec2::ZERO).all() && at.position.cmple(VIEWPORT).all()
                });
                prop_assert!(is_drawn || !is_on_screen, "sample {index}");
            }
        }

        #[test]
        fn simplified_routes_stay_within_half_a_pixel(
            seed in 0u32..1_000,
            orbit in (-3.0f32..3.0, -1.0f32..1.0),
            zoom in 1.0f32..60.0,
        ) {
            let rows: Vec<_> = (0..12_000)
                .map(|step| {
                    let turn = f64::from(step) * 0.003 + f64::from(seed);
                    let wobble = (turn * 7.3).sin() * 4.0;
                    let point = [turn.cos() * 80.0 + wobble, (turn * 1.7).sin() * 50.0, wobble + 9.0];
                    (i64::from(step) * 100, point)
                })
                .collect();
            let built = from_rows(&rows);
            let mut camera = built.route.overview(VIEWPORT);
            camera.orbit(orbit.0, orbit.1);
            camera.zoom(zoom);
            let lens = camera.lens(VIEWPORT);
            for run in built.route.visible(Layer::Line, &lens, 0.0, 0.5) {
                let Some(level) = run.detail.checked_sub(1) else {
                    continue;
                };
                let vertices = &built.geometry.lines[level];
                let range = run.vertices.start as usize..run.vertices.end as usize;
                for pair in vertices[range].windows(2).filter(|pair| pair[0][3] & 1 == 1) {
                    let ends = [&pair[0], &pair[1]].map(|vertex| lens.project(point_of(vertex)));
                    let [Some(from), Some(to)] = ends.map(|end| end.map(|end| end.position)) else {
                        continue;
                    };
                    for sample in pair[0][3] >> 1..pair[1][3] >> 1 {
                        let Some(at) = lens.project(built.route.position(sample as usize)) else {
                            continue;
                        };
                        let is_on_screen = at.position.cmpge(Vec2::ZERO).all()
                            && at.position.cmple(VIEWPORT).all();
                        let along = to - from;
                        let share = ((at.position - from).dot(along)
                            / along.length_squared().max(1e-9))
                        .clamp(0.0, 1.0);
                        let miss = at.position.distance(from + along * share);
                        prop_assert!(!is_on_screen || miss < 0.52, "{miss} at {sample}");
                    }
                }
            }
        }
    }
}
