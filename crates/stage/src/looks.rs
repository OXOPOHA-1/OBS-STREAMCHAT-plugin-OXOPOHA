//! Which messages are special, and what they look like then.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::card::is_light;
use crate::chat::Line;
use crate::design::{Burst, BurstKind, Card, Choice, Design, EventClass, Frame, Motion, Origin, Role, When, patched};

/// How one kind of message looks and moves.
#[derive(Debug)]
pub struct Look {
    pub card: Card,
    pub motion: Motion,
    pub bursts: Vec<Burst>,
    /// Letters move on their own.
    pub apart: bool,
    /// Names need the colours that can be read on something light.
    pub light: bool,
    /// Which entries of [`Design::special`] have made it what it is, a bit for each.
    pub special: u64,
}

impl Look {
    fn new(card: Card, motion: Motion, bursts: Vec<Burst>, panel: Option<bool>) -> Look {
        use crate::design::Unit;
        let apart = motion.arrive.unit == Unit::Letter
            || motion.leave.unit == Unit::Letter
            || motion.idle.iter().any(|i| i.unit == Unit::Letter);
        let bursts = bursts.into_iter().filter(|b| b.kind != BurstKind::None).collect();
        Look { light: is_light(&card, panel), card, motion, bursts, apart, special: 0 }
    }
}

/// Where a message is to be seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Where {
    Chat,
    Spot,
    Combo,
}

/// The looks of a design, made when they are needed first.
pub struct Looks {
    design: Arc<Design>,
    rules: Vec<Condition>,
    made: HashMap<(Where, u64), Arc<Look>>,
}

impl Looks {
    pub fn new(design: Arc<Design>) -> Looks {
        let rules = design.special.iter().map(|r| Condition::new(&r.when, r.on)).collect();
        Looks { design, rules, made: HashMap::new() }
    }

    pub fn of(&mut self, line: &Line, place: Where) -> Arc<Look> {
        let mut mask = 0u64;
        if place != Where::Combo {
            for (i, c) in self.rules.iter().enumerate().filter(|(_, c)| c.holds(line)) {
                let _ = c;
                mask |= 1 << i;
            }
        }
        let design = &self.design;
        self.made.entry((place, mask)).or_insert_with(|| Arc::new(make(design, place, mask))).clone()
    }
}

fn make(d: &Design, place: Where, mask: u64) -> Look {
    let rules = || d.special.iter().enumerate().filter(|(i, _)| mask >> i & 1 != 0).map(|(_, r)| r);
    let mut card = d.card.clone();
    let mut motion = d.motion.clone();
    for r in rules() {
        card = patched(&card, &r.card);
        motion = patched(&motion, &r.motion);
    }
    let mut bursts = Vec::new();
    match place {
        Where::Chat => bursts.extend(rules().map(|r| r.burst.clone())),
        Where::Spot => {
            // A donation in a box of its own keeps the box, and the letters that go with it. Whatever
            // else a rule changes was meant for the chat, and the card on screen knows better.
            card = if rules().any(|r| own_box(&d.card, &patched(&d.card, &r.card))) {
                let chat = card;
                let card = patched(&patched(&d.card, &spot_card(&d.card)), &d.spot.card);
                let mut card = rules().fold(card, |card, r| patched(&card, &r.card));
                if chat.bubble.on && !card.bubble.on && chat.bubble.alpha >= 45.0 {
                    // The box around the text has become the one around everything.
                    (card.frame.paint, card.frame.alpha) = (chat.bubble.paint, chat.bubble.alpha);
                }
                card
            } else {
                patched(&patched(&card, &spot_card(&d.card)), &d.spot.card)
            };
            motion = patched(&still(&motion), &d.spot.motion);
            bursts.push(d.spot.burst.clone());
        }
        Where::Combo => {
            card = patched(&patched(&card, &combo_card(&d.card)), &d.combo.card);
            motion = patched(&still(&motion), &d.combo.motion);
            bursts.push(d.combo.burst.clone());
        }
    }
    // What was changed may have brought names of colours along.
    d.colors.apply(&mut card);
    bursts.iter_mut().for_each(|b| d.colors.apply(b));
    let panel = crate::card::lights(&d.scene.panel).filter(|_| place == Where::Chat);
    Look { special: mask, ..Look::new(card, motion, bursts, panel) }
}

/// The big cards come and go in their own way: one that flies across the source or is thrown in
/// letter by letter is right for a chat, not for these. A design may say otherwise.
fn still(m: &Motion) -> Motion {
    let mut m = m.clone();
    m.arrive = Default::default();
    m.arrive.ms = 340.0;
    m.arrive.ease = crate::design::Ease::Back;
    m.arrive.scale = crate::design::Var::Is(90.0);
    m.leave = m.arrive.clone();
    m.leave.ms = 240.0;
    m.leave.ease = crate::design::Ease::Smooth;
    m
}

