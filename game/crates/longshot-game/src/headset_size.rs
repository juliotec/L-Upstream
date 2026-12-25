//! The VR headset's eye size as the run's Output resolution (docs/dev/reference/headset.md#the-picture).
//!
//! With the VR Headset row on as the run starts, the settings' first read ([`crate::settings_now::open`]) asks the
//! OpenXR runtime for its recommended eye size (`host_sys::info::headset_eye`, host/headset_eye.c) and holds it as
//! `output_res` for the run, in the run's layer `--set` and `LONGSHOT_SET` use: before the start's snapshot, so the
//! host, the renderer and the Insert menu all start with that one size; never written to the file; the Output
//! resolution row locked for the run, as any setting the run sets. The picture is then the eye's size and shape
//! (`wide_size::picture`: an output of a shape of its own draws that shape, as narrow as 3:4 for a headset).
//!
//! Only for the View **Third person** (`headset_view`): there the picture is around the player, each eye cut from it
//! (docs/dev/reference/headset.md#third-person). With **Screen in the room** the picture is a screen in front of them,
//! and keeps the player's Output resolution (the game's 16:9 by default), as without a headset.
//!
//! Not asked, and the Output resolution as the player has it, as before: the row off, the View Screen in the room, an
//! `output_res` the run sets
//! itself (`--set`, `LONGSHOT_SET`, a benchmark preset's), the Handheld profile (the Output resolution is docked
//! only), and the builder's shader preparation (`LONGSHOT_PREPARE_ONLY`, no game). Nor held when no headset answers.

use wide_size::Size;

/// What the start does with the headset's eye size (`headset` the VR Headset row, `third_person` its View Third person
/// and `handheld` the Handheld profile, each as the run has it, as the start's snapshot gives them to the host;
/// `run_sets_output` whether the run sets `output_res` itself; `prepare_only` the builder's shader preparation). `eye`
/// asks the runtime: called only when the start would take its answer.
pub fn for_run(
    headset: bool,
    third_person: bool,
    handheld: bool,
    run_sets_output: bool,
    prepare_only: bool,
    eye: impl FnOnce() -> Option<Size>,
) -> Decision {
    if !headset || prepare_only {
        return Decision::NotAsked;
    }
    if !third_person {
        return Decision::ScreenInTheRoom;
    }
    if handheld {
        return Decision::Handheld;
    }
    if run_sets_output {
        return Decision::RunSetsOutput;
    }
    match eye() {
        None => Decision::NoAnswer,
        Some(e) => wide_size::headset_output(e).map_or(Decision::NoSize(e), |size| Decision::Hold { eye: e, size }),
    }
}

/// [`for_run`]'s answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// The row off (or the builder's shader preparation): nothing asked, nothing said.
    NotAsked,
    /// The View Screen in the room: the picture is a screen in front of the player, at the Output resolution the run has
    /// otherwise (the saved one, or the run's own `output_res`).
    ScreenInTheRoom,
    /// The Handheld profile: the Output resolution is docked only.
    Handheld,
    /// The run sets `output_res` itself: that size holds.
    RunSetsOutput,
    /// No loader, runtime or headset answered (the host's log says which).
    NoAnswer,
    /// The eye's size is no size the game draws (`wide_size::headset_output`).
    NoSize(Size),
    /// The run's Output resolution is the headset's.
    Hold {
        /// The eye's size the runtime gave.
        eye: Size,
        /// The Output resolution it makes ([`wide_size::headset_output`]).
        size: Size,
    },
}

impl Decision {
    /// The `output_res` line held for the run, if any.
    #[must_use]
    pub fn line(self) -> Option<String> {
        match self {
            Decision::Hold { size: (w, h), .. } => Some(format!("{w}x{h}")),
            _ => None,
        }
    }

