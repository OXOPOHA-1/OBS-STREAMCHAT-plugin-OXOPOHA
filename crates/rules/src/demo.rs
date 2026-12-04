//! Demo messages: what the "Test" button sends to the stream and the sample the filter preview shows.
//!
//! The test messages go to OBS too, so viewers may see them: no profanity in there. The preview
//! sample deliberately has some, to show the censor at work. Texts follow the interface language.

use streamchat_core::model::{Badge, EventInfo, Message, Part, Platform, User};
use streamchat_core::{t, tn};

const JOY: &str = "https://fonts.gstatic.com/s/e/notoemoji/15.1/1f602/72.png";
const FIRE: &str = "https://fonts.gstatic.com/s/e/notoemoji/15.1/1f525/72.png";
const HEART: &str = "https://fonts.gstatic.com/s/e/notoemoji/15.1/2764/72.png";
const KAPPA: &str = "https://static-cdn.jtvnw.net/emoticons/v2/25/default/dark/2.0";
const KEKW: &str = "https://files.kick.com/emotes/37226/fullsize";

fn emoji(name: &str, url: &str) -> Part {
    match Part::emote(name, url) {
        Part::Emote(mut e) => {
            e.emoji = Some(true);
            Part::Emote(e)
        }
        other => other,
    }
}

fn user(name: impl Into<String>, color: &str, badges: Vec<Badge>) -> User {
    User { id: None, name: name.into(), color: color.into(), badges, avatar: None }
}

fn demo(platform: Platform, user: User, parts: Vec<Part>) -> Message {
    Message::new("", platform, "test", user, parts)
}

/// The nine test messages: every platform, badges, emotes, a Super Chat and a raid. Ids carry
/// `now_ms`, so every press of the button makes new messages.
pub fn test_messages(now_ms: u64) -> Vec<Message> {
    let mut superchat = demo(
        Platform::Youtube,
        user("@donater_2000", "#FFCA28", vec![]),
        vec![Part::text(t!("Rules.Demo.Thanks")), emoji(":red_heart:", HEART)],
    );
    superchat.event = Some(EventInfo {
        kind: "superchat".into(),
        label: t!("Rules.Demo.SuperChatLabel"),
        color: Some("#ffca28".into()),
    });
    let mut raid = demo(Platform::Kick, user("raider_boss", "#53FC18", vec![]), vec![]);
    raid.event = Some(EventInfo { kind: "raid".into(), label: tn!("Rules.Demo.RaidLabel", 42), color: None });

    let mut list = vec![
        demo(
            Platform::Youtube,
            user(t!("Rules.Demo.Name.Cat"), "#8BE0A4", vec![]),
            vec![Part::text(t!("Rules.Demo.Hello"))],
        ),
        demo(
            Platform::Youtube,
            user("@vladimirkruglov1987", "#7EE8B0", vec![Badge::new("member", t!("Rules.Demo.Badge.Member"))]),
            vec![
                Part::text(t!("Rules.Demo.Laugh")),
                emoji(":face_with_tears_of_joy:", JOY),
                emoji(":face_with_tears_of_joy:", JOY),
            ],
        ),
        demo(
            Platform::Twitch,
            user("omerta3061", "#7CC8D8", vec![Badge::new("subscriber", t!("Rules.Demo.Badge.Subscriber"))]),
            vec![Part::text(t!("Rules.Demo.Reply"))],
        ),
        demo(
            Platform::Kick,
            user("fleygik", "#E0405A", vec![Badge::new("og", "OG")]),
            vec![
                Part::emote("KEKW", KEKW),
                Part::text(" "),
                Part::emote("KEKW", KEKW),
                Part::text(" "),
                Part::emote("KEKW", KEKW),
            ],
        ),
        demo(
            Platform::Youtube,
            user(
                t!("Rules.Demo.Name.Moderator"),
                "#4ADE80",
                vec![Badge::new("moderator", t!("Rules.Demo.Badge.Moderator"))],
            ),
            vec![Part::text(t!("Rules.Demo.Haha")), emoji(":fire:", FIRE)],
        ),
        demo(
            Platform::Twitch,
            user("KappaKan", "#F07AA8", vec![Badge::new("vip", "VIP")]),
            vec![Part::text(t!("Rules.Demo.Lol")), Part::emote("Kappa", KAPPA)],
        ),
        superchat,
        raid,
        demo(
            Platform::Twitch,
            user(
                t!("Rules.Demo.Name.Streamer"),
                "#FF6B6B",
                vec![Badge::new("broadcaster", t!("Rules.Demo.Badge.Streamer"))],
            ),
            vec![Part::text(t!("Rules.Demo.FromStreamer"))],
        ),
    ];
    for (i, m) in list.iter_mut().enumerate() {
        m.id = format!("test:{now_ms}:{i}");
        m.test = true;
    }
    list
}

/// The sample for the filter preview: profanity and a word to replace, so both features show.
/// Only for the panel; it never reaches OBS.
pub fn filters_demo_message() -> Message {
    let mut m = Message::new(
        "demo:filters",
        Platform::Twitch,
        "test",
        user("ModTester", "#B48CFF", vec![Badge::new("moderator", t!("Rules.Demo.Badge.Moderator"))]),
        vec![Part::text(t!("Rules.Demo.FilterSample"))],
    );
    m.test = true;
    m
}
