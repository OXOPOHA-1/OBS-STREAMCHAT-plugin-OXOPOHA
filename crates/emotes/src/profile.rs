//! The 7TV set named in the settings: a set link, an id, or a profile link whose bound set is used.
//!
//! A profile can change its active set on 7tv.app at any time, so it is asked again ten minutes
//! after a good answer and every minute after a bad one. The last answer is kept on disk so the
//! set is available at once after a restart.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use streamchat_core::t;

use crate::fetch::{FetchError, get_json};
use crate::links::{set_id_of, user_id_of};
use crate::sources::{SetSpec, linked_key, profile_url};
use crate::state::Inner;

const PROFILE_TTL_MS: u64 = 10 * 60 * 1000;
const PROFILE_RETRY_MS: u64 = 60 * 1000;
/// The tick that drives the checks is not exact; asking a second early is harmless.
const TICK_SLACK_MS: u64 = 1000;
const TIMEOUT: Duration = Duration::from_secs(20);

impl Inner {
    /// Applies the settings. Returns a message for the settings page when `link` is something
    /// that is neither an emote set, a 7TV profile nor empty.
    pub(crate) fn configure(self: &Arc<Self>, link: &str, youtube_on: bool) -> Option<String> {
        self.state.lock().youtube_on = youtube_on;
        let set = set_id_of(link);
        let user = if set.is_empty() { user_id_of(link) } else { String::new() };
        if !user.is_empty() {
            self.follow_profile(user);
            return None;
        }
        let value = link.trim();
        let warning = {
            let mut st = self.state.lock();
            st.profile = None;
            st.profile_job = None;
            if !value.is_empty() && set.is_empty() {
                if st.bad_link != value {
                    st.bad_link = value.to_string();
                    log::warn!(target: "emotes", "7TV set: cannot read the link (use 7tv.app/emote-sets/...)");
                }
                Some(t!("Emotes.Set.Unrecognized"))
            } else {
                None
            }
        };
        self.use_set(set);
        warning
    }

    fn follow_profile(self: &Arc<Self>, user: String) {
        let changed = {
            let mut st = self.state.lock();
            let changed = st.profile.as_deref() != Some(user.as_str());
            if changed {
                st.profile = Some(user.clone());
                st.profile_ok = false;
                st.profile_quiet = false;
                st.profile_set.clear();
            }
            changed
        };
        if changed {
            self.restore_profile_set(user);
        }
        self.resolve_profile(true);
    }

    /// Uses the set found for this profile last time, without waiting for 7tv.io.
    fn restore_profile_set(self: &Arc<Self>, user: String) {
        let Some(disk) = self.disk.clone() else { return };
        let this = self.clone();
        self.spawn(async move {
            let who = user.clone();
            let saved = this.blocking(move || disk.read_profile_set(&who)).await.flatten();
            let set = saved.map(|s| set_id_of(&s)).unwrap_or_default();
            if set.is_empty() {
                return;
            }
            {
                let mut st = this.state.lock();
                // A live answer that already arrived is newer than the file.
                if st.profile.as_deref() != Some(user.as_str()) || !st.profile_set.is_empty() {
                    return;
                }
                st.profile_set = set.clone();
            }
            this.use_set(set);
        });
    }

    /// Switches the linked set. The previous one is forgotten: its emotes stop being replaced.
    pub(crate) fn use_set(self: &Arc<Self>, id: String) {
        {
            let mut st = self.state.lock();
            if st.link_id == id {
                return;
            }
            if !st.link_id.is_empty() {
                let old = linked_key(&st.link_id);
                st.forget(&old);
            }
            st.link_id = id.clone();
        }
        self.load_linked();
        self.wake_live();
    }

    /// Loads the linked set, if there is one and any channel to use it in.
    pub(crate) fn load_linked(self: &Arc<Self>) {
        let now = self.now();
        let id = {
            let mut st = self.state.lock();
            if st.idle || st.link_id.is_empty() {
                return;
            }
            let id = st.link_id.clone();
            st.touch(&linked_key(&id), now);
            id
        };
        self.load_set(Arc::new(SetSpec::linked(&id)));
    }

