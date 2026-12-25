//! Community gifts: one viewer gives subscriptions to many.
//!
//! Twitch announces such a gift once (`submysterygift`, "gifts 50 subs") and then sends a
//! `subgift` notice for every single recipient. The announcement is what the chat shows; fifty more
//! lines would push everybody's messages off the screen.

use std::collections::VecDeque;

use crate::interpret::notice_kind;
use crate::irc::Tags;

/// How many announced gifts are remembered. Their notices follow within seconds.
const MAX_GIFTS: usize = 50;
/// The hash of nothing, which Twitch sends as `msg-param-origin-id` when there is no origin.
const NO_ORIGIN: &str = "da 39 a3 ee";

/// The community gifts announced lately, by id.
#[derive(Debug, Default)]
pub struct CommunityGifts(VecDeque<String>);

impl CommunityGifts {
    /// Looks at a `USERNOTICE` line; `true` when it is one share of a gift already announced.
    pub fn is_share(&mut self, tags: &Tags) -> bool {
        let gift = tags.non_empty("msg-param-community-gift-id");
        let origin = tags.non_empty("msg-param-origin-id").filter(|id| !id.starts_with(NO_ORIGIN));
        match notice_kind(tags) {
            "submysterygift" => {
                if let Some(id) = gift.or(origin) {
                    self.0.push_back(id.to_string());
                    if self.0.len() > MAX_GIFTS {
                        self.0.pop_front();
                    }
                }
                false
            }
            "subgift" => [gift, origin].into_iter().flatten().any(|id| self.0.iter().any(|known| known == id)),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::irc::parse_line;

    fn share(gifts: &mut CommunityGifts, tags: &str) -> bool {
        gifts.is_share(&parse_line(&format!("@{tags} :tmi.twitch.tv USERNOTICE #somechan")).tags)
    }

    #[test]
    fn shares_are_known_by_either_id() {
        let mut g = CommunityGifts::default();
        assert!(!share(&mut g, "msg-id=subgift;msg-param-community-gift-id=1"), "not announced: a gift of its own");
        assert!(!share(&mut g, "msg-id=submysterygift;msg-param-community-gift-id=1;msg-param-origin-id=ab"));
        assert!(share(&mut g, "msg-id=subgift;msg-param-community-gift-id=1;msg-param-origin-id=cd"));
        assert!(!share(&mut g, "msg-id=subgift;msg-param-community-gift-id=2"));
        // Older notices have only the origin.
        assert!(!share(&mut g, "msg-id=submysterygift;msg-param-origin-id=ef"));
        assert!(share(&mut g, "msg-id=subgift;msg-param-origin-id=ef"));
        // As a partner's channel announces them in a shared chat.
        assert!(!share(&mut g, "msg-id=sharedchatnotice;source-msg-id=submysterygift;msg-param-community-gift-id=3"));
        assert!(share(&mut g, "msg-id=sharedchatnotice;source-msg-id=subgift;msg-param-community-gift-id=3"));
        assert!(!share(&mut g, "msg-id=sub;msg-param-community-gift-id=1"));
    }

    #[test]
    fn an_empty_origin_connects_nothing_and_the_memory_is_bounded() {
        let mut g = CommunityGifts::default();
        assert!(!share(&mut g, r"msg-id=submysterygift;msg-param-origin-id=da\s39\sa3\see\s5e\s6b"));
        assert!(!share(&mut g, r"msg-id=subgift;msg-param-origin-id=da\s39\sa3\see\s5e\s6b"));
        for i in 0..=MAX_GIFTS {
            share(&mut g, &format!("msg-id=submysterygift;msg-param-community-gift-id={i}"));
        }
        assert_eq!(g.0.len(), MAX_GIFTS);
        assert!(!share(&mut g, "msg-id=subgift;msg-param-community-gift-id=0"), "the oldest is forgotten");
        assert!(share(&mut g, "msg-id=subgift;msg-param-community-gift-id=1"));
    }
}
