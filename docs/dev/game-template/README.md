# GAME_ID

The package of one game. [`game.toml`](game.toml) alone is a whole one: the game is then named and supported, with its
switches, its buttons' names and the settings it has ([the keys](../README.md)). The rest is optional. Take a file when the
game needs what it adds, and leave out of this page what the package has not.

| File | What it adds |
|---|---|
| `game.toml` | Needed. The game's name, its builds and versions, what its dump must hold, its switches, names and keys |
| [`sites.toml`](sites.toml) | Places in the game's code, for `src/` to change what it does there: a frame rate, an aspect ratio |
| [`src/lib.rs`](src/lib.rs) | The game's own code: `CODE` names each site's callback. Needs `sites.toml` for any that is at a site |
| `shaders.txt` | Its shader programs the renderer does something for, as its own upscale |
| `mods/<name>/` | Settings and menu pages of its own |
| `texts.toml` | A PC's wording for its texts that name the console |
| `prompts/` | The player's buttons in the game's own menus |
| `tools/play.toml` | The way to its title, menu and play, for `dev.py look` and `dev.py smoke` |
| `README.md` | This page: what the package does, for who works on it next |

[`games/README.md`](../README.md) has every file a package may have.

## Used by / uses

The build finds the folder: nothing else in the tree names this game. Its sites, code and mods are in its builds alone, so in
another game nothing here runs.

## Tests

```
longshot-builder dev package games/GAME_ID
cargo test -p games -p game-code -p sites
```
