//! Everything that talks to the outside world, assembled: the network client, the platform
//! connectors, emotes, the image cache, the rules that run on every message, and accounts.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Value, json};
use streamchat_accounts::{Accounts, AccountsOptions};
use streamchat_core::clock::{Clock, SystemClock};
use streamchat_core::hub::{Hub, MentionTest};
use streamchat_core::model::{Message, Part, Platform, State, Status};
use streamchat_core::services::{EmoteBook, NoRawLog, Prefetch, RawLog, Services};
use streamchat_core::store::FileStore;
use streamchat_core::{Connector, t};
use streamchat_emotes::{EmoteFiles, Emotes, SevenTv};
use streamchat_net::supervisor::{RouteSource, RouteState, RouteSupervisor, SupervisorOptions};
use streamchat_net::{NetClient, NetOptions, parse_proxy};
use streamchat_pics::{PicEvent, Pics};
use streamchat_rules::cleaner::Mentions;
use streamchat_rules::commands::BoxFuture;
use streamchat_rules::{
    Antispam, AntispamSettings, Commands, EmoteImage, EmoteLookup, LookupError, RulesSink, SevenTvEmote, filters,
};
use streamchat_youtube::{RouteKind, YouTube};
use tokio::runtime::Handle;

use crate::app::Paths;
use crate::config::{AutoFeature, Config, ConfigStore, name_list};
use crate::connectors::ConnectorSet;
use crate::pictures::Pictures;

/// Before a moderator's chat command changes the rules, a copy of the settings is kept, but not
/// more often than this.
const FILTER_COPY_EVERY_MS: u64 = 10 * 60 * 1000;
/// Test messages arrive one by one, like a real chat.
const TEST_MESSAGE_GAP: Duration = Duration::from_millis(450);
/// How long the answer to a settings page waits for the pictures it just asked for. The pages give
/// up on a request after 15 seconds.
const PICTURES_WAIT: Duration = Duration::from_secs(if cfg!(test) { 60 } else { 8 });

pub struct Engine {
    pub net: NetClient,
    pub emotes: Arc<Emotes>,
    pub seventv: Arc<SevenTv>,
    pub pics: Arc<Pics>,
    pub accounts: Arc<Accounts>,
    pub avatars: Arc<crate::avatars::Avatars>,
    youtube: Arc<YouTube>,
    route: Arc<RouteSupervisor>,
    connectors: ConnectorSet,
    commands: Arc<Commands>,
    services: Services,
    rules: Arc<Rules>,
    rt: Handle,
}

/// Where the rules of the settings live: read by the commands, written by the settings page and
/// by moderators in chat.
pub struct Rules {
    hub: Arc<Hub>,
    config: Arc<ConfigStore>,
    pics: Arc<Pics>,
    clock: Arc<dyn Clock>,
    last_copy: AtomicU64,
    own: Arc<OwnChannels>,
    /// Held while the filters are read, changed and stored again.
    edit: Mutex<()>,
    /// Set right after this was made: each needs the other.
    pictures: OnceLock<Arc<Pictures>>,
}

/// The streamer's own channels: the first of each platform in the settings. Whoever moderates one
/// of the others (a guest's, say) has no say in what the streamer's viewers see.
#[derive(Default)]
struct OwnChannels {
    /// Connector keys.
    keys: Mutex<Vec<String>>,
    youtube: OnceLock<Weak<YouTube>>,
}

impl OwnChannels {
    /// Takes the first entry of each list. One that cannot be read counts too: a typo in the
    /// streamer's own channel must not hand its place to the guest below.
    fn set(&self, config: &Config) {
        let youtube = match config.youtube.first() {
            Some(input) => streamchat_youtube::parse_input(input, false),
            None => config.youtube_videos.first().and_then(|input| streamchat_youtube::parse_input(input, true)),
        };
        let twitch = config.twitch.first().and_then(|input| streamchat_twitch::normalize_channel(input));
        let kick = config.kick.first().and_then(|input| streamchat_kick::normalize_channel(input));
        let keys = [
            youtube.map(|target| target.key()),
            twitch.map(|login| format!("twitch:{login}")),
            kick.map(|target| format!("kick:{}", target.slug)),
        ];
        *self.keys.lock() = keys.into_iter().flatten().collect();
    }

