use std::fs;
use std::path::Path;

use flightscope_core::{
    Channel, ExportError, FlightLog, JobControl, SAMPLE_FLIGHT, export_interval, import, open,
};
use proptest::prelude::*;

fn sample() -> FlightLog {
    import(SAMPLE_FLIGHT, &JobControl::default()).unwrap()
}

fn entries(folder: &Path) -> usize {
    fs::read_dir(folder).unwrap().count()
}

#[test]
fn an_exported_interval_reopens_with_identical_values_and_gap() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("interval.csv");
    let log = sample();
    let summary = export_interval(&log, (19_950, 25_050), &path, &JobControl::default()).unwrap();
    assert_eq!(
        (summary.rows, summary.first_ms, summary.last_ms),
        (2, 20_000, 25_000)
    );
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("time_ms,east_m,north_m,altitude_m,speed_mps\n20000,"));
    let reopened = open(&path, &JobControl::default()).unwrap();
    assert_eq!(reopened.times(), [20_000, 25_000]);
    assert_eq!(entries(folder.path()), 1);
}

#[test]
fn an_interval_without_samples_writes_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("gap.csv");
    let result = export_interval(&sample(), (20_001, 24_999), &path, &JobControl::default());
    assert!(matches!(result, Err(ExportError::NoSamples { .. })));
    let result = export_interval(&sample(), (10, 0), &path, &JobControl::default());
    assert!(matches!(result, Err(ExportError::ReversedInterval { .. })));
    assert_eq!(entries(folder.path()), 0);
}

#[test]
fn the_source_log_cannot_be_overwritten() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("survey.csv");
    fs::write(&path, SAMPLE_FLIGHT).unwrap();
    let log = open(&path, &JobControl::default()).unwrap();
    let alias = folder.path().join(".").join("survey.csv");
    let result = export_interval(&log, (0, 1000), &alias, &JobControl::default());
    assert!(matches!(result, Err(ExportError::OverwritesSource { .. })));
    assert_eq!(fs::read(&path).unwrap(), SAMPLE_FLIGHT);
}

#[test]
fn a_cancelled_export_leaves_the_previous_file_untouched() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("kept.csv");
    fs::write(&path, "previous").unwrap();
    let control = JobControl::default();
    control.cancel();
    let result = export_interval(&sample(), (0, 60_000), &path, &control);
    assert!(matches!(result, Err(ExportError::Cancelled)));
    assert_eq!(fs::read_to_string(&path).unwrap(), "previous");
    assert_eq!(entries(folder.path()), 1);
}

#[test]
fn an_unwritable_folder_is_reported() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("missing").join("out.csv");
    let error = export_interval(&sample(), (0, 1000), &path, &JobControl::default()).unwrap_err();
    assert!(error.to_string().starts_with("Cannot write"));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn export_then_import_is_lossless(
        rows in prop::collection::btree_map(any::<i64>(), prop::array::uniform4(-1e9f64..1e9), 1..40),
    ) {
        let mut csv = "time_ms,east_m,north_m,altitude_m,speed_mps\n".to_owned();
        for (time, [a, b, c, d]) in &rows {
            csv.push_str(&format!("{time},{a},{b},{c},{d}\n"));
        }
        let log = import(csv.as_bytes(), &JobControl::default()).unwrap();
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("all.csv");
        export_interval(&log, (i64::MIN, i64::MAX), &path, &JobControl::default()).unwrap();
        let reopened = open(&path, &JobControl::default()).unwrap();
        prop_assert_eq!(reopened.times(), log.times());
        for channel in Channel::ALL {
            prop_assert_eq!(reopened.channel(channel), log.channel(channel));
        }
    }
}
