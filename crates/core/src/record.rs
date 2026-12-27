use std::num::IntErrorKind;

use crate::import::ImportError;
use crate::log::{Channel, HEADER};
use crate::marks::Marks;

pub(crate) const MAX_LINE: usize = 1 << 16;
pub(crate) const MAX_MAGNITUDE: f64 = 1e9;
const QUOTED_VALUE_CHARS: usize = 32;
const FIELDS: usize = HEADER.len();

pub(crate) type Record = (i64, [f64; 4]);

/// Parses a block of whole lines and passes each record on with its line number.
pub(crate) fn parse_block(
    block: &[u8],
    first_line: u64,
    marks: &mut Marks,
    mut keep: impl FnMut(Record, u32),
) -> Result<(), ImportError> {
    marks.index(block);
    let mut line = first_line;
    let mut start = 0;
    while start < block.len() {
        let (record, end) = match marks.plain_record(block, start) {
            Some((record, end)) => (Some(record), end),
            None => {
                let newline = block[start..].iter().position(|&byte| byte == b'\n');
                let end = newline.map_or(block.len(), |newline| start + newline);
                let record = parse_line(&block[start..end], line)?;
                marks.skip_to(end + 1);
                (record, end + 1)
            }
        };
        if let Some(record) = record {
            let line = u32::try_from(line).map_err(|_| ImportError::TooManyLines)?;
            keep(record, line);
        }
        start = end;
        line += 1;
    }
    Ok(())
}

pub(crate) fn is_blank(line: &[u8]) -> bool {
    line.trim_ascii().is_empty()
}

pub(crate) fn check_header(text: &[u8], line: u64) -> Result<(), ImportError> {
    let (fields, found) = split(text, line)?;
    for (position, (expected, name)) in HEADER.into_iter().zip(fields).take(found).enumerate() {
        if name != expected.as_bytes() {
            return Err(ImportError::Header {
                position: position + 1,
                expected,
                found: excerpt(name),
            });
        }
    }
    if found == FIELDS {
        Ok(())
    } else {
        Err(ImportError::HeaderWidth { found })
    }
}

fn parse_line(text: &[u8], line: u64) -> Result<Option<Record>, ImportError> {
    if text.len() > MAX_LINE {
        return Err(ImportError::LineTooLong { line });
    }
    if is_blank(text) {
        return Ok(None);
    }
    let (fields, found) = split(text, line)?;
    if found < FIELDS {
        return Err(ImportError::Truncated { line, found });
    }
    if found > FIELDS {
        return Err(ImportError::ExtraFields { line, found });
    }
    let time_ms = parse_time(fields[0], line)?;
    let mut values = [0.0; 4];
    for channel in Channel::ALL {
        let slot = channel as usize;
        values[slot] = parse_value(fields[slot + 1], channel, line)?;
    }
    Ok(Some((time_ms, values)))
}

fn split(text: &[u8], line: u64) -> Result<([&[u8]; FIELDS], usize), ImportError> {
    let mut fields = [&[][..]; FIELDS];
    let mut found = 0;
    let mut rest = Some(text.trim_ascii());
    while let Some(text) = rest {
        let quoted = if text.first() == Some(&b'"') {
            let close = closing_quote(text).ok_or(ImportError::UnclosedQuote { line })?;
            close + 1
        } else {
            0
        };
        let end = text[quoted..]
            .iter()
            .position(|&byte| byte == b',')
            .map(|comma| quoted + comma);
        let field = text[..end.unwrap_or(text.len())].trim_ascii();
        if let Some(slot) = fields.get_mut(found) {
            *slot = if quoted == field.len() && quoted > 0 {
                field[1..quoted - 1].trim_ascii()
            } else {
                field
            };
        }
        found += 1;
        rest = end.map(|comma| &text[comma + 1..]);
    }
    Ok((fields, found))
}

fn closing_quote(text: &[u8]) -> Option<usize> {
    let mut at = 1;
    loop {
        at += text.get(at..)?.iter().position(|&byte| byte == b'"')?;
        if text.get(at + 1) != Some(&b'"') {
            return Some(at);
        }
        at += 2;
    }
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
