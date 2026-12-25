//! The chat engine's start, which runs on a thread of its own so OBS never waits for it.
//!
//! OBS goes on meanwhile: it adds the dock, loads the scene collection, shows its window, or is
//! closed again. [`Startup`] is the one place that knows how far the engine has come:
//!
//! ```text
//! (begin) Starting ──▸ Listening(port) ──▸ Running
//!             └──────────────┴──▸ Failed
//! ```
//!
//! `Listening` comes early: the address of the pages is known and connections to it are accepted
//! and kept waiting, so a page opened now simply loads a moment later. After `Running` or `Failed`
//! the starting thread still has something to do (it has the chat sources begin); [`settled`]
//! ends its work. [`close`] may come at any time: an engine that finishes starting after it is
//! handed back to be stopped, and [`wait_settled`] tells when nothing of the start is running.
//!
//! [`settled`]: Startup::settled
//! [`close`]: Startup::close
//! [`wait_settled`]: Startup::wait_settled

use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Not started yet, or starting: nothing is known.
    Starting,
    /// The port of the pages is known; the engine itself is not ready.
    Listening(u16),
    /// The engine runs and serves its pages on this port.
    Running(u16),
    /// The engine will not run in this session.
    Failed,
}

impl Stage {
    /// The port to open pages on; 0 when it is unknown or there will be none.
    pub fn port(self) -> u16 {
        match self {
            Stage::Listening(port) | Stage::Running(port) => port,
            Stage::Starting | Stage::Failed => 0,
        }
    }
}

struct Inner {
    stage: Stage,
    /// The starting thread is at work.
    busy: bool,
    closing: bool,
}

pub struct Startup<T> {
    inner: Mutex<Inner>,
    changed: Condvar,
    /// Set once, together with `Running`. Read without a lock: the graphics thread asks for it.
    engine: OnceLock<T>,
}

