use std::io::{self, Read, Write};

use flightscope_core::{
    Channel, FlightLog, ImportError, ImportReport, JobControl, TimeAnomalyKind, import, open,
};
use proptest::prelude::*;

const HEADER: &str = "time_ms,east_m,north_m,altitude_m,speed_mps\n";

fn parse(body: &str) -> Result<FlightLog, ImportError> {
    parse_raw(format!("{HEADER}{body}"))
}

fn parse_raw(text: impl AsRef<[u8]>) -> Result<FlightLog, ImportError> {
    import(text.as_ref(), &JobControl::default())
}

fn lines(log: &FlightLog) -> Vec<u32> {
    (0..log.len()).map(|row| log.line(row)).collect()
}

#[test]
fn an_empty_file_is_rejected() {
    assert!(matches!(parse_raw(""), Err(ImportError::MissingHeader)));
    assert!(matches!(parse_raw("\n\n"), Err(ImportError::MissingHeader)));
}

#[test]
fn a_header_without_rows_is_an_empty_recording() {
    let log = parse("").unwrap();
    assert!(log.is_empty());
    assert_eq!(log.bounds(), None);
    assert!(!log.report().unterminated);
}

#[test]
fn header_errors_name_the_column() {
    let error = parse_raw("time_ms,east_m,north_ft,altitude_m,speed_mps\n").unwrap_err();
    assert!(matches!(
        &error,
        ImportError::Header { position: 3, expected: "north_m", found } if found == "north_ft"
    ));
    assert!(error.to_string().contains("column 3 is \"north_ft\""));
    assert!(matches!(
        parse_raw("time_ms,east_m\n1,2\n"),
        Err(ImportError::HeaderWidth { found: 2 })
    ));
    assert!(matches!(
        parse_raw("time_ms,east_m,north_m,altitude_m,speed_mps,extra\n"),
        Err(ImportError::HeaderWidth { found: 6 })
    ));
}

#[test]
fn malformed_cells_report_line_column_and_value() {
    let cases = [
        ("0,1,2,3,4\n1,2,3\n", "Line 3 is truncated: it has 3 of 5"),
        ("0,1,2,3,4,5\n", "Line 2 has 6 fields"),
        ("0,1,,3,4\n", "Line 2 has no value for north_m"),
        (",1,2,3,4\n", "Line 2 has no value for time_ms"),
        ("0,1,2,3,\n", "Line 2 has no value for speed_mps"),
        ("0,1,2,NaN,4\n", "altitude_m \"NaN\", which is not finite"),
        ("0,1,2,3,-inf\n", "speed_mps \"-inf\", which is not finite"),
        ("0,1e999,2,3,4\n", "east_m \"1e999\", which is not finite"),
        (
            "0,1,2e9,3,4\n",
            "north_m \"2e9\", outside the supported range",
        ),
        (
            "0,1,2,three,4\n",
            "altitude_m \"three\", which is not a decimal",
        ),
        (
            "1.5,1,2,3,4\n",
            "time_ms \"1.5\", which is not a whole number",
        ),
        (
            "9223372036854775808,1,2,3,4\n",
            "\"9223372036854775808\", which does not fit",
        ),
        (
            "-9223372036854775809,1,2,3,4\n",
            "\"-9223372036854775809\", which does not fit",
        ),
    ];
    for (body, expected) in cases {
        let message = parse(body).unwrap_err().to_string();
        assert!(message.contains(expected), "{body:?} gave {message:?}");
    }
}

#[test]
fn invalid_text_is_reported_without_panicking() {
    let mut bytes = HEADER.as_bytes().to_vec();
    bytes.extend(b"0,1,\xff\xfe,3,4\n");
    assert!(matches!(
        parse_raw(&bytes),
        Err(ImportError::InvalidNumber {
            line: 2,
            column: "north_m",
            ..
        })
    ));
    let mut padded = format!("{HEADER}0,1,2,3,4\n").into_bytes();
    padded.extend([0; 4096]);
    assert!(matches!(
        parse_raw(&padded),
        Err(ImportError::Truncated { line: 3, found: 1 })
    ));
}

#[test]
fn long_values_are_shortened_in_messages() {
    let error = parse(&format!("0,{},2,3,4\n", "x".repeat(100_000))).unwrap_err();
    assert!(error.to_string().len() < 200);
}

