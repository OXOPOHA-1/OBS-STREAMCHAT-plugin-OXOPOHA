//! Arranging messages: which place each of them has, and how it gets from one to the next.

mod fall;
mod fly;
mod stack;

use streamchat_draw::chance;

use crate::design::{Align, Flow, FlowKind, Side, Stand};
use crate::motion::{Pull, Spring};

pub(crate) use fall::World;
pub use stack::place;

/// One message as the arrangement sees it: a box that has to be somewhere.
#[derive(Clone, Debug, Default)]
pub struct Body {
    /// The same for as long as the message is there.
    pub key: u64,
    pub size: [f32; 2],
    /// A number of its own: decides sides and chances.
    pub number: u32,
    pub person: u64,
    /// The number of this person: decides whose side is which.
    pub who: u32,
    /// It was there before the chat was opened.
    pub old: bool,
    /// Never left out, however busy the chat is: donations, subscriptions, mentions.
    pub precious: bool,
    /// By the same person as its neighbour, and shown as one with it.
    pub joined: bool,
    /// Where it stands across the flow, if not where all the others do.
    pub align: Option<Align>,
    /// The upper left corner.
    pub x: Spring,
    pub y: Spring,
    /// In degrees, around its middle.
    pub turn: f32,
    /// Seconds since it was first seen in its place, how long it should be seen at least, and
    /// whether nothing but a newer one takes it away.
    pub age: f32,
    pub need: f32,
    pub stays: bool,
    /// How much of it has faded because there is no room for all of it, in percent.
    hidden: Spring,

    /// It fades away right now and needs no room any more.
    pub leaving: bool,

    /// Decided here: it has a place…
    pub placed: bool,
    /// …it has to wait until there is one…
    pub waiting: bool,
    /// …it should go now…
    pub dismissed: bool,
    /// …it has left the picture by itself.
    pub out: bool,
    /// Column and row: all of its place is inside the area, so that whoever looks can see its
    /// beginning.
    pub inside: bool,
    /// It passes behind the others right now, so that they can still be read.
    pub behind: bool,

    /// How large it was a moment ago.
    was: [f32; 2],
    /// Free: where it is or is going to be, and the place it was given, each from 0 to 1. It may have to stand
    /// aside for a while and goes back there when it can.
    to: [f32; 2],
    home: [f32; 2],
    /// How far along its way it is, and how fast it goes: only for what travels.
    way: f32,
    pace: f32,
    waited: f32,
    steps: u32,
}

impl Body {
    pub fn new(key: u64, size: [f32; 2], number: u32, person: u64, old: bool) -> Body {
        Body { key, size, number, person, old, ..Body::default() }
    }

    fn put(&mut self, x: f32, y: f32) {
        self.x.jump(x);
        self.y.jump(y);
        self.placed = true;
        self.waiting = false;
    }

    /// A number from 0 to 1, always the same for this message and this question.
    fn luck(&self, question: u32) -> f32 {
        chance(self.number, question)
    }

    fn here(&self) -> bool {
        self.placed && !self.leaving && !self.out
    }

    /// It is there, and it stays.
    fn stands(&self) -> bool {
        self.here() && !self.dismissed
    }

    /// Where it is along one axis.
    fn side(&self, axis: usize) -> Spring {
        if axis == 0 { self.x } else { self.y }
    }

    fn side_mut(&mut self, axis: usize) -> &mut Spring {
        if axis == 0 { &mut self.x } else { &mut self.y }
    }

    /// How much is to be seen of it, from 0 to 1.
    pub fn shown(&self) -> f32 {
        (1.0 - self.hidden.at / 100.0).clamp(0.0, 1.0)
    }
}

/// Where messages may stand.
#[derive(Clone, Copy, Debug)]
pub struct Space {
    /// Left, top, right, bottom.
    pub area: [f32; 4],
    /// Pixels of the picture per pixel of the design.
    pub scale: f32,
    /// Seconds since the last picture.
    pub dt: f32,
    pub pull: Pull,
    /// Column and row: a message that does not fit into the area is not shown, unless it is the
    /// newest one.
    pub whole: bool,
    /// One at a time: something else is shown in its place right now.
    pub paused: bool,
    /// Somebody changes the design: no time goes by, and whatever has to go somewhere else is there at once.
    pub still: bool,
    /// The message they are at work on, by its key. It keeps its place, and the others make way for it.
    pub held: Option<u64>,
}

