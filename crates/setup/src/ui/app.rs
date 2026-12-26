//! What the window shows and what its buttons do. It knows nothing of the window itself, so the
//! tests can look at every page as a picture.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use egui::{Color32, CornerRadius, Key, Rect, Sense, Stroke, Ui, UiBuilder, pos2, vec2};

use super::draw::{self, ACCENT, AMBER, BORDER, DIM, FAINT, RED, Row, Sign, TEXT};
use super::shell;
use crate::computer::{Asked, Computer, key};
use crate::engine::{self, Settings, VERSION};
use crate::job::{News, Order, Outcome, Run, Task};
use crate::log;
use crate::obs::{self, Kind, Obs, PLUGIN, Plugin, Problem};
use crate::payload::Payload;
use crate::text::{LANGS, Lang, Text, fill};
use crate::trouble::Trouble;

pub const SIZE: [f32; 2] = [560.0, 512.0];
const HEADER: f32 = 48.0;
const FOOTER: f32 = 68.0;
const MARGIN: f32 = 28.0;

const RELEASES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases");
const OBS_PAGE: &str = "https://obsproject.com/download";

/// Wakes the window when something has happened outside of it.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    /// The file was damaged on the way here.
    Broken,
    Looking,
    Choose,
    /// OBS has to be closed; what came of asking it.
    Waiting(Option<Asked>),
    Working {
        asking: bool,
        part: f32,
    },
    Done,
    Remove,
    Removed(Outcome),
    Failed(Trouble),
}

/// What only the window can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Close,
    Minimise,
    Drag,
}

enum Message {
    Found(Vec<Obs>),
    /// A folder was chosen, or not.
    Picked(Option<PathBuf>),
    News(News),
    Finished(Result<Option<Outcome>, Trouble>),
}

pub struct Entry {
    pub obs: Obs,
    pub chosen: bool,
}

pub struct App {
    pub lang: Lang,
    pub page: Page,
    pub entries: Vec<Entry>,
    /// The folder chosen last had no OBS in it.
    pub nothing_there: bool,
    pub keep_settings: bool,
    /// Opened to remove the plugin, not to install it.
    pub only_remove: bool,
    pub effects: Vec<Effect>,
    pub window: isize,
    computer: Arc<Computer>,
    payload: Option<Arc<Payload>>,
    /// Folders the person showed: looked at again each time.
    shown: Vec<PathBuf>,
    /// The work at hand puts the plugin in; otherwise it takes it out.
    installing: bool,
    /// Which OBS to start at the end: the one that was open, or the first.
    start: Option<PathBuf>,
    looking: bool,
    picking: bool,
    cancelled: Arc<AtomicBool>,
    messages: (Sender<Message>, Receiver<Message>),
    wake: Wake,
    logo: Option<(u32, egui::TextureHandle)>,
    /// Whether the folders ticked last need administrator rights: not asked for every picture.
    rights: Option<(Vec<PathBuf>, bool, bool)>,
}

impl App {
    pub fn new(
        computer: Arc<Computer>,
        payload: Option<Arc<Payload>>,
        lang: Lang,
        only_remove: bool,
        shown: Vec<PathBuf>,
        wake: Wake,
    ) -> Self {
        let broken = payload.is_none() && !only_remove;
        Self {
            lang,
            page: if broken { Page::Broken } else { Page::Looking },
            entries: Vec::new(),
            nothing_there: false,
            keep_settings: true,
            only_remove,
            effects: Vec::new(),
            window: 0,
            computer,
            payload,
            shown,
            installing: !only_remove,
            start: None,
            looking: false,
            picking: false,
            cancelled: Arc::default(),
            messages: channel(),
            wake,
            logo: None,
            rights: None,
        }
    }