    /// As [`Message::source`] values.
    fn sources(&self) -> Vec<String> {
        let youtube = self.youtube.get().and_then(Weak::upgrade);
        let keys = self.keys.lock().clone();
        keys.into_iter()
            .flat_map(|key| match &youtube {
                Some(yt) if key.starts_with("youtube:") => yt.sources_of(&key),
                _ => vec![key],
            })
            .collect()
    }
}

impl Rules {
    /// Stores new filters, tells every page and starts fetching the images they use.
    pub fn set(&self, filters_in: Value, origin: Option<&str>) {
        let _edit = self.edit.lock();
        self.store(filters_in, origin);
    }

    fn store(&self, mut filters_in: Value, origin: Option<&str>) {
        if let Some(pictures) = self.pictures.get() {
            // From a page that has not heard yet that a picture is here now.
            for address in foreign_images(&filters_in) {
                if let Some(local) = pictures.local_name(&address) {
                    filters::replace_image(&mut filters_in, &address, &local);
                }
            }
        }
        self.config.update(|c| c.filters = filters_in.clone());
        self.publish(filters_in, origin);
    }

    /// Tells every page about filters that are in the settings already.
    fn publish(&self, filters_in: Value, origin: Option<&str>) {
        self.pics.prefetch(filters::image_urls(&filters_in), true);
        if let Some(pictures) = self.pictures.get() {
            pictures.want(&foreign_images(&filters_in));
        }
        self.hub.set_filters(filters_in, origin);
    }

    /// Applies a patch from the settings page (see `filters::merge` for the semantics). Returns
    /// the images it brought in that have to be downloaded first.
    pub fn patch(&self, patch: &Value, rule_ops: &Value, origin: Option<&str>) -> Vec<String> {
        let _edit = self.edit.lock();
        let before = foreign_images(&self.hub.filters());
        self.store(filters::merge(&self.hub.filters(), patch, rule_ops), origin);
        let mut new = foreign_images(&self.hub.filters());
        new.retain(|address| !before.contains(address));
        new
    }

    #[cfg(test)]
    pub fn pictures(&self) -> &Arc<Pictures> {
        self.pictures.get().expect("made with the engine")
    }

    /// Waits a moment for the pictures of `addresses`. Returns what to tell the person who saved
    /// them if some did not come.
    pub async fn pictures_warning(&self, addresses: &[String]) -> Option<String> {
        let pictures = self.pictures.get().filter(|_| !addresses.is_empty())?;
        crate::pictures::warning(&pictures.settle(addresses, PICTURES_WAIT).await)
    }

    /// The same for all pictures in the settings, after they were replaced as a whole.
    pub async fn all_pictures_warning(&self) -> Option<String> {
        self.pictures_warning(&foreign_images(&self.hub.filters())).await
    }

    /// The picture at `address` is one of the uploaded ones now.
    fn picture_ready(&self, address: &str, local: &str) {
        let _edit = self.edit.lock();
        // In place: the settings may have been replaced a moment ago, with the pages not told yet.
        self.config.update(|c| filters::replace_image(&mut c.filters, address, local));
        let mut shown = (*self.hub.filters()).clone();
        if filters::replace_image(&mut shown, address, local) {
            self.hub.set_filters(shown, None);
        }
    }
}

/// Images in the filters that the pages must not load themselves.
fn foreign_images(filters_in: &Value) -> Vec<String> {
    let mut all = filters::image_urls(filters_in);
    all.retain(|address| Pictures::is_foreign(address));
    all
}

