//! Pictures turned into pixels: emotes, badges, avatars and the pictures a streamer uploads.
//!
//! [`film`] takes the bytes of a file and gives back premultiplied RGBA at the size the picture is
//! shown at: one buffer for a still picture, one per frame for an animation, each frame already
//! put together the way its format says. PNG (APNG too), JPEG, GIF and WebP (animated too) are
//! read; AVIF is recognised and refused.
//!
//! The bytes come from strangers. [`Limits`] bound the memory and the time spent on them, and no
//! input makes [`film`] panic. An animation that breaks off keeps the frames before the break.

use std::error::Error;
use std::fmt;
use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};

use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

use crate::kind::{Kind, sniff};

/// The size a picture is wanted at. Pictures are made larger as well as smaller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// This high, as wide as the proportions say.
    Height(u32),
    /// As large as fits into this box, proportions kept.
    Inside([u32; 2]),
    /// Exactly this box, filled; what sticks out is cut off evenly on both sides.
    Cover([u32; 2]),
}

/// What a file may cost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Length of the file.
    pub bytes: usize,
    /// Pixels of the picture as it is in the file.
    pub pixels: u64,
    /// Frames read from an animation; the rest is cut off.
    pub frames: usize,
    /// Pixels of all frames read, added up: bounds the time. The rest is cut off.
    pub work: u64,
    /// Bytes of all frames of the result. A longer animation loses frames evenly (and so frames
    /// per second, not length); a picture of which not even one frame fits is refused.
    pub output: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { bytes: 16 << 20, pixels: 1 << 24, frames: 1000, work: 1 << 28, output: 32 << 20 }
    }
}

/// A decoded picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Film {
    /// Width and height of every frame.
    pub size: [u32; 2],
    /// Premultiplied RGBA8, rows from the top without gaps.
    pub frames: Vec<Vec<u8>>,
    /// Milliseconds from the start at which each frame ends; the last one is the length of the
    /// loop and never 0. A still picture has one frame.
    pub ends: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilmError {
    /// Not a picture of a known format.
    Unknown,
    /// A picture of a format that is not decoded.
    Unsupported(Kind),
    /// Over one of the [`Limits`].
    TooLarge,
    /// Damaged, cut off or otherwise impossible to decode.
    Broken,
}

impl fmt::Display for FilmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FilmError::Unknown => f.write_str("not a picture"),
            FilmError::Unsupported(kind) => {
                write!(f, "{} pictures cannot be shown, use PNG, JPEG, GIF or WebP", kind.ext().to_uppercase())
            }
            FilmError::TooLarge => f.write_str("the picture is too large"),
            FilmError::Broken => f.write_str("the picture is damaged"),
        }
    }
}

impl Error for FilmError {}

/// Every error of a decoder means the same to the caller.
fn broken<E>(_: E) -> FilmError {
    FilmError::Broken
}

/// Width and height of a picture, read from its header; turned as [`film`] turns it.
pub fn size(bytes: &[u8]) -> Option<[u32; 2]> {
    let read = || match sniff(bytes)? {
        Kind::Jpeg => jpeg_header(bytes).ok().map(|header| header.upright_size()),
        _ => {
            let found = imagesize::blob_size(bytes).ok()?;
            Some([u32::try_from(found.width).ok()?, u32::try_from(found.height).ok()?])
        }
    };
    catch_unwind(read).ok()?.filter(|size| size[0] > 0 && size[1] > 0)
}

