use std::ops::Range;

use crate::flight::Flight;
use crate::parallel;

const BASE_BLOCK: usize = 64;
const FANOUT: usize = 8;
const LANES: usize = 4;
const TASK_ROWS: usize = BASE_BLOCK * 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extrema {
    pub min: u32,
    pub max: u32,
    pub low: f64,
    pub high: f64,
}

impl Extrema {
    fn merge(self, later: Self) -> Self {
        let mut merged = self;
        if later.low < self.low {
            (merged.min, merged.low) = (later.min, later.low);
        }
        if later.high > self.high {
            (merged.max, merged.high) = (later.max, later.high);
        }
        merged
    }
}

#[derive(Debug)]
pub struct Pyramid {
    levels: Vec<Vec<Extrema>>,
}

impl Pyramid {
    pub fn new(values: &[f64]) -> Self {
        let starts = (0..values.len()).step_by(TASK_ROWS).collect();
        let parts = parallel::map(
            starts,
            || (),
            |(), start| {
                let end = values.len().min(start + TASK_ROWS);
                (start..end)
                    .step_by(BASE_BLOCK)
                    .filter_map(|start| scan(values, start..end.min(start + BASE_BLOCK)))
                    .collect::<Vec<_>>()
            },
        );
        let mut levels = Vec::new();
        let mut current = parts.concat();
        while current.len() > 1 {
            let next = current
                .chunks(FANOUT)
                .filter_map(|nodes| nodes.iter().copied().reduce(Extrema::merge))
                .collect();
            levels.push(std::mem::replace(&mut current, next));
        }
        levels.push(current);
        Self { levels }
    }

    pub fn extrema(&self, values: &[f64], range: Range<usize>) -> Option<Extrema> {
        let first_block = range.start.div_ceil(BASE_BLOCK);
        let last_block = range.end / BASE_BLOCK;
        if first_block >= last_block {
            return scan(values, range);
        }
        join([
            scan(values, range.start..first_block * BASE_BLOCK),
            self.block_extrema(0, first_block..last_block),
            scan(values, last_block * BASE_BLOCK..range.end),
        ])
    }

    fn block_extrema(&self, level: usize, blocks: Range<usize>) -> Option<Extrema> {
        let nodes = &self.levels[level];
        let first_parent = blocks.start.div_ceil(FANOUT);
        let last_parent = blocks.end / FANOUT;
        let fold = |range: Range<usize>| nodes[range].iter().copied().reduce(Extrema::merge);
        if first_parent >= last_parent || level + 1 == self.levels.len() {
            return fold(blocks);
        }
        join([
            fold(blocks.start..first_parent * FANOUT),
            self.block_extrema(level + 1, first_parent..last_parent),
            fold(last_parent * FANOUT..blocks.end),
        ])
    }
}

fn scan(values: &[f64], range: Range<usize>) -> Option<Extrema> {
    let start = range.start as u32;
    let block = &values[range];
    let (lanes, rest) = block.as_chunks::<LANES>();
    let mut lows = [f64::INFINITY; LANES];
    let mut highs = [f64::NEG_INFINITY; LANES];
    for lane in lanes {
        for slot in 0..LANES {
            let value = lane[slot];
            lows[slot] = if value < lows[slot] {
                value
            } else {
                lows[slot]
            };
            highs[slot] = if value > highs[slot] {
                value
            } else {
                highs[slot]
            };
        }
    }
    let low = lows
        .iter()
        .chain(rest)
        .copied()
        .fold(f64::INFINITY, f64::min);
    let high = highs
        .iter()
        .chain(rest)
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    let first = |wanted: f64| block.iter().position(|&value| value == wanted);
    Some(Extrema {
        min: start + first(low)? as u32,
        max: start + first(high)? as u32,
        low,
        high,
    })
}

fn join(parts: [Option<Extrema>; 3]) -> Option<Extrema> {
    parts.into_iter().flatten().reduce(Extrema::merge)
}

