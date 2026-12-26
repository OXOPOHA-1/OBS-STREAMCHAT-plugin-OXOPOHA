//! The Twitch account: device-code sign-in, keeping the token alive, what the account may do in
//! each connected channel, and writing and moderating through the Helix API.
//!
//! # Life of a sign-in
//!
//! `out` → [`Accounts::twitch_login`](crate::Accounts::twitch_login) asks Twitch for a device code and shows it (`pending`); a
//! background task polls until the person approves it on twitch.tv/activate, refuses, or the code
//! runs out. Approval leads to `in`: the token is validated, saved and a keeper task starts.
//!
//! The keeper validates the token when it starts and every hour after (Twitch requires apps to
//! notice revoked tokens that way) and refreshes it a few minutes before it expires. While that
//! fails it waits longer and longer between attempts. A Helix call that meets `401` refreshes too,
//! then retries once.
//!
//! Refresh tokens are single-use, which makes a refresh delicate; the `refresh` module holds the
//! rules. When Twitch rejects the refresh token for good the account becomes `expired`: the names
//! stay visible and the person is asked to sign in again.

mod commands;
mod errors;
mod oauth;
mod refresh;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use streamchat_core::clock::Clock;
use streamchat_core::net::{Http, Method, Request, Response};
use streamchat_core::t;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use self::errors::{Attempt, CallError, Subject, describe, dropped};
use self::oauth::{DeviceCode, OAuthError, Poll, TokenSet};
use self::refresh::Refresher;
use crate::form;
use crate::token_file::{Saved, SavedTwitch, TokenFile};
use crate::{ModAction, Moderation};

/// Every permission the app asks Twitch for, in one place.
pub const SCOPES: &[&str] = &[
    "user:write:chat",
    "moderator:manage:chat_messages",
    "moderator:manage:banned_users",
    "user:read:moderated_channels",
    "moderator:manage:chat_settings",
    "moderator:manage:announcements",
    "moderator:manage:shoutouts",
    "channel:manage:raids",
];

/// Twitch's limit for one chat message, in characters.
pub const MAX_MESSAGE_CHARS: usize = 500;
/// The longest timeout Twitch accepts: two weeks.
pub const MAX_TIMEOUT_SECONDS: u32 = 1_209_600;
const MAX_REASON_CHARS: usize = 500;

const HELIX: &str = "https://api.twitch.tv/helix";
const HELIX_TIMEOUT: Duration = Duration::from_secs(15);
/// The longest an action in chat may take, however many calls it needs. The pages give up on any
/// request after 15 seconds; the answer must reach them before that to be of use.
const ACTION_DEADLINE: Duration = Duration::from_secs(12);
/// Refresh this long before the access token expires.
const REFRESH_AHEAD: Duration = Duration::from_secs(5 * 60);
const VALIDATE_EVERY: Duration = Duration::from_secs(60 * 60);
/// The keeper asks Twitch at most this often; after failures the pause doubles up to
/// [`KEEPER_RETRY_MAX`].
const KEEPER_RETRY: Duration = Duration::from_secs(60);
const KEEPER_RETRY_MAX: Duration = Duration::from_secs(10 * 60);
/// How long [`TwitchAccount::stop`] waits for a refresh that is already on its way.
const STOP_WAIT: Duration = Duration::from_secs(2);
/// Tokens that could not be saved are saved again after this pause, then after longer and longer
/// ones.
const SAVE_RETRY: Duration = Duration::from_millis(200);
const SAVE_RETRY_MAX: Duration = Duration::from_secs(60);
/// Attempts to save them at exit, [`SAVE_RETRY`] apart.
const SAVE_AT_EXIT: u32 = 4;
/// How much longer to wait between polls each time Twitch says `slow_down`.
const SLOW_DOWN_STEP: Duration = Duration::from_secs(5);
/// At most this many pages of 100 moderated channels are read.
const MAX_MODERATED_PAGES: usize = 20;

/// A signed-in account. Deliberately not `Debug`: it holds tokens.
#[derive(Clone)]
struct Session {
    access: String,
    refresh: String,
    /// When `access` expires (tokio time, so tests can pause it).
    expires: Instant,
    login: String,
    name: String,
    user_id: String,
}

/// The device code being shown to the person.
#[derive(Clone)]
struct Pending {
    user_code: String,
    verify_url: String,
    expires_at_ms: u64,
}

