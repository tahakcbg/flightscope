#![warn(clippy::unwrap_used, clippy::expect_used)]

pub mod app;
pub mod buffers;
pub mod camera;
mod charts;
pub mod detail;
mod events;
pub mod format;
mod inspector;
pub mod jobs;
mod keys;
mod labels;
pub mod recording;
pub mod route;
pub mod scene;
pub mod theme;
pub mod time_axis;
mod timeline;
mod toolbar;
mod tree;
mod viewport;
mod welcome;
mod widgets;

pub use app::{Action, FlightScope};
