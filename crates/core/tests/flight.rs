mod reference;

use std::sync::Arc;

use flightscope_core::{
    Channel, Estimate, Flight, GapThreshold, JobControl, Reading, SAMPLE_FLIGHT, import,
};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngAlgorithm, TestRng, TestRunner};
use reference::{Expected, Row};

const HEADER: &str = "time_ms,east_m,north_m,altitude_m,speed_mps\n";

fn flight(csv: &str, threshold_ms: u64) -> Flight {
    let log = import(csv.as_bytes(), &JobControl::default()).unwrap();
    Flight::new(
        Arc::new(log),
        GapThreshold::from_millis(threshold_ms).unwrap(),
    )
}

fn row(flight: &Flight, index: usize) -> Row {
    let sample = flight.log().sample(index);
    Row {
        time_ms: sample.time_ms,
        values: [
            sample.east_m,
            sample.north_m,
            sample.altitude_m,
            sample.speed_mps,
        ],
    }
}

fn check(flight: &Flight, rows: &[Row], time_ms: i64) {
    let threshold = flight.threshold().as_millis();
    let actual = match flight.locate(time_ms) {
        Reading::Empty | Reading::BeforeStart | Reading::AfterEnd => Expected::OutOfRange,
        Reading::Observed { index } => Expected::Observed(row(flight, index)),
        Reading::Between { left } => Expected::Between {
            left: row(flight, left),
            right: row(flight, left + 1),
        },
        Reading::Gap { left } => Expected::Gap {
            left: row(flight, left),
            right: row(flight, left + 1),
        },
    };
    assert_eq!(
        actual,
        reference::query(rows, time_ms, threshold),
        "at {time_ms} ms"
    );
}

#[test]
fn a_thousand_seeded_queries_match_the_linear_reader() {
    let csv = std::str::from_utf8(SAMPLE_FLIGHT).unwrap();
    let flight = flight(csv, 500);
    let rows = reference::read(csv);
    let mut runner = TestRunner::new_with_rng(
        Config::default(),
        TestRng::from_seed(RngAlgorithm::ChaCha, &[7; 32]),
    );
    let mut queries: Vec<i64> = [0, 20_000, 25_000, 60_000]
        .into_iter()
        .flat_map(|edge| [edge - 1, edge, edge + 1])
        .collect();
    while queries.len() < 1000 {
        let tree = (-2_000i64..62_000).new_tree(&mut runner).unwrap();
        queries.push(proptest::strategy::ValueTree::current(&tree));
    }
    for time_ms in queries {
        check(&flight, &rows, time_ms);
    }
}

#[test]
fn a_vertical_climb_has_a_speed_and_a_direction_but_no_track() {
    let climb = flight(
        &format!("{HEADER}0,0,0,5,0\n1000,0,0,8,0\n2000,0,0,11,0\n3000,0,0,8,0\n"),
        1_500,
    );
    for time_ms in [0, 500, 1_000] {
        let travel = climb.travel(time_ms).unwrap();
        assert_eq!(travel.up_mps, 3.0);
        assert_eq!(travel.track_deg(), None);
        assert_eq!(travel.direction(), Some([0.0, 0.0, 3.0]));
    }
    let top = climb.travel(2_000).unwrap();
    assert_eq!((top.up_mps, top.direction()), (0.0, None));
}

#[test]
fn travel_is_known_only_where_the_samples_agree_on_it() {
    let track = |csv: &str, time_ms| {
        flight(&format!("{HEADER}{csv}"), 500)
            .travel(time_ms)
            .and_then(|travel| travel.track_deg())
            .map(|track| (track * 10.0).round() / 10.0)
    };
    let east_then_north = "0,0,0,5,1\n100,1,0,5,1\n200,2,0,5,1\n300,2,1,5,1\n";
    for (time_ms, expected) in [(0, 90.0), (50, 90.0), (100, 90.0), (250, 0.0), (300, 0.0)] {
        assert_eq!(track(east_then_north, time_ms), Some(expected), "{time_ms}");
    }
    assert_eq!(track(east_then_north, 200), None);
    assert_eq!(track("0,0,0,5,1\n100,-1,-1,5,1\n", 50), Some(225.0));

    let around_a_gap = "0,0,0,5,1\n100,1,0,5,1\n5000,0,0,5,1\n5100,0,1,5,1\n9000,0,9,5,1\n";
    assert_eq!(track(around_a_gap, 100), Some(90.0));
    assert_eq!(track(around_a_gap, 2_000), None);
    assert_eq!(track(around_a_gap, 5_000), Some(0.0));
    assert_eq!(track(around_a_gap, 9_000), None);

    let hovering = "0,0,0,5,0\n100,0.02,0,6,0\n200,0.01,0,7,0\n";
    assert_eq!(track(hovering, 50), None);
    assert_eq!(track(hovering, 100), None);
    for time_ms in [-1, 0, 7] {
        assert_eq!(track("0,1,1,1,0\n", time_ms), None);
        assert_eq!(track("", time_ms), None);
    }
}