#[derive(Default)]
struct State {
    session: Option<Session>,
    /// After a rejected refresh: login and name of who was signed in, for "sign in again".
    expired: Option<(String, String)>,
    pending: Option<Pending>,
    /// Bumped by every sign-in attempt; a poll task that is no longer current changes nothing.
    attempt: u64,
    /// Bumped whenever the session is replaced or dropped; work started for an older session
    /// is discarded.
    generation: u64,
    /// Connected channels (logins), in the order given.
    channels: Vec<String>,
    /// Channels this account moderates, once the list has been read.
    moderated: Option<HashSet<String>>,
    /// Broadcaster ids by login.
    ids: HashMap<String, String>,
}

/// The tokens of the session are not in the file, because writing it failed.
struct Unsaved {
    /// The refresh token the file held instead (`Some(None)`: no sign-in in it; `None`: it could
    /// not be read either). Anything else found there later was written by another running copy.
    before: Option<Option<String>>,
}

#[derive(Default)]
struct Tasks {
    login: Option<JoinHandle<()>>,
    keeper: Option<JoinHandle<()>>,
    capabilities: Option<JoinHandle<()>>,
    saver: Option<JoinHandle<()>>,
}

impl Tasks {
    fn abort_all(&mut self) {
        let all = [self.login.take(), self.keeper.take(), self.capabilities.take(), self.saver.take()];
        for task in all.into_iter().flatten() {
            task.abort();
        }
    }
}

/// Called with the Twitch part of the public state whenever it changes.
pub(crate) type OnChange = Arc<dyn Fn(Value) + Send + Sync>;

pub(crate) struct TwitchAccount {
    client_id: Option<String>,
    http: Arc<dyn Http>,
    rt: Handle,
    clock: Arc<dyn Clock>,
    file: TokenFile,
    on_change: OnChange,
    state: Mutex<State>,
    /// Locked only while `state` is.
    unsaved: Mutex<Option<Unsaved>>,
    tasks: Mutex<Tasks>,
    refresher: Refresher,
}

impl TwitchAccount {
    /// Restores a saved account (and starts keeping it alive) when there is one.
    pub fn new(
        client_id: Option<String>,
        http: Arc<dyn Http>,
        rt: Handle,
        clock: Arc<dyn Clock>,
        dir: &Path,
        on_change: OnChange,
    ) -> Arc<TwitchAccount> {
        let client_id = client_id.map(|id| id.trim().to_string()).filter(|id| !id.is_empty());
        let account = Arc::new(TwitchAccount {
            client_id,
            http,
            rt,
            clock,
            file: TokenFile::new(dir),
            on_change,
            state: Mutex::new(State::default()),
            unsaved: Mutex::new(None),
            tasks: Mutex::new(Tasks::default()),
            refresher: Refresher::default(),
        });
        if account.client_id.is_some() {
            account.restore();
        }
        account
    }

    fn restore(self: &Arc<Self>) {
        let Some(saved) = self.file.load().twitch else { return };
        let mut st = self.state.lock();
        if saved.expired || saved.refresh.is_empty() {
            st.expired = Some((saved.login, saved.name));
            return;
        }
        st.session = Some(Session {
            access: saved.access,
            refresh: saved.refresh,
            expires: self.instant(saved.expires_at_ms),
            login: saved.login,
            name: saved.name,
            user_id: saved.user_id,
        });
        st.generation += 1;
        let generation = st.generation;
        drop(st);
        self.start_keeper(generation);
        self.reload_capabilities();
    }

    /// Ends every background task. A token refresh already on its way gets a moment to finish,
    /// because losing its answer would mean signing in again.
    pub fn stop(&self) {
        self.tasks.lock().abort_all();
        // On a thread of the runtime a blocking wait could hold up the very task it waits for.
        let wait = if Handle::try_current().is_ok() { Duration::ZERO } else { STOP_WAIT };
        self.refresher.close(wait);
        for attempt in 1..=SAVE_AT_EXIT {
            if self.save_unsaved() || wait.is_zero() || attempt == SAVE_AT_EXIT {
                break;
            }
            std::thread::sleep(SAVE_RETRY);
        }
    }

    // ---- public state ----

    pub fn snapshot(&self) -> Value {
        let st = self.state.lock();
        let signed_in = st.session.is_some();
        let state = if st.pending.is_some() {
            "pending"
        } else if signed_in {
            "in"
        } else if st.expired.is_some() {
            "expired"
        } else {
            "out"
        };
        let mut out = json!({ "available": self.client_id.is_some(), "state": state });
        if let Some(s) = &st.session {
            out["login"] = json!(s.login);
            out["name"] = json!(s.name);
            out["userId"] = json!(s.user_id);
        } else if let Some((login, name)) = &st.expired {
            out["login"] = json!(login);
            out["name"] = json!(name);
        }
        if let Some(p) = &st.pending {
            out["pending"] = pending_json(p);
        }
        let own = st.session.as_ref().map(|s| s.login.as_str());
        let channels: BTreeMap<&str, Value> = st
            .channels
            .iter()
            .map(|c| {
                let moderated = st.moderated.as_ref().is_some_and(|m| m.contains(c));
                let moderate = signed_in && (own == Some(c.as_str()) || moderated);
                (c.as_str(), json!({ "send": signed_in, "moderate": moderate }))
            })
            .collect();
        out["channels"] = json!(channels);
        out
    }

