# game-code

The games' own code. Each package with a `games/<id>/src/lib.rs` is a module here, found by `build.rs`: a game is added by
its folder alone, and nothing else in the tree names it.

## Main parts

- `GameCode` (`src/lib.rs`): what a game's code gives, as its `CODE`: the callbacks at its hook sites, the picture's size at
  the start, the skip of its title, the file it opens in place of a mod's, each present, its rules for the controller, what the mod API reaches of it ([`game-api`](../game-api/README.md)), and the services of its
  [own part of that API](../../../docs/modding/api-schema.md#a-games-own-part). A part it does not have is `GameCode::NONE`'s.
- `sites()`, `picture()`, `skip_title()`, `romfs()`, `presented()`, `pad()`, `parts()`, `services()`: the calls into them;
  `testing()` (feature `fake`): what a mod's test asks of the game's own.
- `PadRead` (`src/pad.rs`): one read of the controller, as the rules see it.

## Used by / uses

Used by `longshot-game` and `modtool` (its fake game). Uses `games` (which game runs), `game-api`, `api`,
and, for the games' code, `content`, `game-core`, `game-sites`, `guest`, `host-sys`,
`progress`, `debug-progress` and the system mods of its package its code calls.

## Tests

```
cargo test -p game-code
```

The games' own tests run with it.
