use std::cmp::Ordering;
use std::fs::File;
use std::io::{self, ErrorKind, Read, Seek};
use std::iter;
use std::ops::Range;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::control::{Cancelled, JobControl};
use crate::log::{FlightLog, HEADER, ImportReport, TimeAnomaly, TimeAnomalyKind};
use crate::marks::Marks;
use crate::parallel;
use crate::record::{MAX_LINE, check_header, is_blank, parse_block};

const BLOCK: usize = 1 << 18;
const SCAN_ROWS: usize = 1 << 16;
const BYTE_ORDER_MARK: &[u8] = b"\xef\xbb\xbf";

#[derive(Debug, Error)]
pub enum ImportError {
    #[error("Cannot open {}: {source}. Check that the file exists and is readable.", path.display())]
    Open { path: PathBuf, source: io::Error },
    #[error("Reading stopped near line {line}: {source}. Copy the file locally and open it again.")]
    Read { line: u64, source: io::Error },
    #[error("The file changed while it was read. Open it again once it is complete.")]
    Changed,
    #[error("The file is empty. Expected a header row: {}.", HEADER.join(","))]
    MissingHeader,
    #[error(
        "Header column {position} is \"{found}\", expected \"{expected}\". The header must be {}.",
        HEADER.join(",")
    )]
    Header {
        position: usize,
        expected: &'static str,
        found: String,
    },
    #[error("The header has {found} columns, expected 5: {}.", HEADER.join(","))]
    HeaderWidth { found: usize },
    #[error("Line {line} is truncated: it has {found} of 5 fields. Repair or remove the record.")]
    Truncated { line: u64, found: usize },
    #[error("Line {line} has {found} fields, expected 5. Check for stray commas.")]
    ExtraFields { line: u64, found: usize },
    #[error("Line {line} opens a quote that is not closed on the same line.")]
    UnclosedQuote { line: u64 },
    #[error("Line {line} is longer than {MAX_LINE} bytes. Check that this is a telemetry log.")]
    LineTooLong { line: u64 },
    #[error("Line {line} has no value for {column}. Fill in the cell or remove the record.")]
    MissingCell { line: u64, column: &'static str },
    #[error("Line {line} has time_ms \"{value}\", which is not a whole number of milliseconds.")]
    InvalidTime { line: u64, value: String },
    #[error("Line {line} has time_ms \"{value}\", which does not fit a signed 64-bit integer.")]
    TimeOverflow { line: u64, value: String },
    #[error("Line {line} has {column} \"{value}\", which is not a decimal number.")]
    InvalidNumber {
        line: u64,
        column: &'static str,
        value: String,
    },
    #[error("Line {line} has {column} \"{value}\", which is not finite.")]
    NonFinite {
        line: u64,
        column: &'static str,
        value: String,
    },
    #[error("Line {line} has {column} \"{value}\", outside the supported range of ±1e9.")]
    Magnitude {
        line: u64,
        column: &'static str,
        value: String,
    },
    #[error(
        "The file has more than {} lines. Split it into smaller logs.",
        u32::MAX
    )]
    TooManyLines,
    #[error("Import cancelled.")]
    Cancelled,
}

impl From<Cancelled> for ImportError {
    fn from(_: Cancelled) -> Self {
        Self::Cancelled
    }
}

pub fn open(path: &Path, control: &JobControl) -> Result<FlightLog, ImportError> {
    let failed = |source| ImportError::Open {
        path: path.to_owned(),
        source,
    };
    let file = File::open(path).map_err(failed)?;
    let metadata = file.metadata().map_err(failed)?;
    let mut log = if metadata.is_file() {
        while_unchanged(&file, || read(&file, metadata.len(), control))?
    } else {
        import(file, control)?
    };
    log.source = Some(path.to_owned());
    Ok(log)
}

/// Any error but a cancellation may be the work of whoever changed the file, so a change wins.
fn while_unchanged<T>(
    file: &File,
    read: impl FnOnce() -> Result<T, ImportError>,
) -> Result<T, ImportError> {
    let state = || {
        let metadata = file.metadata().ok()?;
        Some((metadata.len(), metadata.modified().ok()))
    };
    let before = state();
    let result = read();
    if state() == before || matches!(result, Err(ImportError::Cancelled)) {
        result
    } else {
        Err(ImportError::Changed)
    }
}

