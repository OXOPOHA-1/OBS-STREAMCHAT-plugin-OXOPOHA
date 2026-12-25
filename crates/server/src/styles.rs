//! Which style every chat gets, and what people do with their styles.
//!
//! A style is a design (`streamchat_stage::design`). The plugin brings many of them, the *presets*
//! (`streamchat_stage::presets`), most in several sets of colours, and people save their own
//! ([`Style`]). This module turns the name of a style into the settings a chat gets, and keeps
//! the hub current when anything about them changes.
//!
//! # References
//!
//! `plates` is a preset, `plates/rose` the same one in other colours, `u_18f2…` a style of the
//! user. A reference that leads nowhere is no reason to show nothing: the style in use counts
//! then, and if that one is gone too, the first preset.
//!
//! # Styles as old as the plugin
//!
//! Eleven presets were there before there were designs, and scenes refer to them. At that time all
//! chats together had one setting for the icons, the badges, the pictures of people, the number of
//! messages and the time they stay. Now each style has its own. Whoever had changed one of these
//! must not find another chat after an update. So that person gets a copy of the style with the
//! look it had ([`Styles::keep_look`]), and `neon` in a scene means this copy from then on; the
//! preset itself is `neon/` there.
//!
//! That is the *spelling of scenes*. The settings file uses it for the style in use as well,
//! because an older version reads both, and so do the addresses of pages somebody may have written
//! down (`?style=neon`). Everybody else says `neon` for the preset and `u_first_neon` for the copy:
//! [`from_scene`] and [`for_scene`] translate.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};

use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use streamchat_core::hub::Hub;
use streamchat_core::{i18n, look, t};
use streamchat_stage::design::{Design, Node};
use streamchat_stage::presets::{self, FIRST, Found, GROUPS};

use crate::config::{Config, ConfigStore};

pub mod api;
mod files;
pub(crate) mod saved;
#[cfg(test)]
mod tests;

pub(crate) use files::{keep_inside, name_hosts, pictures_of};
pub use saved::Style;

/// So many styles of their own can people have. The copies described above do not count.
const MOST: usize = 50;
/// The beginning of the id of such a copy; the id of the preset follows.
const COPY: &str = "u_first_";
/// The beginning of the name of a view that belongs to a style and not to a chat source.
const STYLE_VIEW: &str = "style:";

/// Why something was not done with a style. The text is ready to show.
#[derive(Debug, PartialEq, Eq)]
pub struct StyleError(pub String);

/// The view of the hub with the settings of this style. In the name of a view the reference stands
/// as in a scene, so that the end of an address can be used as it is.
pub fn style_view(reference: &str) -> String {
    let slash = if is_first(reference) { "/" } else { "" };
    format!("{STYLE_VIEW}{reference}{slash}")
}

// ---- references

/// Whether this is one of the styles that are as old as the plugin.
pub(crate) fn is_first(id: &str) -> bool {
    presets::find(id).is_some_and(|found| found.preset.group == FIRST && found.preset.id == id)
}

/// Whether a version from before there were designs knew the style in use. It took the standard one
/// otherwise.
pub(crate) fn was_known(config: &Config) -> bool {
    is_first(&config.default_style) || config.styles.iter().any(|s| s.id == config.default_style)
}

/// The preset whose copy this is.
fn copy_of(id: &str) -> Option<&str> {
    id.strip_prefix(COPY).filter(|id| is_first(id))
}

fn copy_name(id: &str) -> String {
    t!("Style.AsBefore", name = presets::find(id).map(|found| preset_name(&found)).unwrap_or_default())
}