impl Space {
    fn length(&self, axis: usize) -> f32 {
        self.area[axis + 2] - self.area[axis]
    }

    /// Where something `size` long stands across the flow.
    fn across(&self, axis: usize, size: f32, flow: &Flow, body: &Body) -> f32 {
        let free = self.length(axis) - size;
        let part = match body.align.unwrap_or(flow.align) {
            Align::Start => 0.0,
            Align::Center => 0.5,
            Align::End => 1.0,
            Align::Zigzag => (body.number % 2) as f32,
            Align::Sides => (body.who % 2) as f32,
        };
        let part = if flow.mirror && axis == 0 { 1.0 - part } else { part };
        // Something too long begins at the start instead of being cut off on both sides.
        (self.area[axis] + (free * part).max(0.0)).round()
    }
}

/// The corner of a message that stays where it is while somebody changes how the message looks.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pin {
    key: u64,
    /// Whether it is the right one, and the lower one.
    far: [bool; 2],
    at: [f32; 2],
}

impl Pin {
    /// Where the message is when it has this size.
    fn place(&self, size: [f32; 2]) -> [f32; 2] {
        [0, 1].map(|a| if self.far[a] { self.at[a] - size[a] } else { self.at[a] })
    }

    /// The same, but not outside of the picture, not even when it gets very large.
    fn place_inside(&self, size: [f32; 2], space: &Space) -> [f32; 2] {
        let at = self.place(size);
        [0, 1].map(|a| at[a].min(space.area[a + 2] - size[a]).max(space.area[a]))
    }
}

/// The arrangement and what it has to remember from one picture to the next.
#[derive(Default)]
pub struct Arranger {
    kind: Option<FlowKind>,
    /// Column and row: where the messages that stay begin and end once everybody is in their
    /// place. Nothing: there are none.
    pub extent: Option<[f32; 2]>,
    /// After so many seconds something changes that does not move until then.
    pub until: Option<f32>,
    /// The arrangement is another one than a moment ago: it has other settings, another place, or somebody in
    /// it has another size.
    pub anew: bool,
    /// How it was a moment ago.
    before: Option<(Flow, Space)>,
    pin: Option<Pin>,
    run: fly::Run,
    orbit: fly::Orbit,
    world: fall::World,
}

impl Arranger {
    /// Gives every message its place for this moment. `bodies` go from the oldest to the newest.
    /// Returns whether anything is still on its way.
    pub fn arrange(&mut self, bodies: &mut [Body], flow: &Flow, space: &Space) -> bool {
        if self.kind != Some(flow.kind) {
            // Another kind of arrangement: everyone gets a new place.
            if self.kind.is_some() {
                for b in bodies.iter_mut() {
                    (b.placed, b.waiting, b.out, b.dismissed, b.turn, b.old) = (false, false, false, false, 0.0, true);
                    b.behind = false;
                }
            }
            *self = Arranger { kind: Some(flow.kind), ..Arranger::default() };
        }
        self.until = None;
        self.anew = bodies.iter().any(|b| b.here() && b.was != b.size)
            || self
                .before
                .as_ref()
                .is_none_or(|(was, at)| was != flow || (at.area, at.scale) != (space.area, space.scale));
        // Whatever there is after a change is as good as if everybody had come just now: nobody covers anybody
        // for longer than the design allows, and nobody stands where there is no room any more.
        let anew = self.anew;
        let held =
            |bodies: &[Body]| space.held.and_then(|key| bodies.iter().find(|b| b.key == key && b.stands()).cloned());
        let pin = self.pin.filter(|pin| space.held == Some(pin.key));
        let pin = pin.or_else(|| held(bodies).map(|b| pinned(&Body { size: b.was, ..b }, flow, space)));
        let pin = pin.filter(|_| !self.moves_house(flow, space));
        let moving = match flow.kind {
            FlowKind::Column | FlowKind::Row => {
                let (moving, extent) = stack::stack(bodies, flow, space, pin);
                self.extent = extent;
                moving
            }
            FlowKind::Run => self.run.arrange(bodies, flow, space, anew),
            FlowKind::Lanes => fly::lanes(bodies, flow, space, anew),
            FlowKind::Orbit => self.orbit.arrange(bodies, flow, space, anew, pin),
            FlowKind::Free => stack::free(bodies, flow, space, anew, pin),
            FlowKind::Single => {
                let (moving, until) = stack::single(bodies, flow, space);
                self.until = until;
                moving
            }
            FlowKind::Fall => self.world.arrange(bodies, flow, space, anew, pin),
            FlowKind::Walk => fly::walk(bodies, flow, space, anew, pin),
        };
        bodies.iter_mut().for_each(|b| b.was = b.size);
        self.pin = pin.or_else(|| held(bodies).map(|b| pinned(&b, flow, space)));
        if anew {
            self.before = Some((flow.clone(), *space));
        }
        moving
    }