/// Whether a message mentions the streamer, as docks decide it (`isHl` in `web/js/chat-core.js`).
fn mention_test(filters_in: &Value, me: &[String]) -> Option<MentionTest> {
    let settings = &filters_in["highlight"];
    if !settings.is_object() || settings["enabled"] == json!(false) {
        return None;
    }
    let list = |key: &str| -> Vec<String> {
        let items = settings[key].as_array().into_iter().flatten();
        items.filter_map(Value::as_str).map(str::to_string).collect()
    };
    let key = |name: &str| name.trim().to_lowercase().trim_start_matches('@').to_string();
    let people: HashSet<String> = list("users").iter().map(|n| key(n)).filter(|n| !n.is_empty()).collect();
    let words = Mentions::new(&list("words"), &me[..me.len().min(50)]);
    Some(Box::new(move |m| {
        if m.is_owner() {
            return false;
        }
        if people.contains(&key(&m.user.name)) {
            return true;
        }
        let texts = m.parts.iter().filter_map(|p| match p {
            Part::Text { v } => Some(v.as_str()),
            Part::Emote(_) => None,
        });
        let mut text = texts.collect::<Vec<_>>().join(" ");
        if let Some(whom) = &m.reply {
            text.push_str(" @");
            text.push_str(whom);
        }
        words.found_in(&text)
    }))
}

impl RulesSink for Rules {
    fn filters(&self) -> Arc<Value> {
        self.hub.filters()
    }

    fn apply_filters(&self, filters_in: Value) {
        // So the settings page can offer "put the replacements back as they were".
        let now = self.clock.now_ms();
        if now.saturating_sub(self.last_copy.load(Ordering::Acquire)) > FILTER_COPY_EVERY_MS {
            self.last_copy.store(now, Ordering::Release);
            self.config.snapshot("filters");
        }
        self.set(filters_in, None);
    }

    fn journal(&self, platform: Platform, user: &str, ok: bool, text: &str) {
        self.hub.modlog(platform, user, ok, text);
    }

    fn own_channels(&self) -> Vec<String> {
        self.own.sources()
    }
}

/// Emote lookups for moderator commands: loaded sets first, then the 7TV catalogue.
struct Lookup {
    emotes: Arc<Emotes>,
    seventv: Arc<SevenTv>,
}

fn seventv_result(
    r: Result<streamchat_emotes::Found, streamchat_emotes::LookupError>,
) -> Result<SevenTvEmote, LookupError> {
    match r {
        Ok(found) => Ok(SevenTvEmote { id: found.image.id, name: found.image.name, url: found.image.url }),
        Err(e) => Err(LookupError { message: e.message(), not_found: e.not_found() }),
    }
}

impl EmoteLookup for Lookup {
    fn find_loaded(&self, name: &str) -> Option<EmoteImage> {
        self.emotes.find(name).map(|e| EmoteImage { name: e.name, url: e.url })
    }

    fn seventv_by_id<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<SevenTvEmote, LookupError>> {
        Box::pin(async move { seventv_result(self.seventv.get_emote(id).await) })
    }

    fn seventv_by_name<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<SevenTvEmote, LookupError>> {
        Box::pin(async move { seventv_result(self.seventv.find_by_name(name).await) })
    }
}

/// Shows the route to throttled services in docks: a row when something is unusual, nothing
/// when chats are simply reached directly.
fn show_route(hub: &Hub, state: &RouteState) {
    for (key, status) in [("app:route", state.status()), ("app:proxy", state.proxy_status())] {
        match status {
            Some(status) => hub.set_status(key, status),
            None => hub.drop_status(key),
        }
    }
}

