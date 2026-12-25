//! The picture decoder. PNG, GIF and lossless WebP files are made here; the few files in `data/`
//! (lossy WebP, JPEG, AVIF) were written with Pillow.

use std::borrow::Cow;

use streamchat_pics::Kind;
use streamchat_pics::film::{Film, FilmError, Fit, Limits, film, size};

type Pixel = [u8; 4];

const CLEAR: Pixel = [0, 0, 0, 0];
const RED: Pixel = [255, 0, 0, 255];
const GREEN: Pixel = [0, 255, 0, 255];
const BLUE: Pixel = [0, 0, 255, 255];

fn data(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn decode(bytes: &[u8], fit: Fit) -> Film {
    let film = film(bytes, fit, Limits::default()).unwrap();
    check(&film);
    film
}

/// What holds for every result.
fn check(film: &Film) {
    assert_eq!(film.frames.len(), film.ends.len());
    assert!(!film.frames.is_empty());
    assert!(film.ends[0] > 0);
    assert!(film.ends.windows(2).all(|w| w[0] < w[1]), "{:?}", film.ends);
    let bytes = film.size[0] as usize * film.size[1] as usize * 4;
    for frame in &film.frames {
        assert_eq!(frame.len(), bytes);
        assert!(frame.as_chunks::<4>().0.iter().all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]));
    }
}

fn at(film: &Film, frame: usize, x: u32, y: u32) -> Pixel {
    let start = (y * film.size[0] + x) as usize * 4;
    film.frames[frame][start..start + 4].try_into().unwrap()
}

#[track_caller]
fn near(found: Pixel, wanted: Pixel, tolerance: u8) {
    assert!(found.iter().zip(wanted).all(|(&f, w)| f.abs_diff(w) <= tolerance), "{found:?} is not {wanted:?}");
}

fn solid(width: u32, height: u32, colour: Pixel) -> Vec<u8> {
    colour.repeat((width * height) as usize)
}

/// A picture whose left half is one colour and whose right half another.
fn halves(width: u32, height: u32, left: Pixel, right: Pixel) -> Vec<u8> {
    (0..width * height).flat_map(|i| if i % width < width / 2 { left } else { right }).collect()
}

// ------------------------------------------------------------------------------- making files

fn png_file(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().unwrap().write_image_data(rgba).unwrap();
    out
}

struct Part {
    at: [u32; 2],
    size: [u32; 2],
    colour: Pixel,
    delay_ms: u16,
}

fn part(x: u32, y: u32, w: u32, h: u32, colour: Pixel) -> Part {
    Part { at: [x, y], size: [w, h], colour, delay_ms: 100 }
}

/// An APNG; the first part has to cover the whole picture.
fn apng_file(size: [u32; 2], parts: &[(Part, png::DisposeOp, png::BlendOp)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, size[0], size[1]);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_animated(parts.len() as u32, 0).unwrap();
    let mut writer = encoder.write_header().unwrap();
    for (i, (part, dispose, blend)) in parts.iter().enumerate() {
        if i > 0 {
            writer.set_frame_position(0, 0).unwrap();
            writer.set_frame_dimension(part.size[0], part.size[1]).unwrap();
            writer.set_frame_position(part.at[0], part.at[1]).unwrap();
        }
        writer.set_frame_delay(part.delay_ms, 1000).unwrap();
        writer.set_dispose_op(*dispose).unwrap();
        writer.set_blend_op(*blend).unwrap();
        writer.write_image_data(&solid(part.size[0], part.size[1], part.colour)).unwrap();
    }
    writer.finish().unwrap();
    out
}

/// The colours of the test GIFs, by index; the first index stands for transparency.
const PALETTE: [u8; 12] = [0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255];

struct GifPart {
    at: [u16; 2],
    size: [u16; 2],
    pixels: Vec<u8>,
    delay_cs: u16,
    dispose: gif::DisposalMethod,
}

