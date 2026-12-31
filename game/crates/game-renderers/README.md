# game-renderers

The games' own rendering. Each package with a `games/<id>/renderer/src/lib.rs` is a module here, found by `build.rs`, its
shaders beside it: a game is added by its folder alone, and nothing else in the tree names it.

## Main parts

- `of(id)`: the rendering of the game with that package, as the renderer takes it.
- `example/`: the example of [the page about it](../../../docs/dev/reference/game-renderer.md), built by its test alone.

## Used by / uses

Used by `longshot-game`, which hands it to the renderer. Uses `game-renderer`, and `gen-shaders` to build.

## Tests

```
cargo test -p game-renderers
```

The packages' own tests run with it.
