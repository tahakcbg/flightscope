use std::fmt::Write;
use std::hint::black_box;
use std::sync::Arc;

use criterion::{BatchSize, Criterion, Throughput, criterion_group, criterion_main};
use flightscope_core::{
    Channel, Flight, FlightLog, GapThreshold, JobControl, Pyramid, TimeWindow, Trace, import,
};

const ROWS: usize = 200_000;

fn csv(rows: usize) -> String {
    let mut text = "time_ms,east_m,north_m,altitude_m,speed_mps\n".to_owned();
    for row in 0..rows {
        let angle = row as f64 * 0.01;
        let time = row * 100 + if row % 5_000 > 2_500 { 5_000 } else { 0 };
        writeln!(
            text,
            "{time},{:.4},{:.4},{:.4},{:.4}",
            120.0 * angle.cos(),
            70.0 * angle.sin(),
            65.0 + 8.0 * (2.0 * angle).sin(),
            7.0 + angle.sin()
        )
        .unwrap();
    }
    text
}

fn load(text: &str) -> Arc<FlightLog> {
    Arc::new(import(text.as_bytes(), &JobControl::default()).unwrap())
}

fn importing(criterion: &mut Criterion) {
    let text = csv(ROWS);
    let mut group = criterion.benchmark_group("import");
    group.sample_size(20);
    group.throughput(Throughput::Bytes(text.len() as u64));
    group.bench_function("200k rows", |bencher| bencher.iter(|| load(&text)));
    group.finish();
}

fn indexing(criterion: &mut Criterion) {
    let log = load(&csv(ROWS));
    criterion.bench_function("index gaps", |bencher| {
        bencher.iter_batched(
            || Arc::clone(&log),
            |log| Flight::new(log, GapThreshold::default()),
            BatchSize::SmallInput,
        );
    });
    let altitude = log.channel(Channel::Altitude);
    criterion.bench_function("build pyramid", |bencher| {
        bencher.iter(|| Pyramid::new(altitude))
    });
}

fn seeking(criterion: &mut Criterion) {
    let log = load(&csv(ROWS));
    let flight = Flight::new(log, GapThreshold::default());
    let (first, last) = flight.log().bounds().unwrap();
    let span = first.abs_diff(last);
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    criterion.bench_function("seek", |bencher| {
        bencher.iter(|| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            flight.estimate(black_box(first.saturating_add_unsigned(state % span)))
        });
    });
}

fn reducing(criterion: &mut Criterion) {
    let log = load(&csv(ROWS));
    let flight = Flight::new(log, GapThreshold::default());
    let values = flight.log().channel(Channel::Altitude);
    let pyramid = Pyramid::new(values);
    let (start_ms, end_ms) = flight.log().bounds().unwrap();
    let window = TimeWindow { start_ms, end_ms };
    let mut trace = Trace::default();
    criterion.bench_function("reduce to 1500 columns", |bencher| {
        bencher.iter(|| {
            trace.rebuild(&flight, values, &pyramid, window, 1500);
            trace.point_count()
        });
    });
}

criterion_group!(benches, importing, indexing, seeking, reducing);
criterion_main!(benches);