#[test]
fn a_wider_threshold_is_suggested_only_when_most_intervals_are_gaps() {
    let suggested = |interval: i64, threshold| {
        let rows: String = (0..20)
            .map(|index| format!("{},0,0,0,0\n", index * interval))
            .collect();
        flight(&format!("{HEADER}{rows}"), threshold).suggested_threshold()
    };
    assert_eq!(suggested(100, 500), None);
    assert_eq!(suggested(500, 500), None);
    assert_eq!(suggested(1_000, 500), GapThreshold::from_millis(2_500));
    assert_eq!(suggested(1_234, 500), GapThreshold::from_millis(3_100));
    assert_eq!(suggested(2, 1), GapThreshold::from_millis(5));
    assert_eq!(flight(HEADER, 500).suggested_threshold(), None);
    let extreme = format!("{HEADER}{},0,0,0,0\n{},0,0,0,0\n", i64::MIN, i64::MAX);
    assert!(flight(&extreme, 500).suggested_threshold().is_some());
}

fn arbitrary_csv() -> impl Strategy<Value = String> {
    let time = prop_oneof![
        8 => -40i64..40,
        1 => any::<i64>(),
        1 => prop::sample::select(vec![i64::MIN, i64::MIN + 1, i64::MAX - 1, i64::MAX]),
    ];
    let value = prop::sample::select(vec!["0", "-0.5", "1", "2.25", "-1000000000", "1e-7"]);
    prop::collection::vec((time, prop::collection::vec(value, 4)), 0..60).prop_map(|rows| {
        let mut csv = HEADER.to_owned();
        for (time, values) in rows {
            csv.push_str(&format!("{time},{}\n", values.join(",")));
        }
        csv
    })
}

proptest! {
    #[test]
    fn indexed_reads_match_the_linear_reader(
        csv in arbitrary_csv(),
        threshold in 1u64..30,
        probes in prop::collection::vec(any::<i64>(), 8),
    ) {
        let flight = flight(&csv, threshold);
        let rows = reference::read(&csv);
        for probe in probes.into_iter().chain(-45..45) {
            check(&flight, &rows, probe);
        }
        for &Row { time_ms, .. } in &rows {
            check(&flight, &rows, time_ms.saturating_sub(1));
            check(&flight, &rows, time_ms);
            check(&flight, &rows, time_ms.saturating_add(1));
        }
    }

    #[test]
    fn every_input_row_is_kept_or_accounted_for(csv in arbitrary_csv()) {
        let log = import(csv.as_bytes(), &JobControl::default()).unwrap();
        let report = log.report();
        prop_assert_eq!(
            log.len() + report.duplicate_rows + report.conflicting_rows,
            report.input_rows
        );
        prop_assert!(log.times().is_sorted_by(|a, b| a < b));
        let rows = reference::read(&csv);
        let reversals = rows.windows(2).filter(|pair| pair[1].time_ms < pair[0].time_ms).count();
        prop_assert_eq!(report.time_reversals, reversals);
        for index in 0..log.len() {
            let original = rows[log.line(index) as usize - 2];
            prop_assert_eq!(original.time_ms, log.times()[index]);
            for channel in Channel::ALL {
                prop_assert_eq!(original.values[channel as usize], log.channel(channel)[index]);
            }
        }
    }

    #[test]
    fn gap_navigation_matches_a_scan(
        csv in arbitrary_csv(),
        threshold in 1u64..30,
        probe in -45i64..45,
    ) {
        let flight = flight(&csv, threshold);
        let gaps: Vec<_> = (0..flight.gap_count()).filter_map(|gap| flight.gap(gap)).collect();
        let next = gaps.iter().find(|gap| gap.left_ms >= probe).copied();
        let previous = gaps.iter().rev().find(|gap| gap.right_ms <= probe).copied();
        prop_assert_eq!(flight.next_gap(probe), next);
        prop_assert_eq!(flight.previous_gap(probe), previous);
        for gap in gaps {
            let inside = matches!(flight.locate(gap.midpoint_ms()), Reading::Gap { .. });
            prop_assert!(inside);
        }
    }
}