/// Decodes a picture to the wanted size.
pub fn film(bytes: &[u8], fit: Fit, limits: Limits) -> Result<Film, FilmError> {
    if bytes.len() > limits.bytes {
        return Err(FilmError::TooLarge);
    }
    let kind = sniff(bytes).ok_or(FilmError::Unknown)?;
    let mut reel = Reel::new(fit, limits);
    // A decoder that panics on strange input has found a damaged file like any other.
    let played = catch_unwind(AssertUnwindSafe(|| match kind {
        Kind::Png => png(bytes, &mut reel),
        Kind::Jpeg => jpeg(bytes, &mut reel),
        Kind::Gif => gif(bytes, &mut reel),
        Kind::Webp => webp(bytes, &mut reel),
        Kind::Avif => Err(FilmError::Unsupported(kind)),
    }))
    .unwrap_or(Err(FilmError::Broken));
    // Whatever was decoded before something went wrong is shown.
    reel.finish().ok_or_else(|| played.err().unwrap_or(FilmError::Broken))
}

// ------------------------------------------------------------------------ collecting the frames

/// Takes the frames of the source one by one, scales those it keeps and counts the time.
struct Reel {
    fit: Fit,
    limits: Limits,
    scaler: Option<Scaler>,
    frames: Vec<Vec<u8>>,
    ends: Vec<u32>,
    time: u32,
    /// Every how many source frames one is kept.
    step: usize,
    /// Source frames added, and the pixels they took to decode.
    seen: usize,
    work: u64,
}

impl Reel {
    fn new(fit: Fit, limits: Limits) -> Reel {
        Reel { fit, limits, scaler: None, frames: Vec::new(), ends: Vec::new(), time: 0, step: 1, seen: 0, work: 0 }
    }

    /// To be called with the size of the source before anything of that size is allocated.
    fn open(&mut self, source: [u32; 2]) -> Result<(), FilmError> {
        if source[0] == 0 || source[1] == 0 {
            return Err(FilmError::Broken);
        }
        if area(source) > self.limits.pixels {
            return Err(FilmError::TooLarge);
        }
        let (size, window) = plan(self.fit, source);
        if frame_bytes(size).is_none_or(|bytes| bytes > self.limits.output) {
            return Err(FilmError::TooLarge);
        }
        self.scaler = Some(Scaler::new(source, size, window));
        Ok(())
    }

    /// Whether another frame, costing `pixels` to decode, is still within the limits.
    fn more(&mut self, pixels: u64) -> bool {
        self.work = self.work.saturating_add(pixels);
        self.seen == 0 || (self.seen < self.limits.frames && self.work <= self.limits.work)
    }

    /// The next frame of the source, premultiplied and of the size given to [`Reel::open`].
    fn add(&mut self, picture: &[u8], delay_ms: u32) {
        let Some(size) = self.scaler.as_ref().map(|s| s.size) else { return };
        // Browsers show what asks to be shown for hardly any time a tenth of a second.
        let delay = if delay_ms < 20 { 100 } else { delay_ms };
        self.time = self.time.saturating_add(delay);
        let room = frame_bytes(size.map(|v| v as u32)).map_or(1, |bytes| (self.limits.output / bytes).max(1));
        while self.seen.is_multiple_of(self.step) && self.frames.len() >= room {
            self.thin();
        }
        if self.seen.is_multiple_of(self.step) {
            if let Some(scaler) = &self.scaler {
                self.frames.push(scaler.scale(picture));
                self.ends.push(self.time);
            }
        } else if let Some(end) = self.ends.last_mut() {
            *end = self.time;
        }
        self.seen += 1;
    }

    /// Drops every second frame; the one before it stays on screen for its time.
    fn thin(&mut self) {
        let last = self.ends.len().saturating_sub(1);
        self.ends = (0..self.ends.len()).step_by(2).map(|i| self.ends[(i + 1).min(last)]).collect();
        let mut index = 0;
        self.frames.retain(|_| {
            index += 1;
            index % 2 == 1
        });
        self.step *= 2;
    }

    fn finish(self) -> Option<Film> {
        let size = self.scaler?.size.map(|v| v as u32);
        (!self.frames.is_empty()).then_some(Film { size, frames: self.frames, ends: self.ends })
    }
}

fn area(size: [u32; 2]) -> u64 {
    u64::from(size[0]) * u64::from(size[1])
}

