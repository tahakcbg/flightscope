use std::num::NonZeroU64;
use std::sync::Arc;

use crate::log::{FlightLog, Sample};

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

#[derive(Debug)]
pub struct Flight {
    log: Arc<FlightLog>,
    threshold: GapThreshold,
    gap_lefts: Vec<u32>,
    nominal_interval_ms: Option<u64>,
}

impl Flight {
    pub fn new(log: Arc<FlightLog>, threshold: GapThreshold) -> Self {
        let times = log.times();
        let gap_lefts = times
            .windows(2)
            .enumerate()
            .filter(|(_, pair)| pair[0].abs_diff(pair[1]) > threshold.as_millis())
            .map(|(left, _)| left as u32)
            .collect();
        let nominal_interval_ms = median_interval(times);
        Self {
            log,
            threshold,
            gap_lefts,
            nominal_interval_ms,
        }
    }

    pub fn log(&self) -> &Arc<FlightLog> {
        &self.log
    }

    pub fn threshold(&self) -> GapThreshold {
        self.threshold
    }

    pub fn nominal_interval_ms(&self) -> Option<u64> {
        self.nominal_interval_ms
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
        let nominal = self.nominal_interval_ms?;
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
        let left = times.partition_point(|&t| t <= time_ms) - 1;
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

    pub fn last_sample_at_or_before(&self, time_ms: i64) -> Option<usize> {
        self.log
            .times()
            .partition_point(|&t| t <= time_ms)
            .checked_sub(1)
    }

    pub fn first_sample_after(&self, time_ms: i64) -> Option<usize> {
        let index = self.log.times().partition_point(|&t| t <= time_ms);
        (index < self.log.len()).then_some(index)
    }

    pub fn last_sample_before(&self, time_ms: i64) -> Option<usize> {
        self.log
            .times()
            .partition_point(|&t| t < time_ms)
            .checked_sub(1)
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

fn median_interval(times: &[i64]) -> Option<u64> {
    let mut intervals: Vec<u64> = times
        .windows(2)
        .map(|pair| pair[0].abs_diff(pair[1]))
        .collect();
    if intervals.is_empty() {
        return None;
    }
    let middle = intervals.len() / 2;
    Some(*intervals.select_nth_unstable(middle).1)
}

fn interpolate(from: &Sample, to: &Sample, time_ms: i64) -> Sample {
    let elapsed = from.time_ms.abs_diff(time_ms) as f64;
    let fraction = elapsed / from.time_ms.abs_diff(to.time_ms) as f64;
    let mix = |a: f64, b: f64| a + (b - a) * fraction;
    Sample {
        time_ms,
        east_m: mix(from.east_m, to.east_m),
        north_m: mix(from.north_m, to.north_m),
        altitude_m: mix(from.altitude_m, to.altitude_m),
        speed_mps: mix(from.speed_mps, to.speed_mps),
    }
}
