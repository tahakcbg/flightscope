use glam::Vec3;

const MIN_POINTS: usize = 4_096;
const WINDOW: usize = 32;
const TOLERANCES: [f32; 3] = [1.0 / 16_384.0, 1.0 / 4_096.0, 1.0 / 1_024.0];

#[derive(Debug)]
pub struct Detail {
    pub error: f32,
    pub points: Vec<[f32; 4]>,
    pub samples: Vec<u32>,
}

impl Detail {
    pub fn levels(points: &[[f32; 4]], extent: f32) -> Vec<Self> {
        let mut levels: Vec<Self> = Vec::new();
        if points.len() < MIN_POINTS {
            return levels;
        }
        for tolerance in TOLERANCES.map(|share| share * extent) {
            let next = match levels.last() {
                None => Self::simplify(points, |index| index as u32, 0.0, tolerance),
                Some(finer) => Self::simplify(
                    &finer.points,
                    |index| finer.samples[index],
                    finer.error,
                    tolerance,
                ),
            };
            levels.push(next);
        }
        levels
    }

    fn simplify(
        points: &[[f32; 4]],
        sample_of: impl Fn(usize) -> u32,
        error: f32,
        tolerance: f32,
    ) -> Self {
        let mut level = Self {
            error: error + tolerance,
            points: Vec::new(),
            samples: Vec::new(),
        };
        let mut start = 0;
        while start < points.len() {
            level.points.push(points[start]);
            level.samples.push(sample_of(start));
            start = segment_end(points, start, tolerance);
        }
        level
    }

    pub fn progress(&self, points: &[[f32; 4]], played: u32) -> Progress {
        let reached = self.samples.partition_point(|&sample| sample <= played);
        let Some(segment) = reached.checked_sub(1) else {
            return Progress::default();
        };
        let share = match (
            self.points.get(segment),
            self.points.get(segment + 1),
            points.get(played as usize),
        ) {
            (Some(start), Some(end), Some(reached)) => {
                share_along(position(reached), position(start), position(end))
            }
            _ => 0.0,
        };
        Progress {
            segments: segment as u32,
            share,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    pub segments: u32,
    pub share: f32,
}

fn position(&[x, y, z, _]: &[f32; 4]) -> Vec3 {
    Vec3::new(x, y, z)
}

fn share_along(point: Vec3, start: Vec3, end: Vec3) -> f32 {
    let along = end - start;
    let length_squared = along.length_squared();
    if length_squared > 0.0 {
        ((point - start).dot(along) / length_squared).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn segment_end(points: &[[f32; 4]], start: usize, tolerance: f32) -> usize {
    let is_connected = |index: usize| points[index][3] > 0.5;
    let mut end = start + 1;
    while is_connected(start)
        && end - start < WINDOW
        && end + 1 < points.len()
        && is_connected(end)
        && is_close(&points[start..=end + 1], tolerance)
    {
        end += 1;
    }
    end
}

fn is_close(points: &[[f32; 4]], tolerance: f32) -> bool {
    let [first, between @ .., last] = points else {
        return true;
    };
    let (start, end) = (position(first), position(last));
    between.iter().map(position).all(|point| {
        let nearest = start + (end - start) * share_along(point, start, end);
        point.distance_squared(nearest) <= tolerance * tolerance
    })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn check(points: &[[f32; 4]], extent: f32) {
        for level in Detail::levels(points, extent) {
            assert_eq!(level.samples.first(), Some(&0));
            assert_eq!(level.samples.last(), Some(&(points.len() as u32 - 1)));
            assert_eq!(level.points.len(), level.samples.len());
            for (ordinal, pair) in level.samples.windows(2).enumerate() {
                let (start, end) = (pair[0] as usize, pair[1] as usize);
                assert!(start < end);
                assert_eq!(level.points[ordinal], points[start]);
                if points[start..end].iter().any(|point| point[3] < 0.5) {
                    assert_eq!(end, start + 1, "a segment crosses a gap");
                }
                let slack = level.error + extent * 1e-6;
                assert!(is_close(&points[start..=end], slack));
            }
        }
    }

    fn circling(count: usize) -> Vec<[f32; 4]> {
        (0..count)
            .map(|index| {
                let (sin, cos) = (index as f32 * 0.01).sin_cos();
                let is_connected = index % 1_000 != 999 && index + 1 != count;
                [
                    cos * 100.0,
                    sin * 70.0,
                    sin * 8.0,
                    f32::from(u8::from(is_connected)),
                ]
            })
            .collect()
    }

    #[test]
    fn levels_shrink_and_stay_within_their_error() {
        let points = circling(20_000);
        check(&points, 250.0);
        let sizes: Vec<usize> = Detail::levels(&points, 250.0)
            .iter()
            .map(|level| level.points.len())
            .collect();
        assert!(sizes[0] < points.len() * 2 / 3, "{sizes:?}");
        assert!(sizes[2] < points.len() / 8, "{sizes:?}");
        assert!(sizes.is_sorted_by(|finer, coarser| finer > coarser));
    }

    #[test]
    fn short_routes_need_no_levels() {
        assert!(Detail::levels(&circling(100), 250.0).is_empty());
    }

    #[test]
    fn progress_ends_beside_the_played_sample() {
        let points = circling(5_000);
        for level in Detail::levels(&points, 250.0) {
            for played in (0..4_999).step_by(7) {
                let progress = level.progress(&points, played);
                let segment = progress.segments as usize;
                assert!(level.samples[segment] <= played && played <= level.samples[segment + 1]);
                let (start, end) = (&level.points[segment], &level.points[segment + 1]);
                let reached = position(start).lerp(position(end), progress.share);
                let miss = reached.distance(position(&points[played as usize]));
                assert!(miss <= level.error * 1.01, "{miss} at {played}");
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(24))]

        #[test]
        fn random_walks_stay_within_their_error(
            steps in prop::collection::vec((-1.0_f32..1.0, -1.0_f32..1.0, prop::bool::weighted(0.98)), MIN_POINTS..5_000)
        ) {
            let mut at = Vec3::ZERO;
            let points: Vec<[f32; 4]> = steps
                .iter()
                .map(|&(east, north, is_connected)| {
                    at += Vec3::new(east, north, east * north);
                    [at.x, at.y, at.z, f32::from(u8::from(is_connected))]
                })
                .collect();
            check(&points, 400.0);
        }
    }
}