/// The copy somebody needs to whom one of the oldest styles looked different from what it is now:
/// with the settings that all chats had together. `None`: it looks the same, the copy is there, or
/// the person has deleted it.
fn as_before(config: &Config, reference: &str) -> Option<Style> {
    let id = format!("{COPY}{reference}");
    if config.styles.iter().any(|s| s.id == id) || config.deleted_copies.iter().any(|d| d == reference) {
        return None;
    }
    let preset = look::builtin_look(reference)?;
    let mut before = preset.clone();
    for key in look::MOVED {
        before[key] = config.chat.get(key)?.clone();
    }
    (before != preset).then(|| Style {
        id,
        name: copy_name(reference),
        from: Some(reference.to_string()),
        look: Some(before),
        ..Style::default()
    })
}

/// What a reference in a scene or in the settings file means, as everybody else says it.
pub fn from_scene(config: &Config, reference: &str) -> String {
    let copy = format!("{COPY}{reference}");
    if is_first(reference) && config.styles.iter().any(|s| s.id == copy) {
        return copy;
    }
    reference.trim_end_matches('/').to_string()
}

/// The same way back.
pub fn for_scene(config: &Config, reference: &str) -> String {
    if let Some(first) = copy_of(reference) {
        return first.to_string();
    }
    if is_first(reference) && (from_scene(config, reference) != reference || as_before(config, reference).is_some()) {
        return format!("{reference}/");
    }
    reference.to_string()
}

/// What a reference leads to.
enum Chosen<'a> {
    Own(Cow<'a, Style>),
    Preset(Found),
}

fn find<'a>(config: &'a Config, reference: &str) -> Option<Chosen<'a>> {
    let own = config.styles.iter().find(|s| s.id == reference);
    own.map(|own| Chosen::Own(Cow::Borrowed(own))).or_else(|| presets::find(reference).map(Chosen::Preset))
}

fn find_in_scene<'a>(config: &'a Config, reference: &str) -> Option<Chosen<'a>> {
    let copy = as_before(config, reference).map(|copy| Chosen::Own(Cow::Owned(copy)));
    copy.or_else(|| find(config, &from_scene(config, reference)))
}

/// The style in use.
fn used(config: &Config) -> Option<Chosen<'_>> {
    find_in_scene(config, &config.default_style)
        .or_else(|| Some(Chosen::Preset(Found { preset: presets::all().first()?, theme: None })))
}

fn find_or_used<'a>(config: &'a Config, reference: &str) -> Option<Chosen<'a>> {
    find(config, reference).or_else(|| used(config))
}

impl Chosen<'_> {
    fn reference(&self) -> String {
        match self {
            Chosen::Own(style) => style.id.clone(),
            Chosen::Preset(found) => found.reference(),
        }
    }

    fn name(&self) -> String {
        match self {
            Chosen::Own(style) => style.name.clone(),
            Chosen::Preset(found) => preset_name(found),
        }
    }

    fn design(&self, config: &Config) -> Value {
        match self {
            Chosen::Own(style) => style.design(&config.chat),
            Chosen::Preset(found) => found.design(),
        }
    }

    /// The preset it is, or was made from.
    fn from(&self) -> Option<String> {
        match self {
            Chosen::Own(style) => style.from.clone(),
            Chosen::Preset(found) => Some(found.reference()),
        }
    }
}

fn preset_name(found: &Found) -> String {
    let lang = i18n::lang().code();
    let name = found.preset.name.get(lang);
    found.theme.map_or_else(|| name.to_string(), |theme| format!("{name} · {}", theme.name.get(lang)))
}

// ---- what a chat is told

/// The settings of a chat in this style: the design, or the look for the page if the style has CSS
/// of its own, and what is the same for every chat.
fn settings(config: &Config, style: Option<Chosen>) -> Value {
    let mut settings = match style {
        Some(Chosen::Own(style)) if style.is_page() => style.whole_look(&config.chat),
        Some(style) => json!({ "design": style.design(config) }),
        None => json!({ "design": {} }),
    };
    for key in look::chat_keys() {
        if let Some(value) = config.chat.get(key) {
            settings[key] = value.clone();
        }
    }
    settings["bots"] = json!(config.hidden_users);
    settings["featuredSec"] = json!(config.featured_sec);
    settings["featuredOn"] = json!(config.featured_on);
    settings
}

