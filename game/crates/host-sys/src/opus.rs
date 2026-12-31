//! The Opus encoder of the libopus the game is built with (third_party/opus, for nn::codec's decoder: its encoder is in
//! the same sources), for a mod's sound made one of the game's Opus streams
//! (`content::assets::bwav::opus`). One channel at 48 kHz in the restricted low-delay mode, 20 ms frames: the game's
//! streams' own shape.

/// A mono 48 kHz encoder; freed when dropped.
pub struct Encoder {
    #[cfg(not(feature = "fake"))]
    st: *mut core::ffi::c_void,
}

// SAFETY: the encoder's state is libopus's own, used by one thread at a time (`&mut self`), never shared.
unsafe impl Send for Encoder {}

#[cfg(not(feature = "fake"))]
mod ffi {
    use core::ffi::{c_int, c_void};
    unsafe extern "C" {
        pub fn opus_encoder_create(fs: i32, channels: c_int, application: c_int, error: *mut c_int) -> *mut c_void;
        pub fn opus_encode(st: *mut c_void, pcm: *const i16, frame_size: c_int, data: *mut u8, max: i32) -> i32;
        pub fn opus_encoder_ctl(st: *mut c_void, request: c_int, ...) -> c_int;
        pub fn opus_encoder_destroy(st: *mut c_void);
    }
    pub const RESTRICTED_LOWDELAY: c_int = 2051;
    pub const SET_BITRATE: c_int = 4002;
    pub const SET_VBR: c_int = 4006;
    pub const GET_FINAL_RANGE: c_int = 4031;
}

impl Encoder {
    /// A new encoder at a constant `bits` a second (each 20 ms packet `bits / 400` bytes), or libopus's error.
    pub fn new(bits: u32) -> Result<Self, String> {
        #[cfg(not(feature = "fake"))]
        {
            let mut err = 0;
            // SAFETY: libopus's entry, the error written to a local.
            let st = unsafe { ffi::opus_encoder_create(48_000, 1, ffi::RESTRICTED_LOWDELAY, &mut err) };
            if st.is_null() || err != 0 {
                return Err(format!("the Opus encoder could not start (libopus error {err})"));
            }
            let bits = i32::try_from(bits).unwrap_or(i32::MAX);
            // SAFETY: a live encoder; OPUS_SET_BITRATE and OPUS_SET_VBR take an opus_int32.
            unsafe {
                ffi::opus_encoder_ctl(st, ffi::SET_BITRATE, bits);
                ffi::opus_encoder_ctl(st, ffi::SET_VBR, 0i32);
            }
            Ok(Self { st })
        }
        #[cfg(feature = "fake")]
        {
            let _ = bits;
            Ok(Self {})
        }
    }

    /// One frame of 960 samples (20 ms) encoded: the packet and the encoder's final range after it. (The stand-in
    /// host: a packet of the frame's peak, its range the peak, so a test sees what each frame held.)
    pub fn encode(&mut self, frame: &[i16]) -> Result<(Vec<u8>, u32), String> {
        if frame.len() != 960 {
            return Err(format!("an Opus frame of {} samples: 960 are encoded", frame.len()));
        }
        #[cfg(not(feature = "fake"))]
        {
            let mut out = vec![0u8; 1275];
            // SAFETY: a live encoder, 960 samples read, at most 1275 bytes written to `out`.
            let n = unsafe { ffi::opus_encode(self.st, frame.as_ptr(), 960, out.as_mut_ptr(), 1275) };
            if n <= 0 {
                return Err(format!("the Opus encoder failed (libopus error {n})"));
            }
            out.truncate(n as usize);
            let mut range = 0u32;
            // SAFETY: a live encoder; OPUS_GET_FINAL_RANGE writes an opus_uint32.
            unsafe { ffi::opus_encoder_ctl(self.st, ffi::GET_FINAL_RANGE, &mut range as *mut u32) };
            Ok((out, range))
        }
        #[cfg(feature = "fake")]
        {
            let peak = frame.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
            let mut p = vec![0xF8];
            p.extend_from_slice(&peak.to_be_bytes());
            Ok((p, u32::from(peak)))
        }
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        #[cfg(not(feature = "fake"))]
        // SAFETY: the encoder this made, freed once.
        unsafe {
            ffi::opus_encoder_destroy(self.st)
        };
    }
}
