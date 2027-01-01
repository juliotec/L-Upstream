# Walk Check

Press G and the ground around Link is walked by the game's own collision and drawn over the scene: green where he can walk,
yellow where something solid is in the way or the ground is too steep to stand on, red where the ground ends. He walks slopes of up to 60 degrees and climbs ledges
of up to 2.2 m, as he does in the [stage's own check](../../content.md#your-maps-ground-checked-as-it-is-made). A yellow mark
with nothing drawn at it is a face your collision's model has and the picture has not; a red one in the middle of a floor is a
gap in the collision. It reaches 10 m around him: walk on and press it again for more. G again clears it.

It shows what the game's casts meet, and that is not all that stops Link: the game's own invisible walls (at a map's edge,
before a door that a story holds shut) answer no ray, so green may go through one. For whoever makes a [map](../../content.md#maps).

What it shows:

- `cast` (an upright capsule) and `ray` of `longshot/world`, asked in batches with `Promise.all` inside the 64 a frame a mod
  has, and a check that stops when another starts, the map changes, it is cleared or the game is paused;
- shapes of the world layer (`gfx.world.line`), released together;
- a key of the mod's own (`[[settings]]`, `keybind`; `action` of `longshot/input`), and `has()` for a build that casts nothing.

Its permissions: `state.read` for Link and the casts, `input.read` for the key, `gfx.world` for the lines.

Its tests ([test/walk.test.ts](test/walk.test.ts)) run over the fake game, which has no collision: what is drawn over a real
ground is a game run's to show, which is yet to be made: on one PC, press G on a map with a floor, a wall and an open edge
(green, yellow and red), then G again, and change maps, each clearing it.

```sh
Longshot.exe mod test docs/modding/examples/walk-check
```
