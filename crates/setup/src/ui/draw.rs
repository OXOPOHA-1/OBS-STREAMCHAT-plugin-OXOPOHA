//! The look: colours, fonts and the few controls the window is made of.

use std::sync::Arc;

use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily, FontId, Galley, Painter, Pos2,
    Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2,
};

const fn grey(level: u8) -> Color32 {
    Color32::from_rgb(level, level, level)
}

pub const BACKGROUND: Color32 = grey(17);
pub const HEADER: Color32 = grey(22);
pub const CARD: Color32 = grey(26);
pub const CARD_HOVER: Color32 = grey(31);
pub const RAISED: Color32 = grey(41);
pub const RAISED_HOVER: Color32 = grey(54);
pub const BORDER: Color32 = grey(46);
pub const TEXT: Color32 = grey(238);
pub const DIM: Color32 = grey(172);
pub const FAINT: Color32 = grey(132);
pub const ACCENT: Color32 = Color32::from_rgb(138, 180, 248);
const ACCENT_HOVER: Color32 = Color32::from_rgb(168, 199, 250);
const ON_ACCENT: Color32 = Color32::from_rgb(13, 26, 46);
pub const RED: Color32 = Color32::from_rgb(240, 97, 109);
pub const AMBER: Color32 = Color32::from_rgb(245, 185, 74);

const ROUND: CornerRadius = CornerRadius::same(8);

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("strong".into()))
}

/// Takes the fonts Windows shows its own windows in. `false`: there are none.
pub fn fonts(context: &egui::Context) -> bool {
    let folder =
        std::env::var_os("WINDIR").map_or_else(|| r"C:\Windows".into(), std::path::PathBuf::from).join("Fonts");
    let load = |files: &[&str]| files.iter().find_map(|file| std::fs::read(folder.join(file)).ok());
    let Some(regular) = load(&["segoeui.ttf", "tahoma.ttf", "arial.ttf"]) else { return false };
    let strong =
        load(&["seguisb.ttf", "segoeuib.ttf", "tahomabd.ttf", "arialbd.ttf"]).unwrap_or_else(|| regular.clone());
    let mut fonts = FontDefinitions::empty();
    for (name, bytes) in [("regular", regular), ("strong", strong)] {
        fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_owned(bytes)));
    }
    for (family, font) in [
        (FontFamily::Proportional, "regular"),
        (FontFamily::Monospace, "regular"),
        (FontFamily::Name("strong".into()), "strong"),
    ] {
        fonts.families.insert(family, vec![font.to_owned()]);
    }
    context.set_fonts(fonts);
    true
}

pub fn style(context: &egui::Context) {
    context.set_theme(egui::Theme::Dark);
    context.all_styles_mut(|style| {
        style.visuals.panel_fill = BACKGROUND;
        style.visuals.window_fill = CARD;
        style.visuals.override_text_color = Some(TEXT);
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.scroll.bar_width = 6.0;
        style.spacing.scroll.floating = true;
        style.interaction.selectable_labels = false;
    });
}

/// A line around the control that has the keyboard.
fn focus_ring(ui: &Ui, rect: Rect, response: &Response) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.5),
            CornerRadius::same(10),
            Stroke::new(1.5, ACCENT),
            StrokeKind::Outside,
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Primary,
    Normal,
    Danger,
    /// Words only.
    Quiet,
}

