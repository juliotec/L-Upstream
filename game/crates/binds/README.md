# binds

The controls' bindings: which gamepad inputs and keys press each control, and the rules they change by (the defaults,
what a rebind takes from the other controls, Sprint's layout, the Layout presets, the Keyboard layouts, Reset), with each
button slot's rule (Hold and button combos). It reads no file and depends on nothing; the one state it keeps is the
host's presses, read by read ([`press`](src/press.rs)), which the game holds for it.

## Main parts

- [`src/lib.rs`](src/lib.rs): `Table` (the bindings and what Sprint's layout moved), `Slots` (what the host copies),
  `Rule` (a slot's modifier and Hold), `NAMES` (the controls by number, as in their settings and lines).
- [`src/press.rs`](src/press.rs): `Press`, a set's presses as the host reads them: chords, Holds and the plain
  press that waits for its release, by the game's clock.

## Used by / uses

Used by `longshot-game` (it keeps the table beside the settings and hands the host a copy) and `host-sys` (the controls'
names). Uses no other crate.

## Tests

```
cargo test -p binds
```