fn frame_bytes(size: [u32; 2]) -> Option<usize> {
    usize::try_from(area(size).checked_mul(4)?).ok()
}

// --------------------------------------------------------------------------------- the formats

fn png(bytes: &[u8], reel: &mut Reel) -> Result<(), FilmError> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(
        png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().map_err(broken)?;
    let size = [reader.info().width, reader.info().height];
    reel.open(size)?;
    let gray = reader.output_color_type().0 == png::ColorType::GrayscaleAlpha;
    let mut buffer = vec![0; reader.output_buffer_size().ok_or(FilmError::TooLarge)?];
    let Some(animation) = reader.info().animation_control else {
        reader.next_frame(&mut buffer).map_err(broken)?;
        let mut picture = if gray { gray_to_rgba(&buffer) } else { buffer };
        premultiply(&mut picture);
        reel.add(&picture, 0);
        return Ok(());
    };
    // Without a frame control before it, the default picture is not part of the animation.
    let first = reader.info().frame_control;
    let interlaced = reader.info().interlaced;
    let mut canvas = Canvas::new(size);
    for index in 0..animation.num_frames {
        let control = match first {
            Some(control) if index == 0 => control,
            _ => *reader.next_frame_info().map_err(broken)?,
        };
        if !reel.more(area(size)) {
            break;
        }
        reader.next_frame(&mut buffer).map_err(broken)?;
        let converted;
        let rgba = if gray {
            converted = gray_to_rgba(&buffer);
            &converted
        } else {
            &buffer
        };
        let patch = Patch {
            at: [control.x_offset, control.y_offset],
            size: [control.width, control.height],
            // Interlaced frames come out in rows as wide as the whole picture.
            stride: if interlaced { size[0] } else { control.width },
            rgba,
            over: control.blend_op == png::BlendOp::Over,
            after: match control.dispose_op {
                png::DisposeOp::None => After::Keep,
                png::DisposeOp::Background => After::Clear,
                png::DisposeOp::Previous => After::Restore,
            },
        };
        canvas.draw(&patch);
        let per_second = u32::from(if control.delay_den == 0 { 100 } else { control.delay_den });
        reel.add(&canvas.pixels, (u32::from(control.delay_num) * 1000 + per_second / 2) / per_second);
    }
    Ok(())
}

fn gray_to_rgba(gray: &[u8]) -> Vec<u8> {
    gray.as_chunks::<2>().0.iter().flat_map(|&[v, a]| [v, v, v, a]).collect()
}

fn gif(bytes: &[u8], reel: &mut Reel) -> Result<(), FilmError> {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = options.read_info(Cursor::new(bytes)).map_err(broken)?;
    let screen = [u32::from(decoder.width()), u32::from(decoder.height())];
    let mut canvas: Option<Canvas> = None;
    let mut buffer = Vec::new();
    while let Some(frame) = decoder.next_frame_info().map_err(broken)? {
        let at = [u32::from(frame.left), u32::from(frame.top)];
        let size = [u32::from(frame.width), u32::from(frame.height)];
        let delay = u32::from(frame.delay) * 10;
        let after = match frame.dispose {
            gif::DisposalMethod::Background => After::Clear,
            gif::DisposalMethod::Previous => After::Restore,
            gif::DisposalMethod::Any | gif::DisposalMethod::Keep => After::Keep,
        };
        let canvas = match &mut canvas {
            Some(canvas) => canvas,
            None => {
                // As browsers do: a first frame that sticks out makes the picture larger.
                let whole = [screen[0].max(at[0] + size[0]), screen[1].max(at[1] + size[1])];
                reel.open(whole)?;
                canvas.insert(Canvas::new(whole))
            }
        };
        if area(size) > reel.limits.pixels {
            return Err(FilmError::TooLarge);
        }
        if !reel.more(area(canvas.size).max(area(size))) {
            break;
        }
        buffer.resize(frame_bytes(size).ok_or(FilmError::TooLarge)?, 0);
        decoder.read_into_buffer(&mut buffer).map_err(broken)?;
        // Transparent pixels of a GIF let the picture under them through.
        canvas.draw(&Patch { at, size, stride: size[0], rgba: &buffer, over: true, after });
        reel.add(&canvas.pixels, delay);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------- JPEG

struct JpegHeader<'a> {
    decoder: JpegDecoder<ZCursor<&'a [u8]>>,
    size: [u32; 2],
    /// How the camera was held, as EXIF counts it: 1 is upright.
    orientation: u16,
}

impl JpegHeader<'_> {
    fn upright_size(&self) -> [u32; 2] {
        let [w, h] = self.size;
        if self.orientation >= 5 { [h, w] } else { [w, h] }
    }
}