impl Engine {
    pub fn start(
        hub: &Arc<Hub>,
        config: &Arc<ConfigStore>,
        paths: &Paths,
        rt: &Handle,
        rawlog: Option<Arc<dyn RawLog>>,
        twitch_client_id: Option<String>,
    ) -> Engine {
        streamchat_net::register_locales();
        streamchat_emotes::register_locales();
        streamchat_pics::register_locales();
        streamchat_rules::register_locales();
        streamchat_twitch::register_locales();
        streamchat_youtube::register_locales();
        streamchat_kick::register_locales();
        streamchat_accounts::register_locales();

        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        let net = NetClient::new(NetOptions::default());
        let http = Arc::new(net.clone());
        let store = Arc::new(FileStore::new(paths.state.clone()));

        // The supervisor decides how throttled services are reached and keeps re-checking.
        let youtube_cell: Arc<OnceLock<Arc<YouTube>>> = Arc::new(OnceLock::new());
        let mut route_options = SupervisorOptions::new(net.clone(), store.clone(), rt.clone(), clock.clone());
        route_options.configured = parse_proxy(&config.read(|c| c.proxy.clone())).ok().flatten();
        route_options.needed = config.read(|c| !c.youtube.is_empty() || !c.youtube_videos.is_empty());
        let (route_hub, route_youtube) = (Arc::downgrade(hub), youtube_cell.clone());
        route_options.on_change = Arc::new(move |state: &RouteState| {
            if let Some(hub) = route_hub.upgrade() {
                show_route(&hub, state);
            }
            if let Some(youtube) = route_youtube.get() {
                youtube.set_route_kind(match state.source {
                    RouteSource::Bypass => RouteKind::Bypass,
                    RouteSource::Proxy => RouteKind::Proxy,
                    RouteSource::Direct | RouteSource::None => RouteKind::Direct,
                });
            }
        });
        let route = RouteSupervisor::start(route_options);

        let pic_hub = Arc::downgrade(hub);
        let pics =
            Arc::new(Pics::new(paths.pics.clone(), http.clone(), rt.clone(), clock.clone(), move |event: PicEvent| {
                if let Some(hub) = pic_hub.upgrade() {
                    hub.notify("pic", &event);
                }
            }));

        let emote_files = EmoteFiles {
            sets_dir: Some(paths.emotes.clone()),
            youtube_file: Some(paths.state.join("youtube-emoji.json")),
        };
        let emotes = Emotes::new(http.clone(), emote_files, rt.clone(), clock.clone());
        emotes.set_prefetch(pics.clone());
        // Follow emote-set changes made by moderators during the stream as they happen.
        emotes.set_live(http.clone());
        let seventv = Arc::new(SevenTv::new(http.clone(), clock.clone()));

        let services = Services {
            hub: hub.clone(),
            http: http.clone(),
            ws: http.clone(),
            emotes: emotes.clone(),
            pics: pics.clone(),
            store,
            clock: clock.clone(),
            route: route.clone(),
            rawlog: rawlog.unwrap_or_else(|| Arc::new(NoRawLog)),
            rt: rt.clone(),
        };

        let own = Arc::new(OwnChannels::default());
        let rules = Arc::new(Rules {
            hub: hub.clone(),
            config: config.clone(),
            pics: pics.clone(),
            clock: clock.clone(),
            last_copy: AtomicU64::new(0),
            own: own.clone(),
            edit: Mutex::new(()),
            pictures: OnceLock::new(),
        });
        let ready = Arc::downgrade(&rules);
        let on_ready = move |address: &str, local: &str| {
            if let Some(rules) = ready.upgrade() {
                rules.picture_ready(address, local);
            }
        };
        let pictures = Pictures::new(paths.images.clone(), net.clone(), rt.clone(), Box::new(on_ready));
        let _ = rules.pictures.set(pictures);
        hub.set_mention_tests(mention_test);
        // Filters are stored as the user left them; pages always get the validated form.
        rules.publish(filters::sanitize(&config.read(|c| c.filters.clone())), None);

        let lookup = Arc::new(Lookup { emotes: emotes.clone(), seventv: seventv.clone() });
        let commands = Arc::new(Commands::new(lookup, rules.clone(), clock.clone(), rt.clone()));
        let antispam = Arc::new(Antispam::new());
        install_message_hook(hub, &commands, &antispam, &pics, &clock);
        install_auto_feature(hub, config, own.clone());

        let accounts_hub = Arc::downgrade(hub);
        let accounts = Arc::new(Accounts::new(AccountsOptions {
            http: http.clone(),
            rt: rt.clone(),
            clock: clock.clone(),
            dir: paths.state.clone(),
            twitch_client_id,
            on_change: Arc::new(move |state: Value| {
                if let Some(hub) = accounts_hub.upgrade() {
                    hub.set_extra("accounts", state.clone());
                    hub.notify("accounts", &state);
                }
            }),
        }));
        hub.set_extra("accounts", accounts.snapshot());

        let youtube = YouTube::new(services.clone());
        let _ = youtube_cell.set(youtube.clone());
        let _ = own.youtube.set(Arc::downgrade(&youtube));
        let avatars = crate::avatars::Avatars::new(http.clone(), rt.clone());
        Engine {
            avatars,
            net,
            emotes,
            seventv,
            pics,
            accounts,
            youtube,
            route,
            connectors: ConnectorSet::new(),
            commands,
            services,
            rules,
            rt: rt.clone(),
        }
    }

