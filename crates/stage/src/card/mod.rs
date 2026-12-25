//! One message as a picture: letters, badges, emotes and boxes, each of them a quad with a place
//! in the card.
//!
//! Laying a message out takes a while (finding fonts, breaking lines, drawing letters nobody has
//! needed so far), so it is done once. The result, [`Built`], is only moved about afterwards. It
//! knows which quads belong to which letter and which letters to which word, so that each of them
//! can move on its own.

mod boxes;
mod make;
mod show;
mod write;

use streamchat_draw::{Quad, Tex};

use crate::chat::Now;
use crate::colors::Rgba;
use crate::pictures::PictureId;

pub use boxes::corners;
pub use make::{Counter, Order, Tools, build, build_layer, is_light, lights, turn_box, turn_place};
pub use show::{AT_ONCE, Moment};

/// What a click on it is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Frame,
    /// The box around the line with the name.
    Head,
    Bubble,
    Name,
    /// Whom the message answers.
    Reply,
    Text,
    Time,
    Title,
    /// How much of something it was.
    Value,
    /// The drawing of what happened.
    Sign,
    Icon,
    Badge,
    Avatar,
    Emote,
    Count,
    /// Something of the streamer's own on the message…
    Decor,
    /// …and next to the chat.
    Layer,
    /// The shadow of a box, or the light around it.
    Shade,
    /// Everything somebody shows, for [`crate::Stage::find`].
    All,
}

/// What a sprite shows besides colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Skin {
    None,
    Mask(Tex),
    Image(Tex),
    /// Texture and place depend on the moment. [`Quad::uv`] says which part of the picture, from
    /// 0 to 1.
    Film(PictureId),
    /// Nothing by itself: what is behind it is out of focus, with this sigma.
    Glass(f32),
}

#[derive(Clone, Copy, Debug)]
pub struct Sprite {
    pub quad: Quad,
    pub skin: Skin,
    /// Shown only for as long as this picture has not come.
    pub instead: Option<PictureId>,
    pub part: Part,
    /// Which of [`Built::letters`] it moves with, or [`ALONE`].
    pub letter: u32,
    /// Full turns of its gradient a second.
    pub run: f32,
}

/// Moves only with the whole card.
pub const ALONE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Group {
    #[default]
    Rest,
    Name,
    Text,
}

/// A letter or a word: something that can move on its own.
#[derive(Clone, Copy, Debug, Default)]
pub struct Unit {
    /// Its middle.
    pub pivot: [f32; 2],
    pub size: [f32; 2],
    /// The height of its letters.
    pub em: f32,
    pub group: Group,
    /// Counted through the whole card, and through its group.
    pub number: u32,
    pub in_group: u32,
    /// Letters: which of [`Built::words`].
    pub word: u32,
    pub line: u32,
}

/// How many letters or words there are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Count {
    pub all: u32,
    pub name: u32,
    pub text: u32,
    rest: u32,
}

impl Count {
    fn next(&mut self, group: Group) -> [u32; 2] {
        let of_group = match group {
            Group::Rest => &mut self.rest,
            Group::Name => &mut self.name,
            Group::Text => &mut self.text,
        };
        let numbers = [self.all, *of_group];
        self.all += 1;
        *of_group += 1;
        numbers
    }
}

/// A line that gets shorter as time runs out.
#[derive(Clone, Copy, Debug)]
pub struct Bar {
    /// Left, top, right, bottom at its longest.
    pub rect: [f32; 4],
    pub color: Rgba,
}

/// A message ready to be shown. Its upper left corner is at 0, 0.
#[derive(Clone, Debug, Default)]
pub struct Built {
    pub size: [f32; 2],
    /// In the order they are painted.
    pub sprites: Vec<Sprite>,
    pub letters: Vec<Unit>,
    pub words: Vec<Unit>,
    pub letter_count: Count,
    pub word_count: Count,
    /// What it covers with shadows and everything: left, top, right, bottom.
    pub reach: [f32; 4],
    /// How it stands, in degrees.
    pub turn: f32,
    pub em: f32,
    pub pictures: Vec<PictureId>,
    /// Pictures that were not there: the card has to be made again when they come.
    pub open: Vec<PictureId>,
    pub epoch: u32,
    /// Whether a gradient runs.
    pub runs: bool,
    /// It is laid out the other way round, and moves the other way round.
    pub mirror: bool,
    /// The number of a combo: this letter.
    pub counter: Option<u32>,
    /// It has nothing but emotes, and these the size they have then.
    pub alone: bool,
    pub bar: Option<Bar>,
}

/// Why there is no card yet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NotYet;

/// How long a new message waits for the sizes of its pictures, in milliseconds: afterwards they
/// would push the text around.
pub const PATIENCE: Now = 400.0;

#[cfg(test)]
pub(crate) mod tests;
