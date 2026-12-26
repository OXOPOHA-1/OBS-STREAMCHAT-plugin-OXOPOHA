//! What is written with a `/` in front. Twitch's own page turns such words into calls of the API; a message
//! sent through the API would stand in the chat as it was typed, so the same is done here.

use std::sync::Arc;

use serde_json::{Value, json};
use streamchat_core::net::{Method, Request};
use streamchat_core::{Platform, t};

use super::errors::{Attempt, CallError};
use super::{HELIX, MAX_MESSAGE_CHARS, TwitchAccount, normalize_login};
use crate::{ModAction, Moderation, form};

/// What Twitch takes when no time is named.
const TIMEOUT: u32 = 600;
const SLOW: u32 = 30;

#[derive(Debug, PartialEq)]
pub(super) enum Command {
    /// `None`: the one that is about to start is called off.
    Raid(Option<String>),
    Shoutout(String),
    Announce(String),
    Moderate(ModAction, String, Option<u32>, Option<String>),
    /// All messages are taken away.
    Clear,
    /// A change of the rules of the chat, as the API takes it.
    Rules(Value),
}

/// What a text means. `None`: it is an ordinary message. An error says how the command is written.
pub(super) fn read(text: &str) -> Option<Result<Command, String>> {
    let line = text.strip_prefix('/')?;
    let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let (word, rest) = (word.to_ascii_lowercase(), rest.trim());
    // Words about oneself in italics are a message like any other.
    if word == "me" {
        return None;
    }
    let usage = |how: &str| t!("Accounts.Error.CommandUsage", usage = format!("/{word} {how}"));
    let (first, after) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let person = |how: &str| match first.trim_start_matches('@') {
        "" => Err(usage(how)),
        name => Ok(name.to_string()),
    };
    let after = after.trim();
    let reason = |s: &str| Some(s.trim().to_string()).filter(|s| !s.is_empty());
    let nick = t!("Accounts.Command.Nick");
    let on = |key: &str| Ok(Command::Rules(json!({ key: true })));
    let off = |key: &str| Ok(Command::Rules(json!({ key: false })));
    Some(match word.as_str() {
        "raid" => person(&nick).map(|name| Command::Raid(Some(name))),
        "unraid" => Ok(Command::Raid(None)),
        "shoutout" => person(&nick).map(Command::Shoutout),
        "announce" if rest.is_empty() => Err(usage(&t!("Accounts.Command.Text"))),
        "announce" => Ok(Command::Announce(rest.to_string())),
        "ban" => person(&nick).map(|name| Command::Moderate(ModAction::Ban, name, None, reason(after))),
        "unban" | "untimeout" => person(&nick).map(|name| Command::Moderate(ModAction::Unban, name, None, None)),
        "timeout" => person(&nick).map(|name| {
            let (time, why) = after.split_once(char::is_whitespace).unwrap_or((after, ""));
            let (secs, why) = match seconds(time) {
                Some(secs) => (secs, why),
                None => (TIMEOUT, after),
            };
            Command::Moderate(ModAction::Timeout, name, Some(secs), reason(why))
        }),
        "clear" => Ok(Command::Clear),
        "slow" => {
            let secs = seconds(first).unwrap_or(SLOW).clamp(3, 120);
            Ok(Command::Rules(json!({ "slow_mode": true, "slow_mode_wait_time": secs })))
        }
        "slowoff" => off("slow_mode"),
        // A bare number counts minutes here.
        "followers" => {
            let minutes = first.parse().ok().or_else(|| seconds(first).map(|s| s / 60)).unwrap_or(0).min(129_600);
            Ok(Command::Rules(json!({ "follower_mode": true, "follower_mode_duration": minutes })))
        }
        "followersoff" => off("follower_mode"),
        "subscribers" => on("subscriber_mode"),
        "subscribersoff" => off("subscriber_mode"),
        "emoteonly" => on("emote_mode"),
        "emoteonlyoff" => off("emote_mode"),
        "uniquechat" => on("unique_chat_mode"),
        "uniquechatoff" => off("unique_chat_mode"),
        _ => Err(t!("Accounts.Error.NoSuchCommand", command = format!("/{word}"))),
    })
}

/// "90", "90s", "10m", "2h", "1d", "1w".
fn seconds(text: &str) -> Option<u32> {
    let digits = text.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let times = match text[digits.len()..].to_ascii_lowercase().as_str() {
        "" | "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        "w" => 604_800,
        _ => return None,
    };
    digits.parse::<u32>().ok()?.checked_mul(times)
}