/// What one chat source asked for.
struct SourceView {
    /// As the scene has it; empty: the style in use.
    style: String,
    /// The size of its text in percent.
    zoom: u32,
    /// What it shows: `all`, `chat`, `cards`.
    parts: &'static str,
}

impl SourceView {
    fn settings(&self, config: &Config) -> Value {
        let mut settings = settings(config, find_in_scene(config, &self.style).or_else(|| used(config)));
        settings["zoom"] = json!(self.zoom);
        settings["parts"] = json!(self.parts);
        settings
    }
}

/// The preset whose view this is.
fn preset_of(view: &str) -> Option<Chosen<'static>> {
    presets::find(view.strip_prefix(STYLE_VIEW)?).map(Chosen::Preset)
}

#[derive(Default)]
struct State {
    sources: HashMap<String, SourceView>,
    /// What each view was told last, in short. A chat would begin its style again for the same
    /// settings.
    told: HashMap<String, u64>,
}

/// A number that is another one for other settings.
fn short(settings: &Value) -> u64 {
    let mut hasher = DefaultHasher::new();
    settings.to_string().hash(&mut hasher);
    hasher.finish()
}

impl State {
    /// `view`: empty for the chats that show the style in use.
    fn tell(&mut self, hub: &Hub, view: &str, settings: Value) {
        let short = short(&settings);
        if self.told.insert(view.to_string(), short) == Some(short) {
            return;
        }
        if view.is_empty() {
            hub.set_settings(settings, None);
        } else {
            hub.set_view(view, settings);
        }
    }
}

/// The chat sources of the host, and what every chat was told.
#[derive(Default)]
pub struct Styles {
    state: Mutex<State>,
}

impl Styles {
    pub fn new() -> Styles {
        Styles::default()
    }

    /// Somebody is about to look at a preset ([`Hub::make_views`]).
    pub fn bring(&self, store: &ConfigStore, hub: &Hub, view: &str) {
        let mut state = self.state.lock();
        if let Some(preset) = preset_of(view) {
            state.tell(hub, view, settings(&store.get(), Some(preset)));
        }
    }

    /// Tells every chat how it looks, and every page which styles there are. Call it after anything
    /// that can change that. `origin`: the page that did it.
    pub fn publish(&self, store: &ConfigStore, hub: &Hub, origin: Option<&str>) {
        let mut state = self.state.lock();
        // Read only now: of two calls at the same time the second one has the newer settings.
        let config = &store.get();
        hub.set_featured_secs(config.featured_sec);
        state.tell(hub, "", settings(config, used(config)));

        let own = config.styles.iter().map(|style| (style_view(&style.id), Some(Chosen::Own(Cow::Borrowed(style)))));
        let first = presets::all().iter().filter(|preset| preset.group == FIRST);
        let first = first.map(|preset| (format!("{STYLE_VIEW}{}", preset.id), find_in_scene(config, preset.id)));
        let mut known = BTreeSet::new();
        for (view, style) in own.chain(first) {
            state.tell(hub, &view, settings(config, style));
            known.insert(view);
        }
        let sources: Vec<_> = state.sources.iter().map(|(name, view)| (name.clone(), view.settings(config))).collect();
        for (view, settings) in sources {
            state.tell(hub, &view, settings);
            known.insert(view);
        }
        // There are many presets, and few are ever looked at. Whoever looks at a style that is not there any more
        // gets the one in use.
        for view in hub.clients().into_iter().filter_map(|client| client.view) {
            if view.starts_with(STYLE_VIEW) && known.insert(view.clone()) {
                let style = preset_of(&view).or_else(|| used(config));
                state.tell(hub, &view, settings(config, style));
            }
        }
        state.told.retain(|view, _| {
            let stays = view.is_empty() || known.contains(view);
            if !stays {
                hub.drop_view(view);
            }
            stays
        });

        let mut listing = Styles::listing(config);
        hub.set_extra("styles", listing.clone());
        listing["origin"] = json!(origin);
        hub.notify("styles", &listing);
    }

