use std::ops::Range;

use flightscope_core::{Cancelled, Flight, JobControl, parallel};
use glam::Vec3;

use crate::tree::PIECE;

/// Vertices of a piece at full detail, which repeats the first sample of the next piece.
pub const PIECE_VERTICES: usize = PIECE + 1;

const MIN_VERTICES: usize = 4_096;
const LEVELS: usize = 9;
const COARSEST: f32 = 1.0 / 512.0;

/// Repeated parts of the line are left out from this level on. Finer levels are only used close
/// up, where few pieces are on screen.
const FIRST_COVERED: usize = 4;
const FIRST_THINNED: usize = 3;

/// Something may be hidden by an equal thing this many times the error away, which over all
/// levels adds up to twice as much. At the usual half pixel that is less than a line is wide.
const COVER: f32 = 2.0;

/// The bits of three coordinates and a tag, as the shaders read them.
pub type Vertex = [u32; 4];

pub const LAST_VALID: u32 = 1;
pub const FIRST_RECOVERED: u32 = 2;
pub const ISOLATED: u32 = 4;

fn vertex(point: Vec3, tag: u32) -> Vertex {
    [point.x.to_bits(), point.y.to_bits(), point.z.to_bits(), tag]
}

pub fn point_of(&[x, y, z, _]: &Vertex) -> Vec3 {
    Vec3::new(f32::from_bits(x), f32::from_bits(y), f32::from_bits(z))
}

/// A line vertex carries its sample and whether the line goes on to the next vertex.
fn line_vertex(corner: &Corner) -> Vertex {
    let tag = (corner.sample as u32) << 1 | u32::from(corner.is_connected);
    vertex(corner.point, tag)
}

/// The error allowed at every level, in metres, for a scene of a certain size.
fn tolerances(extent: f32) -> [f32; LEVELS] {
    std::array::from_fn(|level| extent * COARSEST / (1 << (LEVELS - 1 - level)) as f32)
}

/// Whether a level with this error leaves out repeated parts of the line.
pub fn hides_repeats(error: f32, extent: f32) -> bool {
    error >= tolerances(extent)[FIRST_COVERED]
}

/// A route cut into pieces. Those of one group are close together, so what hides what can be
/// found out for every group on its own.
#[derive(Clone, Copy)]
pub struct Pieces<'a, P> {
    pub flight: &'a Flight,
    pub order: &'a [u32],
    pub groups: &'a [Range<usize>],
    pub position: P,
}

/// One level of detail, with the first vertex of every piece and the end of the last one.
#[derive(Debug)]
pub struct Level {
    pub error: f32,
    pub starts: Vec<u32>,
    pub vertices: Vec<Vertex>,
}

#[derive(Default)]
struct Part {
    ends: Vec<u32>,
    vertices: Vec<Vertex>,
}

impl Part {
    fn end_piece(&mut self) {
        self.ends.push(self.vertices.len() as u32);
    }

    fn range(&self, index: usize) -> Range<usize> {
        let start = index.checked_sub(1).map_or(0, |before| self.ends[before]);
        start as usize..self.ends[index] as usize
    }

    fn piece(&self, index: usize) -> &[Vertex] {
        &self.vertices[self.range(index)]
    }
}

type Parts = [Part; LEVELS];

/// Joins the levels that have no more than a share of the vertices of the next finer one.
fn joined(groups: Vec<Parts>, extent: f32, first: usize, full: usize, share: f32) -> Vec<Level> {
    let mut levels: [Vec<Part>; LEVELS] = Default::default();
    for parts in groups {
        for (level, part) in levels.iter_mut().zip(parts) {
            level.push(part);
        }
    }
    let mut finer = full;
    let mut kept = Vec::new();
    for (parts, error) in levels.into_iter().zip(tolerances(extent)).skip(first) {
        let count = parts.iter().map(|part| part.vertices.len()).sum();
        if count as f32 <= finer as f32 * share {
            finer = count;
            kept.push(Level::joined(error, count, parts));
        }
    }
    kept
}

impl Level {
    fn joined(error: f32, count: usize, parts: Vec<Part>) -> Self {
        let mut level = Self {
            error,
            starts: vec![0],
            vertices: Vec::with_capacity(count),
        };
        for part in parts {
            let base = level.vertices.len() as u32;
            level.vertices.extend_from_slice(&part.vertices);
            level.starts.extend(part.ends.iter().map(|end| base + end));
        }
        level
    }
}

