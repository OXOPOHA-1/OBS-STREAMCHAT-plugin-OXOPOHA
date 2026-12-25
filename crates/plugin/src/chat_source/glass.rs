//! Whether a chat is drawn with frosted glass.
//!
//! What is behind the chat is known at some of the places OBS shows it at, and not at others, and
//! the pictures are the same for all of them. Glass is worth having if there is some at one place:
//! at the others, usually a window of OBS, only the glass is missing. Without any the chat has to
//! be drawn in another way, or nothing would be behind its letters.

/// The glass goes when it was impossible everywhere for this many frames. For a moment that happens
/// all the time: when a stream starts, or while one scene fades into another.
const PATIENCE: u32 = 60;

pub struct Glass {
    on: bool,
    /// There was some at least once, so it is no guess any more.
    proven: bool,
    /// What the places of this frame have said, if it was shown at all.
    heard: Option<bool>,
    /// For so many frames there was none.
    without: u32,
}

impl Default for Glass {
    fn default() -> Glass {
        // In the scene viewers see there is glass unless something special was done to the source.
        Glass { on: true, proven: false, heard: None, without: 0 }
    }
}

impl Glass {
    /// Whether the pictures have glass now.
    pub fn is_on(&self) -> bool {
        self.on
    }

    /// At one place of this frame there can be glass, or not.
    pub fn hear(&mut self, possible: bool) {
        self.heard = Some(possible || self.heard == Some(true));
    }

    /// Once for every frame: whether it is on from now on, if that has changed.
    pub fn decide(&mut self) -> Option<bool> {
        let on = match self.heard.take()? {
            true => {
                (self.proven, self.without) = (true, 0);
                true
            }
            false => {
                self.without += 1;
                self.on && self.proven && self.without < PATIENCE
            }
        };
        (std::mem::replace(&mut self.on, on) != on).then_some(on)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(glass: &mut Glass, places: &[bool]) -> Option<bool> {
        places.iter().for_each(|p| glass.hear(*p));
        glass.decide()
    }

    #[test]
    fn one_place_with_glass_is_enough() {
        let mut glass = Glass::default();
        for _ in 0..500 {
            assert_eq!(frame(&mut glass, &[false, true, false]), None);
        }
        assert!(glass.is_on());
    }

    #[test]
    fn where_there_never_was_any_nobody_waits() {
        let mut glass = Glass::default();
        assert_eq!(frame(&mut glass, &[]), None, "nobody has seen it yet");
        assert!(glass.is_on());
        assert_eq!(frame(&mut glass, &[false]), Some(false));
        assert_eq!(frame(&mut glass, &[false]), None);
        assert_eq!(frame(&mut glass, &[false, true]), Some(true), "it comes at once");
    }

    #[test]
    fn it_does_not_go_for_a_moment() {
        let mut glass = Glass::default();
        frame(&mut glass, &[true]);
        for _ in 0..20 {
            for _ in 0..PATIENCE - 1 {
                assert_eq!(frame(&mut glass, &[false]), None);
                assert_eq!(frame(&mut glass, &[]), None, "while nobody looks nothing is decided");
            }
            assert_eq!(frame(&mut glass, &[true]), None);
        }
        let gone = (1..=PATIENCE).find(|_| frame(&mut glass, &[false]) == Some(false));
        assert_eq!(gone, Some(PATIENCE));
        assert!(!glass.is_on());
    }
}
