use std::ops::Range;

use flightscope_core::{Cancelled, JobControl, parallel};
use glam::{Vec2, Vec3};

use crate::camera::{Lens, Visibility};

const FANOUT: usize = 4;
const TASK_PIECES: usize = 512;

/// The upper bits of a place in the order that all pieces of a group have in common.
const GROUP_BITS: u32 = 9;
const MAX_GROUP: usize = 1 << 12;

/// A piece is a run of this many consecutive samples and the line on to the next one.
pub const PIECE: usize = 32;

#[derive(Clone, Copy, Debug)]
pub struct Sphere {
    pub center: Vec3,
    pub radius: f32,
}

/// The pieces of a route sorted by place instead of time, so that laps over the same ground lie
/// next to each other. Each level holds spheres around four of the spheres below it.
#[derive(Debug)]
pub struct Tree {
    order: Vec<u32>,
    groups: Vec<Range<usize>>,
    levels: Vec<Vec<Sphere>>,
    len: usize,
}

#[derive(Clone, Copy)]
struct Entry<B> {
    level: usize,
    index: usize,
    bound: B,
}

impl Sphere {
    const ROUNDING: f32 = 1.000_002;

    fn around_points(points: impl Iterator<Item = Vec3> + Clone) -> Self {
        let (min, max) = points
            .clone()
            .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(min, max), point| {
                (min.min(point), max.max(point))
            });
        let center = (min + max) * 0.5;
        let reach = points.map(|point| point.distance(center));
        Self {
            center,
            radius: reach.fold(0.0, f32::max) * Self::ROUNDING,
        }
    }

    fn around_spheres(spheres: &[Self]) -> Self {
        let (min, max) = spheres.iter().fold(
            (Vec3::INFINITY, Vec3::NEG_INFINITY),
            |(min, max), sphere| {
                (
                    min.min(sphere.center - sphere.radius),
                    max.max(sphere.center + sphere.radius),
                )
            },
        );
        let center = (min + max) * 0.5;
        let reach = spheres
            .iter()
            .map(|sphere| sphere.center.distance(center) + sphere.radius);
        Self {
            center,
            radius: reach.fold(0.0, f32::max) * Self::ROUNDING,
        }
    }
}

impl Tree {
    pub fn new(
        len: usize,
        half_extent: Vec3,
        position: impl Fn(usize) -> Vec3 + Sync,
        control: &JobControl,
    ) -> Result<Self, Cancelled> {
        let count = len.div_ceil(PIECE);
        let cells = half_extent.max(Vec3::splat(f32::MIN_POSITIVE)).recip() * 511.0;
        let parts = parallel::map(
            (0..count).step_by(TASK_PIECES).collect(),
            || (),
            |(), first| {
                let mut spheres = Vec::with_capacity(TASK_PIECES);
                let mut keys = Vec::with_capacity(TASK_PIECES);
                if control.is_cancelled() {
                    return (spheres, keys);
                }
                for piece in first..count.min(first + TASK_PIECES) {
                    let samples = piece * PIECE..len.min((piece + 1) * PIECE + 1);
                    let sphere = Sphere::around_points(samples.map(&position));
                    let cell = (sphere.center * cells + 512.0).as_uvec3().to_array();
                    keys.push(u64::from(interleaved(cell)) << 32 | piece as u64);
                    spheres.push(sphere);
                }
                keys.sort_unstable();
                (spheres, keys)
            },
        );
        control.checkpoint()?;
        let mut spheres = Vec::with_capacity(count);
        let mut keys = Vec::with_capacity(count);
        for (part, part_keys) in parts {
            spheres.extend(part);
            keys.extend(part_keys);
        }
        keys.sort();
        let mut groups = Vec::new();
        let mut start = 0;
        for group in keys.chunk_by(|a, b| a >> (62 - GROUP_BITS) == b >> (62 - GROUP_BITS)) {
            let end = start + group.len();
            groups.extend(
                (start..end)
                    .step_by(MAX_GROUP)
                    .map(|at| at..end.min(at + MAX_GROUP)),
            );
            start = end;
        }
        let order: Vec<u32> = keys.into_iter().map(|key| key as u32).collect();
        let mut levels: Vec<Vec<Sphere>> =
            vec![order.iter().map(|&piece| spheres[piece as usize]).collect()];
        while let Some(finer) = levels.last()
            && finer.len() > 1
        {
            levels.push(finer.chunks(FANOUT).map(Sphere::around_spheres).collect());
        }
        Ok(Self {
            order,
            groups,
            levels,
            len,
        })
    }

    /// The piece at every place of the sorted order.
    pub fn order(&self) -> &[u32] {
        &self.order
    }

    /// Neighbours in the sorted order that are close to each other.
    pub fn groups(&self) -> &[Range<usize>] {
        &self.groups
    }

    fn slots(&self, level: usize, index: usize) -> Range<usize> {
        let width = FANOUT.pow(level as u32);
        index * width..self.order.len().min((index + 1) * width)
    }

    fn samples(&self, slot: usize) -> Range<usize> {
        let first = self.order[slot] as usize * PIECE;
        first..self.len.min(first + PIECE)
    }

