use std::sync::Arc;

use flightscope_core::{
    Estimate, Flight, GapThreshold, JobControl, Reading, SAMPLE_FLIGHT, TimeAnomalyKind, import,
};
use serde_json::Value;

fn expected() -> Value {
    serde_json::from_str(include_str!("../../../fixtures/expected.json")).unwrap()
}

fn sample_flight() -> Flight {
    let log = import(SAMPLE_FLIGHT, &JobControl::default()).unwrap();
    Flight::new(Arc::new(log), GapThreshold::default())
}

#[test]
fn import_report_matches_the_supplied_counts() {
    let expected = expected();
    let flight = sample_flight();
    let log = flight.log();
    let report = log.report();

    assert_eq!(report.input_rows, expected["input_rows_excluding_header"]);
    assert_eq!(log.len(), expected["unique_samples"]);
    assert_eq!(report.duplicate_rows, expected["duplicate_rows"]);
    assert_eq!(report.time_reversals, expected["adjacent_time_reversals"]);
    assert_eq!(report.conflicting_rows, 0);
    assert!(!report.unterminated);
    let (first, last) = log.bounds().unwrap();
    assert_eq!(first, expected["first_ms"].as_i64().unwrap());
    assert_eq!(last, expected["last_ms"].as_i64().unwrap());
    assert_eq!(
        flight.threshold().as_millis(),
        expected["gap_threshold_ms"].as_u64().unwrap()
    );
}

#[test]
fn gaps_match_the_supplied_intervals() {
    let expected = expected();
    let flight = sample_flight();
    let gaps = expected["gaps"].as_array().unwrap();
    assert_eq!(flight.median_interval_ms(), Some(100));
    assert_eq!(flight.regular_interval_ms(), Some(100));
    assert_eq!(flight.gap_count(), gaps.len());
    for (ordinal, expected) in gaps.iter().enumerate() {
        let gap = flight.gap(ordinal).unwrap();
        assert_eq!(gap.left_ms, expected["left_ms"].as_i64().unwrap());
        assert_eq!(gap.right_ms, expected["right_ms"].as_i64().unwrap());
        assert_eq!(
            flight.missing_samples(&gap),
            expected["missing_samples_at_10hz"].as_u64()
        );
    }
}

#[test]
fn all_supplied_queries_match() {
    let expected = expected();
    let flight = sample_flight();
    let times = flight.log().times();
    let queries = expected["queries"].as_array().unwrap();
    assert_eq!(queries.len(), 13);
    for query in queries {
        let time_ms = query["time_ms"].as_i64().unwrap();
        let reading = flight.locate(time_ms);
        match query["status"].as_str().unwrap() {
            "out_of_range" => assert!(
                matches!(reading, Reading::BeforeStart | Reading::AfterEnd),
                "{time_ms}: {reading:?}"
            ),
            "observed" => {
                let Reading::Observed { index } = reading else {
                    panic!("{time_ms}: {reading:?}");
                };
                assert_eq!(times[index], time_ms);
            }
            "gap" => {
                let Reading::Gap { left } = reading else {
                    panic!("{time_ms}: {reading:?}");
                };
                assert_eq!(times[left], query["last_valid_ms"].as_i64().unwrap());
                assert_eq!(flight.estimate(time_ms), Estimate::Unknown);
            }
            "between_samples" => {
                let Reading::Between { left } = reading else {
                    panic!("{time_ms}: {reading:?}");
                };
                assert_eq!(times[left], query["left_ms"].as_i64().unwrap());
                assert_eq!(times[left + 1], query["right_ms"].as_i64().unwrap());
            }
            status => panic!("unrecognised status {status}"),
        }
    }
}

#[test]
fn anomalies_point_at_the_original_lines() {
    let flight = sample_flight();
    let anomalies: Vec<_> = flight
        .log()
        .report()
        .anomalies
        .iter()
        .map(|anomaly| (anomaly.line, anomaly.time_ms, anomaly.kind))
        .collect();
    assert_eq!(
        anomalies,
        [
            (305, 35_000, TimeAnomalyKind::Reversal),
            (103, 10_000, TimeAnomalyKind::Duplicate { kept_line: 102 }),
        ]
    );
    let lines: Vec<&str> = std::str::from_utf8(SAMPLE_FLIGHT)
        .unwrap()
        .lines()
        .collect();
    assert!(lines[304].starts_with("35000,"));
    assert_eq!(lines[101], lines[102]);
}
