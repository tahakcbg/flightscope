//! The demonstration flight is synthetic. These tests check that its motion is physically plausible.

use std::sync::Arc;

use flightscope_core::{DEMO_FLIGHT, Flight, GapThreshold, JobControl, Sample, import};

const INTERVAL_S: f64 = 0.1;

fn demo() -> Flight {
    let log = import(DEMO_FLIGHT, &JobControl::default()).unwrap();
    Flight::new(Arc::new(log), GapThreshold::default())
}

fn position(sample: &Sample) -> [f64; 3] {
    [sample.east_m, sample.north_m, sample.altitude_m]
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        .sqrt()
}

/// Every three consecutive samples that are 100 ms apart.
fn triples(flight: &Flight) -> Vec<[Sample; 3]> {
    let log = flight.log();
    (0..log.len() - 2)
        .filter(|&first| log.times()[first + 2] - log.times()[first] == 200)
        .map(|first| [first, first + 1, first + 2].map(|index| log.sample(index)))
        .collect()
}

#[test]
fn the_recording_holds_two_interruptions_and_two_row_anomalies() {
    let flight = demo();
    let report = flight.log().report();
    assert_eq!(report.input_rows, flight.log().len() + 1);
    assert_eq!(
        (
            report.duplicate_rows,
            report.conflicting_rows,
            report.time_reversals
        ),
        (1, 0, 1)
    );
    assert!(!report.unterminated);
    assert_eq!(flight.regular_interval_ms(), Some(100));
    let gaps: Vec<_> = (0..flight.gap_count())
        .filter_map(|ordinal| flight.gap(ordinal))
        .map(|gap| (gap.left_ms, gap.right_ms))
        .collect();
    assert_eq!(gaps, [(166_300, 173_700), (246_500, 247_400)]);
}

#[test]
fn speed_is_the_horizontal_part_of_the_motion() {
    for [before, at, after] in triples(&demo()) {
        let [from, to] = [before, after].map(|sample| [sample.east_m, sample.north_m, 0.0]);
        let measured = distance(from, to) / (2.0 * INTERVAL_S);
        assert!(
            (measured - at.speed_mps).abs() < 0.02,
            "{measured} against {} at {}",
            at.speed_mps,
            at.time_ms
        );
    }
}

#[test]
fn acceleration_is_limited_and_continuous() {
    let mut previous: Option<(i64, [f64; 3])> = None;
    for [before, at, after] in triples(&demo()) {
        let [a, b, c] = [&before, &at, &after].map(position);
        let acceleration: [f64; 3] =
            std::array::from_fn(|axis| (a[axis] - 2.0 * b[axis] + c[axis]) / INTERVAL_S.powi(2));
        let size = distance(acceleration, [0.0; 3]);
        assert!(size < 4.0, "{size} m/s² at {}", at.time_ms);
        if let Some((time, last)) = previous
            && at.time_ms - time == 100
        {
            let change = distance(acceleration, last);
            assert!(
                change < 0.8,
                "{change} m/s² within 100 ms at {}",
                at.time_ms
            );
        }
        previous = Some((at.time_ms, acceleration));
    }
}

#[test]
fn nothing_jumps_while_the_link_is_down() {
    let flight = demo();
    for ordinal in 0..flight.gap_count() {
        let gap = flight.gap(ordinal).unwrap();
        let [last, recovered] = [gap.left, gap.left + 1].map(|index| flight.log().sample(index));
        let moved = distance(position(&last), position(&recovered));
        let seconds = gap.duration_ms() as f64 / 1000.0;
        let average = moved / seconds;
        assert!((1.0..14.0).contains(&average), "{average} m/s");
    }
}

#[test]
fn the_flight_has_every_phase_and_comes_back() {
    let flight = demo();
    let log = flight.log();
    let samples: Vec<Sample> = (0..log.len()).map(|index| log.sample(index)).collect();
    let [first, last] = [samples[0], samples[samples.len() - 1]];
    assert_eq!(position(&first), [0.0; 3]);
    assert!(distance(position(&first), position(&last)) < 1.0);
    let is_parked = |sample: &&Sample| sample.altitude_m < 0.01 && sample.speed_mps < 0.01;
    assert!(samples.iter().take_while(is_parked).count() > 50);
    assert!(samples.iter().rev().take_while(is_parked).count() > 30);

    let highest = samples
        .iter()
        .map(|sample| sample.altitude_m)
        .fold(0.0, f64::max);
    let fastest = samples
        .iter()
        .map(|sample| sample.speed_mps)
        .fold(0.0, f64::max);
    assert!((80.0..120.0).contains(&highest), "{highest}");
    assert!((10.0..16.0).contains(&fastest), "{fastest}");
    assert!(samples.iter().all(|sample| sample.altitude_m >= 0.0));

    let turned: f64 = samples
        .windows(3)
        .filter(|window| window.iter().all(|sample| sample.altitude_m > 61.5))
        .filter(|window| window[0].east_m < 30.0)
        .map(|window| {
            let heading =
                |a: &Sample, b: &Sample| (b.north_m - a.north_m).atan2(b.east_m - a.east_m);
            let change = heading(&window[1], &window[2]) - heading(&window[0], &window[1]);
            change.sin().atan2(change.cos())
        })
        .sum();
    assert!(
        turned.abs() > 1.4 * std::f64::consts::TAU,
        "{turned} rad while holding"
    );
}