    /// Depth-first search that enters the child with the smallest bound first and skips every
    /// run whose bound is no longer accepted.
    fn search<B: Copy + PartialOrd>(
        &self,
        is_present: impl Fn(Range<usize>) -> bool,
        bound: impl Fn(&Sphere) -> Option<B>,
        mut visit: impl FnMut(Range<usize>, &mut Option<B>),
    ) {
        let mut best = None;
        let mut pending = Vec::with_capacity(64);
        let root = self.levels.len() - 1;
        let push = |pending: &mut Vec<Entry<B>>, level: usize, indices: Range<usize>| {
            let first = pending.len();
            pending.extend(indices.filter_map(|index| {
                let bound = bound(&self.levels[level][index])?;
                if !is_present(self.slots(level, index)) {
                    return None;
                }
                Some(Entry {
                    level,
                    index,
                    bound,
                })
            }));
            pending[first..].sort_unstable_by(|a, b| {
                b.bound
                    .partial_cmp(&a.bound)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        };
        push(&mut pending, root, 0..self.levels[root].len());
        while let Some(entry) = pending.pop() {
            if best.is_some_and(|best| entry.bound > best) {
                continue;
            }
            if let Some(level) = entry.level.checked_sub(1) {
                let first = entry.index * FANOUT;
                let end = self.levels[level].len().min(first + FANOUT);
                push(&mut pending, level, first..end);
            } else {
                visit(self.samples(entry.index), &mut best);
            }
        }
    }

    /// The sample nearest to a pixel in whole pixels, then nearest to the eye, then earliest,
    /// among the pieces that are present.
    pub fn pick(
        &self,
        lens: &Lens,
        pixel: Vec2,
        reach: f32,
        is_present: impl Fn(Range<usize>) -> bool,
        position: impl Fn(usize) -> Vec3,
    ) -> Option<usize> {
        let (eye, direction) = lens.ray(pixel);
        let mut found = None;
        self.search(
            is_present,
            |sphere| {
                let rounding = (eye.length() + sphere.center.length()) * 1e-6;
                let radius = sphere.radius + rounding;
                let depth = lens.depth_of(sphere.center);
                if lens.is_behind(depth + radius) {
                    return None;
                }
                let miss = (sphere.center - eye).cross(direction).length() - radius;
                let distance = miss / lens.world_per_pixel(depth + radius) - 0.01;
                (distance <= reach).then_some((distance.max(0.0).floor(), depth - radius))
            },
            |samples, best| {
                for index in samples {
                    let Some(projected) = lens.project(position(index)) else {
                        continue;
                    };
                    let distance = projected.position.distance(pixel);
                    if distance > reach {
                        continue;
                    }
                    let candidate = (distance.floor(), projected.depth, index);
                    if found.is_none_or(|found| candidate < found) {
                        found = Some(candidate);
                        *best = Some((candidate.0, candidate.1));
                    }
                }
            },
        );
        found.map(|(_, _, index)| index)
    }

    pub fn nearest_depth(&self, lens: &Lens) -> f32 {
        let root = self.levels.last().and_then(|level| level.first());
        root.map_or(0.0, |sphere| lens.depth_of(sphere.center) - sphere.radius)
    }

    /// Reports ranges of places in the sorted order that can appear on screen, each with a level
    /// of detail fine enough for its nearest point. Small ranges are not narrowed down further.
    pub fn visible(
        &self,
        lens: &Lens,
        flattened_to: Option<f32>,
        margin: f32,
        detail_for: impl Fn(f32) -> usize,
        is_small: impl Fn(usize, Range<usize>) -> bool,
        mut report: impl FnMut(usize, Range<usize>),
    ) {
        let root = self.levels.len() - 1;
        let mut pending: Vec<(usize, usize)> = (0..self.levels[root].len())
            .map(|index| (root, index))
            .collect();
        while let Some((level, index)) = pending.pop() {
            let mut sphere = self.levels[level][index];
            if let Some(height) = flattened_to {
                sphere.center.z = height;
            }
            let visibility = lens.visibility(&sphere, margin);
            if visibility == Visibility::Hidden {
                continue;
            }
            let depth = lens.depth_of(sphere.center);
            let detail = detail_for(depth - sphere.radius);
            let is_uniform =
                visibility == Visibility::Whole && detail_for(depth + sphere.radius) <= detail + 1;
            let slots = self.slots(level, index);
            if level == 0 || is_uniform || is_small(detail, slots.clone()) {
                report(detail, slots);
            } else {
                let first = index * FANOUT;
                let end = self.levels[level - 1].len().min(first + FANOUT);
                pending.extend((first..end).rev().map(|child| (level - 1, child)));
            }
        }
    }
}

/// Alternates the bits of three numbers below 1024, which keeps near places near in the order.
fn interleaved(cell: [u32; 3]) -> u32 {
    cell.into_iter().fold(0, |mixed, axis| {
        let mut bits = axis.min(1023);
        bits = (bits | bits << 16) & 0x0300_00ff;
        bits = (bits | bits << 8) & 0x0300_f00f;
        bits = (bits | bits << 4) & 0x030c_30c3;
        bits = (bits | bits << 2) & 0x0924_9249;
        mixed << 1 | bits
    })
}
