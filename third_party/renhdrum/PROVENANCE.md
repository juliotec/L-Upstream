# RenHDrum

RenHDrum is the HD Rumble and DualSense haptics core the game's fine haptics come from: it turns the console's own
vibration values (a low and a high band, an amplitude and a frequency each, per side) into the four-channel 48 kHz audio
a DualSense's voice coils play on a USB cable. Copyright (c) 2026 Three-Dola, MIT OR Apache-2.0 (`LICENSE-MIT`,
`LICENSE-APACHE`, `NOTICE`).

These are the files of <https://github.com/trzz1214/RenHDrum> at the **v0.8.1** tag (commit
`e23d0bba966d13953a49f5b9f254bc96e1c9a6ba`) that the library is built from, unmodified: `Cargo.toml`, `Cargo.lock` (no
dependency the library links; one build dependency, the `cc` crate, with the two it needs), `build.rs`, `src/`,
`include/renhdrum.h` (the C ABI `host/rumble_renhdrum.c` calls; `RENHDRUM_VERSION 0x000801`),
the licences and the notice. Its tests, examples, documentation and integrations are left out, and so are the
repository's GPL-3.0-or-later parts (`integrations/brontide`, `integrations/recomp-c/reference`).

`vendor/opus/` (libopus 1.5.2, BSD 3-clause, which `build.rs` compiles for the DualSense's Bluetooth speaker) is left
out: the game already compiles the same release from `third_party/opus` (licence `third_party/opus/COPYING`), and its
link serves RenHDrum's encoder too.

upstream: https://github.com/trzz1214/RenHDrum/archive/refs/tags/v0.8.1.tar.gz
upstream-sha256: 0ba4e05738ee1cc94f1fefafc2b1aeba6b21ce8bea5cd7973ceca0382b69481e
upstream-root: RenHDrum-0.8.1

**How it reaches the game.** `game/crates/renhdrum/Cargo.toml` builds `src/` into the game's Rust (`longshot-rs`, so
`liblongshot_rs.a`), with no build script: upstream's `Cargo.toml`, `Cargo.lock` and `build.rs` are kept for reference
and are not used. `host/rumble_renhdrum.c` calls its C ABI directly. A release carries it inside the game's prebuilt
Rust, so a player's PC compiles none of it.

**Upstream v0.8.1 notes.** Relative to v0.8.0, v0.8.1 keeps the C ABI drop-in compatible (only `RENHDRUM_VERSION`
changes to `0x000801`, plus clearer doc comments on `renhdrum_settings_default` and
`renhdrum_settings_resolve_pure`), decodes `RenHdcConfig` and `RenHdcSettings` through byte-safe `u8` mirrors
(`read_config_sanitized`, `read_settings_sanitized`, and `RenHDrumSharedMemory::read_config`), keeps the first
writer's `player1_status_utf8` and sets blackbox `dt_us: 0` for multi-pad safety, declares `rust-version = "1.87"`
(replacing `as_chunks` with `chunks_exact` and `[0; _]` with `.fill(0)`), extracts the shared DualSense xorshift
helper to `src/dualsense/rng.rs` and `HD_NEUTRAL_SIDE` to `src/encoding/standard.rs`, and cleans up comments. DSP
output, `SPEAKER_FULL_SCALE = 0.5`, Mode 2/trigger tuning, and `vendor/opus` (1.5.2) are unchanged.

**Upstream v0.8.0 tuning notes.** Relative to v0.7.1, v0.8.0 halves the DualSense Bluetooth speaker mixer scale
(`SPEAKER_FULL_SCALE = 0.5`, compensated by 2x in `host/pad_speaker.c`), fixes two encoding overflows, raises the
Mode 2 curve (`PRO_DEFAULT` in `src/nx2.rs`, pre-device curve outputs at `0.02`: +30%, `0.10`: +41%, `0.30`: +9% on
Switch Pro and Xbox pads), and retunes the DualSense trigger director and presets (`AIM_TOOL_LEVEL` 0.60->1.0,
`HEAVY_LOAD_LEVEL` 0.70->0.40, `HEAVY_QUAKE_MIN_MS = 450`, two-stage zones/strength 5/6->7/8, `IMPACT_AMP` 8->5).

**Upstream `#[cfg(test)]` replay helpers.** `src/dualsense/{speaker,motor,tri}_replay.rs` are `#[cfg(test)]` `#[ignore]`
upstream benchmark tools and are not compiled into `liblongshot_rs.a` (`game/crates/renhdrum/Cargo.toml` sets
`test = false`). To preserve this unmodified upstream copy, they are left untouched; if ever run manually against
upstream traces, pass distinct `RENHDRUM_SPK_LABEL`, `RENHDRUM_MOTOR_LABEL`, and `RENHDRUM_TRI_LABEL` values so they
do not all write to `<RENHDRUM_TRACE_DIR>/out/bao-cao-goc.md`.

**A newer RenHDrum.** Replace these files with the new tag's, change the commit and the three `upstream` lines, run
`python -I scripts/check_third_party.py --update renhdrum` and `--upstream renhdrum`, set the version in
`game/crates/renhdrum/Cargo.toml` (and add there any dependency its own gained), and check what
`host/rumble_renhdrum.c` binds against the new `include/renhdrum.h` (a new major version changes the ABI). If its
`vendor/opus` is a new libopus, `third_party/opus` moves to it first.

tree-sha256: be89ec4f6fc2d5ca3500216e9e7b5307b4545d8a6f70c47b38446e3a8d66dc8c
