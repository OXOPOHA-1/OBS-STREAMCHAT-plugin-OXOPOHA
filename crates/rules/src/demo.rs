//! The message the preview of the filters shows. It has profanity in it on purpose, to show the censor at
//! work, and follows the language of the interface.

use streamchat_core::model::{Badge, Message, Part, Platform, User};
use streamchat_core::t;

/// The sample for the filter preview: profanity and a word to replace, so both features show.
/// Only for the panel; it never reaches OBS.
pub fn filters_demo_message() -> Message {
    let mut m = Message::new(
        "demo:filters",
        Platform::Twitch,
        "test",
        User {
            id: None,
            name: "OXOPOHA".into(),
            color: "#daa520".into(),
            badges: vec![Badge::new("moderator", t!("Rules.Demo.Badge.Moderator"))],
            avatar: None,
        },
        vec![Part::text(t!("Rules.Demo.FilterSample"))],
    );
    m.test = true;
    m
}