    /// Whether messages stand somewhere else now, and not just closer together: then also the one that somebody
    /// is at work on goes there.
    fn moves_house(&self, flow: &Flow, space: &Space) -> bool {
        self.before.as_ref().is_none_or(|(was, at)| {
            Flow { width: flow.width, gap: flow.gap, ..was.clone() } != *flow || at.area != space.area
        })
    }
}

/// The corner that keeps its place: in a column and in a row the one by which the message stands there anyway,
/// elsewhere the one that is nearest to a corner of the picture, so that the message grows towards the middle.
fn pinned(b: &Body, flow: &Flow, space: &Space) -> Pin {
    let at = [b.x.at, b.y.at];
    let mut far = [0, 1].map(|a| at[a] + b.size[a] / 2.0 > (space.area[a] + space.area[a + 2]) / 2.0);
    if matches!(flow.kind, FlowKind::Column | FlowKind::Row) {
        let (axis, newest) = direction(flow);
        far[axis] = newest;
    }
    Pin { key: b.key, far, at: [0, 1].map(|a| if far[a] { at[a] + b.size[a] } else { at[a] }) }
}

/// The axis messages follow one another along, and whether the newest is at its far end.
fn direction(flow: &Flow) -> (usize, bool) {
    let sideways = match flow.kind {
        FlowKind::Column | FlowKind::Fall => false,
        FlowKind::Row => true,
        _ => matches!(flow.from, Side::Left | Side::Right),
    };
    let far = match flow.from {
        Side::Bottom | Side::Right => true,
        Side::Top => flow.kind == FlowKind::Row,
        Side::Left => flow.kind == FlowKind::Column,
    };
    (usize::from(!sideways), far)
}

/// Column and row: the edge where the oldest messages leave: left, top, right, bottom.
pub fn far_edge(flow: &Flow) -> usize {
    let (axis, far) = direction(flow);
    if far { axis } else { axis + 2 }
}

/// Whether messages only take the room they need: nothing can stand side by side with something
/// that is as wide as the whole source.
pub fn needs_narrow(flow: &Flow) -> bool {
    match flow.kind {
        FlowKind::Column | FlowKind::Single => false,
        FlowKind::Run => direction(flow).0 == 0,
        FlowKind::Row | FlowKind::Lanes | FlowKind::Free | FlowKind::Fall | FlowKind::Orbit | FlowKind::Walk => true,
    }
}

/// Whether messages stand one under another or go up and down: only then they have a side.
pub fn is_upright(flow: &Flow) -> bool {
    direction(flow).0 == 1
}

/// Where a message stands whose look has a side of its own.
pub fn own_side(flow: &Flow, stand: Stand) -> Option<Align> {
    let side = match stand {
        Stand::Flow => return None,
        Stand::Start => Align::Start,
        Stand::Center => Align::Center,
        Stand::End => Align::End,
    };
    is_upright(flow).then_some(side)
}

/// Whether a message is laid out the other way round because it stands on the right. `own`: see
/// [`own_side`].
pub fn stands_right(flow: &Flow, own: Option<Align>, number: u32, who: u32) -> bool {
    match own.unwrap_or(flow.align) {
        _ if !is_upright(flow) => flow.mirror && flow.kind == FlowKind::Row,
        Align::Zigzag => (number % 2 == 1) != flow.mirror,
        Align::Sides => (who % 2 == 1) != flow.mirror,
        Align::End => !flow.mirror,
        Align::Start => flow.mirror,
        Align::Center => false,
    }
}

/// Whether messages go away by themselves, so that newer ones do not have to push them out.
pub fn passes_by(flow: &Flow) -> bool {
    matches!(flow.kind, FlowKind::Run | FlowKind::Lanes)
}

#[cfg(test)]
mod tests;
