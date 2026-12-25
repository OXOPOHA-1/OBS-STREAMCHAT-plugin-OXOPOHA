//! Shared chat ("Stream Together"): message identity, the partner channel, deletions, and the
//! name lookup, first as plain lines and then through real connectors on a scripted server.

use std::sync::Arc;
use std::time::Duration;

use streamchat_core::net::{BoxFuture, NetError, WsConn, WsDial, WsEvent};
use streamchat_core::services::NoEmotes;
use streamchat_core::{Connector, Message, Selector, Services, Via};
use tokio::sync::mpsc;

use super::rooms::{AVATAR, settle, setup};
use super::russian;
use crate::TwitchChat;
use crate::interpret::{Context, Event, interpret};
use crate::irc::{Tags, parse_line};
use crate::shared::Aliases;

const OURS: &str = "100";
const PARTNER: &str = "200";
const WHO: &str = ":pat!pat@pat.tmi.twitch.tv";
const SERVER: &str = ":tmi.twitch.tv";

/// A chat line of a shared session as delivered to the room `room` (channel `chan`).
fn line(kind: &str, chan: &str, room: &str, tags: &str) -> String {
    let trailer = if kind == "PRIVMSG" { " :hi there" } else { "" };
    format!("@room-id={room};display-name=Pat;user-id=7;{tags} {WHO} {kind} #{chan}{trailer}")
}

fn chat(raw: &str) -> Message {
    russian();
    let cx = Context { channel: "somechan", emotes: &NoEmotes, emote_key: None };
    match interpret(&parse_line(raw), &cx) {
        Some(Event::Chat(m)) => *m,
        other => panic!("not a message: {other:?} for {raw}"),
    }
}

fn via_room(room: &str) -> Via {
    Via { room: room.into(), name: None, avatar: None }
}

#[test]
fn own_and_partner_messages() {
    // (what, line, id, via, moderator)
    let cases: Vec<(&str, String, &str, Option<Via>, bool)> = vec![
        ("no shared chat at all", line("PRIVMSG", "somechan", OURS, "id=a1;badges=moderator/1"), "tw:a1", None, true),
        (
            "our own chat inside a session: all ids equal",
            line(
                "PRIVMSG",
                "somechan",
                OURS,
                "id=a2;source-id=a2;source-room-id=100;source-badges=;source-only=0;badges=broadcaster/1",
            ),
            "tw:a2",
            None,
            true,
        ),
        (
            "a partner's message: the original's id, the partner's room",
            line("PRIVMSG", "somechan", OURS, "id=copy3;source-id=orig3;source-room-id=200;source-only=0;badges="),
            "tw:orig3",
            Some(via_room(PARTNER)),
            false,
        ),
        (
            "a partner's moderator is no moderator here: only our badges count",
            line(
                "PRIVMSG",
                "somechan",
                OURS,
                "id=copy4;source-id=orig4;source-room-id=200;source-badges=moderator/1;badges=subscriber/1;mod=0",
            ),
            "tw:orig4",
            Some(via_room(PARTNER)),
            false,
        ),
        (
            "our moderator writing in the partner's chat is one here",
            line(
                "PRIVMSG",
                "somechan",
                OURS,
                "id=copy5;source-id=orig5;source-room-id=200;source-badges=subscriber/1;badges=moderator/1",
            ),
            "tw:orig5",
            Some(via_room(PARTNER)),
            true,
        ),
        (
            "empty source tags count as absent",
            line("PRIVMSG", "somechan", OURS, "id=a6;source-id=;source-room-id=;badges="),
            "tw:a6",
            None,
            false,
        ),
        (
            "a source room without our room id cannot be compared",
            format!("@id=a7;source-room-id=200 {WHO} PRIVMSG #somechan :hi"),
            "tw:a7",
            None,
            false,
        ),
    ];
    for (what, raw, id, via, moderator) in cases {
        let m = chat(&raw);
        assert_eq!(m.id, id, "{what}");
        assert_eq!(m.via, via, "{what}");
        assert_eq!(m.is_mod(), moderator, "{what}");
        assert_eq!(m.channel, "somechan", "{what}");
    }
}