pub fn button(ui: &mut Ui, label: &str, kind: Kind, enabled: bool) -> Response {
    let font = if matches!(kind, Kind::Primary | Kind::Danger) { strong(14.0) } else { regular(14.0) };
    let words = ui.painter().layout_no_wrap(label.to_owned(), font, TEXT);
    let padding = if kind == Kind::Quiet { 10.0 } else { 18.0 };
    let wide = if kind == Kind::Primary { 120.0 } else { 0.0 };
    let size = vec2((words.size().x + 2.0 * padding).max(wide), 36.0);
    let (rect, response) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    let hover = enabled && (response.hovered() || response.is_pointer_button_down_on());
    let (fill, ink) = match kind {
        _ if !enabled => (RAISED, FAINT),
        Kind::Primary => (if hover { ACCENT_HOVER } else { ACCENT }, ON_ACCENT),
        Kind::Normal => (if hover { RAISED_HOVER } else { RAISED }, TEXT),
        Kind::Danger => (if hover { Color32::from_rgb(250, 120, 130) } else { RED }, ON_ACCENT),
        Kind::Quiet => (if hover { RAISED } else { Color32::TRANSPARENT }, if hover { TEXT } else { DIM }),
    };
    ui.painter().rect_filled(rect, ROUND, fill);
    ui.painter().galley_with_override_text_color(rect.center() - words.size() / 2.0, words, ink);
    focus_ring(ui, rect, &response);
    response
}

/// Words that do something when clicked, in the middle of a page. A path too long is shortened.
pub fn link(ui: &mut Ui, label: &str, size: f32) -> Response {
    let words = shorten(ui.painter(), label, regular(size), TEXT, ui.available_width());
    let (rect, response) = ui.allocate_exact_size(words.size(), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Link, true, label));
    let ink = if response.hovered() { ACCENT } else { DIM };
    ui.painter().galley_with_override_text_color(rect.min, words, ink);
    let under = rect.bottom() - 1.0;
    ui.painter().hline(rect.x_range(), under, Stroke::new(1.0, ink.gamma_multiply(0.6)));
    focus_ring(ui, rect, &response);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// A line of the list: something to tick, or only to read.
pub struct Row<'a> {
    pub name: &'a str,
    /// Short facts after the name.
    pub tags: &'a [(String, Color32)],
    pub below: (String, Color32),
    /// `None`: nothing to choose.
    pub chosen: Option<bool>,
    pub enabled: bool,
}

pub const ROW: f32 = 58.0;

