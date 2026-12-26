//! [`Chat`]: takes the events and keeps the list.
//!
//! Three lists make up what can be seen: the messages, the cards of the combos and the message on
//! screen. Next to each public entry stands what is needed to make it again when a setting
//! changes. `recent` remembers the last messages whether they are shown or not, so that they can
//! come back when somebody is no longer hidden.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::Value;
use streamchat_core::model::Message;
use streamchat_rules::cleaner::Cleaned;

use super::filters::{Filters, names};
use super::make::{Verdict, View, emotes, sample};
use super::repeats::{self, Group, Groups, Mode, tier};
use super::who::Who;
use super::{Combo, Gone, Now, Options, Picture, Spot, Standing};

/// How many of the messages that were pushed out are remembered.
const PUSHED: usize = 320;

/// Messages remembered, shown or not.
const RECENT: usize = 400;
/// The most that can stand at once.
const MOST: usize = 300;
/// Ids remembered to recognise a message that comes twice.
const SEEN: usize = 3000;
/// Cards of combos at once.
const CARDS: usize = 2;
/// Even a message that came late is seen for this long, ms.
const GLIMPSE: Now = 800.0;
/// The engine says when the message on screen has to go. This much later it goes by itself, in
/// case that was lost, ms.
const SPOT_GRACE: Now = 1500.0;
/// After a lost connection, messages older than this just stand there: nobody wants to see a
/// minute of chat fly in at once, ms.
const NEWS: Now = 10_000.0;
/// What is kept for somebody who never asks for it.
const GONE_KEPT: usize = 10_000;
const EMOTES_KEPT: usize = 300;

/// The place in the order of arrival: the time, and a number for messages of the same millisecond.
type Place = (u64, u64);

/// A message that came, shown or not.
struct Kept {
    message: Arc<Message>,
    place: Place,
    verdict: Verdict,
    /// Taken off the stream by the streamer, who may change their mind.
    hidden: bool,
}

/// What stands behind an entry of `standing`.
struct Behind {
    message: Arc<Message>,
    verdict: Verdict,
    /// When this message came.
    came: Place,
    /// Where it stands. Earlier than `came` when it took the place of the one it repeats.
    place: Place,
    /// Since when it is to be seen.
    placed: Now,
    until: Now,
    sample: bool,
}

/// What stands behind an entry of `combos`.
struct Card {
    message: Arc<Message>,
    group: String,
}

/// The message the engine wants on screen.
struct Chosen {
    message: Arc<Message>,
    until: Now,
}

/// A message that is to stand, as worked out anew from everything that is known.
struct Wanted {
    message: Arc<Message>,
    verdict: Verdict,
    came: Place,
    place: Place,
    count: u32,
    sample: bool,
}

/// The chat on stream: which messages are there right now, and why others are not.
///
/// It is told everything that happens with [`Chat::event`] and what time it is with
/// [`Chat::tick`]; the time is the one the messages carry, milliseconds since 1970. Then
/// [`Chat::standing`], [`Chat::combos`] and [`Chat::spot`] say what is to be seen. All keys come
/// from one counter: no two things ever have the same one.
pub struct Chat {
    view: View,
    max: usize,
    life: Now,
    combo_time: Now,

    seen: HashSet<Arc<str>>,
    seen_order: VecDeque<Arc<str>>,
    recent: VecDeque<Kept>,
    last_place: Place,
    /// It has been given a history: what comes later is new.
    opened: bool,

    standing: Vec<Standing>,
    behind: Vec<Behind>,
    samples: Vec<Arc<Message>>,

    groups: Groups,
    /// How repeats were treated when `groups` was made.
    grouped: Mode,
    combos: Vec<Combo>,
    cards: Vec<Card>,

    chosen: Option<Chosen>,
    spot: Option<Spot>,

    gone: Vec<(u64, Gone)>,
    /// What newer messages have pushed out, the newest last. It may still be on its way across the picture, and a
    /// moderator can take it away from there.
    pushed: VecDeque<(u64, Arc<Message>)>,
    emotes: Vec<Picture>,
    keys: u64,
    changes: u64,
    /// When the next thing disappears by itself.
    next: Now,
}

impl Default for Chat {
    fn default() -> Chat {
        Chat::new()
    }
}