#[test]
fn events_from_partner_channels() {
    let cases: Vec<(&str, String, &str, Option<Via>, &str)> = vec![
        (
            "an event in our own channel during a session",
            line(
                "USERNOTICE",
                "somechan",
                OURS,
                "id=n1;source-id=n1;source-room-id=100;msg-id=sub;source-msg-id=sub;msg-param-sub-plan=1000",
            ),
            "tw:n1",
            None,
            "Подписка",
        ),
        (
            "the same event as the partner's channel announces it to us",
            line(
                "USERNOTICE",
                "somechan",
                OURS,
                "id=copy2;source-id=n2;source-room-id=200;msg-id=sharedchatnotice;source-msg-id=resub;msg-param-cumulative-months=14",
            ),
            "tw:n2",
            Some(via_room(PARTNER)),
            "Подписка · 14 мес.",
        ),
        (
            "a partner's raid keeps the raider's name",
            line(
                "USERNOTICE",
                "somechan",
                OURS,
                "id=copy3;source-id=n3;source-room-id=200;msg-id=sharedchatnotice;source-msg-id=raid;msg-param-displayName=Raider;msg-param-viewerCount=31",
            ),
            "tw:n3",
            Some(via_room(PARTNER)),
            "Рейд · 31 зритель",
        ),
        (
            "a partner's announcement",
            line(
                "USERNOTICE",
                "somechan",
                OURS,
                "id=copy4;source-id=n4;source-room-id=200;msg-id=sharedchatnotice;source-msg-id=announcement",
            ),
            "tw:n4",
            Some(via_room(PARTNER)),
            "Объявление",
        ),
        (
            "a partner's kind we do not know shows Twitch's own wording",
            line(
                "USERNOTICE",
                "somechan",
                OURS,
                "id=copy5;source-id=n5;source-room-id=200;msg-id=sharedchatnotice;source-msg-id=newthing;system-msg=Something\\shappened",
            ),
            "tw:n5",
            Some(via_room(PARTNER)),
            "Something happened",
        ),
    ];
    for (what, raw, id, via, label) in cases {
        let m = chat(&raw);
        assert_eq!((m.id.as_str(), &m.via), (id, &via), "{what}");
        assert_eq!(m.event.as_ref().map(|e| e.label.as_str()), Some(label), "{what}");
    }
    // A shared notice that says nothing about its kind and has no system text is skipped.
    russian();
    let cx = Context { channel: "somechan", emotes: &NoEmotes, emote_key: None };
    let bare = line("USERNOTICE", "somechan", OURS, "id=c;source-id=s;source-room-id=200;msg-id=sharedchatnotice");
    assert!(interpret(&parse_line(&bare), &cx).is_none());
}

#[test]
fn the_same_message_through_two_rooms_has_one_id() {
    let a = chat(&line("PRIVMSG", "somechan", "100", "id=copy-a;source-id=orig;source-room-id=200"));
    let b = chat(&line("PRIVMSG", "otherchan", "300", "id=copy-b;source-id=orig;source-room-id=200"));
    let source = chat(&line("PRIVMSG", "partner", "200", "id=orig;source-id=orig;source-room-id=200"));
    assert_eq!((a.id.as_str(), b.id.as_str(), source.id.as_str()), ("tw:orig", "tw:orig", "tw:orig"));
    assert_eq!((a.via.is_some(), source.via.is_some()), (true, false));
}