    fn text(&self) -> &'static Text {
        self.lang.text()
    }

    /// Something is going on that must not be cut off.
    pub fn working(&self) -> bool {
        matches!(self.page, Page::Working { .. })
    }

    /// Looks for OBS, in a thread: a drive that is gone can take its time to say so.
    pub fn look(&mut self) {
        if self.looking || !matches!(self.page, Page::Looking | Page::Choose | Page::Remove) {
            return;
        }
        self.looking = true;
        let mut known = engine::noted(&self.computer);
        known.extend(self.shown.iter().map(|folder| (folder.display().to_string(), String::new())));
        let (computer, payload) = (self.computer.clone(), self.payload.clone());
        self.later(move || {
            let ours = payload.as_ref().and_then(|payload| payload.file(PLUGIN));
            Message::Found(obs::find(&computer, &known, ours))
        });
    }

    /// Does something in a thread of its own and hands its result to the window.
    fn later(&self, work: impl FnOnce() -> Message + Send + 'static) {
        let (sender, wake) = (self.messages.0.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let _ = sender.send(work());
            wake();
        });
    }

    fn receive(&mut self) {
        while let Ok(message) = self.messages.1.try_recv() {
            match message {
                Message::Found(found) => self.found(found),
                Message::Picked(folder) => {
                    self.picking = false;
                    if let Some(folder) = folder {
                        self.add(&folder);
                    }
                }
                Message::News(news) => match (news, &mut self.page) {
                    (News::Waiting, page) => *page = Page::Waiting(None),
                    (News::Working, page) => *page = Page::Working { asking: false, part: 0.0 },
                    (News::Asking, page) => *page = Page::Working { asking: true, part: 0.0 },
                    (News::Progress(done, of), Page::Working { asking, part }) => {
                        *asking = false;
                        *part = done as f32 / of.max(1) as f32;
                    }
                    _ => {}
                },
                Message::Finished(result) => {
                    self.page = match result {
                        Ok(Some(_)) if self.installing => Page::Done,
                        Ok(Some(outcome)) => Page::Removed(outcome),
                        Ok(None) => self.first_page(),
                        Err(trouble) => Page::Failed(trouble),
                    }
                }
            }
        }
    }

    fn first_page(&self) -> Page {
        if self.installing { Page::Choose } else { Page::Remove }
    }

    /// Takes over what was found; what the person has ticked stays ticked.
    fn found(&mut self, found: Vec<Obs>) {
        self.looking = false;
        self.rights = None;
        let first = self.page == Page::Looking;
        let had: Vec<(String, bool)> =
            self.entries.iter().map(|entry| (key(&entry.obs.folder), entry.chosen)).collect();
        let any_plugin = found.iter().any(Obs::has_plugin);
        self.entries = found
            .into_iter()
            .map(|obs| {
                let before = had.iter().find(|(folder, _)| *folder == key(&obs.folder)).map(|(_, chosen)| *chosen);
                // An update goes where the plugin is. The first time it goes everywhere: who has two
                // OBS would otherwise not see the chat in the other and not know why.
                let wanted =
                    obs.has_plugin() || !any_plugin || self.shown.iter().any(|folder| key(folder) == key(&obs.folder));
                let chosen = obs.usable() && before.unwrap_or(wanted);
                Entry { obs, chosen }
            })
            .collect();
        if self.start.is_none() {
            self.start = self.entries.iter().find(|entry| entry.obs.running).map(|entry| entry.obs.program());
        }
        if first {
            self.page = self.first_page();
        }
    }

    /// Adds the OBS in a folder the person showed.
    pub fn add(&mut self, folder: &Path) {
        let ours = self.payload.as_ref().and_then(|payload| payload.file(PLUGIN));
        let found = obs::find_in(&self.computer, folder, &engine::noted(&self.computer), ours);
        self.nothing_there = found.is_empty();
        for obs in found {
            let place = key(&obs.folder);
            self.shown.push(obs.folder.clone());
            let usable = obs.usable();
            match self.entries.iter_mut().find(|entry| key(&entry.obs.folder) == place) {
                Some(entry) => entry.chosen = usable,
                None => self.entries.push(Entry { obs, chosen: usable }),
            }
        }
    }

    /// The OBS the next step is about.
    fn chosen(&self) -> Vec<&Obs> {
        let concerned = |entry: &&Entry| entry.chosen && (self.installing || entry.obs.has_plugin());
        self.entries.iter().filter(concerned).map(|entry| &entry.obs).collect()
    }

    fn needs_rights(&mut self) -> bool {
        let folders: Vec<PathBuf> = self.chosen().iter().map(|obs| obs.folder.clone()).collect();
        match &self.rights {
            Some((asked, installing, answer)) if *asked == folders && *installing == self.installing => *answer,
            _ => {
                let answer = !folders.is_empty() && engine::needs_rights(&self.computer, &folders, self.installing);
                self.rights = Some((folders, self.installing, answer));
                answer
            }
        }
    }

    fn go(&mut self) {
        let folders: Vec<PathBuf> = self.chosen().iter().map(|obs| obs.folder.clone()).collect();
        let task = if self.installing { Task::Install } else { Task::Remove { delete_settings: !self.keep_settings } };
        let order = Order { task, folders };
        self.cancelled = Arc::default();
        self.page = Page::Working { asking: false, part: 0.0 };
        let (computer, payload, cancelled) = (self.computer.clone(), self.payload.clone(), self.cancelled.clone());
        let (sender, wake, window) = (self.messages.0.clone(), self.wake.clone(), self.window);
        self.later(move || {
            let mut news = |news| {
                let _ = sender.send(Message::News(news));
                wake();
            };
            let given_up = || cancelled.load(Ordering::Relaxed);
            let mut run = Run {
                computer: &computer,
                payload: payload.as_deref(),
                news: &mut news,
                cancelled: Some(&given_up),
                window,
            };
            Message::Finished(run.run(&order))
        });
    }

    fn act(&mut self, action: Action) {
        let text = self.text();
        match action {
            Action::Close => self.effects.push(Effect::Close),
            Action::Go => self.go(),
            Action::Back => {
                self.page = self.first_page();
                self.look();
            }
            Action::GiveUp => self.cancelled.store(true, Ordering::Relaxed),
            Action::AskToRemove => {
                self.installing = false;
                self.nothing_there = false;
                self.page = Page::Remove;
            }
            Action::NotRemove => {
                self.installing = true;
                self.page = Page::Choose;
            }
            Action::Pick => {
                if !self.picking {
                    self.picking = true;
                    let window = self.window;
                    self.later(move || Message::Picked(shell::pick_folder(text.pick_title, window)));
                }
            }
            Action::CloseObs => {
                let folders: Vec<PathBuf> = self.chosen().iter().map(|obs| obs.folder.clone()).collect();
                let open = obs::in_the_way(&self.computer, &folders);
                let answers: Vec<Asked> = open.iter().map(|process| self.computer.ask_to_close(process.id)).collect();
                // The worst answer is the one to tell.
                let answer = [Asked::Refused, Asked::Busy].into_iter().find(|answer| answers.contains(answer));
                self.page = Page::Waiting(Some(answer.unwrap_or(Asked::Sent)));
            }
            Action::StartObs => {
                let program =
                    self.start.clone().filter(|program| self.chosen().iter().any(|obs| obs.program() == *program));
                if let Some(program) = program.or_else(|| self.chosen().first().map(|obs| obs.program()))
                    && let Err(error) = shell::start(&program, self.computer.administrator())
                {
                    log::write(&self.computer, &format!("{} was not started: {error}", program.display()));
                }
                self.effects.push(Effect::Close);
            }
            Action::ShowLog => shell::show_file(&log::file(&self.computer)),
            Action::GetObs => shell::open_page(OBS_PAGE),
            Action::Download => {
                shell::open_page(RELEASES);
                self.effects.push(Effect::Close);
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.receive();
        let page = self.page.clone();
        let full = ui.max_rect();
        ui.painter().rect_filled(full, CornerRadius::ZERO, draw::BACKGROUND);
        let header = Rect::from_min_size(full.min, vec2(full.width(), HEADER));
        let footer = Rect::from_min_max(pos2(full.left(), full.bottom() - FOOTER), full.max);
        let body = Rect::from_min_max(
            pos2(full.left() + MARGIN, header.bottom() + 22.0),
            pos2(full.right() - MARGIN, footer.top() - 8.0),
        );

        let mut action = None;
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| action = self.body(ui));
        ui.scope_builder(UiBuilder::new().max_rect(footer.shrink2(vec2(MARGIN, 16.0))), |ui| {
            if let Some(asked) = self.footer(ui) {
                action = Some(asked);
            }
        });
        // Last, so that the keyboard reaches the page first.
        self.header(ui, header);
        ui.painter().rect_stroke(full, CornerRadius::ZERO, Stroke::new(1.0, BORDER), egui::StrokeKind::Inside);

        if let Some(action) = action.or_else(|| self.keys(ui)) {
            self.act(action);
        }
        if self.page != page {
            // The control that had the keyboard is gone, or means something else now.
            if let Some(id) = ui.ctx().memory(|memory| memory.focused()) {
                ui.ctx().memory_mut(|memory| memory.surrender_focus(id));
            }
            ui.ctx().request_repaint();
        }
    }

    /// Enter does what the bright button does and Esc what the quiet one does, unless a control has
    /// the keyboard.
    fn keys(&self, ui: &Ui) -> Option<Action> {
        let (enter, escape) = ui.input(|input| (input.key_pressed(Key::Enter), input.key_pressed(Key::Escape)));
        let focused = ui.ctx().memory(|memory| memory.focused()).is_some();
        if enter && !focused && self.page != Page::Remove {
            return self.main_button().filter(|(_, _, enabled)| *enabled).map(|(_, action, _)| action);
        }
        if !escape {
            return None;
        }
        match self.page {
            Page::Working { .. } => None,
            Page::Waiting(_) => Some(Action::GiveUp),
            Page::Failed(_) => Some(Action::Back),
            Page::Remove if !self.only_remove => Some(Action::NotRemove),
            _ => Some(Action::Close),
        }
    }

    fn header(&mut self, ui: &mut Ui, rect: Rect) {
        let text = self.text();
        ui.painter().rect_filled(rect, CornerRadius::ZERO, draw::HEADER);
        // The bar moves the window. It is nothing for the keyboard.
        let bar = ui.interact(rect, ui.scope_id().with("bar"), Sense::DRAG);
        if bar.drag_started() {
            self.effects.push(Effect::Drag);
        }
        let logo = Rect::from_min_size(pos2(rect.left() + 16.0, rect.center().y - 12.0), vec2(24.0, 24.0));
        let texture = self.logo(ui.ctx());
        ui.painter().image(texture, logo, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        let name = ui.painter().text(
            pos2(logo.right() + 10.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            "Stream Chat",
            draw::strong(13.5),
            TEXT,
        );
        ui.painter().text(
            pos2(name.right() + 7.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            VERSION,
            draw::regular(12.0),
            FAINT,
        );

        let square = |index: f32| {
            Rect::from_min_size(pos2(rect.right() - 8.0 - 36.0 * index, rect.top() + 9.0), vec2(34.0, 30.0))
        };
        if draw::sign(ui, square(1.0), Sign::Close, text.close, !self.working()).clicked() {
            self.effects.push(Effect::Close);
        }
        if draw::sign(ui, square(2.0), Sign::Minimise, text.minimise, true).clicked() {
            self.effects.push(Effect::Minimise);
        }
        let mut right = square(2.0).left() - 14.0;
        for (lang, short, name) in LANGS.into_iter().rev() {
            let (width, response) = draw::language(ui, pos2(right, rect.center().y), short, name, self.lang == lang);
            right -= width + 2.0;
            if response.clicked() {
                self.lang = lang;
            }
        }
    }

    /// The mark, drawn anew for the size it has on this screen.
    fn logo(&mut self, context: &egui::Context) -> egui::TextureId {
        let size = (24.0 * context.pixels_per_point()).round() as u32;
        match &self.logo {
            Some((drawn, texture)) if *drawn == size => texture.id(),
            _ => {
                let side = size as usize;
                let image = egui::ColorImage::from_rgba_unmultiplied([side, side], &crate::logo::render(side));
                let texture = context.load_texture("logo", image, egui::TextureOptions::LINEAR);
                let id = texture.id();
                self.logo = Some((size, texture));
                id
            }
        }
    }

    fn body(&mut self, ui: &mut Ui) -> Option<Action> {
        let text = self.text();
        let mut action = None;
        match self.page.clone() {
            Page::Broken => {
                draw::title(ui, text.broken_title);
                draw::words(ui, text.broken_body, 14.0, DIM);
            }
            Page::Looking => {
                draw::title(ui, text.looking);
                ui.add_space(8.0);
                draw::progress(ui, None);
            }
            Page::Choose if self.entries.is_empty() => {
                draw::title(ui, text.no_obs_title);
                draw::words(ui, text.no_obs_body, 14.0, DIM);
                if self.nothing_there {
                    ui.add_space(4.0);
                    draw::card(ui, AMBER, |ui| draw::words(ui, text.not_in_folder, 13.0, TEXT));
                }
            }
            Page::Choose => action = self.choose(ui),
            Page::Waiting(asked) => {
                draw::title(ui, text.open_title);
                draw::words(ui, if self.installing { text.open_install } else { text.open_remove }, 14.0, DIM);
                ui.add_space(8.0);
                draw::progress(ui, None);
                ui.add_space(8.0);
                let answer = match asked {
                    None => None,
                    Some(Asked::Sent) => Some((text.asked, BORDER)),
                    Some(Asked::Refused) => Some((text.refused, AMBER)),
                    Some(Asked::Busy) => Some((text.busy, AMBER)),
                };
                if let Some((words, edge)) = answer {
                    draw::card(ui, edge, |ui| draw::words(ui, words, 13.0, TEXT));
                }
            }
            Page::Working { asking, part } => {
                draw::title(ui, if self.installing { text.installing } else { text.removing });
                ui.add_space(8.0);
                draw::progress(ui, (!asking).then_some(part));
                ui.add_space(4.0);
                if asking {
                    draw::words(ui, text.asking, 13.0, DIM);
                }
            }
            Page::Done => {
                draw::title(ui, text.done_title);
                draw::words(ui, text.done_body, 14.0, DIM);
                ui.add_space(10.0);
                draw::words(ui, text.done_where, 12.5, FAINT);
                for obs in self.chosen() {
                    ticked(ui, &obs.folder.display().to_string());
                }
            }
            Page::Remove => self.ask_to_remove(ui),
            Page::Removed(outcome) => self.removed(ui, &outcome),
            Page::Failed(trouble) => {
                draw::title(ui, if self.installing { text.failed_install } else { text.failed_remove });
                let [what, advice] = text.trouble(trouble.kind);
                ui.add_space(2.0);
                draw::card(ui, RED, |ui| {
                    draw::words(ui, what, 13.5, TEXT);
                    if !trouble.path.as_os_str().is_empty() {
                        draw::path(ui, &trouble.path.display().to_string(), 12.5, DIM);
                    }
                    if trouble.kind == crate::trouble::Kind::Other {
                        draw::words(ui, &trouble.detail, 12.5, DIM);
                    }
                });
                draw::words(ui, advice, 13.5, TEXT);
                draw::words(ui, if trouble.restored { text.restored } else { text.not_restored }, 13.5, DIM);
                ui.horizontal(|ui| {
                    draw::words(ui, &format!("{}:", text.log), 12.5, FAINT);
                    if draw::link(ui, &log::file(&self.computer).display().to_string(), 12.5).clicked() {
                        action = Some(Action::ShowLog);
                    }
                });
            }
        }
        action
    }

    fn choose(&mut self, ui: &mut Ui) -> Option<Action> {
        let text = self.text();
        let mut action = None;
        let version = [("v", VERSION)];
        let (title, about) = match self.main_step() {
            Step::Install => (text.install_title.to_owned(), text.install_body),
            Step::Update => (fill(text.update_title, &version), text.update_body),
            Step::Repair => (fill(text.same_title, &version), text.same_body),
            Step::Older => (format!("Stream Chat {VERSION}"), text.older_body),
        };
        draw::title(ui, &title);
        let ink = if matches!(self.main_step(), Step::Older) { AMBER } else { DIM };
        draw::words(ui, about, 14.0, ink);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            draw::words(ui, text.choose, 12.5, FAINT);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if draw::link(ui, text.another, 12.5).clicked() {
                    action = Some(Action::Pick);
                }
            });
        });
        if self.nothing_there {
            draw::words(ui, text.not_in_folder, 12.5, AMBER);
        }
        self.list(ui, false);
        action
    }

    /// The OBS found, each to be ticked. Only one: there is nothing to choose.
    fn list(&mut self, ui: &mut Ui, with_plugin: bool) {
        let text = self.text();
        let shown = self.entries.iter().filter(|entry| !with_plugin || entry.obs.has_plugin()).count();
        let only = shown == 1 && self.entries.iter().all(|entry| entry.obs.usable());
        egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
            for entry in self.entries.iter_mut().filter(|entry| !with_plugin || entry.obs.has_plugin()) {
                let obs = &entry.obs;
                let name = format!("OBS Studio {}", obs.version_text());
                let mut tags = Vec::new();
                match obs.kind {
                    Kind::Steam => tags.push(("Steam".to_owned(), DIM)),
                    Kind::Portable => tags.push((text.portable.to_owned(), DIM)),
                    Kind::Installed => {}
                }
                if obs.usable() {
                    match &obs.plugin {
                        Plugin::Absent => {}
                        Plugin::Same => tags.push((fill(text.has, &[("v", VERSION)]), ACCENT)),
                        Plugin::Other(Some(version)) => tags.push((fill(text.has, &[("v", version)]), ACCENT)),
                        Plugin::Other(None) => tags.push((text.has_other.to_owned(), ACCENT)),
                    }
                    if obs.running {
                        tags.push((text.open_now.to_owned(), AMBER));
                    }
                }
                let below = match obs.problem {
                    None => (obs.folder.display().to_string(), DIM),
                    Some(problem) => {
                        let reason = match problem {
                            Problem::TooOld => text.too_old,
                            Problem::ThirtyTwoBit => text.thirty_two,
                            Problem::Arm => text.arm,
                        };
                        (reason.to_owned(), AMBER)
                    }
                };
                // Without a tick to show it, the one OBS is always meant.
                if only {
                    entry.chosen = true;
                }
                let enabled = obs.usable() || with_plugin;
                let row =
                    Row { name: name.trim(), tags: &tags, below, chosen: (!only).then_some(entry.chosen), enabled };
                let response = draw::row(ui, &row);
                if response.clicked() {
                    entry.chosen = !entry.chosen;
                }
                if obs.problem.is_some() {
                    response.on_hover_text(obs.folder.display().to_string());
                }
            }
        });
    }

    fn ask_to_remove(&mut self, ui: &mut Ui) {
        let text = self.text();
        draw::title(ui, text.remove_title);
        match self.entries.iter().filter(|entry| entry.obs.has_plugin()).count() {
            0 => {
                draw::words(ui, text.remove_nothing, 14.0, DIM);
                return;
            }
            1 => draw::words(ui, text.remove_body, 14.0, DIM),
            _ => draw::words(ui, text.remove_choose, 14.0, DIM),
        }
        ui.add_space(2.0);
        let about = if self.keep_settings { text.keep_on } else { text.keep_off };
        draw::switch(ui, &mut self.keep_settings, text.keep, about);
        ui.add_space(2.0);
        self.list(ui, true);
    }

    fn removed(&self, ui: &mut Ui, outcome: &Outcome) {
        let text = self.text();
        draw::title(ui, text.removed_title);
        egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
            if outcome.removed.is_empty() {
                draw::words(ui, text.removed_nothing, 14.0, DIM);
            } else {
                draw::words(ui, text.removed_from, 12.5, FAINT);
                let mut folders: Vec<&Path> = outcome.removed.iter().filter_map(|file| file.parent()).collect();
                folders.dedup();
                for folder in folders {
                    ticked(ui, &folder.display().to_string());
                }
            }
            for settings in &outcome.settings {
                ui.add_space(6.0);
                let (words, place) = match settings {
                    Settings::Kept(place) => (text.settings_kept, place),
                    Settings::Deleted(place) => (text.settings_deleted, place),
                    Settings::Shared(place) => (text.settings_shared, place),
                    Settings::Stuck(place) => (text.settings_stuck, place),
                };
                draw::words(ui, words, 12.5, FAINT);
                draw::path(ui, &place.display().to_string(), 13.0, TEXT);
            }
            ui.add_space(10.0);
            draw::words(ui, text.sources_stay, 13.0, DIM);
        });
    }

    fn main_step(&self) -> Step {
        let mut chosen = self.chosen();
        if chosen.is_empty() {
            // Nothing is ticked at the moment: the words stay as they would be with everything ticked.
            chosen = self.entries.iter().map(|entry| &entry.obs).filter(|obs| obs.usable()).collect();
        }
        let newer = |obs: &&Obs| matches!(&obs.plugin, Plugin::Other(Some(there)) if is_newer(there, VERSION));
        if chosen.iter().any(newer) {
            Step::Older
        } else if chosen.is_empty() || chosen.iter().any(|obs| !obs.has_plugin()) {
            Step::Install
        } else if chosen.iter().all(|obs| obs.plugin == Plugin::Same) {
            Step::Repair
        } else {
            Step::Update
        }
    }

    /// The bright button of the page: its words, what it does, and whether it can be pressed.
    fn main_button(&self) -> Option<(&'static str, Action, bool)> {
        let text = self.text();
        Some(match &self.page {
            Page::Broken => (text.download, Action::Download, true),
            Page::Looking | Page::Working { .. } => return None,
            Page::Choose if self.entries.is_empty() => (text.show_folder, Action::Pick, true),
            Page::Choose => {
                let words = match self.main_step() {
                    Step::Install | Step::Older => text.install,
                    Step::Update => text.update,
                    Step::Repair => text.repair,
                };
                (words, Action::Go, !self.chosen().is_empty())
            }
            Page::Waiting(_) => (text.ask_to_close, Action::CloseObs, true),
            Page::Done => (text.start_obs, Action::StartObs, true),
            Page::Remove => {
                let none = !self.entries.iter().any(|entry| entry.obs.has_plugin());
                (text.remove, Action::Go, none || !self.chosen().is_empty())
            }
            Page::Removed(_) => (text.close, Action::Close, true),
            Page::Failed(_) => (text.retry, Action::Go, true),
        })
    }

    fn footer(&mut self, ui: &mut Ui) -> Option<Action> {
        let text = self.text();
        let rights = matches!(self.page, Page::Choose | Page::Remove) && self.needs_rights();
        let mut action = None;
        let mut offer = |ui: &mut Ui, words: &str, kind: draw::Kind, enabled: bool, does: Action| {
            if draw::button(ui, words, kind, enabled).clicked() {
                action = Some(does);
            }
        };
        // The bright button is the first the keyboard reaches, although it stands on the right.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some((words, does, enabled)) = self.main_button() {
                let kind = match self.page {
                    Page::Remove => draw::Kind::Danger,
                    Page::Removed(_) => draw::Kind::Normal,
                    _ => draw::Kind::Primary,
                };
                offer(ui, words, kind, enabled, does);
            }
            match self.page {
                Page::Broken | Page::Done => offer(ui, text.close, draw::Kind::Normal, true, Action::Close),
                Page::Choose if self.entries.is_empty() => {
                    offer(ui, text.get_obs, draw::Kind::Normal, true, Action::GetObs)
                }
                Page::Waiting(_) => offer(ui, text.cancel, draw::Kind::Normal, true, Action::GiveUp),
                Page::Failed(_) => offer(ui, text.back, draw::Kind::Normal, true, Action::Back),
                Page::Remove if self.only_remove => offer(ui, text.cancel, draw::Kind::Normal, true, Action::Close),
                Page::Remove => offer(ui, text.back, draw::Kind::Normal, true, Action::NotRemove),
                _ => {}
            }
            if !matches!(self.page, Page::Choose | Page::Remove) || self.entries.is_empty() {
                return;
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if self.page == Page::Choose && self.entries.iter().any(|entry| entry.obs.has_plugin()) {
                    // Its words begin where those of the page do.
                    ui.add_space(-10.0);
                    offer(ui, text.remove_link, draw::Kind::Quiet, true, Action::AskToRemove);
                }
                if rights {
                    draw::words(ui, text.rights, 12.0, FAINT);
                }
            });
        });
        action
    }
}