/// The lowest and highest value a plot shows in a window, including where a connected line
/// enters and leaves it.
pub fn visible_range(
    flight: &Flight,
    values: &[f64],
    pyramid: &Pyramid,
    window: TimeWindow,
) -> Option<(f64, f64)> {
    let samples = window.samples(flight);
    let inside = pyramid
        .extrema(values, samples)
        .map(|extrema| (extrema.low, extrema.high));
    let edge = |time_ms| {
        let value = flight.value_between(values, time_ms)?;
        Some((value, value))
    };
    [inside, edge(window.start_ms), edge(window.end_ms)]
        .into_iter()
        .flatten()
        .reduce(|(low, high), (lower, higher)| (low.min(lower), high.max(higher)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeWindow {
    pub start_ms: i64,
    pub end_ms: i64,
}

impl TimeWindow {
    pub fn span_ms(&self) -> u64 {
        self.start_ms.abs_diff(self.end_ms)
    }

    pub fn samples(&self, flight: &Flight) -> Range<usize> {
        let start = flight.log().count_before(self.start_ms);
        start..flight.log().count_through(self.end_ms).max(start)
    }

    /// The column a time falls into when the window is divided the way `Trace` divides it.
    pub fn column_of(&self, time_ms: i64, columns: usize) -> usize {
        let span = u128::from(self.span_ms()) + 1;
        let through = u128::from(time_ms.abs_diff(self.start_ms)) + 1;
        let column = (through * columns as u128).div_ceil(span) - 1;
        (column as usize).min(columns.saturating_sub(1))
    }

    fn column_end(&self, column: usize, columns: usize) -> i64 {
        let span = u128::from(self.span_ms()) + 1;
        let offset = span * (column as u128 + 1) / columns as u128;
        self.start_ms
            .saturating_add_unsigned(u64::try_from(offset).unwrap_or(u64::MAX))
    }
}

#[derive(Debug, Default)]
pub struct Trace {
    points: Vec<u32>,
    run_ends: Vec<u32>,
}

impl Trace {
    pub fn runs(&self) -> impl Iterator<Item = &[u32]> {
        self.run_ends.iter().scan(0, |start, &end| {
            let run = &self.points[*start..end as usize];
            *start = end as usize;
            Some(run)
        })
    }

    pub fn point_count(&self) -> usize {
        self.points.len()
    }

    pub fn rebuild(
        &mut self,
        flight: &Flight,
        values: &[f64],
        pyramid: &Pyramid,
        window: TimeWindow,
        columns: usize,
    ) {
        self.points.clear();
        self.run_ends.clear();
        let times = flight.log().times();
        let Range { start: first, end } = window.samples(flight);

        if first > 0 && flight.is_connected(first - 1) {
            self.points.push(first as u32 - 1);
        }
        if end - first <= columns.saturating_mul(2) {
            for index in first..end {
                self.points.push(index as u32);
                if !flight.is_connected(index) {
                    self.close_run();
                }
            }
        } else {
            let mut reducer = ColumnReducer {
                flight,
                values,
                pyramid,
                window: first..end,
                trace: self,
            };
            let mut start = first;
            for column in 0..columns {
                let limit = window.column_end(column, columns);
                let stop = if column + 1 == columns {
                    end
                } else {
                    flight.log().count_before(limit).clamp(start, end)
                };
                if start < stop {
                    reducer.push_column(start..stop);
                    start = stop;
                }
            }
        }
        if end > 0 && end < times.len() && flight.is_connected(end - 1) {
            self.points.push(end as u32);
        }
        self.close_run();
    }

    fn close_run(&mut self) {
        let end = self.points.len() as u32;
        if self.run_ends.last().copied().unwrap_or(0) != end {
            self.run_ends.push(end);
        }
    }
}

struct ColumnReducer<'a> {
    flight: &'a Flight,
    values: &'a [f64],
    pyramid: &'a Pyramid,
    window: Range<usize>,
    trace: &'a mut Trace,
}

impl ColumnReducer<'_> {
    fn push_column(&mut self, samples: Range<usize>) {
        let gaps = self.flight.gap_lefts();
        let last = samples.end - 1;
        let first_gap = gaps.partition_point(|&left| (left as usize) < samples.start);
        let end_gap = gaps.partition_point(|&left| (left as usize) < last);

        if first_gap == end_gap {
            self.push_connected(samples);
        } else {
            let mut inner = gaps[first_gap] as usize + 1..gaps[end_gap - 1] as usize + 1;
            if samples.start != self.window.start && self.is_isolated(samples.start) {
                inner.start = samples.start;
            } else {
                self.push_connected(samples.start..inner.start);
                self.trace.close_run();
            }
            let trail = inner.end..samples.end;
            if samples.end != self.window.end && self.is_isolated(last) {
                inner.end = samples.end;
            }
            self.push_isolated_extrema(inner.clone());
            if inner.end == trail.start {
                self.push_connected(trail);
            }
        }
        if !self.flight.is_connected(last) {
            self.trace.close_run();
        }
    }

    fn is_isolated(&self, index: usize) -> bool {
        !self.flight.is_connected(index) && (index == 0 || !self.flight.is_connected(index - 1))
    }

    fn push_connected(&mut self, samples: Range<usize>) {
        let Some(extrema) = self.pyramid.extrema(self.values, samples.clone()) else {
            return;
        };
        let mut picks = [
            samples.start as u32,
            extrema.min.min(extrema.max),
            extrema.min.max(extrema.max),
            samples.end as u32 - 1,
        ]
        .into_iter()
        .peekable();
        while let Some(pick) = picks.next() {
            if picks.peek() != Some(&pick) {
                self.trace.points.push(pick);
            }
        }
    }

    fn push_isolated_extrema(&mut self, samples: Range<usize>) {
        let Some(extrema) = self.pyramid.extrema(self.values, samples) else {
            return;
        };
        self.trace.points.push(extrema.min);
        self.trace.close_run();
        if extrema.max != extrema.min {
            self.trace.points.push(extrema.max);
            self.trace.close_run();
        }
    }
}

/// A gap that is wide enough to be seen, or several narrow ones with little between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GapBand {
    pub left_ms: i64,
    pub right_ms: i64,
    pub gaps: usize,
}

