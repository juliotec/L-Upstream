# The title screen's look: a mod's logo, video and music

`game.titleMenu`'s `setLogo`, `setVideo` and `setMusic`: a mod's own in place of the game's. Mod-facing docs:
[the title screen](../../modding/title-menu.md). Code:
[`api/src/services/title_menu/look.rs`](../../../game/crates/api/src/services/title_menu/look.rs) (who holds the look),
[`api/src/textures.rs`](../../../game/crates/api/src/textures.rs) (the logo) and
[`api/src/title_media.rs`](../../../game/crates/api/src/title_media.rs) (the video and the music).

The campaign played can give them in its manifest (`[campaign.titleScreen]`): `Loader::start` hands them to
`Services::title_look_of_campaign` before any mod starts, through the same functions as the calls. That look is the
campaign's without `ui.titlemenu` (`TitleLookService::given`), and comes back when one its code set is gone.

## The logo

The logo is a live texture replacement ([texture packs replace at upload](architecture.md#texture-packs-replace-at-upload),
rule 7). The [game package](../../../games/oot/crates/game-core/src/title_menu/media.rs) names the textures and the
movie. When a loading mod lists `ui.titlemenu`, or the campaign
played gives a logo, `api::textures::start` uses the package's
[`TitleMenuGame::logo_matcher`](../../../game/crates/game-api/src/title_menu.rs) to find the logo in the texture index
and make its textures live replacements, a language at a time:

| Texture (in `UI/Layout2Archive/{Title,Common}.Product.100.Nin_Ounce_NVN2.bntx.zs`) | Part | Its image |
|---|---|---|
| `Logo_<lang>_00` (1664x1280) | `Live::Logo` | the mod's PNG, centred and padded to the texture's proportions |
| `Logo_GlowL_<lang>_00`, `Logo_GlowS_<lang>_00` (832x640, the title's) | `Live::Mask` | blank while a logo shows (one that decodes) |
| `Logo_Text_<lang>_00` (1464x640, both), `Logo_Effect_<lang>_00` (208x160, the title's), `Logo_Text_Glow_<lang>_00` (383x177, the common one's) | `Live::Mask` | the same |

The glows are masks the layout colours gold and draws over the logo's whole rectangle (one channel read as intensity):
a glow of another shape cannot be made through them, so they are blanked and a logo draws its own glow. The words
(`Logo_Text_`) and the smoke's shape (`Logo_Effect_`) are drawn see-through over the title's logo: left as they are,
the game's own words stand as a ghost behind another logo. `Logo_Text_Glow_` is the glow of the words alone; no use of it
was seen, and it is blanked with them. The languages are `USEU`, `JPja`, `KRko`, `CNzh` and `TWzh`: forty textures.

A texture pack that replaces any of a language's textures above has that language whole: none of them is live there, and
the log names it. A pack's logo without its glow, or a mod's logo under the pack's glow, would be neither's. A pack that
replaces `Logo_<lang>_00` alone still has the game's words and smoke drawn over it: it can replace those too. The logo is
in both files with the same bytes, which is all the renderer knows a texture by, so replaced in one it is in both.

A live replacement's image is what `set_title_logo` holds now. The live replacements are on only while a logo is set
(none: the renderer draws the game's own), and each logo is a new stamp (`api::textures::title_logo_stamp`) on them, so
to the renderer a new logo is another replacement, as an edited pack image is. The lists of those (`longshot-game`'s
`Told`, the renderer's `pack_tables`) are kept for the run, one more with each change, so a mod changes the logo
`LOGO_CHANGES` times a run at most (`look.rs`). `longshot-game`'s
`game_texture_replacements_generation` publishes the list again when the stamp moved, and the renderer's live packs
(`texture_frame`, `pack_resweep`; [architecture](architecture.md)) take it in over the next frames.

## The video and the music

`api::title_media` serves files in place of the title's: `longshot-game`'s `hos_mods_romfs` (every RomFS open of the
host's `nn_fs.c`) asks `game_code::romfs` before the layers. [The game package](../../../games/oot/src/lib.rs) asks
`title_media::served` before the title skip. One atomic load when nothing is set.

| The title's | RomFS path | Opened by | What is served |
|---|---|---|---|
| video | `Event/Movie/Dm_Title_0005.webm` | `MovieOperateThread`, once, as the title starts its movie (after the mods start) | the mod's WebM as it is, checked by `api::movies::check` (from its header: DocType `webm`, its picture's track `V_AV1`, 8-bit 4:2:0, 16:9, at most 1920x1080) |
| music | `Sound/Resource/Stream/Dm_Title_0005.bwav` | the audio thread, beside the movie | the mod's Ogg/WAV made the game's stream (Opus here, `bwav::opus::write`; DSP-ADPCM `bwav::from_sound`), cached in `modcache/title-screen/` |

The game's movie (probed 2026-11-30): WebM, AV1 Main 8-bit 4:2:0 1920x1080, 60/1 CFR, limited range, BT.709 primaries
and matrix, sRGB transfer, no audio, a keyframe every 321 frames, 99.1 s. The host's `nn_video.c` decodes it (dav1d).

**The music.** The title's stream is 6 channels (pans 0 to 5) of Opus, 48 kHz, 98.6 s, not looping; its first 49152
samples (`title_media::MUSIC_PREFETCH`, silent) are a prefetch in `Sound/Resource/Event_Dm_Title_0005.bars.zs`. The
game plays the prefetch from the archive, then the rest from the stream, so a made stream keeps the prefetch's channel
table: `title_media::make_music` encodes the mod's left and right with the game's own libopus (`host_sys::opus`) on
the channels of pan 0 and 1, the others silent, each at its place in the game's file (`bwav::opus::write`), and the
music starts after the silent prefetch. A game whose title stream is DSP-ADPCM gets `bwav::from_sound`'s. The player's
side is docs/modding/title-menu.md#music.