    pub fn rules(&self) -> &Arc<Rules> {
        &self.rules
    }

    /// Starts, keeps or stops connectors so that they match the channel lists of `config`.
    /// Returns a warning about the 7TV setting when its value could not be understood.
    pub fn apply_channels(&self, config: &Config) -> Option<String> {
        let hub = &self.services.hub;
        hub.drop_statuses_with_prefix("bad:");
        let mut wanted: Vec<Arc<dyn Connector>> = Vec::new();
        let bad = |platform: &str, input: &str| {
            let status = Status::new(platform, input, State::Error, t!("Channels.Bad"))
                .detail(streamchat_core::i18n::t(&format!("Channels.Hint.{platform}")));
            hub.set_status(&format!("bad:{platform}:{input}"), status);
        };

        for (list, prefer_video) in [(&config.youtube, false), (&config.youtube_videos, true)] {
            for input in list {
                match streamchat_youtube::parse_input(input, prefer_video) {
                    Some(target) => wanted.push(self.youtube.connector(target)),
                    None => bad("youtube", input),
                }
            }
        }
        let mut twitch_logins = Vec::new();
        for input in &config.twitch {
            match streamchat_twitch::normalize_channel(input) {
                Some(login) => {
                    wanted.push(streamchat_twitch::TwitchChat::new(&login, self.services.clone()));
                    twitch_logins.push(login);
                }
                None => bad("twitch", input),
            }
        }
        for input in &config.kick {
            match streamchat_kick::normalize_channel(input) {
                Some(target) => wanted.push(streamchat_kick::KickChat::new(target, self.services.clone())),
                None => bad("kick", input),
            }
        }

        self.route.set_needed(!config.youtube.is_empty() || !config.youtube_videos.is_empty());
        self.rules.own.set(config);
        self.emotes.set_in_use(!wanted.is_empty());
        let (started, stopped) = self.connectors.apply(wanted);
        log::info!(target: "app", "connectors: {} running ({started} started, {stopped} stopped)", self.connectors.keys().len());
        self.accounts.set_channels(twitch_logins);
        self.emotes.configure(&config.seventv_set, config.seventv_youtube)
    }

    /// The proxy setting changed.
    pub fn apply_proxy(&self, proxy: &str) {
        self.route.set_configured_proxy(parse_proxy(proxy).ok().flatten());
    }

    /// "Find the stream now" for every channel.
    pub fn refresh(&self) {
        self.connectors.refresh_all();
    }

    /// Sends the demo messages: to everyone (visible on stream), or only to previews.
    /// Returns how many previews will get them in the second case.
    pub fn send_test(&self, preview: bool, pid: Option<String>) -> usize {
        let hub = self.services.hub.clone();
        let previews = if preview { hub.preview_count(pid.as_deref()) } else { 0 };
        let mut messages = crate::samples::test(streamchat_core::i18n::lang(), self.services.clock.now_ms());
        if preview {
            messages.push(streamchat_rules::filters_demo_message());
        }
        self.rt.spawn(async move {
            for msg in messages {
                if preview {
                    hub.push_preview(msg, pid.as_deref());
                } else {
                    hub.push(msg);
                }
                tokio::time::sleep(TEST_MESSAGE_GAP).await;
            }
        });
        previews
    }

