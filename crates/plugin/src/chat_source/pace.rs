//! When the next frame of OBS will be seen, by the clock of the chat.
//!
//! A chat moves evenly only if every picture is made for the moment it is seen. OBS counts these
//! moments in nanoseconds since the computer was started, one interval after the other, and a chat
//! in milliseconds since 1970. How far apart the two are is measured once and then kept: measured
//! anew for every frame, it would be a little different each time, and so would the steps of
//! everything that moves.

/// The distance is measured anew when it is wrong by more than this, in milliseconds: the clock of
/// the computer has been set, or the computer has slept.
const SLIP: f64 = 50.0;

#[derive(Default)]
pub struct Pace {
    /// How many milliseconds the clock of the chat is ahead of the one of OBS.
    ahead: Option<f64>,
}

/// What the clocks say while OBS makes a frame.
#[derive(Clone, Copy, Debug)]
pub struct Reading {
    /// When this frame belongs on the screen, and the time from one frame to the next, in
    /// nanoseconds.
    pub frame: u64,
    pub interval: u64,
    /// The time by the clock of OBS, in nanoseconds, and by the clock of the chat, in milliseconds.
    pub system: u64,
    pub now: f64,
}

fn ms(nanoseconds: u64) -> f64 {
    nanoseconds as f64 / 1e6
}

impl Pace {
    /// When the next frame will be seen, by the clock of the chat.
    pub fn next(&mut self, seen: Reading) -> f64 {
        let measured = seen.now - ms(seen.system);
        let ahead = match self.ahead {
            Some(ahead) if (ahead - measured).abs() <= SLIP => ahead,
            _ => *self.ahead.insert(measured),
        };
        ms(seen.frame + seen.interval) + ahead
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTERVAL: u64 = 16_666_666;
    /// Three days after the computer was started, in 2026.
    const BEGAN: u64 = 259_200_000_000_000;
    const EPOCH: f64 = 1_790_000_000_000.0;

    /// Frame `n`, looked at `late` nanoseconds after its time.
    fn reading(n: u64, late: u64) -> Reading {
        let frame = BEGAN + n * INTERVAL;
        let system = frame + late;
        Reading { frame, interval: INTERVAL, system, now: EPOCH + ms(system - BEGAN) }
    }

    #[test]
    fn steps_are_even_however_late_a_frame_begins() {
        let mut pace = Pace::default();
        let mut last = pace.next(reading(0, 90_000));
        for n in 1..2000 {
            let mut seen = reading(n, n * 7919 % 14_000_000);
            // A moment passes between the two clocks.
            seen.now += (n % 7) as f64 * 0.003;
            let at = pace.next(seen);
            assert!((at - last - ms(INTERVAL)).abs() < 0.001, "step {n}: {}", at - last);
            last = at;
        }
        assert!((last - (EPOCH + ms(2000 * INTERVAL))).abs() < 0.01, "it is the time of the next frame");
    }

    #[test]
    fn frames_that_are_left_out_are_one_long_step() {
        let mut pace = Pace::default();
        let before = pace.next(reading(10, 0));
        let after = pace.next(reading(14, 0));
        assert!((after - before - 4.0 * ms(INTERVAL)).abs() < 0.001);
    }

    #[test]
    fn a_clock_that_was_set_is_followed_at_once() {
        let mut pace = Pace::default();
        pace.next(reading(0, 0));
        let mut seen = reading(1, 0);
        seen.now += 3_600_000.0;
        let at = pace.next(seen);
        assert!((at - seen.now - ms(INTERVAL)).abs() < 0.001);
        seen = reading(2, 0);
        seen.now += 3_600_000.0;
        assert!((pace.next(seen) - at - ms(INTERVAL)).abs() < 0.001, "and even again");
    }
}