    /// Asks 7TV which set the profile has active, unless that was done recently enough.
    /// `force` skips the wait (the settings were just saved).
    pub(crate) fn resolve_profile(self: &Arc<Self>, force: bool) {
        let now = self.now();
        let (user, serial) = {
            let mut st = self.state.lock();
            if st.idle {
                return;
            }
            let Some(user) = st.profile.clone() else { return };
            if st.profile_job.as_ref().is_some_and(|(_, u)| *u == user) {
                return;
            }
            let wait = if st.profile_ok { PROFILE_TTL_MS } else { PROFILE_RETRY_MS };
            let recent = st.profile_at.is_some_and(|t| now.saturating_sub(t) < wait - TICK_SLACK_MS);
            if !force && recent {
                return;
            }
            st.profile_at = Some(now);
            st.profile_serial += 1;
            let serial = st.profile_serial;
            st.profile_job = Some((serial, user.clone()));
            (user, serial)
        };
        let this = self.clone();
        self.spawn(async move {
            let answer = get_json(&*this.http, &profile_url(&user), TIMEOUT).await;
            this.profile_answered(&user, serial, answer);
            let mut st = this.state.lock();
            if st.profile_job.as_ref().is_some_and(|(s, _)| *s == serial) {
                st.profile_job = None;
            }
        });
    }

    fn profile_answered(self: &Arc<Self>, user: &str, serial: u64, answer: Result<Value, FetchError>) {
        {
            let st = self.state.lock();
            let current =
                st.profile_job.as_ref().is_some_and(|(s, _)| *s == serial) && st.profile.as_deref() == Some(user);
            if !current {
                return; // the link in the settings changed while asking
            }
        }
        match answer {
            Ok(profile) => self.profile_found(user, &profile),
            Err(e) => {
                let missing = matches!(e, FetchError::NotFound);
                let mut st = self.state.lock();
                // No connection: ask again in a minute. No such profile: do not nag every minute.
                st.profile_ok = missing;
                if !st.profile_quiet {
                    st.profile_quiet = true;
                    if missing {
                        log::warn!(target: "emotes", "7TV profile {user}: not found, check the link");
                    } else {
                        log::warn!(target: "emotes", "7TV profile {user}: not loaded ({e}), retrying in a minute");
                    }
                }
            }
        }
    }

    fn profile_found(self: &Arc<Self>, user: &str, profile: &Value) {
        let set = bound_set(profile);
        let (quiet, changed) = {
            let mut st = self.state.lock();
            let quiet = st.profile_quiet;
            st.profile_ok = true;
            st.profile_quiet = true;
            let changed = !set.is_empty() && set != st.profile_set;
            if changed {
                st.profile_set = set.clone();
            }
            (quiet, changed)
        };
        if set.is_empty() {
            if !quiet {
                log::warn!(target: "emotes", "7TV profile {user}: no emote set is bound to it");
            }
            return;
        }
        if changed && let Some(disk) = self.disk.clone() {
            let (user, set) = (user.to_string(), set.clone());
            let this = self.clone();
            self.spawn(async move {
                this.blocking(move || disk.write_profile_set(&user, &set)).await;
            });
        }
        self.use_set(set);
    }
}

/// The set a 7TV profile uses for chat: the one bound to Kick, else YouTube, else Twitch, else
/// any connection that has one. Empty when none has.
fn bound_set(profile: &Value) -> String {
    let connections: &[Value] = profile.get("connections").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let set_of = |c: &Value| c.get("emote_set_id").and_then(Value::as_str).map(set_id_of).filter(|s| !s.is_empty());
    let on = |platform: &str| {
        connections.iter().filter(|c| c.get("platform").and_then(Value::as_str) == Some(platform)).find_map(&set_of)
    };
    ["KICK", "YOUTUBE", "TWITCH"]
        .into_iter()
        .find_map(on)
        .or_else(|| connections.iter().find_map(set_of))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const A: &str = "01AAAAAAAAAAAAAAAAAAAAAAAA";
    const B: &str = "01BBBBBBBBBBBBBBBBBBBBBBBB";
    const C: &str = "01CCCCCCCCCCCCCCCCCCCCCCCC";

    #[test]
    fn the_bound_set_prefers_kick_then_youtube_then_twitch() {
        let p = json!({ "connections": [
            { "platform": "TWITCH", "emote_set_id": A },
            { "platform": "YOUTUBE", "emote_set_id": B },
            { "platform": "KICK", "emote_set_id": C },
        ]});
        assert_eq!(bound_set(&p), C);
        let p = json!({ "connections": [
            { "platform": "TWITCH", "emote_set_id": A },
            { "platform": "YOUTUBE", "emote_set_id": B },
            { "platform": "KICK", "emote_set_id": null },
        ]});
        assert_eq!(bound_set(&p), B);
        let p = json!({ "connections": [{ "platform": "DISCORD", "emote_set_id": A }, { "platform": "TWITCH" }] });
        assert_eq!(bound_set(&p), A);
        assert_eq!(bound_set(&json!({ "connections": [] })), "");
        assert_eq!(bound_set(&json!({})), "");
    }
}
