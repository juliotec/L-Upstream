# Players (`system/players`)

The Players page of the Insert menu's Controls tab, in the games several can play on one screen (a package's `players`,
[`games/README.md`](../../../games/README.md)): which controller plays for whom. The game's
rules are [`game/crates/players`](../../crates/players)'; [the input docs](../../../docs/dev/reference/input.md#several-players)
say what they are. The mod does not load in a game for one.

- `src/main.tsx`: the page, in the menu's slot `players`; `src/view.ts`: its texts (pure). Its event `asked` has the menu
  show the page when the game asks for controllers, its event `controls` (`{ player }`) a player's own page of the menu's.
- `test/`: its tests, `Longshot.exe mod test game/mods/players` (also run by `cargo test -p modtool`).
