use std::path::{Path, PathBuf};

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

    pub(crate) fn truncate(&mut self, len: usize) {
        self.times.truncate(len);
        for column in &mut self.channels {
            column.truncate(len);
        }
        self.lines.truncate(len);
    }

    pub(crate) fn shrink_to_fit(&mut self) {
        self.times.shrink_to_fit();
        for column in &mut self.channels {
            column.shrink_to_fit();
        }
        self.lines.shrink_to_fit();
    }

    pub(crate) fn copy_row(&mut self, from: usize, to: usize) {
        self.times[to] = self.times[from];
        for column in &mut self.channels {
            column[to] = column[from];
        }
        self.lines[to] = self.lines[from];
    }

    pub(crate) fn same_values(&self, a: usize, b: usize) -> bool {
        self.channels.iter().all(|column| column[a] == column[b])
    }
}
