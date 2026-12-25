//! Renewing the access token.
//!
//! The refresh tokens of public clients are single-use, so a refresh is the one request whose
//! answer must not be lost: the moment Twitch accepts the old token, the only copy of the new one
//! is on its way back. Hence the rules here:
//!
//! - A refresh runs in a task of its own that nobody aborts. Callers only wait for it; one that is
//!   cancelled meanwhile (a page went away, the channel list changed) leaves the task running.
//! - One refresh at a time. A caller that waited for its turn takes the result of the refresh it
//!   waited for, good or bad, instead of sending another.
//! - The new tokens are written to disk before anything uses them. If that fails (an antivirus
//!   holds the file, say), it is tried again until it works, and once more at exit: the file still
//!   holds the spent token, and starting with that one would mean signing in again.
//! - Two copies of the program may share one token file. The file is therefore read before a
//!   refresh, and again after a refusal: a different token in it means that the other copy was
//!   faster, and its tokens are taken over. A sign-in in the file that is not the refused one is
//!   never overwritten by "expired".
//! - At exit a request already on its way gets a moment to finish ([`Refresher::close`]).

use std::sync::Arc;
use std::time::Duration;

use parking_lot::{Condvar, Mutex};
use tokio::time::Instant;

use super::errors::CallError;
use super::oauth::{self, OAuthError, TokenSet};
use super::{REFRESH_AHEAD, Session, TwitchAccount};
use crate::token_file::SavedTwitch;

/// Pauses before each look at the file after a refusal: the copy that won may still be waiting
/// for its answer.
const LOOK_AGAIN: [Duration; 3] = [Duration::ZERO, Duration::from_secs(1), Duration::from_secs(2)];

/// Who refreshes when, and whether a request is on its way.
#[derive(Default)]
pub(super) struct Refresher {
    /// Held for one whole refresh. Remembers when and why the last one failed.
    turn: tokio::sync::Mutex<Option<(Instant, CallError)>>,
    exchange: Mutex<Exchange>,
    finished: Condvar,
}

#[derive(Default)]
struct Exchange {
    /// A refresh token was sent and the answer is not saved yet.
    running: bool,
    /// The program is closing: no new requests.
    closed: bool,
}

/// Marks a request as running until dropped.
struct Running<'a>(&'a Refresher);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.exchange.lock().running = false;
        self.0.finished.notify_all();
    }
}

impl Refresher {
    fn begin(&self) -> Option<Running<'_>> {
        let mut exchange = self.exchange.lock();
        if exchange.closed {
            return None;
        }
        exchange.running = true;
        Some(Running(self))
    }

    /// Lets no new refresh start and blocks for up to `wait` while one is on its way.
    pub fn close(&self, wait: Duration) {
        let mut exchange = self.exchange.lock();
        exchange.closed = true;
        if self.finished.wait_while_for(&mut exchange, |e| e.running, wait).timed_out() && !wait.is_zero() {
            log::warn!(target: "accounts", "a Twitch token refresh did not finish before exit");
        }
    }
}

impl TwitchAccount {
    /// An access token that Twitch should accept, refreshed if need be.
    ///
    /// `rejected`: the access token Twitch just refused; if it has been replaced meanwhile, the
    /// replacement is returned without another refresh. `None`: refresh only if the token is due.
    pub(super) async fn refresh(self: &Arc<Self>, rejected: Option<&str>) -> Result<String, CallError> {
        let (account, rejected, asked) = (Arc::clone(self), rejected.map(str::to_string), Instant::now());
        let task = self.rt.spawn(async move { account.take_turn(rejected.as_deref(), asked).await });
        task.await.unwrap_or_else(|e| Err(unexpected(format!("token refresh ended: {e}"))))
    }

    async fn take_turn(self: &Arc<Self>, rejected: Option<&str>, asked: Instant) -> Result<String, CallError> {
        let mut last_failure = self.refresher.turn.lock().await;
        let generation = {
            let st = self.state.lock();
            match &st.session {
                Some(s) if usable(s, rejected) => return Ok(s.access.clone()),
                Some(_) => st.generation,
                None if st.expired.is_some() => return Err(CallError::Expired),
                None => return Err(CallError::SignedOut),
            }
        };
        if let Some((at, error)) = &*last_failure
            && *at > asked
        {
            return Err(error.clone());
        }
        let outcome = self.renew(rejected, generation).await;
        *last_failure = outcome.as_ref().err().map(|e| (Instant::now(), e.clone()));
        outcome
    }