fn jpeg_header(bytes: &[u8]) -> Result<JpegHeader<'_>, FilmError> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().map_err(broken)?;
    let info = decoder.info().ok_or(FilmError::Broken)?;
    let orientation = decoder.exif().and_then(|exif| orientation(exif)).unwrap_or(1);
    Ok(JpegHeader { decoder, size: [u32::from(info.width), u32::from(info.height)], orientation })
}

fn jpeg(bytes: &[u8], reel: &mut Reel) -> Result<(), FilmError> {
    let mut header = jpeg_header(bytes)?;
    reel.open(header.upright_size())?;
    let pixels = header.decoder.decode().map_err(broken)?;
    if Some(pixels.len()) != frame_bytes(header.size) {
        return Err(FilmError::Broken);
    }
    // JPEG has no transparency: the pixels are premultiplied as they are.
    reel.add(&upright(pixels, header.size, header.orientation), 0);
    Ok(())
}

/// The orientation tag of the first directory of EXIF data.
fn orientation(exif: &[u8]) -> Option<u16> {
    let big = match exif.get(..2)? {
        b"MM" => true,
        b"II" => false,
        _ => return None,
    };
    let short = |at: usize| {
        let b = *exif.get(at..)?.first_chunk::<2>()?;
        Some(if big { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) })
    };
    let long = |at: usize| {
        let b = *exif.get(at..)?.first_chunk::<4>()?;
        Some(if big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) })
    };
    let directory = usize::try_from(long(4)?).ok()?;
    let entries = usize::from(short(directory)?);
    let found = (0..entries).map(|i| directory.saturating_add(2 + i * 12)).find(|&at| short(at) == Some(0x0112))?;
    short(found.saturating_add(8)).filter(|value| (1..=8).contains(value))
}

/// Turns and mirrors a picture the way its orientation asks for.
fn upright(pixels: Vec<u8>, size: [u32; 2], orientation: u16) -> Vec<u8> {
    if orientation <= 1 {
        return pixels;
    }
    let [w, h] = size.map(|v| v as usize);
    let [out_w, out_h] = if orientation >= 5 { [h, w] } else { [w, h] };
    let mut out = Vec::with_capacity(pixels.len());
    for y in 0..out_h {
        for x in 0..out_w {
            let (from_x, from_y) = match orientation {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                _ => (w - 1 - y, x),
            };
            out.extend_from_slice(&pixels[(from_y * w + from_x) * 4..][..4]);
        }
    }
    out
}

// ---------------------------------------------------------------------------------------- WebP

/// The animation of a WebP file is put together here, from frames that are decoded as pictures of
/// their own: the decoder's own animation support keeps the file's background colour where
/// browsers clear to transparent, and fails as a whole on a file that is cut off.
fn webp(bytes: &[u8], reel: &mut Reel) -> Result<(), FilmError> {
    let riff = bytes.get(12..).ok_or(FilmError::Broken)?;
    let header = chunks(riff).next().ok_or(FilmError::Broken)?;
    match header {
        (b"VP8X", data) if data.first().is_some_and(|flags| flags & 0x02 != 0) => webp_animation(data, riff, reel),
        _ => {
            // The sizes in the bit stream are what the decoder allocates by.
            let stream = chunks(riff).find_map(|(name, data)| bitstream_size(name, data));
            let stream = stream.ok_or(FilmError::Broken)?;
            if area(stream) > reel.limits.pixels {
                return Err(FilmError::TooLarge);
            }
            let (size, mut picture) = webp_still(bytes, reel)?;
            premultiply(&mut picture);
            reel.open(size)?;
            reel.add(&picture, 0);
            Ok(())
        }
    }
}

