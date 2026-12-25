//! What is behind the chat of a preview: a colour, squares, or a picture that stands for a game.

use std::path::Path;
use std::sync::{Arc, Weak};

use parking_lot::Mutex;
use serde::Deserialize;
use streamchat_core::look::clean_color;
use streamchat_draw::soft::{Backdrop, Ground};
use streamchat_pics::film::{self, Fit, Limits, film};

use crate::{samples, uploads};

/// As a page asks for it: one of these. None of them: nothing is behind the chat.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Wish {
    /// `#rrggbb`.
    pub color: Option<String>,
    pub checker: bool,
    /// One of the plugin's own (`day`, `night`, …), or the address of an uploaded one (`/img/…`).
    pub picture: Option<String>,
    pub clear: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Behind {
    /// Nothing. The page gets a transparent picture.
    #[default]
    Clear,
    Colour([u8; 3]),
    Checker,
    /// The file of a picture, see [`unpack`]. It covers everything.
    Picture(Arc<[u8]>),
}

/// The pictures that are behind chats at the moment. Many previews have the same one.
static IN_USE: Mutex<Vec<(String, Weak<[u8]>)>> = Mutex::new(Vec::new());

/// A picture behind a preview is not kept larger than this along either side.
const LARGEST: u32 = 1920;

/// The squares of a picture that has nothing behind it, as in the settings page: their colours, and their
/// side in pixels of the design.
const SQUARES: [[u8; 3]; 2] = [[0x1b, 0x1e, 0x24], [0x14, 0x16, 0x1b]];
const SQUARE: f32 = 9.0;

impl Behind {
    /// Uploaded pictures lie in `images`. Nothing if there is no such picture.
    pub async fn find(wish: &Wish, images: &Path) -> Option<Behind> {
        if let Some(color) = &wish.color {
            return colour(color).map(Behind::Colour);
        }
        let Some(name) = &wish.picture else {
            return Some(if wish.checker { Behind::Checker } else { Behind::Clear });
        };
        let picture = if let Some(own) = samples::background(name) {
            let name = name.clone();
            tokio::task::spawn_blocking(move || shared(name, || Some(own.to_vec()))).await
        } else {
            let file = images.join(name.strip_prefix("/img/").filter(|name| uploads::is_image_name(name))?);
            tokio::task::spawn_blocking(move || shared(file.display().to_string(), || std::fs::read(&file).ok())).await
        };
        // Whatever cannot be painted later is found out now, while somebody can be told.
        picture.ok()?.map(Behind::Picture)
    }

    /// Behind pictures of this size. `scale`: how many of their pixels one of the design gets. A picture
    /// is brought to every size anew, which takes some milliseconds.
    pub fn backdrop(&self, size: [u32; 2], scale: f32) -> Backdrop {
        let ground = match self {
            Behind::Clear => Ground::Colour([0; 3]),
            Behind::Colour(colour) => Ground::Colour(*colour),
            Behind::Checker => {
                let side = (SQUARE * scale).round().max(1.0) as u32;
                Ground::Checker { one: SQUARES[0], other: SQUARES[1], side }
            }
            Behind::Picture(file) => match covering(file, size) {
                Some(rgb) => return Backdrop::new(&Ground::Picture { size, rgb: &rgb }, size),
                None => Ground::Colour(SQUARES[1]),
            },
        };
        Backdrop::new(&ground, size)
    }
}

/// `#rgb` or `#rrggbb`.
fn colour(text: &str) -> Option<[u8; 3]> {
    let clean = clean_color(text)?;
    let value = u32::from_str_radix(clean.strip_prefix('#')?, 16).ok()?;
    Some([(value >> 16) as u8, (value >> 8) as u8, value as u8])
}

/// The picture with this name, unpacked by the first one who needs it. Takes a while, and whoever comes in
/// between waits for it: not for a thread that has other things to do.
fn shared(name: String, read: impl FnOnce() -> Option<Vec<u8>>) -> Option<Arc<[u8]>> {
    let mut all = IN_USE.lock();
    all.retain(|(_, picture)| picture.strong_count() > 0);
    if let Some(found) = all.iter().find(|(known, _)| *known == name).and_then(|(_, picture)| picture.upgrade()) {
        return Some(found);
    }
    let picture: Arc<[u8]> = unpack(&read()?)?.into();
    all.push((name, Arc::downgrade(&picture)));
    Some(picture)
}

/// Writes a picture down as a PNG without compression. While somebody makes a window larger the picture is
/// needed in a new size many times a second; to read it from this file takes hardly any time.
fn unpack(file: &[u8]) -> Option<Vec<u8>> {
    let room = film::size(file)?.map(|side| side.min(LARGEST));
    let film = film(file, Fit::Inside(room), Limits { frames: 1, ..Limits::default() }).ok()?;
    let mut out = Vec::new();
    let mut png = png::Encoder::new(&mut out, film.size[0], film.size[1]);
    png.set_color(png::ColorType::Rgb);
    png.set_compression(png::Compression::NoCompression);
    png.set_filter(png::Filter::NoFilter);
    png.write_header().ok()?.write_image_data(&rgb(film.frames.first()?)).ok()?;
    Some(out)
}

/// The picture, large enough to fill all of it, and what sticks out cut off.
fn covering(file: &[u8], size: [u32; 2]) -> Option<Vec<u8>> {
    let output = size[0] as usize * size[1] as usize * 4;
    let film = film(file, Fit::Cover(size), Limits { frames: 1, output, ..Limits::default() }).ok()?;
    film.frames.first().map(|pixels| rgb(pixels))
}