#[derive(Clone, Copy)]
struct Corner {
    point: Vec3,
    sample: usize,
    is_connected: bool,
}

impl<P: Fn(usize) -> Vec3 + Sync> Pieces<'_, P> {
    fn len(&self) -> usize {
        self.flight.log().len()
    }

    fn samples(&self, slot: usize) -> Range<usize> {
        let first = self.order[slot] as usize * PIECE;
        first..self.len().min(first + PIECE)
    }

    /// The vertices of the line at full detail, a fixed number for every piece.
    pub fn line_vertex(&self, index: usize) -> Vertex {
        let first = self.samples(index / PIECE_VERTICES).start;
        let offset = index % PIECE_VERTICES;
        let sample = (first + offset).min(self.len() - 1);
        line_vertex(&Corner {
            point: (self.position)(sample),
            sample,
            is_connected: offset < PIECE && self.flight.is_connected(sample),
        })
    }

    /// Simplified versions of the route line, from fine to coarse.
    pub fn line_levels(&self, extent: f32, control: &JobControl) -> Result<Vec<Level>, Cancelled> {
        if self.len() < MIN_VERTICES || self.flight.gap_count() + 1 == self.len() {
            return Ok(Vec::new());
        }
        let tolerances = tolerances(extent);
        let groups = parallel::map(
            self.groups.to_vec(),
            <(CellSet, Vec<Corner>)>::default,
            |(cells, corners), slots| {
                let mut parts = Parts::default();
                for slot in slots.clone() {
                    if control.is_cancelled() {
                        return parts;
                    }
                    self.simplify_piece(slot, &tolerances, corners, &mut parts);
                }
                self.hide_covered(slots, &tolerances, cells, &mut parts);
                parts
            },
        );
        control.checkpoint()?;
        Ok(joined(groups, extent, 0, self.len(), 0.5))
    }

    fn simplify_piece(
        &self,
        slot: usize,
        tolerances: &[f32; LEVELS],
        corners: &mut Vec<Corner>,
        parts: &mut Parts,
    ) {
        let samples = self.samples(slot);
        corners.clear();
        corners.extend(
            (samples.start..self.len().min(samples.end + 1)).map(|sample| Corner {
                point: (self.position)(sample),
                sample,
                is_connected: samples.contains(&sample) && self.flight.is_connected(sample),
            }),
        );
        let mut coarser = corners.clone();
        for (part, &tolerance) in parts.iter_mut().zip(tolerances) {
            if coarser.len() > 2 {
                coarser.clone_from(corners);
                simplify(&mut coarser, tolerance);
            }
            push_connected(&coarser, &mut part.vertices);
            part.end_piece();
        }
    }

    /// The simplified line in order of time with every lap, and how far off it may be.
    pub fn trail(&self, extent: f32) -> (Vec<Vertex>, f32) {
        const SAMPLES: usize = 1 << 14;
        let error = tolerances(extent)[FIRST_COVERED];
        let last = self.len().saturating_sub(1);
        let parts = parallel::map(
            (0..last).step_by(SAMPLES).collect(),
            Vec::new,
            |corners, start: usize| {
                let end = last.min(start + SAMPLES);
                corners.clear();
                corners.extend((start..=end).map(|sample| Corner {
                    point: (self.position)(sample),
                    sample,
                    is_connected: sample < end && self.flight.is_connected(sample),
                }));
                simplify(corners, error);
                let mut vertices = Vec::new();
                push_connected(corners, &mut vertices);
                vertices
            },
        );
        (parts.concat(), error)
    }

    /// Removes every stretch between two corners that stays within `COVER` times the error of
    /// earlier ones that remain. The first of several laps is kept, so that a place looks flown
    /// from its first visit on.
    fn hide_covered(
        &self,
        slots: Range<usize>,
        tolerances: &[f32; LEVELS],
        cells: &mut CellSet,
        parts: &mut Parts,
    ) {
        let mut by_time: Vec<usize> = (0..slots.len()).collect();
        by_time.sort_unstable_by_key(|&index| self.order[slots.start + index]);
        for (part, &tolerance) in parts.iter_mut().zip(tolerances).skip(FIRST_COVERED) {
            hide_repeats(part, &by_time, Grid::new(tolerance * COVER), cells);
            by_time.retain(|&index| !part.piece(index).is_empty());
        }
    }

    /// The samples beside gaps, with every way each of them has to be marked, and thinned
    /// versions. Of equal marks that share a cell only the one drawn last is kept, which covers
    /// the others.
    pub fn mark_levels(&self, extent: f32, control: &JobControl) -> Result<Vec<Level>, Cancelled> {
        let tolerances = tolerances(extent);
        let is_small = self.flight.gap_count() < MIN_VERTICES;
        let groups = parallel::map(self.groups.to_vec(), CellSet::default, |cells, slots| {
            let mut every = Part::default();
            let mut parts = Parts::default();
            for slot in slots.clone() {
                if control.is_cancelled() {
                    break;
                }
                self.mark_piece(slot, &mut every.vertices);
                every.end_piece();
            }
            if is_small || every.ends.len() < slots.len() {
                return (every, parts);
            }
            let mut finer = &every;
            let levels = parts.iter_mut().zip(tolerances);
            for (part, tolerance) in levels.skip(FIRST_THINNED) {
                *part = thinned(finer, Grid::new(tolerance * COVER), cells);
                finer = part;
            }
            (every, parts)
        });
        control.checkpoint()?;
        let (every, parts): (Vec<Part>, Vec<Parts>) = groups.into_iter().unzip();
        let count = every.iter().map(|part| part.vertices.len()).sum();
        let mut levels = vec![Level::joined(0.0, count, every)];
        if !is_small {
            levels.extend(joined(parts, extent, FIRST_THINNED, count, 0.75));
        }
        Ok(levels)
    }

    fn mark_piece(&self, slot: usize, marks: &mut Vec<Vertex>) {
        let samples = self.samples(slot);
        let mut follows = samples.start > 0 && self.flight.is_connected(samples.start - 1);
        for sample in samples {
            let leads = self.flight.is_connected(sample);
            let when = |applies, kind| if applies { kind } else { 0 };
            let kinds = when(!leads && sample + 1 < self.len(), LAST_VALID)
                | when(!follows && sample > 0, FIRST_RECOVERED)
                | when(!leads && !follows, ISOLATED);
            if kinds != 0 {
                marks.push(vertex((self.position)(sample), kinds));
            }
            follows = leads;
        }
    }
}

