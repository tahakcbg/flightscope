use std::fs::File;
use std::io::{self, Read};
use std::num::IntErrorKind;
use std::path::{Path, PathBuf};

use csv::ByteRecord;
use thiserror::Error;

use crate::control::JobControl;
use crate::log::{Channel, FlightLog, HEADER, TimeAnomaly, TimeAnomalyKind};

pub const MAX_MAGNITUDE: f64 = 1e9;
const QUOTED_VALUE_CHARS: usize = 32;

#[derive(Debug, Error)]
pub enum ImportError {
    #[error("Cannot open {}: {source}. Check that the file exists and is readable.", path.display())]
    Open { path: PathBuf, source: io::Error },
    #[error("Reading stopped near line {line}: {source}. Copy the file locally and open it again.")]
    Read { line: u64, source: io::Error },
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

struct MonitoredReader<'a, R> {
    inner: R,
    control: &'a JobControl,
    last_byte: Option<u8>,
    bytes: u64,
}

impl<R: Read> Read for MonitoredReader<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.control.is_cancelled() {
            return Err(io::Error::other("cancelled"));
        }
        let count = self.inner.read(buffer)?;
        if let Some(&byte) = buffer[..count].last() {
            self.last_byte = Some(byte);
        }
        self.bytes += count as u64;
        self.control.advance(count);
        Ok(count)
    }
}

pub fn open(path: &Path, control: &JobControl) -> Result<FlightLog, ImportError> {
    let file = File::open(path).map_err(|source| ImportError::Open {
        path: path.to_owned(),
        source,
    })?;
    let mut log = import(file, control)?;
    log.source = Some(path.to_owned());
    Ok(log)
}

pub fn import<R: Read>(reader: R, control: &JobControl) -> Result<FlightLog, ImportError> {
    let mut csv = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .terminator(csv::Terminator::Any(b'\n'))
        .buffer_capacity(1 << 16)
        .from_reader(MonitoredReader {
            inner: reader,
            control,
            last_byte: None,
            bytes: 0,
        });
    let mut record = ByteRecord::new();
    if !read_record(&mut csv, &mut record, control)? {
        return Err(ImportError::MissingHeader);
    }
    check_header(&record)?;

    let mut log = FlightLog::default();
    while read_record(&mut csv, &mut record, control)? {
        if record.len() == 1 && record[0].trim_ascii().is_empty() {
            continue;
        }
        let line = line_of_last_record(&csv);
        let (time_ms, values) = parse_record(&record, line)?;
        let line = u32::try_from(line).map_err(|_| ImportError::TooManyLines)?;
        if log.times.last().is_some_and(|&previous| time_ms < previous) {
            log.report.record(TimeAnomaly {
                time_ms,
                line,
                kind: TimeAnomalyKind::Reversal,
            });
        }
        log.push(time_ms, values, line);
    }
    log.report.input_rows = log.len();
    log.report.unterminated = !log.is_empty() && csv.get_ref().last_byte != Some(b'\n');

    if log.report.time_reversals > 0 {
        sort_by_time(&mut log);
    }
    if control.is_cancelled() {
        return Err(ImportError::Cancelled);
    }
    collapse_repeated_times(&mut log);
    log.shrink_to_fit();
    Ok(log)
}

fn read_record<R: Read>(
    csv: &mut csv::Reader<R>,
    record: &mut ByteRecord,
    control: &JobControl,
) -> Result<bool, ImportError> {
    csv.read_byte_record(record).map_err(|error| {
        if control.is_cancelled() {
            return ImportError::Cancelled;
        }
        ImportError::Read {
            line: csv.position().line(),
            source: error.into(),
        }
    })
}

fn line_of_last_record<R: Read>(csv: &csv::Reader<MonitoredReader<'_, R>>) -> u64 {
    let position = csv.position();
    let reader = csv.get_ref();
    let newline_consumed = position.byte() < reader.bytes || reader.last_byte == Some(b'\n');
    position.line() - u64::from(newline_consumed)
}

