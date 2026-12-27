#![warn(clippy::unwrap_used, clippy::expect_used)]

pub mod control;
pub mod export;
pub mod flight;
pub mod import;
pub mod log;
mod marks;
pub mod parallel;
pub mod playback;
mod record;
pub mod reduce;

pub use control::{Cancelled, JobControl};
pub use export::{ExportError, ExportSummary, export_interval};
pub use flight::{Estimate, Flight, Gap, GapThreshold, Reading};
pub use import::{ImportError, import, open};
pub use log::{Channel, FlightLog, ImportReport, Sample, TimeAnomaly, TimeAnomalyKind};
pub use playback::{Playback, SPEEDS};
pub use reduce::{GapBand, Pyramid, TimeWindow, Trace, visible_range};

pub const SAMPLE_FLIGHT: &[u8] = include_bytes!("../../../fixtures/survey.csv");