impl Chat {
    pub fn new() -> Chat {
        let filters = Filters::new(Value::Null, Vec::new());
        Chat {
            grouped: filters.repeats,
            view: View { options: Options::default(), filters, zone: 0 },
            max: 30,
            life: Now::INFINITY,
            combo_time: 6000.0,
            seen: HashSet::new(),
            seen_order: VecDeque::new(),
            recent: VecDeque::new(),
            last_place: (0, 0),
            opened: false,
            standing: Vec::new(),
            behind: Vec::new(),
            samples: Vec::new(),
            groups: Groups::default(),
            combos: Vec::new(),
            cards: Vec::new(),
            chosen: None,
            spot: None,
            gone: Vec::new(),
            pushed: VecDeque::new(),
            emotes: Vec::new(),
            keys: 0,
            changes: 0,
            next: Now::INFINITY,
        }
    }

    // ---- settings

    /// `init` and `settings` bring options, too; the last word counts.
    pub fn set_options(&mut self, options: Options, now: Now) {
        if options != self.view.options {
            self.view.options = options;
            self.rebuild(now, true, None);
        }
    }

    pub fn options(&self) -> &Options {
        &self.view.options
    }

    /// At most `max` messages (1 to 300), each for `life` ms (0: until newer ones push it out). A
    /// combo card stays for `combo` ms after its last repeat.
    pub fn set_limits(&mut self, max: usize, life: Now, combo: Now, now: Now) {
        let max = max.clamp(1, MOST);
        let life = if life > 0.0 { life } else { Now::INFINITY };
        let combo = combo.max(1.0);
        if combo != self.combo_time {
            self.combo_time = combo;
            self.combos.iter_mut().for_each(|c| c.until = c.hit + combo);
            self.changes += 1;
        }
        if (max, life) != (self.max, self.life) {
            (self.max, self.life) = (max, life);
            self.rebuild(now, false, None);
        }
        self.settle(now);
    }

    /// How many minutes the local time is ahead of UTC, for the time next to a message.
    pub fn set_zone(&mut self, minutes: i32, now: Now) {
        if minutes != self.view.zone {
            self.view.zone = minutes;
            self.rebuild(now, true, None);
        }
    }

    /// Messages that stand there for as long as there are no real ones, for a preview. They are
    /// shown whatever the options say, and never count as anybody's. None: no preview.
    pub fn set_samples(&mut self, samples: Vec<Message>, now: Now) {
        self.samples = samples.into_iter().enumerate().map(|(i, m)| sample(m, i, now)).collect();
        self.rebuild(now, true, None);
    }

    fn set_filters(&mut self, source: Value, me: Vec<String>, now: Now) {
        if self.adopt_filters(source, me) {
            self.rebuild(now, true, None);
        }
    }

    /// Returns whether the messages have to be looked at again.
    fn adopt_filters(&mut self, source: Value, me: Vec<String>) -> bool {
        if self.view.filters.same_as(&source, &me) {
            self.view.filters.me = me;
            return false;
        }
        self.view.filters = Filters::new(source, me);
        for kept in &mut self.recent {
            kept.verdict = Verdict::of(&self.view.clean(&kept.message));
        }
        for behind in &mut self.behind {
            behind.verdict = Verdict::of(&self.view.clean(&behind.message));
        }
        true
    }

    // ---- what happens

    /// One event of the hub. Unknown ones and nonsense change nothing.
    pub fn event(&mut self, name: &str, data: &Value, now: Now) {
        match name {
            "msg" => {
                if let Ok(message) = Message::deserialize(data) {
                    self.arrive(message, now);
                }
            }
            "init" => self.init(data, now),
            "del" => {
                if let Some(who) = Who::of(data) {
                    self.delete(&who);
                }
            }
            "clear" => {
                if let Some(who) = Who::in_channel(data) {
                    self.delete(&who);
                }
            }
            "clear-all" => self.clear(),
            "hide" => self.hide(data, now),
            "feature" => self.choose(data, now),
            "filters" if data["filters"].is_object() => {
                let me = self.view.filters.me.clone();
                self.set_filters(data["filters"].clone(), me, now);
            }
            "me" => self.set_filters(self.view.filters.source.clone(), names(&data["me"]), now),
            "settings" if data["settings"].is_object() => self.set_options(Options::read(&data["settings"]), now),
            _ => return,
        }
        self.settle(now);
    }

