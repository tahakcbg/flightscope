use std::time::Duration;

pub const SPEEDS: [f64; 9] = [0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 50.0, 200.0, 1000.0];

#[derive(Clone, Debug)]
pub struct Playback {
    cursor_ms: i64,
    bounds: (i64, i64),
    remainder_ms: f64,
    speed: f64,
    playing: bool,
}

impl Playback {
    pub fn new(bounds: (i64, i64)) -> Self {
        Self {
            cursor_ms: bounds.0,
            bounds,
            remainder_ms: 0.0,
            speed: 1.0,
            playing: false,
        }
    }

    pub fn cursor_ms(&self) -> i64 {
        self.cursor_ms
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn speed(&self) -> f64 {
        self.speed
    }

    pub fn seek(&mut self, time_ms: i64) {
        self.cursor_ms = time_ms.clamp(self.bounds.0, self.bounds.1);
        self.remainder_ms = 0.0;
    }

    pub fn toggle(&mut self) {
        if self.playing {
            self.pause();
            return;
        }
        if self.cursor_ms == self.bounds.1 {
            self.seek(self.bounds.0);
        }
        self.playing = self.bounds.0 < self.bounds.1;
    }

    pub fn pause(&mut self) {
        self.playing = false;
        self.remainder_ms = 0.0;
    }

    pub fn set_speed(&mut self, speed: f64) {
        if SPEEDS.contains(&speed) {
            self.speed = speed;
        }
    }

    pub fn step_speed(&mut self, faster: bool) {
        let current = SPEEDS.iter().position(|&speed| speed == self.speed);
        let next = match (current, faster) {
            (Some(index), true) => index + 1,
            (Some(index), false) => index.saturating_sub(1),
            (None, _) => return,
        };
        if let Some(&speed) = SPEEDS.get(next) {
            self.speed = speed;
        }
    }

    pub fn advance(&mut self, elapsed: Duration) {
        if !self.playing {
            return;
        }
        let total = elapsed.as_secs_f64() * 1000.0 * self.speed + self.remainder_ms;
        let whole = total.floor();
        self.remainder_ms = total - whole;
        self.cursor_ms = self.cursor_ms.saturating_add_unsigned(whole as u64);
        if self.cursor_ms >= self.bounds.1 {
            self.cursor_ms = self.bounds.1;
            self.pause();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sub_millisecond_frames_accumulate_without_drift() {
        let mut playback = Playback::new((0, 60_000));
        playback.set_speed(0.25);
        playback.toggle();
        for _ in 0..10_000 {
            playback.advance(Duration::from_micros(700));
        }
        assert_eq!(playback.cursor_ms(), 1750);
    }

    #[test]
    fn playback_stops_exactly_at_the_end_and_restarts_from_the_beginning() {
        let mut playback = Playback::new((-500, 1000));
        playback.toggle();
        playback.advance(Duration::from_secs(60));
        assert_eq!(playback.cursor_ms(), 1000);
        assert!(!playback.is_playing());
        playback.toggle();
        assert_eq!(playback.cursor_ms(), -500);
        assert!(playback.is_playing());
    }

    #[test]
    fn a_single_instant_never_starts_playing() {
        let mut playback = Playback::new((7, 7));
        playback.toggle();
        assert!(!playback.is_playing());
    }

    #[test]
    fn advancing_near_the_integer_limit_saturates() {
        let mut playback = Playback::new((i64::MIN, i64::MAX));
        playback.seek(i64::MAX - 1);
        playback.set_speed(1000.0);
        playback.toggle();
        playback.advance(Duration::from_secs(u64::MAX / 2));
        assert_eq!(playback.cursor_ms(), i64::MAX);
    }

    #[test]
    fn seeking_clamps_to_the_recording() {
        let mut playback = Playback::new((10, 20));
        playback.seek(-5);
        assert_eq!(playback.cursor_ms(), 10);
        playback.seek(500);
        assert_eq!(playback.cursor_ms(), 20);
    }

    #[test]
    fn speed_steps_stop_at_both_ends_and_reject_unlisted_values() {
        let mut playback = Playback::new((0, 1));
        for _ in 0..20 {
            playback.step_speed(true);
        }
        assert_eq!(playback.speed(), 1000.0);
        for _ in 0..20 {
            playback.step_speed(false);
        }
        assert_eq!(playback.speed(), 0.25);
        playback.set_speed(f64::NAN);
        assert_eq!(playback.speed(), 0.25);
    }

    #[test]
    fn paused_playback_ignores_elapsed_time() {
        let mut playback = Playback::new((0, 1000));
        playback.advance(Duration::from_secs(1));
        assert_eq!(playback.cursor_ms(), 0);
    }
}