fn push_connected(corners: &[Corner], vertices: &mut Vec<Vertex>) {
    let mut follows = false;
    for corner in corners {
        if corner.is_connected || follows {
            vertices.push(line_vertex(corner));
        }
        follows = corner.is_connected;
    }
}

/// Keeps the stretches that reach a cell no earlier one does, unless that is true of most of
/// them. Pieces that are not listed are emptied.
fn hide_repeats(part: &mut Part, by_time: &[usize], grid: Grid, cells: &mut CellSet) {
    cells.clear();
    let enough = (by_time.len() / 4).max(256);
    let mut is_new = vec![false; part.vertices.len()];
    let (mut kept, mut seen) = (0, 0);
    for (tried, &index) in by_time.iter().enumerate() {
        if tried >= enough && kept * 4 > seen * 3 {
            is_new.fill(true);
            break;
        }
        let range = part.range(index);
        let stretches = part.vertices[range.clone()].windows(2);
        for (is_new, pair) in is_new[range].iter_mut().zip(stretches) {
            for cell in grid.along(pair) {
                *is_new |= cells.insert(cell);
            }
            kept += usize::from(*is_new);
            seen += (pair[0][3] & 1) as usize;
        }
    }
    let mut is_listed = vec![false; part.ends.len()];
    by_time.iter().for_each(|&index| is_listed[index] = true);
    let mut remaining = Part::default();
    for (index, is_listed) in is_listed.into_iter().enumerate() {
        let mut follows = false;
        for at in part.range(index).filter(|_| is_listed) {
            let [x, y, z, tag] = part.vertices[at];
            let leads = is_new[at] && tag & 1 == 1;
            if leads || follows {
                remaining
                    .vertices
                    .push([x, y, z, tag & !1 | u32::from(leads)]);
            }
            follows = leads;
        }
        remaining.end_piece();
    }
    *part = remaining;
}

