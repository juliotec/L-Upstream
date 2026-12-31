# Tunic Cycle

Link's Kokiri tunic turns through red, blue, gold, violet and white, two seconds each, from a key (F9, the keybind
setting "Start or stop the cycle"); the key again gives the game's green back. The colour is put on before the game's
lighting, on the tunic's green cloth only, so its shading, the brown leather beside it, shadows and fog stay as they were.

- `input.read` for the key, `state.read` for `after`'s play time. The colour is a call to the library
  `system/tunic-colours` (`dependencies = ["system/tunic-colours"]`): `setColour("kokiri_tunic", "#dc1634")`, and
  `setColour("kokiri_tunic", null)` to stop. The mod holds no `gfx` permission and no program key: the library keeps
  the renderer's programs and the parts' bands ([Colouring Link](../../gfx.md#colouring-link)).
- The player's own pick (Insert → Gameplay → Tunic colours → Kokiri tunic) wins over a mod's colour; leave it at
  Original to see this one.
- The first colour can pause the game for a moment: a draw waits for its tinted shader the first time.

The library itself, and the hooks under it: [program hooks](../../gfx.md#program-hooks).

## Testing

```sh
Longshot.exe mod test docs/modding/examples/tunic-cycle
```
