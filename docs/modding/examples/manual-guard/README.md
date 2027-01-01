# Manual Guard

The target button locks on with the shield down and no weapon drawn for it, and a key of the mod's own raises the guard:
G, held together with the target button.

What it shows:

- `player.blockLockOnGuard()` ([Actors](../../actors.md#a-lock-on-without-the-guard)): the guard the game gives Link at a
  lock-on taken away, with the block's `setGuard(true)` and `setGuard(false)` as the mod's switch for it;
- an action (the keybind setting `guard`) for the key.

Its tests are in [test/guard.test.ts](test/guard.test.ts). Run them from the root of a Longshot checkout:

```sh
Longshot.exe mod test docs/modding/examples/manual-guard
```

Permission: `state.write` (the block).
