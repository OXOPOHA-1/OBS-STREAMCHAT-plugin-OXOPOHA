//! Everything that talks to the outside world, assembled: the network client, the platform
//! connectors, emotes, the image cache, the rules that run on every message, and accounts.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use serde_json::{Value, json};
use streamchat_accounts::{Accounts, AccountsOptions};
use streamchat_core::clock::{Clock, SystemClock};
use streamchat_core::hub::Hub;
use streamchat_core::model::{Message, Part, Platform, State, Status};
use streamchat_core::services::{EmoteBook, NoRawLog, Prefetch, RawLog, Services};
use streamchat_core::store::FileStore;
use streamchat_core::{Connector, t};
use streamchat_emotes::{EmoteFiles, Emotes, SevenTv};
use streamchat_net::supervisor::{RouteSource, RouteState, RouteSupervisor, SupervisorOptions};
use streamchat_net::{NetClient, NetOptions, parse_proxy};
use streamchat_pics::{PicEvent, Pics};
use streamchat_rules::commands::BoxFuture;
use streamchat_rules::{
    Antispam, AntispamSettings, Commands, EmoteImage, EmoteLookup, LookupError, RulesSink, SevenTvEmote, filters,
};
use streamchat_youtube::{RouteKind, YouTube};
use tokio::runtime::Handle;

use crate::app::Paths;
use crate::config::{AutoFeature, Config, ConfigStore, name_list};
use crate::connectors::ConnectorSet;

/// Before a moderator's chat command changes the rules, a copy of the settings is kept, but not
/// more often than this.
const FILTER_COPY_EVERY_MS: u64 = 10 * 60 * 1000;
/// Test messages arrive one by one, like a real chat.
const TEST_MESSAGE_GAP: Duration = Duration::from_millis(450);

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
}

impl Rules {
    /// Stores new filters, tells every page and starts fetching the images they use.
    pub fn set(&self, filters_in: Value, origin: Option<&str>) {
        self.config.update(|c| c.filters = filters_in.clone());
        self.pics.prefetch(filters::image_urls(&filters_in), true);
        self.hub.set_filters(filters_in, origin);
    }

    /// Applies a patch from the settings page (see `filters::merge` for the semantics).
    pub fn patch(&self, patch: &Value, rule_ops: &Value, origin: Option<&str>) -> Arc<Value> {
        let merged = filters::merge(&self.hub.filters(), patch, rule_ops);
        self.set(merged, origin);
        self.hub.filters()
    }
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

        let rules = Arc::new(Rules {
            hub: hub.clone(),
            config: config.clone(),
            pics: pics.clone(),
            clock: clock.clone(),
            last_copy: AtomicU64::new(0),
        });
        // Filters are stored as the user left them; pages always get the validated form.
        let initial = filters::sanitize(&config.read(|c| c.filters.clone()));
        pics.prefetch(filters::image_urls(&initial), true);
        hub.set_filters(initial, None);

        let lookup = Arc::new(Lookup { emotes: emotes.clone(), seventv: seventv.clone() });
        let commands = Arc::new(Commands::new(lookup, rules.clone(), clock.clone(), rt.clone()));
        let antispam = Arc::new(Antispam::new());
        install_message_hook(hub, &commands, &antispam, &pics, &clock);
        install_auto_feature(hub, config);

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
        let (started, stopped) = self.connectors.apply(wanted);
        log::info!(target: "app", "connectors: {} running ({started} started, {stopped} stopped)", self.connectors.keys().len());
        self.accounts.set_channels(twitch_logins);
        let warning = self.emotes.configure(&config.seventv_set, config.seventv_youtube);
        let _ = self.emotes.ensure_global();
        warning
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
        let mut messages = streamchat_rules::test_messages(self.services.clock.now_ms());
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
fn install_auto_feature(hub: &Arc<Hub>, config: &Arc<ConfigStore>) {
    let weak: Weak<Hub> = Arc::downgrade(hub);
    let config = config.clone();
    hub.add_stored_hook(move |msg| {
        let (auto, on) = config.read(|c| (AutoFeature::from_dock(&c.dock), c.featured_on));
        if !on || !auto.is_on() {
            return;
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
    if name.is_empty() || has("bot") || name_list(hidden_users).contains(&name) {
        return false;
    }
    auto.users.contains(&name) || (auto.mods && has("moderator")) || (auto.vips && has("vip"))
}

/// A helper for emote books used behind the trait object.
#[allow(dead_code)]
fn _assert_book(_: &dyn EmoteBook) {}
