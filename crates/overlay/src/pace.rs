//! How soon one picture follows another while something moves: every one is seen for as long as the
//! others, and there are no more of them than the screen shows.

use std::time::Duration;

/// Screens that could show many more get no more than this in a second: nobody sees the difference
/// in a chat, and the game needs the computer.
const MOST: f64 = 76.0;
/// The moment after a refresh when the next picture is begun, so that it is certainly the next one.
const AFTER: f64 = 0.0004;
/// If the system does not say how often the screen is refreshed.
const USUAL: f64 = 1.0 / 60.0;
/// The first picture of a style takes much longer than all others: nobody has to rest from that.
const RARE: f64 = 0.05;

/// The refreshes of the screen, in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beat {
    /// How long ago one was.
    pub since: f64,
    pub period: f64,
}

/// How long to wait before the next picture is begun. `spent`: how long ago the last one was.
/// `work`: how long it took to paint. The rest is not shorter: half of the time belongs to others.
pub fn pause(beat: Option<Beat>, spent: Duration, work: Duration) -> Duration {
    let (spent, work) = (spent.as_secs_f64(), work.as_secs_f64());
    let rest = if work < RARE { work } else { 0.0 };
    let sane = |b: &Beat| (0.0..1.0).contains(&b.since) && (0.002..0.1).contains(&b.period);
    let Some(Beat { since, period }) = beat.filter(sane) else {
        return Duration::from_secs_f64((USUAL - spent).max(rest).max(0.001));
    };
    let every = (1.0 / (period * MOST)).ceil().max(1.0);
    let since = since % period;
    // Counted from the last refresh there was: after which one the last picture was begun. A little
    // before one counts as after it.
    let begun = ((since - spent) / period + 0.03).floor();
    let next = (begun + every).max(1.0);
    let pause = next * period - since + AFTER;
    let short = ((rest - pause) / period).ceil().max(0.0);
    Duration::from_secs_f64(pause + short * period)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Makes pictures for two seconds, each of which takes this long, and returns how many
    /// refreshes lie between them. The first one begins at any moment, the others in time.
    fn run(hertz: f64, work: f64) -> Vec<u32> {
        let period = 1.0 / hertz;
        let (mut now, mut seen) = (0.0137, Vec::new());
        while now < 2.0 {
            let begun = now;
            now += work;
            // It is seen at the next refresh.
            seen.push((now / period).floor() as u32 + 1);
            let beat = Beat { since: now % period, period };
            now += pause(Some(beat), Duration::from_secs_f64(now - begun), Duration::from_secs_f64(work)).as_secs_f64();
        }
        seen.windows(2).skip(1).map(|p| p[1] - p[0]).collect()
    }

    #[test]
    fn as_many_as_the_screen_shows_and_evenly() {
        for (hertz, apart) in
            [(60.0, 1), (59.94, 1), (75.0, 1), (100.0, 2), (120.0, 2), (144.0, 2), (165.0, 3), (240.0, 4)]
        {
            let steps = run(hertz, 0.002);
            assert!(steps.iter().all(|s| *s == apart), "{hertz} Hz: {steps:?}");
        }
        assert!(run(30.0, 0.002).iter().all(|s| *s == 1));
    }

    #[test]
    fn a_slow_computer_makes_fewer_and_has_half_of_its_time_for_others() {
        for (work, apart) in [(0.007, 1), (0.010, 2), (0.016, 2), (0.020, 3)] {
            let steps = run(60.0, work);
            assert!(steps.iter().all(|s| *s == apart), "{work}: {steps:?}");
        }
        // Not after a picture that took long only once.
        let beat = Some(Beat { since: 0.0, period: 1.0 / 60.0 });
        let ms = Duration::from_millis;
        assert!(pause(beat, ms(300), ms(300)) < ms(18) && pause(None, ms(300), ms(300)) == ms(1));
        // And nobody rests from waiting for the next one.
        assert!(pause(beat, ms(300), ms(1)) < ms(18));
    }

    #[test]
    fn without_a_beat_there_are_sixty_in_a_second() {
        let ms = Duration::from_millis;
        for beat in [
            None,
            Some(Beat { since: 0.0, period: 0.0 }),
            Some(Beat { since: 0.0, period: f64::NAN }),
            Some(Beat { since: 0.0, period: 30.0 }),
            // The screen is off.
            Some(Beat { since: 900.0, period: 0.0166 }),
            Some(Beat { since: -0.5, period: 0.0166 }),
        ] {
            let pause = pause(beat, ms(5), ms(2));
            assert!(pause > ms(11) && pause < ms(12), "{beat:?}: {pause:?}");
        }
        assert_eq!(pause(None, ms(300), ms(2)), ms(2));
    }

    #[test]
    fn it_never_waits_for_long() {
        for hertz in [10.5, 24.0, 60.0, 500.0] {
            for spent in [0, 1, 7, 40, 3000] {
                let beat = Beat { since: 0.99 / hertz, period: 1.0 / hertz };
                let spent = Duration::from_millis(spent);
                let most = 2.1 / hertz.min(76.0);
                assert!(pause(Some(beat), spent, Duration::ZERO).as_secs_f64() < most);
                assert!(pause(Some(beat), spent, spent).as_secs_f64() < most + RARE);
            }
        }
    }
}