fn thinned(finer: &Part, grid: Grid, cells: &mut CellSet) -> Part {
    cells.clear();
    let mut is_kept = vec![false; finer.vertices.len()];
    for (mark, is_kept) in finer.vertices.iter().zip(&mut is_kept).rev() {
        *is_kept = cells.insert(grid.cell(point_of(mark)) << 3 | u64::from(mark[3]));
    }
    let mut part = Part::default();
    let mut start = 0;
    for &end in &finer.ends {
        let range = start as usize..end as usize;
        let marks = finer.vertices[range.clone()].iter().zip(&is_kept[range]);
        part.vertices
            .extend(marks.filter(|(_, kept)| **kept).map(|(mark, _)| *mark));
        part.end_piece();
        start = end;
    }
    part
}

/// Drops corners that lie within a tolerance of the line between the remaining ones. The first
/// and last corner stay, and so do both ends of every gap.
fn simplify(corners: &mut Vec<Corner>, tolerance: f32) {
    let last = corners.len() - 1;
    let mut kept = 1;
    let mut start = 0;
    while start < last {
        let mut end = start + 1;
        while corners[start].is_connected
            && corners[end].is_connected
            && end < last
            && is_close(&corners[start..=end + 1], tolerance)
        {
            end += 1;
        }
        corners[kept] = corners[end];
        kept += 1;
        start = end;
    }
    corners.truncate(kept);
}

fn is_close(corners: &[Corner], tolerance: f32) -> bool {
    let [first, between @ .., last] = corners else {
        return true;
    };
    let along = last.point - first.point;
    let scale = along.length_squared().max(f32::MIN_POSITIVE).recip();
    between.iter().all(|corner| {
        let offset = corner.point - first.point;
        let share = (offset.dot(along) * scale).clamp(0.0, 1.0);
        (offset - along * share).length_squared() <= tolerance * tolerance
    })
}

/// Cubes whose diagonal is a given length.
#[derive(Clone, Copy)]
struct Grid {
    cells_per_metre: f32,
}

impl Grid {
    fn new(diagonal: f32) -> Self {
        Self {
            cells_per_metre: 3.0_f32.sqrt() / diagonal.max(f32::MIN_POSITIVE),
        }
    }

    /// Numbers repeat only after 65536 cells, which is wider than any group.
    fn cell(self, point: Vec3) -> u64 {
        let cell = (point * self.cells_per_metre).floor().as_ivec3().as_uvec3() & 0xffff;
        u64::from(cell.x) << 32 | u64::from(cell.y) << 16 | u64::from(cell.z)
    }

    /// The cells at steps of at most one cell along the connected parts of a line.
    fn along(self, vertices: &[Vertex]) -> impl Iterator<Item = u64> {
        vertices
            .windows(2)
            .filter(|pair| pair[0][3] & 1 == 1)
            .flat_map(move |pair| {
                let (from, to) = (point_of(&pair[0]), point_of(&pair[1]));
                let steps = (from.distance(to) * self.cells_per_metre).ceil().max(1.0);
                let step = (to - from) / steps;
                (0..=steps as u32).map(move |index| self.cell(from + step * index as f32))
            })
    }
}

/// A set of numbers of up to 51 bits that fits into a processor cache and is emptied at no cost.
/// Once it is crowded it forgets new numbers, which only means that less is hidden.
struct CellSet {
    slots: Vec<u64>,
    round: u64,
    len: usize,
}

impl Default for CellSet {
    fn default() -> Self {
        Self {
            slots: vec![0; Self::SLOTS],
            round: 1,
            len: 0,
        }
    }
}

impl CellSet {
    const SLOTS: usize = 1 << 17;
    const KEY_BITS: u32 = 51;

    fn clear(&mut self) {
        self.len = 0;
        self.round += 1;
        if self.round >> (u64::BITS - Self::KEY_BITS) != 0 {
            self.slots.fill(0);
            self.round = 1;
        }
    }