    fn changed(&self) {
        (self.on_change)(self.snapshot());
    }

    fn client_id(&self) -> Result<&str, String> {
        self.client_id.as_deref().ok_or_else(|| t!("Accounts.Error.NoAppId"))
    }

    // ---- sign-in and sign-out ----

    /// Starts a device-code sign-in (replacing one in progress) and returns what to show.
    pub async fn login(self: &Arc<Self>) -> Result<Value, String> {
        let client_id = self.client_id()?.to_string();
        if let Some(task) = self.tasks.lock().login.take() {
            task.abort();
        }
        let attempt = {
            let mut st = self.state.lock();
            st.attempt += 1;
            st.pending = None;
            st.attempt
        };
        let device = match oauth::start_device(&*self.http, &client_id, &SCOPES.join(" ")).await {
            Ok(device) => device,
            Err(e) => {
                log::warn!(target: "accounts", "Twitch device sign-in could not start: {e:?}");
                self.changed();
                return Err(match e {
                    OAuthError::Net(_) => t!("Accounts.Error.Network"),
                    _ => t!("Accounts.Error.SignInFailed"),
                });
            }
        };
        let pending = Pending {
            user_code: device.user_code.clone(),
            verify_url: device.verification_uri.clone(),
            expires_at_ms: self.clock.now_ms().saturating_add(device.expires_in.saturating_mul(1000)),
        };
        {
            let mut st = self.state.lock();
            if st.attempt != attempt {
                // A newer sign-in (or a sign-out) happened while this one waited for Twitch.
                return Err(t!("Accounts.Error.SignInReplaced"));
            }
            st.pending = Some(pending.clone());
        }
        let task = self.rt.spawn(Arc::clone(self).poll_device(client_id, device, attempt));
        if let Some(old) = self.tasks.lock().login.replace(task) {
            old.abort();
        }
        self.changed();
        Ok(pending_json(&pending))
    }

    async fn poll_device(self: Arc<Self>, client_id: String, device: DeviceCode, attempt: u64) {
        let deadline = Instant::now() + Duration::from_secs(device.expires_in);
        let mut interval = Duration::from_secs(device.interval.max(1));
        let scopes = SCOPES.join(" ");
        loop {
            tokio::time::sleep(interval).await;
            if Instant::now() >= deadline {
                log::info!(target: "accounts", "Twitch sign-in code expired");
                break;
            }
            match oauth::poll_device(&*self.http, &client_id, &scopes, &device.device_code).await {
                Ok(Poll::Granted(tokens)) => {
                    self.finish_sign_in(&client_id, tokens, attempt).await;
                    return;
                }
                Ok(Poll::Pending) => {}
                Ok(Poll::SlowDown) => interval += SLOW_DOWN_STEP,
                Ok(Poll::Ended(reason)) => {
                    log::info!(target: "accounts", "Twitch sign-in ended: {reason}");
                    break;
                }
                Err(e) => log::debug!(target: "accounts", "Twitch sign-in poll failed: {e}"),
            }
        }
        self.end_attempt(attempt);
    }

    fn end_attempt(&self, attempt: u64) {
        {
            let mut st = self.state.lock();
            if st.attempt != attempt {
                return;
            }
            st.pending = None;
        }
        self.changed();
    }

    async fn finish_sign_in(self: &Arc<Self>, client_id: &str, tokens: TokenSet, attempt: u64) {
        let who = match oauth::validate(&*self.http, &tokens.access_token).await {
            Ok(who) => who,
            Err(e) => {
                log::warn!(target: "accounts", "new Twitch token did not validate: {e:?}");
                self.end_attempt(attempt);
                return;
            }
        };
        let name = self.display_name(client_id, &tokens.access_token, &who.user_id).await;
        let session = Session {
            access: tokens.access_token,
            refresh: tokens.refresh_token,
            expires: Instant::now() + Duration::from_secs(tokens.expires_in),
            login: who.login.to_ascii_lowercase(),
            name: name.unwrap_or_else(|| who.login.clone()),
            user_id: who.user_id,
        };
        let generation = {
            let mut st = self.state.lock();
            if st.attempt != attempt {
                return;
            }
            self.persist(&session);
            st.pending = None;
            st.expired = None;
            st.moderated = None;
            st.session = Some(session);
            st.generation += 1;
            st.generation
        };
        log::info!(target: "accounts", "signed in to Twitch");
        self.start_keeper(generation);
        self.reload_capabilities();
        self.changed();
    }