impl TwitchAccount {
    /// Does what the command in `channel` (a login) says.
    pub(super) async fn command(self: &Arc<Self>, channel: &str, command: Command) -> Result<(), String> {
        if let Command::Moderate(action, name, seconds, reason) = command {
            let moderation = Moderation {
                action,
                platform: Platform::Twitch,
                channel: channel.to_string(),
                message_id: None,
                user_id: None,
                user_name: Some(name),
                seconds,
                reason,
            };
            return self.moderate_now(&moderation).await;
        }
        let user = match &command {
            Command::Raid(Some(name)) | Command::Shoutout(name) => name.as_str(),
            _ => "",
        };
        let say = |e: &CallError| self.say(e, Attempt::Command, channel, user);
        let me = self.me().map_err(|e| say(&e))?;
        if self.may_moderate(channel) == Some(false) {
            return Err(t!("Accounts.Error.NoModRight", channel = channel));
        }
        let here = self.broadcaster_id(channel).await?;
        let there = match normalize_login(user) {
            Some(login) => {
                let found = self.user_ids(std::slice::from_ref(&login)).await.map_err(|e| say(&e))?;
                found.get(&login).cloned().ok_or_else(|| t!("Accounts.Error.UserNotFound", user = user))?
            }
            None if user.is_empty() => String::new(),
            None => return Err(t!("Accounts.Error.UserNotFound", user = user)),
        };
        let both = [("broadcaster_id", here.as_str()), ("moderator_id", me.as_str())];
        let at = |path: &str, pairs: &[(&str, &str)]| form::with_query(&format!("{HELIX}/{path}"), pairs);
        let request = match &command {
            Command::Raid(_) if here != me => return Err(t!("Accounts.Error.OnlyOwnChannel")),
            Command::Raid(Some(_)) => Request::post(
                at("raids", &[("from_broadcaster_id", here.as_str()), ("to_broadcaster_id", there.as_str())]),
                Vec::new(),
            ),
            Command::Raid(None) => Request::get(at("raids", &both[..1])).method(Method::Delete),
            Command::Shoutout(_) => {
                let pairs = [
                    ("from_broadcaster_id", here.as_str()),
                    ("to_broadcaster_id", there.as_str()),
                    ("moderator_id", me.as_str()),
                ];
                Request::post(at("chat/shoutouts", &pairs), Vec::new())
            }
            Command::Announce(text) if text.chars().count() > MAX_MESSAGE_CHARS => {
                return Err(t!("Accounts.Error.TooLong", max = MAX_MESSAGE_CHARS));
            }
            Command::Announce(text) => Request::post_json(at("chat/announcements", &both), &json!({ "message": text })),
            Command::Clear => Request::get(at("moderation/chat", &both)).method(Method::Delete),
            Command::Rules(rules) => Request::post_json(at("chat/settings", &both), rules).method(Method::Patch),
            Command::Moderate(..) => return Ok(()),
        };
        let resp = self.helix(|| request.clone()).await.map_err(|e| say(&e))?;
        if resp.ok() { Ok(()) } else { Err(say(&CallError::from_response(&resp))) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_read_as_twitch_writes_them() {
        let ok = |text: &str| read(text).unwrap().unwrap();
        assert_eq!(ok("/raid @Friend"), Command::Raid(Some("Friend".into())));
        assert_eq!(ok("/RAID friend now"), Command::Raid(Some("friend".into())));
        assert_eq!(ok("/unraid"), Command::Raid(None));
        assert_eq!(ok("/announce  hello  there "), Command::Announce("hello  there".into()));
        let timeout = |secs, why: Option<&str>| {
            Command::Moderate(ModAction::Timeout, "ann".into(), Some(secs), why.map(Into::into))
        };
        assert_eq!(ok("/timeout ann"), timeout(600, None));
        assert_eq!(ok("/timeout ann 10m too loud"), timeout(600, Some("too loud")));
        assert_eq!(ok("/timeout ann 30"), timeout(30, None));
        assert_eq!(ok("/timeout ann too loud"), timeout(600, Some("too loud")));
        assert_eq!(ok("/slow 500"), Command::Rules(json!({ "slow_mode": true, "slow_mode_wait_time": 120 })));
        assert_eq!(ok("/followers 10"), Command::Rules(json!({ "follower_mode": true, "follower_mode_duration": 10 })));
        assert_eq!(
            ok("/followers 2h"),
            Command::Rules(json!({ "follower_mode": true, "follower_mode_duration": 120 }))
        );
        assert_eq!(ok("/emoteonlyoff"), Command::Rules(json!({ "emote_mode": false })));
        // A time that no number holds is no time.
        assert_eq!(ok("/timeout ann 99999999w"), timeout(600, Some("99999999w")));

        assert!(read("hello /raid").is_none() && read("/me waves").is_none() && read("").is_none());
        for wrong in ["/raid", "/raid @", "/ban", "/announce ", "/", "/nonsense", "/я"] {
            assert!(read(wrong).unwrap().is_err(), "{wrong}");
        }
    }
}