#[test]
fn line_numbers_survive_line_endings_and_blank_lines() {
    for text in [
        "0,1,2,3,4\n1,1,2,3,4\n2,1,2,3,4\n",
        "0,1,2,3,4\n1,1,2,3,4\n2,1,2,3,4",
        "0,1,2,3,4\r\n1,1,2,3,4\r\n2,1,2,3,4\r\n",
        "0,1,2,3,4\r\n1,1,2,3,4\r\n2,1,2,3,4",
    ] {
        assert_eq!(lines(&parse(text).unwrap()), [2, 3, 4], "{text:?}");
    }
    let crlf = format!("{HEADER}0,1,2,3,4\n1,1,2,3,4\n").replace('\n', "\r\n");
    assert_eq!(lines(&parse_raw(crlf).unwrap()), [2, 3]);
    let spaced = "0,1,2,3,4\n\n\n1,1,2,3,4\n\r\n2,1,2,3,4\n";
    assert_eq!(lines(&parse(spaced).unwrap()), [2, 5, 7]);
}

#[test]
fn a_header_after_any_number_of_blank_lines_is_found() {
    for blank in [1, 262_100, 262_120, 262_144, 600_000] {
        let text = format!("{}{HEADER}5,1,2,3,4\n", "\n".repeat(blank));
        for log in both(text.as_bytes()) {
            assert_eq!(lines(&log.unwrap()), [blank as u32 + 2]);
        }
    }
}

#[test]
fn a_time_with_a_decimal_point_is_rejected_on_every_line() {
    for time in ["1000.", "-5.", "1000.0"] {
        for before in ["", "0,1,2,3,4\n"] {
            let text = format!("{HEADER}{before}{time},1,2,3,4\n");
            for log in both(text.as_bytes()) {
                assert!(
                    matches!(log, Err(ImportError::InvalidTime { .. })),
                    "{time}"
                );
            }
        }
    }
}

#[test]
fn byte_order_mark_padding_and_quotes_are_accepted() {
    let log = parse_raw(format!("\u{feff}{HEADER} 5 , 1.5,\"2\",3 ,4\n")).unwrap();
    assert_eq!(log.times(), [5]);
    assert_eq!(log.channel(Channel::East), [1.5]);
    assert_eq!(log.channel(Channel::North), [2.0]);
}

#[test]
fn a_missing_final_newline_is_flagged() {
    assert!(
        parse("0,1,2,3,4\n1,1,2,3,4.1")
            .unwrap()
            .report()
            .unterminated
    );
    assert!(!parse("0,1,2,3,4\n").unwrap().report().unterminated);
}

#[test]
fn one_row_is_a_valid_recording() {
    let log = parse("42,1,2,-3,0\n").unwrap();
    assert_eq!(log.bounds(), Some((42, 42)));
}

#[test]
fn reversed_rows_are_sorted_and_counted() {
    let log = parse("300,3,0,0,0\n200,2,0,0,0\n100,1,0,0,0\n").unwrap();
    assert_eq!(log.times(), [100, 200, 300]);
    assert_eq!(log.channel(Channel::East), [1.0, 2.0, 3.0]);
    assert_eq!(lines(&log), [4, 3, 2]);
    assert_eq!(log.report().time_reversals, 2);
}

#[test]
fn the_first_reading_in_the_file_wins_a_conflict() {
    let log = parse("100,1,0,0,0\n50,9,0,0,0\n100,2,0,0,0\n100,1,0,0,0\n100,2,0,0,0\n").unwrap();
    assert_eq!(log.times(), [50, 100]);
    assert_eq!(log.channel(Channel::East), [9.0, 1.0]);
    let report = log.report();
    assert_eq!(
        (
            report.input_rows,
            report.duplicate_rows,
            report.conflicting_rows
        ),
        (5, 1, 2)
    );
    let conflicts: Vec<_> = report
        .anomalies
        .iter()
        .filter(|anomaly| matches!(anomaly.kind, TimeAnomalyKind::Conflict { kept_line: 2 }))
        .map(|anomaly| anomaly.line)
        .collect();
    assert_eq!(conflicts, [4, 6]);
}

#[test]
fn anomaly_details_are_bounded_while_counts_stay_exact() {
    let rows = ImportReport::MAX_LISTED_ANOMALIES + 500;
    let log = parse(&"7,1,2,3,4\n".repeat(rows)).unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(log.report().duplicate_rows, rows - 1);
    assert_eq!(log.report().anomaly_count(), rows - 1);
    assert_eq!(
        log.report().anomalies.len(),
        ImportReport::MAX_LISTED_ANOMALIES
    );
}