fn check_header(record: &ByteRecord) -> Result<(), ImportError> {
    for (position, (expected, found)) in HEADER.into_iter().zip(record).enumerate() {
        if found.trim_ascii() != expected.as_bytes() {
            return Err(ImportError::Header {
                position: position + 1,
                expected,
                found: excerpt(found),
            });
        }
    }
    if record.len() != HEADER.len() {
        return Err(ImportError::HeaderWidth {
            found: record.len(),
        });
    }
    Ok(())
}

fn parse_record(record: &ByteRecord, line: u64) -> Result<(i64, [f64; 4]), ImportError> {
    let found = record.len();
    if found < HEADER.len() {
        return Err(ImportError::Truncated { line, found });
    }
    if found > HEADER.len() {
        return Err(ImportError::ExtraFields { line, found });
    }
    let time_ms = parse_time(record[0].trim_ascii(), line)?;
    let mut values = [0.0; 4];
    for channel in Channel::ALL {
        let slot = channel as usize;
        values[slot] = parse_value(record[slot + 1].trim_ascii(), channel, line)?;
    }
    Ok((time_ms, values))
}

fn parse_time(field: &[u8], line: u64) -> Result<i64, ImportError> {
    if field.is_empty() {
        return Err(ImportError::MissingCell {
            line,
            column: HEADER[0],
        });
    }
    let invalid = || ImportError::InvalidTime {
        line,
        value: excerpt(field),
    };
    let text = std::str::from_utf8(field).map_err(|_| invalid())?;
    text.parse::<i64>().map_err(|error| match error.kind() {
        IntErrorKind::PosOverflow | IntErrorKind::NegOverflow => ImportError::TimeOverflow {
            line,
            value: excerpt(field),
        },
        _ => invalid(),
    })
}

fn parse_value(field: &[u8], channel: Channel, line: u64) -> Result<f64, ImportError> {
    let column = channel.column_name();
    if field.is_empty() {
        return Err(ImportError::MissingCell { line, column });
    }
    let value = std::str::from_utf8(field)
        .ok()
        .and_then(|text| text.parse::<f64>().ok())
        .ok_or_else(|| ImportError::InvalidNumber {
            line,
            column,
            value: excerpt(field),
        })?;
    if !value.is_finite() {
        return Err(ImportError::NonFinite {
            line,
            column,
            value: excerpt(field),
        });
    }
    if value.abs() > MAX_MAGNITUDE {
        return Err(ImportError::Magnitude {
            line,
            column,
            value: excerpt(field),
        });
    }
    Ok(value)
}

fn excerpt(field: &[u8]) -> String {
    let head = &field[..field.len().min(QUOTED_VALUE_CHARS * 4)];
    let text = String::from_utf8_lossy(head);
    let mut excerpt: String = text
        .chars()
        .take(QUOTED_VALUE_CHARS)
        .flat_map(char::escape_debug)
        .collect();
    if text.chars().nth(QUOTED_VALUE_CHARS).is_some() {
        excerpt.push('…');
    }
    excerpt
}

fn sort_by_time(log: &mut FlightLog) {
    let mut order: Vec<u32> = (0..log.len() as u32).collect();
    order.sort_by_key(|&row| log.times[row as usize]);
    log.times = gather(&log.times, &order);
    for column in &mut log.channels {
        *column = gather(column, &order);
    }
    log.lines = gather(&log.lines, &order);
}

fn gather<T: Copy>(column: &[T], order: &[u32]) -> Vec<T> {
    order.iter().map(|&row| column[row as usize]).collect()
}

fn collapse_repeated_times(log: &mut FlightLog) {
    if log.is_empty() {
        return;
    }
    let mut kept = 0;
    for row in 1..log.len() {
        if log.times[row] != log.times[kept] {
            kept += 1;
            if kept != row {
                log.copy_row(row, kept);
            }
            continue;
        }
        let kept_line = log.lines[kept];
        let kind = if log.same_values(kept, row) {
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
    log.truncate(kept + 1);
}
