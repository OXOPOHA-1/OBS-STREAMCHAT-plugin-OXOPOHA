//! Every page as a picture, in every language and at two sizes of the screen, without a window.
//!
//! `STREAM_CHAT_SETUP_PICTURES=<folder>` keeps the pictures.

use egui::epaint::{ClippedShape, Shape};

use super::*;
use crate::testing::{World, payload};
use crate::trouble::Kind as Wrong;
use crate::ui::raster::Canvas;

/// The window without Windows.
struct Look {
    context: egui::Context,
    canvas: Canvas,
    app: App,
    /// The last picture, drawn only when it is wanted.
    shapes: Vec<ClippedShape>,
    textures: egui::TexturesDelta,
    scale: f32,
    time: f64,
}

impl Look {
    fn new(app: App, scale: f32) -> Self {
        let context = egui::Context::default();
        assert!(draw::fonts(&context));
        draw::style(&context);
        Self { context, canvas: Canvas::new(), app, shapes: Vec::new(), textures: Default::default(), scale, time: 0.0 }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> Vec<ClippedShape> {
        self.time += 0.2;
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), SIZE.into())),
            time: Some(self.time),
            focused: true,
            events,
            ..Default::default()
        };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(self.scale);
        let output = self.context.run_ui(input, |ui| self.app.ui(ui));
        self.textures.append(output.textures_delta);
        self.shapes = output.shapes.clone();
        output.shapes
    }

    /// The page once everything has settled.
    fn settle(&mut self) -> Vec<ClippedShape> {
        for _ in 0..3 {
            self.frame(Vec::new());
        }
        self.frame(Vec::new())
    }

    fn press(&mut self, key: Key) {
        for pressed in [true, false] {
            let modifiers = egui::Modifiers::NONE;
            self.frame(vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
        }
        self.frame(Vec::new());
    }

    /// Waits for the threads until the page is another one.
    fn until(&mut self, wanted: impl Fn(&Page) -> bool) {
        for _ in 0..2400 {
            self.frame(Vec::new());
            if wanted(&self.app.page) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        panic!("still {:?}", self.app.page);
    }

    fn save(&mut self, name: &str) {
        let Some(folder) = std::env::var_os("STREAM_CHAT_SETUP_PICTURES") else { return };
        let size = SIZE.map(|side| (side * self.scale) as usize);
        let shapes = self.context.tessellate(std::mem::take(&mut self.shapes), self.scale);
        self.canvas.paint(size, self.scale, &shapes, std::mem::take(&mut self.textures));
        let file = std::fs::File::create(Path::new(&folder).join(format!("{name}.png"))).unwrap();
        let mut encoder = png::Encoder::new(file, self.canvas.width as u32, self.canvas.height as u32);
        encoder.set_color(png::ColorType::Rgb);
        let bytes: Vec<u8> = self.canvas.pixels.iter().flat_map(|pixel| pixel.to_be_bytes()[1..].to_vec()).collect();
        encoder.write_header().unwrap().write_image_data(&bytes).unwrap();
    }
}

impl Drop for Look {
    fn drop(&mut self) {
        // egui insists on hearing that nobody wants them.
        self.textures.clear();
    }
}

fn app(world: &Arc<Computer>, carries: bool, only_remove: bool) -> App {
    App::new(world.clone(), carries.then(|| Arc::new(payload())), Lang::En, only_remove, Vec::new(), Arc::new(|| {}))
}

fn entry(folder: &str, kind: Kind, version: [u16; 3], plugin: Plugin) -> Entry {
    let problem = (version[0] < 30).then_some(Problem::TooOld);
    let obs = Obs { folder: folder.into(), kind, version: Some(version), problem, plugin, running: false };
    Entry { chosen: problem.is_none(), obs }
}

fn trouble(kind: Wrong, path: &str) -> Page {
    Page::Failed(Trouble::new(kind, Path::new(path), "Процессу не удаётся найти указанный файл. (os error 1234)"))
}

const LONG: &str = r"D:\Программы и всякое другое\Стримы\Мои портативные программы\OBS Studio 33 портативная копия для второго компьютера";
const INSTALLED: &str = r"C:\Program Files\obs-studio";
const STEAM: &str = r"D:\SteamLibrary\steamapps\common\OBS Studio";
const DLL: &str = r"C:\Program Files\obs-studio\obs-plugins\64bit\stream_chat.dll";
const SETTINGS: &str = r"C:\Users\streamer\AppData\Roaming\obs-studio\plugin_config\stream_chat";

/// A page by name, and what puts it on.
type Shown = (&'static str, Box<dyn Fn(&mut App)>);

/// Every page worth looking at.
fn pages() -> Vec<Shown> {
    fn page(name: &'static str, set: impl Fn(&mut App) + 'static) -> Shown {
        (name, Box::new(set))
    }
    let one = |plugin: Plugin| {
        move |app: &mut App| {
            app.page = Page::Choose;
            app.entries = vec![entry(INSTALLED, Kind::Installed, [33, 0, 3], plugin.clone())];
        }
    };
    let several = |app: &mut App| {
        app.page = Page::Choose;
        app.entries = vec![
            entry(INSTALLED, Kind::Installed, [33, 0, 3], Plugin::Absent),
            entry(STEAM, Kind::Steam, [32, 1, 0], Plugin::Other(None)),
            entry(LONG, Kind::Portable, [31, 0, 2], Plugin::Other(Some("2.0.0-beta.1".into()))),
            entry(r"C:\OBS old", Kind::Installed, [29, 1, 3], Plugin::Absent),
        ];
        app.entries[0].chosen = false;
        app.entries[1].obs.running = true;
    };
    vec![
        page("choose-first", one(Plugin::Absent)),
        page("choose-update", one(Plugin::Other(Some("2.0.0-beta.1".into())))),
        page("choose-repair", one(Plugin::Same)),
        page("choose-older", one(Plugin::Other(Some("9.1.0".into())))),
        page("choose-several", several),
        page("choose-wrong-folder", move |app| {
            several(app);
            app.nothing_there = true;
        }),
        page("choose-only-old", |app| {
            app.page = Page::Choose;
            app.entries = vec![entry(INSTALLED, Kind::Installed, [29, 1, 3], Plugin::Absent)];
        }),
        page("choose-none", |app| app.page = Page::Choose),
        page("choose-none-wrong-folder", |app| {
            app.page = Page::Choose;
            app.nothing_there = true;
        }),
        page("looking", |app| {
            app.page = Page::Looking;
            app.looking = true;
        }),
        page("waiting", |app| app.page = Page::Waiting(None)),
        page("waiting-asked", |app| app.page = Page::Waiting(Some(Asked::Sent))),
        page("waiting-refused", |app| app.page = Page::Waiting(Some(Asked::Refused))),
        page("waiting-busy", |app| app.page = Page::Waiting(Some(Asked::Busy))),
        page("working", |app| app.page = Page::Working { asking: false, part: 0.6 }),
        page("working-asking", |app| app.page = Page::Working { asking: true, part: 0.0 }),
        page("done", move |app| {
            several(app);
            app.page = Page::Done;
        }),
        page("remove", |app| {
            app.installing = false;
            app.entries = vec![entry(INSTALLED, Kind::Installed, [33, 0, 3], Plugin::Same)];
            app.page = Page::Remove;
        }),
        page("remove-several", move |app| {
            several(app);
            app.installing = false;
            app.keep_settings = false;
            app.page = Page::Remove;
        }),
        page("remove-nothing", |app| {
            app.installing = false;
            app.only_remove = true;
            app.page = Page::Remove;
        }),
        page("removed", |app| {
            app.installing = false;
            app.page =
                Page::Removed(Outcome { removed: vec![DLL.into()], settings: vec![Settings::Kept(SETTINGS.into())] });
        }),
        page("removed-several", |app| {
            app.installing = false;
            app.page = Page::Removed(Outcome {
                removed: vec![DLL.into(), Path::new(LONG).join(r"obs-plugins\64bit\stream_chat.dll")],
                settings: vec![Settings::Shared(SETTINGS.into()), Settings::Deleted(Path::new(LONG).join("config"))],
            });
        }),
        page("removed-nothing", |app| {
            app.installing = false;
            app.page = Page::Removed(Outcome { removed: Vec::new(), settings: vec![Settings::Stuck(SETTINGS.into())] });
        }),
        page("failed-in-use", |app| app.page = trouble(Wrong::InUse, DLL)),
        page("failed-no-rights", |app| app.page = trouble(Wrong::NoRights, DLL)),
        page("failed-declined", |app| app.page = trouble(Wrong::Declined, "")),
        page("failed-antivirus", |app| app.page = trouble(Wrong::Antivirus, DLL)),
        page("failed-disk-full", |app| app.page = trouble(Wrong::DiskFull, r"C:\")),
        page("failed-missing", |app| app.page = trouble(Wrong::Missing, STEAM)),
        page("failed-other", |app| {
            app.page = trouble(Wrong::Other, LONG);
            if let Page::Failed(trouble) = &mut app.page {
                trouble.restored = false;
            }
        }),
        page("broken", |app| app.page = Page::Broken),
    ]
}

#[test]
fn no_page_loses_words_in_any_language() {
    let world = World::new();
    world.protect(&world.root.join("Program Files"));
    let computer = Arc::new(world.computer);
    for scale in [1.0, 1.5] {
        let mut look = Look::new(app(&computer, true, false), scale);
        for (lang, code, _) in LANGS {
            for (name, set) in pages() {
                look.app = app(&computer, name != "broken", false);
                look.app.lang = lang;
                set(&mut look.app);
                let shapes = look.settle();
                let name = format!("{name}-{}-{}", code.to_lowercase(), scale * 100.0);
                look.save(&name);
                let footer = SIZE[1] - FOOTER;
                for ClippedShape { clip_rect, shape, .. } in shapes {
                    let Shape::Text(words) = shape else { continue };
                    let place = words.visual_bounding_rect();
                    let said = words.galley.text().to_owned();
                    let window = Rect::from_min_size(pos2(0.0, 0.0), SIZE.into()).shrink(6.0);
                    assert!(
                        window.contains_rect(place) || place.top() > clip_rect.bottom(),
                        "{name}: outside the window: {said}"
                    );
                    let crosses = place.top() < footer - 1.0
                        && place.bottom() > footer + 1.0
                        && clip_rect.bottom() > footer + 1.0;
                    assert!(!crosses, "{name}: runs into the buttons: {said}");
                    // In a list that scrolls, words may be hidden; on a page they may not.
                    let long_list = name.starts_with("choose-several")
                        || name.starts_with("choose-wrong")
                        || name.starts_with("remove-several");
                    assert!(long_list || clip_rect.expand(1.0).contains_rect(place), "{name}: cut off: {said}");
                }
            }
        }
    }
}

#[test]
fn the_buttons_of_the_bottom_line_do_not_touch() {
    let world = World::new();
    let folder = world.root.join("OBS");
    world.protect(&folder);
    let computer = Arc::new(world.computer);
    for (lang, ..) in LANGS {
        let mut look = Look::new(app(&computer, true, false), 1.0);
        look.app.lang = lang;
        look.app.page = Page::Choose;
        look.app.entries = vec![entry(&folder.display().to_string(), Kind::Installed, [33, 0, 3], Plugin::Other(None))];
        let shapes = look.settle();
        let bottom = shapes.iter().filter_map(|shape| match &shape.shape {
            Shape::Text(words) if words.pos.y > SIZE[1] - FOOTER => Some(words.visual_bounding_rect()),
            _ => None,
        });
        let mut places: Vec<Rect> = bottom.collect();
        places.sort_by(|a, b| a.left().total_cmp(&b.left()));
        assert_eq!(places.len(), 3, "remove, the hint about rights, update");
        assert!(places.windows(2).all(|pair| pair[1].left() - pair[0].right() > 8.0), "{lang:?}: {places:?}");
    }
}

#[test]
fn the_keyboard_alone_is_enough_to_install_and_remove() {
    let world = World::new();
    let obs = world.installed_obs("33.0.3");
    let settings = obs::settings(&world.computer, &obs);
    std::fs::create_dir_all(&settings).unwrap();
    let computer = Arc::new(world.computer);
    let mut look = Look::new(app(&computer, true, false), 1.0);
    look.app.look();
    look.until(|page| *page == Page::Choose);
    look.press(Key::Enter);
    look.until(|page| *page == Page::Done);
    let file = obs::modules(&obs).join(PLUGIN);
    assert!(file.is_file());

    let mut look = Look::new(app(&computer, false, true), 1.0);
    look.app.look();
    look.until(|page| *page == Page::Remove);
    // Enter alone does not remove anything: the button has to be reached first.
    look.press(Key::Enter);
    assert_eq!(look.app.page, Page::Remove);
    // The first stop is the switch about the settings.
    look.press(Key::Tab);
    look.press(Key::Space);
    assert!(!look.app.keep_settings);
    look.press(Key::Space);
    look.press(Key::Tab);
    look.press(Key::Enter);
    look.until(|page| matches!(page, Page::Removed(_)));
    assert!(!file.exists() && settings.is_dir());
    look.press(Key::Escape);
    assert_eq!(look.app.effects, [Effect::Close]);
}

#[test]
fn an_update_ticks_the_obs_that_have_the_plugin_and_a_first_installation_all() {
    let world = World::new();
    world.installed_obs("33.0.3");
    let steam = world.steam_obs("32.0.0");
    let computer = Arc::new(world.computer);
    let ticked = |look: &Look| look.app.entries.iter().map(|entry| entry.chosen).collect::<Vec<_>>();
    let mut look = Look::new(app(&computer, true, false), 1.0);
    look.app.look();
    look.until(|page| *page == Page::Choose);
    assert_eq!(ticked(&look), [true, true]);
    // What the person unticked stays so when the window looks again.
    look.app.entries[0].chosen = false;
    std::fs::write(obs::modules(&steam).join(PLUGIN), "older").unwrap();
    look.app.look();
    while look.app.looking {
        look.frame(Vec::new());
    }
    assert_eq!(ticked(&look), [false, true]);
    let mut look = Look::new(app(&computer, true, false), 1.0);
    look.app.look();
    look.until(|page| *page == Page::Choose);
    assert_eq!(ticked(&look), [false, true]);
    assert!(matches!(look.app.main_step(), Step::Update));
}

#[test]
fn a_folder_that_is_shown_is_added_and_one_without_obs_is_said_to_be_wrong() {
    let world = World::new();
    let portable = world.portable_obs("Portable", "33.0.3");
    let temp = world.computer.places.temp.clone();
    let computer = Arc::new(world.computer);
    let mut look = Look::new(app(&computer, true, false), 1.0);
    look.app.look();
    look.until(|page| *page == Page::Choose);
    assert!(look.app.entries.is_empty());
    look.app.add(&temp);
    assert!(look.app.nothing_there && look.app.entries.is_empty());
    look.app.add(&portable.join("bin"));
    look.app.add(&portable);
    assert!(!look.app.nothing_there && look.app.entries.len() == 1 && look.app.entries[0].chosen);
    // It is still there when the window looks again.
    look.app.look();
    while look.app.looking {
        look.frame(Vec::new());
    }
    assert_eq!(look.app.entries.len(), 1);
}

#[test]
fn an_open_obs_is_asked_to_close_and_the_work_goes_on() {
    let world = World::new();
    let obs = world.portable_obs("Portable", "33.0.3");
    let mut dummy = world.run_obs(&obs);
    // The dummy is a real program without a version: put the plain file back once it has ended.
    let computer = Arc::new(world.computer);
    let mut look = Look::new(app(&computer, true, false), 1.0);
    look.app.look();
    look.until(|page| *page == Page::Choose);
    assert!(look.app.entries[0].obs.running);
    look.press(Key::Enter);
    look.until(|page| *page == Page::Waiting(None));
    assert!(!obs::modules(&obs).join(PLUGIN).exists());
    // Giving up leads back to the first page.
    look.press(Key::Escape);
    look.until(|page| *page == Page::Choose);
    look.press(Key::Enter);
    look.until(|page| *page == Page::Waiting(None));
    look.press(Key::Enter);
    look.until(|page| *page == Page::Done);
    assert!(dummy.wait().unwrap().success(), "it was closed, not killed");
    assert!(obs::modules(&obs).join(PLUGIN).exists());
}
