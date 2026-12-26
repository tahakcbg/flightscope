use std::error::Error;
use std::hint::black_box;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use flightscope_core::{
    Channel, Flight, GapThreshold, JobControl, Pyramid, TimeWindow, Trace, open,
};

const IMPORTS: usize = 10;
const SEEKS: usize = 100_000;
const WINDOWS: usize = 2_000;

fn main() -> Result<(), Box<dyn Error>> {
    let path: PathBuf = std::env::args_os()
        .nth(1)
        .ok_or("usage: measure <file.csv>")?
        .into();
    let mut imports = Vec::new();
    let mut indexes = Vec::new();
    let mut pyramids = Vec::new();
    let mut newest = None;
    for _ in 0..IMPORTS {
        drop(newest.take());
        let started = Instant::now();
        let log = Arc::new(open(&path, &JobControl::default())?);
        imports.push(started.elapsed());
        let started = Instant::now();
        let flight = Flight::new(Arc::clone(&log), GapThreshold::default());
        indexes.push(started.elapsed());
        let started = Instant::now();
        let pyramid = Pyramid::new(log.channel(Channel::Altitude));
        pyramids.push(started.elapsed());
        newest = Some((flight, pyramid));
    }
    let (flight, pyramid) = newest.ok_or("no import ran")?;
    let (first, last) = flight.log().bounds().ok_or("the log has no samples")?;
    println!("rows read       {}", flight.log().report().input_rows);
    println!("unique samples  {}", flight.log().len());
    println!("gaps            {}", flight.gap_count());

    let mut random = Xorshift(0x9e37_79b9_7f4a_7c15);
    let mut time = || first.saturating_add_unsigned(random.next() % (first.abs_diff(last) + 1));
    let seeks = (0..SEEKS)
        .map(|_| {
            let target = time();
            let started = Instant::now();
            black_box(flight.estimate(black_box(target)));
            started.elapsed()
        })
        .collect();
    let values = flight.log().channel(Channel::Altitude);
    let mut trace = Trace::default();
    let windows = (0..WINDOWS)
        .map(|_| {
            let (a, b) = (time(), time());
            let window = TimeWindow {
                start_ms: a.min(b),
                end_ms: a.max(b),
            };
            let started = Instant::now();
            trace.rebuild(&flight, values, &pyramid, window, 1500);
            started.elapsed()
        })
        .collect();

    report("parse and sort", imports);
    report("index gaps", indexes);
    report("build pyramid", pyramids);
    report("seek", seeks);
    report("reduce 1500 px", windows);
    Ok(())
}

fn report(name: &str, mut samples: Vec<Duration>) {
    samples.sort_unstable();
    let at = |fraction: f64| samples[((samples.len() - 1) as f64 * fraction).round() as usize];
    println!(
        "{name:<15} n={:<7} p50 {:>10.3?}  p95 {:>10.3?}  max {:>10.3?}",
        samples.len(),
        at(0.5),
        at(0.95),
        at(1.0)
    );
}

struct Xorshift(u64);

impl Xorshift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}