    /// The account's display name (it may differ from the login in case or script).
    async fn display_name(&self, client_id: &str, access: &str, user_id: &str) -> Option<String> {
        let url = form::with_query(&format!("{HELIX}/users"), &[("id", user_id)]);
        let req = Request::get(url)
            .header("Authorization", format!("Bearer {access}"))
            .header("Client-Id", client_id)
            .timeout(HELIX_TIMEOUT);
        let resp = self.http.send(req).await.ok()?;
        let users: DataList<HelixUser> = resp.json().ok()?;
        users.data.into_iter().next().map(|u| u.display_name).filter(|n| !n.is_empty())
    }

    /// Signs out: forgets the account at once, then revokes its token as a courtesy to Twitch.
    pub async fn logout(&self) -> Result<(), String> {
        let client_id = self.client_id()?.to_string();
        self.tasks.lock().abort_all();
        let session = {
            let mut st = self.state.lock();
            st.attempt += 1;
            st.generation += 1;
            st.pending = None;
            st.expired = None;
            st.moderated = None;
            *self.unsaved.lock() = None;
            st.session.take()
        };
        self.file.remove();
        self.changed();
        if let Some(session) = session
            && let Err(e) = oauth::revoke(&*self.http, &client_id, &session.access).await
        {
            log::info!(target: "accounts", "Twitch token not revoked: {e:?}");
        }
        log::info!(target: "accounts", "signed out of Twitch");
        Ok(())
    }

    /// Saves `session`, if need be by trying again in the background. Called with the state lock
    /// held, so a sign-out cannot interleave.
    fn persist(self: &Arc<Self>, session: &Session) {
        let before = self.file.try_load().ok().map(|saved| saved.twitch.map(|t| t.refresh));
        let saved = self.write_session(session);
        let mut unsaved = self.unsaved.lock();
        if saved {
            *unsaved = None;
        } else if unsaved.is_none() {
            // Otherwise the file still holds what it held when the first attempt failed.
            *unsaved = Some(Unsaved { before });
            let me = Arc::clone(self);
            let task = self.rt.spawn(async move {
                let mut pause = SAVE_RETRY;
                loop {
                    tokio::time::sleep(pause).await;
                    if me.save_unsaved() {
                        return;
                    }
                    pause = (pause * 2).min(SAVE_RETRY_MAX);
                }
            });
            if let Some(old) = self.tasks.lock().saver.replace(task) {
                old.abort();
            }
        }
    }

    fn write_session(&self, session: &Session) -> bool {
        self.write(SavedTwitch {
            login: session.login.clone(),
            name: session.name.clone(),
            user_id: session.user_id.clone(),
            access: session.access.clone(),
            refresh: session.refresh.clone(),
            expires_at_ms: self.wall_ms(session.expires),
            expired: false,
        })
    }

    /// Writes tokens that could not be saved before. `true` when nothing is left to save.
    fn save_unsaved(&self) -> bool {
        let st = self.state.lock();
        let mut slot = self.unsaved.lock();
        let (Some(unsaved), Some(session)) = (&*slot, &st.session) else {
            *slot = None;
            return true;
        };
        let Ok(file) = self.file.try_load() else { return false };
        // Another running copy may have signed in or out meanwhile: that is newer.
        let foreign = match (&file.twitch, &unsaved.before) {
            (None, before) => matches!(before, Some(Some(_))),
            (Some(saved), _) if saved.expired => false,
            (Some(saved), Some(before)) => before.as_ref() != Some(&saved.refresh),
            (Some(saved), None) => {
                saved.user_id == session.user_id && saved.expires_at_ms > self.wall_ms(session.expires)
            }
        };
        if !foreign && !self.write_session(session) {
            return false;
        }
        log::info!(target: "accounts", "{}", if foreign {
            "another running copy saved its Twitch sign-in; it stays"
        } else {
            "the Twitch sign-in is saved now"
        });
        *slot = None;
        true
    }

    /// `at` on the wall clock, in Unix milliseconds.
    fn wall_ms(&self, at: Instant) -> u64 {
        let (now, now_ms) = (Instant::now(), self.clock.now_ms());
        let ms = |d: Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
        match at.checked_duration_since(now) {
            Some(left) => now_ms.saturating_add(ms(left)),
            None => now_ms.saturating_sub(ms(now - at)),
        }
    }