fn webp_animation(header: &[u8], riff: &[u8], reel: &mut Reel) -> Result<(), FilmError> {
    let size = [u24(header, 4)? + 1, u24(header, 7)? + 1];
    reel.open(size)?;
    let mut canvas = Canvas::new(size);
    for (_, data) in chunks(riff).filter(|(name, _)| *name == b"ANMF") {
        let at = [u24(data, 0)? * 2, u24(data, 3)? * 2];
        let part = [u24(data, 6)? + 1, u24(data, 9)? + 1];
        let delay = u24(data, 12)?;
        let flags = *data.get(15).ok_or(FilmError::Broken)?;
        if area(part) > reel.limits.pixels {
            return Err(FilmError::TooLarge);
        }
        if !reel.more(area(size).max(area(part))) {
            break;
        }
        let file = webp_frame(data.get(16..).ok_or(FilmError::Broken)?, part)?;
        let (_, rgba) = webp_still(&file, reel)?;
        canvas.draw(&Patch {
            at,
            size: part,
            stride: part[0],
            rgba: &rgba,
            over: flags & 0x02 == 0,
            after: if flags & 0x01 != 0 { After::Clear } else { After::Keep },
        });
        reel.add(&canvas.pixels, delay);
    }
    Ok(())
}

/// Wraps the chunks of one animation frame into a file of its own.
fn webp_frame(chunk_list: &[u8], size: [u32; 2]) -> Result<Vec<u8>, FilmError> {
    let mut alpha = None;
    let mut stream = None;
    for (name, data) in chunks(chunk_list) {
        match name {
            b"ALPH" => alpha = Some(data),
            b"VP8 " | b"VP8L" => {
                stream = Some((name, data));
                break;
            }
            _ => {}
        }
    }
    let (name, data) = stream.ok_or(FilmError::Broken)?;
    if bitstream_size(name, data) != Some(size) {
        return Err(FilmError::Broken);
    }
    let mut body = b"WEBP".to_vec();
    // Transparency has to be announced in an extended header, or the decoder leaves it out.
    if alpha.is_some() || name == b"VP8L" {
        let mut extended = vec![0x10, 0, 0, 0];
        extended.extend_from_slice(&(size[0] - 1).to_le_bytes()[..3]);
        extended.extend_from_slice(&(size[1] - 1).to_le_bytes()[..3]);
        push_chunk(&mut body, b"VP8X", &extended);
    }
    if let Some(alpha) = alpha.filter(|_| name == b"VP8 ") {
        push_chunk(&mut body, b"ALPH", alpha);
    }
    push_chunk(&mut body, name, data);
    let mut file = Vec::with_capacity(body.len() + 8);
    push_chunk(&mut file, b"RIFF", &body);
    Ok(file)
}

/// Decodes a WebP file of one picture to straight RGBA.
fn webp_still(file: &[u8], reel: &Reel) -> Result<([u32; 2], Vec<u8>), FilmError> {
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(file)).map_err(broken)?;
    let (width, height) = decoder.dimensions();
    if area([width, height]) > reel.limits.pixels {
        return Err(FilmError::TooLarge);
    }
    decoder.set_memory_limit(usize::try_from(reel.limits.pixels.saturating_mul(8)).unwrap_or(usize::MAX));
    let mut pixels = vec![0; decoder.output_buffer_size().ok_or(FilmError::TooLarge)?];
    decoder.read_image(&mut pixels).map_err(broken)?;
    if !decoder.has_alpha() {
        pixels = pixels.as_chunks::<3>().0.iter().flat_map(|&[r, g, b]| [r, g, b, 255]).collect();
    }
    Ok(([width, height], pixels))
}

