# games/oot

The package of one game. What it says of the game is in [`game.toml`](game.toml) ([the keys, and what a package may
hold](../README.md)). It is the default one: the game whose mods, settings and texts the tools and tests take when no
game runs.

## Main parts

- [`sites.toml`](sites.toml): its hook sites, named locations and data rules' values
  ([the format](../../docs/dev/reference/hooks.md)). What runs at them is in `crates/game-core`.
- [`crates/`](crates): its own crates, which no other game runs:
  - `game-core`: the game, typed: addresses, structs, game calls, game services, the core fixes;
  - [`cloth`](crates/cloth/README.md): the Havok cloth on host kernels (`HOS_NATIVE_CLOTH`);
  - [`occ-raster`](crates/occ-raster/README.md): the software occlusion rasterizer and Hi-Z pyramid on host code
    (`HOS_NATIVE_OCC_RASTER`);
  - `progress`: the Progress catalogue, and what each of its lines asks of the save;
  - `debug-progress`: the Debug progress pages' groups.

  The game side still names them in places: [`game_uses.rs`](../../tests/repo/tests/game_uses.rs) counts how many, and
  the counts only go down.
- [`src/lib.rs`](src/lib.rs): what the game side calls: the parts of the mod API it implements
  ([`game-api`](../../game/crates/game-api/README.md)).
- [`mods/`](mods): the 27 system mods that are for this game alone. The others are in [`game/mods/`](../../game/mods).
- [`prompts/`](prompts/README.md): the button prompts of other controllers: its icon font, and its textures and layouts that
  show buttons.
- [`pipeline_states/`](pipeline_states/README.md): the pipeline state lists its builds ship.
- [`saves/`](saves/README.md) and [`routes/`](routes/README.md): what the tools and tests start from and play.
- [`tools/`](tools): how the developer tools play it: the scenes, the parity gates' scenario, the pipeline tour's route.
- `guest.profile.xz`: below.

## guest.profile.xz: the lifted game code's

The guest profile (docs/dev/reference/builder.md, "The guest profile"): how often each of the game's functions, blocks
and conditional branches ran, keyed by the function's entry and its code's hash, so a function whose code changed
since (a game update, an ExeFS patch) takes none of its counts. Every build lifts with it: branch weights, the hottest
functions in `lifted_hot_*` units at `-O2`, the ones it never saw run in `lifted_cold_*` units at `-O1`. Its text is
`longshot-guest-profile 1 build <the game's main module's build id>`, then `f <entry> <code hash> <entries>`,
`b <block> <count>` and `t <block> <taken count>` lines: addresses, hashes and counts only (each line checked against
that form when committed). xz -9e: 3.4 MB, 16.3 MB of text; the lift and `longshot-builder dev profile --into` read it as it
is. How to record it again: docs/dev/reference/build.md, "Record the guest profile".

Recorded: 84,695 of the game's 294,510 functions ran in at least one of:

1. 2026-11-23, the new builder (`longshot-builder build --guest-profile generate`, #2286 at 851ee3f6), NVIDIA GeForce
   RTX 3090, Linux, Ryzen 9 7900X, headless: the six scenes of the old hot list, dev.py ab's hyrule-field,
   hyrule-field-adult, market, kakariko, deku-tree and fire-temple, each from the Kokiri start save, the counters
   cleared once in play, then the teleport and 90 s in the scene. 43,333 functions ran.
2. 2026-11-22, the same PC, an earlier build of the new lifter: the same six scenes, boot and loading included. 71,601
   functions ran; every one still matches this build's code.
3. 2026-12-18, main 2843429f (`longshot-builder dev runtime --guest-profile generate`), AMD Radeon RX 9070 XT (driver
   26.12.1), Windows 11, Ryzen 7 5700X3D, 1280x720: a scripted walk through the Debug tab's teleport places, 31 as
   child and 32 as adult (the fields, the towns and each dungeon from its entrance), in seven starts from a save in
   the Market, the counters cleared once in play; in each place 600 frames standing, then three walks with a turn of
   the camera after each. 57,918 functions ran, 13,035 of them in neither recording before.

Of recordings 1 and 2's functions, 212 no longer matched the code the lift reads on main 2843429f (0.66 % of their
counts; 14 of them among the 1,441 hottest). The walk ran 81 of them, which have its counts alone now; the other 131
keep counts that no build uses (0.004 % of all counts).

- Measured with it, the never-run functions at `-O0` then: a first build 124 s against 183 s with them at `-O1` (all
  24 threads); in ten areas, seven of them not in the recording, fps, 1 % lows and the game's CPU time a frame the same
  within 1 %. They are built at `-O1` since, in a form that is cheaper to compile
  (docs/dev/reference/build.md, "Build times").
- Measured with recording 3 added, against recordings 1 and 2 alone (main 2843429f, the PC of recording 3, 1280x720,
  frame rate uncapped, three alternating pairs of 20 s with the camera turning): in the Market fps 103.2 to 104.3,
  106.7 to 109.9 and 104.1 to 104.8, the game's CPU time a frame -4.0, -2.2 and +3.2 %; in the Lost Woods, which
  recordings 1 and 2 did not reach, fps 165.0 to 165.7, 160.6 to 165.1 and 162.5 to 166.2, CPU time +5.0, -5.2 and
  -4.1 %. Within the runs' spread, but for the Lost Woods' fps. In each of the walk's seven starts, 0.8 to 1.0 % of
  the counted blocks ran in functions recordings 1 and 2 never saw and 7.5 to 8.8 % outside their 1,430 hottest
  functions; with recording 3 the hottest are 1,661, the lifted units 402 for 386, and the executable 437.3 MB for
  436.9 MB.
- Not yet: Lake Hylia, and what a walk does not do: fights and bosses, cutscenes, the menus, houses and shops, a
  dungeon past its entrance. Code a recording never ran is built as never-run code (`-O1`, apart from the code
  that runs) until a recording covers it.