    /// The moment `at_ms` (Unix milliseconds); now, if it has passed.
    fn instant(&self, at_ms: u64) -> Instant {
        Instant::now() + Duration::from_millis(at_ms.saturating_sub(self.clock.now_ms()))
    }

    fn write(&self, twitch: SavedTwitch) -> bool {
        let mut saved: Saved = self.file.load();
        saved.twitch = Some(twitch);
        let result = self.file.save(&saved);
        if let Err(e) = &result {
            log::warn!(target: "accounts", "cannot save {}: {e}", self.file.path().display());
        }
        result.is_ok()
    }

    // ---- keeping the token alive ----

    fn start_keeper(self: &Arc<Self>, generation: u64) {
        let task = self.rt.spawn(Arc::clone(self).keep_alive(generation));
        if let Some(old) = self.tasks.lock().keeper.replace(task) {
            old.abort();
        }
    }

    async fn keep_alive(self: Arc<Self>, generation: u64) {
        let mut next_validation = Instant::now();
        // A failed refresh stays due; without this it would be repeated at once, forever.
        let mut not_before = next_validation;
        let mut pause = KEEPER_RETRY;
        loop {
            let expires = {
                let st = self.state.lock();
                match &st.session {
                    Some(s) if st.generation == generation => s.expires,
                    _ => return,
                }
            };
            let refresh_at = expires.checked_sub(REFRESH_AHEAD).unwrap_or(expires);
            tokio::time::sleep_until(next_validation.min(refresh_at).max(not_before)).await;
            let outcome =
                if Instant::now() >= refresh_at { self.refresh(None).await.map(drop) } else { self.validate().await };
            match outcome {
                Ok(()) => {
                    pause = KEEPER_RETRY;
                    not_before = Instant::now() + pause;
                    next_validation = Instant::now() + VALIDATE_EVERY;
                    // Moderator lists change, and reading them fails while the token cannot be
                    // refreshed: this is a good moment to read them again.
                    self.reload_capabilities();
                }
                Err(CallError::SignedOut | CallError::Expired) => return,
                Err(e) => {
                    log::debug!(target: "accounts", "Twitch token check failed, next try in {} s: {e:?}", pause.as_secs());
                    not_before = Instant::now() + pause;
                    pause = (pause * 2).min(KEEPER_RETRY_MAX);
                }
            }
        }
    }

    /// The hourly check: still valid, or refreshed if Twitch no longer accepts it.
    async fn validate(self: &Arc<Self>) -> Result<(), CallError> {
        let access = match &self.state.lock().session {
            Some(s) => s.access.clone(),
            None => return Err(CallError::SignedOut),
        };
        match oauth::validate(&*self.http, &access).await {
            Ok(who) => {
                // Twitch knows best how long the token still lives.
                let reported = who.expires_in.map(|secs| Instant::now() + Duration::from_secs(secs));
                if let (Some(s), Some(reported)) = (self.state.lock().session.as_mut(), reported)
                    && s.access == access
                    && reported < s.expires
                {
                    s.expires = reported;
                }
                Ok(())
            }
            Err(OAuthError::Rejected(_)) => self.refresh(Some(&access)).await.map(drop),
            Err(OAuthError::Net(e)) => Err(CallError::Net(e)),
            Err(OAuthError::Unexpected(message)) => Err(CallError::Api { status: 0, message, retry_at: None }),
        }
    }

    /// An access token that is not about to expire.
    async fn access_token(self: &Arc<Self>) -> Result<String, CallError> {
        let fresh = {
            let st = self.state.lock();
            match &st.session {
                Some(s) if s.expires > Instant::now() + REFRESH_AHEAD => Some(s.access.clone()),
                Some(_) => None,
                None if st.expired.is_some() => return Err(CallError::Expired),
                None => return Err(CallError::SignedOut),
            }
        };
        match fresh {
            Some(access) => Ok(access),
            None => self.refresh(None).await,
        }
    }

    // ---- Helix ----

    /// Sends a Helix request built by `build`, refreshing and retrying once on `401`.
    /// Any other status is returned as is.
    async fn helix(self: &Arc<Self>, build: impl Fn() -> Request) -> Result<Response, CallError> {
        let client_id = self.client_id.as_deref().ok_or(CallError::SignedOut)?;
        let send = |access: &str| {
            let req = build()
                .header("Authorization", format!("Bearer {access}"))
                .header("Client-Id", client_id)
                .timeout(HELIX_TIMEOUT);
            self.http.send(req)
        };
        let access = self.access_token().await?;
        let resp = send(&access).await?;
        // A new token would not allow more than this one.
        if resp.status != 401 || errors::lacks_scope(&oauth::error_message(&resp)) {
            return Ok(resp);
        }
        let access = self.refresh(Some(&access)).await?;
        Ok(send(&access).await?)
    }

