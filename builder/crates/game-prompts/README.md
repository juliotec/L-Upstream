# game-prompts

The games' own button prompts: which of a game's files show buttons, and how the player's controller's are put in them. Each
package with a `games/<id>/prompts/src/lib.rs` is a module here, found by `build.rs`: a game is added by its folder alone,
and nothing else in the tree names it.

## Main parts

- `of(id)`: the prompts of the game with that package. A game with none keeps its own icons.
- [`examples/prompts.rs`](examples/prompts.rs): one game's prompts made alone, to compare with another build's or to draw a
  picture by hand.

## Used by / uses

Used by `build-driver`, and by `game-core`'s tests. Uses `build-assets` (the icon font, the controllers' icons, the
buttons of a game that draws them from pictures, the textures' and layouts' formats), `build-base` and `build-core`.

## Tests

```
cargo test -p game-prompts
```

The packages' own tests run with it.
