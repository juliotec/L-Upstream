//! A game's own skip prompt, shown over a mod's scene (`game.skipPrompt`), and the input it answers.

use game_sites::MainThread;

/// How long the prompt shows after the press that showed it, in the game's frames (the controller's 180.0).
pub const SHOW_FRAMES: f64 = 180.0;
/// The game's frames a second the controller's count is in.
pub const FRAMES_A_SECOND: f64 = 60.0;

/// A game's skip prompt.
pub trait SkipPromptGame: Send + Sync {
    /// Whether this build of the game has what the prompt needs.
    fn available(&self) -> bool {
        false
    }
    /// Shows it: false when its screen is not there.
    fn show(&self, _main: &MainThread) -> bool {
        false
    }
    /// Takes it away.
    fn hide(&self, _main: &MainThread) {}
    /// The player has every scene skipped: the seconds a scene is left before it is. `None`: they do not.
    fn skips_after(&self) -> Option<f64> {
        None
    }
}

/// What a frame of the prompt does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Nothing changes.
    Stay,
    /// The prompt is shown (the top face button pressed).
    Show,
    /// Its time is up: it goes.
    Hide,
    /// Plus pressed while it shows: the scene is skipped, and the prompt goes.
    Skipped,
}

/// The controller's own input, frame by frame: which buttons do what, and how long the prompt shows.
#[derive(Debug, Clone, Copy, Default)]
pub struct Prompt {
    /// The game's frames left while it shows.
    left: Option<f64>,
    /// The buttons down the frame before (a press is a button going down).
    was_show: bool,
    was_skip: bool,
    /// The seconds it has been open with the skip of every scene on.
    auto_for: f64,
}

impl Prompt {
    /// One frame: `show` the top face button down, `skip` Plus down, `dt` the frame's seconds.
    pub fn step(&mut self, show: bool, skip: bool, dt: f64) -> Step {
        let (show_pressed, skip_pressed) = (show && !self.was_show, skip && !self.was_skip);
        self.was_show = show;
        self.was_skip = skip;
        match self.left {
            None if show_pressed => {
                self.left = Some(SHOW_FRAMES);
                Step::Show
            }
            None => Step::Stay,
            Some(_) if skip_pressed => {
                self.left = None;
                Step::Skipped
            }
            Some(left) => {
                let left = left - dt * FRAMES_A_SECOND;
                if left <= 0.0 {
                    self.left = None;
                    Step::Hide
                } else {
                    self.left = Some(left);
                    Step::Stay
                }
            }
        }
    }

    /// Whether the prompt shows now.
    #[must_use]
    pub fn shown(&self) -> bool {
        self.left.is_some()
    }

    /// Whether it shows from this frame's step on, `show` the top face button down now: it shows already, or this is the
    /// press that shows it.
    #[must_use]
    pub fn shows_with(&self, show: bool) -> bool {
        self.shown() || (show && !self.was_show)
    }

    /// Back to nothing shown; the buttons down now are not presses (`show`, `skip` as they are).
    pub fn reset(&mut self, show: bool, skip: bool) {
        *self = Self { left: None, was_show: show, was_skip: skip, auto_for: 0.0 };
    }

    /// The buttons down now are held, not pressed (`show`, `skip` as they are), whatever shows: the controller's first
    /// read.
    pub fn hold(&mut self, show: bool, skip: bool) {
        self.was_show = show;
        self.was_skip = skip;
    }

    /// One frame of the player's skip of every scene ([`SkipPromptGame::skips_after`]; `dt` the frame's seconds): true
    /// once the prompt has been open with it on for those seconds, shown or not; with it off the count starts again.
    pub fn skips_by_itself(&mut self, after: Option<f64>, dt: f64) -> bool {
        let Some(after) = after else {
            self.auto_for = 0.0;
            return false;
        };
        self.auto_for += dt;
        self.auto_for >= after
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f64 = 1.0 / 60.0;

    #[test]
    fn the_top_button_shows_it_and_plus_then_skips() {
        let mut p = Prompt::default();
        assert_eq!(p.step(false, false, DT), Step::Stay);
        assert_eq!(p.step(false, true, DT), Step::Stay, "plus with nothing shown: nothing");
        assert_eq!(p.step(true, false, DT), Step::Show);
        assert!(p.shown());
        assert_eq!(p.step(true, false, DT), Step::Stay, "held: no second show");
        assert_eq!(p.step(false, true, DT), Step::Skipped);
        assert!(!p.shown());
    }

    #[test]
    fn plus_held_from_before_the_prompt_is_no_skip() {
        let mut p = Prompt::default();
        p.step(false, true, DT);
        assert_eq!(p.step(true, true, DT), Step::Show);
        assert_eq!(p.step(false, true, DT), Step::Stay, "still the same press");
        p.step(false, false, DT);
        assert_eq!(p.step(false, true, DT), Step::Skipped, "a new press");
    }

    #[test]
    fn it_goes_after_its_frames_and_shows_again_on_a_press() {
        let mut p = Prompt::default();
        p.step(true, false, DT);
        let mut frames = 0;
        while p.step(false, false, DT) == Step::Stay {
            frames += 1;
            assert!(frames < 400);
        }
        assert!((178..=180).contains(&frames), "{frames}");
        assert_eq!(p.step(false, true, DT), Step::Stay, "gone: plus does nothing");
        assert_eq!(p.step(true, false, DT), Step::Show);
    }

    #[test]
    fn a_reset_takes_the_buttons_down_as_held_not_pressed() {
        let mut p = Prompt::default();
        p.step(true, false, DT);
        p.reset(true, true);
        assert!(!p.shown());
        assert_eq!(p.step(true, true, DT), Step::Stay);
    }

    /// The skip of every scene on: the prompt skips by itself after the game's grace (never before it), whether it
    /// shows or not; off, it never does, and turned on again it counts from there.
    #[test]
    fn skip_cinematics_skips_it_after_the_game_s_own_grace() {
        let grace = 0.75;
        let frames = (grace / DT).round() as usize;
        // (the frames until it skips, `on` each frame; at most 1000)
        let until = |p: &mut Prompt| (1..=1000).find(|_| p.skips_by_itself(Some(grace), DT));
        let mut p = Prompt::default();
        for _ in 0..1000 {
            assert!(!p.skips_by_itself(None, DT), "off: never");
        }
        let n = until(&mut p).expect("on: it skips");
        assert!((frames..=frames + 1).contains(&n), "after the grace's {frames} frames, not {n}");
        p.reset(false, false);
        assert!(!p.skips_by_itself(Some(grace), DT), "a new prompt counts from its opening");
        p.step(true, false, DT);
        assert!(p.shown());
        for _ in 0..10 {
            p.skips_by_itself(Some(grace), DT);
        }
        assert!(!p.skips_by_itself(None, DT));
        let n = until(&mut p).expect("shown too");
        assert!((frames..=frames + 1).contains(&n), "turned off and on: from there ({n})");
    }
}