impl GapBand {
    /// Gaps of at least this many columns keep a band of their own.
    const WIDE: u64 = 24;

    pub fn collect(flight: &Flight, window: TimeWindow, columns: usize, bands: &mut Vec<Self>) {
        bands.clear();
        let times = flight.log().times();
        let lefts = flight.gap_lefts();
        let left_ms = |gap: usize| times[lefts[gap] as usize];
        let right_ms = |gap: usize| times[lefts[gap] as usize + 1];
        let resolution = window.span_ms() / columns.max(1) as u64;
        let is_wide = |gap: usize| {
            left_ms(gap).abs_diff(right_ms(gap)) >= resolution.max(1).saturating_mul(Self::WIDE)
        };

        let mut gap = lefts.partition_point(|&left| times[left as usize + 1] <= window.start_ms);
        while gap < lefts.len() && left_ms(gap) < window.end_ms {
            let first = gap;
            while !is_wide(gap) {
                let reach = right_ms(gap).saturating_add_unsigned(resolution);
                let last = lefts[gap..].partition_point(|&left| times[left as usize] < reach);
                let next = gap + last.max(1) - 1;
                // Only the last of them can be wide, since the others start and end within reach.
                let next = next - usize::from(next > gap && is_wide(next));
                if next == gap || right_ms(gap) >= window.end_ms {
                    break;
                }
                gap = next;
            }
            bands.push(Self {
                left_ms: left_ms(first),
                right_ms: right_ms(gap),
                gaps: gap - first + 1,
            });
            gap += 1;
        }
    }
}