fn gif_part(x: u16, y: u16, w: u16, h: u16, index: u8, dispose: gif::DisposalMethod) -> GifPart {
    GifPart { at: [x, y], size: [w, h], pixels: vec![index; usize::from(w) * usize::from(h)], delay_cs: 10, dispose }
}

fn gif_file(size: [u16; 2], parts: &[GifPart]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = gif::Encoder::new(&mut out, size[0], size[1], &PALETTE).unwrap();
    for part in parts {
        let frame = gif::Frame {
            left: part.at[0],
            top: part.at[1],
            width: part.size[0],
            height: part.size[1],
            buffer: Cow::Borrowed(part.pixels.as_slice()),
            delay: part.delay_cs,
            dispose: part.dispose,
            transparent: Some(0),
            ..gif::Frame::default()
        };
        encoder.write_frame(&frame).unwrap();
    }
    drop(encoder);
    out
}

fn webp_file(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    image_webp::WebPEncoder::new(&mut out).encode(rgba, width, height, image_webp::ColorType::Rgba8).unwrap();
    out
}

fn chunk(out: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(name);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    out.resize(out.len() + data.len() % 2, 0);
}

fn three(value: u32) -> [u8; 3] {
    let [a, b, c, _] = value.to_le_bytes();
    [a, b, c]
}

/// An animated WebP of lossless frames. `flags`: 1 clears the frame's area afterwards, 2 replaces
/// instead of blending. The background colour is one that must never be seen.
fn animated_webp(size: [u32; 2], parts: &[(Part, u8)]) -> Vec<u8> {
    let mut body = b"WEBP".to_vec();
    let mut header = vec![0x12, 0, 0, 0];
    header.extend_from_slice(&three(size[0] - 1));
    header.extend_from_slice(&three(size[1] - 1));
    chunk(&mut body, b"VP8X", &header);
    chunk(&mut body, b"ANIM", &[255, 0, 255, 255, 0, 0]);
    for (part, flags) in parts {
        let mut frame = Vec::new();
        for value in [part.at[0] / 2, part.at[1] / 2, part.size[0] - 1, part.size[1] - 1] {
            frame.extend_from_slice(&three(value));
        }
        frame.extend_from_slice(&three(u32::from(part.delay_ms)));
        frame.push(*flags);
        let still = webp_file(part.size[0], part.size[1], &solid(part.size[0], part.size[1], part.colour));
        // The one chunk after the file header.
        assert_eq!(&still[12..16], b"VP8L");
        frame.extend_from_slice(&still[12..]);
        chunk(&mut body, b"ANMF", &frame);
    }
    let mut file = Vec::new();
    chunk(&mut file, b"RIFF", &body);
    file
}

/// One file of every kind and way of being put together.
fn samples() -> Vec<(&'static str, Vec<u8>)> {
    let picture = halves(16, 16, RED, [0, 0, 255, 128]);
    let mut list = vec![
        ("png", png_file(16, 16, &picture)),
        ("apng", apng_file([16, 16], &apng_parts())),
        ("gif", gif_file([16, 16], &gif_parts())),
        ("webp", webp_file(16, 16, &picture)),
        ("animated webp", animated_webp([16, 16], &webp_parts())),
    ];
    for name in [
        "lossy.webp",
        "lossy-still-alpha.webp",
        "lossy-alpha.webp",
        "two.jpg",
        "progressive.jpg",
        "gray.jpg",
        "cmyk.jpg",
        "turned.jpg",
    ] {
        list.push((name, data(name)));
    }
    list
}

