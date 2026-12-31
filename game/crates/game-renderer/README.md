# game-renderer

What a game's own rendering (`games/<id>/renderer/`) is written with: when the renderer calls it, and what it may ask for.
[The page for whoever writes one](../../../docs/dev/reference/game-renderer.md) has the moments, the services and an example.

## Main parts

- `GameRenderer`, `Package`, `Shader` (`src/lib.rs`): what a package gives.
- `Work`, `Buffer`, `Own`, `Read`: what it asks of the renderer.
- `table()` (`src/table.rs`): a package as the C table the renderer calls. `ffi` is `gpu/vk/game_renderer.h`, field for field.
- `fake` (the feature `fake`): a renderer that notes what it is asked, for a package's tests.

## Used by / uses

Used by `game-renderers` and the packages in it. Uses nothing: it can be linked wherever the renderer runs.

## Tests

```
cargo test -p game-renderer
```
