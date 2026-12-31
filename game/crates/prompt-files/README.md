# prompt-files

The button prompts' part on the game side that every game has: the game's files served with other buttons in them, and the
same files changed where the game keeps them, so a new controller or binding shows at once. It names no game: a game's package
says which of its files show buttons (`games/<id>/prompts/`), and the builder makes what is shown from the player's own files.

## Main parts

- `base`: what the builder kept of a game's file (`prompts/<file>.base`: the game's bytes under all that may be written), and
  the file patched as it streams out of the RomFS. A file that is not the one the build saw is served as it is.
- `region`: a file in the game's memory. A change puts the game's bytes back, then writes the new ones, and tells the
  renderer. `Data` knows the memory pool over a texture file by bytes nothing writes.
- `pictures`: a game that draws its buttons from pictures: an icon sheet (a `.bffnt`), or pictures with a button in them.
  Which cell shows which control, and every face's icons, are the builder's
  ([`build_assets::prompts::pictures`](../../../builder/crates/build-assets/src/prompts/pictures.rs)); here each cell gets
  the icon of the input its control is on. A picture of the controller itself
  ([`build_assets::prompts::guide`](../../../builder/crates/build-assets/src/prompts/guide.rs)) comes in layers of blocks: the
  face's controller, then for each label the line and the lit control of the input it is on. The files' format is at the head
  of the module.

The host decides the face and reads the controls (`host/prompts.c`: `pictures()`), and calls in here through `game.h`
(`longshot-game/src/prompts.rs`).

## Rules

- A cell whose game picture is right already (the Switch's face with the default controls, the D-pad on any controller) is
  not written.
- A control on no input, or on one the face has no icon for, keeps the game's picture. In a picture of the controller its
  label has no line.
- Nothing is written outside the memory found, and nothing after the game let it go.

## Used by / uses

Used by `longshot-game` and Ocarina's `sysmod-prompts` (its textures and layouts are its own, over `base` and `region`). Uses
`guest` and `host-sys`.

## Tests

```
cargo test -p prompt-files
```

They read files the builder's code makes from a synthetic icon sheet, so the two sides of the format are checked together.