    /// The signed-in user's id.
    fn me(&self) -> Result<String, CallError> {
        let st = self.state.lock();
        match &st.session {
            Some(s) => Ok(s.user_id.clone()),
            None if st.expired.is_some() => Err(CallError::Expired),
            None => Err(CallError::SignedOut),
        }
    }

    /// Looks up user ids by login, 100 per request. Unknown logins are simply missing.
    async fn user_ids(self: &Arc<Self>, logins: &[String]) -> Result<HashMap<String, String>, CallError> {
        let mut out = HashMap::new();
        for chunk in logins.chunks(100) {
            let pairs: Vec<(&str, &str)> = chunk.iter().map(|l| ("login", l.as_str())).collect();
            let url = form::with_query(&format!("{HELIX}/users"), &pairs);
            let users: DataList<HelixUser> = parse(self.helix(|| Request::get(url.clone())).await?)?;
            out.extend(users.data.into_iter().map(|u| (u.login.to_ascii_lowercase(), u.id)));
        }
        Ok(out)
    }

    async fn broadcaster_id(self: &Arc<Self>, login: &str) -> Result<String, String> {
        if let Some(id) = self.state.lock().ids.get(login) {
            return Ok(id.clone());
        }
        let found = self.user_ids(&[login.to_string()]).await.map_err(|e| self.say(&e, Attempt::Lookup, login, ""))?;
        let id = found.get(login).cloned().ok_or_else(|| t!("Accounts.Error.ChannelNotFound", channel = login))?;
        self.state.lock().ids.insert(login.to_string(), id.clone());
        Ok(id)
    }

    fn say(&self, err: &CallError, attempt: Attempt, channel: &str, user: &str) -> String {
        describe(err, attempt, &Subject { channel, user }, self.clock.now_ms() / 1000)
    }

    // ---- capabilities ----

    /// Replaces the list of connected channels and recomputes what the account may do there.
    pub fn set_channels(self: &Arc<Self>, logins: Vec<String>) {
        let mut channels: Vec<String> = Vec::new();
        for login in logins.iter().filter_map(|l| normalize_login(l)) {
            if !channels.contains(&login) {
                channels.push(login);
            }
        }
        {
            let mut st = self.state.lock();
            if st.channels == channels {
                return;
            }
            st.channels = channels;
        }
        self.changed();
        self.reload_capabilities();
    }

    /// Re-reads the moderated channels and resolves broadcaster ids, in the background.
    fn reload_capabilities(self: &Arc<Self>) {
        if self.state.lock().session.is_none() {
            return;
        }
        let task = self.rt.spawn(Arc::clone(self).load_capabilities());
        if let Some(old) = self.tasks.lock().capabilities.replace(task) {
            old.abort();
        }
    }

    async fn load_capabilities(self: Arc<Self>) {
        let Ok(user_id) = self.me() else { return };
        let generation = self.state.lock().generation;
        match self.moderated_channels(&user_id).await {
            Ok(list) => {
                let mut st = self.state.lock();
                if st.generation != generation {
                    return;
                }
                let logins = list.iter().map(|c| c.broadcaster_login.to_ascii_lowercase());
                st.moderated = Some(logins.collect());
                st.ids.extend(list.into_iter().map(|c| (c.broadcaster_login.to_ascii_lowercase(), c.broadcaster_id)));
            }
            Err(e) => log::warn!(target: "accounts", "cannot read the channels this Twitch account moderates: {e:?}"),
        }
        let missing: Vec<String> = {
            let st = self.state.lock();
            st.channels.iter().filter(|c| !st.ids.contains_key(*c)).cloned().collect()
        };
        if !missing.is_empty() {
            match self.user_ids(&missing).await {
                Ok(found) => self.state.lock().ids.extend(found),
                Err(e) => log::warn!(target: "accounts", "cannot look up Twitch channel ids: {e:?}"),
            }
        }
        self.changed();
    }

    async fn moderated_channels(self: &Arc<Self>, user_id: &str) -> Result<Vec<ModeratedChannel>, CallError> {
        let mut out = Vec::new();
        let mut after: Option<String> = None;
        for _ in 0..MAX_MODERATED_PAGES {
            let mut pairs = vec![("user_id", user_id), ("first", "100")];
            if let Some(cursor) = &after {
                pairs.push(("after", cursor));
            }
            let url = form::with_query(&format!("{HELIX}/moderation/channels"), &pairs);
            let page: DataList<ModeratedChannel> = parse(self.helix(|| Request::get(url.clone())).await?)?;
            out.extend(page.data);
            after = page.pagination.and_then(|p| p.cursor).filter(|c| !c.is_empty());
            if after.is_none() {
                break;
            }
        }
        Ok(out)
    }

