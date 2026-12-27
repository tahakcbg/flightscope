use flightscope_core::{Flight, Gap, Reading, TimeAnomaly, TimeAnomalyKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Gap,
    Reversal,
    Duplicate,
    Conflict,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Gap, Self::Reversal, Self::Duplicate, Self::Conflict];

    pub const fn plural(self) -> &'static str {
        match self {
            Self::Gap => "Gaps",
            Self::Reversal => "Out of order",
            Self::Duplicate => "Duplicates",
            Self::Conflict => "Conflicts",
        }
    }

    /// How many the log has, listed or not.
    pub fn count(self, flight: &Flight) -> usize {
        let report = flight.log().report();
        match self {
            Self::Gap => flight.gap_count(),
            Self::Reversal => report.time_reversals,
            Self::Duplicate => report.duplicate_rows,
            Self::Conflict => report.conflicting_rows,
        }
    }

    fn of(anomaly: &TimeAnomaly) -> Self {
        match anomaly.kind {
            TimeAnomalyKind::Reversal => Self::Reversal,
            TimeAnomalyKind::Duplicate { .. } => Self::Duplicate,
            TimeAnomalyKind::Conflict { .. } => Self::Conflict,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Gap(Gap),
    Row(TimeAnomaly),
}

/// Gaps and row events in order of time. Only the few row events are stored: the gaps between
/// them are counted, so a log with millions of gaps costs nothing to list.
#[derive(Debug, Default)]
pub struct EventList {
    /// Every listed row event with the number of gaps before it.
    rows: Vec<(usize, TimeAnomaly)>,
    gaps: usize,
}

impl EventList {
    pub fn new(flight: &Flight, only: Option<Kind>) -> Self {
        let is_shown = |kind| only.is_none_or(|only| only == kind);
        let anomalies = &flight.log().report().anomalies;
        let mut shown: Vec<TimeAnomaly> = anomalies
            .iter()
            .copied()
            .filter(|anomaly| is_shown(Kind::of(anomaly)))
            .collect();
        shown.sort_by_key(|anomaly| (anomaly.time_ms, anomaly.line));
        let times = flight.log().times();
        let gaps_before = |time_ms| {
            let starts_before = |&left: &u32| times[left as usize] < time_ms;
            flight.gap_lefts().partition_point(starts_before)
        };
        let has_gaps = is_shown(Kind::Gap);
        Self {
            rows: shown
                .into_iter()
                .map(|row| {
                    (
                        if has_gaps {
                            gaps_before(row.time_ms)
                        } else {
                            0
                        },
                        row,
                    )
                })
                .collect(),
            gaps: if has_gaps { flight.gap_count() } else { 0 },
        }
    }

    pub fn len(&self) -> usize {
        self.gaps + self.rows.len()
    }

    pub fn get(&self, flight: &Flight, index: usize) -> Option<Event> {
        let place = |ordinal: usize| self.rows[ordinal].0 + ordinal;
        let (mut low, mut high) = (0, self.rows.len());
        while low < high {
            let middle = low.midpoint(high);
            if place(middle) < index {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        if low < self.rows.len() && place(low) == index {
            return Some(Event::Row(self.rows[low].1));
        }
        let gap = index - low;
        (gap < self.gaps).then(|| flight.gap(gap).map(Event::Gap))?
    }

    /// The event the cursor is in or on.
    pub fn at(&self, flight: &Flight, time_ms: i64) -> Option<usize> {
        if let Reading::Gap { left } = flight.locate(time_ms) {
            let gap = flight.gap_lefts().binary_search(&(left as u32)).ok()?;
            let rows_before = self.rows.partition_point(|&(gaps, _)| gaps <= gap);
            return (gap < self.gaps).then_some(gap + rows_before);
        }
        let ordinal = self.rows.partition_point(|(_, row)| row.time_ms < time_ms);
        let &(gaps, row) = self.rows.get(ordinal)?;
        (row.time_ms == time_ms).then_some(gaps + ordinal)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use flightscope_core::{GapThreshold, JobControl, import};

    use super::*;

    fn flight() -> Flight {
        let mut csv = "time_ms,east_m,north_m,altitude_m,speed_mps\n".to_owned();
        for time in [0, 0, 100, 5_000, 5_100, 5_100, 9_000, 8_900, 20_000, 20_000] {
            let speed = if csv.lines().count() > 9 { 2 } else { 1 };
            csv.push_str(&format!("{time},0,0,0,{speed}\n"));
        }
        let log = import(csv.as_bytes(), &JobControl::default()).unwrap();
        Flight::new(Arc::new(log), GapThreshold::from_millis(1_000).unwrap())
    }

    fn time(event: Event) -> i64 {
        match event {
            Event::Gap(gap) => gap.left_ms,
            Event::Row(row) => row.time_ms,
        }
    }

    #[test]
    fn every_event_is_listed_once_in_order_of_time() {
        let flight = flight();
        let list = EventList::new(&flight, None);
        let expected: usize = Kind::ALL.iter().map(|kind| kind.count(&flight)).sum();
        assert_eq!((list.len(), expected), (7, 7));
        let events: Vec<Event> = (0..list.len())
            .map(|index| list.get(&flight, index).unwrap())
            .collect();
        assert!(events.is_sorted_by_key(|&event| time(event)), "{events:?}");
        let gaps = events.iter().filter(|event| matches!(event, Event::Gap(_)));
        assert_eq!(gaps.count(), flight.gap_count());
        assert_eq!(list.get(&flight, list.len()), None);
    }

    #[test]
    fn a_filter_keeps_one_kind() {
        let flight = flight();
        for kind in Kind::ALL {
            let list = EventList::new(&flight, Some(kind));
            assert_eq!(list.len(), kind.count(&flight), "{kind:?}");
            for index in 0..list.len() {
                let found = match list.get(&flight, index).unwrap() {
                    Event::Gap(_) => Kind::Gap,
                    Event::Row(row) => Kind::of(&row),
                };
                assert_eq!(found, kind);
            }
        }
    }

    #[test]
    fn the_cursor_finds_its_event() {
        let flight = flight();
        let list = EventList::new(&flight, None);
        for index in 0..list.len() {
            let event = list.get(&flight, index).unwrap();
            let at = match event {
                Event::Gap(gap) => gap.midpoint_ms(),
                Event::Row(row) => row.time_ms,
            };
            assert_eq!(list.at(&flight, at), Some(index), "{event:?}");
        }
        assert_eq!(list.at(&flight, 50), None);
        let only_rows = EventList::new(&flight, Some(Kind::Duplicate));
        assert_eq!(only_rows.at(&flight, 3_000), None);
    }
}
