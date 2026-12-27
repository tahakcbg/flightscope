use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::Value;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/survey.csv");

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_flightscope-cli"))
        .args(args)
        .output()
        .unwrap()
}

fn stdout(args: &[&str]) -> String {
    let output = run(args);
    assert!(output.status.success(), "{}", stderr(&output));
    String::from_utf8(output.stdout).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn json_answers_the_supplied_queries() {
    let expected: Value =
        serde_json::from_str(include_str!("../../../fixtures/expected.json")).unwrap();
    let queries = expected["queries"].as_array().unwrap();
    let mut args = vec![
        "inspect".to_owned(),
        FIXTURE.to_owned(),
        "--json".to_owned(),
    ];
    for query in queries {
        args.push(format!("--at={}", query["time_ms"]));
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let actual: Value = serde_json::from_str(&stdout(&args)).unwrap();

    for (key, source) in [
        ("input_rows", "input_rows_excluding_header"),
        ("unique_samples", "unique_samples"),
        ("duplicate_rows", "duplicate_rows"),
        ("adjacent_time_reversals", "adjacent_time_reversals"),
        ("first_ms", "first_ms"),
        ("last_ms", "last_ms"),
        ("gap_threshold_ms", "gap_threshold_ms"),
    ] {
        assert_eq!(actual[key], expected[source], "{key}");
    }
    assert_eq!(actual["gaps"][0]["estimated_missing_samples"], 49);
    let answers = actual["queries"].as_array().unwrap();
    assert_eq!(answers.len(), queries.len());
    for (answer, query) in answers.iter().zip(queries) {
        for (key, value) in query.as_object().unwrap() {
            assert_eq!(&answer[key], value, "{key} at {}", query["time_ms"]);
        }
    }
}

#[test]
fn text_reports_the_gap_and_the_unknown_reading() {
    let report = stdout(&[
        "inspect", "--sample", "--at", "22500", "--at", "35050", "--at", "-1",
    ]);
    for expected in [
        "20000 to 25000 ms, 5000 ms without samples, about 49 missing",
        "Line 103: 10000 ms repeats line 102",
        "Line 305: 35000 ms is earlier than the row above",
        "22500 ms: unknown, last valid at 20000 ms, recovered at 25000 ms",
        "35050 ms: estimated east",
        "-1 ms: outside the recording",
    ] {
        assert!(
            report.contains(expected),
            "{expected:?} missing in\n{report}"
        );
    }
}

#[test]
fn a_custom_threshold_changes_the_gaps() {
    let report = stdout(&["inspect", "--sample", "--gap-threshold-ms", "5000"]);
    assert!(report.contains("Gaps over 5000 ms     0"), "{report}");
    let output = run(&["inspect", "--sample", "--gap-threshold-ms", "0"]);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn conflicts_and_missing_newlines_are_reported() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("conflict.csv");
    fs::write(
        &path,
        "time_ms,east_m,north_m,altitude_m,speed_mps\n1,0,0,0,0\n1,9,0,0,0",
    )
    .unwrap();
    let report = stdout(&["inspect", text(&path)]);
    assert!(report.contains("Line 3: 1 ms disagrees with line 2, which was kept"));
    assert!(report.contains("no newline"));
}

#[test]
fn exports_round_trip_through_the_cli() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("part.csv");
    let message = stdout(&[
        "export",
        FIXTURE,
        "--from",
        "19000",
        "--to",
        "26000",
        "--output",
        text(&path),
    ]);
    assert!(
        message.starts_with("Wrote 22 samples from 19000 to 26000 ms"),
        "{message}"
    );
    let report = stdout(&["inspect", text(&path)]);
    assert!(report.contains("20000 to 25000 ms"));
}

#[test]
fn failures_exit_with_an_explanation() {
    let output = run(&["inspect", "missing.csv"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).starts_with("error: Cannot open missing.csv"));

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("none.csv");
    let output = run(&[
        "export",
        "--sample",
        "--from",
        "20001",
        "--to",
        "24999",
        "--output",
        text(&path),
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("No samples were recorded"));
    assert!(!path.exists());

    assert_eq!(run(&["inspect"]).status.code(), Some(2));
    assert_eq!(
        run(&["inspect", FIXTURE, "--sample"]).status.code(),
        Some(2)
    );
}

fn hourly(folder: &Path, rows: i64) -> std::path::PathBuf {
    let mut csv = "time_ms,east_m,north_m,altitude_m,speed_mps\n".to_owned();
    for row in 0..rows {
        csv.push_str(&format!("{},0,0,0,0\n", row * 3_600_000));
    }
    let path = folder.join("hourly.csv");
    fs::write(&path, csv).unwrap();
    path
}

#[test]
fn json_lists_every_gap_in_order_with_sorted_keys() {
    let folder = tempfile::tempdir().unwrap();
    let path = hourly(folder.path(), 20_000);
    let text = stdout(&["inspect", text(&path), "--json", "--at", "1", "--at", "0"]);
    let report: Value = serde_json::from_str(&text).unwrap();
    let gaps = report["gaps"].as_array().unwrap();
    assert_eq!(gaps.len(), 19_999);
    for (ordinal, gap) in gaps.iter().enumerate() {
        assert_eq!(gap["left_ms"], ordinal * 3_600_000);
        assert_eq!(gap["estimated_missing_samples"], Value::Null);
    }
    assert_eq!(report["queries"][0]["status"], "gap");
    assert_eq!(report["queries"][1]["status"], "observed");
    assert_eq!(text, serde_json::to_string_pretty(&report).unwrap() + "\n");
}

#[test]
fn json_describes_empty_and_extreme_recordings() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("log.csv");
    let header = "time_ms,east_m,north_m,altitude_m,speed_mps\n";
    fs::write(&path, header).unwrap();
    let report: Value = serde_json::from_str(&stdout(&["inspect", text(&path), "--json"])).unwrap();
    assert_eq!(report["first_ms"], Value::Null);
    assert_eq!(report["gaps"], Value::Array(Vec::new()));

    fs::write(
        &path,
        format!("{header}{},0,0,0,0\n{},0,0,0,0\n", i64::MIN, i64::MAX),
    )
    .unwrap();
    let report: Value = serde_json::from_str(&stdout(&["inspect", text(&path), "--json"])).unwrap();
    assert_eq!(report["gaps"][0]["left_ms"], i64::MIN);
    assert_eq!(report["median_interval_ms"], u64::MAX);
}

#[test]
fn a_reader_that_leaves_early_is_not_an_error() {
    let folder = tempfile::tempdir().unwrap();
    let path = hourly(folder.path(), 50_000);
    for format in [&["--json"][..], &[]] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_flightscope-cli"))
            .args(["inspect", text(&path)])
            .args(format)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut start = [0; 100];
        child.stdout.take().unwrap().read_exact(&mut start).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
        assert_eq!(stderr(&output), "");
    }
}
