use std::io::{self, Write};

use flightscope_core::{Estimate, Flight, Reading, Sample, TimeAnomaly, TimeAnomalyKind};
use serde_json::{Value, json};

pub fn json(flight: &Flight, times: &[i64]) -> Value {
    let log = flight.log();
    let report = log.report();
    let bounds = log.bounds();
    let gaps: Vec<Value> = (0..flight.gap_count())
        .filter_map(|ordinal| flight.gap(ordinal))
        .map(|gap| {
            json!({
                "left_ms": gap.left_ms,
                "right_ms": gap.right_ms,
                "estimated_missing_samples": flight.missing_samples(&gap),
            })
        })
        .collect();
    let anomalies: Vec<Value> = report.anomalies.iter().map(anomaly_json).collect();
    let queries: Vec<Value> = times
        .iter()
        .map(|&time_ms| query_json(flight, time_ms))
        .collect();
    json!({
        "input_rows": report.input_rows,
        "unique_samples": log.len(),
        "duplicate_rows": report.duplicate_rows,
        "conflicting_rows": report.conflicting_rows,
        "adjacent_time_reversals": report.time_reversals,
        "final_newline_missing": report.unterminated,
        "first_ms": bounds.map(|(first, _)| first),
        "last_ms": bounds.map(|(_, last)| last),
        "median_interval_ms": flight.nominal_interval_ms(),
        "gap_threshold_ms": flight.threshold().as_millis(),
        "gaps": gaps,
        "anomalies": anomalies,
        "anomalies_not_listed": report.anomaly_count() - report.anomalies.len(),
        "queries": queries,
    })
}

fn anomaly_json(anomaly: &TimeAnomaly) -> Value {
    let (kind, kept_line) = match anomaly.kind {
        TimeAnomalyKind::Reversal => ("reversal", None),
        TimeAnomalyKind::Duplicate { kept_line } => ("duplicate", Some(kept_line)),
        TimeAnomalyKind::Conflict { kept_line } => ("conflict", Some(kept_line)),
    };
    json!({
        "kind": kind,
        "time_ms": anomaly.time_ms,
        "line": anomaly.line,
        "kept_line": kept_line,
    })
}

fn query_json(flight: &Flight, time_ms: i64) -> Value {
    let times = flight.log().times();
    match flight.locate(time_ms) {
        Reading::Empty | Reading::BeforeStart | Reading::AfterEnd => json!({
            "time_ms": time_ms,
            "status": "out_of_range",
        }),
        Reading::Observed { index } => json!({
            "time_ms": time_ms,
            "status": "observed",
            "line": flight.log().line(index),
            "reading": sample_json(&flight.log().sample(index)),
        }),
        Reading::Between { left } => {
            let estimate = match flight.estimate(time_ms) {
                Estimate::Interpolated(sample) => sample_json(&sample),
                Estimate::Observed(_) | Estimate::Unknown => Value::Null,
            };
            json!({
                "time_ms": time_ms,
                "status": "between_samples",
                "left_ms": times[left],
                "right_ms": times[left + 1],
                "estimate": estimate,
            })
        }
        Reading::Gap { left } => json!({
            "time_ms": time_ms,
            "status": "gap",
            "last_valid_ms": times[left],
            "first_recovered_ms": times[left + 1],
            "last_valid": sample_json(&flight.log().sample(left)),
        }),
    }
}

fn sample_json(sample: &Sample) -> Value {
    json!({
        "east_m": sample.east_m,
        "north_m": sample.north_m,
        "altitude_m": sample.altitude_m,
        "speed_mps": sample.speed_mps,
    })
}

pub fn text(flight: &Flight, times: &[i64], out: &mut impl Write) -> io::Result<()> {
    let log = flight.log();
    let report = log.report();
    writeln!(out, "Rows read            {}", report.input_rows)?;
    writeln!(out, "Unique samples       {}", log.len())?;
    writeln!(out, "Duplicate rows       {}", report.duplicate_rows)?;
    writeln!(out, "Conflicting rows     {}", report.conflicting_rows)?;
    writeln!(out, "Time reversals       {}", report.time_reversals)?;
    if let Some((first, last)) = log.bounds() {
        writeln!(out, "Time range           {first} to {last} ms")?;
    }
    if let Some(interval) = flight.nominal_interval_ms() {
        writeln!(out, "Median interval      {interval} ms")?;
    }
    writeln!(
        out,
        "Gaps over {} ms     {}",
        flight.threshold().as_millis(),
        flight.gap_count()
    )?;
    for gap in (0..flight.gap_count()).filter_map(|ordinal| flight.gap(ordinal)) {
        write!(
            out,
            "  {} to {} ms, {} ms without samples",
            gap.left_ms,
            gap.right_ms,
            gap.duration_ms()
        )?;
        if let Some(missing) = flight.missing_samples(&gap) {
            write!(out, ", about {missing} missing")?;
        }
        writeln!(out)?;
    }
    if report.unterminated {
        writeln!(
            out,
            "The last line has no newline, so its final value may be cut short."
        )?;
    }
    for anomaly in &report.anomalies {
        let TimeAnomaly { time_ms, line, .. } = anomaly;
        match anomaly.kind {
            TimeAnomalyKind::Reversal => {
                writeln!(
                    out,
                    "Line {line}: {time_ms} ms is earlier than the row above"
                )?;
            }
            TimeAnomalyKind::Duplicate { kept_line } => {
                writeln!(out, "Line {line}: {time_ms} ms repeats line {kept_line}")?;
            }
            TimeAnomalyKind::Conflict { kept_line } => writeln!(
                out,
                "Line {line}: {time_ms} ms disagrees with line {kept_line}, which was kept"
            )?,
        }
    }
    let unlisted = report.anomaly_count() - report.anomalies.len();
    if unlisted > 0 {
        writeln!(out, "{unlisted} more time anomalies are not listed")?;
    }
    for &time_ms in times {
        write_reading(flight, time_ms, out)?;
    }
    Ok(())
}

fn write_reading(flight: &Flight, time_ms: i64, out: &mut impl Write) -> io::Result<()> {
    let times = flight.log().times();
    write!(out, "{time_ms} ms: ")?;
    match flight.locate(time_ms) {
        Reading::Empty | Reading::BeforeStart | Reading::AfterEnd => {
            writeln!(out, "outside the recording")
        }
        Reading::Gap { left } => writeln!(
            out,
            "unknown, last valid at {} ms, recovered at {} ms",
            times[left],
            times[left + 1]
        ),
        Reading::Observed { .. } | Reading::Between { .. } => match flight.estimate(time_ms) {
            Estimate::Observed(sample) => writeln!(out, "observed {}", values(&sample)),
            Estimate::Interpolated(sample) => writeln!(out, "estimated {}", values(&sample)),
            Estimate::Unknown => writeln!(out, "unknown"),
        },
    }
}

fn values(sample: &Sample) -> String {
    format!(
        "east {:.4} m, north {:.4} m, altitude {:.4} m, speed {:.4} m/s",
        sample.east_m, sample.north_m, sample.altitude_m, sample.speed_mps
    )
}