/// Whether a rule puts its messages into another box than all others have.
fn own_box(usual: &Card, now: &Card) -> bool {
    let differs = |usual: &Frame, now: &Frame| {
        now.on && now.alpha >= 45.0 && (now.paint != usual.paint || !usual.on || usual.alpha < 45.0)
    };
    differs(&usual.frame, &now.frame) || differs(&usual.bubble, &now.bubble)
}

/// The box around the text is only there for the room it gives, inside of one that can be seen.
fn only_room(card: &Card) -> bool {
    let (f, b) = (&card.frame, &card.bubble);
    f.on && f.alpha >= 45.0 && b.on && b.alpha == 0.0 && b.border == 0.0
}

/// A box they can always be read in, whatever the messages stand on. The box around the text is
/// switched off for them: the room around the letters and the form of its corners stay.
fn plate(card: &Card) -> Value {
    let (f, b) = (&card.frame, &card.bubble);
    if f.on && f.alpha >= 45.0 {
        let [x, y] = if b.on { [f.pad_x.max(b.pad_x), f.pad_y.max(b.pad_y)] } else { [f.pad_x, f.pad_y] };
        return json!({ "tail": "none", "fit": "wide", "padX": x, "padY": y });
    }
    let form = if b.on { b } else { f };
    // Square corners are meant that way, unless there are no corners at all.
    let radius = if form.on { form.radius } else { form.radius.max(8.0) };
    json!({ "on": true, "fit": "wide", "tail": "none", "paint": "base", "alpha": 84, "radius": radius,
            "shape": form.shape.name(), "padX": form.pad_x.max(12.0), "padY": form.pad_y.max(7.0), "soft": 0,
            "out": 0, "moreLeft": 0, "moreRight": 0 })
}

fn spot_card(card: &Card) -> Value {
    let inside = only_room(card);
    // What stands at the edges of the box stays there.
    let frame = if inside { json!({ "tail": "none", "fit": "wide" }) } else { plate(card) };
    json!({ "plan": if card.plan == crate::design::Plan::Side { "side" } else { "stack" }, "frame": frame,
            "bubble": { "on": inside }, "maxLines": 6, "turn": 0, "jitter": 0, "lines": "start" })
}

fn combo_card(card: &Card) -> Value {
    let mut frame = plate(card);
    frame["stripe"] = json!("none");
    json!({ "plan": "line", "parts": [], "frame": frame, "bubble": { "on": false }, "maxLines": 2, "reply": false,
            "turn": 0, "jitter": 0, "lines": "start" })
}

/// A rule's condition, ready to be asked for every message.
struct Condition {
    on: bool,
    when: When,
    words: Vec<String>,
    people: Vec<String>,
}

fn name_key(name: &str) -> String {
    name.trim().trim_start_matches('@').to_lowercase()
}

impl Condition {
    fn new(when: &When, on: bool) -> Condition {
        Condition {
            on,
            words: when.words.iter().map(|w| w.to_lowercase()).collect(),
            people: when.people.iter().map(|n| name_key(n)).collect(),
            when: when.clone(),
        }
    }

    fn holds(&self, line: &Line) -> bool {
        let w = &self.when;
        self.on
            && (w.events.is_empty() || line.event.as_ref().is_some_and(|e| among(e.class, &w.events)))
            && (w.roles.is_empty()
                || line.roles.iter().any(|r| w.roles.contains(r))
                || (line.roles.is_empty() && w.roles.contains(&Role::Viewer)))
            && (w.platforms.is_empty() || w.platforms.iter().any(|p| is_platform(*p, line)))
            && (self.words.is_empty() || self.words.iter().any(|word| has_word(&line.low, word)))
            && (self.people.is_empty() || self.people.contains(&name_key(&line.name)))
            // Whoever has paid is thanked for that, whatever the message says: two highlights at once
            // do not go together. A rule may ask for both.
            && (!w.mention || line.mention.is_some() && (line.event.is_none() || !w.events.is_empty()))
            && (!w.emotes || line.emotes_only)
            && line.letters as f32 >= w.letters
            && (w.letters_max <= 0.0 || line.letters as f32 <= w.letters_max)
            && (!w.plain || line.event.is_none() && line.mention.is_none())
            && (!w.loud || line.loud)
    }
}

/// A gifted subscription is a subscription, too. A rule only for gifts comes after the one for all.
fn among(class: EventClass, events: &[EventClass]) -> bool {
    events.contains(&class) || class == EventClass::Gifts && events.contains(&EventClass::Subs)
}

fn is_platform(origin: Origin, line: &Line) -> bool {
    origin.name() == line.platform.as_str()
}

