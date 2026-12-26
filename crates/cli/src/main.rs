#![warn(clippy::unwrap_used, clippy::expect_used)]

mod inspect;

use std::error::Error;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Args, Parser, Subcommand};
use flightscope_core::{
    Flight, GapThreshold, JobControl, SAMPLE_FLIGHT, export_interval, import, open,
};

#[derive(Parser)]
#[command(version, about = "Inspect and export recorded flight telemetry")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "Report gaps, time anomalies and readings at chosen times")]
    Inspect {
        #[command(flatten)]
        input: Input,
        #[arg(
            long,
            value_name = "MS",
            allow_negative_numbers = true,
            help = "Report the reading at this time, may be repeated"
        )]
        at: Vec<i64>,
        #[arg(long, help = "Print one JSON document")]
        json: bool,
    },
    #[command(about = "Write the samples of an inclusive interval to a CSV file")]
    Export {
        #[command(flatten)]
        input: Input,
        #[arg(
            long,
            value_name = "MS",
            allow_negative_numbers = true,
            help = "First log time to include, in milliseconds"
        )]
        from: i64,
        #[arg(
            long,
            value_name = "MS",
            allow_negative_numbers = true,
            help = "Last log time to include, in milliseconds"
        )]
        to: i64,
        #[arg(
            long,
            value_name = "FILE",
            help = "Destination, which cannot be the source log"
        )]
        output: PathBuf,
    },
}

#[derive(Args)]
struct Input {
    #[arg(
        required_unless_present = "sample",
        conflicts_with = "sample",
        help = "Telemetry CSV"
    )]
    file: Option<PathBuf>,
    #[arg(long, help = "Use the built-in sample flight")]
    sample: bool,
    #[arg(
        long,
        value_name = "MS",
        default_value_t = GapThreshold::DEFAULT_MS,
        value_parser = clap::value_parser!(u64).range(1..),
        help = "Longest interval between samples that is not a gap"
    )]
    gap_threshold_ms: u64,
}

impl Input {
    fn load(&self) -> Result<Flight, Box<dyn Error>> {
        let control = JobControl::default();
        let log = match &self.file {
            Some(path) => open(path, &control)?,
            None => import(SAMPLE_FLIGHT, &control)?,
        };
        let threshold =
            GapThreshold::from_millis(self.gap_threshold_ms).ok_or("The gap threshold is zero.")?;
        Ok(Flight::new(Arc::new(log), threshold))
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if is_broken_pipe(error.as_ref()) {
                return ExitCode::SUCCESS;
            }
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), Box<dyn Error>> {
    let mut stdout = io::stdout().lock();
    match cli.command {
        Command::Inspect { input, at, json } => {
            let flight = input.load()?;
            if json {
                serde_json::to_writer_pretty(&mut stdout, &inspect::json(&flight, &at))
                    .map_err(io::Error::from)?;
                writeln!(stdout)?;
            } else {
                inspect::text(&flight, &at, &mut stdout)?;
            }
        }
        Command::Export {
            input,
            from,
            to,
            output,
        } => {
            let flight = input.load()?;
            let summary =
                export_interval(flight.log(), (from, to), &output, &JobControl::default())?;
            writeln!(
                stdout,
                "Wrote {} samples from {} to {} ms to {}",
                summary.rows,
                summary.first_ms,
                summary.last_ms,
                summary.path.display()
            )?;
        }
    }
    Ok(())
}

fn is_broken_pipe(error: &(dyn Error + 'static)) -> bool {
    error
        .downcast_ref::<io::Error>()
        .is_some_and(|error| error.kind() == io::ErrorKind::BrokenPipe)
}
