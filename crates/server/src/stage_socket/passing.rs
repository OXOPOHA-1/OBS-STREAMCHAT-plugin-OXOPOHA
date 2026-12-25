//! Samples for chats whose messages fly past. None of them can stand there, so in a preview they come one after
//! another, each when there is about room for it.

use std::time::Duration;

use streamchat_core::model::{Message, Part};
use streamchat_stage::design::{Design, FlowKind, Side};

/// Whether messages go away by themselves in a chat with this design.
pub fn passes_by(design: &Design) -> bool {
    matches!(design.flow.kind, FlowKind::Run | FlowKind::Lanes)
}

/// Whether messages come from the left or the right.
fn is_sideways(design: &Design) -> bool {
    matches!(design.flow.from, Side::Left | Side::Right)
}

/// How long after this message there is room for the next one: a guess from the length of its text, for a chat
/// that is `wide` pixels of the design wide.
pub fn pause(design: &Design, after: &Message, wide: f32) -> Duration {
    let size = design.card.text.face.size;
    let letters = |part: &Part| match part {
        Part::Text { v } => v.chars().count(),
        Part::Emote(_) => 3,
    };
    // A letter is about half as wide as it is high, and a name is hardly shorter than this.
    let text = after.parts.iter().map(letters).sum::<usize>().max(12) as f32 * size * 0.55;
    let length = if is_sideways(design) {
        // The stage hurries while a long message comes in.
        (text + size).min(wide * 2.0)
    } else {
        // The name is one line more, a title another one, and the space around it all is about as much.
        let lines = (text / wide.max(size)).ceil() + if after.event.is_some() { 3.0 } else { 2.0 };
        lines * size * 1.3
    };
    // Several lanes lie next to each other.
    let share = if design.flow.kind == FlowKind::Lanes { 0.5 } else { 1.0 };
    Duration::from_secs_f32((length / design.flow.speed * share).clamp(0.3, 60.0))
}

/// The same chat with messages that stand, for a single picture: of those that fly past it would show only a
/// few, or none.
pub fn at_rest(mut design: Design) -> Design {
    if passes_by(&design) {
        let is_line = design.flow.kind == FlowKind::Run && is_sideways(&design);
        design.flow.kind = if is_line { FlowKind::Row } else { FlowKind::Column };
        design.flow.whole = false;
        if !is_line {
            // They come in softly at the sides; whoever stands there would be half gone.
            (design.scene.fade_left, design.scene.fade_right) = (0.0, 0.0);
        }
    }
    design
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use streamchat_core::i18n::Lang;
    use streamchat_stage::design::Node;

    use super::*;
    use crate::samples;

    fn flow(kind: &str, from: &str, speed: u32) -> Design {
        Design::read(&json!({ "flow": { "kind": kind, "from": from, "speed": speed } }))
    }

    #[test]
    fn the_next_sample_waits_until_there_is_room() {
        let all = samples::messages("chat", Lang::En);
        let long = samples::messages("long", Lang::En);
        let wait = |design: &Design, message: &Message| pause(design, message, 400.0).as_secs_f32();
        for kind in ["run", "lanes"] {
            for from in ["bottom", "right"] {
                let usual = wait(&flow(kind, from, 120), &all[0]);
                assert!((0.3..6.0).contains(&usual), "{kind} {from}: {usual}");
                assert!(wait(&flow(kind, from, 120), &long[0]) > usual, "{kind} {from}");
                assert!(wait(&flow(kind, from, 60), &all[0]) > usual, "{kind} {from}");
            }
        }
        // Whatever somebody pulls a slider to, it is neither a storm nor silence for ever.
        for speed in [5, 2000] {
            assert!((0.3..=60.0).contains(&wait(&flow("run", "left", speed), &long[0])));
        }
    }

    #[test]
    fn only_what_flies_past_stands_in_a_picture() {
        let kind = |design: Design| at_rest(design).flow.kind;
        assert_eq!(kind(flow("run", "bottom", 120)), FlowKind::Column);
        assert_eq!(kind(flow("run", "right", 120)), FlowKind::Row);
        assert_eq!(kind(flow("lanes", "right", 120)), FlowKind::Column);
        for other in ["column", "row", "free", "fall", "single", "orbit", "walk"] {
            let design = flow(other, "bottom", 120);
            assert_eq!(at_rest(design.clone()), design, "{other}");
        }
    }
}