    /// The names the streamer is known by, for highlighting mentions in docks.
    pub fn streamer_names(config: &Config) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        let mut add = |name: String| {
            let name = name.trim().trim_start_matches('@').to_string();
            if !name.is_empty() && !name.contains(['/', ':']) && !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                names.push(name);
            }
        };
        for input in &config.youtube {
            add(input.clone());
        }
        for input in &config.twitch {
            add(streamchat_twitch::normalize_channel(input).unwrap_or_default());
        }
        for input in &config.kick {
            add(streamchat_kick::normalize_channel(input).map(|k| k.slug).unwrap_or_default());
        }
        names
    }

    /// Stops everything that runs in the background and writes pending state to disk.
    pub fn stop(&self) {
        self.connectors.stop_all();
        self.route.stop();
        self.commands.stop();
        if let Some(pictures) = self.rules.pictures.get() {
            pictures.stop();
        }
        self.accounts.stop();
        self.youtube.flush_seen();
        self.pics.stop();
    }

    /// One-line facts for the diagnostic report.
    pub fn report(&self) -> Value {
        json!({
            "route": self.net.route().label(),
            "connectors": self.connectors.keys(),
            "emotes": { "loaded": self.emotes.has_emotes(), "global": self.emotes.global_len() },
            "pics": self.pics.stats(),
        })
    }
}

/// Runs on every real message before it is stored and sent: moderator commands, anti-spam marks,
/// the repeat key, and an early start on its images.
fn install_message_hook(
    hub: &Arc<Hub>,
    commands: &Arc<Commands>,
    antispam: &Arc<Antispam>,
    pics: &Arc<Pics>,
    clock: &Arc<dyn Clock>,
) {
    let weak: Weak<Hub> = Arc::downgrade(hub);
    let (commands, antispam, pics, clock) = (commands.clone(), antispam.clone(), pics.clone(), clock.clone());
    hub.add_push_hook(move |msg| {
        commands.handle(msg);
        if let Some(hub) = weak.upgrade() {
            let settings = AntispamSettings::from_filters(&hub.filters());
            antispam.check(msg, &settings, clock.now_ms());
        }
        msg.rk = streamchat_rules::repeat_key(msg);
        // Start downloading this message's images before any page asks for them.
        let mut urls: Vec<String> = msg
            .parts
            .iter()
            .filter_map(|p| match p {
                Part::Emote(e) if !e.url.is_empty() => Some(e.url.clone()),
                _ => None,
            })
            .collect();
        urls.extend(msg.user.badges.iter().filter_map(|b| b.url.clone()));
        if !urls.is_empty() {
            pics.prefetch(urls, true);
        }
    });
}

/// Shows messages on screen by themselves, as chosen in the dock settings (`dock.autoFeature`):
/// from moderators, from VIPs, from named people. Each is queued like a click on "Show on screen",
/// so the queue limit holds.
fn install_auto_feature(hub: &Arc<Hub>, config: &Arc<ConfigStore>, own: Arc<OwnChannels>) {
    let weak: Weak<Hub> = Arc::downgrade(hub);
    let config = config.clone();
    hub.add_stored_hook(move |msg| {
        let (auto, on) = config.read(|c| (AutoFeature::from_dock(&c.dock), c.featured_on));
        if !on || !auto.is_on() {
            return;
        }
        let mut auto = auto;
        if !msg.source.is_empty() && !own.sources().contains(&msg.source) {
            // The badges of a guest's channel say nothing here; people chosen by name still do.
            (auto.mods, auto.vips) = (false, false);
        }
        let hidden = config.read(|c| c.hidden_users.clone());
        if auto_feature_wanted(&auto, &hidden, msg)
            && let Some(hub) = weak.upgrade()
        {
            // Not found (already gone) or the queue is full: nothing to do.
            let _ = hub.feature(&msg.id, true);
        }
    });
}

