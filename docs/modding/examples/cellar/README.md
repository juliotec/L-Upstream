# Cellar

A map built in Blender, with no code: one room of stone with a wooden stage, a shelf, a torch, a pot, a lamp, the stairs Link
arrives by and the way out. [Build it in Blender](../../content.md#build-it-in-blender) says how a scene is made.

- `maps/cellar.blend` is the scene. Its torch and its pot are stand-ins: empties with the actor's name as a property.
- `maps/cellar.json` is the map, and all the game reads of it, with the files in `maps/cellar/`. `Longshot.exe mod map
  maps/cellar.blend` writes them again. Nothing in them is the game's: the look is plain colours, and the names of its actors are names.
- Three things in the JSON are written by hand, and an export leaves them: `id`, `like` (the game's map whose light and rules
  it has), and the entrance `Yard`, in adult Link's Kakariko, where the cellar's exit leads.
- `mod.toml` asks for `content.add`, and names no script. `saves = "separate"` gives it
  [saves of its own](../../storage.md#a-mods-own-save-folder), so a save made in the cellar is never among the player's. [`test/cellar.test.ts`](test/cellar.test.ts) is only for who changes the
  example: no package has it.

To see it: turn the mod on and begin a new game (it has its own saves), then pick **Cellar** under Places from mods in the Cheats tab's Teleport list; walk into the wall behind him
to come out in Kakariko. Go as adult Link (**Switch age** in the Cheats tab, before the teleport): the yard is in his Kakariko alone, so a child stays in the cellar until he teleports out.

```sh
Longshot.exe mod test docs/modding/examples/cellar
```
