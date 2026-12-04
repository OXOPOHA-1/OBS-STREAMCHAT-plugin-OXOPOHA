//! Turning finished requests into "YouTube is failing, check the route".
//!
//! Two signals, both only for `https://youtube.com/` and `https://www.youtube.com/`:
//!
//! * dead: failed requests and requests that took 8 s or more, in a 2-minute window, where a
//!   failure weighs as much as two slow answers; two weights raise the alarm;
//! * slow: live chat polls (`get_live_chat`) in a 90-second window: at least 8 of them spanning
//!   more than 45 s with a median above 3 s mean the chat works but lags.
//!
//! An alarm is raised at most every 2 minutes, a "slow" one at most every 10 minutes, and each
//! alarm starts both windows afresh.

use std::collections::VecDeque;
use std::time::Duration;

use streamchat_core::net::NetError;
use tokio::time::Instant;

const BAD_WINDOW: Duration = Duration::from_secs(120);
const BAD_ANSWER: Duration = Duration::from_secs(8);
const CHAT_WINDOW: Duration = Duration::from_secs(90);
const CHAT_SAMPLES: usize = 8;
const CHAT_SPAN: Duration = Duration::from_secs(45);
const CHAT_MEDIAN: Duration = Duration::from_secs(3);
const ALARM_EVERY: Duration = Duration::from_secs(120);
const SLOW_ALARM_EVERY: Duration = Duration::from_secs(600);

/// Why the route should be checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Alarm {
    /// The chat works but lags (rather than requests failing).
    pub(crate) slow: bool,
    /// For the log.
    pub(crate) why: String,
}

#[derive(Default)]
pub(crate) struct Reports {
    bad: VecDeque<Instant>,
    chat: VecDeque<(Instant, Duration)>,
    last_alarm: Option<Instant>,
    last_slow_alarm: Option<Instant>,
}

impl Reports {
    /// Records a finished request; returns an alarm when the route should be checked.
    pub(crate) fn record(
        &mut self,
        url: &str,
        outcome: Result<Duration, (&NetError, Duration)>,
        now: Instant,
    ) -> Option<Alarm> {
        if !is_youtube(url) {
            return None;
        }
        match outcome {
            Ok(took) if took < BAD_ANSWER => {
                if !url.contains("get_live_chat") {
                    return None;
                }
                self.chat.push_back((now, took));
                while self.chat.front().is_some_and(|(t, _)| now.duration_since(*t) > CHAT_WINDOW) {
                    self.chat.pop_front();
                }
                let span = self.chat.front().map_or(Duration::ZERO, |(t, _)| now.duration_since(*t));
                if self.chat.len() < CHAT_SAMPLES || span <= CHAT_SPAN {
                    return None;
                }
                let mut times: Vec<Duration> = self.chat.iter().map(|(_, d)| *d).collect();
                times.sort_unstable();
                let median = times.get(times.len() / 2).copied().unwrap_or_default();
                if median <= CHAT_MEDIAN {
                    return None;
                }
                self.alarm(true, format!("chat answers take {:.1} s", median.as_secs_f64()), now)
            }
            outcome => {
                self.bad.push_back(now);
                if outcome.is_err() {
                    self.bad.push_back(now);
                }
                while self.bad.front().is_some_and(|t| now.duration_since(*t) > BAD_WINDOW) {
                    self.bad.pop_front();
                }
                if self.bad.len() < 2 {
                    return None;
                }
                let why = match outcome {
                    Err((e, _)) => e.to_string(),
                    Ok(took) => format!("an answer took {} s", took.as_secs()),
                };
                self.alarm(false, why, now)
            }
        }
    }

    fn alarm(&mut self, slow: bool, why: String, now: Instant) -> Option<Alarm> {
        let recent = |t: Option<Instant>, every| t.is_some_and(|t| now.duration_since(t) < every);
        if recent(self.last_alarm, ALARM_EVERY) || (slow && recent(self.last_slow_alarm, SLOW_ALARM_EVERY)) {
            return None;
        }
        self.last_alarm = Some(now);
        if slow {
            self.last_slow_alarm = Some(now);
        }
        self.clear();
        Some(Alarm { slow, why })
    }

    /// Forgets the windows (after a route switch, failures of the closed connections say nothing
    /// about the new route).
    pub(crate) fn clear(&mut self) {
        self.bad.clear();
        self.chat.clear();
    }
}

/// `https://youtube.com/…` or `https://www.youtube.com/…`.
fn is_youtube(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    rest.strip_prefix("www.").unwrap_or(rest).starts_with("youtube.com/")
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAT: &str = "https://www.youtube.com/youtubei/v1/live_chat/get_live_chat?key=x";

    #[test]
    fn only_youtube_counts() {
        assert!(is_youtube("https://www.youtube.com/watch"));
        assert!(is_youtube("https://youtube.com/"));
        assert!(!is_youtube("https://i.ytimg.com/vi/x.jpg"));
        assert!(!is_youtube("http://www.youtube.com/"));
        assert!(!is_youtube("https://www.youtube.com.evil/"));
    }

    #[tokio::test(start_paused = true)]
    async fn windows_and_limits() {
        let mut r = Reports::default();
        let t0 = Instant::now();
        let err = NetError::Connect("reset".into());
        let slow = Ok(Duration::from_secs(9));
        // one slow answer is not enough, two are
        assert_eq!(r.record(CHAT, slow, t0), None);
        assert_eq!(r.record("https://cdn.7tv.app/x", Err((&err, Duration::ZERO)), t0), None);
        assert!(r.record(CHAT, slow, t0 + Duration::from_secs(1)).is_some_and(|a| !a.slow));
        // within 2 minutes of an alarm nothing more is raised, even for a failure
        let t1 = t0 + Duration::from_secs(60);
        assert_eq!(r.record(CHAT, Err((&err, Duration::ZERO)), t1), None);
        // one failure weighs two
        let t2 = t0 + Duration::from_secs(122);
        assert!(r.record(CHAT, Err((&err, Duration::ZERO)), t2).is_some());
        // entries older than the window are forgotten
        let t3 = t2 + Duration::from_secs(200);
        assert_eq!(r.record(CHAT, slow, t3), None);
        assert_eq!(r.record(CHAT, slow, t3 + Duration::from_secs(121)), None);
    }

    #[tokio::test(start_paused = true)]
    async fn lagging_chat() {
        let mut r = Reports::default();
        let t0 = Instant::now();
        let poll = |r: &mut Reports, i: u64, ms: u64| {
            r.record(CHAT, Ok(Duration::from_millis(ms)), t0 + Duration::from_secs(7 * i))
        };
        // fast polls never alarm; other YouTube pages do not count as polls
        for i in 0..10 {
            assert_eq!(poll(&mut r, i, 500), None);
        }
        let mut r = Reports::default();
        assert_eq!(r.record("https://www.youtube.com/", Ok(Duration::from_secs(5)), t0), None);
        for i in 0..7 {
            assert_eq!(poll(&mut r, i, 3500), None);
        }
        // the 8th sample spans 49 s: the median of 3.5 s raises a "slow" alarm
        assert!(poll(&mut r, 7, 3500).is_some_and(|a| a.slow));
        // the windows started afresh, and "slow" waits 10 minutes
        for i in 8..30 {
            assert_eq!(poll(&mut r, i, 3500), None, "{i}");
        }
        // a dead signal is allowed again after 2 minutes
        let err = NetError::Timeout { received: false };
        assert!(r.record(CHAT, Err((&err, Duration::ZERO)), t0 + Duration::from_secs(7 * 30)).is_some());
    }
}
