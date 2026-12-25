//! The same message from many people: counted instead of shown again and again.

use std::collections::HashMap;

use streamchat_core::model::Message;

/// Different texts remembered at once. More than a busy chat writes within the usual window.
const REMEMBERED: usize = 2000;

/// What the streamer wants to happen to repeats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    /// Like any other message.
    Show,
    /// Counted on a card of their own next to the chat.
    Count,
    /// Only the first one is seen.
    Hide,
    /// Counted in the first message, which takes over the contents of the newest.
    Row,
}

impl Mode {
    pub(super) fn parse(name: &str) -> Mode {
        match name {
            "count" => Mode::Count,
            "hide" => Mode::Hide,
            "row" => Mode::Row,
            _ => Mode::Show,
        }
    }
}

/// One text and how often it came.
#[derive(Clone, Debug)]
pub(super) struct Group {
    pub(super) count: u32,
    /// When the last of them came.
    pub(super) last: f64,
    /// The message that stands for all of them on stream. Once a moderator takes it away, the
    /// text is as good as new.
    pub(super) face: String,
    /// [`Mode::Row`]: the message in the chat that counts.
    pub(super) row: u64,
}

/// What a message is compared by; nothing for those that always stand on their own.
pub(super) fn key(m: &Message) -> Option<&str> {
    if m.event.is_some() || m.test { None } else { m.rk.as_deref().filter(|k| !k.is_empty()) }
}

#[derive(Default)]
pub(super) struct Groups {
    map: HashMap<String, Group>,
}

impl Groups {
    /// The group a message with this key belongs to when it comes `at` this time.
    pub(super) fn open(&mut self, key: &str, at: f64, window: f64) -> Option<&mut Group> {
        self.map.get_mut(key).filter(|g| at - g.last < window)
    }

    pub(super) fn start(&mut self, key: &str, group: Group, window: f64) {
        if self.map.len() >= REMEMBERED {
            self.make_room(group.last, window);
        }
        self.map.insert(key.to_string(), group);
    }

    /// Forgets what is too old to be repeated, and at least a quarter of all.
    fn make_room(&mut self, now: f64, window: f64) {
        self.map.retain(|_, g| now - g.last < window);
        let spare = self.map.len().saturating_sub(REMEMBERED * 3 / 4);
        if spare > 0 {
            let mut ages: Vec<f64> = self.map.values().map(|g| g.last).collect();
            let (_, limit, _) = ages.select_nth_unstable_by(spare - 1, f64::total_cmp);
            let limit = *limit;
            self.map.retain(|_, g| g.last > limit);
        }
    }

    pub(super) fn remove(&mut self, key: &str) -> Option<Group> {
        self.map.remove(key)
    }

    /// Forgets the text of a message that was taken away, if it is the one that stood for it.
    pub(super) fn lost(&mut self, m: &Message) {
        if let Some(k) = key(m)
            && self.map.get(k).is_some_and(|g| g.face == m.id)
        {
            self.map.remove(k);
        }
    }

    pub(super) fn clear(&mut self) {
        self.map.clear();
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.map.len()
    }
}

/// How big a combo has become, 1 to 4.
pub(super) fn tier(count: u32) -> u8 {
    match count {
        0..=4 => 1,
        5..=9 => 2,
        10..=24 => 3,
        _ => 4,
    }
}
