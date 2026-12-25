//! Stream Chat accounts: signing in to a platform, and writing and moderating from the dock.
//!
//! [`Accounts`] is the one object the server talks to. It owns one module per platform; today
//! that is Twitch ([`twitch`]), signed in with the OAuth device-code flow (the person types a
//! short code on twitch.tv/activate, so no browser redirect or local web server is involved).
//! YouTube and Kick report `available: false` until they get modules of their own; callers
//! address every platform the same way, by [`Platform`], so adding one changes no caller.
//!
//! What it publishes is the `Accounts` object of the local API, through
//! [`Accounts::snapshot`] and the `on_change` callback. Tokens are kept in one file in the data
//! folder, sealed for the current Windows user (see the `token_file` module for the
//! details and for other systems), and never written to the log.
//!
//! Every error an action returns is a sentence in the user's language, ready to show.

mod form;
mod token_file;
pub mod twitch;

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};
use streamchat_core::Platform;
use streamchat_core::clock::Clock;
use streamchat_core::i18n::{self, Lang};
use streamchat_core::net::Http;
use streamchat_core::t;
use tokio::runtime::Handle;

use crate::twitch::TwitchAccount;

/// Registers this crate's translations. Call once at start-up.
pub fn register_locales() {
    i18n::register(Lang::En, include_str!("../locale/en-US.ini"));
    i18n::register(Lang::Ru, include_str!("../locale/ru-RU.ini"));
    i18n::register(Lang::Uk, include_str!("../locale/uk-UA.ini"));
}

/// Called with the full `Accounts` object whenever any part of it changes.
pub type OnChange = Arc<dyn Fn(Value) + Send + Sync>;

/// What [`Accounts::new`] needs.
pub struct AccountsOptions {
    pub http: Arc<dyn Http>,
    /// Background work (sign-in polling, token upkeep) is spawned here.
    pub rt: Handle,
    pub clock: Arc<dyn Clock>,
    /// The folder that holds the token file.
    pub dir: PathBuf,
    /// The Twitch application ("client") id. `None`: this build cannot sign in to Twitch.
    pub twitch_client_id: Option<String>,
    pub on_change: OnChange,
}

/// A moderation action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModAction {
    /// Delete one message (`message_id`).
    Delete,
    /// Silence a user for `seconds` (1 s to 14 days).
    Timeout,
    Ban,
    Unban,
}

/// A moderation request from the dock. Which fields matter depends on the action: `Delete`
/// needs `message_id`; the others need `user_id` or, failing that, `user_name`.
#[derive(Clone, Debug)]
pub struct Moderation {
    pub action: ModAction,
    pub platform: Platform,
    /// The channel login (Twitch).
    pub channel: String,
    /// In our format, `tw:<id>`.
    pub message_id: Option<String>,
    pub user_id: Option<String>,
    pub user_name: Option<String>,
    pub seconds: Option<u32>,
    pub reason: Option<String>,
}

/// The signed-in accounts of every platform.
pub struct Accounts {
    twitch: Arc<TwitchAccount>,
}

impl Accounts {
    /// Restores saved accounts and starts keeping them alive.
    pub fn new(options: AccountsOptions) -> Accounts {
        let AccountsOptions { http, rt, clock, dir, twitch_client_id, on_change } = options;
        let twitch_changed: twitch::OnChange = Arc::new(move |twitch| on_change(compose(twitch)));
        let twitch = TwitchAccount::new(twitch_client_id, http, rt, clock, &dir, twitch_changed);
        Accounts { twitch }
    }

    /// The `Accounts` object of the local API.
    pub fn snapshot(&self) -> Value {
        compose(self.twitch.snapshot())
    }

    /// Starts a Twitch sign-in, cancelling one in progress. Returns the `pending` object
    /// (`userCode`, `verifyUrl`, `expiresAt`) to show.
    pub async fn twitch_login(&self) -> Result<Value, String> {
        self.twitch.login().await
    }

    /// Signs out of Twitch and revokes the token (best effort).
    pub async fn twitch_logout(&self) -> Result<(), String> {
        self.twitch.logout().await
    }

    /// The Twitch channels (logins) the app is connected to; what the account may do in each
    /// appears in the snapshot once it is known.
    pub fn set_channels(&self, twitch_logins: Vec<String>) {
        self.twitch.set_channels(twitch_logins);
    }

    /// Writes `text` in `channel`, as a reply when `reply_to` names a message.
    pub async fn send(
        &self,
        platform: Platform,
        channel: &str,
        text: &str,
        reply_to: Option<&str>,
    ) -> Result<(), String> {
        match platform {
            Platform::Twitch => self.twitch.send(channel, text, reply_to).await,
            other => Err(not_available(other)),
        }
    }

    pub async fn moderate(&self, moderation: Moderation) -> Result<(), String> {
        match moderation.platform {
            Platform::Twitch => self.twitch.moderate(&moderation).await,
            other => Err(not_available(other)),
        }
    }

    /// Ends all background work. Also happens on drop.
    pub fn stop(&self) {
        self.twitch.stop();
    }
}

impl Drop for Accounts {
    fn drop(&mut self) {
        self.stop();
    }
}

fn compose(twitch: Value) -> Value {
    json!({
        "twitch": twitch,
        "youtube": { "available": false },
        "kick": { "available": false },
    })
}

fn not_available(platform: Platform) -> String {
    let name = match platform {
        Platform::Youtube => "YouTube",
        Platform::Twitch => "Twitch",
        Platform::Kick => "Kick",
    };
    t!("Accounts.Error.NotAvailable", platform = name)
}

#[cfg(test)]
mod tests;