pub fn row(ui: &mut Ui, row: &Row<'_>) -> Response {
    let clickable = row.enabled && row.chosen.is_some();
    let size = vec2(ui.available_width(), ROW);
    let (rect, response) = ui.allocate_exact_size(size, if clickable { Sense::click() } else { Sense::hover() });
    let spoken =
        [row.name].into_iter().chain(row.tags.iter().map(|(tag, _)| tag.as_str())).chain([row.below.0.as_str()]);
    let spoken = spoken.collect::<Vec<_>>().join(", ");
    response.widget_info(|| match row.chosen {
        Some(chosen) => WidgetInfo::selected(Role::CheckBox, row.enabled, chosen, &spoken),
        None => WidgetInfo::labeled(Role::Label, true, &spoken),
    });
    let painter = ui.painter();
    let chosen = row.chosen == Some(true);
    let fill = if clickable && response.hovered() { CARD_HOVER } else { CARD };
    let edge = if chosen && row.enabled { ACCENT.gamma_multiply(0.55) } else { BORDER };
    painter.rect(rect, ROUND, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    let mut left = rect.left() + 16.0;
    if let Some(chosen) = row.chosen {
        let square = Rect::from_center_size(pos2(left + 9.0, rect.center().y), Vec2::splat(18.0));
        tick(painter, square, chosen && row.enabled, row.enabled);
        left += 34.0;
    }
    let right = rect.right() - 14.0;
    let ink = if row.enabled { TEXT } else { FAINT };
    let name = painter.layout_no_wrap(row.name.to_owned(), strong(14.0), ink);
    let line = rect.top() + 9.0;
    let mut x = left + name.size().x + 10.0;
    painter.galley(pos2(left, line), name, ink);
    for (tag, colour) in row.tags {
        let words = painter.layout_no_wrap(tag.clone(), regular(12.0), *colour);
        let plate = Rect::from_min_size(pos2(x, line + 1.5), vec2(words.size().x + 12.0, 18.0));
        if plate.right() > right {
            break;
        }
        painter.rect_filled(plate, CornerRadius::same(5), colour.gamma_multiply(0.14));
        painter.galley(plate.center() - words.size() / 2.0, words, *colour);
        x = plate.right() + 6.0;
    }
    let below = shorten(painter, &row.below.0, regular(12.5), row.below.1, right - left);
    painter.galley(pos2(left, line + 22.0), below, row.below.1);
    focus_ring(ui, rect.shrink(2.5), &response);
    response
}

fn tick(painter: &Painter, square: Rect, on: bool, enabled: bool) {
    let round = CornerRadius::same(5);
    if on {
        painter.rect_filled(square, round, ACCENT);
        check(painter, square.center(), 1.0, ON_ACCENT);
    } else {
        let ink = if enabled { FAINT } else { RAISED };
        painter.rect(square, round, BACKGROUND, Stroke::new(1.5, ink), StrokeKind::Inside);
    }
}

pub fn check(painter: &Painter, centre: Pos2, size: f32, ink: Color32) {
    let points = [(-4.2, 0.2), (-1.3, 3.2), (4.4, -3.2)].map(|(x, y)| centre + vec2(x, y) * size);
    painter.line(points.to_vec(), Stroke::new(2.0 * size, ink));
}

/// A switch with what it means under it.
pub fn switch(ui: &mut Ui, on: &mut bool, label: &str, about: &str) {
    let width = ui.available_width();
    let text_width = width - 16.0 - 60.0 - 14.0;
    let about = ui.painter().layout(about.to_owned(), regular(12.5), DIM, text_width);
    let height = 12.0 + 21.0 + about.size().y + 12.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    if response.clicked() {
        *on = !*on;
    }
    response.widget_info(|| WidgetInfo::selected(Role::Switch, true, *on, label));
    let painter = ui.painter();
    painter.rect(
        rect,
        ROUND,
        if response.hovered() { CARD_HOVER } else { CARD },
        Stroke::new(1.0, BORDER),
        StrokeKind::Inside,
    );
    painter.text(rect.min + vec2(16.0, 11.0), Align2::LEFT_TOP, label, strong(14.0), TEXT);
    painter.galley(rect.min + vec2(16.0, 33.0), about, DIM);
    let track = Rect::from_center_size(pos2(rect.right() - 36.0, rect.center().y), vec2(38.0, 22.0));
    let part = ui.ctx().animate_bool_with_time(response.id, *on, 0.1);
    painter.rect_filled(track, CornerRadius::same(11), if *on { ACCENT } else { RAISED_HOVER });
    let knob = pos2(track.left() + 11.0 + 16.0 * part, track.center().y);
    painter.circle_filled(knob, 7.5, if *on { ON_ACCENT } else { DIM });
    focus_ring(ui, rect.shrink(2.5), &response);
}

/// A panel with an edge of its own colour.
pub fn card(ui: &mut Ui, edge: Color32, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, edge.gamma_multiply(0.6)))
        .corner_radius(ROUND)
        .inner_margin(egui::Margin::symmetric(16, 13))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 5.0;
            add(ui);
        });
}

pub fn title(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).font(strong(21.0)).color(TEXT)).wrap());
}

pub fn words(ui: &mut Ui, text: &str, size: f32, ink: Color32) {
    ui.add(egui::Label::new(egui::RichText::new(text).font(regular(size)).color(ink)).wrap());
}

