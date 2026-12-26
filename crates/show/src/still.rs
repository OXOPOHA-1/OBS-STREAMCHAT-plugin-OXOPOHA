//! One picture of a chat, without a show: for the gallery of styles, and for tests.

use std::sync::Arc;
use std::time::{Duration, Instant};

use streamchat_core::model::Message;
use streamchat_draw::Frame;
use streamchat_draw::soft::{Backdrop, Soft};
use streamchat_stage::Stage;
use streamchat_stage::chat::{Now, Options};
use streamchat_stage::design::Design;

use crate::bring::Bringer;
use crate::inbox::Inbox;
use crate::world::World;

/// What is to be seen on it.
pub struct Still {
    pub design: Arc<Design>,
    pub options: Options,
    /// The oldest first.
    pub messages: Vec<Message>,
    /// The addresses of emotes that go their own way in it, one after another. Those of the messages stay where
    /// they are.
    pub emotes: Vec<Arc<str>>,
    /// Channels of one platform only are connected.
    pub sole: bool,
    pub size: [u32; 2],
    /// Pixels for every pixel of the design.
    pub scale: f32,
    /// How long emotes and pictures are waited for.
    pub patience: Duration,
}

/// The time steps in which everything finds its place, in milliseconds, and how many of them there
/// are at most: some styles never come to rest.
const STEP: Now = 80.0;
const STEPS: usize = 50;
/// All emotes are on their way after this many steps; the rest of the time they come to rest.
const THROWS: usize = 25;

/// Draws it in front of `behind`, as opaque RGBA. Says whether all pictures in it have come. Takes a while: for a
/// thread that may be blocked.
pub fn still(world: &Arc<World>, order: &Still, behind: &mut Backdrop) -> (Vec<u8>, bool) {
    let inbox = Arc::new(Inbox::default());
    let mut bringer = Bringer::new(world, &inbox, 0);
    let mut stage = Stage::new(world.fonts().clone());
    let (mut soft, mut frame, mut now) = (Soft::new(), Frame::default(), world.now());
    stage.set_size(order.size);
    stage.set_zoom(order.scale);
    stage.set_zone((world.zone)(), now);
    stage.set_glass(true);
    stage.set_sole(order.sole);
    stage.set_design(order.design.clone(), now);
    stage.set_options(order.options.clone(), now);
    stage.set_samples(order.messages.clone(), now);

    let until = Instant::now() + order.patience;
    let (mut coming, mut failed) = (0, false);
    let many = order.emotes.len();
    for step in 0..STEPS {
        let thrown = |step: usize| (many * step.min(THROWS)).div_ceil(THROWS);
        stage.throw(order.emotes[thrown(step)..thrown(step + 1)].iter(), now);
        stage.frame(now, &mut frame);
        for want in stage.take_wants() {
            let id = want.id;
            match bringer.bring(want) {
                Some(film) => stage.picture(id, film.size, &film.frames, &film.ends),
                None => coming += 1,
            }
        }
        while coming > 0 && Instant::now() < until {
            for (_, id, film) in inbox.wait(Some(until)).pictures {
                coming -= 1;
                match film {
                    Some(film) => stage.picture(id, film.size, &film.frames, &film.ends),
                    None => {
                        failed = true;
                        stage.no_picture(id);
                    }
                }
            }
        }
        soft.load(&frame.loads);
        now += STEP;
        if thrown(step + 1) == many && stage.next_change(now).is_none_or(|next| next > now) {
            break;
        }
    }
    // Once more, whether something has changed or not. Emotes on their way would be gone after that.
    if order.emotes.is_empty() {
        stage.wake(now);
    }
    stage.frame(now, &mut frame);
    let mut out = Vec::new();
    soft.draw_over(&frame, behind, &mut out);
    (out, coming == 0 && !failed)
}
