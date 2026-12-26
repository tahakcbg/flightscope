#![warn(clippy::unwrap_used, clippy::expect_used)]

pub mod control;
pub mod import;
pub mod log;

pub use control::JobControl;
pub use import::{ImportError, import, open};
pub use log::{Channel, FlightLog, ImportReport, Sample, TimeAnomaly, TimeAnomalyKind};

pub const SAMPLE_FLIGHT: &[u8] = include_bytes!("../../../fixtures/survey.csv");
