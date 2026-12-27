use std::fs::{self, Permissions};
use std::io::{self, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;
use thiserror::Error;

use crate::control::{Cancelled, JobControl};
use crate::log::{FlightLog, HEADER};
use crate::parallel;

const PART_ROWS: usize = 4096;
const PARTS_PER_WRITE: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportSummary {
    pub path: PathBuf,
    pub rows: usize,
    pub first_ms: i64,
    pub last_ms: i64,
}

#[derive(Debug, Error)]
pub enum ExportError {
    #[error("The interval starts at {start_ms} ms, after its end at {end_ms} ms.")]
    ReversedInterval { start_ms: i64, end_ms: i64 },
    #[error("No samples were recorded from {start_ms} to {end_ms} ms. Select a wider interval.")]
    NoSamples { start_ms: i64, end_ms: i64 },
    #[error("{} is the open source log. Choose another file name.", path.display())]
    OverwritesSource { path: PathBuf },
    #[error("{} is not a regular file. Choose another file name.", path.display())]
    NotAFile { path: PathBuf },
    #[error("{} is read-only. Choose another file name.", path.display())]
    ReadOnly { path: PathBuf },
    #[error("Cannot write {}: {source}. Check the folder and free space.", path.display())]
    Write { path: PathBuf, source: io::Error },
    #[error("Export cancelled. No file was written or changed.")]
    Cancelled,
}

/// Writes an inclusive interval to a new file and renames it over `path` as the last step.
///
/// The export commits through `control` after the data is on disk and before the rename. A
/// cancellation that is accepted therefore means that `path` is unchanged.
pub fn export_interval(
    log: &FlightLog,
    (start_ms, end_ms): (i64, i64),
    path: &Path,
    control: &JobControl,
) -> Result<ExportSummary, ExportError> {
    if start_ms > end_ms {
        return Err(ExportError::ReversedInterval { start_ms, end_ms });
    }
    let rows = log.count_before(start_ms)..log.count_through(end_ms);
    if rows.is_empty() {
        return Err(ExportError::NoSamples { start_ms, end_ms });
    }
    let destination = Destination::resolve(log.source(), path)?;
    let summary = ExportSummary {
        path: path.to_owned(),
        rows: rows.len(),
        first_ms: log.times()[rows.start],
        last_ms: log.times()[rows.end - 1],
    };
    destination
        .stage()
        .map_err(Failure::Io)
        .and_then(|staged| transfer(log, rows, staged, control))
        .map_err(|failure| match failure {
            Failure::Cancelled => ExportError::Cancelled,
            Failure::Io(source) => ExportError::Write {
                path: path.to_owned(),
                source,
            },
        })?;
    Ok(summary)
}

#[derive(Debug)]
enum Failure {
    Cancelled,
    Io(io::Error),
}

impl From<Cancelled> for Failure {
    fn from(_: Cancelled) -> Self {
        Self::Cancelled
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

trait Staged: Write {
    fn sync(&mut self) -> io::Result<()>;
    fn publish(self) -> io::Result<()>;
}

fn transfer(
    log: &FlightLog,
    rows: Range<usize>,
    mut staged: impl Staged,
    control: &JobControl,
) -> Result<(), Failure> {
    writeln!(staged, "{}", HEADER.join(","))?;
    for start in rows.clone().step_by(PART_ROWS * PARTS_PER_WRITE) {
        let end = rows.end.min(start + PART_ROWS * PARTS_PER_WRITE);
        let parts = (start..end)
            .step_by(PART_ROWS)
            .map(|start| start..end.min(start + PART_ROWS))
            .collect();
        for text in parallel::map(parts, || (), |(), part| format_rows(log, part, control)) {
            staged.write_all(&text?)?;
        }
    }
    staged.flush()?;
    control.checkpoint()?;
    staged.sync()?;
    if !control.commit() {
        return Err(Failure::Cancelled);
    }
    staged.publish()?;
    Ok(())
}

fn format_rows(
    log: &FlightLog,
    rows: Range<usize>,
    control: &JobControl,
) -> Result<Vec<u8>, Failure> {
    control.checkpoint()?;
    let mut text = Vec::with_capacity(rows.len() * 64);
    for row in rows {
        let sample = log.sample(row);
        writeln!(
            text,
            "{},{},{},{},{}",
            sample.time_ms, sample.east_m, sample.north_m, sample.altitude_m, sample.speed_mps
        )?;
    }
    Ok(text)
}

struct Destination {
    path: PathBuf,
    replaced: Option<Permissions>,
}

impl Destination {
    fn resolve(source: Option<&Path>, path: &Path) -> Result<Self, ExportError> {
        let owned = || path.to_owned();
        let failed = |source| ExportError::Write {
            path: owned(),
            source,
        };
        match fs::symlink_metadata(path) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    path: owned(),
                    replaced: None,
                });
            }
            Err(error) => return Err(failed(error)),
        }
        let target = fs::canonicalize(path).map_err(failed)?;
        let metadata = fs::metadata(&target).map_err(failed)?;
        if source.is_some_and(|source| is_same_file(source, &target)) {
            return Err(ExportError::OverwritesSource { path: owned() });
        }
        if !metadata.is_file() {
            return Err(ExportError::NotAFile { path: owned() });
        }
        if metadata.permissions().readonly() {
            return Err(ExportError::ReadOnly { path: owned() });
        }
        Ok(Self {
            path: target,
            replaced: Some(metadata.permissions()),
        })
    }

    fn stage(self) -> io::Result<StagedFile> {
        let folder = match self.path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        let mut builder = tempfile::Builder::new();
        builder.prefix(".flightscope-").suffix(".partial");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(Permissions::from_mode(0o666));
        }
        let file = builder.tempfile_in(folder)?;
        if let Some(permissions) = self.replaced {
            file.as_file().set_permissions(permissions)?;
        }
        Ok(StagedFile {
            file,
            path: self.path,
        })
    }
}

