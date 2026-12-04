//! Message identity in a Twitch shared chat session.
//!
//! The program identifies a message by the id of the original (`source-id`), so the same message
//! heard through two rooms is one message. A moderator's `CLEARMSG`, however, names this room's
//! copy of it (`id`). [`Aliases`] remembers which id each copy was shown under, so the deletion
//! can find the message again.

use std::collections::{HashMap, VecDeque};

use streamchat_core::Selector;

use crate::interpret::message_id;
use crate::irc::Tags;

/// How many copies are remembered. A deletion that arrives later than this many messages after
/// the message itself is not worth keeping them for.
const MAX_ALIASES: usize = 2000;

/// Maps the id of this room's copy of a message to the id the message was shown under.
///
/// Only copies whose id differs from the shown one are stored, i.e. messages from partner
/// channels; everything else needs no translation.
#[derive(Debug, Default)]
pub struct Aliases {
    shown: HashMap<String, String>,
    /// Insertion order, oldest first, for forgetting.
    order: VecDeque<String>,
}

impl Aliases {
    /// Notes the ids of a `PRIVMSG` or `USERNOTICE` line.
    pub fn learn(&mut self, tags: &Tags) {
        let (Some(copy), Some(shown)) = (tags.non_empty("id"), message_id(tags)) else { return };
        if shown.strip_prefix("tw:") == Some(copy) {
            return;
        }
        if self.shown.insert(copy.to_string(), shown).is_none() {
            self.order.push_back(copy.to_string());
        }
        while self.order.len() > MAX_ALIASES {
            if let Some(oldest) = self.order.pop_front() {
                self.shown.remove(&oldest);
            }
        }
    }

    /// The selector of a deletion, rewritten to the id the message was shown under, if it was a
    /// copy of a message from a partner channel. Anything else comes back unchanged.
    pub fn resolve(&self, selector: Selector) -> Selector {
        match selector {
            Selector::Id { id } => {
                let shown = id.strip_prefix("tw:").and_then(|copy| self.shown.get(copy));
                Selector::Id { id: shown.cloned().unwrap_or(id) }
            }
            other => other,
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.shown.len()
    }
}