#[test]
fn aliases_translate_deletions_both_ways() {
    let mut aliases = Aliases::default();
    let tags = |raw: &str| parse_line(raw).tags;
    aliases.learn(&tags("@id=copy;source-id=orig;room-id=100;source-room-id=200 X PRIVMSG #c :hi"));
    aliases.learn(&tags("@id=own;source-id=own;room-id=100;source-room-id=100 X PRIVMSG #c :hi"));
    aliases.learn(&tags("@id=plain;room-id=100 X PRIVMSG #c :hi"));
    aliases.learn(&tags("@source-id=noid X PRIVMSG #c :hi"));
    assert_eq!(aliases.len(), 1, "only copies that differ from the shown id are stored");

    let id = |s: &str| Selector::Id { id: s.to_string() };
    // This room's copy is mapped to the shown id…
    assert_eq!(aliases.resolve(id("tw:copy")), id("tw:orig"));
    // …a deletion that already names the original is left alone, as are own and unknown messages.
    for same in ["tw:orig", "tw:own", "tw:plain", "tw:unknown", "yt:copy", "copy"] {
        assert_eq!(aliases.resolve(id(same)), id(same), "{same}");
    }
    let user = Selector::User { platform: streamchat_core::Platform::Twitch, channel: None, user_id: "1".into() };
    assert_eq!(aliases.resolve(user.clone()), user);
}

#[test]
fn aliases_are_bounded() {
    let mut aliases = Aliases::default();
    let learn = |a: &mut Aliases, n: usize| {
        let tags: Tags = parse_line(&format!("@id=c{n};source-id=o{n} X PRIVMSG #c :hi")).tags;
        a.learn(&tags);
    };
    for n in 0..5000 {
        learn(&mut aliases, n);
    }
    assert_eq!(aliases.len(), 2000);
    let id = |s: &str| Selector::Id { id: s.to_string() };
    assert_eq!(aliases.resolve(id("tw:c0")), id("tw:c0"), "the oldest were forgotten");
    assert_eq!(aliases.resolve(id("tw:c4999")), id("tw:o4999"));
    // Hearing a copy again does not grow the map.
    learn(&mut aliases, 4999);
    assert_eq!(aliases.len(), 2000);
}

// ---- through real connectors

struct Server {
    to_client: mpsc::Sender<WsEvent>,
}

impl Server {
    async fn say(&self, text: &str) {
        self.to_client.send(WsEvent::Text(format!("{text}\r\n"))).await.unwrap();
        settle().await;
    }
}

struct Dial(mpsc::UnboundedSender<Server>);

impl WsDial for Dial {
    fn connect<'a>(
        &'a self,
        _: &'a str,
        _: &'a [(String, String)],
        _: Duration,
    ) -> BoxFuture<'a, Result<WsConn, NetError>> {
        Box::pin(async move {
            let (to_client, incoming) = mpsc::channel(64);
            let (outgoing, mut from_client) = mpsc::channel(64);
            tokio::spawn(async move { while from_client.recv().await.is_some() {} });
            let _ = self.0.send(Server { to_client });
            Ok(WsConn { incoming, outgoing })
        })
    }
}

/// Starts a connector for `channel` and returns the server end once it is connected.
async fn join(
    services: &Services,
    servers: &mut mpsc::UnboundedReceiver<Server>,
    channel: &str,
) -> (Arc<TwitchChat>, Server) {
    let chat = TwitchChat::new(channel, services.clone());
    chat.clone().start();
    let server = tokio::time::timeout(Duration::from_secs(5), servers.recv()).await.unwrap().unwrap();
    settle().await;
    server.say(&format!(":j!j@j.tmi.twitch.tv JOIN #{channel}")).await;
    (chat, server)
}

fn rig() -> (super::rooms::Setup, mpsc::UnboundedReceiver<Server>) {
    russian();
    let mut s = setup();
    let (tx, rx) = mpsc::unbounded_channel();
    s.services.ws = Arc::new(Dial(tx));
    (s, rx)
}

fn ids(services: &Services) -> Vec<String> {
    services.hub.history().into_iter().map(|m| m.id).collect()
}

