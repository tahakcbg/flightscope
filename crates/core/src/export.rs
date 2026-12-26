use std::fs;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;
use thiserror::Error;

use crate::control::JobControl;
use crate::log::{FlightLog, HEADER};

const ROWS_PER_CHECK: usize = 4096;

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
    #[error("Cannot write {}: {source}. Check the folder and free space.", path.display())]
    Write { path: PathBuf, source: io::Error },
    #[error("Export cancelled. No file was written.")]
    Cancelled,
}

pub fn export_interval(
    log: &FlightLog,
    (start_ms, end_ms): (i64, i64),
    path: &Path,
    control: &JobControl,
) -> Result<ExportSummary, ExportError> {
    if start_ms > end_ms {
        return Err(ExportError::ReversedInterval { start_ms, end_ms });
    }
    let first = log.times().partition_point(|&t| t < start_ms);
    let end = log.times().partition_point(|&t| t <= end_ms);
    if first == end {
        return Err(ExportError::NoSamples { start_ms, end_ms });
    }
    if log
        .source()
        .is_some_and(|source| is_same_file(source, path))
    {
        return Err(ExportError::OverwritesSource {
            path: path.to_owned(),
        });
    }
    let write_error = |source| ExportError::Write {
        path: path.to_owned(),
        source,
    };
    let mut writer = BufWriter::new(create_sibling(path).map_err(write_error)?);
    writeln!(writer, "{}", HEADER.join(",")).map_err(write_error)?;
    for row in first..end {
        if (row - first) % ROWS_PER_CHECK == 0 && control.is_cancelled() {
            return Err(ExportError::Cancelled);
        }
        let sample = log.sample(row);
        writeln!(
            writer,
            "{},{},{},{},{}",
            sample.time_ms, sample.east_m, sample.north_m, sample.altitude_m, sample.speed_mps
        )
        .map_err(write_error)?;
    }
    let file = writer
        .into_inner()
        .map_err(|error| write_error(error.into_error()))?;
    file.as_file().sync_all().map_err(write_error)?;
    file.persist(path)
        .map_err(|error| write_error(error.error))?;
    Ok(ExportSummary {
        path: path.to_owned(),
        rows: end - first,
        first_ms: log.times()[first],
        last_ms: log.times()[end - 1],
    })
}

fn is_same_file(source: &Path, target: &Path) -> bool {
    match (fs::canonicalize(source), fs::canonicalize(target)) {
        (Ok(source), Ok(target)) => source == target,
        _ => source == target,
    }
}

fn create_sibling(path: &Path) -> io::Result<NamedTempFile> {
    let folder = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let mut builder = tempfile::Builder::new();
    builder.prefix(".flightscope-").suffix(".partial");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o666));
    }
    builder.tempfile_in(folder)
}