/// A path on one line, with its middle left out if it is too long.
pub fn path(ui: &mut Ui, text: &str, size: f32, ink: Color32) {
    let words = shorten(ui.painter(), text, regular(size), ink, ui.available_width());
    let (rect, response) = ui.allocate_exact_size(words.size(), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    ui.painter().galley(rect.min, words, ink);
}

/// The text on one line of this width. The ends of a path say more than its middle.
fn shorten(painter: &Painter, text: &str, font: FontId, ink: Color32, width: f32) -> Arc<Galley> {
    let whole = painter.layout_no_wrap(text.to_owned(), font.clone(), ink);
    if whole.size().x <= width {
        return whole;
    }
    let letters: Vec<char> = text.chars().collect();
    let (mut fits, mut too_many) = (0, letters.len());
    let cut = |keep: usize| {
        let head: String = letters[..keep / 3].iter().collect();
        let tail: String = letters[letters.len() - (keep - keep / 3)..].iter().collect();
        painter.layout_no_wrap(format!("{head}…{tail}"), font.clone(), ink)
    };
    while too_many - fits > 1 {
        let middle = (fits + too_many) / 2;
        if cut(middle).size().x <= width { fits = middle } else { too_many = middle }
    }
    cut(fits)
}

/// How far the work is. `None`: there is no telling.
pub fn progress(ui: &mut Ui, part: Option<f32>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    let round = CornerRadius::same(3);
    ui.painter().rect_filled(rect, round, RAISED);
    let filled = match part {
        Some(part) => {
            let part = ui.ctx().animate_value_with_time(ui.scope_id().with("progress"), part, 0.15);
            Rect::from_min_size(rect.min, vec2(rect.width() * part.clamp(0.0, 1.0), rect.height()))
        }
        None => {
            // A piece that wanders from one end to the other.
            let time = ui.input(|input| input.time) as f32;
            let start = rect.left() + (rect.width() * 1.3) * (time * 0.6).fract() - rect.width() * 0.3;
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(30));
            Rect::from_min_size(pos2(start, rect.top()), vec2(rect.width() * 0.3, rect.height())).intersect(rect)
        }
    };
    if filled.width() > 0.0 {
        ui.painter().rect_filled(filled, round, ACCENT);
    }
}

/// One of the small signs at the top right.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    Minimise,
    Close,
}

pub fn sign(ui: &mut Ui, rect: Rect, sign: Sign, label: &str, enabled: bool) -> Response {
    let response = ui.interact(rect, ui.scope_id().with(label), if enabled { Sense::click() } else { Sense::hover() });
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    let hover = enabled && response.hovered();
    let (fill, ink) = match sign {
        _ if !enabled => (Color32::TRANSPARENT, RAISED_HOVER),
        Sign::Close if hover => (Color32::from_rgb(196, 43, 28), Color32::WHITE),
        _ if hover => (RAISED, TEXT),
        _ => (Color32::TRANSPARENT, DIM),
    };
    ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
    let (centre, line) = (rect.center(), Stroke::new(1.2, ink));
    match sign {
        Sign::Minimise => {
            ui.painter().line_segment([centre - vec2(5.0, 0.0), centre + vec2(5.0, 0.0)], line);
        }
        Sign::Close => {
            ui.painter().line_segment([centre - vec2(4.5, 4.5), centre + vec2(4.5, 4.5)], line);
            ui.painter().line_segment([centre + vec2(-4.5, 4.5), centre + vec2(4.5, -4.5)], line);
        }
    }
    focus_ring(ui, rect.shrink(2.5), &response);
    response
}

/// One of the languages. Returns its width.
pub fn language(ui: &mut Ui, right: Pos2, short: &str, name: &str, chosen: bool) -> (f32, Response) {
    let ink = if chosen { TEXT } else { FAINT };
    let words = ui.painter().layout_no_wrap(short.to_owned(), strong(11.5), ink);
    let size = vec2(words.size().x + 14.0, 24.0);
    let rect = Rect::from_min_size(right - vec2(size.x, size.y / 2.0), size);
    let response = ui.interact(rect, ui.scope_id().with(name), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, chosen, name));
    let fill = if chosen || response.hovered() { RAISED } else { Color32::TRANSPARENT };
    ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
    ui.painter().galley(rect.center() - words.size() / 2.0, words, ink);
    focus_ring(ui, rect.shrink(2.5), &response);
    (size.x, response)
}