    async fn renew(self: &Arc<Self>, rejected: Option<&str>, generation: u64) -> Result<String, CallError> {
        let client_id = self.client_id.as_deref().ok_or(CallError::SignedOut)?;
        let mut refused: Vec<String> = Vec::new();
        self.adopt_saved(generation, &refused);
        loop {
            let session = self.session_of(generation)?;
            if usable(&session, rejected) {
                return Ok(session.access);
            }
            let running = self.refresher.begin().ok_or_else(|| unexpected("shutting down".into()))?;
            let answer = oauth::refresh(&*self.http, client_id, &session.refresh).await;
            match answer {
                Ok(tokens) => {
                    if let Some(access) = self.store(&tokens, generation) {
                        return Ok(access);
                    }
                    drop(running);
                    // Signed out while the answer was on its way: do not leave a live token behind.
                    let _ = oauth::revoke(&*self.http, client_id, &tokens.access_token).await;
                    return Err(CallError::SignedOut);
                }
                Err(OAuthError::Rejected(reason)) => {
                    drop(running);
                    log::info!(target: "accounts", "Twitch refused the refresh token ({reason})");
                    refused.push(session.refresh);
                    if !self.wait_for_saved(generation, &refused).await {
                        self.session_of(generation)?;
                        log::info!(target: "accounts", "the Twitch sign-in expired");
                        self.expire(generation, &refused);
                        return Err(CallError::Expired);
                    }
                }
                Err(OAuthError::Net(e)) => return Err(CallError::Net(e)),
                Err(OAuthError::Unexpected(message)) => return Err(unexpected(message)),
            }
        }
    }

    /// The session of `generation`, unless it was replaced or dropped meanwhile.
    fn session_of(&self, generation: u64) -> Result<Session, CallError> {
        let st = self.state.lock();
        st.session.clone().filter(|_| st.generation == generation).ok_or(CallError::SignedOut)
    }

    /// Saves and installs new tokens; `None` when the session they belong to is gone.
    fn store(self: &Arc<Self>, tokens: &TokenSet, generation: u64) -> Option<String> {
        let mut st = self.state.lock();
        if st.generation != generation {
            return None;
        }
        let session = st.session.as_mut()?;
        session.access = tokens.access_token.clone();
        session.refresh = tokens.refresh_token.clone();
        session.expires = Instant::now() + Duration::from_secs(tokens.expires_in);
        // Still under the lock: nobody can use the new token before it is on disk.
        self.persist(session);
        log::info!(target: "accounts", "Twitch token refreshed");
        Some(session.access.clone())
    }

    async fn wait_for_saved(&self, generation: u64, refused: &[String]) -> bool {
        for pause in LOOK_AGAIN {
            tokio::time::sleep(pause).await;
            if self.adopt_saved(generation, refused) {
                return true;
            }
        }
        false
    }

    /// Takes over the tokens another running copy has saved for the same account, if any.
    fn adopt_saved(&self, generation: u64, refused: &[String]) -> bool {
        let Some(saved) = self.file.load().twitch else { return false };
        if saved.expired || saved.refresh.is_empty() || refused.contains(&saved.refresh) {
            return false;
        }
        let mut st = self.state.lock();
        if st.generation != generation {
            return false;
        }
        let Some(session) = st.session.as_mut() else { return false };
        if saved.user_id != session.user_id || saved.refresh == session.refresh {
            return false;
        }
        // Our own last save may have failed, and then the file holds the older, spent token. As
        // long as ours has not been refused, only a newer one is better.
        if refused.is_empty() && saved.expires_at_ms <= self.wall_ms(session.expires) {
            return false;
        }
        session.expires = self.instant(saved.expires_at_ms);
        session.access = saved.access;
        session.refresh = saved.refresh;
        log::info!(target: "accounts", "took over the Twitch token refreshed by another running copy");
        true
    }

    /// The refresh token is dead: keep only the names, saved, so "sign in again" survives a restart.
    fn expire(&self, generation: u64, refused: &[String]) {
        {
            let mut st = self.state.lock();
            if st.generation != generation {
                return;
            }
            let Some(session) = st.session.take() else { return };
            st.generation += 1;
            st.moderated = None;
            // The file may belong to another running copy by now: a newer sign-in, or none after
            // a sign-out there. Only the dead token itself is replaced.
            if self.file.load().twitch.is_some_and(|saved| refused.contains(&saved.refresh)) {
                self.write(SavedTwitch {
                    login: session.login.clone(),
                    name: session.name.clone(),
                    user_id: session.user_id.clone(),
                    expired: true,
                    ..SavedTwitch::default()
                });
            }
            st.expired = Some((session.login, session.name));
        }
        if let Some(task) = self.tasks.lock().capabilities.take() {
            task.abort();
        }
        self.changed();
    }
}

/// Whether `session` can serve a caller whose token `rejected` was refused (if any).
fn usable(session: &Session, rejected: Option<&str>) -> bool {
    rejected != Some(session.access.as_str()) && session.expires > Instant::now() + REFRESH_AHEAD
}

fn unexpected(message: String) -> CallError {
    CallError::Api { status: 0, message, retry_at: None }
}
