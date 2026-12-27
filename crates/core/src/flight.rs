use std::num::NonZeroU64;
use std::sync::Arc;

use crate::log::{FlightLog, Sample};
use crate::parallel;

const SCAN_ROWS: usize = 1 << 16;
const SHORT_INTERVALS: usize = 4096;
const MIN_REGULAR_INTERVALS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GapThreshold(NonZeroU64);

impl GapThreshold {
    pub const DEFAULT_MS: u64 = 500;

    pub const fn from_millis(ms: u64) -> Option<Self> {
        match NonZeroU64::new(ms) {
            Some(ms) => Some(Self(ms)),
            None => None,
        }
    }

    pub const fn as_millis(self) -> u64 {
        self.0.get()
    }
}

impl Default for GapThreshold {
    fn default() -> Self {
        Self(NonZeroU64::MIN.saturating_add(Self::DEFAULT_MS - 1))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    pub left: usize,
    pub left_ms: i64,
    pub right_ms: i64,
}

impl Gap {
    pub fn duration_ms(&self) -> u64 {
        self.left_ms.abs_diff(self.right_ms)
    }

    pub fn midpoint_ms(&self) -> i64 {
        self.left_ms.saturating_add_unsigned(self.duration_ms() / 2)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    Empty,
    BeforeStart,
    AfterEnd,
    Observed { index: usize },
    Between { left: usize },
    Gap { left: usize },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Estimate {
    Observed(Sample),
    Interpolated(Sample),
    Unknown,
}

/// Mean velocity between recorded positions. It says where the aircraft went, not where it faced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Travel {
    pub east_mps: f64,
    pub north_mps: f64,
    pub up_mps: f64,
    has_track: bool,
    has_direction: bool,
}

impl Travel {
    const SLOWEST_MPS: f64 = 0.3;

    /// Degrees clockwise from north, unless it hardly moves over the ground or turns back.
    pub fn track_deg(&self) -> Option<f64> {
        let track = self.east_mps.atan2(self.north_mps).to_degrees();
        self.has_track.then_some(track.rem_euclid(360.0))
    }

    /// East, north and up, unless it hardly moves or turns back.
    pub fn direction(&self) -> Option<[f64; 3]> {
        let velocity = [self.east_mps, self.north_mps, self.up_mps];
        self.has_direction.then_some(velocity)
    }

    fn between(from: &Sample, to: &Sample) -> Self {
        let seconds = from.time_ms.abs_diff(to.time_ms) as f64 / 1000.0;
        let east_mps = (to.east_m - from.east_m) / seconds;
        let north_mps = (to.north_m - from.north_m) / seconds;
        let up_mps = (to.altitude_m - from.altitude_m) / seconds;
        let ground_mps = east_mps.hypot(north_mps);
        Self {
            east_mps,
            north_mps,
            up_mps,
            has_track: ground_mps >= Self::SLOWEST_MPS,
            has_direction: ground_mps.hypot(up_mps) >= Self::SLOWEST_MPS,
        }
    }

    /// The travel past a sample, given that before and after it.
    fn past(self, before: &Self, after: &Self) -> Self {
        let over_ground = before.east_mps * after.east_mps + before.north_mps * after.north_mps;
        let in_space = over_ground + before.up_mps * after.up_mps;
        Self {
            has_track: self.has_track && over_ground > 0.0,
            has_direction: self.has_direction && in_space > 0.0,
            ..self
        }
    }
}

#[derive(Debug)]
pub struct Flight {
    log: Arc<FlightLog>,
    threshold: GapThreshold,
    gap_lefts: Vec<u32>,
    median_interval_ms: Option<u64>,
    regular_interval_ms: Option<u64>,
}

impl Flight {
    pub fn new(log: Arc<FlightLog>, threshold: GapThreshold) -> Self {
        let intervals = Intervals::of(log.times(), threshold);
        let connected = intervals.count - intervals.gap_lefts.len();
        Self {
            median_interval_ms: intervals.nth(intervals.count / 2),
            regular_interval_ms: intervals.regular(connected),
            gap_lefts: intervals.gap_lefts,
            log,
            threshold,
        }
    }

    pub fn log(&self) -> &Arc<FlightLog> {
        &self.log
    }

    pub fn threshold(&self) -> GapThreshold {
        self.threshold
    }