/// Never events, commands, tests, spam, or people kept off the stream; the streamer's own messages
/// only when named.
fn auto_feature_wanted(auto: &AutoFeature, hidden_users: &str, msg: &Message) -> bool {
    if msg.id.is_empty() || msg.test || msg.cmd || msg.event.is_some() || msg.hidden || msg.spam.is_some() {
        return false;
    }
    // "!command": a "!" followed by a letter or digit (the chat on stream hides those).
    let text = msg.plain_text();
    let mut chars = text.trim_start().chars();
    if chars.next() == Some('!') && chars.next().is_some_and(char::is_alphanumeric) {
        return false;
    }
    let has = |kind: &str| msg.user.badges.iter().any(|b| b.kind == kind);
    let name = msg.user.name.trim().trim_start_matches('@').to_lowercase();
    if name.is_empty() || has("bot") {
        return false;
    }
    let chosen = auto.users.contains(&name) || (auto.mods && has("moderator")) || (auto.vips && has("vip"));
    // The list can be long: it is read only for the few messages that would be shown.
    chosen && !name_list(hidden_users).contains(&name)
}

/// A helper for emote books used behind the trait object.
#[allow(dead_code)]
fn _assert_book(_: &dyn EmoteBook) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_channels_are_the_first_of_each_list() {
        let list = |items: &[&str]| -> Vec<String> { items.iter().map(|s| s.to_string()).collect() };
        let own = OwnChannels::default();
        own.set(&Config {
            twitch: list(&["https://twitch.tv/Streamer", "guest"]),
            kick: list(&["Streamer", "guest"]),
            youtube: list(&["UCaaaaaaaaaaaaaaaaaaaaaa", "@guest"]),
            youtube_videos: list(&["dQw4w9WgXcQ"]),
            ..Config::default()
        });
        assert_eq!(own.sources(), ["youtube:ch:UCaaaaaaaaaaaaaaaaaaaaaa", "twitch:streamer", "kick:streamer"]);
        // A mistyped channel keeps its place; without channels the first broadcast link counts.
        own.set(&Config {
            twitch: list(&["not a channel!", "guest"]),
            youtube_videos: list(&["dQw4w9WgXcQ"]),
            ..Config::default()
        });
        assert_eq!(own.sources(), ["youtube:v:dQw4w9WgXcQ"]);
    }

    #[test]
    fn mentions_are_what_docks_highlight() {
        let message = |name: &str, badge: Option<&str>, text: &str, reply: Option<&str>| -> Message {
            let badges: Vec<Value> = badge.iter().map(|b| json!({ "type": b, "title": "" })).collect();
            serde_json::from_value(json!({
                "id": "t:1", "platform": "twitch", "channel": "streamer", "ts": 1, "reply": reply,
                "user": { "name": name, "color": "", "badges": badges },
                "parts": [{ "t": "text", "v": text }],
            }))
            .unwrap()
        };
        let me = ["Streamer".to_string()];
        let settings = json!({ "highlight": { "enabled": true, "words": ["giveaway"], "users": [" @Friend "] } });
        let test = mention_test(&settings, &me).unwrap();
        assert!(test(&message("a", None, "hi @streamer", None)));
        assert!(test(&message("a", None, "when is the Giveaway?", None)));
        assert!(test(&message("FRIEND", None, "hi", None)));
        assert!(test(&message("a", None, "yes", Some("Streamer"))), "an answer to the streamer");
        assert!(!test(&message("a", None, "hi", Some("Other"))));
        assert!(!test(&message("Streamer", Some("broadcaster"), "Streamer: giveaway", None)), "one's own message");
        for off in [json!({ "highlight": { "enabled": false, "words": ["giveaway"] } }), json!({}), json!(null)] {
            assert!(mention_test(&off, &me).is_none());
        }
    }
}
