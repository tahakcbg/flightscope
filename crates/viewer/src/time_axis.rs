use eframe::egui::Rangef;
use flightscope_core::TimeWindow;

const MIN_SPAN_MS: f64 = 20.0;

#[derive(Clone, Copy, Debug)]
pub struct TimeAxis {
    pub window: TimeWindow,
    pub range: Rangef,
}

impl TimeAxis {
    pub fn x_of(&self, time_ms: i64) -> f32 {
        let offset = signed_offset(self.window.start_ms, time_ms);
        let fraction = offset / self.window.span_ms().max(1) as f64;
        self.range.min + (fraction * f64::from(self.range.span())) as f32
    }

    pub fn time_at(&self, x: f32) -> i64 {
        let fraction = f64::from((x - self.range.min) / self.range.span().max(1.0));
        shift(
            self.window.start_ms,
            fraction * self.window.span_ms() as f64,
        )
    }
}

pub fn full_window((first, last): (i64, i64)) -> TimeWindow {
    if first == last {
        TimeWindow {
            start_ms: first.saturating_sub(500),
            end_ms: last.saturating_add(500),
        }
    } else {
        TimeWindow {
            start_ms: first,
            end_ms: last,
        }
    }
}

pub fn zoomed(window: TimeWindow, full: TimeWindow, anchor_ms: i64, factor: f64) -> TimeWindow {
    let span = window.span_ms() as f64;
    let full_span = full.span_ms() as f64;
    let target = (span / factor).clamp(MIN_SPAN_MS.min(full_span), full_span);
    let left_share = signed_offset(window.start_ms, anchor_ms) / span.max(1.0);
    placed(shift(anchor_ms, -target * left_share), target, full)
}

pub fn panned(window: TimeWindow, full: TimeWindow, fraction: f64) -> TimeWindow {
    let span = window.span_ms() as f64;
    placed(shift(window.start_ms, span * fraction), span, full)
}

pub fn revealing(window: TimeWindow, full: TimeWindow, time_ms: i64) -> TimeWindow {
    if (window.start_ms..=window.end_ms).contains(&time_ms) {
        return window;
    }
    let span = window.span_ms() as f64;
    placed(shift(time_ms, -span * 0.1), span, full)
}

fn placed(start_ms: i64, span: f64, full: TimeWindow) -> TimeWindow {
    let span = span.round() as u64;
    if span >= full.span_ms() {
        return full;
    }
    let latest_start = full.end_ms.saturating_sub_unsigned(span);
    let start_ms = start_ms.clamp(full.start_ms, latest_start);
    TimeWindow {
        start_ms,
        end_ms: start_ms.saturating_add_unsigned(span),
    }
}

fn signed_offset(from: i64, to: i64) -> f64 {
    let magnitude = from.abs_diff(to) as f64;
    if to < from { -magnitude } else { magnitude }
}

fn shift(time_ms: i64, offset: f64) -> i64 {
    let magnitude = offset.abs().round() as u64;
    if offset < 0.0 {
        time_ms.saturating_sub_unsigned(magnitude)
    } else {
        time_ms.saturating_add_unsigned(magnitude)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn window() -> impl Strategy<Value = TimeWindow> {
        (any::<i64>(), any::<i64>()).prop_map(|(a, b)| full_window((a.min(b), a.max(b))))
    }

    proptest! {
        #[test]
        fn zooming_and_panning_stay_inside_the_recording(
            full in window(),
            steps in prop::collection::vec((0.01f64..100.0, 0.0f32..1.0, -3.0f64..3.0), 1..12),
        ) {
            let mut view = full;
            for (factor, share, pan) in steps {
                let axis = TimeAxis { window: view, range: Rangef::new(0.0, 1000.0) };
                view = zoomed(view, full, axis.time_at(share * 1000.0), factor);
                prop_assert!(view.start_ms >= full.start_ms && view.end_ms <= full.end_ms);
                prop_assert!(view.start_ms <= view.end_ms);
                view = panned(view, full, pan);
                prop_assert!(view.start_ms >= full.start_ms && view.end_ms <= full.end_ms);
            }
        }

        #[test]
        fn pixels_and_times_convert_back(start in -1_000_000i64..1_000_000, span in 1i64..5_000_000) {
            let axis = TimeAxis {
                window: TimeWindow { start_ms: start, end_ms: start + span },
                range: Rangef::new(60.0, 1460.0),
            };
            let tolerance = span / 1400 + 2;
            for share in [0, 1, 3, 7, 10] {
                let time = start + span * share / 10;
                prop_assert!((axis.time_at(axis.x_of(time)) - time).abs() <= tolerance);
            }
        }
    }

    #[test]
    fn zooming_keeps_the_anchor_in_place() {
        let full = TimeWindow {
            start_ms: 0,
            end_ms: 60_000,
        };
        let view = zoomed(full, full, 15_000, 4.0);
        assert_eq!(
            view,
            TimeWindow {
                start_ms: 11_250,
                end_ms: 26_250
            }
        );
        assert_eq!(zoomed(view, full, 15_000, 0.001), full);
    }

    #[test]
    fn revealing_moves_only_when_needed() {
        let full = TimeWindow {
            start_ms: 0,
            end_ms: 60_000,
        };
        let view = TimeWindow {
            start_ms: 0,
            end_ms: 10_000,
        };
        assert_eq!(revealing(view, full, 10_000), view);
        assert_eq!(
            revealing(view, full, 22_500),
            TimeWindow {
                start_ms: 21_500,
                end_ms: 31_500
            }
        );
        assert_eq!(revealing(view, full, 60_000).end_ms, 60_000);
    }

    #[test]
    fn a_single_instant_gets_a_visible_window() {
        let window = full_window((42, 42));
        assert_eq!(window.span_ms(), 1000);
        let axis = TimeAxis {
            window,
            range: Rangef::new(0.0, 100.0),
        };
        assert!((axis.x_of(42) - 50.0).abs() < 0.01);
    }
}