    /// The first `init` fills the chat. A later one comes after a lost connection: what stands
    /// stays, what is new arrives, and what moderators took away meanwhile is missing from the
    /// history and goes.
    fn init(&mut self, data: &Value, now: Now) {
        let mut changed = false;
        if data["settings"].is_object() {
            let options = Options::read(&data["settings"]);
            changed = options != self.view.options;
            self.view.options = options;
        }
        let filters = if data["filters"].is_object() { &data["filters"] } else { &self.view.filters.source };
        let me = if data["me"].is_array() { names(&data["me"]) } else { self.view.filters.me.clone() };
        changed |= self.adopt_filters(filters.clone(), me);

        let list = data["history"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let history: Vec<Message> = list.iter().filter_map(|m| Message::deserialize(m).ok()).collect();
        self.forget_missing(&history);
        let last = self.opened.then_some(self.last_place);
        for message in history {
            self.recall(message, now);
        }
        self.opened = true;
        self.trim_recent();
        self.rebuild(now, changed, last);
        if !data["featured"].is_null() {
            self.choose(&data["featured"], now);
        }
    }

    /// The history holds the last messages without a gap. One that is not there although an older
    /// one is, was deleted or hidden. What was hidden before is never there and may still come back.
    fn forget_missing(&mut self, history: &[Message]) {
        let Some(oldest) = history.iter().map(|m| m.ts).min() else { return };
        let hidden = self.recent.iter().filter(|k| k.hidden).map(|k| k.message.id.clone());
        let known: HashSet<String> = history.iter().map(|m| m.id.clone()).chain(hidden).collect();
        self.take_away(|m| !m.test && m.ts > oldest && !known.contains(&m.id));
    }

    /// A message of the history.
    fn recall(&mut self, mut message: Message, now: Now) {
        let hidden = message.hidden;
        if self.remember(&message.id) {
            stamp(&mut message, now);
            let came = (message.ts, self.last_place.1 + 1);
            self.last_place = (self.last_place.0.max(came.0), came.1);
            let verdict = Verdict::of(&self.view.clean(&message));
            let at = self.recent.partition_point(|k| k.place < came);
            self.recent.insert(at, Kept { message: Arc::new(message), place: came, verdict, hidden });
        } else if let Some(kept) = self.recent.iter_mut().rev().find(|k| k.message.id == message.id) {
            kept.hidden = hidden;
        }
    }

    /// A message somebody just wrote.
    fn arrive(&mut self, mut message: Message, now: Now) {
        if !self.remember(&message.id) {
            return;
        }
        stamp(&mut message, now);
        let place = (message.ts.max(self.last_place.0), self.last_place.1 + 1);
        self.last_place = place;
        let message = Arc::new(message);
        let cleaned = self.view.clean(&message);
        let verdict = Verdict::of(&cleaned);
        let hidden = message.hidden;
        self.recent.push_back(Kept { message: message.clone(), place, verdict, hidden });
        self.trim_recent();
        if hidden || !self.view.allows(&message, verdict) || self.end_of(&message, Now::NEG_INFINITY) < now {
            return;
        }
        self.keep_emotes(&message, &cleaned);
        self.drop_samples();
        if self.is_repeat(&message, &cleaned, now) {
            return;
        }
        let behind = Behind {
            until: self.end_of(&message, now),
            message,
            verdict,
            came: place,
            place,
            placed: now,
            sample: false,
        };
        self.stand(behind, &cleaned, now);
    }

    /// Puts it at the end of the chat.
    fn stand(&mut self, behind: Behind, cleaned: &Cleaned, now: Now) {
        let key = self.new_key();
        let line = Arc::new(self.view.line(&behind.message, cleaned, false));
        if let Some(group) = repeats::key(&behind.message).filter(|_| self.grouped != Mode::Show) {
            let first = Group { count: 1, last: behind.message.ts as Now, face: behind.message.id.clone(), row: key };
            self.groups.start(group, first, self.view.filters.window);
        }
        self.standing.push(Standing { key, line, since: now, old: false, sample: false, count: 1, version: 0 });
        self.behind.push(behind);
        self.changes += 1;
        if self.standing.len() > self.max {
            self.leave(0, Gone::Pushed);
        }
    }

    // ---- repeats

    /// Counts a message that somebody wrote before. Returns false for one that has to stand by
    /// itself.
    fn is_repeat(&mut self, message: &Arc<Message>, cleaned: &Cleaned, now: Now) -> bool {
        let mode = self.grouped;
        let Some(key) = repeats::key(message).filter(|_| mode != Mode::Show) else { return false };
        let at = message.ts as Now;
        let Some(group) = self.groups.open(key, at, self.view.filters.window) else { return false };
        let row = self.standing.iter().position(|s| s.key == group.row);
        if mode == Mode::Row && row.is_none() {
            return false;
        }
        group.count = group.count.saturating_add(1);
        group.last = at;
        let count = group.count;
        match (mode, row) {
            (Mode::Row, Some(row)) => {
                group.face.clone_from(&message.id);
                self.repeat_row(row, message, cleaned, count, now);
            }
            (Mode::Count, _) => self.repeat_card(key, message, cleaned, count, now),
            _ => {}
        }
        true
    }

    /// The newest one takes over the place of the first: a picture that was changed during the
    /// stream is seen at once.
    fn repeat_row(&mut self, at: usize, message: &Arc<Message>, cleaned: &Cleaned, count: u32, now: Now) {
        let until = self.end_of(message, now);
        let behind = &mut self.behind[at];
        behind.message = message.clone();
        behind.verdict = Verdict::of(cleaned);
        behind.came = self.last_place;
        behind.placed = now;
        behind.until = until;
        let standing = &mut self.standing[at];
        standing.line = Arc::new(self.view.line(message, cleaned, false));
        standing.count = count;
        standing.version += 1;
        self.changes += 1;
    }

    fn repeat_card(&mut self, group: &str, message: &Arc<Message>, cleaned: &Cleaned, count: u32, now: Now) {
        self.changes += 1;
        if let Some(at) = self.cards.iter().position(|c| c.group == group) {
            let combo = &mut self.combos[at];
            combo.count = count;
            combo.tier = tier(count);
            combo.hit = now;
            combo.until = now + self.combo_time;
            combo.version += 1;
            return;
        }
        if self.combos.len() >= CARDS {
            // The one nobody has repeated for longest, not one that is still going strong.
            let quiet = (0..self.combos.len()).min_by(|&a, &b| self.combos[a].hit.total_cmp(&self.combos[b].hit));
            self.end_combo(quiet.unwrap_or(0), Gone::Pushed);
        }
        if let Some(open) = self.groups.open(group, now, Now::INFINITY) {
            open.face.clone_from(&message.id);
        }
        let key = self.new_key();
        self.combos.push(Combo {
            key,
            line: Arc::new(self.view.line(message, cleaned, false)),
            count,
            tier: tier(count),
            since: now,
            hit: now,
            until: now + self.combo_time,
            version: 0,
        });
        self.cards.push(Card { message: message.clone(), group: group.to_string() });
    }

    fn end_combo(&mut self, at: usize, why: Gone) {
        self.cards.remove(at);
        let combo = self.combos.remove(at);
        self.report(combo.key, why);
    }

    // ---- taking away

    fn delete(&mut self, who: &Who) {
        self.take_away(|m| who.wrote(m));
    }

    /// Takes these messages away for good, wherever they are to be seen.
    fn take_away(&mut self, these: impl Fn(&Message) -> bool) {
        self.recent.retain(|kept| {
            let stays = !these(&kept.message);
            if !stays {
                self.groups.lost(&kept.message);
            }
            stays
        });
        self.take_down(these);
    }

    /// Takes them off the stream.
    fn take_down(&mut self, these: impl Fn(&Message) -> bool) {
        self.take_pushed(&these);
        let mut at = 0;
        while at < self.behind.len() {
            if !self.behind[at].sample && these(&self.behind[at].message) {
                self.groups.lost(&self.behind[at].message);
                self.leave(at, Gone::Removed);
            } else {
                at += 1;
            }
        }
        for at in (0..self.cards.len()).rev() {
            if these(&self.cards[at].message) {
                self.groups.lost(&self.cards[at].message);
                self.end_combo(at, Gone::Removed);
            }
        }
        if self.chosen.as_ref().is_some_and(|c| these(&c.message)) {
            self.chosen = None;
            self.end_spot(Gone::Removed);
        }
    }

    fn take_pushed(&mut self, these: impl Fn(&Message) -> bool) {
        let mut found = Vec::new();
        self.pushed.retain(|(key, message)| {
            let stays = !these(message);
            if !stays {
                found.push(*key);
            }
            stays
        });
        for key in found {
            self.report(key, Gone::Removed);
        }
    }

    /// The ids stay known: what was cleared does not come back with the next history.
    fn clear(&mut self) {
        self.recent.clear();
        self.groups.clear();
        self.take_pushed(|_| true);
        while !self.behind.is_empty() {
            self.leave(0, Gone::Removed);
        }
        self.end_combos();
        self.chosen = None;
        self.end_spot(Gone::Removed);
    }

    fn end_combos(&mut self) {
        while !self.combos.is_empty() {
            self.end_combo(0, Gone::Removed);
        }
    }

    /// "Remove from the stream", or bring back.
    fn hide(&mut self, data: &Value, now: Now) {
        let Some(who) = Who::of(data) else { return };
        let hidden = data["hidden"] != Value::Bool(false);
        let mut found = false;
        for kept in self.recent.iter_mut().filter(|k| who.wrote(&k.message)) {
            kept.hidden = hidden;
            found = true;
            if hidden {
                self.groups.lost(&kept.message);
            }
        }
        if hidden {
            self.take_down(|m| who.wrote(m));
        } else if found {
            self.rebuild(now, false, None);
        }
    }

    // ---- the message on screen

    fn choose(&mut self, data: &Value, now: Now) {
        let message = Message::deserialize(&data["current"]).ok().filter(|m| !m.id.is_empty());
        let until = data["until"].as_f64().filter(|&u| u > 0.0).map_or(Now::INFINITY, |u| u + SPOT_GRACE);
        self.chosen = message.map(|m| Chosen { message: Arc::new(m), until });
        self.show_chosen(now, false);
    }

    fn show_chosen(&mut self, now: Now, again: bool) {
        let Some(chosen) = self.chosen.as_ref().filter(|c| self.view.options.spot && now <= c.until) else {
            return self.end_spot(Gone::Expired);
        };
        let same = self.spot.as_ref().is_some_and(|s| s.line.id == chosen.message.id);
        if same && !again {
            return;
        }
        let line = Arc::new(self.view.line(&chosen.message, &self.view.clean(&chosen.message), true));
        self.changes += 1;
        match &mut self.spot {
            Some(spot) if same => {
                if spot.line != line {
                    spot.line = line;
                }
            }
            _ => {
                self.end_spot(Gone::Pushed);
                self.spot = Some(Spot { key: self.new_key(), line, since: now });
            }
        }
    }

    fn end_spot(&mut self, why: Gone) {
        if let Some(spot) = self.spot.take() {
            self.report(spot.key, why);
        }
    }

    // ---- making the list anew

    /// Works out from everything that is known what has to stand, and changes the list to that.
    /// `again`: the lines may look different now. `last`: whatever came after that has just
    /// arrived; without it, everything that is not there yet was there before.
    fn rebuild(&mut self, now: Now, again: bool, last: Option<Place>) {
        let (mut wanted, heads) = self.gather();
        self.adopt_groups(&mut wanted, heads);
        let placed: HashMap<&str, Now> = self.behind.iter().map(|b| (b.message.id.as_str(), b.placed)).collect();
        let placed = |id: &str| placed.get(id).copied().unwrap_or(Now::NEG_INFINITY);
        wanted.retain(|w| self.end_of(&w.message, placed(&w.message.id)) > now);
        wanted.sort_by_key(|w| w.place);
        if wanted.is_empty() {
            wanted = self.wanted_samples();
        }
        let too_many = wanted.len().saturating_sub(self.max);
        let pushed: HashSet<String> = wanted.drain(..too_many).map(|w| w.message.id.clone()).collect();
        self.replace(wanted, &pushed, now, again, last);
        self.review_cards(again);
        self.show_chosen(now, again);
        self.settle(now);
    }

    /// Everything that may be seen, repeats folded, in the order it came. Also which entry stands
    /// for which text, and when the last of its repeats came.
    fn gather(&self) -> (Vec<Wanted>, HashMap<String, (usize, Now)>) {
        let remembered: HashSet<&str> = self.recent.iter().map(|k| k.message.id.as_str()).collect();
        let older = self.behind.iter().filter(|b| !b.sample && !remembered.contains(b.message.id.as_str()));
        let older = older.map(|b| (&b.message, b.verdict, b.came));
        let recent = self.recent.iter().filter(|k| !k.hidden).map(|k| (&k.message, k.verdict, k.place));
        let mut all: Vec<_> = older.chain(recent).filter(|(m, verdict, _)| self.view.allows(m, *verdict)).collect();
        all.sort_by_key(|(_, _, came)| *came);

        let mode = self.view.filters.repeats;
        let mut heads: HashMap<String, (usize, Now)> = HashMap::new();
        let mut wanted: Vec<Wanted> = Vec::with_capacity(all.len());
        for (message, verdict, came) in all {
            if let Some(key) = repeats::key(message).filter(|_| mode != Mode::Show) {
                let at = came.0 as Now;
                if let Some((head, last)) = heads.get_mut(key)
                    && at - *last < self.view.filters.window
                {
                    *last = at;
                    let head = &mut wanted[*head];
                    head.count += 1;
                    if mode == Mode::Row {
                        (head.message, head.verdict, head.came) = (message.clone(), verdict, came);
                    }
                    continue;
                }
                heads.insert(key.to_string(), (wanted.len(), at));
            }
            wanted.push(Wanted { message: message.clone(), verdict, came, place: came, count: 1, sample: false });
        }
        (wanted, heads)
    }

    /// Starts counting anew, but does not forget what was counted before `recent` begins.
    fn adopt_groups(&mut self, wanted: &mut [Wanted], heads: HashMap<String, (usize, Now)>) {
        let mode = self.view.filters.repeats;
        let window = self.view.filters.window;
        let mut old = std::mem::take(&mut self.groups);
        if self.grouped != mode {
            old.clear();
            self.grouped = mode;
        }
        let stands: HashMap<&str, Place> = self.behind.iter().map(|b| (b.message.id.as_str(), b.place)).collect();
        for (key, (at, last)) in heads {
            let entry = &mut wanted[at];
            let mut group = Group { count: entry.count, last, face: entry.message.id.clone(), row: 0 };
            if let Some(before) = old.remove(&key) {
                group.count = group.count.max(before.count);
                if mode == Mode::Count {
                    group.face = before.face;
                }
                if let Some(place) = stands.get(entry.message.id.as_str()) {
                    entry.place = entry.place.min(*place);
                }
            }
            entry.count = group.count;
            self.groups.start(&key, group, window);
        }
        // A combo goes on even if all its messages are too long ago to be remembered.
        for card in &self.cards {
            if let Some(group) = old.remove(&card.group) {
                self.groups.start(&card.group, group, window);
            }
        }
    }

    fn wanted_samples(&self) -> Vec<Wanted> {
        let place = |i: usize| (0, i as u64);
        let wanted = |(i, m): (usize, &Arc<Message>)| Wanted {
            message: m.clone(),
            verdict: Verdict::default(),
            came: place(i),
            place: place(i),
            count: 1,
            sample: true,
        };
        self.samples.iter().enumerate().map(wanted).collect()
    }

    fn replace(&mut self, wanted: Vec<Wanted>, pushed: &HashSet<String>, now: Now, again: bool, last: Option<Place>) {
        let stays: HashSet<(&str, bool)> = wanted.iter().map(|w| (w.message.id.as_str(), w.sample)).collect();
        let mut at = 0;
        while at < self.behind.len() {
            let behind = &self.behind[at];
            if stays.contains(&(behind.message.id.as_str(), behind.sample)) {
                at += 1;
            } else {
                let why = self.why_gone(behind, pushed, now);
                self.leave(at, why);
            }
        }
        let was = std::mem::take(&mut self.standing).into_iter().zip(std::mem::take(&mut self.behind));
        let mut was: HashMap<String, (Standing, Behind)> =
            was.map(|(standing, behind)| (behind.message.id.clone(), (standing, behind))).collect();
        for w in wanted {
            let before = was.remove(&w.message.id);
            let (standing, behind) = match before {
                Some((standing, behind)) => self.stay(standing, behind, &w, again),
                None => self.come(w, now, last),
            };
            if let Some(group) = repeats::key(&behind.message)
                && let Some(group) = self.groups.open(group, now, Now::INFINITY)
                && group.face == behind.message.id
            {
                group.row = standing.key;
            }
            self.standing.push(standing);
            self.behind.push(behind);
        }
    }

    fn why_gone(&self, behind: &Behind, pushed: &HashSet<String>, now: Now) -> Gone {
        if behind.sample || !self.view.allows(&behind.message, behind.verdict) {
            Gone::Removed
        } else if pushed.contains(&behind.message.id) {
            Gone::Pushed
        } else if self.end_of(&behind.message, behind.placed) <= now {
            Gone::Expired
        } else {
            Gone::Removed
        }
    }

    fn stay(&mut self, mut standing: Standing, mut behind: Behind, w: &Wanted, again: bool) -> (Standing, Behind) {
        behind.place = w.place;
        behind.until = if w.sample { Now::INFINITY } else { self.end_of(&w.message, behind.placed) };
        if again {
            // A sample may be another one under the same name.
            behind.message = w.message.clone();
        }
        let count = self.shown_count(w.count);
        let line = again.then(|| self.view.line(&w.message, &self.view.clean(&w.message), false));
        let line = line.filter(|line| *line != *standing.line);
        if line.is_some() || count != standing.count {
            standing.version += 1;
            standing.count = count;
            self.changes += 1;
        }
        if let Some(line) = line {
            standing.line = Arc::new(line);
        }
        (standing, behind)
    }

    fn come(&mut self, w: Wanted, now: Now, last: Option<Place>) -> (Standing, Behind) {
        let cleaned = self.view.clean(&w.message);
        let ts = w.message.ts as Now;
        let new = !w.sample && last.is_some_and(|last| w.came > last) && now - ts < NEWS;
        if new {
            self.keep_emotes(&w.message, &cleaned);
        }
        self.changes += 1;
        let standing = Standing {
            key: self.new_key(),
            line: Arc::new(self.view.line(&w.message, &cleaned, false)),
            since: if new || w.sample { now } else { ts },
            old: !new,
            sample: w.sample,
            count: self.shown_count(w.count),
            version: 0,
        };
        let behind = Behind {
            until: if w.sample { Now::INFINITY } else { self.end_of(&w.message, now) },
            message: w.message,
            verdict: w.verdict,
            came: w.came,
            place: w.place,
            placed: now,
            sample: w.sample,
        };
        (standing, behind)
    }

    /// Only [`Mode::Row`] counts in the message itself.
    fn shown_count(&self, count: u32) -> u32 {
        if self.grouped == Mode::Row { count } else { 1 }
    }

    fn review_cards(&mut self, again: bool) {
        if self.grouped != Mode::Count {
            return self.end_combos();
        }
        if !again {
            return;
        }
        for at in (0..self.cards.len()).rev() {
            let message = &self.cards[at].message;
            let cleaned = self.view.clean(message);
            if !self.view.allows(message, Verdict::of(&cleaned)) {
                self.groups.lost(message);
                self.end_combo(at, Gone::Removed);
                continue;
            }
            let line = self.view.line(message, &cleaned, false);
            let combo = &mut self.combos[at];
            if line != *combo.line {
                combo.line = Arc::new(line);
                combo.version += 1;
                self.changes += 1;
            }
        }
    }

    // ---- time

    /// Lets go what has had its time. Costs nothing until [`Chat::next_change`].
    pub fn tick(&mut self, now: Now) {
        if now >= self.next {
            self.settle(now);
        }
    }

    /// Everything after a change that has to hold: nothing is older than it may be, a preview is
    /// not empty, and the time of the next change is known.
    fn settle(&mut self, now: Now) {
        if now >= self.next {
            let mut at = 0;
            while at < self.behind.len() {
                if self.behind[at].until <= now { self.leave(at, Gone::Expired) } else { at += 1 }
            }
            for at in (0..self.combos.len()).rev() {
                if self.combos[at].until <= now {
                    self.end_combo(at, Gone::Expired);
                }
            }
            if self.chosen.as_ref().is_some_and(|c| c.until <= now) {
                self.chosen = None;
                self.end_spot(Gone::Expired);
            }
        }
        if self.standing.is_empty() && !self.samples.is_empty() {
            let mut wanted = self.wanted_samples();
            wanted.drain(..wanted.len().saturating_sub(self.max));
            self.replace(wanted, &HashSet::new(), now, false, None);
        }
        let messages = self.behind.iter().map(|b| b.until);
        let combos = self.combos.iter().map(|c| c.until);
        let spot = self.chosen.iter().map(|c| c.until);
        self.next = messages.chain(combos).chain(spot).fold(Now::INFINITY, Now::min);
    }

    /// When a message is over that is to be seen since `placed`.
    fn end_of(&self, message: &Message, placed: Now) -> Now {
        if self.life == Now::INFINITY {
            return Now::INFINITY;
        }
        (message.ts as Now + self.life).max(placed + GLIMPSE)
    }

    // ---- small things

    /// Returns false for an id that is known already, and for none.
    fn remember(&mut self, id: &str) -> bool {
        if id.is_empty() || self.seen.contains(id) {
            return false;
        }
        let id: Arc<str> = id.into();
        self.seen.insert(id.clone());
        self.seen_order.push_back(id);
        if self.seen_order.len() > SEEN
            && let Some(old) = self.seen_order.pop_front()
        {
            self.seen.remove(&old);
        }
        true
    }

    fn trim_recent(&mut self) {
        let too_many = self.recent.len().saturating_sub(RECENT);
        self.recent.drain(..too_many);
    }

    fn drop_samples(&mut self) {
        while self.behind.first().is_some_and(|b| b.sample) {
            self.leave(0, Gone::Removed);
        }
    }

    fn keep_emotes(&mut self, message: &Message, cleaned: &Cleaned) {
        self.emotes.extend(emotes(message.platform, cleaned).take(EMOTES_KEPT));
        let too_many = self.emotes.len().saturating_sub(EMOTES_KEPT);
        self.emotes.drain(..too_many);
    }

    fn leave(&mut self, at: usize, why: Gone) {
        let behind = self.behind.remove(at);
        let key = self.standing.remove(at).key;
        if why == Gone::Pushed && !behind.sample {
            if self.pushed.len() >= PUSHED {
                self.pushed.pop_front();
            }
            self.pushed.push_back((key, behind.message));
        }
        self.report(key, why);
    }

    fn report(&mut self, key: u64, why: Gone) {
        if self.gone.len() >= GONE_KEPT {
            self.gone.drain(..GONE_KEPT / 2);
        }
        self.gone.push((key, why));
        self.changes += 1;
    }

    fn new_key(&mut self) -> u64 {
        self.keys += 1;
        self.keys
    }

    // ---- what is to be seen

    /// When something disappears by itself: until then, only events change anything.
    pub fn next_change(&self) -> Option<Now> {
        self.next.is_finite().then_some(self.next)
    }

    /// Another number after every change of what is to be seen.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// The messages in the chat, oldest first.
    pub fn standing(&self) -> &[Standing] {
        &self.standing
    }

    /// The cards of repeated messages, at most two, the one that began first first.
    pub fn combos(&self) -> &[Combo] {
        &self.combos
    }

    pub fn spot(&self) -> Option<&Spot> {
        self.spot.as_ref()
    }

    /// What has disappeared since the last call, each once: messages, combo cards and the message
    /// on screen. Only the last few thousand are kept for somebody who does not ask.
    pub fn take_gone(&mut self) -> Vec<(u64, Gone)> {
        std::mem::take(&mut self.gone)
    }

    /// The emotes and emoji of messages that have arrived since the last call, for effects.
    pub fn take_emotes(&mut self) -> Vec<Picture> {
        std::mem::take(&mut self.emotes)
    }

    #[cfg(test)]
    pub(super) fn held(&self) -> [usize; 6] {
        let texts = self.groups.len();
        [self.recent.len(), self.seen.len(), self.seen_order.len(), texts, self.gone.len(), self.emotes.len()]
    }
}

/// Makes sure that a message says when it came, and not a time in the future: it would stay longer
/// than others.
fn stamp(message: &mut Message, now: Now) {
    let now = now.max(1.0) as u64;
    message.ts = if message.ts == 0 { now } else { message.ts.min(now) };
}

/// "×12". `thousands` stands between the thousands in the language of the stream: "," or a space
/// that does not break.
pub fn times(count: u32, thousands: &str) -> String {
    let digits = count.to_string();
    let mut out = String::from("×");
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push_str(thousands);
        }
        out.push(digit);
    }
    out
}
