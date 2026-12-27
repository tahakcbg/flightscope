use std::collections::HashSet;
use std::fmt::Write;
use std::sync::Arc;

use flightscope_core::{
    Channel, Flight, GapBand, GapThreshold, JobControl, Pyramid, TimeWindow, Trace, import,
    visible_range,
};
use proptest::prelude::*;

fn flight(samples: &[(i64, f64)], threshold_ms: u64) -> Flight {
    let mut csv = "time_ms,east_m,north_m,altitude_m,speed_mps\n".to_owned();
    for (time, altitude) in samples {
        writeln!(csv, "{time},0,0,{altitude},0").unwrap();
    }
    let log = import(csv.as_bytes(), &JobControl::default()).unwrap();
    Flight::new(
        Arc::new(log),
        GapThreshold::from_millis(threshold_ms).unwrap(),
    )
}

fn reduce(flight: &Flight, window: TimeWindow, columns: usize) -> Vec<Vec<u32>> {
    let values = flight.log().channel(Channel::Altitude);
    let mut trace = Trace::default();
    trace.rebuild(flight, values, &Pyramid::new(values), window, columns);
    trace.runs().map(<[u32]>::to_vec).collect()
}

fn full_window(flight: &Flight) -> TimeWindow {
    let (start_ms, end_ms) = flight.log().bounds().unwrap();
    TimeWindow { start_ms, end_ms }
}