    /// Whether the number was not there before.
    fn insert(&mut self, key: u64) -> bool {
        let entry = self.round << Self::KEY_BITS | key;
        let mut slot = key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 47;
        loop {
            let found = &mut self.slots[slot as usize % Self::SLOTS];
            if *found == entry {
                return false;
            }
            if *found >> Self::KEY_BITS != self.round {
                if self.len < Self::SLOTS / 2 {
                    *found = entry;
                    self.len += 1;
                }
                return true;
            }
            slot += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;
    use std::sync::Arc;

    use flightscope_core::{GapThreshold, import};
    use proptest::prelude::*;

    use super::*;

    const EXTENT: f32 = 400.0;

    struct Path {
        flight: Flight,
        order: Vec<u32>,
        groups: Vec<Range<usize>>,
        points: Vec<Vec3>,
    }

    fn piece(level: &Level, slot: usize) -> &[Vertex] {
        &level.vertices[level.starts[slot] as usize..level.starts[slot + 1] as usize]
    }

    impl Path {
        fn new(points: Vec<Vec3>, is_connected: impl Fn(usize) -> bool) -> Self {
            let mut csv = "time_ms,east_m,north_m,altitude_m,speed_mps\n".to_owned();
            let mut time = 0;
            for sample in 0..points.len() {
                writeln!(csv, "{time},0,0,0,0").unwrap();
                time += if is_connected(sample) { 100 } else { 9_000 };
            }
            let log = import(csv.as_bytes(), &JobControl::default()).unwrap();
            let pieces = points.len().div_ceil(PIECE);
            Self {
                flight: Flight::new(Arc::new(log), GapThreshold::default()),
                order: (0..pieces as u32).rev().collect(),
                groups: vec![0..pieces / 3, pieces / 3..pieces],
                points,
            }
        }

        fn pieces(&self) -> Pieces<'_, impl Fn(usize) -> Vec3 + Sync> {
            Pieces {
                flight: &self.flight,
                order: &self.order,
                groups: &self.groups,
                position: |sample| self.points[sample],
            }
        }

        fn lines(&self) -> Vec<Level> {
            self.pieces()
                .line_levels(EXTENT, &JobControl::default())
                .unwrap()
        }

        fn marks(&self) -> (Level, Vec<Level>) {
            let mut levels = self
                .pieces()
                .mark_levels(EXTENT, &JobControl::default())
                .unwrap();
            (levels.remove(0), levels)
        }

        /// Every connected sample has to lie near a line that is still there.
        fn check_lines(&self) {
            let mut previous = self.points.len();
            for level in self.lines() {
                assert!(level.vertices.len() * 2 <= previous);
                assert_eq!(level.starts.len(), self.order.len() + 1);
                previous = level.vertices.len();
                let mut segments = Vec::new();
                for slot in 0..self.order.len() {
                    let vertices = piece(&level, slot);
                    assert!(vertices.last().is_none_or(|last| last[3] & 1 == 0));
                    for pair in vertices.windows(2) {
                        let [start, end] =
                            [&pair[0], &pair[1]].map(|vertex| vertex[3] as usize >> 1);
                        assert_eq!(start / PIECE, self.order[slot] as usize);
                        assert_eq!(point_of(&pair[0]), self.points[start]);
                        if pair[0][3] & 1 == 1 {
                            let mut samples = start..end;
                            assert!(samples.all(|sample| self.flight.is_connected(sample)));
                            segments.push((self.points[start], self.points[end]));
                        }
                    }
                }
                let connected = (0..self.points.len()).filter(|&at| self.flight.is_connected(at));
                for sample in connected.step_by(11) {
                    let nearest = segments
                        .iter()
                        .map(|&(start, end)| {
                            let (offset, along) = (self.points[sample] - start, end - start);
                            let share = offset.dot(along) / along.length_squared().max(1e-20);
                            offset.distance(along * share.clamp(0.0, 1.0))
                        })
                        .fold(f32::INFINITY, f32::min);
                    assert!(
                        nearest <= level.error * (COVER * 2.0 + 1.0),
                        "{nearest} of {}",
                        level.error
                    );
                }
            }
        }
    }

    fn circling(count: usize, noise: f32) -> Path {
        let point = |sample: usize| {
            let (sin, cos) = (sample as f32 * 0.01).sin_cos();
            let radius = 1.0 + noise * (sample as f32 * 7.77).sin();
            Vec3::new(cos * 100.0 * radius, sin * 70.0 * radius, sin * 8.0)
        };
        Path::new((0..count).map(point).collect(), |sample| {
            sample % 1_000 != 999
        })
    }

    #[test]
    fn levels_shrink_and_stay_within_their_error() {
        let path = circling(20_000, 0.0);
        path.check_lines();
        assert!(path.lines().last().unwrap().vertices.len() < 20_000 / 5);
    }

    #[test]
    fn repeated_laps_are_drawn_once() {
        let path = circling(100_000, 0.02);
        path.check_lines();
        let levels = path.lines();
        assert!(levels.last().unwrap().vertices.len() < 100_000 / 25);
        assert!(!piece(levels.last().unwrap(), path.order.len() - 1).is_empty());
    }

    #[test]
    fn a_shortcut_between_places_seen_before_is_still_drawn() {
        let corners = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]
            .map(|(east, north)| Vec3::new(east, north, 0.0));
        let mut points: Vec<Vec3> = (0..12_800)
            .map(|sample| {
                let side = sample / 100 % 4;
                let share = (sample % 100) as f32 / 100.0;
                corners[side].lerp(corners[(side + 1) % 4], share)
            })
            .collect();
        points.extend([corners[0], corners[2]]);
        let shortcut = points.len() - 2;
        let levels = Path::new(points, |_| true).lines();
        assert!(levels.len() > 1);
        for level in levels {
            assert!(
                level
                    .vertices
                    .iter()
                    .any(|vertex| { vertex[3] == (shortcut as u32) << 1 | 1 })
            );
        }
    }

