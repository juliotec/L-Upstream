# game-api

What the mod API asks of a game. The API's services (`api`) are every game's; what is behind some of them is one game's
code: where its map screens are, how its navmesh is asked. This crate is the line between the two: `api` calls the traits
here, a game's code implements them, and neither knows the other.

## Main parts

- `GameParts`: the running game's parts, one trait object each. Its default is a game with none of them.
- `GameParts::has`: whether this build of the game has an API feature (`"nav.path"`). A mod's `has()`, its manifest's
  `requires` and every call answer by it, so what a game does not name there reads as not available.
- A module a part, its trait with the plain types and limits its calls speak in: `actors::ActorsGame`,
  `camera::CameraGame` and so on. Every call has a body that does nothing, so a game writes only what it has.

A call is made once for a service's call or a frame, never once for each object of the game: a list is one call.

**A new part**: a module here with its trait and types, a field of `GameParts`, and in the game's code its
implementation, given in its `GameCode::parts` ([`game-code`](../game-code/README.md)), and its features in `has`.

## Used by / uses

Used by `api`, `script`, `game-code`, and the games' code. Uses `game-sites` for its `MainThread`.

## Tests

`cargo test -p game-api`. What a game answers is tested with the game's code, what a service makes of it in `api`.