/// The chunks of a RIFF file or of a part of it; one that is cut off ends the walk.
fn chunks(mut data: &[u8]) -> impl Iterator<Item = (&[u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        let name = data.first_chunk::<4>()?;
        let length = usize::try_from(u32::from_le_bytes(*data.get(4..)?.first_chunk::<4>()?)).ok()?;
        let body = data.get(8..)?.get(..length)?;
        data = data.get(8 + length + (length & 1)..).unwrap_or_default();
        Some((name, body))
    })
}

fn push_chunk(out: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(name);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
}

/// Width and height as a `VP8 ` or `VP8L` chunk states them.
fn bitstream_size(name: &[u8; 4], data: &[u8]) -> Option<[u32; 2]> {
    match name {
        b"VP8 " => {
            let b = data.get(3..10).filter(|b| b.starts_with(&[0x9d, 0x01, 0x2a]))?;
            Some([3, 5].map(|i| u32::from(u16::from_le_bytes([b[i], b[i + 1]]) & 0x3fff)))
        }
        b"VP8L" => {
            let b = data.get(..5).filter(|b| b[0] == 0x2f)?;
            let bits = u32::from_le_bytes([b[1], b[2], b[3], b[4]]);
            Some([(bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1])
        }
        _ => None,
    }
}

/// Three bytes, the smallest first.
fn u24(data: &[u8], at: usize) -> Result<u32, FilmError> {
    let b = data.get(at..).and_then(|d| d.first_chunk::<3>()).ok_or(FilmError::Broken)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], 0]))
}

// ------------------------------------------------------------------- putting frames together

/// What happens to the area of a frame before the next one is drawn.
#[derive(Clone, Copy)]
enum After {
    Keep,
    Clear,
    Restore,
}

/// One frame of an animation, as the file has it.
struct Patch<'a> {
    at: [u32; 2],
    size: [u32; 2],
    /// Pixels from one row of `rgba` to the next.
    stride: u32,
    /// Straight (not premultiplied) RGBA.
    rgba: &'a [u8],
    /// Blended with what is there instead of replacing it.
    over: bool,
    after: After,
}

/// The picture an animation is painted on, premultiplied.
struct Canvas {
    size: [u32; 2],
    pixels: Vec<u8>,
    /// The area of the last frame, what is to happen to it, and what it covered.
    last: Option<(Area, After, Vec<u8>)>,
}

/// A rectangle inside the canvas, in bytes: its first row, the width of one, the distance between
/// rows, and their number.
#[derive(Clone, Copy)]
struct Area {
    first: usize,
    width: usize,
    stride: usize,
    height: usize,
}

impl Area {
    fn rows(self) -> impl Iterator<Item = std::ops::Range<usize>> {
        (0..self.height).map(move |y| {
            let start = self.first + y * self.stride;
            start..start + self.width
        })
    }
}

impl Canvas {
    /// The size has passed [`Reel::open`].
    fn new(size: [u32; 2]) -> Canvas {
        Canvas { size, pixels: vec![0; size[0] as usize * size[1] as usize * 4], last: None }
    }

    fn draw(&mut self, patch: &Patch) {
        self.dispose();
        // Whatever sticks out of the canvas is cut off.
        let x = patch.at[0].min(self.size[0]);
        let y = patch.at[1].min(self.size[1]);
        let width = patch.size[0].min(self.size[0] - x) as usize * 4;
        let height = patch.size[1].min(self.size[1] - y) as usize;
        let stride = self.size[0] as usize * 4;
        let area = Area { first: y as usize * stride + x as usize * 4, width, stride, height };
        let saved = match patch.after {
            After::Restore => area.rows().flat_map(|row| &self.pixels[row]).copied().collect(),
            After::Keep | After::Clear => Vec::new(),
        };
        for (line, row) in area.rows().enumerate() {
            let from = line * patch.stride as usize * 4;
            let Some(source) = patch.rgba.get(from..from + width) else { break };
            let target = self.pixels[row].as_chunks_mut::<4>().0;
            for (target, &source) in target.iter_mut().zip(source.as_chunks::<4>().0) {
                let source = premultiplied(source);
                *target = if patch.over { over(source, *target) } else { source };
            }
        }
        self.last = Some((area, patch.after, saved));
    }