/// Pixels without their alpha. What could be seen through is black.
pub fn rgb(pixels: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels.len() / 4 * 3);
    pixels.as_chunks::<4>().0.iter().for_each(|px| out.extend_from_slice(&px[..3]));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use streamchat_draw::Frame;
    use streamchat_draw::soft::Soft;

    /// The picture that is seen where there is no chat.
    fn seen(behind: &Behind, size: [u32; 2], scale: f32) -> Vec<[u8; 4]> {
        let mut out = Vec::new();
        let frame = Frame { size, ..Frame::default() };
        Soft::new().draw_over(&frame, &mut behind.backdrop(size, scale), &mut out);
        out.as_chunks().0.to_vec()
    }

    fn wish(json: serde_json::Value) -> Wish {
        serde_json::from_value(json).unwrap()
    }

    #[tokio::test]
    async fn what_a_page_asks_for_is_found() {
        let nowhere = Path::new("there is no such folder");
        let find = async |json| Behind::find(&wish(json), nowhere).await;
        assert_eq!(find(serde_json::json!({})).await, Some(Behind::Clear));
        assert_eq!(find(serde_json::json!({ "clear": true })).await, Some(Behind::Clear));
        assert_eq!(find(serde_json::json!({ "checker": true })).await, Some(Behind::Checker));
        assert_eq!(find(serde_json::json!({ "color": "#0a0B0c" })).await, Some(Behind::Colour([10, 11, 12])));
        assert!(matches!(find(serde_json::json!({ "picture": "day" })).await, Some(Behind::Picture(_))));
        for wrong in [
            serde_json::json!({ "color": "red" }),
            serde_json::json!({ "picture": "nowhere" }),
            serde_json::json!({ "picture": "/img/../config.json" }),
            serde_json::json!({ "picture": "/img/0123456789abcdef.png" }),
            serde_json::json!({ "picture": "https://example.com/a.png" }),
        ] {
            assert_eq!(find(wrong.clone()).await, None, "{wrong}");
        }
    }

    #[tokio::test]
    async fn an_uploaded_picture_is_read_and_a_damaged_one_refused() {
        let dir = std::env::temp_dir().join(format!("streamchat-behind-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let name = format!("{}.webp", "a".repeat(16));
        assert!(uploads::is_image_name(&name));
        std::fs::write(dir.join(&name), samples::background("night").unwrap()).unwrap();
        let ask = wish(serde_json::json!({ "picture": format!("/img/{name}") }));
        assert!(matches!(Behind::find(&ask, &dir).await, Some(Behind::Picture(_))));
        std::fs::write(dir.join(&name), b"no picture at all").unwrap();
        assert_eq!(Behind::find(&ask, &dir).await, None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn previews_with_the_same_picture_share_it() {
        let nowhere = Path::new("there is no such folder");
        let find = async |name: &str| match Behind::find(&wish(serde_json::json!({ "picture": name })), nowhere).await {
            Some(Behind::Picture(picture)) => picture,
            other => panic!("{other:?}"),
        };
        let (one, other, different) = (find("forest").await, find("forest").await, find("arena").await);
        assert!(Arc::ptr_eq(&one, &other) && !Arc::ptr_eq(&one, &different));
        // It is gone when nobody shows it any more.
        let gone = Arc::downgrade(&one);
        drop((one, other));
        assert_eq!(gone.strong_count(), 0);
    }

    #[test]
    fn an_unpacked_picture_looks_the_same() {
        let file = samples::background("day").unwrap();
        let size = [200, 300];
        let before = covering(file, size).unwrap();
        let after = covering(&unpack(file).unwrap(), size).unwrap();
        assert_eq!(before.len(), after.len());
        let most = before.iter().zip(&after).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(most <= 1, "{most}");
        // Those of the streamer may be of any size.
        let mut large = Vec::new();
        let mut png = png::Encoder::new(&mut large, 4000, 30);
        png.set_color(png::ColorType::Grayscale);
        png.write_header().unwrap().write_image_data(&vec![77; 4000 * 30]).unwrap();
        assert_eq!(film::size(&unpack(&large).unwrap()), Some([1920, 14]));
        assert_eq!(covering(&unpack(&large).unwrap(), [3, 2]).unwrap(), [77; 18]);
    }

    #[test]
    fn it_fills_the_picture_from_edge_to_edge() {
        let one = seen(&Behind::Colour([1, 2, 3]), [20, 10], 1.0);
        assert!(one.len() == 200 && one.iter().all(|px| *px == [1, 2, 3, 255]));

        let squares = seen(&Behind::Checker, [40, 20], 2.0);
        assert_eq!((squares[0][..3].to_vec(), squares[17][..3].to_vec()), (SQUARES[0].to_vec(), SQUARES[0].to_vec()));
        assert_eq!(squares[18][..3], SQUARES[1]);

        for size in [[90, 200], [400, 60]] {
            let picture =
                seen(&Behind::Picture(unpack(samples::background("day").unwrap()).unwrap().into()), size, 1.0);
            let [w, h] = size.map(|v| v as usize);
            // All of it is the picture: no row and no column is left black.
            for y in 0..h {
                assert!(picture[y * w..][..w].iter().any(|px| px[..3] != [0; 3]), "row {y} of {size:?}");
            }
            assert!((0..w).all(|x| (0..h).any(|y| picture[y * w + x][..3] != [0; 3])), "a column of {size:?}");
        }
    }

    #[test]
    fn a_file_that_is_no_picture_leaves_a_plain_colour() {
        let all = seen(&Behind::Picture(b"nothing".as_slice().into()), [4, 4], 1.0);
        assert_eq!(all[5][..3], SQUARES[1]);
    }
}
