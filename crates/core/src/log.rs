use std::path::{Path, PathBuf};
use std::{mem, thread};

pub const HEADER: [&str; 5] = ["time_ms", "east_m", "north_m", "altitude_m", "speed_mps"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    East,
    North,
    Altitude,
    Speed,
}

impl Channel {
    pub const ALL: [Self; 4] = [Self::East, Self::North, Self::Altitude, Self::Speed];

    pub const fn column_name(self) -> &'static str {
        HEADER[self as usize + 1]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub time_ms: i64,
    pub east_m: f64,
    pub north_m: f64,
    pub altitude_m: f64,
    pub speed_mps: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeAnomalyKind {
    Reversal,
    Duplicate { kept_line: u32 },
    Conflict { kept_line: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeAnomaly {
    pub time_ms: i64,
    pub line: u32,
    pub kind: TimeAnomalyKind,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportReport {
    pub input_rows: usize,
    pub duplicate_rows: usize,
    pub conflicting_rows: usize,
    pub time_reversals: usize,
    pub unterminated: bool,
    pub anomalies: Vec<TimeAnomaly>,
}

impl ImportReport {
    pub const MAX_LISTED_ANOMALIES: usize = 10_000;

    pub fn anomaly_count(&self) -> usize {
        self.duplicate_rows + self.conflicting_rows + self.time_reversals
    }

    pub(crate) fn record(&mut self, anomaly: TimeAnomaly) {
        match anomaly.kind {
            TimeAnomalyKind::Reversal => self.time_reversals += 1,
            TimeAnomalyKind::Duplicate { .. } => self.duplicate_rows += 1,
            TimeAnomalyKind::Conflict { .. } => self.conflicting_rows += 1,
        }
        if self.anomalies.len() < Self::MAX_LISTED_ANOMALIES {
            self.anomalies.push(anomaly);
        }
    }
}

#[derive(Debug, Default)]
pub struct FlightLog {
    pub(crate) times: Vec<i64>,
    pub(crate) channels: [Vec<f64>; 4],
    pub(crate) lines: Vec<u32>,
    pub(crate) report: ImportReport,
    pub(crate) source: Option<PathBuf>,
}

impl FlightLog {
    pub fn len(&self) -> usize {
        self.times.len()
    }

    pub fn is_empty(&self) -> bool {
        self.times.is_empty()
    }

    pub fn times(&self) -> &[i64] {
        &self.times
    }

    pub fn channel(&self, channel: Channel) -> &[f64] {
        &self.channels[channel as usize]
    }

    pub fn line(&self, index: usize) -> u32 {
        self.lines[index]
    }

    pub fn report(&self) -> &ImportReport {
        &self.report
    }

    pub fn source(&self) -> Option<&Path> {
        self.source.as_deref()
    }

    pub fn bounds(&self) -> Option<(i64, i64)> {
        Some((*self.times.first()?, *self.times.last()?))
    }

    pub fn count_before(&self, time_ms: i64) -> usize {
        time_ms
            .checked_sub(1)
            .map_or(0, |time_ms| self.count_through(time_ms))
    }

    /// Counts the samples at or before a time. Searches outward from where evenly spaced samples
    /// would put it, so regular recordings need a few probes and any other stays logarithmic.
    pub fn count_through(&self, time_ms: i64) -> usize {
        let times = self.times.as_slice();
        let Some((first, last)) = self.bounds() else {
            return 0;
        };
        if time_ms < first {
            return 0;
        }
        if time_ms >= last {
            return times.len();
        }
        let share = first.abs_diff(time_ms) as f64 / first.abs_diff(last) as f64;
        let guess = (share * (times.len() - 1) as f64) as usize;
        let (mut low, mut high) = (0, times.len() - 1);
        let mut step = 1;
        if times[guess] <= time_ms {
            low = guess;
            while low + step < high {
                if times[low + step] > time_ms {
                    high = low + step;
                    break;
                }
                low += step;
                step *= 2;
            }
        } else {
            high = guess;
            while low + step < high {
                if times[high - step] <= time_ms {
                    low = high - step;
                    break;
                }
                high -= step;
                step *= 2;
            }
        }
        low + times[low..high].partition_point(|&time| time <= time_ms)
    }

    pub fn sample(&self, index: usize) -> Sample {
        let [east, north, altitude, speed] = &self.channels;
        Sample {
            time_ms: self.times[index],
            east_m: east[index],
            north_m: north[index],
            altitude_m: altitude[index],
            speed_mps: speed[index],
        }
    }

    pub(crate) fn push(&mut self, time_ms: i64, values: [f64; 4], line: u32) {
        self.times.push(time_ms);
        for (column, value) in self.channels.iter_mut().zip(values) {
            column.push(value);
        }
        self.lines.push(line);
    }

    pub(crate) fn zeroed(rows: usize) -> Self {
        Self {
            times: vec![0; rows],
            channels: std::array::from_fn(|_| vec![0.0; rows]),
            lines: vec![0; rows],
            ..Self::default()
        }
    }

    pub(crate) fn rows_mut(&mut self) -> RowsMut<'_> {
        RowsMut {
            times: &mut self.times,
            channels: self.channels.each_mut().map(Vec::as_mut_slice),
            lines: &mut self.lines,
        }
    }

    pub(crate) fn each_column(
        &mut self,
        times: impl FnOnce(&mut Vec<i64>) + Send,
        channel: impl Fn(&mut Vec<f64>) + Sync,
        lines: impl FnOnce(&mut Vec<u32>),
    ) {
        thread::scope(|scope| {
            scope.spawn(|| times(&mut self.times));
            for column in &mut self.channels {
                scope.spawn(|| channel(column));
            }
            lines(&mut self.lines);
        });
    }

    pub(crate) fn shrink_to_fit(&mut self) {
        if self.times.capacity() - self.len() > self.len() / 8 {
            self.each_column(Vec::shrink_to_fit, Vec::shrink_to_fit, Vec::shrink_to_fit);
        }
    }

    pub(crate) fn same_values(&self, a: usize, b: usize) -> bool {
        self.channels.iter().all(|column| column[a] == column[b])
    }
}

pub(crate) struct RowsMut<'a> {
    times: &'a mut [i64],
    channels: [&'a mut [f64]; 4],
    lines: &'a mut [u32],
}

impl<'a> RowsMut<'a> {
    pub(crate) fn take(&mut self, rows: usize) -> Self {
        RowsMut {
            times: split_front(&mut self.times, rows),
            channels: self
                .channels
                .each_mut()
                .map(|column| split_front(column, rows)),
            lines: split_front(&mut self.lines, rows),
        }
    }

    #[inline(always)]
    pub(crate) fn set(&mut self, row: usize, time_ms: i64, values: [f64; 4], line: u32) {
        self.times[row] = time_ms;
        for (column, value) in self.channels.iter_mut().zip(values) {
            column[row] = value;
        }
        self.lines[row] = line;
    }
}

fn split_front<'a, T>(column: &mut &'a mut [T], rows: usize) -> &'a mut [T] {
    let (front, rest) = mem::take(column).split_at_mut(rows);
    *column = rest;
    front
}
