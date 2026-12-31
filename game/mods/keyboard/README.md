# Keyboard (`system/keyboard`)

The console's software keyboard, in every game: when a game asks for a text (`nn::swkbd`: a name, a search), this window
opens over it with the game's own words, a field and keys. A controller, the mouse and a real keyboard all work it, and
the game gets none of their presses while it is up. [The input docs](../../../docs/dev/reference/input.md#the-software-keyboard)
say how a game's question gets here and what answers it with no player.

- `src/main.tsx`: the window, from the game's question (`longshot/keyboard-host`); the keys are the kit's `ScreenKeyboard`,
  the field its `TextInput` with `takesTyping`. `src/view.ts`: its texts (pure).
- `test/`: its tests, `Longshot.exe mod test game/mods/keyboard` (also run by `cargo test -p modtool`).
