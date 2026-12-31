# step-blend

What to draw between two steps of a game that advances in fixed ones: a game of 60 steps a second shown at 144 has
frames with no step of their own, and here each gets the poses between the last two. It knows no game and no guest memory:
a game's code (`games/<id>/src/`) finds the place each pose goes from the game's state to what is drawn, asks here what to
draw, and hands that to the draw. It never writes a blended pose back to the game's state.

## Main parts

- `Frame`: which step a frame shows (a count) and how far it is from the step before to that one, 0 to 1.
- `Pose`, `blend`: an object's or a bone's matrix, its three axes then its place, and the one between two. A turning axis
  keeps its length; one that turned too far in a step to say which way (a spinning wheel) is the newer step's.
- `Track`: one thing's state at the last two steps, taken once a step, and whether it is `moving`: there is something
  between the two to show. Not when it is first seen, did not change, was not drawn in the step before, or moved
  farther than its owner says a step can (a respawn, a warp, a cut).
- `Poses`: the tracks of many objects, by a key, from any number of threads.

## Costs

An object's poses are read once a step, and the first of them in the step's other frames. A draw takes its shard's lock,
one of 64: an object is drawn by one thread, so two meet there only by chance. Nothing is allocated once the objects of a
scene have been drawn; those no longer drawn are let go (`Poses::sweep`).

## Used by / uses

Used by the games' code (`game-code`'s modules). No dependencies.

## Tests

```
cargo test -p step-blend
```