#[cfg(unix)]
fn is_same_file(source: &Path, target: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(source), fs::metadata(target)) {
        (Ok(source), Ok(target)) => (source.dev(), source.ino()) == (target.dev(), target.ino()),
        _ => false,
    }
}

#[cfg(not(unix))]
fn is_same_file(source: &Path, target: &Path) -> bool {
    fs::canonicalize(source).is_ok_and(|source| source == target)
}

struct StagedFile {
    file: NamedTempFile,
    path: PathBuf,
}

impl Write for StagedFile {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.file.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Staged for StagedFile {
    fn sync(&mut self) -> io::Result<()> {
        self.file.as_file().sync_all()
    }

    fn publish(self) -> io::Result<()> {
        self.file.persist(self.path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::{SAMPLE_FLIGHT, import};

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Stage {
        Write,
        Flush,
        Sync,
        Publish,
    }

    struct Scripted<'a> {
        at: Stage,
        act: &'a dyn Fn() -> io::Result<()>,
        published: &'a Cell<bool>,
    }

    impl Scripted<'_> {
        fn reach(&self, stage: Stage) -> io::Result<()> {
            if stage == self.at {
                (self.act)()
            } else {
                Ok(())
            }
        }
    }

    impl Write for Scripted<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.reach(Stage::Write).map(|()| bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            self.reach(Stage::Flush)
        }
    }

    impl Staged for Scripted<'_> {
        fn sync(&mut self) -> io::Result<()> {
            self.reach(Stage::Sync)
        }

        fn publish(self) -> io::Result<()> {
            self.reach(Stage::Publish)?;
            self.published.set(true);
            Ok(())
        }
    }

    const STAGES: [Stage; 4] = [Stage::Write, Stage::Flush, Stage::Sync, Stage::Publish];

    fn run(
        at: Stage,
        control: &JobControl,
        act: &dyn Fn() -> io::Result<()>,
    ) -> (Result<(), Failure>, bool) {
        let log = import(SAMPLE_FLIGHT, &JobControl::default()).unwrap();
        let published = Cell::new(false);
        let staged = Scripted {
            at,
            act,
            published: &published,
        };
        let result = transfer(&log, 0..log.len(), staged, control);
        (result, published.get())
    }

    #[test]
    fn cancelling_before_the_commit_point_never_publishes() {
        for stage in [Stage::Write, Stage::Flush, Stage::Sync] {
            let control = JobControl::default();
            let (result, published) = run(stage, &control, &|| {
                assert!(control.cancel());
                Ok(())
            });
            assert!(matches!(result, Err(Failure::Cancelled)), "{stage:?}");
            assert!(!published, "{stage:?}");
        }
    }

    #[test]
    fn cancelling_after_the_commit_point_is_refused_and_the_export_completes() {
        let control = JobControl::default();
        let (result, published) = run(Stage::Publish, &control, &|| {
            assert!(!control.cancel());
            Ok(())
        });
        assert!(result.is_ok() && published);
    }

    #[test]
    fn a_failure_at_any_stage_is_reported_and_never_publishes() {
        for stage in STAGES {
            let (result, published) = run(stage, &JobControl::default(), &|| {
                Err(io::Error::other(format!("{stage:?} failed")))
            });
            let Err(Failure::Io(error)) = result else {
                panic!("{stage:?} gave {result:?}");
            };
            assert_eq!(error.to_string(), format!("{stage:?} failed"));
            assert!(!published, "{stage:?}");
        }
    }

    #[test]
    fn a_failed_rename_removes_the_temporary_file() {
        let folder = tempfile::tempdir().unwrap();
        let destination = Destination {
            path: folder.path().join("part.csv"),
            replaced: None,
        };
        let staged = destination.stage().unwrap();
        fs::create_dir(folder.path().join("part.csv")).unwrap();
        fs::write(folder.path().join("part.csv").join("inside"), "").unwrap();
        assert!(staged.publish().is_err());
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}
