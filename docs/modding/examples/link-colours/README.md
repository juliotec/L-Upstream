# Link Colours

A colour of your own for Link's Kokiri, Goron and Zora tunics, the hoods' trim, his leather (belts, strap, pouch,
bracers, boots), his hair, the Master Sword's hilt and scabbard, the Kokiri Sword's hilt, the Deku Shield's
spiral, the Hylian Shield's field and crest, the Mirror Shield, the Fairy Bow (its limbs, its grip and wraps), its
arrow, the Hookshot and Longshot, the Megaton Hammer, the Iron and Hover Boots, the Lens of Truth and the eight masks, from this mod's settings in the Mods tab: switch a
part's "my colour" on and pick its colour. Off, the game's own colour shows again. The colour goes on before the game's lighting, so the shading, shadows and fog stay.

Under **Mods → Link Colours → Its page**, press **Randomize colours** to fill all the colour fields with fresh
`#rrggbb` values. Enabled parts update immediately. Disabled parts keep their new colours for when you switch them on.

Switch **Cycle colours** on and every part fades smoothly from colour to random colour, a new one every 2 seconds, switched on or not. The cycle's colours
go to the library only, not into the settings: switch it off and your own colours (or the game's) come back. A part the player has set in the built-in menu (Insert → Gameplay → Tunic colours) keeps that pick: it wins over the cycle too.

- The button uses `ui.settings`. The mod calls the built-in library `system/tunic-colours`
  (`dependencies = ["system/tunic-colours"]`), `setColour(part, "#rrggbb")` and `setColour(part, null)`
  ([Colouring Link](../../gfx.md#colouring-link)).
- The built-in menu's rows (Insert → Gameplay → Tunic colours) win over a mod's colour: leave them at Original.
- The Goron and Zora tunics, the hood trim, the Master Sword, the Hylian and Mirror Shields and the items are the adult's. The
  Kokiri hood's trim takes the tunic's colour until it has its own. The first colour of a part can take a moment while
  the renderer builds its shader (again when another part of the same material is first coloured).

## Testing

```sh
Longshot.exe mod test docs/modding/examples/link-colours
```