    fn dispose(&mut self) {
        match self.last.take() {
            Some((area, After::Clear, _)) => area.rows().for_each(|row| self.pixels[row].fill(0)),
            Some((area, After::Restore, saved)) => {
                for (row, old) in area.rows().zip(saved.chunks_exact(area.width.max(1))) {
                    self.pixels[row].copy_from_slice(old);
                }
            }
            Some((_, After::Keep, _)) | None => {}
        }
    }
}

/// `value * alpha / 255`, rounded.
fn scaled_by(value: u8, alpha: u8) -> u8 {
    ((u16::from(value) * u16::from(alpha) + 127) / 255) as u8
}

fn premultiplied([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    [scaled_by(r, a), scaled_by(g, a), scaled_by(b, a), a]
}

fn premultiply(rgba: &mut [u8]) {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        *pixel = premultiplied(*pixel);
    }
}

/// One premultiplied pixel on top of another.
fn over(top: [u8; 4], under: [u8; 4]) -> [u8; 4] {
    let through = 255 - top[3];
    std::array::from_fn(|i| top[i].saturating_add(scaled_by(under[i], through)))
}

// ------------------------------------------------------------------------------------- scaling

/// The size of the result and the part of the source it shows (left, top, width, height).
fn plan(fit: Fit, source: [u32; 2]) -> ([u32; 2], [f64; 4]) {
    let [w, h] = source.map(f64::from);
    let whole = [0.0, 0.0, w, h];
    let round = |v: f64| (v.round() as u32).max(1);
    match fit {
        Fit::Height(height) => ([round(w * f64::from(height.max(1)) / h), height.max(1)], whole),
        Fit::Inside(room) => {
            let room = room.map(|v| v.max(1));
            let scale = (f64::from(room[0]) / w).min(f64::from(room[1]) / h);
            ([round(w * scale).min(room[0]), round(h * scale).min(room[1])], whole)
        }
        Fit::Cover(filled) => {
            let filled = filled.map(|v| v.max(1));
            let scale = (f64::from(filled[0]) / w).max(f64::from(filled[1]) / h);
            let (shown_w, shown_h) = (f64::from(filled[0]) / scale, f64::from(filled[1]) / scale);
            (filled, [(w - shown_w) / 2.0, (h - shown_h) / 2.0, shown_w, shown_h])
        }
    }
}

/// The source pixels one pixel of the result is made of, in one direction.
struct Taps {
    first: usize,
    weights: Vec<f32>,
}

/// Smaller: the average of the area a pixel covers.
fn average(length: usize, from: f64, step: f64) -> Taps {
    let to = from + step;
    let first = (from.floor().max(0.0) as usize).min(length - 1);
    let end = (to.ceil() as usize).clamp(first + 1, length);
    let covered = |i: usize| (to.min(i as f64 + 1.0) - from.max(i as f64)).max(0.0) as f32;
    let mut weights: Vec<f32> = (first..end).map(covered).collect();
    let sum: f32 = weights.iter().sum();
    weights.iter_mut().for_each(|w| *w /= sum);
    Taps { first, weights }
}