    #[test]
    fn short_and_broken_routes_need_no_levels() {
        assert!(circling(100, 0.0).lines().is_empty());
        let broken = Path::new(vec![Vec3::ZERO; 5_000], |_| false);
        assert!(broken.lines().is_empty());
        let (all, thinned) = broken.marks();
        assert_eq!(all.vertices.len(), 5_000);
        assert_eq!(thinned[0].vertices.len(), 4);
    }

    #[test]
    fn a_cancelled_build_stops() {
        let path = circling(20_000, 0.0);
        let control = JobControl::default();
        control.cancel();
        assert!(path.pieces().line_levels(EXTENT, &control).is_err());
        assert!(path.pieces().mark_levels(EXTENT, &control).is_err());
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(16))]

        #[test]
        fn random_walks_stay_within_their_error(
            steps in prop::collection::vec(
                (-1.0_f32..1.0, -1.0_f32..1.0, prop::bool::weighted(0.98)),
                MIN_VERTICES..6_000,
            ),
            scale in prop_oneof![Just(1.0_f32), Just(0.02)],
        ) {
            let mut at = Vec3::ZERO;
            let points = steps
                .iter()
                .map(|&(east, north, _)| {
                    at += Vec3::new(east, north, east * north) * scale;
                    at
                })
                .collect();
            Path::new(points, |sample| steps[sample].2).check_lines();
        }

        #[test]
        fn thinned_marks_leave_an_equal_one_nearby(
            steps in prop::collection::vec((-1.0_f32..1.0, -1.0_f32..1.0, any::<bool>()), 9_000),
        ) {
            let mut at = Vec3::ZERO;
            let points: Vec<Vec3> = steps
                .iter()
                .map(|&(east, north, _)| {
                    at = (at + Vec3::new(east, north, 0.0)).clamp(Vec3::splat(-9.0), Vec3::splat(9.0));
                    at
                })
                .collect();
            let (all, thinned) = Path::new(points, |sample| steps[sample].2).marks();
            for level in thinned {
                prop_assert_eq!(*level.starts.last().unwrap() as usize, level.vertices.len());
                prop_assert_eq!(level.vertices.last(), all.vertices.last());
                for mark in all.vertices.iter().step_by(37) {
                    let nearest = level
                        .vertices
                        .iter()
                        .filter(|kept| kept[3] == mark[3])
                        .map(|kept| point_of(kept).distance(point_of(mark)))
                        .fold(f32::INFINITY, f32::min);
                    prop_assert!(nearest <= level.error * COVER * 2.0, "{nearest}");
                }
            }
        }
    }
}