    /// The median over all intervals, gaps included. An even count takes the upper middle one.
    pub fn median_interval_ms(&self) -> Option<u64> {
        self.median_interval_ms
    }

    /// The median connected interval, if the middle three quarters lie within 25% of it.
    pub fn regular_interval_ms(&self) -> Option<u64> {
        self.regular_interval_ms
    }

    /// Two and a half typical intervals, if the threshold is so short that it turns at least half
    /// of all intervals into gaps.
    pub fn suggested_threshold(&self) -> Option<GapThreshold> {
        let typical = self.median_interval_ms?;
        if typical <= self.threshold.as_millis() {
            return None;
        }
        let wanted = typical
            .saturating_mul(2)
            .saturating_add(typical.div_ceil(2));
        let rounding = 10_u64.pow(wanted.ilog10().saturating_sub(1));
        GapThreshold::from_millis(wanted.div_ceil(rounding).saturating_mul(rounding))
    }

    pub fn gap_count(&self) -> usize {
        self.gap_lefts.len()
    }

    pub fn gap_lefts(&self) -> &[u32] {
        &self.gap_lefts
    }

    pub fn gap(&self, ordinal: usize) -> Option<Gap> {
        let left = *self.gap_lefts.get(ordinal)? as usize;
        let times = self.log.times();
        Some(Gap {
            left,
            left_ms: times[left],
            right_ms: times[left + 1],
        })
    }

    pub fn missing_samples(&self, gap: &Gap) -> Option<u64> {
        let nominal = self.regular_interval_ms?;
        let duration = gap.duration_ms();
        let intervals = duration / nominal + u64::from(duration % nominal >= nominal.div_ceil(2));
        Some(intervals.saturating_sub(1))
    }

    pub fn is_connected(&self, left: usize) -> bool {
        let times = self.log.times();
        left + 1 < times.len()
            && times[left].abs_diff(times[left + 1]) <= self.threshold.as_millis()
    }

    pub fn locate(&self, time_ms: i64) -> Reading {
        let times = self.log.times();
        let Some((first, last)) = self.log.bounds() else {
            return Reading::Empty;
        };
        if time_ms < first {
            return Reading::BeforeStart;
        }
        if time_ms > last {
            return Reading::AfterEnd;
        }
        let left = self.log.count_through(time_ms) - 1;
        if times[left] == time_ms {
            Reading::Observed { index: left }
        } else if self.is_connected(left) {
            Reading::Between { left }
        } else {
            Reading::Gap { left }
        }
    }

    pub fn estimate(&self, time_ms: i64) -> Estimate {
        match self.locate(time_ms) {
            Reading::Observed { index } => Estimate::Observed(self.log.sample(index)),
            Reading::Between { left } => {
                let from = self.log.sample(left);
                let to = self.log.sample(left + 1);
                Estimate::Interpolated(interpolate(&from, &to, time_ms))
            }
            Reading::Empty | Reading::BeforeStart | Reading::AfterEnd | Reading::Gap { .. } => {
                Estimate::Unknown
            }
        }
    }

    /// The velocity at a time, from the samples on both sides that are connected to it.
    pub fn travel(&self, time_ms: i64) -> Option<Travel> {
        let sample = |index| self.log.sample(index);
        match self.locate(time_ms) {
            Reading::Between { left } => Some(Travel::between(&sample(left), &sample(left + 1))),
            Reading::Observed { index } => {
                let at = sample(index);
                let before = index.checked_sub(1).filter(|&left| self.is_connected(left));
                let before = before.map(sample);
                let after = self.is_connected(index).then(|| sample(index + 1));
                match (before, after) {
                    (Some(before), Some(after)) => Some(Travel::between(&before, &after).past(
                        &Travel::between(&before, &at),
                        &Travel::between(&at, &after),
                    )),
                    (Some(before), None) => Some(Travel::between(&before, &at)),
                    (None, Some(after)) => Some(Travel::between(&at, &after)),
                    (None, None) => None,
                }
            }
            Reading::Empty | Reading::BeforeStart | Reading::AfterEnd | Reading::Gap { .. } => None,
        }
    }

    /// The interpolated value of one column strictly between two connected samples.
    pub fn value_between(&self, values: &[f64], time_ms: i64) -> Option<f64> {
        let Reading::Between { left } = self.locate(time_ms) else {
            return None;
        };
        let times = self.log.times();
        let share = share_between(times[left], times[left + 1], time_ms);
        Some(mix(values[left], values[left + 1], share))
    }

