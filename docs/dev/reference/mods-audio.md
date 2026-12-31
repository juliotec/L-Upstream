# Mods' audio

How `longshot/audio` works inside the game: a mod's own sounds decoded, mixed and placed in the world, and the game's
sound groups. What a mod sees is [Audio](../../modding/audio.md) in the modding docs.

| What | Where |
|---|---|
| The API: sounds, voices, places, groups and ducks | `game/crates/api/src/services/audio.rs` |
| The mixer, its decoding thread and streams | `game/crates/api/src/services/audio_mix.rs`, `audio_mix/decode.rs`, `audio_mix/ring.rs` |
| The filters and the reverb (the game's mixer's, ported) | `game/crates/api/src/services/audio_mix/dsp.rs` |
| The game's groups as the mods change them | `game/crates/api/src/services/audio_mix/groups.rs` |
| The output into the host's mix (`game_audio_mix`), the Ogg decoder | `game/crates/longshot-game/src/hosts.rs`, `game/game.h` |
| The host's mixer thread that calls it | [`host/nn_audio.c`](../../../host/nn_audio.c) |
| The checks | `cargo test -p api` (`audio_mix/tests.rs`: the mixer with its decoding thread), `cargo test -p longshot-game` (Ogg) |

## Threads

Three threads touch the mix, under one lock held only for a few entries at a time, never across a decode or a file
read:

- **The main thread** (the API, at the acquire phase): loads, plays, a voice's parameters, and each frame every placed
  voice's gain and side (`audio_place`).
- **The decoding thread** (`lsmod-audio`, made at the first load): decodes the files loaded whole (WAV in the crate,
  Ogg Vorbis by the host's decoder) with no lock held, and runs the streamed voices.
- **The host's mixer thread** (`host/nn_audio.c`): after rendering the game's own frame it calls `game_audio_mix`,
  which mixes every mod's voices into that frame. Nothing is allocated or freed there: a voice that ends is only marked,
  and the main thread sweeps it.

With no voice of any mod, no reverb ringing and the limiter at rest, a mix is one atomic load.

## Sounds and voices

A sound is a `.wav` or `.ogg` of the mod's folder. Loaded whole, it is kept as 16-bit PCM at the file's own rate (1 or
2 channels, files up to 16 MiB). Loaded `{ stream: true }`, an Ogg Vorbis file (up to 32 MiB) is kept as its bytes, and
each voice of it gets its own decoder and a ring of 1.5 s, topped up 4,096 frames at a time; a looping stream rewinds
at its end, and a ring run dry gives silence (counted as an underrun) and keeps its place.

Each voice is resampled once from its sound's rate by its pitch (0.25 to 4, linear), its gains ramped across the frame
so a change does not click (a stopped voice fades out over one), through its low pass and its mod's reverb when it has
them, then the mods' bus and the game's frame go through one limiter. The output rate is 48 kHz.

| Limit | Value |
|---|---|
| Sounds a mod, all mods | 64, 512 |
| Voices a mod, all mods | 32, 128 |
| Streams a mod, all mods | 8, 64 |
| Bytes of sound a mod | 32 MiB |
| Ducks a mod | 8 |

## Placed voices

A voice played at a point or on an actor gets its gain and its side each frame from the camera's last view
(`game_core::camera::last`) and the point (an actor's position, read again each frame while it is listed). With no live
camera, it keeps where it was last heard.

## The game's groups

`audio.setGroupVolume` (under the claim `audio.groups`) fades one of the game's groups (music, effects, voices), and
`audio.duck` holds the music down while it stands. Each gain moves linearly over the time asked (a fade of 0 takes one
audio frame); the ducks hold the music at the lowest gain of those standing, reached over that duck's attack, and it
comes back over the release of the last one gone. A stopped mod's groups go back to the game's level over a quarter
second.

The host does not yet tell the game's sub mixes apart: `longshot-game`'s audio output answers `groups_known` false, so
`audio.setGroupVolume` and `audio.duck` are absent features in today's build (`has()` is false).

What a game run showed (2026-11-30, `HOS_AUDIO_STATS=1`, the first map with its music playing): the game's voices all
go through splitters, and the splitters send them straight into the mix the final mix takes; the sub mixes below it
carry next to nothing. The music has no sub mix of its own here, so the groups cannot be told apart, nor scaled, by
sub mix: they need the voices themselves told apart (a streamed voice is likelier music), which is still to find.

## Stopping the game's music

`audio.stopMusic` is the game's own stop, not a gain: `game_core::call::music` calls what the flows'
`EventTriggerStopInGameBgm` / `…StartInGameBgm` steps call (the nodes 0x8296dd20 and 0x8296d4e0). The sound manager
(`[0x84dfa6b0]`) keeps the in-game music suspended while either of two i16 counts is above 0: +0x4c2, the events', and
+0x4c0, the one the mods use. Its stop `f_83375fa0(manager, 2, 0, which, 0, s0, s1)` adds 1 (`which` 0: +0x4c0) and
suspends the music at the first; its start `f_80468fd0(manager, 2, 0, which, s0, s1)` takes 1 away and lets it play at
the last. s0 is the fade in seconds, s1 left 0 (measured from the audio: s0 fades out and back in, and the music then
picks up partway in; s1 2.0, what the nodes pass for FadeType 1, cut it at once and restarted it from its opening); the
call goes on the main thread with its floats through `CallOpts::floats`. The API reaches it through `game_api::MusicGame`, so
another game serves the two calls by implementing that trait. The flows start more often than they stop, so the mods' stops are on the count no event takes down.

The start lets the music play only when both counts are 0 after it (`f_80468fd0` adds the two, each held at 0 or
more), so a mod's release during an event that stopped the music only lowers +0x4c0, and the event's own start brings
the music back.

The API holds one game stop for every mod's `MusicStop`s together (32 at most). `stopMusic` and `release()` only take
and give back a hold; `Services::music_step`, a frame step after `writes_apply_step` (main thread, outside every hook),
makes the game's stop when the first hold stands and its start when the last is gone, so a hold taken and given back in
one frame makes no call. Its cost per frame: with no hold standing it reads nothing of the game; while the stop stands
as made it looks once every 60 frames whether the sound manager was replaced or its +0x4c0 put back to 0, and makes the
stop again if so. `musicStopped` reads both counts, as `QuerySoundIsInGameBgmSuspend` (0x82b08750) does. The fake
game keeps the two counts itself (`music::fake_manager`, `fake_event_stop`).
