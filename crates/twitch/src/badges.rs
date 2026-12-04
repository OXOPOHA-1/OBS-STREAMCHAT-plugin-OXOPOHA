//! Twitch badges as the pages know them.

use streamchat_core::{Badge, t};

use crate::irc::Tags;

/// Badges for a message, in the order Twitch lists them.
///
/// `lead_moderator` is shown as a moderator: Twitch sends it *instead of* `moderator`. When the
/// `mod` tag says the user can moderate but no badge we know says so, a moderator badge is added
/// in front, because the rest of the program decides privileges from badges alone.
pub fn badges(tags: &Tags) -> Vec<Badge> {
    let months = subscriber_months(tags.get("badge-info").unwrap_or(""));
    let mut out = Vec::new();
    for entry in tags.get("badges").unwrap_or("").split(',') {
        let name = entry.split('/').next().unwrap_or("");
        let badge = match name {
            "broadcaster" => Badge::new("broadcaster", t!("Twitch.Badge.Broadcaster")),
            "moderator" => Badge::new("moderator", t!("Twitch.Badge.Moderator")),
            "lead_moderator" => Badge::new("moderator", t!("Twitch.Badge.LeadModerator")),
            "vip" => Badge::new("vip", t!("Twitch.Badge.Vip")),
            "subscriber" => Badge::new(
                "subscriber",
                match months {
                    Some(m) => t!("Twitch.Badge.SubscriberMonths", months = m),
                    None => t!("Twitch.Badge.Subscriber"),
                },
            ),
            "founder" => Badge::new("founder", t!("Twitch.Badge.Founder")),
            "partner" => Badge::new("verified", t!("Twitch.Badge.Partner")),
            "staff" | "admin" => Badge::new("staff", t!("Twitch.Badge.Staff")),
            _ => continue,
        };
        out.push(badge);
    }
    let privileged = out.iter().any(|b| b.kind == "moderator" || b.kind == "broadcaster");
    if tags.get("mod") == Some("1") && !privileged {
        out.insert(0, Badge::new("moderator", t!("Twitch.Badge.Moderator")));
    }
    out
}

/// How many months the user has subscribed, from `badge-info=subscriber/8` (or `founder/8`).
fn subscriber_months(badge_info: &str) -> Option<&str> {
    badge_info.split(',').find_map(|entry| {
        let (name, value) = entry.split_once('/')?;
        if name != "subscriber" && name != "founder" {
            return None;
        }
        let digits = value.len() - value.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        value.get(..digits).filter(|d| !d.is_empty())
    })
}
