# Longshot's grass

The game's simulated grass, made and drawn denser and farther than the game does it, as the grass settings say (system/graphics,
the `sim_turf_actor_*` rows). It is this package's [own rendering](../../../docs/dev/reference/game-renderer.md), and the only
code that knows how the game's grass works.

The game lists the blades in reach of the camera, each a tile and a patch of the ground with a place in it (`grass-list` in
[`shaders.txt`](../shaders.txt)), sorts that list into two pools of records, one a blade, with the wind in them (`grass-pools`),
and draws each pool with a few mesh programs. With the setting on Longshot:

1. The game's list is left out (`lib.rs`, `found`).
2. Right before the game sorts it, [`population.comp`](shaders/population.comp) fills it from the game's own atlas of patches:
   the blades of each ring round the player counted, the rings that fit given their places, the blades written.
   [`population.rs`](src/population.rs) has the numbers it runs on, [`terrain.rs`](src/terrain.rs) finds the atlas.
3. The game sorts and draws it with its own programs, through variants that have
   [more room](../../../docs/dev/reference/game-renderer.md#lists-with-more-room) than its lists do. In between, the blades
   of the last sixth of the reach and those a patch has just got are cut shorter, so that each grows out of the ground as
   the player comes nearer.
4. What the GPU counted comes back some frames later: the lists get room for every blade, and the fade grows steeper while the
   pools' draws would be more than the device runs, a little each frame.

An upscaler needs each blade's own motion, whoever filled the pools: [`motion.rs`](src/motion.rs) finds each blade near the camera
again by its root and draws it into the motion image.

## To try things

`RX_VK_GAME_RENDERER=` and:

| Word | What it does |
|---|---|
| `0` | Nothing of this runs: the game's own grass, with the camera's motion |
| `motion=<reach>` | Blades within so many units of the camera get their own motion (unset: 20) |
| `motion=all`, `motion=0` | Every blade does, none does |
| `clear` | The motion's tables are cleared and the blades counted in each frame, as before their slots said which frame they are of |
| `motion=show` | Each pixel drawn gets one fixed motion: with `RX_VK_DLSS_DEBUG=motion`, a picture of what is drawn |

## Tests

`cargo test -p game-renderers` runs [`src/tests.rs`](src/tests.rs), what the package asks of the renderer; `tests/test.py renderer
-R grass_` the shaders' functions, compiled as C++ ([`tests/`](tests)).