fn apng_parts() -> Vec<(Part, png::DisposeOp, png::BlendOp)> {
    use png::{BlendOp, DisposeOp};
    vec![
        (part(0, 0, 16, 16, RED), DisposeOp::None, BlendOp::Source),
        // Stays.
        (part(0, 0, 8, 8, GREEN), DisposeOp::None, BlendOp::Source),
        // Taken back afterwards.
        (part(8, 8, 8, 8, BLUE), DisposeOp::Previous, BlendOp::Source),
        // Its area is cleared afterwards.
        (part(8, 0, 8, 8, BLUE), DisposeOp::Background, BlendOp::Source),
        // Blended over, then replacing.
        (part(0, 8, 8, 8, [0, 0, 255, 128]), DisposeOp::None, BlendOp::Over),
        (part(0, 0, 8, 8, [0, 0, 255, 128]), DisposeOp::None, BlendOp::Source),
    ]
}

fn gif_parts() -> Vec<GifPart> {
    use gif::DisposalMethod::{Background, Keep, Previous};
    vec![
        gif_part(0, 0, 16, 16, 1, Keep),
        gif_part(0, 0, 8, 8, 2, Keep),
        gif_part(8, 8, 8, 8, 3, Previous),
        gif_part(8, 0, 8, 8, 3, Background),
        // Transparent pixels change nothing.
        gif_part(0, 0, 16, 16, 0, Keep),
    ]
}

fn webp_parts() -> Vec<(Part, u8)> {
    vec![
        (part(0, 0, 16, 16, RED), 2),
        (part(0, 0, 8, 8, GREEN), 0),
        // Its area is cleared afterwards.
        (part(8, 8, 8, 8, BLUE), 1),
        // A blended frame as large as the picture, after one that was cleared.
        (part(0, 0, 16, 16, [0, 0, 255, 128]), 0),
        (part(0, 0, 8, 8, [0, 0, 255, 128]), 2),
    ]
}

/// The middles of the four quarters of a 16 by 16 picture.
fn quarters(film: &Film, frame: usize) -> [Pixel; 4] {
    [at(film, frame, 4, 4), at(film, frame, 12, 4), at(film, frame, 4, 12), at(film, frame, 12, 12)]
}

// ------------------------------------------------------------------------------------ formats

#[test]
fn a_still_picture_comes_out_premultiplied() {
    let film = decode(&png_file(4, 2, &solid(4, 2, [200, 100, 0, 128])), Fit::Height(2));
    assert_eq!((film.size, film.frames.len(), film.ends.as_slice()), ([4, 2], 1, &[100][..]));
    assert_eq!(at(&film, 0, 3, 1), [100, 50, 0, 128]);
}

#[test]
fn png_of_other_colour_types() {
    let mut palette = Vec::new();
    let mut encoder = png::Encoder::new(&mut palette, 2, 1);
    encoder.set_color(png::ColorType::Indexed);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_palette(vec![255, 0, 0, 0, 255, 0]);
    encoder.set_trns(vec![255, 0]);
    encoder.write_header().unwrap().write_image_data(&[0, 1]).unwrap();
    let film = decode(&palette, Fit::Height(1));
    assert_eq!([at(&film, 0, 0, 0), at(&film, 0, 1, 0)], [RED, CLEAR]);

    let mut gray = Vec::new();
    let mut encoder = png::Encoder::new(&mut gray, 2, 1);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Sixteen);
    encoder.write_header().unwrap().write_image_data(&[0x80, 0, 0xff, 0xff]).unwrap();
    let film = decode(&gray, Fit::Height(1));
    assert_eq!([at(&film, 0, 0, 0), at(&film, 0, 1, 0)], [[128, 128, 128, 255], [255; 4]]);
}

#[test]
fn apng_frames_are_put_together() {
    let film = decode(&apng_file([16, 16], &apng_parts()), Fit::Height(16));
    let half = [0, 0, 128, 128];
    assert_eq!(quarters(&film, 0), [RED; 4]);
    assert_eq!(quarters(&film, 1), [GREEN, RED, RED, RED]);
    assert_eq!(quarters(&film, 2), [GREEN, RED, RED, BLUE]);
    assert_eq!(quarters(&film, 3), [GREEN, BLUE, RED, RED]);
    assert_eq!(quarters(&film, 4), [GREEN, CLEAR, [127, 0, 128, 255], RED]);
    assert_eq!(quarters(&film, 5), [half, CLEAR, [127, 0, 128, 255], RED]);
    assert_eq!(film.ends, [100, 200, 300, 400, 500, 600]);
}

