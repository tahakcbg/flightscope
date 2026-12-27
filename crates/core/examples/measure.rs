use std::error::Error;
use std::fs::{self, File};
use std::hint::black_box;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use flightscope_core::{
    Channel, Flight, GapThreshold, JobControl, Pyramid, TimeWindow, Trace, export_interval, open,
    parallel, visible_range,
};
use serde_json::json;

const BATCH: usize = 256;
const BATCHES: usize = 2_000;
const WINDOWS: usize = 2_000;
const COLUMNS: usize = 1_500;
const BYTES_PER_ROW: usize = 44;

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let path: PathBuf = args
        .next()
        .ok_or("usage: measure <file.csv> [repeats]")?
        .into();
    let repeats: usize = match args.next() {
        Some(repeats) => repeats.to_string_lossy().parse()?,
        None => 20,
    };
    let control = JobControl::default();
    let report = Report {
        data: path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into(),
    };

    let folder = tempfile::tempdir_in(path.parent().unwrap_or(Path::new(".")))?;
    let mut uncached = Vec::new();
    for copy in 0..repeats.min(5) {
        let copy = folder.path().join(format!("{copy}.csv"));
        fs::copy(&path, &copy)?;
        let started = Instant::now();
        black_box(open(&copy, &control)?);
        uncached.push(micros(started));
        fs::remove_file(copy)?;
    }
    report.times("import a fresh copy", uncached);

    let log = Arc::new(open(&path, &control)?);
    let (first, last) = log.bounds().ok_or("the log has no samples")?;
    report.times("import", try_time(repeats, || open(&path, &control))?);
    let bytes = fs::metadata(&path)?.len() as usize;
    let rows = log.report().input_rows;
    report.times(
        "floor: read the file once",
        try_time(repeats, || read_only(&path, bytes))?,
    );
    report.times(
        "floor: write the columns once",
        time(repeats, || touch(rows * BYTES_PER_ROW)),
    );

    let threshold = GapThreshold::default();
    report.times(
        "index gaps",
        time(repeats, || Flight::new(Arc::clone(&log), threshold)),
    );
    let flight = Flight::new(Arc::clone(&log), threshold);
    let values = log.channel(Channel::Altitude);
    report.times("build one pyramid", time(repeats, || Pyramid::new(values)));
    let pyramid = Pyramid::new(values);

    let mut random = Xorshift(0x9e37_79b9_7f4a_7c15);
    let span = first.abs_diff(last);
    let mut any_time = || {
        let offset = random.next();
        first.saturating_add_unsigned(span.checked_add(1).map_or(offset, |span| offset % span))
    };
    let targets: Vec<i64> = (0..BATCH * BATCHES).map(|_| any_time()).collect();
    let per_call = |work: &dyn Fn(i64)| {
        targets
            .chunks(BATCH)
            .map(|batch| {
                let started = Instant::now();
                batch.iter().for_each(|&target| work(target));
                micros(started) / BATCH as f64
            })
            .collect()
    };
    report.times(
        "locate and interpolate",
        per_call(&|target| {
            black_box(flight.estimate(black_box(target)));
        }),
    );
    report.times(
        "floor: one random sample",
        per_call(&|target| {
            let index = first.abs_diff(target) as usize % log.len();
            black_box(log.sample(index));
        }),
    );

    let mut trace = Trace::default();
    let mut reduce = |window| {
        trace.rebuild(&flight, values, &pyramid, window, COLUMNS);
        black_box((
            trace.point_count(),
            visible_range(&flight, values, &pyramid, window),
        ))
    };
    let full = TimeWindow {
        start_ms: first,
        end_ms: last,
    };
    report.times("reduce the whole plot", time(WINDOWS, || reduce(full)));
    let mut windows = (0..WINDOWS).map(|_| {
        let (a, b) = (any_time(), any_time());
        TimeWindow {
            start_ms: a.min(b),
            end_ms: a.max(b),
        }
    });
    report.times(
        "reduce a random window",
        time(WINDOWS, || windows.next().map(&mut reduce)),
    );

    let target = folder.path().join("export.csv");
    report.times(
        "export everything",
        try_time(repeats.min(5), || {
            export_interval(&log, (first, last), &target, &control)
        })?,
    );

    println!(
        "{}",
        json!({
            "data": report.data,
            "op": "size",
            "file_bytes": bytes,
            "rows": rows,
            "samples": log.len(),
            "gaps": flight.gap_count(),
        })
    );
    Ok(())
}

fn read_only(path: &Path, bytes: usize) -> std::io::Result<()> {
    let threads = std::thread::available_parallelism()?.get();
    let share = bytes.div_ceil(threads) as u64;
    parallel::map(
        (0..threads as u64).collect(),
        || vec![0; 1 << 18],
        |buffer: &mut Vec<u8>, part| {
            let mut file = File::open(path)?;
            std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(part * share))?;
            let mut file = file.take(share);
            while file.read(buffer)? > 0 {}
            Ok(())
        },
    )
    .into_iter()
    .collect()
}

fn touch(bytes: usize) -> Vec<u8> {
    let mut memory = vec![0; bytes];
    parallel::map(
        memory.chunks_mut(1 << 18).collect(),
        || (),
        |(), part: &mut [u8]| part.fill(1),
    );
    memory
}

fn micros(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1e6
}

/// Times each call and drops its result outside the measured span.
fn time<T>(count: usize, mut work: impl FnMut() -> T) -> Vec<f64> {
    (0..count)
        .map(|_| {
            let started = Instant::now();
            let result = black_box(work());
            let elapsed = micros(started);
            drop(result);
            elapsed
        })
        .collect()
}

fn try_time<T, E>(count: usize, mut work: impl FnMut() -> Result<T, E>) -> Result<Vec<f64>, E> {
    (0..count)
        .map(|_| {
            let started = Instant::now();
            let made = black_box(work())?;
            let elapsed = micros(started);
            drop(made);
            Ok(elapsed)
        })
        .collect()
}

struct Report {
    data: String,
}

impl Report {
    fn times(&self, op: &str, mut times: Vec<f64>) {
        times.sort_by(f64::total_cmp);
        let at = |share: f64| {
            let rank = ((times.len() - 1) as f64 * share).round() as usize;
            (times[rank] * 1e4).round() / 1e4
        };
        println!(
            "{}",
            json!({
                "data": self.data,
                "op": op,
                "n": times.len(),
                "min_us": at(0.0),
                "p50_us": at(0.5),
                "p95_us": at(0.95),
                "p99_us": at(0.99),
                "max_us": at(1.0),
            })
        );
    }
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