#[test]
fn a_cancelled_import_stops_reading() {
    struct Endless<'a> {
        control: &'a JobControl,
        reads: usize,
    }
    impl Read for Endless<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if self.reads == 0 {
                self.reads = 1;
                buffer[..HEADER.len()].copy_from_slice(HEADER.as_bytes());
                return Ok(HEADER.len());
            }
            self.reads += 1;
            assert!(self.reads < 10, "import kept reading after cancellation");
            if self.reads == 5 {
                self.control.cancel();
            }
            let row = b"1,1,1,1,1\n";
            buffer[..row.len()].copy_from_slice(row);
            Ok(row.len())
        }
    }
    let control = JobControl::default();
    let reader = Endless {
        control: &control,
        reads: 0,
    };
    assert!(matches!(
        import(reader, &control),
        Err(ImportError::Cancelled)
    ));
}

#[test]
fn read_failures_name_the_position() {
    struct Failing(usize);
    impl Read for Failing {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.0 += 1;
            if self.0 > 1 {
                return Err(io::Error::other("device removed"));
            }
            buffer[..HEADER.len()].copy_from_slice(HEADER.as_bytes());
            Ok(HEADER.len())
        }
    }
    let error = import(Failing(0), &JobControl::default()).unwrap_err();
    assert!(
        error.to_string().contains("near line 2: device removed"),
        "{error}"
    );
}

#[test]
fn opening_a_missing_file_names_the_path() {
    let error = open("does-not-exist.csv".as_ref(), &JobControl::default()).unwrap_err();
    assert!(error.to_string().contains("does-not-exist.csv"));
}

#[test]
fn progress_counts_every_byte() {
    let control = JobControl::default();
    let text = format!("{HEADER}0,1,2,3,4\n");
    import(text.as_bytes(), &control).unwrap();
    assert_eq!(control.bytes_processed(), text.len() as u64);
}

#[test]
fn quotes_never_span_lines() {
    let error = parse("0,1,2,3,4\n1,\"2,3,4,5\n2,1,2,3,4\n3,1\",2,3,4\n").unwrap_err();
    assert!(
        matches!(error, ImportError::UnclosedQuote { line: 3 }),
        "{error}"
    );
    assert_eq!(
        parse("\"7\",\"1\",\"-2\",\"3\",\"4\"\n").unwrap().times(),
        [7]
    );
    for (body, expected) in [
        (
            "0,\"1,5\",2,3,4\n",
            "east_m \"1,5\", which is not a decimal",
        ),
        ("0,\"1\"5,2,3,4\n", "which is not a decimal"),
        ("0,\"\",2,3,4\n", "no value for east_m"),
        ("0,\"1\"\"\",2,3,4\n", "which is not a decimal"),
    ] {
        let message = parse(body).unwrap_err().to_string();
        assert!(message.contains(expected), "{body:?} gave {message:?}");
    }
}

#[test]
fn an_endless_line_is_rejected_with_bounded_memory() {
    struct Zeros(u64);
    impl Read for Zeros {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.0 += buffer.len() as u64;
            assert!(self.0 < 1 << 20, "import kept buffering one line");
            buffer.fill(b'0');
            Ok(buffer.len())
        }
    }
    let reader = HEADER.as_bytes().chain(Zeros(0));
    let error = import(reader, &JobControl::default()).unwrap_err();
    assert!(
        matches!(error, ImportError::LineTooLong { line: 2 }),
        "{error}"
    );
}

/// Reads a file and a stream of the same bytes, which take different paths through the importer.
fn both(text: &[u8]) -> [Result<FlightLog, ImportError>; 2] {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(text).unwrap();
    [
        open(file.path(), &JobControl::default()),
        import(text, &JobControl::default()),
    ]
}

/// A slow reader that shares nothing with the importer.
fn reference(text: &[u8]) -> (Vec<(i64, [f64; 4], u64)>, usize) {
    let mut rows = Vec::new();
    let mut reversals = 0;
    let mut previous = i64::MIN;
    for (line, text) in (1..).zip(text.split(|&byte| byte == b'\n')).skip(1) {
        let mut reader = csv::ReaderBuilder::new()
            .has_headers(false)
            .buffer_capacity(256)
            .trim(csv::Trim::All)
            .from_reader(text.trim_ascii());
        let Some(record) = reader.records().next().map(Result::unwrap) else {
            continue;
        };
        let time = record[0].parse().unwrap();
        let values = std::array::from_fn(|slot| record[slot + 1].parse().unwrap());
        reversals += usize::from(time < previous);
        previous = time;
        rows.push((time, values, line));
    }
    rows.sort_by_key(|row| (row.0, row.2));
    rows.dedup_by_key(|row| row.0);
    (rows, reversals)
}