#[test]
fn apng_whose_first_picture_is_not_part_of_the_animation() {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, 4, 4);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_animated(2, 0).unwrap();
    encoder.set_sep_def_img(true).unwrap();
    let mut writer = encoder.write_header().unwrap();
    for colour in [BLUE, RED, GREEN] {
        writer.write_image_data(&solid(4, 4, colour)).unwrap();
    }
    writer.finish().unwrap();
    let film = decode(&out, Fit::Height(4));
    assert_eq!(film.frames.len(), 2);
    assert_eq!([at(&film, 0, 0, 0), at(&film, 1, 0, 0)], [RED, GREEN]);
}

#[test]
fn gif_frames_are_put_together() {
    let film = decode(&gif_file([16, 16], &gif_parts()), Fit::Height(16));
    assert_eq!(quarters(&film, 0), [RED; 4]);
    assert_eq!(quarters(&film, 1), [GREEN, RED, RED, RED]);
    assert_eq!(quarters(&film, 2), [GREEN, RED, RED, BLUE]);
    assert_eq!(quarters(&film, 3), [GREEN, BLUE, RED, RED]);
    assert_eq!(quarters(&film, 4), [GREEN, CLEAR, RED, RED]);
}

#[test]
fn gif_frames_that_stick_out() {
    let parts =
        [gif_part(0, 0, 8, 4, 1, gif::DisposalMethod::Keep), gif_part(6, 2, 8, 8, 2, gif::DisposalMethod::Keep)];
    let film = decode(&gif_file([4, 4], &parts), Fit::Height(4));
    // The first frame enlarges the picture, later ones are cut off.
    assert_eq!(film.size, [8, 4]);
    assert_eq!([at(&film, 1, 5, 3), at(&film, 1, 6, 3)], [RED, GREEN]);
}

#[test]
fn webp_frames_are_put_together() {
    let film = decode(&animated_webp([16, 16], &webp_parts()), Fit::Height(16));
    let half = [0, 0, 128, 128];
    assert_eq!(quarters(&film, 0), [RED; 4]);
    assert_eq!(quarters(&film, 1), [GREEN, RED, RED, RED]);
    assert_eq!(quarters(&film, 2), [GREEN, RED, RED, BLUE]);
    // Only the area of the frame before is cleared, whatever the size of this one.
    assert_eq!(quarters(&film, 3), [[0, 127, 128, 255], [127, 0, 128, 255], [127, 0, 128, 255], half]);
    assert_eq!(quarters(&film, 4)[0], half);
}

#[test]
fn lossy_webp() {
    let still = decode(&data("lossy.webp"), Fit::Height(16));
    assert_eq!((still.size, still.frames.len()), ([24, 16], 1));
    near(at(&still, 0, 12, 8), [0, 200, 0, 255], 6);

    let see_through = decode(&data("lossy-still-alpha.webp"), Fit::Height(32));
    near(at(&see_through, 0, 4, 4), RED, 8);
    assert_eq!(at(&see_through, 0, 24, 24), CLEAR);

    let moving = decode(&data("lossy-alpha.webp"), Fit::Height(32));
    assert_eq!(moving.ends, [50, 120]);
    near(at(&moving, 0, 4, 4), RED, 8);
    assert_eq!(at(&moving, 0, 24, 24), CLEAR);
    assert_eq!(at(&moving, 1, 4, 4), CLEAR);
    near(at(&moving, 1, 24, 24), [0, 0, 128, 128], 8);
}

