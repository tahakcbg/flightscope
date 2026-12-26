use std::fmt::Write;

const SECOND: u64 = 1_000;
const MINUTE: u64 = 60 * SECOND;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

const TIME_STEPS: [u64; 27] = [
    1,
    2,
    5,
    10,
    20,
    50,
    100,
    200,
    500,
    SECOND,
    2 * SECOND,
    5 * SECOND,
    10 * SECOND,
    15 * SECOND,
    30 * SECOND,
    MINUTE,
    2 * MINUTE,
    5 * MINUTE,
    10 * MINUTE,
    15 * MINUTE,
    30 * MINUTE,
    HOUR,
    2 * HOUR,
    3 * HOUR,
    6 * HOUR,
    12 * HOUR,
    DAY,
];

pub fn clock(ms: u64) -> String {
    let mut text = whole_clock(ms);
    write_millis(&mut text, ms);
    text
}

fn whole_clock(ms: u64) -> String {
    let (days, hours) = (ms / DAY, ms % DAY / HOUR);
    let (minutes, seconds) = (ms % HOUR / MINUTE, ms % MINUTE / SECOND);
    if days > 0 {
        format!("{days}d {hours:02}:{minutes:02}:{seconds:02}")
    } else if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

fn write_millis(text: &mut String, ms: u64) {
    let _ = write!(text, ".{:03}", ms % SECOND);
}

pub fn duration(ms: u64) -> String {
    if ms < MINUTE {
        format!("{}.{:03} s", ms / SECOND, ms % SECOND)
    } else {
        clock(ms)
    }
}

pub fn time_tick(ms: u64, step: u64) -> String {
    if step >= DAY {
        return format!("{} d", ms / DAY);
    }
    let mut text = whole_clock(ms);
    if step < SECOND {
        write_millis(&mut text, ms);
    }
    text
}

pub fn time_step(minimum: u64) -> u64 {
    TIME_STEPS
        .into_iter()
        .find(|&step| step >= minimum)
        .unwrap_or_else(|| {
            let days = nice_step(minimum as f64 / DAY as f64);
            (days * DAY as f64) as u64
        })
}

pub fn nice_step(minimum: f64) -> f64 {
    if !minimum.is_finite() || minimum <= 0.0 {
        return 1.0;
    }
    let magnitude = 10f64.powf(minimum.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|factor| factor * magnitude)
        .find(|&step| step >= minimum * (1.0 - 1e-9))
        .unwrap_or(10.0 * magnitude)
}

pub fn ticks(min: f64, max: f64, step: f64) -> impl Iterator<Item = f64> {
    let first = (min / step).ceil();
    let last = (max / step).floor();
    let count = (last - first + 1.0).clamp(0.0, 200.0) as usize;
    (0..count).map(move |index| (first + index as f64) * step)
}

pub fn decimals(step: f64) -> usize {
    (-(step.log10() + 1e-9).floor()).clamp(0.0, 9.0) as usize
}

pub fn tick(value: f64, step: f64) -> String {
    let value = if value.abs() < step * 1e-6 {
        0.0
    } else {
        value
    };
    signed(value, decimals(step))
}

pub fn signed(value: f64, places: usize) -> String {
    let text = format!("{value:.places$}");
    match text.strip_prefix('-') {
        Some(digits) if digits.bytes().all(|byte| matches!(byte, b'0' | b'.')) => digits.to_owned(),
        Some(digits) => format!("−{digits}"),
        None => text,
    }
}

pub fn count(value: u64) -> String {
    let digits = value.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

pub fn length(metres: f64) -> String {
    if metres >= 1000.0 {
        format!("{} km", metres / 1000.0)
    } else if metres >= 1.0 {
        format!("{metres} m")
    } else {
        format!("{} m", signed(metres, decimals(metres)))
    }
}

pub fn speed_factor(speed: f64) -> String {
    format!("{speed}×")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clocks_grow_only_as_needed() {
        assert_eq!(clock(22_500), "00:22.500");
        assert_eq!(clock(3_723_004), "1:02:03.004");
        assert_eq!(clock(90_061_000), "1d 01:01:01.000");
        assert_eq!(duration(5_000), "5.000 s");
        assert_eq!(duration(61_000), "01:01.000");
        assert_eq!(clock(u64::MAX), "213503982334d 14:25:51.615");
    }

    #[test]
    fn time_steps_are_never_smaller_than_requested() {
        for minimum in [
            0,
            1,
            3,
            499,
            501,
            14_999,
            3_600_001,
            DAY + 1,
            u64::MAX / 100,
        ] {
            let step = time_step(minimum);
            assert!(step >= minimum && step > 0, "{minimum} gave {step}");
        }
        assert_eq!(time_tick(20_000, 5_000), "00:20");
        assert_eq!(time_tick(20_250, 250), "00:20.250");
        assert_eq!(time_tick(3 * DAY, DAY), "3 d");
    }

    #[test]
    fn numeric_steps_follow_one_two_five() {
        assert_eq!(nice_step(0.03), 0.05);
        assert_eq!(nice_step(1.0), 1.0);
        assert_eq!(nice_step(1.2), 2.0);
        assert_eq!(nice_step(700.0), 1000.0);
        assert_eq!(nice_step(0.0), 1.0);
        assert_eq!(nice_step(f64::NAN), 1.0);
    }

    #[test]
    fn ticks_stay_inside_the_range_and_label_cleanly() {
        let labels: Vec<String> = ticks(-0.35, 0.31, 0.1).map(|t| tick(t, 0.1)).collect();
        assert_eq!(labels, ["−0.3", "−0.2", "−0.1", "0.0", "0.1", "0.2", "0.3"]);
        assert_eq!(ticks(0.0, f64::MAX, 1.0).count(), 200);
        assert_eq!(ticks(5.0, 1.0, 1.0).count(), 0);
    }

    #[test]
    fn values_never_show_a_negative_zero() {
        assert_eq!(signed(-0.00001, 3), "0.000");
        assert_eq!(signed(-1.5, 1), "−1.5");
        assert_eq!(count(999_951), "999,951");
        assert_eq!(count(12), "12");
        assert_eq!(length(0.5), "0.5 m");
        assert_eq!(length(2000.0), "2 km");
    }
}