    /// A chat source appeared or changed its settings: `style` in the spelling of scenes (empty or
    /// missing: the style in use), `zoom`, `parts`. `true`: a style was copied for it, and pages
    /// have to know.
    pub fn set_source(&self, source: &str, wishes: &Value, store: &ConfigStore, hub: &Hub) -> bool {
        let text = |key: &str| wishes.get(key).and_then(Value::as_str).unwrap_or_default().trim();
        let view = SourceView {
            style: text("style").to_string(),
            zoom: streamchat_core::clamp_zoom(wishes.get("zoom").and_then(Value::as_i64).unwrap_or(0)),
            parts: streamchat_core::clean_parts(text("parts")),
        };
        let copied = Styles::keep_look(store, &view.style);
        let mut state = self.state.lock();
        state.tell(hub, source, view.settings(&store.get()));
        state.sources.insert(source.to_string(), view);
        copied
    }

    pub fn drop_source(&self, source: &str, hub: &Hub) {
        let mut state = self.state.lock();
        state.sources.remove(source);
        state.told.remove(source);
        hub.drop_view(source);
    }

    pub fn source_count(&self) -> usize {
        self.state.lock().sources.len()
    }

    /// Makes the copy of one of the oldest styles, if this person needs it (see above) and it is not
    /// there. `reference`: as a scene has it. `true`: there is a new one.
    pub fn keep_look(store: &ConfigStore, reference: &str) -> bool {
        if store.read(|config| as_before(config, reference).is_none()) {
            return false;
        }
        store.update(|config| {
            let Some(copy) = as_before(config, reference) else { return false };
            log::info!(target: "app", "the style {reference} is kept as it looked before the update");
            config.styles.push(copy);
            true
        })
    }

    /// The same for the style in use and those of all sources. For new settings.
    pub fn keep_looks(&self, store: &ConfigStore) {
        let mut names: BTreeSet<String> = self.state.lock().sources.values().map(|view| view.style.clone()).collect();
        names.insert(store.read(|config| config.default_style.clone()));
        for name in names {
            Styles::keep_look(store, &name);
        }
    }

    // ---- lists

    /// Everything a page needs to show the styles: those of the user with their designs (or their
    /// looks, if they have CSS), the presets with their colours, and which one is in use.
    pub fn listing(config: &Config) -> Value {
        let lang = i18n::lang().code();
        let own = config.styles.iter().map(|style| about(config, style)).collect::<Vec<_>>();
        let ready = presets::all().iter().map(|preset| {
            let themes = preset.themes.iter();
            let themes = themes.map(|t| json!({ "id": t.id, "name": t.name.get(lang), "colors": t.colors }));
            let mut entry = json!({
                "id": preset.id, "group": preset.group, "name": preset.name.get(lang), "colors": preset.colors,
                "first": preset.first.as_ref().map(|t| t.get(lang)),
                "themes": themes.collect::<Vec<_>>(), "size": preset.size,
            });
            if let Some(about) = &preset.about {
                entry["about"] = json!(about.get(lang));
            }
            entry
        });
        let groups = GROUPS.iter().filter(|group| presets::all().iter().any(|preset| preset.group == group.id));
        json!({
            "styles": own,
            "presets": ready.collect::<Vec<_>>(),
            "groups": groups.map(|group| json!({ "id": group.id, "name": group.name(lang) })).collect::<Vec<_>>(),
            "defaultStyle": Styles::in_use(config),
        })
    }

    /// The reference of the style in use. Always one that leads somewhere.
    pub fn in_use(config: &Config) -> String {
        used(config).map(|style| style.reference()).unwrap_or_default()
    }

