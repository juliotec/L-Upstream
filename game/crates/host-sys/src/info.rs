/// The game's language as the player chose it (`"en-US"`, `"fr"` ...); `"en-US"` when the host has none (the fake host:
/// until `fake::set_game_language`).
#[must_use]
pub fn game_language() -> String {
    // SAFETY: the host's static string, or null.
    crate::host_str(unsafe { crate::host::hos_game_language() })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "en-US".to_owned())
}

/// The language the player chose, as the host read it at the start: the id of a game language a mod adds when it is
/// one (`"en-US-x-retold"`), else [`game_language`]'s.
#[must_use]
pub fn game_language_id() -> String {
    // SAFETY: the host's static string, or null.
    crate::host_str(unsafe { crate::host::hos_game_language_id() })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "en-US".to_owned())
}

/// Every movie's totals this session (the performance summary's five numbers).
#[must_use]
pub fn movie_stats() -> [i64; 5] {
    let mut out = [0i64; 5];
    // SAFETY: out holds the five numbers the host writes.
    unsafe { crate::host::hos_movie_stats(out.as_mut_ptr()) };
    out
}

/// The widescreen picture's size as `(w, h)`, `(0, 0)` for none (16:9): the host's `hos_wide_out`, set at the start.
#[must_use]
pub fn wide_out() -> (u32, u32) {
    // SAFETY: a host global read atomically.
    let v = unsafe { crate::host::hos_wide_out.load(core::sync::atomic::Ordering::Relaxed) };
    #[allow(clippy::cast_possible_truncation, reason = "the two words of h << 32 | w")]
    ((v & 0xffff_ffff) as u32, (v >> 32) as u32)
}

/// The sun's shadow size past 3072 the render targets' pool has room for (host/nn_applet.c, host/shadow_res.h),
/// 0 for none.
#[must_use]
pub fn shadow_res_granted() -> u32 {
    // SAFETY: a host global read atomically.
    unsafe { crate::host::hos_shadow_res_granted.load(core::sync::atomic::Ordering::Relaxed) }
}

/// `"<release> (source <fingerprint>)"`.
#[must_use]
pub fn version() -> String {
    // SAFETY: the host's static string.
    crate::host_str(unsafe { crate::host::hos_version() }).unwrap_or_default()
}

/// [`version`] as the host's own static C string, for a C caller (the renderer's performance summary); a static
/// stand-in in the fake host, so a build with it links no host.
#[must_use]
pub fn version_c() -> *const core::ffi::c_char {
    #[cfg(not(feature = "fake"))]
    {
        // SAFETY: a plain call; the host returns its static string.
        unsafe { crate::ffi::hos_version() }
    }
    #[cfg(feature = "fake")]
    {
        c"0.0.0 (source test)".as_ptr()
    }
}

/// The stamp of the builder that built the game (host/version.c's `hos_build_stamp`): its channel's `hello` says it,
/// and the builder that starts the game refuses another's. Empty with none (and in the fake host).
#[must_use]
pub fn build_stamp() -> String {
    // SAFETY: the host's static string.
    crate::host_str(unsafe { crate::host::hos_build_stamp() }).unwrap_or_default()
}

/// Where the game's main module is in guest memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MainImage {
    /// Its guest address; 0 when the build has no main.
    pub base: u64,
    /// Its size in bytes.
    pub size: u64,
    /// The end of its code (compiled by the lift, never read from guest memory); its read-only data starts there.
    pub code_end: u64,
}

/// The game's main module.
#[must_use]
pub fn main_image() -> MainImage {
    use core::sync::atomic::Ordering::Relaxed;
    // SAFETY: the host's globals, set when the game module loads (before the game side starts), read as atomics.
    unsafe {
        MainImage {
            base: crate::host::hos_main_base.load(Relaxed),
            size: crate::host::hos_main_size.load(Relaxed),
            code_end: crate::host::hos_main_code_end.load(Relaxed),
        }
    }
}