#[test]
fn the_threshold_itself_is_not_a_gap() {
    let csv = format!("{HEADER}0,0,0,0,0\n500,1,0,0,0\n1001,2,0,0,0\n");
    let flight = flight(&csv, 500);
    assert_eq!(flight.gap_count(), 1);
    assert!(flight.is_connected(0));
    assert!(!flight.is_connected(1));
    assert!(!flight.is_connected(2));
    assert!(matches!(flight.locate(250), Reading::Between { left: 0 }));
    assert!(matches!(flight.locate(501), Reading::Gap { left: 1 }));
}

#[test]
fn consecutive_gaps_stay_separate() {
    let csv = format!("{HEADER}0,0,0,0,0\n1000,1,0,0,0\n2000,2,0,0,0\n");
    let flight = flight(&csv, 500);
    assert_eq!(flight.gap_count(), 2);
    assert_eq!(flight.next_gap(500).unwrap().left_ms, 1000);
    assert_eq!(flight.next_gap(0).unwrap().left_ms, 0);
    assert_eq!(flight.previous_gap(1500).unwrap().right_ms, 1000);
    assert_eq!(flight.next_gap(1500), None);
    assert!(matches!(
        flight.locate(1000),
        Reading::Observed { index: 1 }
    ));
}

#[test]
fn estimates_are_linear_and_labelled() {
    let csv = format!("{HEADER}0,0,10,-4,1\n100,10,20,-8,3\n");
    let flight = flight(&csv, 500);
    let Estimate::Interpolated(sample) = flight.estimate(25) else {
        panic!("expected an interpolated reading");
    };
    assert_eq!(sample.time_ms, 25);
    assert_eq!(
        [
            sample.east_m,
            sample.north_m,
            sample.altitude_m,
            sample.speed_mps
        ],
        [2.5, 12.5, -5.0, 1.5]
    );
    assert!(matches!(flight.estimate(100), Estimate::Observed(_)));
    assert_eq!(flight.estimate(101), Estimate::Unknown);
}

#[test]
fn sample_stepping_stops_at_the_ends() {
    let csv = format!("{HEADER}0,0,0,0,0\n10,0,0,0,0\n20,0,0,0,0\n");
    let flight = flight(&csv, 500);
    assert_eq!(flight.first_sample_after(10), Some(2));
    assert_eq!(flight.first_sample_after(20), None);
    assert_eq!(flight.last_sample_before(10), Some(0));
    assert_eq!(flight.last_sample_before(0), None);
    assert_eq!(flight.last_sample_at_or_before(15), Some(1));
    assert_eq!(flight.last_sample_at_or_before(-1), None);
}

#[test]
fn extreme_timestamps_do_not_overflow() {
    let csv = format!("{HEADER}{},0,0,0,0\n{},1,1,1,1\n", i64::MIN, i64::MAX);
    let flight = flight(&csv, 500);
    let gap = flight.gap(0).unwrap();
    assert_eq!(gap.duration_ms(), u64::MAX);
    assert!(matches!(flight.locate(0), Reading::Gap { left: 0 }));
    assert_eq!(gap.midpoint_ms(), -1);
    assert_eq!(flight.missing_samples(&gap), None);
}

#[test]
fn an_empty_recording_answers_every_query_with_nothing() {
    let flight = flight(HEADER, 500);
    assert_eq!(flight.locate(0), Reading::Empty);
    assert_eq!(flight.estimate(0), Estimate::Unknown);
    assert_eq!(flight.median_interval_ms(), None);
    assert_eq!(flight.next_gap(i64::MIN), None);
    assert_eq!(flight.previous_gap(i64::MAX), None);
    assert_eq!(flight.last_sample_at_or_before(0), None);
    assert_eq!(flight.first_sample_after(0), None);
}

