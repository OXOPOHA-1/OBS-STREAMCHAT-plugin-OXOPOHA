//! Pictures of styles, for the gallery: `GET /api/styles/picture`, a PNG.
//!
//! | in the address | meaning |
//! |---|---|
//! | `style` | the id of a style; if there is no such style, the picture shows the one in use |
//! | `w`, `h` | size of the picture in pixels |
//! | `scale` | how many of them one pixel of the design gets |
//! | `behind` | `day` (if nothing is said), `night`, `forest`, `arena`, `checker`, a colour (`%23202020`) or an uploaded picture (`/img/…`) |
//! | `set` | which sample messages are on it: `chat` (if nothing is said), `events`, `long`. Those that would fly past stand still. `thumb`: a few short ones, and without a `scale` as much of the chat as shows what the style is about |
//! | `v` | anything that changes when the style, the language or the program does: the browser keeps the picture for good then |
//!
//! Nothing here waits for the network: the pictures in the sample messages are part of the program.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH, X_CONTENT_TYPE_OPTIONS};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Router};
use parking_lot::Mutex;
use serde::Deserialize;
use sha1::{Digest, Sha1};
use streamchat_core::i18n;
use streamchat_show::{Still, World, still};
use streamchat_stage::chat::Options;
use streamchat_stage::design::{Design, FlowKind, Node, ShowKind, Side};
use tokio::sync::Semaphore;
use tokio::time::Instant;

use crate::app::Shared;
use crate::samples;
use crate::stage_socket::{Behind, Wish, at_rest, fit, rgb};
use crate::styles::Styles;

/// Pictures painted at the same time.
const PAINTERS: usize = 2;
/// All finished pictures together, in bytes.
const ROOM: usize = 8 << 20;
/// They are forgotten when nobody has looked at them for this long.
const KEPT_FOR: Duration = Duration::from_secs(300);
/// How long the pictures in the messages are waited for. They only have to be decoded.
const PATIENCE: Duration = Duration::from_secs(3);
const USUAL: [f64; 2] = [360.0, 240.0];

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Asked {
    style: String,
    w: Option<f64>,
    h: Option<f64>,
    scale: Option<f64>,
    behind: String,
    set: String,
    /// "1": as it looks with channels of one platform only.
    sole: String,
    v: String,
}

struct Kept {
    /// Says everything about how the picture looks.
    tag: String,
    png: Bytes,
    used: Instant,
}

struct Stills {
    painters: Semaphore,
    /// The one used last is at the end.
    kept: Mutex<VecDeque<Kept>>,
    /// What was behind the last one. All pictures of a gallery have the same, and it has to be unpacked only
    /// once for them.
    behind: Mutex<Option<Behind>>,
}

impl Stills {
    fn find(&self, tag: &str) -> Option<Bytes> {
        let mut kept = self.kept.lock();
        let mut found = kept.iter().position(|k| k.tag == tag).and_then(|at| kept.remove(at))?;
        found.used = Instant::now();
        let png = found.png.clone();
        kept.push_back(found);
        Some(png)
    }

    fn keep(self: &Arc<Stills>, tag: String, png: Bytes) {
        let mut kept = self.kept.lock();
        if kept.is_empty() {
            tokio::spawn(forget(Arc::downgrade(self)));
        }
        kept.push_back(Kept { tag, png, used: Instant::now() });
        while kept.iter().map(|k| k.png.len()).sum::<usize>() > ROOM {
            kept.pop_front();
        }
    }
}

/// Looks after the finished pictures for as long as there are any.
async fn forget(stills: std::sync::Weak<Stills>) {
    loop {
        tokio::time::sleep(KEPT_FOR / 4).await;
        let Some(stills) = stills.upgrade() else { return };
        let mut kept = stills.kept.lock();
        kept.retain(|k| k.used.elapsed() < KEPT_FOR);
        if kept.is_empty() {
            *stills.behind.lock() = None;
            return;
        }
    }
}

pub fn routes() -> Router<Arc<Shared>> {
    let stills = Stills { painters: Semaphore::new(PAINTERS), kept: Mutex::default(), behind: Mutex::default() };
    Router::new().route("/api/styles/picture", get(picture)).layer(Extension(Arc::new(stills)))
}