/// The game's main build id, in hex.
#[must_use]
pub fn build_id() -> String {
    #[cfg(not(feature = "fake"))]
    {
        // (the generated image's NUL-terminated array of hex digits, never written; its first character's address is
        // the array's: a raw pointer to a static is made safely)
        crate::host_str(&raw const crate::ffi::hos_main_build_id).unwrap_or_default()
    }
    #[cfg(feature = "fake")]
    {
        crate::fake::build_id()
    }
}

/// The game's program id (its `main.npdm`'s), 0 when it is not known.
#[must_use]
pub fn program_id() -> u64 {
    // SAFETY: a host's global, set when the game module loads (before the game side starts), read as an atomic.
    unsafe { crate::host::hos_program_id.load(core::sync::atomic::Ordering::Relaxed) }
}

/// The VR headset's recommended eye size, each side the larger of the two eyes' (`hos_headset_eye`,
/// host/headset_eye.c): asked of the OpenXR runtime at each call, `None` when no loader, runtime or headset answers (the
/// host's log says which). It opens the runtime: ask it only with the VR Headset row on, once a run.
#[must_use]
pub fn headset_eye() -> Option<(u32, u32)> {
    let (mut w, mut h) = (0u32, 0u32);
    // SAFETY: two locals the host writes.
    let got = unsafe { crate::host::hos_headset_eye(&raw mut w, &raw mut h) };
    (got != 0 && w != 0 && h != 0).then_some((w, h))
}

/// Third person's head for the game's camera (`hos_headset_head`, host/rx_backend.c; docs/dev/reference/headset.md#third-person).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeadsetHead {
    /// Its number, from 1: the drawn picture is told by it ([`headset_drawn`]).
    pub pose: u64,
    /// Its turn in the room (x y z w): x right, y up, -z ahead.
    pub turn: [f32; 4],
    /// Its place in the room, metres from where the head was at the session's start or the last recenter.
    pub place: [f32; 3],
    /// The lens both eyes fit in, the margin with them: its half-width and half-height in tangents.
    pub tan_x: f32,
    /// See `tan_x`.
    pub tan_y: f32,
    /// The share of the picture's height, at its top, that is not drawn: neither eye is shown it.
    pub left_out: f32,
}

/// The head's newest pose from the renderer's headset thread; `None` when the View is not Third person, no session runs,
/// or there is no renderer. No OpenXR call, a short lock: any thread, at each camera update.
#[must_use]
pub fn headset_head() -> Option<HeadsetHead> {
    let mut pose = 0u64;
    let mut out = [0f32; 10];
    // SAFETY: a local and ten floats the host writes.
    let got = unsafe { crate::host::hos_headset_head(&raw mut pose, out.as_mut_ptr()) };
    (got != 0 && pose != 0).then_some(HeadsetHead {
        pose,
        turn: [out[0], out[1], out[2], out[3]],
        place: [out[4], out[5], out[6]],
        tan_x: out[7],
        tan_y: out[8],
        left_out: out[9],
    })
}

/// The game's scene camera now copied for the GPU was drawn with `pose` (0: none, the game's own camera), its projection's
/// `p00` and `p11`: the renderer gives the next present's picture that pose.
pub fn headset_drawn(pose: u64, p00: f32, p11: f32) {
    // SAFETY: plain values.
    unsafe { crate::host::hos_headset_drawn(pose, p00, p11) }
}

/// A VR controller's aim now (`hos_headset_aim`, host/headset_pad.c): its turn in the room (x y z w, the head's room: -z
/// the way it points), `hand` 0 the left, 1 the right; `None` while that hand's controller is not there or not aimed.
#[must_use]
pub fn headset_aim(hand: i32) -> Option<[f32; 4]> {
    let mut out = [0f32; 4];
    // SAFETY: four floats the host writes.
    let got = unsafe { crate::host::hos_headset_aim(hand, out.as_mut_ptr()) };
    (got != 0).then_some(out)
}