#[test]
fn jpeg() {
    for name in ["two.jpg", "progressive.jpg"] {
        let film = decode(&data(name), Fit::Height(16));
        assert_eq!(film.size, [32, 16], "{name}");
        near(at(&film, 0, 4, 8), RED, 8);
        near(at(&film, 0, 28, 8), BLUE, 8);
    }
    near(at(&decode(&data("gray.jpg"), Fit::Height(8)), 0, 4, 4), [128, 128, 128, 255], 3);
    // No cyan, full magenta and yellow.
    near(at(&decode(&data("cmyk.jpg"), Fit::Height(8)), 0, 4, 4), RED, 12);
}

#[test]
fn a_turned_photo_is_shown_upright() {
    let film = decode(&data("turned.jpg"), Fit::Height(32));
    assert_eq!(film.size, [16, 32]);
    near(at(&film, 0, 8, 4), RED, 8);
    near(at(&film, 0, 8, 28), BLUE, 8);
    assert_eq!(size(&data("turned.jpg")), Some([16, 32]));
}

#[test]
fn what_is_not_decoded() {
    let avif = data("still.avif");
    assert_eq!(film(&avif, Fit::Height(32), Limits::default()), Err(FilmError::Unsupported(Kind::Avif)));
    assert_eq!(size(&avif), Some([32, 16]));
    for bytes in [&b""[..], b"<html>", b"BM\x3a\0\0\0"] {
        assert_eq!(film(bytes, Fit::Height(32), Limits::default()), Err(FilmError::Unknown));
        assert_eq!(size(bytes), None);
    }
    let header_only = &png_file(4, 4, &solid(4, 4, RED))[..40];
    assert_eq!(film(header_only, Fit::Height(4), Limits::default()), Err(FilmError::Broken));
}

#[test]
fn size_is_read_from_the_header() {
    for (name, bytes) in samples() {
        let header = size(&bytes).unwrap_or_else(|| panic!("{name}"));
        let height = header[1];
        assert_eq!(decode(&bytes, Fit::Height(height)).size, header, "{name}");
    }
}