    /// `Some(false)` when the moderated list is known and this channel is neither on it nor
    /// the account's own; `None` when the list could not be read (Twitch will decide).
    fn may_moderate(&self, channel: &str) -> Option<bool> {
        let st = self.state.lock();
        if st.session.as_ref().is_some_and(|s| s.login == channel) {
            return Some(true);
        }
        st.moderated.as_ref().map(|m| m.contains(channel))
    }

    // ---- acting in chat ----

    pub async fn send(self: &Arc<Self>, channel: &str, text: &str, reply_to: Option<&str>) -> Result<(), String> {
        in_time(self.send_now(channel, text, reply_to)).await
    }

    pub async fn moderate(self: &Arc<Self>, m: &Moderation) -> Result<(), String> {
        in_time(self.moderate_now(m)).await
    }

    async fn send_now(self: &Arc<Self>, channel: &str, text: &str, reply_to: Option<&str>) -> Result<(), String> {
        self.client_id()?;
        let channel =
            normalize_login(channel).ok_or_else(|| t!("Accounts.Error.ChannelNotFound", channel = channel))?;
        let text = text.trim();
        if text.is_empty() {
            return Err(t!("Accounts.Error.EmptyText"));
        }
        if text.chars().count() > MAX_MESSAGE_CHARS {
            return Err(t!("Accounts.Error.TooLong", max = MAX_MESSAGE_CHARS));
        }
        if let Some(command) = commands::read(text) {
            return self.command(&channel, command?).await;
        }
        let reply_to = reply_to.map(message_id).transpose()?;
        let say = |e: &CallError| self.say(e, Attempt::Send, &channel, "");
        let me = self.me().map_err(|e| say(&e))?;
        let broadcaster = self.broadcaster_id(&channel).await?;
        let mut body = json!({ "broadcaster_id": broadcaster, "sender_id": me, "message": text });
        if let Some(parent) = reply_to {
            body["reply_parent_message_id"] = json!(parent);
        }
        let url = format!("{HELIX}/chat/messages");
        let resp = self.helix(|| Request::post_json(url.clone(), &body)).await.map_err(|e| say(&e))?;
        let sent: DataList<SentMessage> = parse(resp).map_err(|e| say(&e))?;
        match sent.data.into_iter().next() {
            Some(SentMessage { is_sent: false, drop_reason }) => {
                let reason = drop_reason.unwrap_or_default();
                Err(dropped(&reason.code, &reason.message))
            }
            _ => Ok(()),
        }
    }

    async fn moderate_now(self: &Arc<Self>, m: &Moderation) -> Result<(), String> {
        self.client_id()?;
        let channel =
            normalize_login(&m.channel).ok_or_else(|| t!("Accounts.Error.ChannelNotFound", channel = m.channel))?;
        let shown_user = m.user_name.as_deref().or(m.user_id.as_deref()).unwrap_or_default();
        let attempt = match m.action {
            ModAction::Delete => Attempt::Delete,
            ModAction::Timeout | ModAction::Ban => Attempt::Ban,
            ModAction::Unban => Attempt::Unban,
        };
        let say = |e: &CallError| self.say(e, attempt, &channel, shown_user);
        let timeout = match m.action {
            ModAction::Timeout => match m.seconds {
                Some(s @ 1..=MAX_TIMEOUT_SECONDS) => Some(s),
                _ => return Err(t!("Accounts.Error.BadDuration")),
            },
            _ => None,
        };
        let message = match m.action {
            ModAction::Delete => {
                Some(message_id(m.message_id.as_deref().ok_or_else(|| t!("Accounts.Error.NoMessage"))?)?)
            }
            _ => None,
        };
        let me = self.me().map_err(|e| say(&e))?;
        if self.may_moderate(&channel) == Some(false) {
            return Err(t!("Accounts.Error.NoModRight", channel = channel));
        }
        let broadcaster = self.broadcaster_id(&channel).await?;
        let who = [("broadcaster_id", broadcaster.as_str()), ("moderator_id", me.as_str())];
        let resp = match (m.action, message) {
            (ModAction::Delete, Some(message)) => {
                let pairs = [who[0], who[1], ("message_id", message)];
                let url = form::with_query(&format!("{HELIX}/moderation/chat"), &pairs);
                self.helix(|| Request::get(url.clone()).method(Method::Delete)).await
            }
            (ModAction::Unban, _) => {
                let user = self.target_user(m, &channel).await?;
                let pairs = [who[0], who[1], ("user_id", user.as_str())];
                let url = form::with_query(&format!("{HELIX}/moderation/bans"), &pairs);
                self.helix(|| Request::get(url.clone()).method(Method::Delete)).await
            }
            _ => {
                let user = self.target_user(m, &channel).await?;
                let mut data = json!({ "user_id": user });
                if let Some(seconds) = timeout {
                    data["duration"] = json!(seconds);
                }
                if let Some(reason) = m.reason.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
                    data["reason"] = json!(reason.chars().take(MAX_REASON_CHARS).collect::<String>());
                }
                let body = json!({ "data": data });
                let url = form::with_query(&format!("{HELIX}/moderation/bans"), &who);
                self.helix(|| Request::post_json(url.clone(), &body)).await
            }
        }
        .map_err(|e| say(&e))?;
        if resp.ok() { Ok(()) } else { Err(say(&CallError::from_response(&resp))) }
    }

    /// The Twitch user id a ban or unban is about: given directly, or looked up by name.
    async fn target_user(self: &Arc<Self>, m: &Moderation, channel: &str) -> Result<String, String> {
        let given = m.user_id.as_deref().map(|id| id.trim()).map(|id| id.strip_prefix("tw:").unwrap_or(id));
        if let Some(id) = given.filter(|id| !id.is_empty()) {
            return if id.bytes().all(|b| b.is_ascii_digit()) {
                Ok(id.to_string())
            } else {
                Err(t!("Accounts.Error.NoUser"))
            };
        }
        let name = m.user_name.as_deref().unwrap_or_default();
        let login = normalize_login(name).ok_or_else(|| t!("Accounts.Error.NoUser"))?;
        let found = self
            .user_ids(std::slice::from_ref(&login))
            .await
            .map_err(|e| self.say(&e, Attempt::Lookup, channel, name))?;
        found.get(&login).cloned().ok_or_else(|| t!("Accounts.Error.UserNotFound", user = name))
    }
}