impl<T> Startup<T> {
    pub const fn new() -> Startup<T> {
        Startup {
            inner: Mutex::new(Inner { stage: Stage::Starting, busy: false, closing: false }),
            changed: Condvar::new(),
            engine: OnceLock::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn change(&self, f: impl FnOnce(&mut Inner)) {
        f(&mut self.lock());
        self.changed.notify_all();
    }

    /// Waits until `done` holds, at most for `limit`. Returns whether it holds.
    fn wait(&self, limit: Duration, done: impl Fn(&Inner) -> bool) -> bool {
        let guard = self.lock();
        let waited = self.changed.wait_timeout_while(guard, limit, |inner| !done(inner));
        let guard = waited.map_or_else(|poisoned| poisoned.into_inner().0, |(guard, _)| guard);
        done(&guard)
    }

    /// The starting thread is about to run.
    pub fn begin(&self) {
        self.change(|inner| inner.busy = true);
    }

    /// Pages may be opened on `port` from now on.
    pub fn listening(&self, port: u16) {
        self.change(|inner| {
            if inner.stage == Stage::Starting && port != 0 {
                inner.stage = Stage::Listening(port);
            }
        });
    }

    /// The engine is ready. Handed back when the program is closing already: the caller must stop
    /// it, because nobody else knows of it.
    pub fn running(&self, engine: T, port: u16) -> Result<(), T> {
        let mut inner = self.lock();
        if inner.closing {
            return Err(engine);
        }
        self.engine.set(engine)?;
        inner.stage = Stage::Running(port);
        drop(inner);
        self.changed.notify_all();
        Ok(())
    }

    /// The engine did not start. An engine that already runs is not affected.
    pub fn failed(&self) {
        self.change(|inner| {
            if !matches!(inner.stage, Stage::Running(_)) {
                inner.stage = Stage::Failed;
            }
        });
    }

    /// The starting thread is done. However it ended, the start is decided now.
    pub fn settled(&self) {
        self.failed();
        self.change(|inner| inner.busy = false);
    }

    /// The program is closing: the start must not hand out anything new.
    pub fn close(&self) {
        self.change(|inner| inner.closing = true);
    }

    pub fn closing(&self) -> bool {
        self.lock().closing
    }

    pub fn stage(&self) -> Stage {
        self.lock().stage
    }

    /// The engine, once it runs. Never waits.
    pub fn engine(&self) -> Option<&T> {
        self.engine.get()
    }

    /// Waits for the port, or for the news that there will be none; returns the stage reached.
    pub fn wait_port(&self, limit: Duration) -> Stage {
        self.wait(limit, |inner| inner.stage != Stage::Starting);
        self.stage()
    }

    /// Waits until the starting thread has ended (at once if there is none).
    pub fn wait_settled(&self, limit: Duration) -> bool {
        self.wait(limit, |inner| !inner.busy)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::thread;
    use std::time::Instant;

    use super::*;

    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn a_normal_start() {
        let s = Startup::new();
        assert_eq!((s.stage(), s.stage().port()), (Stage::Starting, 0));
        s.begin();
        s.listening(4242);
        assert_eq!((s.stage(), s.stage().port()), (Stage::Listening(4242), 4242));
        assert!(s.engine().is_none(), "a known port is not a running engine");
        assert_eq!(s.running("engine", 4242), Ok(()));
        assert_eq!((s.stage(), s.engine()), (Stage::Running(4242), Some(&"engine")));
        assert!(!s.wait_settled(Duration::ZERO), "the starting thread is still at work");
        s.settled();
        assert!(s.wait_settled(Duration::ZERO));
        // Ending the thread does not take back what it reached, and a late report changes nothing.
        s.failed();
        s.listening(1);
        assert_eq!(s.stage(), Stage::Running(4242));
    }

    #[test]
    fn a_start_that_fails() {
        let s: Startup<()> = Startup::new();
        s.begin();
        s.listening(4242);
        s.failed();
        // The port is gone with the engine.
        assert_eq!((s.stage(), s.stage().port()), (Stage::Failed, 0));
        // A thread that ends without a word (it panicked) counts as a failure too.
        let s: Startup<()> = Startup::new();
        s.begin();
        s.settled();
        assert_eq!(s.stage(), Stage::Failed);
        assert!(s.wait_settled(Duration::ZERO));
        // The thread could not even be started.
        let s: Startup<()> = Startup::new();
        s.failed();
        assert_eq!(s.wait_port(LONG), Stage::Failed);
        assert!(s.wait_settled(LONG));
    }

    #[test]
    fn closing_while_starting_hands_the_engine_back() {
        let s = Arc::new(Startup::new());
        s.begin();
        s.close();
        assert!(s.closing());
        let stopped = Arc::new(Mutex::new(false));
        let worker = thread::spawn({
            let (s, stopped) = (s.clone(), stopped.clone());
            move || {
                s.listening(4242);
                let engine = s.running("engine", 4242).unwrap_err();
                assert_eq!(engine, "engine");
                thread::sleep(Duration::from_millis(30));
                *stopped.lock().unwrap() = true;
                s.settled();
            }
        });
        // Whoever closes learns that the engine has really stopped, not just that it was started.
        assert!(s.wait_settled(LONG));
        assert!(*stopped.lock().unwrap());
        assert!(s.engine().is_none());
        worker.join().unwrap();
    }

    #[test]
    fn closing_before_the_start_needs_no_waiting() {
        let s: Startup<()> = Startup::new();
        s.close();
        assert!(s.wait_settled(LONG));
    }

    #[test]
    fn waiting_for_the_port() {
        let s: Arc<Startup<()>> = Arc::new(Startup::new());
        s.begin();
        let before = Instant::now();
        assert_eq!(s.wait_port(Duration::from_millis(20)), Stage::Starting);
        assert!(before.elapsed() < LONG, "a slow start is not waited for");
        let worker = thread::spawn({
            let s = s.clone();
            move || {
                thread::sleep(Duration::from_millis(20));
                s.listening(4242);
            }
        });
        assert_eq!(s.wait_port(LONG), Stage::Listening(4242));
        assert_eq!(s.wait_port(LONG), Stage::Listening(4242));
        worker.join().unwrap();
    }
}
