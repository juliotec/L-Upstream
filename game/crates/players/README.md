# players

Which controller is whose, in a game that takes several players on one screen. [`src/lib.rs`](src/lib.rs) has the rules;
what they mean for a player is in [the input docs](../../../docs/dev/reference/input.md#several-players).

Used by `longshot-game` (`src/players.rs`: the pads' poll, the game's calls, the Players page). Uses nothing.

```
cargo test -p players
```