fn assert_matches(log: &FlightLog, text: &[u8]) {
    let (rows, reversals) = reference(text);
    assert_eq!(log.report().time_reversals, reversals);
    assert_eq!(log.len(), rows.len());
    for (index, (time, values, line)) in rows.into_iter().enumerate() {
        assert_eq!(
            (log.times()[index], u64::from(log.line(index))),
            (time, line)
        );
        for (channel, value) in Channel::ALL.into_iter().zip(values) {
            assert_eq!(
                log.channel(channel)[index].to_bits(),
                value.to_bits(),
                "line {line}"
            );
        }
    }
}

fn number() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => (-1e4f64..1e4, 0usize..9).prop_map(|(value, places)| format!("{value:.places$}")),
        2 => (-1e9f64..1e9).prop_map(|value| value.to_string()),
        1 => (-1e9f64..1e9).prop_map(|value| format!("{value:e}")),
        1 => prop::sample::select(vec![
            "0", "-0", "-0.0", "+1.5", "5.", ".5", "1000000000", "-1000000000.000",
            "0.1000000000000000055511151231257827", "00000000000000000012.5",
        ]).prop_map(str::to_owned),
        1 => (-1e3f64..1e3).prop_map(|value| format!(" {value}\t")),
        1 => (-1e3f64..1e3).prop_map(|value| format!("\"{value}\"")),
    ]
}

fn table() -> impl Strategy<Value = String> {
    let time = prop_oneof![
        6 => (-50i64..50).prop_map(|time| time.to_string()),
        2 => any::<i64>().prop_map(|time| time.to_string()),
        1 => (0i64..50).prop_map(|time| format!("+{time}")),
    ];
    let end = prop::sample::select(vec!["\n", "\n", "\n", "\r\n", "\n\n"]);
    let row = (time, prop::array::uniform4(number()), end);
    (prop::collection::vec(row, 0..80), any::<bool>()).prop_map(|(rows, is_terminated)| {
        let mut text = HEADER.to_owned();
        for (time, values, end) in rows {
            text.push_str(&format!("{time},{}{end}", values.join(",")));
        }
        text.truncate(if is_terminated {
            text.len()
        } else {
            text.trim_end().len()
        });
        text
    })
}

proptest! {
    #[test]
    fn both_import_paths_match_an_independent_reader(text in table()) {
        for log in both(text.as_bytes()) {
            assert_matches(&log.unwrap(), text.as_bytes());
        }
    }

    #[test]
    fn damaged_files_fail_the_same_way_on_both_paths(
        text in table(),
        damage in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..4),
    ) {
        let mut bytes = text.into_bytes();
        for (at, byte) in damage {
            let at = at.index(bytes.len());
            bytes[at] = byte;
        }
        let [file, stream] = both(&bytes).map(|result| match result {
            Ok(log) => Ok((log.times().to_vec(), lines(&log), log.report().clone())),
            Err(error) => Err(error.to_string()),
        });
        prop_assert_eq!(file, stream);
    }
}

/// Large enough for many blocks, with every irregularity near and away from their edges.
#[test]
fn a_file_of_many_blocks_matches_an_independent_reader() {
    let mut text = HEADER.to_owned();
    for row in 0..60_000_i64 {
        let time = match row % 1000 {
            7 => row - 5,
            8 => row - 1,
            _ => row,
        };
        let value = (row * 7919 % 100_003) as f64 / 97.0;
        let end = if row % 777 == 0 { "\r\n\n \n" } else { "\n" };
        text.push_str(&format!("{time},{value},{value:.3},-{value:.1},{row}{end}"));
    }
    for log in both(text.as_bytes()) {
        let log = log.unwrap();
        assert_matches(&log, text.as_bytes());
        assert!(!log.report().unterminated);
    }

    let lines = text.lines().count();
    for (row, expected) in [
        ("9,9", "truncated"),
        ("9,\"9,9,9,9", "quote"),
        ("9,x,9,9,9", "east_m"),
    ] {
        let broken = format!("{text}{row}\n1,1,1,1,1\n");
        for result in both(broken.as_bytes()) {
            let message = result.unwrap_err().to_string();
            assert!(
                message.contains(&format!("Line {}", lines + 1)),
                "{message}"
            );
            assert!(message.contains(expected), "{message}");
        }
    }
    let long = format!("{text}{}\n", "9".repeat(3_000_000));
    for result in both(long.as_bytes()) {
        let line = lines as u64 + 1;
        assert!(matches!(result, Err(ImportError::LineTooLong { line: found }) if found == line));
    }
}
