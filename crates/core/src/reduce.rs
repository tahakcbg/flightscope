use std::ops::Range;

use crate::flight::Flight;

const BASE_BLOCK: usize = 64;
const FANOUT: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extrema {
    pub min: u32,
    pub max: u32,
}

impl Extrema {
    fn single(index: usize) -> Self {
        let index = index as u32;
        Self {
            min: index,
            max: index,
        }
    }

    fn merge(self, later: Self, values: &[f64]) -> Self {
        let value = |index: u32| values[index as usize];
        Self {
            min: if value(later.min) < value(self.min) {
                later.min
            } else {
                self.min
            },
            max: if value(later.max) > value(self.max) {
                later.max
            } else {
                self.max
            },
        }
    }
}

#[derive(Debug)]
pub struct Pyramid {
    levels: Vec<Vec<Extrema>>,
}

impl Pyramid {
    pub fn new(values: &[f64]) -> Self {
        let mut levels = Vec::new();
        let mut current: Vec<Extrema> = (0..values.len())
            .step_by(BASE_BLOCK)
            .filter_map(|start| scan(values, start..(start + BASE_BLOCK).min(values.len())))
            .collect();
        while current.len() > 1 {
            let next = current
                .chunks(FANOUT)
                .filter_map(|blocks| {
                    blocks
                        .iter()
                        .copied()
                        .reduce(|left, right| left.merge(right, values))
                })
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
        let head = scan(values, range.start..first_block * BASE_BLOCK);
        let body = self.block_extrema(values, 0, first_block..last_block);
        let tail = scan(values, last_block * BASE_BLOCK..range.end);
        join([head, body, tail], values)
    }

    fn block_extrema(&self, values: &[f64], level: usize, blocks: Range<usize>) -> Option<Extrema> {
        let nodes = &self.levels[level];
        let first_parent = blocks.start.div_ceil(FANOUT);
        let last_parent = blocks.end / FANOUT;
        let fold = |range: Range<usize>| {
            nodes[range]
                .iter()
                .copied()
                .reduce(|left, right| left.merge(right, values))
        };
        if first_parent >= last_parent || level + 1 == self.levels.len() {
            return fold(blocks);
        }
        let head = fold(blocks.start..first_parent * FANOUT);
        let body = self.block_extrema(values, level + 1, first_parent..last_parent);
        let tail = fold(last_parent * FANOUT..blocks.end);
        join([head, body, tail], values)
    }
}

fn scan(values: &[f64], range: Range<usize>) -> Option<Extrema> {
    range
        .map(Extrema::single)
        .reduce(|left, right| left.merge(right, values))
}

fn join(parts: [Option<Extrema>; 3], values: &[f64]) -> Option<Extrema> {
    parts
        .into_iter()
        .flatten()
        .reduce(|left, right| left.merge(right, values))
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
        let first = times.partition_point(|&t| t < window.start_ms);
        let end = times.partition_point(|&t| t <= window.end_ms);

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
                trace: self,
            };
            let mut start = first;
            for column in 0..columns {
                let limit = window.column_end(column, columns);
                let stop = if column + 1 == columns {
                    end
                } else {
                    start + times[start..end].partition_point(|&t| t < limit)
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
            let lead_end = gaps[first_gap] as usize + 1;
            let trail_start = gaps[end_gap - 1] as usize + 1;
            self.push_connected(samples.start..lead_end);
            self.trace.close_run();
            self.push_isolated_extrema(lead_end..trail_start);
            self.push_connected(trail_start..samples.end);
        }
        if !self.flight.is_connected(last) {
            self.trace.close_run();
        }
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GapBand {
    pub left_ms: i64,
    pub right_ms: i64,
    pub gaps: usize,
}

impl GapBand {
    pub fn collect(flight: &Flight, window: TimeWindow, columns: usize, bands: &mut Vec<Self>) {
        bands.clear();
        let times = flight.log().times();
        let lefts = flight.gap_lefts();
        let left_ms = |gap: usize| times[lefts[gap] as usize];
        let right_ms = |gap: usize| times[lefts[gap] as usize + 1];
        let resolution = window.span_ms() / columns.max(1) as u64;

        let mut gap = lefts.partition_point(|&left| times[left as usize + 1] <= window.start_ms);
        while gap < lefts.len() && left_ms(gap) < window.end_ms {
            let first = gap;
            loop {
                let reach = right_ms(gap).saturating_add_unsigned(resolution);
                let last = lefts[gap..].partition_point(|&left| times[left as usize] < reach);
                let next = gap + last.max(1) - 1;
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
