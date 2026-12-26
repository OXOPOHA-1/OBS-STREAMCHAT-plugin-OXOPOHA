//! Tests with a scripted HTTP client and paused tokio time. Nothing here touches the network.

mod fake;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Value, json};
use streamchat_core::Platform;
use streamchat_core::clock::ManualClock;
use streamchat_core::i18n::{self, Lang};
use streamchat_core::net::{Method, NetError};
use streamchat_core::t;
use tokio::time::Instant;

use self::fake::{FakeHttp, Reply, seq};
use crate::token_file::{Saved, SavedTwitch, TokenFile};
use crate::{Accounts, AccountsOptions, ModAction, Moderation};

const DEVICE: &str = "https://id.twitch.tv/oauth2/device";
const TOKEN: &str = "https://id.twitch.tv/oauth2/token";
const VALIDATE: &str = "https://id.twitch.tv/oauth2/validate";
const REVOKE: &str = "https://id.twitch.tv/oauth2/revoke";
const USERS: &str = "https://api.twitch.tv/helix/users";
const MODERATED: &str = "https://api.twitch.tv/helix/moderation/channels";
const CHAT: &str = "https://api.twitch.tv/helix/chat/messages";
const DELETE: &str = "https://api.twitch.tv/helix/moderation/chat";
const BANS: &str = "https://api.twitch.tv/helix/moderation/bans";

const NOW_MS: u64 = 1_800_000_000_000;
const UUID: &str = "885196de-cb67-427a-baa8-82f9b0fcd05f";

