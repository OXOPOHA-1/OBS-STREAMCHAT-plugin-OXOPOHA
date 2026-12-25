//! Undo and redo of "resize instead of scaling".
//!
//! OBS records a drag of an item's frame as its transform before and after. The scale in the
//! second one is what the plugin turns into a new size a moment later, outside OBS's undo stack.
//! So for each resize made by hand the plugin adds a step of its own ([`Step`]) on top of OBS's:
//! the first undo gives the chat its old size back, the second its old place.
//!
//! Redoing OBS's step brings the scale back, and the plugin converts it again. That conversion
//! must not add another step, or OBS would drop everything else that can still be redone; the step
//! it belongs to is the next one to redo. [`History`] knows the steps that are undone right now
//! and tells such a replay from a new resize.

use serde_json::{Value, json};

/// Where a change of an item's scale came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cause {
    /// Not a person: another canvas size, or a scene collection being loaded.
    Program,
    /// Typed, pasted, undone or redone: no mouse button was held.
    Keys,
    /// Dragged with the mouse.
    Drag,
}

/// One resize: which source and item, and the source's size before and after.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// The chat source's uuid.
    pub source: String,
    /// The uuid of the scene or group and the id of the item in it that was resized.
    pub scene: String,
    pub item: i64,
    pub before: (i64, i64),
    pub after: (i64, i64),
}

impl Step {
    /// The text OBS keeps for the step.
    pub fn to_json(&self) -> String {
        json!({
            "source": self.source,
            "scene": self.scene,
            "item": self.item,
            "before": [self.before.0, self.before.1],
            "after": [self.after.0, self.after.1],
        })
        .to_string()
    }

    pub fn from_json(text: &str) -> Option<Step> {
        let v: Value = serde_json::from_str(text).ok()?;
        let size = |key: &str| Some((v[key][0].as_i64()?, v[key][1].as_i64()?));
        let string = |key: &str| Some(v[key].as_str()?.to_string());
        Some(Step {
            source: string("source")?,
            scene: string("scene")?,
            item: v["item"].as_i64()?,
            before: size("before")?,
            after: size("after")?,
        })
    }
}

/// The plugin's steps that are undone and can be redone.
#[derive(Debug)]
pub struct History {
    undone: Vec<Step>,
}

impl History {
    pub const fn new() -> History {
        History { undone: Vec::new() }
    }

    pub fn undone(&mut self, step: Step) {
        self.undone.push(step);
    }

    pub fn redone(&mut self, step: &Step) {
        if let Some(i) = self.undone.iter().rposition(|s| s == step) {
            self.undone.remove(i);
        }
    }

    /// A resize happened. Returns whether it gets a step of its own on OBS's undo stack.
    pub fn resized(&mut self, step: &Step, cause: Cause) -> bool {
        match cause {
            Cause::Program => return false,
            Cause::Keys if self.undone.contains(step) => return false,
            Cause::Keys | Cause::Drag => {}
        }
        // A new step makes OBS forget what could be redone.
        self.undone.clear();
        true
    }

    /// OBS forgot its undo stack (another scene collection).
    pub fn clear(&mut self) {
        self.undone.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(before: (i64, i64), after: (i64, i64)) -> Step {
        Step { source: "s".into(), scene: "a".into(), item: 7, before, after }
    }

    #[test]
    fn steps_survive_the_trip_through_obs() {
        let s = step((500, 800), (750, 1200));
        assert_eq!(Step::from_json(&s.to_json()), Some(s));
        assert_eq!(Step::from_json(""), None);
        assert_eq!(Step::from_json("{\"source\":\"s\"}"), None);
    }

    #[test]
    fn resizes_by_hand_can_be_undone() {
        let mut h = History::new();
        let s = step((500, 800), (750, 1200));
        assert!(h.resized(&s, Cause::Drag));
        assert!(h.resized(&s, Cause::Keys));
        // A new canvas size resizes the chat, but nobody did that to the source.
        assert!(!h.resized(&s, Cause::Program));
    }

    #[test]
    fn redoing_a_drag_adds_no_step() {
        // Two drags, everything undone, everything redone: OBS's steps in between are not seen
        // here, only the conversions they lead to.
        let mut h = History::new();
        let (one, two) = (step((500, 800), (750, 1200)), step((750, 1200), (900, 1200)));
        assert!(h.resized(&one, Cause::Drag));
        assert!(h.resized(&two, Cause::Drag));
        h.undone(two.clone());
        h.undone(one.clone());
        assert!(!h.resized(&one, Cause::Keys), "a step here would drop the second drag");
        h.redone(&one);
        assert!(!h.resized(&two, Cause::Keys));
        h.redone(&two);
        // Nothing is undone any more: the same change is a new one again.
        assert!(h.resized(&two, Cause::Keys));
    }

    #[test]
    fn the_same_drag_after_an_undo_is_a_new_step() {
        let mut h = History::new();
        let s = step((500, 800), (750, 1200));
        assert!(h.resized(&s, Cause::Drag));
        h.undone(s.clone());
        assert!(h.resized(&s, Cause::Drag));
        // OBS has forgotten the undone one, so it no longer counts here either.
        assert!(h.resized(&s, Cause::Keys));
        h.undone(s.clone());
        h.clear();
        assert!(h.resized(&s, Cause::Keys));
    }
}
