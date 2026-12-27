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

/// A length of time with its units, exact below an hour, to the second below a day and to the
/// minute above.
pub fn duration(ms: u64) -> String {
    let (days, hours) = (ms / DAY, ms % DAY / HOUR);
    let (minutes, seconds) = (ms % HOUR / MINUTE, ms % MINUTE / SECOND);
    let millis = ms % SECOND;
    if days > 0 {
        format!("{days} d {hours} h {minutes} min")
    } else if hours > 0 {
        format!("{hours} h {minutes} min {seconds} s")
    } else if minutes > 0 {
        format!("{minutes} min {seconds}.{millis:03} s")
    } else {
        format!("{seconds}.{millis:03} s")
    }
}

/// Reads what `clock` writes, or a number of seconds.
pub fn parse_clock(text: &str) -> Option<u64> {
    let number = |digits: &str| -> Option<u64> {
        let is_plain = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
        is_plain.then(|| digits.parse().ok()).flatten()
    };
    let (days, rest) = match text.trim().split_once('d') {
        Some((days, rest)) => (number(days.trim())?, rest.trim()),
        None => (0, text.trim()),
    };
    let mut total = days.checked_mul(DAY)?;
    if rest.is_empty() {
        return (days > 0).then_some(total);
    }
    let (whole, fraction) = rest.split_once('.').unwrap_or((rest, "0"));
    let mut unit = SECOND;
    for (place, part) in whole.rsplit(':').enumerate() {
        if place > 2 {
            return None;
        }
        total = total.checked_add(number(part)?.checked_mul(unit)?)?;
        unit *= 60;
    }
    let millis = number(fraction)
        .filter(|_| fraction.len() <= 3)?
        .checked_mul(10_u64.pow(3 - fraction.len() as u32))?;
    total.checked_add(millis)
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

/// Marks a number as an estimate. A sign directly before a minus would look like a second one.
pub fn estimated(number: &str) -> String {
    if number.starts_with(|first: char| first.is_ascii_digit()) {
        format!("~{number}")
    } else {
        format!("~ {number}")
    }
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

/// The shortest text that names exactly this number.
pub fn exact(value: f64) -> String {
    format!("{value}").replace('-', "−")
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
        assert_eq!(clock(u64::MAX), "213503982334d 14:25:51.615");
    }

    #[test]
    fn durations_name_their_units_at_every_length() {
        assert_eq!(duration(59_999), "59.999 s");
        assert_eq!(duration(60_000), "1 min 0.000 s");
        assert_eq!(duration(61_250), "1 min 1.250 s");
        assert_eq!(duration(3_723_004), "1 h 2 min 3 s");
        assert_eq!(duration(90_061_000), "1 d 1 h 1 min");
        assert_eq!(duration(u64::MAX), "213503982334 d 14 h 25 min");
    }

    #[test]
    fn typed_times_mean_what_the_clock_shows() {
        for ms in [0, 5, 22_500, 3_723_004, 90_061_000, u64::MAX] {
            assert_eq!(parse_clock(&clock(ms)), Some(ms));
        }
        for (text, ms) in [
            ("22.5", 22_500),
            (" 75 ", 75_000),
            ("1:15.25", 75_250),
            ("2d", 2 * DAY),
            ("1d 90", DAY + 90_000),
        ] {
            assert_eq!(parse_clock(text), Some(ms), "{text}");
        }
        for text in [
            "",
            "d",
            "abc",
            "-5",
            "1:2:3:4",
            "1.",
            "1.2345",
            ":5",
            "+3",
            "99999999999999999999",
        ] {
            assert_eq!(parse_clock(text), None, "{text}");
        }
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
