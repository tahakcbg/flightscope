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
pub use flight::{Estimate, Flight, Gap, GapThreshold, Reading, Travel};
pub use import::{ImportError, import, open};
pub use log::{Channel, FlightLog, HEADER, ImportReport, Sample, TimeAnomaly, TimeAnomalyKind};
pub use playback::{Playback, SPEEDS};
pub use reduce::{GapBand, Pyramid, TimeWindow, Trace, visible_range};

/// A short survey loop with one gap, one repeated row and one reversed pair.
pub const SAMPLE_FLIGHT: &[u8] = include_bytes!("../../../fixtures/survey.csv");

/// A synthetic five-minute survey flight from takeoff to landing, made by
/// `fixtures/generate_demo.py`.
pub const DEMO_FLIGHT: &[u8] = include_bytes!("../../../fixtures/demo.csv");
