#![warn(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

use clap::Parser;
use eframe::egui;
use flightscope::FlightScope;
use flightscope::recording::Source;

#[derive(Parser)]
#[command(
    version,
    about = "Inspect recorded flight telemetry in 3D and over time"
)]
struct Cli {
    #[arg(help = "Telemetry CSV to open")]
    file: Option<PathBuf>,
    #[arg(
        long,
        conflicts_with = "file",
        help = "Open the built-in demonstration flight"
    )]
    demo: bool,
    #[arg(
        long,
        conflicts_with_all = ["file", "demo"],
        help = "Open the built-in sample flight"
    )]
    sample: bool,
}

fn main() -> eframe::Result {
    let cli = Cli::parse();
    let icon =
        eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("FlightScope")
            .with_icon(icon)
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([960.0, 640.0]),
        ..Default::default()
    };
    eframe::run_native(
        "FlightScope",
        options,
        Box::new(move |cc| {
            let mut app = FlightScope::new(cc);
            let source = match cli {
                Cli { demo: true, .. } => Some(Source::Demo),
                Cli { sample: true, .. } => Some(Source::Sample),
                Cli { file, .. } => file.map(Source::File),
            };
            if let Some(source) = source {
                app.open(&cc.egui_ctx, source);
            }
            Ok(Box::new(app))
        }),
    )
}