/// Whether the word stands there on its own, not as a part of a longer one.
fn has_word(text: &str, word: &str) -> bool {
    let free = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    text.match_indices(word)
        .any(|(at, w)| free(text[..at].chars().next_back()) && free(text[at + w.len()..].chars().next()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::Node;

    #[test]
    fn words_are_found_whole() {
        assert!(has_word("ну привет, чат", "привет"));
        assert!(!has_word("приветик", "привет"));
        assert!(has_word("gg", "gg"));
        assert!(has_word("(gg)!", "gg"));
        assert!(!has_word("eggs gga", "gg"));
    }

    #[test]
    fn rules_are_laid_over_one_another() {
        let design = Design::read(&json!({
            "card": { "frame": { "paint": "#111111" } },
            "special": [
                { "when": { "roles": ["moderator"] }, "card": { "frame": { "paint": "#00ff00", "radius": 30 } } },
                { "when": { "words": ["gg"] }, "card": { "frame": { "paint": "#ff0000" } },
                  "burst": { "kind": "stars" } },
                { "on": false, "card": { "frame": { "radius": 99 } } }
            ]
        }));
        let mut looks = Looks::new(Arc::new(design));
        let mut line = crate::card::tests::line("Ann", "gg");
        let look = looks.of(&line, Where::Chat);
        assert_eq!(
            (look.card.frame.paint.clone(), look.card.frame.radius),
            (crate::design::Paint::hex("#ff0000"), 8.0)
        );
        assert_eq!(look.bursts.len(), 1);
        line.roles = vec![Role::Moderator];
        let look = looks.of(&line, Where::Chat);
        assert_eq!(
            (look.card.frame.paint.clone(), look.card.frame.radius),
            (crate::design::Paint::hex("#ff0000"), 30.0)
        );
        line.low = "hello".into();
        let look = looks.of(&line, Where::Chat);
        assert_eq!(look.card.frame.paint, crate::design::Paint::hex("#00ff00"));
        assert!(Arc::ptr_eq(&look, &looks.of(&line, Where::Chat)));
    }

    #[test]
    fn rules_may_call_colours_by_their_names() {
        let design = Design::read(&json!({
            "colors": { "accent": "#c8f31d", "base": "#ffffff" },
            "special": [{ "when": { "events": ["paid"] }, "card": { "frame": { "paint": "accent", "alpha": 100 } },
                          "burst": { "kind": "sparks", "paint": "accent" } }]
        }));
        let mut looks = Looks::new(Arc::new(design));
        let mut line = crate::card::tests::line("Ann", "hi");
        let plain = looks.of(&line, Where::Chat);
        assert_eq!(plain.card.frame.paint, crate::design::Paint::hex("#ffffff"));
        assert!(plain.light);
        line.event = Some(crate::chat::Event { class: EventClass::Paid, label: "500 ₽".into(), color: None });
        let paid = looks.of(&line, Where::Chat);
        assert_eq!(paid.card.frame.paint, crate::design::Paint::hex("#c8f31d"));
        assert_eq!(paid.bursts[0].paint, crate::design::Paint::hex("#c8f31d"));
    }

    #[test]
    fn the_usual_rules_tint_events_and_mentions() {
        let mut looks = Looks::new(Arc::new(Design::default()));
        let mut line = crate::card::tests::line("Ann", "hi");
        assert_eq!(looks.of(&line, Where::Chat).card.frame.wash_alpha, 0.0);
        line.mention = Some([255, 176, 32]);
        assert_eq!(looks.of(&line, Where::Chat).card.frame.wash_alpha, 24.0);
        line.event = Some(crate::chat::Event { class: EventClass::Raids, label: "Raid".into(), color: None });
        assert_eq!(looks.of(&line, Where::Chat).card.frame.wash_alpha, 32.0);
        let given = json!({ "special": [{ "when": { "events": ["subs"] }, "card": { "frame": { "radius": 33 } } },
                                          { "when": { "events": ["gifts"] }, "card": { "frame": { "padX": 44 } } }] });
        let mut looks = Looks::new(Arc::new(Design::read(&given)));
        let mut frame = |class| {
            let mut line = crate::card::tests::line("Ann", "hi");
            line.event = Some(crate::chat::Event { class, label: "Sub".into(), color: None });
            let look = looks.of(&line, Where::Chat);
            (look.card.frame.radius, look.card.frame.pad_x)
        };
        // A gifted subscription is a subscription, too, and more.
        assert_eq!((frame(EventClass::Subs), frame(EventClass::Gifts)), ((33.0, 10.0), (33.0, 44.0)));
        let both = json!({ "special": [{ "when": { "events": ["raids"], "mention": true },
                                         "card": { "frame": { "washAlpha": 77 } } }] });
        let look = Looks::new(Arc::new(Design::read(&both))).of(&line, Where::Chat);
        assert_eq!(look.card.frame.wash_alpha, 77.0);
        line.mention = None;
        let mut looks = Looks::new(Arc::new(Design::default()));
        assert_eq!(looks.of(&line, Where::Chat).card.frame.wash_alpha, 32.0);
        // The card on screen can be read even when messages stand on nothing.
        let mut bare = Design::default();
        bare.card.frame.on = false;
        let mut looks = Looks::new(Arc::new(bare));
        assert!(looks.of(&line, Where::Spot).card.frame.on);
        assert!(looks.of(&line, Where::Combo).card.parts.is_empty());
    }
}
