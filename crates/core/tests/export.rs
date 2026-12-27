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

#[test]
fn an_accepted_cancellation_and_a_finished_export_exclude_each_other() {
    let control = JobControl::default();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("part.csv");
    export_interval(&sample(), (0, 60_000), &path, &control).unwrap();
    assert!(!control.cancel());
    assert!(path.exists());
}

#[test]
fn only_regular_files_are_replaced() {
    let folder = tempfile::tempdir().unwrap();
    let result = export_interval(&sample(), (0, 1000), folder.path(), &JobControl::default());
    assert!(matches!(result, Err(ExportError::NotAFile { .. })));

    let path = folder.path().join("protected.csv");
    fs::write(&path, "previous").unwrap();
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions).unwrap();
    let result = export_interval(&sample(), (0, 1000), &path, &JobControl::default());
    assert!(matches!(result, Err(ExportError::ReadOnly { .. })));
    assert_eq!(fs::read_to_string(&path).unwrap(), "previous");
    assert_eq!(entries(folder.path()), 1);
}

#[cfg(unix)]
#[test]
fn links_lead_to_the_file_they_name() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("survey.csv");
    fs::write(&source, SAMPLE_FLIGHT).unwrap();
    let log = open(&source, &JobControl::default()).unwrap();
    let links = [
        folder.path().join("soft.csv"),
        folder.path().join("hard.csv"),
    ];
    symlink("survey.csv", &links[0]).unwrap();
    fs::hard_link(&source, &links[1]).unwrap();
    for link in &links {
        let result = export_interval(&log, (0, 1000), link, &JobControl::default());
        assert!(matches!(result, Err(ExportError::OverwritesSource { .. })));
    }
    assert_eq!(fs::read(&source).unwrap(), SAMPLE_FLIGHT);

    let real = folder.path().join("real.csv");
    let link = folder.path().join("link.csv");
    fs::write(&real, "previous").unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).unwrap();
    symlink("real.csv", &link).unwrap();
    export_interval(&log, (0, 1000), &link, &JobControl::default()).unwrap();
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert!(fs::read_to_string(&real).unwrap().starts_with("time_ms"));
    assert_eq!(
        fs::metadata(&real).unwrap().permissions().mode() & 0o777,
        0o640
    );

    let dangling = folder.path().join("dangling.csv");
    symlink("nowhere.csv", &dangling).unwrap();
    let result = export_interval(&log, (0, 1000), &dangling, &JobControl::default());
    assert!(matches!(result, Err(ExportError::Write { .. })));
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