fn read(mut file: &File, length: u64, control: &JobControl) -> Result<FlightLog, ImportError> {
    let read_at = |buffer: &mut [u8], offset| read_at(file, buffer, offset);
    if let Some(log) = import_blocks(read_at, length, control)? {
        return Ok(log);
    }
    file.rewind()
        .map_err(|source| ImportError::Read { line: 1, source })?;
    import(file, control)
}

#[cfg(unix)]
fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buffer, offset)
}

#[cfg(windows)]
fn read_at(file: &File, mut buffer: &mut [u8], mut offset: u64) -> io::Result<()> {
    while !buffer.is_empty() {
        match std::os::windows::fs::FileExt::seek_read(file, buffer, offset) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(count) => {
                buffer = &mut buffer[count..];
                offset += count as u64;
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Reads any stream from start to end with bounded buffers.
pub fn import<R: Read>(mut reader: R, control: &JobControl) -> Result<FlightLog, ImportError> {
    let mut log = FlightLog::default();
    let mut buffer = vec![0; BLOCK];
    let mut filled = 0;
    let mut next_line = 1;
    let mut has_header = false;
    let mut last_byte = None;
    let mut marks = Marks::default();
    loop {
        if filled == buffer.len() {
            return Err(ImportError::LineTooLong { line: next_line });
        }
        let count = match reader.read(&mut buffer[filled..]) {
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(source) => {
                control.checkpoint()?;
                return Err(ImportError::Read {
                    line: next_line,
                    source,
                });
            }
        };
        control.checkpoint()?;
        control.advance(count);
        let fresh = &buffer[filled..filled + count];
        last_byte = fresh.last().copied().or(last_byte);
        let is_end = count == 0;
        let newline = fresh.iter().rposition(|&byte| byte == b'\n');
        let complete = match newline {
            _ if is_end => filled,
            Some(newline) => filled + newline + 1,
            None => 0,
        };
        filled += count;

        let mut body = 0;
        if !has_header && let Some(header) = Header::find(&buffer[..complete], next_line)? {
            has_header = true;
            next_line = header.next_line;
            body = header.end;
        }
        if has_header {
            let block = &buffer[body..complete];
            parse_block(block, next_line, &mut marks, |(time_ms, values), line| {
                log.push(time_ms, values, line);
            })?;
            next_line += count_newlines(block);
        }
        if is_end {
            break;
        }
        if !has_header {
            next_line += count_newlines(&buffer[..complete]);
        }
        buffer.copy_within(complete..filled, 0);
        filled -= complete;
    }
    if !has_header {
        return Err(ImportError::MissingHeader);
    }
    log.report.unterminated = !log.is_empty() && last_byte != Some(b'\n');
    settle(&mut log, control)?;
    Ok(log)
}

/// Reads a file of known length with one thread per core. Each block is read twice: once to
/// count its lines, which fixes where its rows go, and once to parse them in place. Returns
/// `None` when the layout is unusual or a read fails, which the sequential reader sorts out.
fn import_blocks(
    read_at: impl Fn(&mut [u8], u64) -> io::Result<()> + Sync,
    length: u64,
    control: &JobControl,
) -> Result<Option<FlightLog>, ImportError> {
    let mut head = vec![0; length.min(BLOCK as u64) as usize];
    let failed = |line| move |source| ImportError::Read { line, source };
    if read_at(&mut head, 0).is_err() {
        return Ok(None);
    }
    if (head.len() as u64) < length {
        let complete = head.iter().rposition(|&byte| byte == b'\n');
        head.truncate(complete.map_or(0, |newline| newline + 1));
    }
    let Some(header) = Header::find(&head, 1)? else {
        return Ok(None);
    };
    drop(head);
    control.advance(header.end);

    let blocks: Vec<Range<u64>> =
        iter::successors(Some(header.end as u64), |start| Some(start + BLOCK as u64))
            .take_while(|&start| start < length)
            .map(|start| start..length.min(start + BLOCK as u64))
            .collect();
    let load = |buffer: &mut Vec<u8>, range: &Range<u64>| {
        buffer.resize((range.end - range.start) as usize, 0);
        read_at(buffer, range.start)
    };
    let surveys = parallel::map(blocks.clone(), Vec::new, |buffer, range| {
        control.checkpoint()?;
        Ok::<_, ImportError>(load(buffer, &range).map(|()| Survey::of(buffer)))
    });

    let mut regions = Vec::with_capacity(blocks.len());
    let mut region = Region {
        bytes: header.end as u64..length,
        first_line: header.next_line,
        lines: 0,
    };
    let mut ends_with_newline = true;
    for (block, survey) in blocks.iter().zip(surveys) {
        let Ok(survey) = survey? else {
            return Ok(None);
        };
        ends_with_newline = survey.ends_with_newline;
        if let Some(newline) = survey.first_newline
            && block.start > region.bytes.start
        {
            let start = block.start + newline as u64 + 1;
            region.bytes.end = start;
            region.lines += 1;
            let next = Region {
                bytes: start..length,
                first_line: region.first_line + region.lines,
                lines: survey.newlines - 1,
            };
            regions.push(std::mem::replace(&mut region, next));
        } else {
            region.lines += survey.newlines;
        }
    }
    region.lines += u64::from(!ends_with_newline);
    regions.push(region);
    if regions
        .iter()
        .any(|region| region.len() > (BLOCK + MAX_LINE) as u64)
    {
        return Ok(None);
    }

    let rows: u64 = regions.iter().map(|region| region.lines).sum();
    let rows = u32::try_from(rows).map_err(|_| ImportError::TooManyLines)? as usize;
    let mut log = FlightLog::zeroed(rows);
    let mut unfilled = log.rows_mut();
    let tasks = regions
        .iter()
        .map(|region| (region, unfilled.take(region.lines as usize)))
        .collect();
    let filled = parallel::map(
        tasks,
        <(Vec<u8>, Marks)>::default,
        |(buffer, marks), (region, mut rows)| {
            control.checkpoint()?;
            load(buffer, &region.bytes).map_err(failed(region.first_line))?;
            let limit = region.lines as usize;
            let mut count = 0;
            parse_block(
                buffer,
                region.first_line,
                marks,
                |(time_ms, values), line| {
                    if count < limit {
                        rows.set(count, time_ms, values, line);
                    }
                    count += 1;
                },
            )?;
            if count > limit {
                return Err(ImportError::Changed);
            }
            control.advance(buffer.len());
            Ok::<_, ImportError>(count)
        },
    );

    let mut kept = Vec::with_capacity(regions.len());
    let mut start = 0;
    for (region, count) in regions.iter().zip(filled) {
        kept.push(start..start + count?);
        start += region.lines as usize;
    }
    if kept.iter().map(Range::len).sum::<usize>() < rows {
        keep_ranges(&mut log, &kept);
    }
    log.report.unterminated = !log.is_empty() && !ends_with_newline;
    settle(&mut log, control)?;
    Ok(Some(log))
}

struct Header {
    end: usize,
    next_line: u64,
}

impl Header {
    fn find(text: &[u8], first_line: u64) -> Result<Option<Self>, ImportError> {
        let mut start = if first_line == 1 && text.starts_with(BYTE_ORDER_MARK) {
            BYTE_ORDER_MARK.len()
        } else {
            0
        };
        for (line, text) in (first_line..).zip(text[start..].split_inclusive(|&byte| byte == b'\n'))
        {
            start += text.len();
            if is_blank(text) {
                continue;
            }
            if text.len() > MAX_LINE {
                return Err(ImportError::LineTooLong { line });
            }
            check_header(text, line)?;
            return Ok(Some(Self {
                end: start,
                next_line: line + 1,
            }));
        }
        Ok(None)
    }
}

struct Survey {
    newlines: u64,
    first_newline: Option<usize>,
    ends_with_newline: bool,
}

impl Survey {
    fn of(block: &[u8]) -> Self {
        Self {
            newlines: count_newlines(block),
            first_newline: block.iter().position(|&byte| byte == b'\n'),
            ends_with_newline: block.last() == Some(&b'\n'),
        }
    }
}

struct Region {
    bytes: Range<u64>,
    first_line: u64,
    lines: u64,
}

impl Region {
    fn len(&self) -> u64 {
        self.bytes.end - self.bytes.start
    }
}

fn count_newlines(text: &[u8]) -> u64 {
    text.chunks(255)
        .map(|chunk| {
            u64::from(
                chunk
                    .iter()
                    .map(|&byte| u8::from(byte == b'\n'))
                    .sum::<u8>(),
            )
        })
        .sum()
}

/// Sorts the rows by time, keeps the first of each repeated time and fills in the report.
fn settle(log: &mut FlightLog, control: &JobControl) -> Result<(), ImportError> {
    log.report.input_rows = log.len();
    let mut order = TimeOrder::of(&log.times);
    control.checkpoint()?;
    if order.reversals > 0 {
        log.report.time_reversals = order.reversals;
        log.report.anomalies = order
            .first_reversals
            .iter()
            .map(|&row| TimeAnomaly {
                time_ms: log.times[row as usize],
                line: log.lines[row as usize],
                kind: TimeAnomalyKind::Reversal,
            })
            .collect();
        sort_by_time(log, &order, control)?;
        control.checkpoint()?;
        order = TimeOrder::of(&log.times);
    }
    if !order.repeats.is_empty() {
        collapse_repeated_times(log, &order.repeats);
    }
    log.shrink_to_fit();
    control.checkpoint()?;
    Ok(())
}

#[derive(Default)]
struct TimeOrder {
    reversals: usize,
    last_reversal: usize,
    first_reversals: Vec<u32>,
    repeats: Vec<u32>,
}

impl TimeOrder {
    fn of(times: &[i64]) -> Self {
        let starts = (0..times.len().saturating_sub(1))
            .step_by(SCAN_ROWS)
            .collect();
        let parts = parallel::map(
            starts,
            || (),
            |(), start| {
                let end = times.len().min(start + SCAN_ROWS + 1);
                Self::scan(&times[start..end], start)
            },
        );
        let mut order = Self::default();
        for mut part in parts {
            let room = ImportReport::MAX_LISTED_ANOMALIES - order.first_reversals.len();
            part.first_reversals.truncate(room);
            order.first_reversals.append(&mut part.first_reversals);
            if part.reversals > 0 {
                order.reversals += part.reversals;
                order.last_reversal = part.last_reversal;
            }
            order.repeats.append(&mut part.repeats);
        }
        order
    }

    fn scan(times: &[i64], offset: usize) -> Self {
        let mut order = Self::default();
        if times.is_sorted_by(|earlier, later| earlier < later) {
            return order;
        }
        for (row, pair) in (offset as u32 + 1..).zip(times.windows(2)) {
            match pair[1].cmp(&pair[0]) {
                Ordering::Less => {
                    order.reversals += 1;
                    order.last_reversal = row as usize;
                    if order.first_reversals.len() < ImportReport::MAX_LISTED_ANOMALIES {
                        order.first_reversals.push(row);
                    }
                }
                Ordering::Equal => order.repeats.push(row),
                Ordering::Greater => {}
            }
        }
        order
    }
}

fn sort_by_time(
    log: &mut FlightLog,
    found: &TimeOrder,
    control: &JobControl,
) -> Result<(), ImportError> {
    let first = found.first_reversals.first().map_or(0, |&row| row as usize);
    let window = unsorted_window(&log.times, first..found.last_reversal);
    let mut order: Vec<(i64, u32)> = window
        .clone()
        .map(|row| (log.times[row], row as u32))
        .collect();
    let pieces = order.chunks_mut(SCAN_ROWS).collect();
    parallel::map(
        pieces,
        || (),
        |(), piece: &mut [(i64, u32)]| piece.sort_unstable(),
    );
    control.checkpoint()?;
    order.sort();
    control.checkpoint()?;
    log.each_column(
        |times| gather(times, window.clone(), &order),
        |values| gather(values, window.clone(), &order),
        |lines| gather(lines, window.clone(), &order),
    );
    Ok(())
}

/// The smallest range that has to be sorted, given the first and last row earlier than the one
/// before it. Everything outside is already in its place.
fn unsorted_window(times: &[i64], reversals: Range<usize>) -> Range<usize> {
    let (head, rest) = times.split_at(reversals.start);
    let (middle, tail) = rest.split_at(reversals.end - reversals.start);
    let lowest = middle.iter().chain(tail.first()).min().copied();
    let highest = head.last().into_iter().chain(middle).max().copied();
    let start = head.partition_point(|&time| lowest.is_none_or(|lowest| time <= lowest));
    let end = tail.partition_point(|&time| highest.is_none_or(|highest| time < highest));
    start..reversals.end + end
}

fn gather<T: Copy>(column: &mut [T], window: Range<usize>, order: &[(i64, u32)]) {
    let sorted: Vec<T> = order.iter().map(|&(_, row)| column[row as usize]).collect();
    column[window].copy_from_slice(&sorted);
}

fn collapse_repeated_times(log: &mut FlightLog, repeats: &[u32]) {
    let mut kept = Vec::with_capacity(repeats.len() + 1);
    let mut kept_row = 0;
    let mut start = 0;
    for &repeat in repeats {
        let row = repeat as usize;
        if start < row {
            kept_row = row - 1;
            kept.push(start..row);
        }
        start = row + 1;
        let kept_line = log.lines[kept_row];
        let kind = if log.same_values(kept_row, row) {
            TimeAnomalyKind::Duplicate { kept_line }
        } else {
            TimeAnomalyKind::Conflict { kept_line }
        };
        log.report.record(TimeAnomaly {
            time_ms: log.times[row],
            line: log.lines[row],
            kind,
        });
    }
    kept.push(start..log.len());
    keep_ranges(log, &kept);
}

fn keep_ranges(log: &mut FlightLog, kept: &[Range<usize>]) {
    log.each_column(
        |times| compact(times, kept),
        |values| compact(values, kept),
        |lines| compact(lines, kept),
    );
}

fn compact<T: Copy>(column: &mut Vec<T>, kept: &[Range<usize>]) {
    let mut end = 0;
    for range in kept {
        if range.start != end {
            column.copy_within(range.clone(), end);
        }
        end += range.len();
    }
    column.truncate(end);
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn a_file_with_more_rows_than_were_counted_is_an_error() {
        let header = HEADER.join(",");
        let counted = format!("{header}\n{}", "1000,1.0,2.0,3.0,4.0\n".repeat(10));
        let rows = (counted.len() - header.len() - 1) / 10;
        let rewritten = format!("{header}\n{}", "1,1,1,1,1\n".repeat(rows));
        let reads = AtomicUsize::new(0);
        let result = import_blocks(
            |buffer, offset| {
                let is_counting = reads.fetch_add(1, Ordering::SeqCst) < 2;
                let text = if is_counting { &counted } else { &rewritten };
                buffer.copy_from_slice(&text.as_bytes()[offset as usize..][..buffer.len()]);
                Ok(())
            },
            counted.len() as u64,
            &JobControl::default(),
        );
        assert!(matches!(result, Err(ImportError::Changed)));
    }

    #[test]
    fn a_file_that_changes_while_it_is_read_is_an_error() {
        type Change = fn(&File);
        let changes: [Change; 3] = [
            |file| file.set_len(40).unwrap(),
            |file| file.set_len(4_000).unwrap(),
            |file| file.set_modified(std::time::UNIX_EPOCH).unwrap(),
        ];
        for change in changes {
            for result in [Ok(()), Err(ImportError::MissingHeader)] {
                let file = tempfile::tempfile().unwrap();
                file.set_len(400).unwrap();
                let result = while_unchanged(&file, || {
                    change(&file);
                    result
                });
                assert!(matches!(result, Err(ImportError::Changed)));
            }
        }
        let file = tempfile::tempfile().unwrap();
        assert!(while_unchanged(&file, || Ok(())).is_ok());
    }

    #[test]
    fn a_failed_read_is_left_to_the_reader_that_reports_the_first_problem() {
        let text = format!(
            "{}\nbad\n{}",
            HEADER.join(","),
            "1,1,1,1,1\n".repeat(60_000)
        );
        let result = import_blocks(
            |buffer, offset| {
                if offset > 0 && offset + buffer.len() as u64 == text.len() as u64 {
                    return Err(io::Error::other("bad sector"));
                }
                buffer.copy_from_slice(&text.as_bytes()[offset as usize..][..buffer.len()]);
                Ok(())
            },
            text.len() as u64,
            &JobControl::default(),
        );
        assert!(matches!(result, Ok(None)));
    }
}