/// Gives `action` until [`ACTION_DEADLINE`]. Whether Twitch carried it out is unknown after that,
/// so the sentence asks to look before trying again.
async fn in_time(action: impl Future<Output = Result<(), String>>) -> Result<(), String> {
    tokio::time::timeout(ACTION_DEADLINE, action).await.unwrap_or_else(|_| {
        log::info!(target: "accounts", "Twitch did not answer an action in time");
        Err(t!("Accounts.Error.NoAnswer"))
    })
}

/// The JSON of a successful Helix answer; any other status becomes a [`CallError`].
fn parse<T: serde::de::DeserializeOwned>(resp: Response) -> Result<T, CallError> {
    if !resp.ok() {
        return Err(CallError::from_response(&resp));
    }
    serde_json::from_slice(&resp.body).map_err(|e| CallError::Api {
        status: resp.status,
        message: format!("bad JSON: {e}"),
        retry_at: None,
    })
}

fn pending_json(p: &Pending) -> Value {
    json!({ "userCode": p.user_code, "verifyUrl": p.verify_url, "expiresAt": p.expires_at_ms })
}

/// A channel or user login as typed or stored: trimmed, without `#` or `@`, lower case.
/// `None` when it cannot be a Twitch login.
pub(crate) fn normalize_login(raw: &str) -> Option<String> {
    let login = raw.trim().trim_start_matches(['#', '@']).to_ascii_lowercase();
    let valid = !login.is_empty() && login.len() <= 25 && login.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    valid.then_some(login)
}

/// A Twitch message id from our `tw:<uuid>` form (a bare id is accepted too).
pub(crate) fn message_id(id: &str) -> Result<&str, String> {
    let raw = id.trim();
    let raw = raw.strip_prefix("tw:").unwrap_or(raw);
    let valid = !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if valid { Ok(raw) } else { Err(t!("Accounts.Error.BadMessageId")) }
}

#[derive(Deserialize)]
struct DataList<T> {
    #[serde(default = "Vec::new")]
    data: Vec<T>,
    #[serde(default)]
    pagination: Option<Pagination>,
}

#[derive(Deserialize)]
struct Pagination {
    cursor: Option<String>,
}

#[derive(Deserialize)]
struct HelixUser {
    id: String,
    login: String,
    #[serde(default)]
    display_name: String,
}

#[derive(Deserialize)]
struct ModeratedChannel {
    broadcaster_id: String,
    broadcaster_login: String,
}

#[derive(Deserialize)]
struct SentMessage {
    #[serde(default = "sent_by_default")]
    is_sent: bool,
    #[serde(default)]
    drop_reason: Option<DropReason>,
}

fn sent_by_default() -> bool {
    true
}

#[derive(Default, Deserialize)]
struct DropReason {
    #[serde(default)]
    code: String,
    #[serde(default)]
    message: String,
}