fn recording() -> impl Strategy<Value = Vec<(i64, f64)>> {
    prop::collection::vec((1i64..12, -50i32..50), 1..2500).prop_map(|steps| {
        let mut time = -500;
        steps
            .into_iter()
            .map(|(step, value)| {
                time += if step == 11 { 40 } else { step };
                (time, f64::from(value))
            })
            .collect()
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn pyramid_extrema_match_a_scan(
        values in prop::collection::vec(-20i32..20, 1..6000),
        bounds in (any::<prop::sample::Index>(), any::<prop::sample::Index>()),
    ) {
        let values: Vec<f64> = values.into_iter().map(f64::from).collect();
        let a = bounds.0.index(values.len());
        let b = bounds.1.index(values.len());
        let range = a.min(b)..a.max(b) + 1;
        let extrema = Pyramid::new(&values).extrema(&values, range.clone()).unwrap();
        let lowest = range.clone().min_by(|&i, &j| values[i].total_cmp(&values[j])).unwrap();
        let highest = range.rev().max_by(|&i, &j| values[i].total_cmp(&values[j])).unwrap();
        prop_assert_eq!(extrema.min as usize, lowest);
        prop_assert_eq!(extrema.max as usize, highest);
    }

    #[test]
    fn reduction_keeps_gaps_order_extrema_and_bounds(
        samples in recording(),
        columns in 1usize..80,
        zoom in (0.0f64..1.0, 0.0f64..1.0),
    ) {
        let flight = flight(&samples, 11);
        let (first, last) = flight.log().bounds().unwrap();
        let at = |fraction: f64| first + ((last - first) as f64 * fraction) as i64;
        let window = TimeWindow {
            start_ms: at(zoom.0.min(zoom.1)),
            end_ms: at(zoom.0.max(zoom.1)),
        };
        let runs = reduce(&flight, window, columns);
        let times = flight.log().times();
        let values = flight.log().channel(Channel::Altitude);
        let gaps: HashSet<u32> = flight.gap_lefts().iter().copied().collect();

        for run in &runs {
            prop_assert!(!run.is_empty());
            for pair in run.windows(2) {
                prop_assert!(pair[0] < pair[1]);
                prop_assert!((pair[0]..pair[1]).all(|left| !gaps.contains(&left)));
            }
        }
        let points: usize = runs.iter().map(Vec::len).sum();
        prop_assert!(points <= columns * 10 + 2);

        let drawn: HashSet<u32> = runs.iter().flatten().copied().collect();
        let visible: Vec<usize> = (0..times.len())
            .filter(|&i| (window.start_ms..=window.end_ms).contains(&times[i]))
            .collect();
        if let Some(&first_visible) = visible.first() {
            let last_visible = visible[visible.len() - 1];
            prop_assert!(drawn.contains(&(first_visible as u32)));
            prop_assert!(drawn.contains(&(last_visible as u32)));
        }
        let span = i128::from(window.end_ms) - i128::from(window.start_ms) + 1;
        for column in 0..columns as i128 {
            let in_column = |i: usize| {
                let offset = i128::from(times[i]) - i128::from(window.start_ms);
                offset >= span * column / columns as i128
                    && offset < span * (column + 1) / columns as i128
            };
            for &i in &visible {
                let found = window.column_of(flight.log().times()[i], columns) as i128;
                prop_assert_eq!(found == column, in_column(i));
            }
            let members = || visible.iter().copied().filter(|&i| in_column(i));
            let drawn_members = || members().filter(|&i| drawn.contains(&(i as u32)));
            let lowest = members().map(|i| values[i]).reduce(f64::min);
            let highest = members().map(|i| values[i]).reduce(f64::max);
            prop_assert_eq!(drawn_members().map(|i| values[i]).reduce(f64::min), lowest);
            prop_assert_eq!(drawn_members().map(|i| values[i]).reduce(f64::max), highest);
        }
    }

    #[test]
    fn gap_bands_cover_every_visible_gap(
        samples in recording(),
        columns in 1usize..80,
    ) {
        let flight = flight(&samples, 11);
        let window = full_window(&flight);
        let mut bands = Vec::new();
        GapBand::collect(&flight, window, columns, &mut bands);
        prop_assert_eq!(bands.iter().map(|band| band.gaps).sum::<usize>(), flight.gap_count());
        prop_assert!(bands.len() <= columns + 2);
        prop_assert!(bands.windows(2).all(|pair| pair[0].right_ms <= pair[1].left_ms));
        for gap in (0..flight.gap_count()).filter_map(|gap| flight.gap(gap)) {
            let covered = bands
                .iter()
                .any(|band| band.left_ms <= gap.left_ms && gap.right_ms <= band.right_ms);
            prop_assert!(covered);
        }
    }
}

#[test]
fn isolated_samples_are_reduced_to_the_lowest_and_highest_of_a_column() {
    let samples: Vec<(i64, f64)> = (0..100_000)
        .map(|i| (i * 1_000, (i as f64 * 0.02).sin()))
        .collect();
    let flight = flight(&samples, 11);
    let runs = reduce(&flight, full_window(&flight), 300);
    let values = flight.log().channel(Channel::Altitude);
    let inside = &runs[1..runs.len() - 1];
    assert!(runs.iter().all(|run| run.len() == 1));
    assert!(inside.len() <= 600);
    assert!(
        inside
            .iter()
            .all(|run| values[run[0] as usize].abs() > 0.99)
    );
}

#[test]
fn wide_gaps_around_a_lone_sample_keep_their_own_bands() {
    let flight = flight(
        &[
            (0, 0.0),
            (10, 0.0),
            (5_000, 0.0),
            (9_990, 0.0),
            (9_995, 0.0),
            (10_000, 0.0),
        ],
        1,
    );
    let mut bands = Vec::new();
    GapBand::collect(&flight, full_window(&flight), 200, &mut bands);
    let spans: Vec<(i64, i64, usize)> = bands
        .iter()
        .map(|band| (band.left_ms, band.right_ms, band.gaps))
        .collect();
    assert_eq!(
        spans,
        [
            (0, 10, 1),
            (10, 5_000, 1),
            (5_000, 9_990, 1),
            (9_990, 10_000, 2)
        ]
    );
}

#[test]
fn a_one_sample_spike_survives_every_width() {
    let mut samples: Vec<(i64, f64)> = (0..100_000).map(|i| (i * 100, 50.0)).collect();
    samples[73_219].1 = 90.0;
    samples[12_001].1 = -90.0;
    let flight = flight(&samples, 500);
    for columns in [1, 2, 3, 64, 801, 1920] {
        let runs = reduce(&flight, full_window(&flight), columns);
        assert_eq!(runs.len(), 1);
        assert!(runs[0].contains(&73_219), "{columns} columns lost the peak");
        assert!(runs[0].contains(&12_001), "{columns} columns lost the dip");
    }
}

#[test]
fn a_gap_narrower_than_a_pixel_still_breaks_the_line() {
    let samples: Vec<(i64, f64)> = (0..100_000)
        .map(|i| (i * 100 + if i > 40_000 { 900 } else { 0 }, 1.0))
        .collect();
    let flight = flight(&samples, 500);
    assert_eq!(flight.gap_count(), 1);
    let runs = reduce(&flight, full_window(&flight), 100);
    assert_eq!(runs.len(), 2);
    assert_eq!(*runs[0].last().unwrap(), 40_000);
    assert_eq!(runs[1][0], 40_001);
}

#[test]
fn lines_reach_past_the_window_only_when_connected() {
    let flight = flight(&[(0, 0.0), (10, 1.0), (20, 2.0), (90, 3.0), (100, 4.0)], 20);
    let window = |start_ms, end_ms| TimeWindow { start_ms, end_ms };
    assert_eq!(reduce(&flight, window(5, 15), 10), [vec![0, 1, 2]]);
    assert_eq!(reduce(&flight, window(12, 18), 10), [vec![1, 2]]);
    assert_eq!(
        reduce(&flight, window(15, 95), 10),
        [vec![1, 2], vec![3, 4]]
    );
    assert!(reduce(&flight, window(30, 80), 10).is_empty());
}

#[test]
fn an_empty_recording_reduces_to_nothing() {
    let flight = flight(&[], 500);
    let window = TimeWindow {
        start_ms: 0,
        end_ms: 100,
    };
    assert!(reduce(&flight, window, 50).is_empty());
    let mut bands = Vec::new();
    GapBand::collect(&flight, window, 50, &mut bands);
    assert!(bands.is_empty());
}

#[test]
fn the_full_integer_range_reduces_without_overflow() {
    let samples = [(i64::MIN, 0.0), (0, 1.0), (i64::MAX, 2.0)];
    let flight = flight(&samples, 500);
    assert_eq!(
        reduce(&flight, full_window(&flight), 1),
        [vec![0], vec![1], vec![2]]
    );
    let mut bands = Vec::new();
    GapBand::collect(&flight, full_window(&flight), 1000, &mut bands);
    assert_eq!(bands.iter().map(|band| band.gaps).sum::<usize>(), 2);
}

fn range(flight: &Flight, start_ms: i64, end_ms: i64) -> Option<(f64, f64)> {
    let values = flight.log().channel(Channel::Altitude);
    let window = TimeWindow { start_ms, end_ms };
    visible_range(flight, values, &Pyramid::new(values), window)
}

#[test]
fn the_visible_range_follows_the_line_and_not_only_its_samples() {
    let crossing = flight(&[(0, 100.0), (100, 200.0)], 500);
    assert_eq!(range(&crossing, 40, 60), Some((140.0, 160.0)));
    assert_eq!(range(&crossing, 0, 60), Some((100.0, 160.0)));
    assert_eq!(range(&crossing, 50, 5000), Some((150.0, 200.0)));

    let peak = flight(&[(0, 0.0), (100, -80.0), (200, 40.0)], 500);
    assert_eq!(range(&peak, 90, 150), Some((-80.0, -20.0)));

    let broken = flight(&[(0, 100.0), (100, 200.0)], 50);
    assert_eq!(range(&broken, 40, 60), None);
    assert_eq!(range(&broken, 0, 60), Some((100.0, 100.0)));
    assert_eq!(range(&broken, 300, 400), None);

    let level = flight(&[(0, 7.0), (100, 7.0)], 500);
    assert_eq!(range(&level, 40, 60), Some((7.0, 7.0)));

    let extreme = flight(&[(i64::MIN, -4.0), (i64::MAX, 4.0)], u64::MAX);
    let (low, high) = range(&extreme, -1, 1).unwrap();
    assert!(low.abs() < 1e-9 && high.abs() < 1e-9, "{low} {high}");
}

proptest! {
    #[test]
    fn the_visible_range_matches_a_walk_along_the_line(
        samples in recording(),
        zoom in (0.0f64..1.0, 0.0f64..1.0),
    ) {
        let flight = flight(&samples, 11);
        let (first, last) = flight.log().bounds().unwrap();
        let at = |share: f64| first + ((last - first) as f64 * share) as i64;
        let (start, end) = (at(zoom.0.min(zoom.1)), at(zoom.0.max(zoom.1)));
        let mut expected: Option<(f64, f64)> = None;
        let mut include = |value: f64| {
            let (low, high) = expected.unwrap_or((value, value));
            expected = Some((low.min(value), high.max(value)));
        };
        for (_, value) in samples.iter().filter(|(time, _)| (start..=end).contains(time)) {
            include(*value);
        }
        for pair in samples.windows(2) {
            let [(from, a), (to, b)] = [pair[0], pair[1]];
            for edge in [start, end] {
                if to - from <= 11 && from < edge && edge < to {
                    include(a + (b - a) * ((edge - from) as f64 / (to - from) as f64));
                }
            }
        }
        let actual = range(&flight, start, end);
        prop_assert_eq!(actual.is_some(), expected.is_some());
        if let (Some(actual), Some(expected)) = (actual, expected) {
            prop_assert!((actual.0 - expected.0).abs() < 1e-9 && (actual.1 - expected.1).abs() < 1e-9);
        }
    }
}