    pub fn last_sample_at_or_before(&self, time_ms: i64) -> Option<usize> {
        self.log.count_through(time_ms).checked_sub(1)
    }

    pub fn first_sample_after(&self, time_ms: i64) -> Option<usize> {
        let index = self.log.count_through(time_ms);
        (index < self.log.len()).then_some(index)
    }

    pub fn last_sample_before(&self, time_ms: i64) -> Option<usize> {
        self.log.count_before(time_ms).checked_sub(1)
    }

    pub fn next_gap(&self, time_ms: i64) -> Option<Gap> {
        let times = self.log.times();
        let ordinal = self
            .gap_lefts
            .partition_point(|&left| times[left as usize] < time_ms);
        self.gap(ordinal)
    }

    pub fn previous_gap(&self, time_ms: i64) -> Option<Gap> {
        let times = self.log.times();
        let ordinal = self
            .gap_lefts
            .partition_point(|&left| times[left as usize + 1] <= time_ms)
            .checked_sub(1)?;
        self.gap(ordinal)
    }
}

struct Intervals<'a> {
    times: &'a [i64],
    count: usize,
    gap_lefts: Vec<u32>,
    short: Vec<usize>,
}

impl<'a> Intervals<'a> {
    fn of(times: &'a [i64], threshold: GapThreshold) -> Self {
        let count = times.len().saturating_sub(1);
        let starts = (0..count).step_by(SCAN_ROWS).collect();
        let parts = parallel::map(
            starts,
            || (),
            |(), start| {
                let mut gap_lefts = Vec::new();
                let mut short = vec![0; SHORT_INTERVALS];
                let end = times.len().min(start + SCAN_ROWS + 1);
                for (left, pair) in (start as u32..).zip(times[start..end].windows(2)) {
                    let interval = pair[0].abs_diff(pair[1]);
                    if interval > threshold.as_millis() {
                        gap_lefts.push(left);
                    }
                    if let Some(count) = short.get_mut(interval as usize) {
                        *count += 1;
                    }
                }
                (gap_lefts, short)
            },
        );
        let mut intervals = Self {
            times,
            count,
            gap_lefts: Vec::with_capacity(parts.iter().map(|(lefts, _)| lefts.len()).sum()),
            short: vec![0; SHORT_INTERVALS],
        };
        for (gap_lefts, short) in parts {
            intervals.gap_lefts.extend(gap_lefts);
            for (total, count) in intervals.short.iter_mut().zip(short) {
                *total += count;
            }
        }
        intervals
    }

    /// The interval that would be at `rank` if all of them were sorted.
    fn nth(&self, rank: usize) -> Option<u64> {
        if rank >= self.count {
            return None;
        }
        let mut below = 0;
        for (interval, &count) in self.short.iter().enumerate() {
            below += count;
            if rank < below {
                return Some(interval as u64);
            }
        }
        let mut long: Vec<u64> = self
            .times
            .windows(2)
            .map(|pair| pair[0].abs_diff(pair[1]))
            .filter(|&interval| interval >= SHORT_INTERVALS as u64)
            .collect();
        Some(*long.select_nth_unstable(rank - below).1)
    }

    fn regular(&self, connected: usize) -> Option<u64> {
        if connected < MIN_REGULAR_INTERVALS {
            return None;
        }
        let tail = connected / 8;
        let median = self.nth(connected / 2)?;
        let low = self.nth(tail)?;
        let high = self.nth(connected - 1 - tail)?;
        let tolerance = median / 4;
        (median - low <= tolerance && high - median <= tolerance).then_some(median)
    }
}

fn share_between(from_ms: i64, to_ms: i64, time_ms: i64) -> f64 {
    from_ms.abs_diff(time_ms) as f64 / from_ms.abs_diff(to_ms) as f64
}

fn mix(from: f64, to: f64, share: f64) -> f64 {
    from + (to - from) * share
}

fn interpolate(from: &Sample, to: &Sample, time_ms: i64) -> Sample {
    let share = share_between(from.time_ms, to.time_ms, time_ms);
    Sample {
        time_ms,
        east_m: mix(from.east_m, to.east_m, share),
        north_m: mix(from.north_m, to.north_m, share),
        altitude_m: mix(from.altitude_m, to.altitude_m, share),
        speed_mps: mix(from.speed_mps, to.speed_mps, share),
    }
}
