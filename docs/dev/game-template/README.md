# GAME_ID

The package of one game, and its own code: what runs on its own hook sites ([`sites.toml`](sites.toml)). What the
package says of the game is in [`game.toml`](game.toml) ([the keys](../README.md)).

## Main parts

- `CODE` (`src/lib.rs`): each site's callback by name.

## Used by / uses

A module of [`game-code`](../../game/crates/game-code/README.md), found by its folder: nothing else in the tree names this
game. The sites are placed only in its builds, so in another game nothing here runs.

## Tests

```
cargo test -p game-code
```