/// What pressing Install would be.
enum Step {
    Install,
    Update,
    Repair,
    /// A newer version is there and would be replaced.
    Older,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Close,
    Go,
    Back,
    GiveUp,
    AskToRemove,
    NotRemove,
    Pick,
    CloseObs,
    StartObs,
    ShowLog,
    GetObs,
    Download,
}

fn ticked(ui: &mut Ui, folder: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(14.0, 18.0), Sense::hover());
        draw::check(ui.painter(), rect.center(), 1.0, ACCENT);
        draw::path(ui, folder, 13.0, TEXT);
    });
}

/// Whether version `a` comes after `b`: `2.0.0` after `2.0.0-beta.10`, and that after `2.0.0-beta.9`.
fn is_newer(a: &str, b: &str) -> bool {
    fn parts(version: &str) -> (Vec<u64>, bool, Vec<(u64, String)>) {
        let (numbers, before) = version.split_once('-').unwrap_or((version, ""));
        let numbers = numbers.split('.').map(|part| part.parse().unwrap_or(0)).collect();
        // Within a preview, numbers go by their value and words by the alphabet.
        let before = before
            .split('.')
            .map(|part| part.parse().map_or((0, part.to_owned()), |number: u64| (number, String::new())));
        (numbers, !version.contains('-'), before.collect())
    }
    parts(a) > parts(b)
}

#[cfg(test)]
pub mod tests;

#[cfg(test)]
mod versions {
    #[test]
    fn versions_are_ordered_as_people_expect() {
        let order = ["1.9.9", "2.0.0-beta.2", "2.0.0-beta.10", "2.0.0", "2.0.1-beta.1", "2.0.1", "2.10.0"];
        for (at, version) in order.iter().enumerate() {
            for (other_at, other) in order.iter().enumerate() {
                assert_eq!(super::is_newer(version, other), at > other_at, "{version} and {other}");
            }
        }
    }
}