    /// Everything a chat source can choose from, for a plain list: `(reference in the spelling of
    /// scenes, name)`. Those of the user come first. Other colours of a preset are left out unless
    /// some chat has them: they are chosen where one can see them.
    pub fn choices(&self, store: &ConfigStore) -> Vec<(String, String)> {
        let state = self.state.lock();
        let config = &store.get();
        let mut chosen: BTreeSet<&str> = state.sources.values().map(|view| view.style.as_str()).collect();
        chosen.insert(&config.default_style);
        let mut out: Vec<(String, String)> =
            config.styles.iter().map(|s| (for_scene(config, &s.id), s.name.clone())).collect();
        for preset in presets::all() {
            let plain = Found { preset, theme: None };
            let name = preset_name(&plain);
            // Two of them have the names of newer ones.
            let name = if preset.group == FIRST { t!("Style.Earlier", name = name) } else { name };
            out.push((for_scene(config, preset.id), name));
            for theme in &preset.themes {
                let found = Found { theme: Some(theme), ..plain };
                if chosen.contains(found.reference().as_str()) {
                    out.push((found.reference(), preset_name(&found)));
                }
            }
        }
        out
    }

    /// Whether this leads to a style.
    pub fn exists(config: &Config, reference: &str) -> bool {
        find(config, reference).is_some()
    }

    /// What a style looks like. CSS of its own is not part of that.
    pub fn design_of(config: &Config, reference: &str) -> Value {
        find_or_used(config, reference).map_or_else(|| json!({}), |style| style.design(config))
    }

    // ---- what people do with them

    /// Saves a design. `id`: the style of the user it belongs to; anything else makes a new one.
    /// `from`: the preset it was made from. Returns the id of the style.
    pub fn save(store: &ConfigStore, wish: Wish) -> Result<String, StyleError> {
        let Wish { id, name, from, body } = wish;
        let name = name.map(saved::clean_name);
        if name.as_ref().is_some_and(String::is_empty) {
            return Err(StyleError(t!("Style.Err.Name")));
        }
        let write = |style: &mut Style| match body {
            Body::Design(design) => style.design = Some(Design::read(design).write()),
            Body::Look(look) => {
                (style.design, style.whole) = (None, true);
                style.look = Some(look::sanitize(look, style.look.as_ref()));
            }
        };
        store.update(|config| {
            let source = [from, id].into_iter().flatten().find_map(|r| find(config, r));
            let from = source.as_ref().and_then(Chosen::from);
            if let Some(style) = config.styles.iter().position(|s| Some(s.id.as_str()) == id) {
                let style = &mut config.styles[style];
                write(style);
                if let Some(name) = name {
                    style.name = name;
                }
                style.from = from;
                return Ok(style.id.clone());
            }
            let name = name.unwrap_or_else(|| {
                // Its colours may be others by now: the name of the preset is enough.
                let base = from.as_deref().and_then(presets::find).map(|f| Found { theme: None, ..f });
                free_name(config, &base.map_or_else(|| t!("Style.New"), |found| preset_name(&found)))
            });
            let mut style = Style { id: saved::new_id(&config.styles), name, from, ..Style::default() };
            write(&mut style);
            add(config, style)
        })
    }

    /// Makes another one of any style. Returns its id.
    pub fn copy(store: &ConfigStore, reference: &str) -> Result<String, StyleError> {
        store.update(|config| {
            let style = find(config, reference).ok_or_else(|| StyleError(t!("Style.Err.Unknown")))?;
            let (id, name) = (saved::new_id(&config.styles), free_name(config, &style.name()));
            let style = match &style {
                Chosen::Own(style) => Style { id, name, ..style.clone().into_owned() },
                Chosen::Preset(found) => {
                    Style { id, name, design: Some(found.design()), from: style.from(), ..Style::default() }
                }
            };
            add(config, style)
        })
    }