#[test]
fn one_row_is_observed_only_at_its_own_time() {
    let flight = flight(&format!("{HEADER}42,1,2,-3,0\n"), 500);
    assert_eq!(flight.locate(42), Reading::Observed { index: 0 });
    assert_eq!(flight.locate(41), Reading::BeforeStart);
    assert_eq!(flight.locate(43), Reading::AfterEnd);
    assert_eq!(flight.gap_count(), 0);
}

#[test]
fn missing_samples_are_estimated_only_for_regular_recordings() {
    let rows = |times: &[i64]| {
        let rows: String = times
            .iter()
            .map(|time| format!("{time},0,0,0,0\n"))
            .collect();
        flight(&format!("{HEADER}{rows}"), 500)
    };
    let missing = |flight: &Flight| flight.missing_samples(&flight.gap(0).unwrap());

    let steady: Vec<i64> = (0..10).chain(60..70).map(|step| step * 100).collect();
    assert_eq!(missing(&rows(&steady)), Some(50));

    let jittered: Vec<i64> = steady
        .iter()
        .map(|time| time + time / 100 % 3 * 8)
        .collect();
    assert!((45..=55).contains(&missing(&rows(&jittered)).unwrap()));

    let slow: Vec<i64> = (0..20).map(|step| step * 1000).collect();
    let slow = rows(&slow);
    assert_eq!(slow.median_interval_ms(), Some(1000));
    assert_eq!(missing(&slow), None);

    let mixed: Vec<i64> = [0, 10, 400, 410, 800, 810, 1200, 1210, 1600, 1610, 9000].into();
    assert_eq!(missing(&rows(&mixed)), None);
}

#[test]
fn the_median_interval_takes_the_upper_middle_and_counts_gaps() {
    let interval = |times: &str| {
        let rows: String = times
            .split(' ')
            .map(|time| format!("{time},0,0,0,0\n"))
            .collect();
        flight(&format!("{HEADER}{rows}"), 500).median_interval_ms()
    };
    assert_eq!(interval("0 10 30"), Some(20));
    assert_eq!(interval("0 10 30 9000000"), Some(20));
    assert_eq!(interval("0 5000 11000 18000"), Some(6000));
    assert_eq!(interval("0"), None);
}

proptest! {
    #[test]
    fn time_searches_match_a_count(
        steps in prop::collection::vec(prop_oneof![1i64..5, 1i64..5000, Just(i64::MAX / 50)], 0..90),
        first in prop_oneof![Just(i64::MIN), -1000i64..1000],
        probes in prop::collection::vec(any::<prop::sample::Index>(), 12),
    ) {
        let mut time = first;
        let mut csv = HEADER.to_owned();
        for step in steps {
            csv.push_str(&format!("{time},0,0,0,0\n"));
            time = time.saturating_add(step);
        }
        let log = import(csv.as_bytes(), &JobControl::default()).unwrap();
        let times = log.times();
        let near = probes.iter().filter(|_| !times.is_empty()).flat_map(|probe| {
            let time = times[probe.index(times.len())];
            [time.saturating_sub(1), time, time.saturating_add(1)]
        });
        for probe in near.chain([i64::MIN, 0, i64::MAX]) {
            prop_assert_eq!(log.count_through(probe), times.iter().filter(|&&t| t <= probe).count());
            prop_assert_eq!(log.count_before(probe), times.iter().filter(|&&t| t < probe).count());
        }
    }

}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4))]

    #[test]
    fn long_recordings_index_every_gap(gaps in prop::collection::btree_set(0usize..200_000, 0..40)) {
        let mut csv = HEADER.to_owned();
        let mut time = 0;
        for row in 0..200_001 {
            csv.push_str(&format!("{time},0,0,0,0\n"));
            time += if gaps.contains(&row) { 501 } else { 100 };
        }
        let flight = flight(&csv, 500);
        prop_assert!(flight.gap_lefts().iter().map(|&left| left as usize).eq(gaps));
        prop_assert_eq!(flight.regular_interval_ms(), Some(100));
    }
}