async fn picture(
    State(shared): State<Arc<Shared>>,
    Extension(stills): Extension<Arc<Stills>>,
    Query(asked): Query<Asked>,
    headers: HeaderMap,
) -> Response {
    let size = [asked.w.unwrap_or(USUAL[0]), asked.h.unwrap_or(USUAL[1])];
    let Some((size, scale)) = fit(size, asked.scale) else {
        return (StatusCode::BAD_REQUEST, "Bad request").into_response();
    };
    let design = shared.config.read(|config| Styles::design_of(config, &asked.style));
    let read = Design::read(&design);
    let scale = if asked.set == "thumb" && asked.scale.is_none() { size[0] as f32 / enough(&read) } else { scale };
    let lang = i18n::lang();
    let about =
        format!("{size:?} {scale} {} {} {} {} {design}", asked.behind, asked.set, asked.sole == "1", lang.code());
    let tag: String = Sha1::digest(about.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();

    let etag = format!("\"{tag}\"");
    let known = headers.get(IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(etag.as_str());
    let mut res = if known {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        match painted(&shared, &stills, &asked, read, size, scale, tag).await {
            Some((png, true)) => png.into_response(),
            // Another time the rest may be there as well.
            Some((png, false)) => {
                let kind = [(CONTENT_TYPE, "image/png"), (CACHE_CONTROL, "no-store")];
                return (kind, png).into_response();
            }
            None => return (StatusCode::INTERNAL_SERVER_ERROR, "No picture").into_response(),
        }
    };
    let keep = if asked.v.is_empty() { "no-cache" } else { "public, max-age=31536000, immutable" };
    let h = res.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static("image/png"));
    h.insert(CACHE_CONTROL, HeaderValue::from_static(keep));
    h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if let Ok(etag) = HeaderValue::from_str(&etag) {
        h.insert(ETAG, etag);
    }
    res
}

/// The picture, and whether it is complete.
async fn painted(
    shared: &Shared,
    stills: &Arc<Stills>,
    asked: &Asked,
    design: Design,
    size: [u32; 2],
    scale: f32,
    tag: String,
) -> Option<(Bytes, bool)> {
    if let Some(png) = stills.find(&tag) {
        return Some((png, true));
    }
    let _painter = stills.painters.acquire().await.ok()?;
    // Somebody may have wanted the same one while this was waiting.
    if let Some(png) = stills.find(&tag) {
        return Some((png, true));
    }
    let behind = Behind::find(&wish(&asked.behind), &shared.paths.images).await.unwrap_or(Behind::Checker);
    *stills.behind.lock() = Some(behind.clone());
    let order = Still {
        emotes: thrown(&design, size, scale, &asked.set),
        design: Arc::new(at_rest(design)),
        options: Options::default(),
        messages: samples::messages(&asked.set, i18n::lang()),
        sole: asked.sole == "1",
        size,
        scale,
        patience: PATIENCE,
    };
    let world = shared.world.clone();
    let (png, complete) = tokio::task::spawn_blocking(move || paint(&world, &order, &behind)).await.ok()??;
    if complete {
        stills.keep(tag, png.clone());
    }
    Some((png, complete))
}

/// Takes some milliseconds of a thread that may be blocked.
fn paint(world: &Arc<World>, order: &Still, behind: &Behind) -> Option<(Bytes, bool)> {
    let (pixels, complete) = still(world, order, &mut behind.backdrop(order.size, order.scale));
    let mut out = Vec::new();
    let mut png = png::Encoder::new(&mut out, order.size[0], order.size[1]);
    png.set_color(png::ColorType::Rgb);
    png.set_compression(png::Compression::Fast);
    png.write_header().ok()?.write_image_data(&rgb(&pixels)).ok()?;
    Some((out.into(), complete))
}

/// How wide a chat has to be, in its own pixels, to show what it is about in a small picture: a line
/// of messages needs more room than a column.
fn enough(design: &Design) -> f32 {
    match (design.flow.kind, design.flow.from) {
        (FlowKind::Column, _) | (FlowKind::Run, Side::Top | Side::Bottom) => 440.0,
        (FlowKind::Single, _) => 560.0,
        _ => 720.0,
    }
}

/// Where the emotes are all there is to see, the picture needs some of them: about as many as fill half of it.
fn thrown(design: &Design, size: [u32; 2], scale: f32, set: &str) -> Vec<Arc<str>> {
    let show = &design.scene.emotes;
    if !show.alone || show.kind == ShowKind::None || set == "none" {
        return Vec::new();
    }
    let room = size.map(|v| v as f32 / scale / show.size.max(1.0));
    let many = (room[0] * room[1] * 0.8).clamp(3.0, show.max.max(3.0)) as usize;
    samples::emotes().cycle().take(many).collect()
}

/// What is behind the chat, as the address says it.
fn wish(behind: &str) -> Wish {
    let said = Some(behind.to_string());
    match behind {
        "" => Wish { picture: Some("day".into()), ..Wish::default() },
        "checker" => Wish { checker: true, ..Wish::default() },
        colour if colour.starts_with('#') => Wish { color: said, ..Wish::default() },
        _ => Wish { picture: said, ..Wish::default() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage_socket::tests::{Bench, LONG};
    use crate::styles;
    use serde_json::json;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    struct Reply {
        status: u16,
        head: String,
        body: Vec<u8>,
    }

    fn get(bench: &Bench, query: &str, more: &str) -> Reply {
        let port = bench.shared().port;
        let mut tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
        tcp.set_read_timeout(Some(LONG)).unwrap();
        let path = format!("/api/styles/picture?{query}");
        write!(tcp, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{more}Connection: close\r\n\r\n").unwrap();
        let mut all = Vec::new();
        tcp.read_to_end(&mut all).unwrap();
        let end = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8(all[..end].to_vec()).unwrap().to_ascii_lowercase();
        Reply { status: head[9..12].parse().unwrap(), head, body: all[end + 4..].to_vec() }
    }

    fn decoded(png: &[u8]) -> ([u32; 2], Vec<u8>) {
        let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        ([info.width, info.height], pixels)
    }

    #[test]
    fn a_style_is_painted_once_and_the_browser_keeps_it() {
        let bench = Bench::new("still");
        let first = get(&bench, "style=classic&w=300&h=200&behind=night&set=chat&v=1", "");
        assert_eq!(first.status, 200, "{}", first.head);
        assert!(first.head.contains("content-type: image/png") && first.head.contains("immutable"), "{}", first.head);
        let (size, pixels) = decoded(&first.body);
        assert_eq!(size, [300, 200]);
        // There is a chat in front of the background.
        let (_, empty) = decoded(&get(&bench, "style=classic&w=300&h=200&behind=night&set=none", "").body);
        let differ = pixels.iter().zip(&empty).filter(|(a, b)| a != b).count();
        assert!(differ > 5000, "{differ}");
        assert!(empty.iter().any(|v| *v > 40), "the background is there");

        let begin = std::time::Instant::now();
        assert_eq!(get(&bench, "style=classic&w=300&h=200&behind=night&set=chat&v=2", "").body, first.body);
        assert!(begin.elapsed() < Duration::from_millis(200), "{:?}", begin.elapsed());

        // Without a version the browser asks each time, and is told that nothing has changed.
        let asks = get(&bench, "style=classic&w=300&h=200&behind=night&set=chat", "");
        let tag = asks.head.lines().find_map(|l| l.strip_prefix("etag: ")).unwrap().to_string();
        assert!(asks.head.contains("cache-control: no-cache"), "{}", asks.head);
        let again =
            get(&bench, "style=classic&w=300&h=200&behind=night&set=chat", &format!("If-None-Match: {tag}\r\n"));
        assert_eq!((again.status, again.body.len()), (304, 0));

        // Another style is another picture.
        let other = get(&bench, "style=bubbles&w=300&h=200&behind=night&set=chat&v=1", "");
        assert_ne!(decoded(&other.body).1, pixels);
    }

    #[test]
    fn messages_that_fly_past_stand_in_the_picture() {
        let bench = Bench::new("still-flying");
        for (kind, from) in [("run", "bottom"), ("run", "right"), ("lanes", "right")] {
            let design = json!({ "flow": { "kind": kind, "from": from } });
            let wish = styles::Wish { id: None, name: Some("mine"), from: None, body: styles::Body::Design(&design) };
            let Ok(style) = Styles::save(&bench.shared().config, wish) else { panic!("{kind} is not saved") };
            let paint = |set: &str| get(&bench, &format!("style={style}&w=300&h=200&set={set}"), "").body;
            let (chat, empty) = (decoded(&paint("chat")).1, decoded(&paint("none")).1);
            let differ = chat.iter().zip(&empty).filter(|(a, b)| a != b).count();
            assert!(differ > 5000, "{kind} from {from}: {differ}");
        }
    }

    /// The gallery shows every one of them in a small picture: something has to be there, whatever the
    /// messages do and however wide the chat was meant to be.
    #[test]
    fn small_pictures_show_every_way_messages_go() {
        let bench = Bench::new("still-small");
        let empty = |style: &str| decoded(&get(&bench, &format!("style={style}&w=198&h=144&set=none"), "").body).1;
        let presets = streamchat_stage::presets::all().iter().map(|p| p.id);
        let kind = |id: &str| Styles::design_of(&bench.shared().config.get(), id)["flow"]["kind"].to_string();
        let mut seen = std::collections::HashSet::new();
        for id in presets.filter(|id| seen.insert(kind(id))) {
            let reply = get(&bench, &format!("style={id}&w=198&h=144&set=thumb&v=1"), "");
            let (size, pixels) = decoded(&reply.body);
            assert_eq!(size, [198, 144], "{id}");
            let differ = pixels.iter().zip(&empty(id)).filter(|(a, b)| a != b).count();
            assert!(differ > 1500, "{id}: {differ}");
        }
        assert!(seen.len() > 6, "{seen:?}");
    }

    /// The jar of emotes and everything else that shows nothing but emotes: the picture is not of an empty jar.
    #[test]
    fn where_there_are_only_emotes_some_lie_there() {
        let bench = Bench::new("still-emotes");
        let mut seen = 0;
        for preset in streamchat_stage::presets::all() {
            let design = |id: &str| Design::read(&Styles::design_of(&bench.shared().config.get(), id));
            if !design(preset.id).scene.emotes.alone {
                continue;
            }
            for id in std::iter::once(preset.id.to_string())
                .chain(preset.themes.iter().map(|theme| format!("{}/{}", preset.id, theme.id)))
            {
                let paint = |set: &str| {
                    decoded(&get(&bench, &format!("style={}&w=198&h=144&set={set}", id.replace('/', "%2F")), "").body).1
                };
                let differ = paint("thumb").iter().zip(&paint("none")).filter(|(a, b)| a != b).count();
                assert!(differ > 6000, "{id}: {differ}");
                seen += 1;
            }
        }
        assert!(seen > 3, "{seen}");
    }

    #[test]
    fn many_at_once_are_painted_one_after_another() {
        let bench = Bench::new("stills");
        let one = |n: usize| get(&bench, &format!("style=classic&w={}&h=120&v=1", 100 + n % 6), "").status;
        std::thread::scope(|s| {
            let all: Vec<_> = (0..24).map(|n| s.spawn(move || one(n))).collect();
            assert!(all.into_iter().all(|t| t.join().unwrap() == 200));
        });
    }

    #[test]
    fn whatever_makes_no_sense_gives_no_picture_or_a_usual_one() {
        let bench = Bench::new("still-wrong");
        assert_eq!(get(&bench, "w=0&h=10", "").status, 400);
        assert_eq!(get(&bench, "w=many", "").status, 400);
        for usual in ["", "style=nobody&behind=nowhere&set=nothing", "behind=%23ff0000", "behind=checker"] {
            assert_eq!(decoded(&get(&bench, usual, "").body).0, [360, 240], "{usual}");
        }
    }

    #[test]
    fn finished_pictures_do_not_fill_the_memory() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_time().start_paused(true).build().unwrap();
        rt.block_on(async {
            let behind = Mutex::new(Some(Behind::Checker));
            let stills = Arc::new(Stills { painters: Semaphore::new(1), kept: Mutex::default(), behind });
            for n in 0..20 {
                stills.keep(n.to_string(), vec![0; ROOM / 8].into());
                assert!(stills.find("0").is_some(), "the one that is in use stays");
            }
            assert_eq!(stills.kept.lock().len(), 8);
            assert!(stills.find("1").is_none() && stills.find("19").is_some());
            tokio::time::sleep(KEPT_FOR / 2).await;
            assert!(stills.find("19").is_some());
            tokio::time::sleep(KEPT_FOR * 3 / 4).await;
            assert_eq!(stills.kept.lock().len(), 1);
            tokio::time::sleep(KEPT_FOR * 2).await;
            assert!(stills.kept.lock().is_empty() && stills.behind.lock().is_none());
        });
    }
}