/// The i18n language is process-wide: every test that reads translated text holds this.
static LANG: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A fresh folder for one test, on the build drive (never the system temp folder).
fn test_dir() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/agents/accounts/test-data")
        .join(format!("{}-{n}-аккаунт", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Rig {
    accounts: Accounts,
    http: Arc<FakeHttp>,
    dir: PathBuf,
    changes: Arc<Mutex<Vec<Value>>>,
}

impl Rig {
    fn new(http: Arc<FakeHttp>, client_id: Option<&str>) -> Rig {
        Rig::in_dir(http, client_id, test_dir())
    }

    fn in_dir(http: Arc<FakeHttp>, client_id: Option<&str>, dir: PathBuf) -> Rig {
        crate::register_locales();
        let changes = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&changes);
        let accounts = Accounts::new(AccountsOptions {
            http: http.clone(),
            rt: tokio::runtime::Handle::current(),
            clock: ManualClock::new(NOW_MS),
            dir: dir.clone(),
            twitch_client_id: client_id.map(str::to_string),
            on_change: Arc::new(move |v| seen.lock().push(v)),
        });
        Rig { accounts, http, dir, changes }
    }

    fn twitch(&self) -> Value {
        self.accounts.snapshot()["twitch"].clone()
    }

    fn state(&self) -> String {
        self.twitch()["state"].as_str().unwrap_or_default().to_string()
    }

    fn saved(&self) -> Option<SavedTwitch> {
        TokenFile::new(&self.dir).load().twitch
    }

    /// Waits (in paused time) until `f` holds.
    async fn until(&self, what: &str, f: impl Fn(&Rig) -> bool) {
        for _ in 0..20_000 {
            if f(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("timed out waiting for {what}; state: {}", self.accounts.snapshot());
    }
}

/// Puts a signed-in account on disk, as a previous run would have left it.
fn saved_session(dir: &Path, access: &str, refresh: &str, expires_in_ms: u64) {
    let saved = Saved {
        twitch: Some(SavedTwitch {
            login: "streamer".into(),
            name: "Streamer".into(),
            user_id: "100".into(),
            access: access.into(),
            refresh: refresh.into(),
            expires_at_ms: NOW_MS + expires_in_ms,
            expired: false,
        }),
    };
    TokenFile::new(dir).save(&saved).unwrap();
}

const HOURS_4: u64 = 4 * 3600 * 1000;

/// Routes every signed-in rig needs, unless the test set its own: validation, an empty
/// moderated list and user lookups.
fn base_routes(http: &FakeHttp) {
    http.on_default(Method::Get, VALIDATE, seq(vec![Reply::json(200, validation())]));
    http.on_default(Method::Get, MODERATED, seq(vec![Reply::json(200, json!({ "data": [], "pagination": {} }))]));
    http.on_default(Method::Get, USERS, |req: &fake::Logged| users_answer(&req.url));
}

fn validation() -> Value {
    json!({ "client_id": "cid", "login": "streamer", "scopes": [], "user_id": "100", "expires_in": 14000 })
}

/// A Helix "Get Users" answer for the logins (or ids) asked for.
fn users_answer(url: &str) -> Reply {
    let known = [("100", "streamer", "Streamer"), ("200", "friend", "Friend"), ("300", "stranger", "Stranger")];
    let query = url.split_once('?').map(|(_, q)| q).unwrap_or_default();
    let data: Vec<Value> = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .filter_map(|(k, v)| {
            known.iter().find(|(id, login, _)| (k == "id" && v == *id) || (k == "login" && v == *login))
        })
        .map(|(id, login, name)| json!({ "id": id, "login": login, "display_name": name }))
        .collect();
    Reply::json(200, json!({ "data": data }))
}

async fn signed_in_rig(http: Arc<FakeHttp>) -> Rig {
    let dir = test_dir();
    saved_session(&dir, "a1", "r1", HOURS_4);
    base_routes(&http);
    let rig = Rig::in_dir(http, Some("cid"), dir);
    assert_eq!(rig.state(), "in");
    rig
}

fn device_reply(expires_in: u64) -> Reply {
    Reply::json(
        200,
        json!({ "device_code": "dev-code", "user_code": "ABCD-EFGH",
                "verification_uri": "https://www.twitch.tv/activate?device-code=ABCD-EFGH",
                "expires_in": expires_in, "interval": 5 }),
    )
}

fn oauth_error(message: &str) -> Reply {
    Reply::json(400, json!({ "status": 400, "message": message }))
}

fn tokens(access: &str, refresh: &str) -> Reply {
    Reply::json(
        200,
        json!({ "access_token": access, "refresh_token": refresh, "expires_in": 14400,
                "scope": ["user:write:chat"], "token_type": "bearer" }),
    )
}

// ---- sign-in ----

#[tokio::test(start_paused = true)]
async fn device_flow_pending_slow_down_success() {
    let http = FakeHttp::new();
    http.on(Method::Post, DEVICE, seq(vec![device_reply(1800)]));
    http.on(
        Method::Post,
        TOKEN,
        seq(vec![oauth_error("authorization_pending"), oauth_error("slow_down"), tokens("a1", "r1")]),
    );
    base_routes(&http);
    let rig = Rig::new(http.clone(), Some("cid"));
    assert_eq!(rig.state(), "out");

    let started = Instant::now();
    let pending = rig.accounts.twitch_login().await.unwrap();
    assert_eq!(
        pending,
        json!({ "userCode": "ABCD-EFGH", "verifyUrl": "https://www.twitch.tv/activate?device-code=ABCD-EFGH",
                "expiresAt": NOW_MS + 1_800_000 })
    );
    assert_eq!(rig.state(), "pending");
    assert_eq!(rig.twitch()["pending"], pending);
    let device = http.requests(Method::Post, DEVICE);
    assert_eq!(
        device[0].body,
        "client_id=cid&scopes=user%3Awrite%3Achat%20moderator%3Amanage%3Achat_messages%20moderator%3Amanage%3Abanned_users%20user%3Aread%3Amoderated_channels%20moderator%3Amanage%3Achat_settings%20moderator%3Amanage%3Aannouncements%20moderator%3Amanage%3Ashoutouts%20channel%3Amanage%3Araids"
    );

    rig.until("signed in", |r| r.state() == "in").await;
    let twitch = rig.twitch();
    assert_eq!(
        (twitch["login"].as_str(), twitch["name"].as_str(), twitch["userId"].as_str()),
        (Some("streamer"), Some("Streamer"), Some("100"))
    );
    assert!(twitch.get("pending").is_none());

    // Polls at 5 s and 10 s; `slow_down` stretches the interval to 10 s, so the third comes at 20 s.
    let polls = http.requests(Method::Post, TOKEN);
    assert_eq!(polls.len(), 3);
    let at: Vec<u64> = polls.iter().map(|p| (p.at - started).as_secs()).collect();
    assert_eq!(at, [5, 10, 20]);
    assert!(polls[0].body.contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code"));
    assert!(polls[0].body.contains("device_code=dev-code"));
    assert!(!polls[0].body.contains("secret"));

    // Stored, and the callback saw the whole Accounts object.
    let saved = rig.saved().unwrap();
    assert_eq!((saved.access.as_str(), saved.refresh.as_str(), saved.login.as_str()), ("a1", "r1", "streamer"));
    let last = rig.changes.lock().last().cloned().unwrap();
    assert_eq!(last["twitch"]["state"], "in");
    assert_eq!(last["youtube"], json!({ "available": false }));
    assert_eq!(last["kick"], json!({ "available": false }));
    // The token was validated with the OAuth scheme.
    let check = &http.requests(Method::Get, VALIDATE)[0];
    assert_eq!(check.header("authorization"), Some("OAuth a1"));
}

#[tokio::test(start_paused = true)]
async fn denied_sign_in_returns_to_out() {
    let http = FakeHttp::new();
    http.on(Method::Post, DEVICE, seq(vec![device_reply(1800)]));
    http.on(Method::Post, TOKEN, seq(vec![oauth_error("authorization_pending"), oauth_error("authorization_denied")]));
    let rig = Rig::new(http.clone(), Some("cid"));
    rig.accounts.twitch_login().await.unwrap();
    rig.until("sign-in over", |r| r.state() == "out").await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(http.requests(Method::Post, TOKEN).len(), 2, "no polling after a denial");
    assert!(rig.saved().is_none());
}

#[tokio::test(start_paused = true)]
async fn expired_code_stops_polling() {
    let http = FakeHttp::new();
    http.on(Method::Post, DEVICE, seq(vec![device_reply(30)]));
    http.on(Method::Post, TOKEN, seq(vec![oauth_error("authorization_pending")]));
    let rig = Rig::new(http.clone(), Some("cid"));
    let started = Instant::now();
    rig.accounts.twitch_login().await.unwrap();
    rig.until("code expired", |r| r.state() == "out").await;
    assert!(started.elapsed() >= Duration::from_secs(30));
    let polls = http.requests(Method::Post, TOKEN).len();
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(http.requests(Method::Post, TOKEN).len(), polls);
    assert!(polls <= 6);
}

#[tokio::test(start_paused = true)]
async fn a_new_sign_in_cancels_the_previous_one() {
    let http = FakeHttp::new();
    http.on(Method::Post, DEVICE, seq(vec![device_reply(1800)]));
    http.on(Method::Post, TOKEN, seq(vec![oauth_error("authorization_pending")]));
    let rig = Rig::new(http.clone(), Some("cid"));
    rig.accounts.twitch_login().await.unwrap();
    rig.accounts.twitch_login().await.unwrap();
    tokio::time::sleep(Duration::from_millis(5_500)).await;
    // Only the second attempt polls (both would have polled at 5 s).
    assert_eq!(http.requests(Method::Post, TOKEN).len(), 1);
    assert_eq!(rig.state(), "pending");
}

#[tokio::test(start_paused = true)]
async fn logout_revokes_and_forgets() {
    let http = FakeHttp::new();
    http.on(Method::Post, REVOKE, seq(vec![Reply::json(200, json!({}))]));
    let rig = signed_in_rig(http.clone()).await;
    rig.accounts.twitch_logout().await.unwrap();
    assert_eq!(rig.state(), "out");
    assert!(rig.twitch().get("login").is_none());
    assert!(rig.saved().is_none());
    let revoke = &http.requests(Method::Post, REVOKE)[0];
    assert_eq!(revoke.body, "client_id=cid&token=a1");
    // The keeper stopped with the session.
    let checks = http.requests(Method::Get, VALIDATE).len();
    tokio::time::sleep(Duration::from_secs(3 * 3600)).await;
    assert_eq!(http.requests(Method::Get, VALIDATE).len(), checks);
}

// ---- keeping the token alive ----

#[tokio::test(start_paused = true)]
async fn keeper_validates_hourly_and_refreshes_before_expiry() {
    let http = FakeHttp::new();
    http.on(Method::Post, TOKEN, seq(vec![tokens("a2", "r2")]));
    let rig = signed_in_rig(http.clone()).await;
    tokio::time::sleep(Duration::from_secs(2 * 3600 + 1800)).await;
    // At start, after 1 h and after 2 h.
    assert_eq!(http.requests(Method::Get, VALIDATE).len(), 3);
    assert!(http.requests(Method::Post, TOKEN).is_empty());
    // The validation said 14000 s are left: the refresh comes 5 minutes before that.
    tokio::time::sleep(Duration::from_secs(14_000 - 2 * 3600 - 1800 - 300 + 5)).await;
    let refreshes = http.requests(Method::Post, TOKEN);
    assert_eq!(refreshes.len(), 1);
    assert_eq!(refreshes[0].body, "client_id=cid&grant_type=refresh_token&refresh_token=r1");
    assert_eq!(rig.saved().unwrap().refresh, "r2");
}

#[tokio::test(start_paused = true)]
async fn refresh_rotates_tokens_one_at_a_time() {
    let http = FakeHttp::new();
    // `rotations` refreshes have happened; Twitch accepts only the newest refresh token
    // (they are single-use) and the newest access token above `revoked`.
    let rotations = Arc::new(AtomicUsize::new(0));
    let revoked = Arc::new(AtomicUsize::new(1));
    let done = Arc::clone(&rotations);
    http.on(Method::Post, TOKEN, move |req: &fake::Logged| {
        let n = done.load(Ordering::SeqCst);
        if !req.body.ends_with(&format!("refresh_token=r{}", n + 1)) {
            return oauth_error("Invalid refresh token");
        }
        done.store(n + 1, Ordering::SeqCst);
        tokens(&format!("a{}", n + 2), &format!("r{}", n + 2)).delay(Duration::from_secs(1))
    });
    let (done, cut) = (Arc::clone(&rotations), Arc::clone(&revoked));
    http.on(Method::Post, CHAT, move |req: &fake::Logged| {
        let used: usize = req
            .header("authorization")
            .and_then(|h| h.strip_prefix("Bearer a"))
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        if used == done.load(Ordering::SeqCst) + 1 && used > cut.load(Ordering::SeqCst) {
            Reply::json(200, json!({ "data": [{ "message_id": "m", "is_sent": true }] }))
        } else {
            Reply::json(401, json!({ "status": 401, "message": "Invalid OAuth token" }))
        }
    });
    let rig = signed_in_rig(http.clone()).await;

    // Two sends meet 401 at the same time: exactly one refresh happens and both succeed.
    let (one, two) = tokio::join!(
        rig.accounts.send(Platform::Twitch, "friend", "hello", None),
        rig.accounts.send(Platform::Twitch, "friend", "hi", None),
    );
    assert_eq!((one, two), (Ok(()), Ok(())));
    assert_eq!(rotations.load(Ordering::SeqCst), 1);
    assert_eq!(rig.saved().unwrap().refresh, "r2", "the rotated refresh token is on disk");

    // The next rotation uses r2, never the spent r1.
    revoked.store(2, Ordering::SeqCst);
    assert_eq!(rig.accounts.send(Platform::Twitch, "friend", "again", None).await, Ok(()));
    let bodies: Vec<String> = http.requests(Method::Post, TOKEN).into_iter().map(|r| r.body).collect();
    assert_eq!(
        bodies,
        [
            "client_id=cid&grant_type=refresh_token&refresh_token=r1",
            "client_id=cid&grant_type=refresh_token&refresh_token=r2"
        ]
    );
    let saved = rig.saved().unwrap();
    assert_eq!((saved.access.as_str(), saved.refresh.as_str()), ("a3", "r3"));
}

#[tokio::test(start_paused = true)]
async fn rejected_refresh_token_means_expired() {
    let _lang = LANG.lock().await;
    i18n::set_lang(Lang::En);
    let http = FakeHttp::new();
    http.on(
        Method::Post,
        TOKEN,
        seq(vec![Reply::json(
            400,
            json!({ "error": "Bad Request", "status": 400, "message": "Invalid refresh token" }),
        )]),
    );
    http.on(
        Method::Post,
        CHAT,
        seq(vec![Reply::json(401, json!({ "status": 401, "message": "Invalid OAuth token" }))]),
    );
    let rig = signed_in_rig(http.clone()).await;
    rig.accounts.set_channels(vec!["streamer".into()]);

    let err = rig.accounts.send(Platform::Twitch, "streamer", "hello", None).await.unwrap_err();
    assert_eq!(err, t!("Accounts.Error.Expired"));
    let twitch = rig.twitch();
    assert_eq!(twitch["state"], "expired");
    assert_eq!(twitch["login"], "streamer", "the name stays to show who must sign in again");
    assert_eq!(twitch["channels"]["streamer"], json!({ "send": false, "moderate": false }));
    let saved = rig.saved().unwrap();
    assert!(saved.expired && saved.access.is_empty() && saved.refresh.is_empty());

    // A restart remembers it.
    let again = Rig::in_dir(FakeHttp::new(), Some("cid"), rig.dir.clone());
    assert_eq!(again.state(), "expired");
    assert_eq!(again.twitch()["login"], "streamer");
    let err = again.accounts.moderate(moderation(ModAction::Ban, "streamer")).await.unwrap_err();
    assert_eq!(err, t!("Accounts.Error.Expired"));
}

/// Twitch's single-use refresh tokens: `r1` buys `a2`/`r2`, `r2` buys `a3`/`r3`, and so on; a
/// spent token is refused. The new token counts from the moment the request arrives.
fn single_use_tokens(delay: Duration) -> impl FnMut(&fake::Logged) -> Reply + Send {
    let mut current = 1;
    move |req: &fake::Logged| {
        if !req.body.ends_with(&format!("refresh_token=r{current}")) {
            return oauth_error("Invalid refresh token").delay(delay / 2);
        }
        current += 1;
        tokens(&format!("a{current}"), &format!("r{current}")).delay(delay)
    }
}

/// A rig whose access token ran out while the program was closed.
fn stale_rig(http: &Arc<FakeHttp>) -> Rig {
    let dir = test_dir();
    saved_session(&dir, "a1", "r1", 0);
    base_routes(http);
    Rig::in_dir(http.clone(), Some("cid"), dir)
}

#[tokio::test(start_paused = true)]
async fn failing_refreshes_are_spaced_out() {
    for failure in [Reply::json(503, json!({})), Reply::error(NetError::Connect("refused".into()))] {
        let http = FakeHttp::new();
        http.on(Method::Post, TOKEN, seq(vec![failure]));
        let rig = stale_rig(&http);
        rig.accounts.set_channels(vec!["friend".into()]);
        tokio::time::sleep(Duration::from_secs(600)).await;
        let tries = http.requests(Method::Post, TOKEN).len();
        assert!((3..=7).contains(&tries), "{tries} refreshes in 10 minutes");
        // Never further apart than ten minutes, however long it lasts.
        tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
        let times: Vec<Instant> = http.requests(Method::Post, TOKEN).iter().map(|r| r.at).collect();
        let gaps: Vec<u64> = times.windows(2).map(|w| (w[1] - w[0]).as_secs()).collect();
        assert_eq!(gaps.iter().max(), Some(&600));
        assert!(times.len() < 50, "{} refreshes in 6 hours", times.len());
        assert_eq!(rig.state(), "in", "an outage is no reason to sign out");

        // Once Twitch answers again, the rights that could not be read appear too.
        http.on(Method::Post, TOKEN, single_use_tokens(Duration::ZERO));
        let friend = json!({ "data": [{ "broadcaster_id": "200", "broadcaster_login": "friend" }] });
        http.on(Method::Get, MODERATED, seq(vec![Reply::json(200, friend)]));
        tokio::time::sleep(Duration::from_secs(601)).await;
        assert_eq!(rig.saved().unwrap().refresh, "r2");
        assert_eq!(rig.twitch()["channels"]["friend"]["moderate"], true);
    }
}

#[tokio::test(start_paused = true)]
async fn failing_validation_is_spaced_out() {
    let http = FakeHttp::new();
    http.on(Method::Get, VALIDATE, seq(vec![Reply::error(NetError::Connect("refused".into()))]));
    let _rig = signed_in_rig(http.clone()).await;
    tokio::time::sleep(Duration::from_secs(600)).await;
    // At 0, 1, 3 and 7 minutes.
    assert_eq!(http.requests(Method::Get, VALIDATE).len(), 4);
}

#[tokio::test(start_paused = true)]
async fn waiting_callers_share_a_failed_refresh() {
    let http = FakeHttp::new();
    let slow = Reply::error(NetError::Timeout { received: false }).delay(Duration::from_secs(10));
    http.on(Method::Post, TOKEN, seq(vec![slow]));
    let rig = stale_rig(&http);
    for n in 0..5 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        rig.accounts.set_channels(vec![format!("friend{n}")]);
    }
    // The keeper and all five reloads were waiting. The last reload then goes on to its second
    // question, which is a new caller and may try once more.
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(http.requests(Method::Post, TOKEN).len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_caller_does_not_lose_the_new_token() {
    let http = FakeHttp::new();
    http.on(Method::Post, TOKEN, single_use_tokens(Duration::from_secs(3)));
    http.on(Method::Post, CHAT, |req: &fake::Logged| match req.header("authorization") {
        Some("Bearer a1") => helix_error(401, "Invalid OAuth token"),
        _ => Reply::json(200, json!({ "data": [{ "message_id": "m", "is_sent": true }] })),
    });
    let rig = signed_in_rig(http.clone()).await;
    // Warm up, so that only the send below needs the refresh.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let send = rig.accounts.send(Platform::Twitch, "friend", "hello", None);
    assert!(tokio::time::timeout(Duration::from_secs(1), send).await.is_err(), "the page went away");
    assert_eq!(rig.saved().unwrap().refresh, "r1");
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(rig.saved().unwrap().refresh, "r2");
    assert_eq!(rig.accounts.send(Platform::Twitch, "friend", "hello", None).await, Ok(()));
    assert_eq!(http.requests(Method::Post, TOKEN).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_new_channel_list_does_not_cancel_a_refresh() {
    let http = FakeHttp::new();
    http.on(Method::Post, TOKEN, single_use_tokens(Duration::from_secs(3)));
    let rig = stale_rig(&http);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(http.requests(Method::Post, TOKEN).len(), 1);
    rig.accounts.set_channels(vec!["friend".into()]);
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(http.requests(Method::Post, TOKEN).len(), 1);
    assert_eq!((rig.state().as_str(), rig.saved().unwrap().refresh.as_str()), ("in", "r2"));
}

#[tokio::test(start_paused = true)]
async fn signing_out_during_a_refresh_leaves_nothing_behind() {
    let http = FakeHttp::new();
    http.on(Method::Post, TOKEN, single_use_tokens(Duration::from_secs(3)));
    http.on(Method::Post, REVOKE, seq(vec![Reply::json(200, json!({}))]));
    let rig = stale_rig(&http);
    tokio::time::sleep(Duration::from_secs(1)).await;
    rig.accounts.twitch_logout().await.unwrap();
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(rig.state(), "out");
    assert!(rig.saved().is_none());
    let revoked: Vec<String> = http.requests(Method::Post, REVOKE).into_iter().map(|r| r.body).collect();
    assert_eq!(revoked, ["client_id=cid&token=a1", "client_id=cid&token=a2"]);
}

/// Not paused: the wait at exit blocks a real thread.
#[test]
fn stopping_waits_a_moment_for_a_refresh_on_its_way() {
    for (delay, saved) in [(300, "r2"), (600_000, "r1")] {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_time().build().unwrap();
        let http = FakeHttp::new();
        http.on(Method::Post, TOKEN, single_use_tokens(Duration::from_millis(delay)));
        let rig = rt.block_on(async { stale_rig(&http) });
        while http.requests(Method::Post, TOKEN).is_empty() {
            std::thread::sleep(Duration::from_millis(5));
        }
        let started = std::time::Instant::now();
        rig.accounts.stop();
        assert!(started.elapsed() < Duration::from_secs(60), "a stalled refresh does not hold up the exit");
        // Drops what still waits for an answer, but lets a file being written be finished.
        rt.shutdown_timeout(Duration::from_secs(60));
        assert_eq!(rig.saved().unwrap().refresh, saved);
    }
}

/// Makes saving fail until undone: a folder in the place of the file.
fn block_file(dir: &Path) {
    std::fs::remove_file(dir.join("accounts.dat")).unwrap();
    std::fs::create_dir_all(dir.join("accounts.dat/held")).unwrap();
}

fn unblock_file(dir: &Path) {
    std::fs::remove_dir_all(dir.join("accounts.dat")).unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_token_that_could_not_be_saved_is_saved_later() {
    let http = FakeHttp::new();
    http.on(Method::Post, TOKEN, single_use_tokens(Duration::from_secs(1)));
    let rig = stale_rig(&http);
    block_file(&rig.dir);
    tokio::time::sleep(Duration::from_secs(300)).await;
    assert_eq!((http.requests(Method::Post, TOKEN).len(), rig.state().as_str()), (1, "in"));
    // What the file held when it could be read again: the spent token.
    unblock_file(&rig.dir);
    saved_session(&rig.dir, "a1", "r1", 0);
    tokio::time::sleep(Duration::from_secs(61)).await;
    assert_eq!(rig.saved().unwrap().refresh, "r2");
    assert_eq!(http.requests(Method::Post, TOKEN).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn saving_later_respects_what_happened_meanwhile() {
    // Signed out here, or refreshed by another running copy.
    for sign_out in [true, false] {
        let http = FakeHttp::new();
        http.on(Method::Post, TOKEN, single_use_tokens(Duration::from_secs(1)));
        http.on(Method::Post, REVOKE, seq(vec![Reply::json(200, json!({}))]));
        let rig = stale_rig(&http);
        block_file(&rig.dir);
        tokio::time::sleep(Duration::from_secs(10)).await;
        if sign_out {
            rig.accounts.twitch_logout().await.unwrap();
        }
        unblock_file(&rig.dir);
        if !sign_out {
            saved_session(&rig.dir, "a3", "r3", 2 * HOURS_4);
        }
        tokio::time::sleep(Duration::from_secs(120)).await;
        rig.accounts.stop();
        assert_eq!(rig.saved().map(|s| s.refresh), (!sign_out).then(|| "r3".to_string()));
    }
}

/// The file can be read but not replaced, as while an antivirus looks at it.
#[cfg(windows)]
#[tokio::test(start_paused = true)]
async fn a_file_that_changed_after_a_failed_save_belongs_to_another_copy() {
    use std::os::windows::fs::OpenOptionsExt;
    const SHARE_READ: u32 = 1;
    for (change, left) in [(None, Some("r2")), (Some("other"), Some("other")), (Some(""), None)] {
        let http = FakeHttp::new();
        http.on(Method::Post, TOKEN, single_use_tokens(Duration::from_secs(1)));
        let rig = stale_rig(&http);
        let file = rig.dir.join("accounts.dat");
        let held = std::fs::File::options().read(true).share_mode(SHARE_READ).open(&file).unwrap();
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert_eq!(rig.saved().unwrap().refresh, "r1");
        drop(held);
        match change {
            None => {}
            Some("") => TokenFile::new(&rig.dir).remove(),
            Some(refresh) => saved_session(&rig.dir, "a", refresh, 1000),
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(rig.saved().map(|s| s.refresh).as_deref(), left);
    }
}

/// Not paused: the attempts at exit block a real thread.
#[test]
fn a_token_that_could_not_be_saved_is_saved_at_exit() {
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_time().build().unwrap();
    let http = FakeHttp::new();
    http.on(Method::Post, TOKEN, single_use_tokens(Duration::from_millis(500)));
    let rig = rt.block_on(async {
        let rig = stale_rig(&http);
        block_file(&rig.dir);
        rig
    });
    while http.requests(Method::Post, TOKEN).is_empty() {
        std::thread::sleep(Duration::from_millis(5));
    }
    let dir = rig.dir.clone();
    let freed = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(650));
        unblock_file(&dir);
    });
    rig.accounts.stop();
    freed.join().unwrap();
    rt.shutdown_timeout(Duration::from_secs(60));
    assert_eq!(rig.saved().unwrap().refresh, "r2");
}

// ---- two running copies, one token file ----

#[tokio::test(start_paused = true)]
async fn two_copies_refreshing_at_once_both_stay_signed_in() {
    let http = FakeHttp::new();
    http.on(Method::Post, TOKEN, single_use_tokens(Duration::from_secs(2)));
    let one = signed_in_rig(http.clone()).await;
    let two = Rig::in_dir(http.clone(), Some("cid"), one.dir.clone());
    tokio::time::sleep(Duration::from_secs(14_000 - 300 + 30)).await;
    // Both sent r1; the refused one found r2 in the file.
    assert_eq!(http.requests(Method::Post, TOKEN).len(), 2);
    assert_eq!((one.state().as_str(), two.state().as_str()), ("in", "in"));
    let saved = one.saved().unwrap();
    assert_eq!((saved.refresh.as_str(), saved.expired), ("r2", false));
    http.on(Method::Post, CHAT, seq(vec![Reply::json(200, json!({ "data": [{ "is_sent": true }] }))]));
    for rig in [&one, &two] {
        assert_eq!(rig.accounts.send(Platform::Twitch, "friend", "hello", None).await, Ok(()));
    }
    assert!(http.requests(Method::Post, CHAT).iter().all(|r| r.header("authorization") == Some("Bearer a2")));
}

#[tokio::test(start_paused = true)]
async fn a_token_refreshed_by_another_copy_is_taken_from_the_file() {
    let http = FakeHttp::new();
    http.on(Method::Post, TOKEN, single_use_tokens(Duration::ZERO));
    let rig = stale_rig(&http);
    saved_session(&rig.dir, "a2", "r2", HOURS_4);
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert!(http.requests(Method::Post, TOKEN).is_empty());
    let moderated = http.requests(Method::Get, MODERATED).pop().unwrap();
    assert_eq!(moderated.header("authorization"), Some("Bearer a2"));
}

#[tokio::test(start_paused = true)]
async fn an_older_token_in_the_file_is_not_taken() {
    let http = FakeHttp::new();
    http.on(Method::Post, TOKEN, single_use_tokens(Duration::ZERO));
    let rig = stale_rig(&http);
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(rig.saved().unwrap().refresh, "r2");
    // As if saving r2 had failed.
    saved_session(&rig.dir, "a1", "r1", 0);
    tokio::time::sleep(Duration::from_secs(4 * 3600)).await;
    assert_eq!((rig.state().as_str(), rig.saved().unwrap().refresh.as_str()), ("in", "r3"));
    assert_eq!(http.requests(Method::Post, TOKEN).len(), 2);
}

#[tokio::test(start_paused = true)]
async fn expiring_leaves_what_another_copy_wrote() {
    let other_account = |dir: &Path| {
        let mut saved = TokenFile::new(dir).load();
        let twitch = saved.twitch.as_mut().unwrap();
        (twitch.user_id, twitch.refresh) = ("200".into(), "other".into());
        TokenFile::new(dir).save(&saved).unwrap();
    };
    let signed_out = |dir: &Path| TokenFile::new(dir).remove();
    for (change, left) in [(other_account as fn(&Path), Some("other")), (signed_out, None)] {
        let http = FakeHttp::new();
        http.on(Method::Post, TOKEN, seq(vec![oauth_error("Invalid refresh token")]));
        let rig = stale_rig(&http);
        change(&rig.dir);
        rig.until("expired", |r| r.state() == "expired").await;
        let saved = rig.saved();
        assert_eq!(saved.as_ref().map(|s| s.refresh.as_str()), left);
        assert!(saved.is_none_or(|s| !s.expired));
    }
}

// ---- capabilities ----

#[tokio::test(start_paused = true)]
async fn capabilities_for_own_moderated_and_foreign_channels() {
    let http = FakeHttp::new();
    http.on(
        Method::Get,
        MODERATED,
        seq(vec![Reply::json(
            200,
            json!({ "data": [{ "broadcaster_id": "200", "broadcaster_login": "friend", "broadcaster_name": "Friend" }],
                    "pagination": {} }),
        )]),
    );
    let rig = signed_in_rig(http.clone()).await;
    rig.accounts.set_channels(vec!["Streamer".into(), "#friend".into(), " stranger ".into(), "friend".into()]);
    let expected = json!({
        "streamer": { "send": true, "moderate": true },
        "friend":   { "send": true, "moderate": true },
        "stranger": { "send": true, "moderate": false },
    });
    rig.until("capabilities", |r| r.twitch()["channels"] == expected).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let moderated = &http.requests(Method::Get, MODERATED)[0];
    assert!(moderated.url.ends_with("?user_id=100&first=100"));
    assert_eq!(moderated.header("client-id"), Some("cid"));
    assert_eq!(moderated.header("authorization"), Some("Bearer a1"));
    // Broadcaster ids not learned from the moderated list were looked up in one request.
    let lookups: Vec<String> = http.requests(Method::Get, USERS).into_iter().map(|r| r.url).collect();
    assert!(lookups.contains(&format!("{USERS}?login=streamer&login=stranger")), "{lookups:?}");
    assert!(rig.changes.lock().iter().any(|c| c["twitch"]["channels"] == expected));
}

#[tokio::test(start_paused = true)]
async fn moderated_channels_are_read_page_by_page() {
    let http = FakeHttp::new();
    http.on(Method::Get, MODERATED, |req: &fake::Logged| {
        if req.url.contains("after=page2") {
            Reply::json(200, json!({ "data": [{ "broadcaster_id": "300", "broadcaster_login": "stranger" }], "pagination": {} }))
        } else {
            Reply::json(200, json!({ "data": [{ "broadcaster_id": "200", "broadcaster_login": "friend" }], "pagination": { "cursor": "page2" } }))
        }
    });
    let rig = signed_in_rig(http.clone()).await;
    rig.accounts.set_channels(vec!["stranger".into()]);
    rig.until("capabilities", |r| r.twitch()["channels"]["stranger"]["moderate"] == true).await;
}

#[tokio::test(start_paused = true)]
async fn signed_out_channels_have_no_rights() {
    let rig = Rig::new(FakeHttp::new(), Some("cid"));
    rig.accounts.set_channels(vec!["friend".into()]);
    assert_eq!(rig.twitch()["channels"], json!({ "friend": { "send": false, "moderate": false } }));
    assert!(rig.http.all().is_empty());
}

// ---- actions ----

fn moderation(action: ModAction, channel: &str) -> Moderation {
    Moderation {
        action,
        platform: Platform::Twitch,
        channel: channel.into(),
        message_id: None,
        user_id: None,
        user_name: None,
        seconds: None,
        reason: None,
    }
}

fn helix_error(status: u16, message: &str) -> Reply {
    Reply::json(status, json!({ "error": "x", "status": status, "message": message }))
}

#[tokio::test(start_paused = true)]
async fn send_builds_the_request_and_maps_errors() {
    let _lang = LANG.lock().await;
    i18n::set_lang(Lang::En);
    let http = FakeHttp::new();
    let rig = signed_in_rig(http.clone()).await;
    let ok = Reply::json(200, json!({ "data": [{ "message_id": "m1", "is_sent": true }] }));
    http.on(Method::Post, CHAT, seq(vec![ok]));

    let reply_to = format!("tw:{UUID}");
    rig.accounts.send(Platform::Twitch, "#Friend", "  hello there  ", Some(&reply_to)).await.unwrap();
    let sent = http.requests(Method::Post, CHAT).pop().unwrap();
    let body: Value = serde_json::from_str(&sent.body).unwrap();
    assert_eq!(
        body,
        json!({ "broadcaster_id": "200", "sender_id": "100", "message": "hello there", "reply_parent_message_id": UUID })
    );
    assert_eq!(sent.header("content-type"), Some("application/json"));

    let send = |text: &'static str| rig.accounts.send(Platform::Twitch, "friend", text, None);
    assert_eq!(send("   ").await, Err(t!("Accounts.Error.EmptyText")));
    let long: &'static str = Box::leak("я".repeat(501).into_boxed_str());
    assert_eq!(send(long).await, Err(t!("Accounts.Error.TooLong", max = 500)));
    assert_eq!(send(&long[2..]).await, Ok(()), "500 Cyrillic characters are fine");
    assert_eq!(
        rig.accounts.send(Platform::Twitch, "friend", "x", Some("yt:abc")).await,
        Err(t!("Accounts.Error.BadMessageId"))
    );

    let cases = [
        (
            Reply::json(
                200,
                json!({ "data": [{ "message_id": "", "is_sent": false,
                "drop_reason": { "code": "msg_duplicate", "message": "duplicate" } }] }),
            ),
            t!("Accounts.Drop.Duplicate"),
        ),
        (
            Reply::json(
                200,
                json!({ "data": [{ "message_id": "", "is_sent": false,
                "drop_reason": { "code": "msg_whatever", "message": "Some new reason." } }] }),
            ),
            t!("Accounts.Error.Dropped", reason = "Some new reason."),
        ),
        (
            helix_error(403, "The sender is not permitted to send chat messages"),
            t!("Accounts.Error.CannotSend", channel = "friend"),
        ),
        (
            helix_error(429, "Too Many Requests").header("Ratelimit-Reset", &(NOW_MS / 1000 + 42).to_string()),
            t!("Accounts.Error.RateLimited", seconds = 42),
        ),
        (helix_error(429, "Too Many Requests"), t!("Accounts.Error.RateLimitedSoon")),
        (helix_error(503, "Service Unavailable"), t!("Accounts.Error.TwitchDown")),
        (Reply::error(NetError::Connect("refused".into())), t!("Accounts.Error.Network")),
    ];
    for (reply, expected) in cases {
        http.on(Method::Post, CHAT, seq(vec![reply]));
        assert_eq!(send("hi").await, Err(expected));
    }

    // Channels that do not exist are named.
    assert_eq!(
        rig.accounts.send(Platform::Twitch, "nobody", "hi", None).await,
        Err(t!("Accounts.Error.ChannelNotFound", channel = "nobody"))
    );
}

#[tokio::test(start_paused = true)]
async fn moderation_requests_and_error_mapping() {
    let _lang = LANG.lock().await;
    i18n::set_lang(Lang::En);
    let http = FakeHttp::new();
    http.on(
        Method::Get,
        MODERATED,
        seq(vec![Reply::json(200, json!({ "data": [{ "broadcaster_id": "200", "broadcaster_login": "friend" }] }))]),
    );
    let rig = signed_in_rig(http.clone()).await;
    rig.accounts.set_channels(vec!["friend".into(), "stranger".into()]);
    rig.until("capabilities", |r| r.twitch()["channels"]["friend"]["moderate"] == true).await;
    let no_content = || Reply::json(204, Value::Null);

    // Delete: the prefix is stripped, ids go in the query.
    http.on(Method::Delete, DELETE, seq(vec![no_content()]));
    let mut delete = moderation(ModAction::Delete, "friend");
    delete.message_id = Some(format!("tw:{UUID}"));
    rig.accounts.moderate(delete.clone()).await.unwrap();
    let url = &http.requests(Method::Delete, DELETE)[0].url;
    assert_eq!(url, &format!("{DELETE}?broadcaster_id=200&moderator_id=100&message_id={UUID}"));
    http.on(Method::Delete, DELETE, seq(vec![helix_error(404, "The message was not found")]));
    assert_eq!(rig.accounts.moderate(delete.clone()).await, Err(t!("Accounts.Error.MessageTooOld")));
    http.on(Method::Delete, DELETE, seq(vec![helix_error(400, "You may not delete another moderator's messages.")]));
    assert_eq!(rig.accounts.moderate(delete.clone()).await, Err(t!("Accounts.Error.ProtectedMessage")));
    let mut no_id = delete.clone();
    no_id.message_id = None;
    assert_eq!(rig.accounts.moderate(no_id).await, Err(t!("Accounts.Error.NoMessage")));

    // A channel the account does not moderate is refused without asking Twitch.
    let before = http.all().len();
    let mut foreign = delete.clone();
    foreign.channel = "stranger".into();
    assert_eq!(rig.accounts.moderate(foreign).await, Err(t!("Accounts.Error.NoModRight", channel = "stranger")));
    assert_eq!(http.all().len(), before);

    // Timeout: duration and reason in the body.
    http.on(Method::Post, BANS, seq(vec![Reply::json(200, json!({ "data": [{}] }))]));
    let mut timeout = moderation(ModAction::Timeout, "friend");
    timeout.user_id = Some("300".into());
    timeout.user_name = Some("Stranger".into());
    timeout.seconds = Some(600);
    timeout.reason = Some("  calm down ".into());
    rig.accounts.moderate(timeout.clone()).await.unwrap();
    let ban = http.requests(Method::Post, BANS).pop().unwrap();
    assert_eq!(ban.url, format!("{BANS}?broadcaster_id=200&moderator_id=100"));
    assert_eq!(
        serde_json::from_str::<Value>(&ban.body).unwrap(),
        json!({ "data": { "user_id": "300", "duration": 600, "reason": "calm down" } })
    );
    for bad in [None, Some(0), Some(1_209_601)] {
        let mut t = timeout.clone();
        t.seconds = bad;
        assert_eq!(rig.accounts.moderate(t).await, Err(t!("Accounts.Error.BadDuration")));
    }

    // Ban by name only: the id is looked up; no duration means permanent.
    let mut ban = moderation(ModAction::Ban, "friend");
    ban.user_name = Some("Stranger".into());
    rig.accounts.moderate(ban.clone()).await.unwrap();
    let sent = http.requests(Method::Post, BANS).pop().unwrap();
    assert_eq!(serde_json::from_str::<Value>(&sent.body).unwrap(), json!({ "data": { "user_id": "300" } }));
    http.on(
        Method::Post,
        BANS,
        seq(vec![helix_error(400, "The user specified in the user_id field is already banned.")]),
    );
    assert_eq!(rig.accounts.moderate(ban.clone()).await, Err(t!("Accounts.Error.AlreadyBanned", user = "Stranger")));
    http.on(Method::Post, BANS, seq(vec![helix_error(409, "conflict")]));
    assert_eq!(rig.accounts.moderate(ban.clone()).await, Err(t!("Accounts.Error.BanConflict")));
    http.on(Method::Post, BANS, seq(vec![helix_error(400, "Something else entirely.")]));
    assert_eq!(
        rig.accounts.moderate(ban.clone()).await,
        Err(t!("Accounts.Error.Refused", detail = "Something else entirely."))
    );
    let mut ghost = ban.clone();
    ghost.user_name = Some("ghost".into());
    assert_eq!(rig.accounts.moderate(ghost).await, Err(t!("Accounts.Error.UserNotFound", user = "ghost")));
    let mut nobody = ban.clone();
    nobody.user_name = None;
    assert_eq!(rig.accounts.moderate(nobody).await, Err(t!("Accounts.Error.NoUser")));

    // Unban.
    http.on(Method::Delete, BANS, seq(vec![no_content()]));
    let mut unban = moderation(ModAction::Unban, "friend");
    unban.user_id = Some("300".into());
    unban.user_name = Some("Stranger".into());
    rig.accounts.moderate(unban.clone()).await.unwrap();
    let url = &http.requests(Method::Delete, BANS)[0].url;
    assert_eq!(url, &format!("{BANS}?broadcaster_id=200&moderator_id=100&user_id=300"));
    http.on(
        Method::Delete,
        BANS,
        seq(vec![helix_error(400, "The user specified in the user_id field is not banned.")]),
    );
    assert_eq!(rig.accounts.moderate(unban.clone()).await, Err(t!("Accounts.Error.NotBanned", user = "Stranger")));
    http.on(Method::Delete, BANS, seq(vec![helix_error(403, "forbidden")]));
    assert_eq!(rig.accounts.moderate(unban).await, Err(t!("Accounts.Error.NoModRight", channel = "friend")));
}

#[tokio::test(start_paused = true)]
async fn actions_need_a_signed_in_account_and_a_supported_platform() {
    let _lang = LANG.lock().await;
    i18n::set_lang(Lang::En);
    let rig = Rig::new(FakeHttp::new(), Some("cid"));
    assert_eq!(rig.accounts.send(Platform::Twitch, "friend", "hi", None).await, Err(t!("Accounts.Error.NotSignedIn")));
    let mut ban = moderation(ModAction::Ban, "friend");
    ban.user_id = Some("300".into());
    assert_eq!(rig.accounts.moderate(ban.clone()).await, Err(t!("Accounts.Error.NotSignedIn")));
    assert_eq!(
        rig.accounts.send(Platform::Kick, "friend", "hi", None).await,
        Err(t!("Accounts.Error.NotAvailable", platform = "Kick"))
    );
    ban.platform = Platform::Youtube;
    assert_eq!(rig.accounts.moderate(ban).await, Err(t!("Accounts.Error.NotAvailable", platform = "YouTube")));
    assert!(rig.http.all().is_empty());
}

#[tokio::test(start_paused = true)]
async fn errors_are_translated() {
    let _lang = LANG.lock().await;
    let rig = Rig::new(FakeHttp::new(), None);
    i18n::set_lang(Lang::Ru);
    let ru = rig.accounts.twitch_login().await.unwrap_err();
    i18n::set_lang(Lang::En);
    let en = rig.accounts.twitch_login().await.unwrap_err();
    assert_eq!(ru, "В этой сборке нет идентификатора приложения Twitch, поэтому войти в Twitch нельзя.");
    assert_eq!(en, "This build has no Twitch application id, so it cannot sign in to Twitch.");

    // Every key exists in both languages, with the same placeholders.
    let en_keys = i18n::parse_catalog(include_str!("../../locale/en-US.ini"));
    let ru_keys = i18n::parse_catalog(include_str!("../../locale/ru-RU.ini"));
    assert_eq!(en_keys.len(), ru_keys.len());
    let placeholders = |s: &str| {
        let mut v: Vec<String> =
            s.split('{').skip(1).filter_map(|p| p.split_once('}')).map(|(n, _)| n.to_string()).collect();
        v.sort();
        v
    };
    for ((ek, ev), (rk, rv)) in en_keys.iter().zip(&ru_keys) {
        assert_eq!(ek, rk);
        assert_eq!(placeholders(ev), placeholders(rv), "{ek}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_slow_twitch_is_reported_before_the_page_gives_up() {
    let _lang = LANG.lock().await;
    i18n::set_lang(Lang::En);
    let http = FakeHttp::new();
    let rig = signed_in_rig(http.clone()).await;
    let ok = Reply::json(200, json!({ "data": [{ "is_sent": true }] }));
    http.on(Method::Post, CHAT, seq(vec![ok.clone().delay(Duration::from_secs(14))]));
    let started = Instant::now();
    let late = Err(t!("Accounts.Error.NoAnswer"));
    assert_eq!(rig.accounts.send(Platform::Twitch, "friend", "hi", None).await, late);
    assert_eq!(started.elapsed().as_secs(), 12);

    // Several calls, each quick enough by itself, share one deadline.
    http.on(Method::Get, USERS, |req: &fake::Logged| users_answer(&req.url).delay(Duration::from_secs(7)));
    http.on(Method::Post, BANS, seq(vec![ok.delay(Duration::from_secs(7))]));
    let mut ban = moderation(ModAction::Ban, "streamer");
    ban.user_name = Some("Stranger".into());
    let started = Instant::now();
    assert_eq!(rig.accounts.moderate(ban).await, late);
    assert_eq!(started.elapsed().as_secs(), 12);
}

// ---- no application id ----

#[tokio::test(start_paused = true)]
async fn without_an_application_id_nothing_is_available() {
    let _lang = LANG.lock().await;
    i18n::set_lang(Lang::En);
    let dir = test_dir();
    saved_session(&dir, "a1", "r1", HOURS_4);
    let rig = Rig::in_dir(FakeHttp::new(), None, dir);
    assert_eq!(
        rig.accounts.snapshot(),
        json!({ "twitch": { "available": false, "state": "out", "channels": {} },
                "youtube": { "available": false }, "kick": { "available": false } })
    );
    let no_id = t!("Accounts.Error.NoAppId");
    assert_eq!(rig.accounts.twitch_login().await, Err(no_id.clone()));
    assert_eq!(rig.accounts.twitch_logout().await, Err(no_id.clone()));
    assert_eq!(rig.accounts.send(Platform::Twitch, "friend", "hi", None).await, Err(no_id.clone()));
    let mut ban = moderation(ModAction::Ban, "friend");
    ban.user_id = Some("300".into());
    assert_eq!(rig.accounts.moderate(ban).await, Err(no_id));
    tokio::time::sleep(Duration::from_secs(7200)).await;
    assert!(rig.http.all().is_empty(), "a saved token is not used without an application id");
}

// ---- the token file ----

#[test]
fn token_file_round_trip_and_protection() {
    let dir = test_dir();
    let file = TokenFile::new(&dir);
    assert!(file.load().twitch.is_none(), "missing file: signed out");
    saved_session(&dir, "secret-access-token", "secret-refresh-token", HOURS_4);
    let saved = file.load().twitch.unwrap();
    assert_eq!(saved.access, "secret-access-token");
    assert_eq!(saved.refresh, "secret-refresh-token");
    assert_eq!(saved.expires_at_ms, NOW_MS + HOURS_4);
    assert!(!format!("{saved:?}").contains("secret"), "Debug never shows tokens");

    let raw = std::fs::read(file.path()).unwrap();
    let contains = |needle: &[u8]| raw.windows(needle.len()).any(|w| w == needle);
    #[cfg(windows)]
    {
        assert!(!contains(b"secret-access-token"), "DPAPI seals the tokens");
        assert!(!contains(b"streamer"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(contains(b"secret-access-token"));
        let mode = std::fs::metadata(file.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // Damaged or foreign files read as "signed out".
    let mut damaged = raw.clone();
    if let Some(last) = damaged.last_mut() {
        *last ^= 0xff;
    }
    for bytes in [damaged, b"not ours".to_vec(), Vec::new()] {
        std::fs::write(file.path(), bytes).unwrap();
        assert!(file.load().twitch.is_none());
    }
    file.remove();
    file.remove();
    assert!(!file.path().exists());
}

#[test]
fn ids_and_logins_are_checked() {
    use crate::twitch::{message_id, normalize_login};
    assert_eq!(message_id(&format!("tw:{UUID}")), Ok(UUID));
    assert_eq!(message_id(UUID), Ok(UUID));
    assert!(message_id("yt:abc").is_err());
    assert!(message_id("tw:").is_err());
    assert!(message_id("tw:a b").is_err());
    assert_eq!(normalize_login(" #Some_Chan "), Some("some_chan".into()));
    assert_eq!(normalize_login("@who"), Some("who".into()));
    assert_eq!(normalize_login("bad-name"), None);
    assert_eq!(normalize_login(""), None);
}

#[tokio::test(start_paused = true)]
async fn words_with_a_slash_become_calls() {
    let _lang = LANG.lock().await;
    i18n::set_lang(Lang::En);
    const RAIDS: &str = "https://api.twitch.tv/helix/raids";
    const RULES: &str = "https://api.twitch.tv/helix/chat/settings";
    let http = FakeHttp::new();
    let rig = signed_in_rig(http.clone()).await;
    let send = |channel: &'static str, text: &'static str| rig.accounts.send(Platform::Twitch, channel, text, None);
    http.on(Method::Post, RAIDS, seq(vec![Reply::json(200, json!({ "data": [{}] }))]));
    http.on(Method::Patch, RULES, seq(vec![Reply::json(200, json!({ "data": [{}] }))]));

    send("streamer", "/raid friend").await.unwrap();
    let raid = http.requests(Method::Post, RAIDS).pop().unwrap();
    assert!(raid.url.ends_with("?from_broadcaster_id=100&to_broadcaster_id=200"), "{}", raid.url);
    send("streamer", "/slow 10").await.unwrap();
    let rules = http.requests(Method::Patch, RULES).pop().unwrap();
    assert!(rules.url.ends_with("?broadcaster_id=100&moderator_id=100"), "{}", rules.url);
    assert_eq!(rules.body, r#"{"slow_mode":true,"slow_mode_wait_time":10}"#);

    assert_eq!(send("streamer", "/nonsense").await, Err(t!("Accounts.Error.NoSuchCommand", command = "/nonsense")));
    assert!(http.requests(Method::Post, CHAT).is_empty(), "none of it stands in the chat");

    // Signed in with an older version: Twitch wants more than this sign-in may do, and a new token does not help.
    let refused = json!({ "status": 401, "message": "Missing scope: channel:manage:raids" });
    http.on(Method::Post, RAIDS, seq(vec![Reply::json(401, refused)]));
    assert_eq!(send("streamer", "/raid friend").await, Err(t!("Accounts.Error.SignInAgain")));
    assert!(http.requests(Method::Post, TOKEN).is_empty());
}
