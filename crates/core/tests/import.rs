use std::io::{self, Read};

use flightscope_core::{
    Channel, FlightLog, ImportError, ImportReport, JobControl, TimeAnomalyKind, import, open,
};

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