#[tokio::test(start_paused = true)]
async fn deletions_find_copies_of_partner_messages() {
    let (s, mut servers) = rig();
    let (chat, server) = join(&s.services, &mut servers, "somechan").await;
    let msg = |tags: &str| line("PRIVMSG", "somechan", OURS, tags);

    server.say(&msg("id=own1;source-id=own1;source-room-id=100;user-id=7")).await;
    server.say(&msg("id=copy1;source-id=orig1;source-room-id=200")).await;
    server.say(&msg("id=copy2;source-id=orig2;source-room-id=200")).await;
    server.say(&msg("id=copy3;source-id=orig3;source-room-id=200")).await;
    server.say(&msg("id=plain4")).await;
    assert_eq!(ids(&s.services), ["tw:own1", "tw:orig1", "tw:orig2", "tw:orig3", "tw:plain4"]);

    let clearmsg =
        |id: &str| format!("@login=pat;room-id=100;target-msg-id={id} {SERVER} CLEARMSG #somechan :hi there");
    server.say(&clearmsg("copy1")).await; // this room's copy of a partner message
    assert_eq!(ids(&s.services), ["tw:own1", "tw:orig2", "tw:orig3", "tw:plain4"]);
    server.say(&clearmsg("own1")).await; // our own message in a session
    server.say(&clearmsg("plain4")).await; // no session at all
    assert_eq!(ids(&s.services), ["tw:orig2", "tw:orig3"]);
    server.say(&clearmsg("orig2")).await; // a deletion that names the original
    assert_eq!(ids(&s.services), ["tw:orig3"]);
    server.say(&clearmsg("nothing-like-it")).await;
    assert_eq!(ids(&s.services), ["tw:orig3"]);
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn bans_and_cleared_chat_reach_partner_messages_shown_in_this_room() {
    let (s, mut servers) = rig();
    let (chat, server) = join(&s.services, &mut servers, "somechan").await;
    let msg = |tags: &str| line("PRIVMSG", "somechan", OURS, tags);

    server.say(&msg("id=c1;source-id=o1;source-room-id=200;user-id=7")).await;
    server.say(&msg("id=c2;source-id=o2;source-room-id=200;user-id=8")).await;
    server.say(&msg("id=c3;user-id=7")).await;
    assert_eq!(ids(&s.services).len(), 3);
    server.say(&format!("@room-id=100;target-user-id=7;ban-duration=600 {SERVER} CLEARCHAT #somechan :pat")).await;
    assert_eq!(ids(&s.services), ["tw:o2"]);
    server.say(&format!("@room-id=100 {SERVER} CLEARCHAT #somechan")).await;
    assert!(ids(&s.services).is_empty());
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn a_gift_to_many_viewers_is_one_event() {
    let (s, mut servers) = rig();
    let (chat, server) = join(&s.services, &mut servers, "somechan").await;
    let notice = |tags: &str| line("USERNOTICE", "somechan", OURS, tags);

    server.say(&notice("id=g0;msg-id=submysterygift;msg-param-mass-gift-count=3;msg-param-community-gift-id=77")).await;
    for i in 1..=3 {
        let tags =
            format!("id=g{i};msg-id=subgift;msg-param-recipient-display-name=V{i};msg-param-community-gift-id=77");
        server.say(&notice(&tags)).await;
    }
    server.say(&notice("id=own;msg-id=subgift;msg-param-recipient-display-name=Zed")).await;
    let history = s.services.hub.history();
    let labels: Vec<_> = history.iter().map(|m| m.event.as_ref().unwrap().label.as_str()).collect();
    assert_eq!(labels, ["Дарит 3 подписки", "Дарит подписку → Zed"]);
    assert!(history.iter().all(|m| m.source == "twitch:somechan"));
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn the_same_message_heard_in_two_connected_rooms_is_shown_once() {
    let (s, mut servers) = rig();
    let (a, server_a) = join(&s.services, &mut servers, "somechan").await;
    let (b, server_b) = join(&s.services, &mut servers, "otherchan").await;

    server_a.say(&line("PRIVMSG", "somechan", "100", "id=copy-a;source-id=orig;source-room-id=200")).await;
    server_b.say(&line("PRIVMSG", "otherchan", "300", "id=copy-b;source-id=orig;source-room-id=200")).await;
    let history = s.services.hub.history();
    assert_eq!(history.len(), 1, "{:?}", ids(&s.services));
    assert_eq!((history[0].id.as_str(), history[0].channel.as_str()), ("tw:orig", "somechan"));

    // The second room's deletion names its own copy, which that connector remembers.
    server_b.say(&format!("@room-id=300;target-msg-id=copy-b {SERVER} CLEARMSG #otherchan :hi there")).await;
    assert!(ids(&s.services).is_empty());
    a.stop();
    b.stop();
}

#[tokio::test(start_paused = true)]
async fn partner_names_arrive_with_later_messages_and_never_delay_one() {
    let (s, mut servers) = rig();
    s.http.room(PARTNER, "partner", "Partner", AVATAR);
    let (chat, server) = join(&s.services, &mut servers, "somechan").await;
    let msg = |tags: &str| line("PRIVMSG", "somechan", OURS, tags);

    server.say(&msg("id=c1;source-id=o1;source-room-id=200")).await;
    server.say(&msg("id=c2;source-id=o2;source-room-id=200")).await;
    server.say(&msg("id=c3")).await;
    let history = s.services.hub.history();
    // The first message left before the lookup could finish; the next ones carry the answer.
    assert_eq!(history[0].via, Some(via_room(PARTNER)));
    let known = Via { room: PARTNER.into(), name: Some("Partner".into()), avatar: Some(AVATAR.into()) };
    assert_eq!(history[1].via, Some(known));
    assert_eq!(history[2].via, None);
    assert_eq!(s.http.count(), 2, "one lookup for the room");
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn the_first_partner_message_goes_out_before_its_name_is_known() {
    let (s, mut servers) = rig();
    // A service that is slow to answer: the message must not wait for it.
    s.http.hang(&format!("{}{PARTNER}", super::rooms::FFZ));
    s.http.answer(&format!("{}{PARTNER}", super::rooms::BTTV), 200, serde_json::json!({"avatar": AVATAR}));
    let (chat, server) = join(&s.services, &mut servers, "somechan").await;
    let msg = |tags: &str| line("PRIVMSG", "somechan", OURS, tags);

    server.say(&msg("id=c1;source-id=o1;source-room-id=200")).await;
    assert_eq!(s.services.hub.history()[0].via, Some(via_room(PARTNER)));
    server.say(&msg("id=c2;source-id=o2;source-room-id=200")).await;
    assert_eq!(s.services.hub.history()[1].via, Some(via_room(PARTNER)), "the lookup is still running");
    tokio::time::advance(Duration::from_secs(7)).await;
    settle().await;
    server.say(&msg("id=c3;source-id=o3;source-room-id=200")).await;
    let via = s.services.hub.history()[2].via.clone().unwrap();
    assert_eq!((via.name, via.avatar.as_deref()), (None, Some(AVATAR)));
    chat.stop();
}

#[tokio::test(start_paused = true)]
async fn stopping_the_connector_ends_the_lookups() {
    let (s, mut servers) = rig();
    s.http.hang(&format!("{}{PARTNER}", super::rooms::FFZ));
    s.http.hang(&format!("{}{PARTNER}", super::rooms::BTTV));
    let (chat, server) = join(&s.services, &mut servers, "somechan").await;
    server.say(&line("PRIVMSG", "somechan", OURS, "id=c1;source-id=o1;source-room-id=200")).await;
    assert_eq!(s.http.count(), 2);
    chat.stop();
    tokio::time::advance(Duration::from_secs(30)).await;
    settle().await;
    assert_eq!(s.http.count(), 2);
}