/// Larger: a Catmull-Rom curve through the four nearest pixels, the edge ones repeated.
fn cubic(length: usize, at: f64) -> Taps {
    let base = at.floor();
    let t = (at - base) as f32;
    let (t2, t3) = (t * t, t * t * t);
    let curve = [
        (-t3 + 2.0 * t2 - t) / 2.0,
        (3.0 * t3 - 5.0 * t2 + 2.0) / 2.0,
        (-3.0 * t3 + 4.0 * t2 + t) / 2.0,
        (t3 - t2) / 2.0,
    ];
    let inside = |i: i64| (base as i64 + i - 1).clamp(0, length as i64 - 1) as usize;
    let first = inside(0);
    let mut weights = vec![0.0; inside(3) - first + 1];
    for (i, weight) in curve.into_iter().enumerate() {
        weights[inside(i as i64) - first] += weight;
    }
    Taps { first, weights }
}

/// The taps of `out` pixels showing `span` source pixels starting at `from`.
fn taps(length: usize, from: f64, span: f64, out: usize) -> Vec<Taps> {
    let step = span / out as f64;
    (0..out)
        .map(|i| {
            if step > 1.0 {
                average(length, from + i as f64 * step, step)
            } else {
                cubic(length, from + (i as f64 + 0.5) * step - 0.5)
            }
        })
        .collect()
}

/// Brings premultiplied pictures of one size to another.
struct Scaler {
    source: [usize; 2],
    size: [usize; 2],
    across: Vec<Taps>,
    down: Vec<Taps>,
    /// Nothing changes.
    copy: bool,
}

impl Scaler {
    fn new(source: [u32; 2], size: [u32; 2], window: [f64; 4]) -> Scaler {
        let copy = source == size && window == [0.0, 0.0, f64::from(source[0]), f64::from(source[1])];
        let [source, size] = [source, size].map(|s| s.map(|v| v as usize));
        let [left, top, width, height] = window;
        let axis = |i: usize, from: f64, span: f64| {
            if copy { Vec::new() } else { taps(source[i], from, span, size[i]) }
        };
        Scaler { source, size, across: axis(0, left, width), down: axis(1, top, height), copy }
    }

    fn scale(&self, picture: &[u8]) -> Vec<u8> {
        if self.copy {
            return picture.to_vec();
        }
        let width = self.size[0] * 4;
        // The last source rows, already scaled sideways. Neighbouring lines share them: four when
        // enlarging, the one on the border between two lines when shrinking.
        let mut rows: [(usize, Vec<f32>); 4] = std::array::from_fn(|_| (usize::MAX, vec![0.0; width]));
        let mut sum = vec![0.0f32; width];
        let mut out = vec![0; width * self.size[1]];
        for (taps, line) in self.down.iter().zip(out.chunks_exact_mut(width)) {
            sum.fill(0.0);
            for (i, &weight) in taps.weights.iter().enumerate() {
                let y = taps.first + i;
                let (held, row) = &mut rows[y % 4];
                if *held != y {
                    let stride = self.source[0] * 4;
                    self.sideways(&picture[y * stride..][..stride], row);
                    *held = y;
                }
                for (sum, value) in sum.iter_mut().zip(row.iter()) {
                    *sum += weight * value;
                }
            }
            for (pixel, sum) in line.as_chunks_mut::<4>().0.iter_mut().zip(sum.as_chunks::<4>().0) {
                // The curve overshoots; a colour stronger than its alpha would glow at edges.
                let alpha = (sum[3].clamp(0.0, 255.0) + 0.5) as u8;
                let colour = |v: f32| (v.clamp(0.0, f32::from(alpha)) + 0.5) as u8;
                *pixel = [colour(sum[0]), colour(sum[1]), colour(sum[2]), alpha];
            }
        }
        out
    }

    fn sideways(&self, source: &[u8], out: &mut [f32]) {
        let source = source.as_chunks::<4>().0;
        for (taps, out) in self.across.iter().zip(out.as_chunks_mut::<4>().0) {
            let mut sum = [0.0; 4];
            for (pixel, &weight) in source[taps.first..].iter().zip(&taps.weights) {
                for (sum, &value) in sum.iter_mut().zip(pixel) {
                    *sum += weight * f32::from(value);
                }
            }
            *out = sum;
        }
    }
}