    /// The log's line, `None` for [`Decision::NotAsked`].
    #[must_use]
    pub fn said(self) -> Option<String> {
        let line = match self {
            Decision::NotAsked => return None,
            Decision::ScreenInTheRoom => {
                "the VR Headset row is on with the View Screen in the room: the Output resolution as saved".to_owned()
            }
            Decision::Handheld => {
                "the VR Headset row is on with the Handheld profile: the Output resolution as saved".to_owned()
            }
            Decision::RunSetsOutput => {
                "the VR Headset row is on and the run sets output_res: that size, not the headset's".to_owned()
            }
            Decision::NoAnswer => {
                "the VR Headset row is on and no headset gave its eye size: the Output resolution as saved".to_owned()
            }
            Decision::NoSize((w, h)) => {
                format!("the headset's eye size {w}x{h} is no size the game draws: the Output resolution as saved")
            }
            Decision::Hold { eye: (ew, eh), size: (w, h) } => {
                format!("the Output resolution this run is the headset's, {w}x{h} (its eye's {ew}x{eh}), not saved")
            }
        };
        Some(format!("game: {line}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The start as a test gives it, the View Third person: the two rows as the run has them, and whether the eye was
    /// asked.
    fn start(headset: bool, handheld: bool, run_sets: bool, prepare: bool, eye: Option<Size>) -> (Decision, bool) {
        start_in(true, headset, handheld, run_sets, prepare, eye)
    }

    /// The same with the View as the test gives it (`third_person` false: Screen in the room).
    fn start_in(
        third_person: bool,
        headset: bool,
        handheld: bool,
        run_sets: bool,
        prepare: bool,
        eye: Option<Size>,
    ) -> (Decision, bool) {
        let mut asked = false;
        let d = for_run(headset, third_person, handheld, run_sets, prepare, || {
            asked = true;
            eye
        });
        (d, asked)
    }

    /// Screen in the room keeps the player's Output resolution (main's 16:9 by default): the runtime is not asked, the
    /// log says why, and nothing is held for the run. The same start in Third person holds the eye's size.
    #[test]
    fn only_third_person_takes_the_eyes_size() {
        let (d, asked) = start_in(false, true, false, false, false, Some((2064, 2208)));
        assert!(!asked, "Screen in the room: expected the runtime not opened, seen it asked");
        assert_eq!((d, d.line()), (Decision::ScreenInTheRoom, None), "Screen in the room: expected nothing held");
        assert_eq!(
            d.said().as_deref(),
            Some("game: the VR Headset row is on with the View Screen in the room: the Output resolution as saved")
        );
        let (d, asked) = start_in(true, true, false, false, false, Some((2064, 2208)));
        assert!(asked, "Third person: expected the runtime asked");
        assert_eq!(d.line().as_deref(), Some("2064x2208"), "Third person: expected the eye's size held, seen {d:?}");
        let (d, asked) = start_in(false, false, false, false, false, Some((2064, 2208)));
        assert!(!asked && d == Decision::NotAsked, "the row off: nothing asked or said whatever the View, seen {d:?}");
    }

    #[test]
    fn with_the_headset_row_on_its_eye_size_is_the_runs_output_resolution() {
        let (d, asked) = start(true, false, false, false, Some((2064, 2208)));
        assert!(asked, "the runtime is asked");
        assert_eq!(d, Decision::Hold { eye: (2064, 2208), size: (2064, 2208) });
        assert_eq!(d.line().as_deref(), Some("2064x2208"), "the line held for the run");
        let (d, _) = start(true, false, false, false, Some((1601, 1603)));
        assert_eq!(d.line().as_deref(), Some("1600x1600"), "each side down to a multiple of 8");
    }

    #[test]
    fn with_the_headset_row_off_the_runtime_is_never_asked() {
        for (run_sets, handheld) in [(false, false), (true, false), (false, true)] {
            let (d, asked) = start(false, handheld, run_sets, false, Some((2064, 2208)));
            assert!(!asked, "the row off (run sets {run_sets}, handheld {handheld}): the runtime is not opened");
            assert_eq!(d, Decision::NotAsked);
            assert_eq!(d.said(), None, "and nothing is said");
        }
    }

    #[test]
    fn the_shader_preparation_never_asks() {
        let (d, asked) = start(true, false, false, true, Some((2064, 2208)));
        assert!(!asked && d == Decision::NotAsked, "seen {d:?}, asked {asked}");
    }

    #[test]
    fn a_size_the_run_sets_holds_over_the_headsets() {
        let (d, asked) = start(true, false, true, false, Some((2064, 2208)));
        assert!(!asked, "the runtime is not opened for it");
        assert_eq!((d, d.line()), (Decision::RunSetsOutput, None));
    }

    #[test]
    fn the_handheld_profile_keeps_its_own_size() {
        let (d, asked) = start(true, true, false, false, Some((2064, 2208)));
        assert!(!asked);
        assert_eq!((d, d.line()), (Decision::Handheld, None));
    }

    #[test]
    fn no_answer_or_no_usable_size_holds_nothing() {
        let (d, asked) = start(true, false, false, false, None);
        assert!(asked);
        assert_eq!((d, d.line()), (Decision::NoAnswer, None), "no headset: the Output resolution as saved");
        let (d, _) = start(true, false, false, false, Some((320, 240)));
        assert_eq!((d, d.line()), (Decision::NoSize((320, 240)), None), "under 640x360: as saved");
    }

    #[test]
    fn each_answer_says_what_the_run_does() {
        let said = |d: Decision| d.said().unwrap_or_default();
        assert_eq!(
            said(Decision::Hold { eye: (2065, 2208), size: (2064, 2208) }),
            "game: the Output resolution this run is the headset's, 2064x2208 (its eye's 2065x2208), not saved"
        );
        assert!(said(Decision::NoAnswer).contains("as saved"));
        assert!(said(Decision::RunSetsOutput).contains("the run sets output_res"));
        assert!(said(Decision::Handheld).contains("Handheld"));
    }
}