#[test]
fn pictures_of_the_repository() {
    for path in ["web/brand/logo.jpg", "docs/images/obs-en.webp"] {
        let bytes = std::fs::read(format!("{}/../../{path}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let film = decode(&bytes, Fit::Cover([96, 64]));
        assert_eq!((film.size, film.frames.len()), ([96, 64], 1), "{path}");
    }
}

// ------------------------------------------------------------------------------------ scaling

#[test]
fn sizes_of_the_three_fits() {
    let wide = png_file(40, 20, &solid(40, 20, RED));
    let sizes = [
        (Fit::Height(10), [20, 10]),
        (Fit::Height(60), [120, 60]),
        (Fit::Inside([10, 10]), [10, 5]),
        (Fit::Inside([100, 100]), [100, 50]),
        (Fit::Cover([10, 10]), [10, 10]),
        (Fit::Cover([50, 80]), [50, 80]),
        (Fit::Height(0), [2, 1]),
    ];
    for (fit, wanted) in sizes {
        let film = decode(&wide, fit);
        assert_eq!(film.size, wanted, "{fit:?}");
        assert!(film.frames[0].as_chunks::<4>().0.iter().all(|&p| p == RED), "{fit:?}");
    }
}

#[test]
fn cover_cuts_both_sides_evenly() {
    // Four stripes, of which a square shows the middle two.
    let stripes: Vec<u8> = (0..32 * 16).flat_map(|i| [RED, GREEN, BLUE, RED][i % 32 / 8]).collect();
    let film = decode(&png_file(32, 16, &stripes), Fit::Cover([16, 16]));
    assert_eq!([at(&film, 0, 0, 8), at(&film, 0, 15, 8)], [GREEN, BLUE]);
}

#[test]
fn smaller_is_the_average() {
    let checks: Vec<u8> = (0..16 * 16).flat_map(|i| if (i + i / 16) % 2 == 0 { RED } else { BLUE }).collect();
    let film = decode(&png_file(16, 16, &checks), Fit::Height(4));
    near(at(&film, 0, 1, 2), [128, 0, 128, 255], 1);
    // A strip far taller than wide, made of three colours.
    let strip: Vec<u8> = (0..3000).flat_map(|i| [RED, GREEN, BLUE][i / 1000]).collect();
    let film = decode(&png_file(1, 3000, &strip), Fit::Height(3));
    assert_eq!((film.size, [at(&film, 0, 0, 0), at(&film, 0, 0, 1), at(&film, 0, 0, 2)]), ([1, 3], [RED, GREEN, BLUE]));
}

#[test]
fn larger_keeps_the_edges_sharp() {
    let film = decode(&png_file(8, 8, &halves(8, 8, [0, 0, 0, 255], [255; 4])), Fit::Height(32));
    let row: Vec<u8> = (0..32).map(|x| at(&film, 0, x, 16)[0]).collect();
    assert_eq!((row[0], row[12], row[19], row[31]), (0, 0, 255, 255), "{row:?}");
    assert!(row.windows(2).all(|w| w[0] <= w[1]), "{row:?}");
    // Sharper than a straight blend, which would need five pixels from a tenth to nine tenths.
    assert!(row.iter().filter(|&&v| v > 25 && v < 230).count() <= 4, "{row:?}");
}

#[test]
fn transparent_neighbours_leave_no_fringe() {
    // What the see-through pixels would be if they could be seen must not matter.
    for hidden in [[0, 0, 0, 0], [255, 255, 255, 0], [0, 255, 0, 0]] {
        let picture = png_file(15, 15, &halves(15, 15, RED, hidden));
        for height in [4, 7, 40] {
            let film = decode(&picture, Fit::Height(height));
            for p in film.frames[0].as_chunks::<4>().0 {
                assert!(p[0] == p[3] && p[1] == 0 && p[2] == 0, "{p:?} with {hidden:?} at {height}");
            }
        }
    }
}

// ------------------------------------------------------------------------------------- limits

/// `count` frames of 8 by 8, each with its own red, shown `delay_cs` hundredths of a second.
fn counting(count: u8, delay_cs: u16) -> Vec<u8> {
    let parts: Vec<_> = (0..count)
        .map(|i| {
            let mut part = part(0, 0, 8, 8, [i, 0, 0, 255]);
            part.delay_ms = delay_cs * 10;
            (part, png::DisposeOp::None, png::BlendOp::Source)
        })
        .collect();
    apng_file([8, 8], &parts)
}

#[test]
fn hardly_any_delay_counts_as_a_tenth_of_a_second() {
    for (delay_cs, length) in [(0, 200), (1, 200), (2, 40), (7, 140)] {
        let mut parts = gif_parts();
        parts.truncate(2);
        parts.iter_mut().for_each(|p| p.delay_cs = delay_cs);
        assert_eq!(decode(&gif_file([16, 16], &parts), Fit::Height(16)).ends[1], length, "{delay_cs}");
        assert_eq!(decode(&counting(2, delay_cs), Fit::Height(8)).ends[1], length, "{delay_cs}");
    }
}

#[test]
fn the_file_and_the_picture_have_limits() {
    let picture = png_file(100, 100, &solid(100, 100, RED));
    let refused = |limits| film(&picture, Fit::Height(10), limits).unwrap_err();
    assert_eq!(refused(Limits { bytes: picture.len() - 1, ..Limits::default() }), FilmError::TooLarge);
    assert_eq!(refused(Limits { pixels: 9999, ..Limits::default() }), FilmError::TooLarge);
    assert_eq!(refused(Limits { output: 399, ..Limits::default() }), FilmError::TooLarge);
    assert!(film(&picture, Fit::Height(10), Limits { output: 400, pixels: 10_000, ..Limits::default() }).is_ok());
    let huge = film(&picture, Fit::Cover([u32::MAX, u32::MAX]), Limits::default());
    assert_eq!(huge, Err(FilmError::TooLarge));
    let endless = film(&picture, Fit::Height(u32::MAX), Limits::default());
    assert_eq!(endless, Err(FilmError::TooLarge));
}

#[test]
fn every_format_checks_the_size_before_decoding() {
    for (name, bytes) in samples() {
        let limits = Limits { pixels: 16, ..Limits::default() };
        assert_eq!(film(&bytes, Fit::Height(4), limits), Err(FilmError::TooLarge), "{name}");
    }
}

#[test]
fn too_many_frames_are_cut_off() {
    for limits in [Limits { frames: 3, ..Limits::default() }, Limits { work: 3 * 64, ..Limits::default() }] {
        let film = film(&counting(10, 5), Fit::Height(8), limits).unwrap();
        assert_eq!(film.ends, [50, 100, 150]);
    }
}

#[test]
fn a_long_animation_loses_frames_evenly_and_keeps_its_length() {
    let bytes = counting(21, 5);
    for room in [100, 21, 11, 10, 6, 3, 2, 1] {
        let limits = Limits { output: room * 8 * 8 * 4, ..Limits::default() };
        let film = film(&bytes, Fit::Height(8), limits).unwrap();
        check(&film);
        assert!(film.frames.len() <= room && 2 * film.frames.len() >= room.min(21), "{room}: {}", film.frames.len());
        assert_eq!(film.ends.last(), Some(&1050), "{room}");
        let step = 21usize.div_ceil(room).next_power_of_two();
        let shown: Vec<usize> = (0..film.frames.len()).map(|i| usize::from(at(&film, i, 0, 0)[0])).collect();
        assert_eq!(shown, (0..21).step_by(step).collect::<Vec<_>>(), "{room}");
        // A kept frame stays until the next kept one is due.
        for (i, &end) in film.ends.iter().enumerate().take(film.ends.len() - 1) {
            assert_eq!(end as usize, (i + 1) * step * 50, "{room}");
        }
    }
}

// ------------------------------------------------------------------------------ damaged files

#[test]
fn a_cut_off_animation_keeps_its_frames() {
    let files =
        [apng_file([16, 16], &apng_parts()), gif_file([16, 16], &gif_parts()), animated_webp([16, 16], &webp_parts())];
    for bytes in files {
        let whole = decode(&bytes, Fit::Height(16));
        let cut = decode(&bytes[..bytes.len() * 2 / 3], Fit::Height(16));
        assert!(cut.frames.len() < whole.frames.len() && cut.frames.len() >= 2, "{}", cut.frames.len());
        assert_eq!(cut.frames, whole.frames[..cut.frames.len()]);
    }
}

#[test]
fn no_damage_makes_it_panic_or_run_on() {
    let limits = Limits { pixels: 1 << 16, frames: 20, work: 1 << 20, output: 1 << 18, ..Limits::default() };
    let try_it = |bytes: &[u8]| {
        for fit in [Fit::Height(7), Fit::Cover([40, 9])] {
            if let Ok(film) = film(bytes, fit, limits) {
                check(&film);
            }
        }
        let _ = size(bytes);
    };
    // Numbers that look like chance but are the same every time.
    let mut seed = 0x2545_f491_u32;
    let mut next = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % below
    };
    for (_, bytes) in samples() {
        for length in 0..bytes.len() {
            try_it(&bytes[..length]);
        }
        for _ in 0..400 {
            let mut damaged = bytes.clone();
            for _ in 0..1 + next(4) {
                let at = next(damaged.len());
                damaged[at] = match next(3) {
                    0 => 0,
                    1 => 0xff,
                    _ => damaged[at] ^ (1 << next(8)),
                };
            }
            try_it(&damaged);
        }
    }
}