    pub fn rename(store: &ConfigStore, id: &str, name: &str) -> Result<String, StyleError> {
        let name = saved::clean_name(name);
        if name.is_empty() {
            return Err(StyleError(t!("Style.Err.Name")));
        }
        store.update(|config| {
            let style = config.styles.iter_mut().find(|s| s.id == id);
            style.ok_or_else(|| StyleError(t!("Style.Err.Unknown")))?.name = name;
            Ok(id.to_string())
        })
    }

    /// Deletes a style of the user. If it was in use, the preset it was made from is instead.
    pub fn delete(store: &ConfigStore, id: &str) -> Result<(), StyleError> {
        store.update(|config| {
            let Some(at) = config.styles.iter().position(|s| s.id == id) else {
                let preset = presets::find(id).is_some();
                return Err(StyleError(if preset { t!("Style.Err.Builtin") } else { t!("Style.Err.Unknown") }));
            };
            let was_used = Styles::in_use(config) == id;
            let style = config.styles.remove(at);
            if let Some(first) = copy_of(id) {
                config.deleted_copies.push(first.to_string());
            }
            if was_used {
                let from = style.from.filter(|from| Styles::exists(config, from));
                config.default_style = for_scene(config, from.as_deref().unwrap_or(look::DEFAULT_STYLE));
            }
            Ok(())
        })
    }

    /// Makes this the style in use.
    pub fn set_in_use(store: &ConfigStore, reference: &str) -> Result<(), StyleError> {
        store.update(|config| {
            let style = find(config, reference).ok_or_else(|| StyleError(t!("Style.Err.Unknown")))?;
            config.default_style = for_scene(config, &style.reference());
            Ok(())
        })
    }
}

/// What is to be saved.
#[derive(Clone, Copy)]
pub struct Wish<'a> {
    pub id: Option<&'a str>,
    pub name: Option<&'a str>,
    pub from: Option<&'a str>,
    pub body: Body<'a>,
}

#[derive(Clone, Copy)]
pub enum Body<'a> {
    Design(&'a Value),
    /// For a style with CSS of its own, which only the page can show.
    Look(&'a Value),
}

/// Whether there is room for one more style.
fn room(config: &Config) -> Result<(), StyleError> {
    let own = config.styles.iter().filter(|s| copy_of(&s.id).is_none()).count();
    if own < MOST { Ok(()) } else { Err(StyleError(t!("Style.Err.TooMany", n = MOST))) }
}

fn add(config: &mut Config, style: Style) -> Result<String, StyleError> {
    room(config)?;
    let id = style.id.clone();
    config.styles.push(style);
    Ok(id)
}

/// `Cards` if no style is called that, or `Cards 2`, `Cards 3`…
fn free_name(config: &Config, wanted: &str) -> String {
    let wanted = saved::clean_name(wanted);
    let taken = |name: &str| {
        config.styles.iter().any(|s| s.name == name)
            || presets::all().iter().any(|preset| preset.name.get(i18n::lang().code()) == name)
    };
    if !taken(&wanted) {
        return wanted;
    }
    // The next one after "Cards 2" is "Cards 3".
    let base = match wanted.rsplit_once(' ') {
        Some((base, n)) if n.parse::<u32>().is_ok() => base,
        _ => &wanted,
    };
    // Room for the number.
    let base: String = base.chars().take(35).collect();
    (2u32..).map(|n| format!("{} {n}", base.trim_end())).find(|name| !taken(name)).unwrap_or(wanted)
}

/// A style of the user as pages get it.
fn about(config: &Config, style: &Style) -> Value {
    let mut entry = Map::new();
    entry.insert("id".into(), json!(style.id));
    entry.insert("name".into(), json!(style.name));
    if let Some(from) = &style.from {
        entry.insert("from".into(), json!(from));
    }
    if style.is_page() {
        entry.insert("look".into(), style.whole_look(&config.chat));
    } else {
        entry.insert("design".into(), style.design(&config.chat));
    }
    Value::Object(entry)
}
