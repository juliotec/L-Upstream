# Cutscene

Two cutscenes of the mod's own ([Cutscenes](../../cinematics.md)). The first time Link enters Kokiri Forest, the camera
looks over it. The first withered Deku Baba he defeats there leaves a lantern that rises, turning, with a chime.
**F7** (until the player changes it) plays the lantern again in front of Link.

What it shows:

- **a scene of shots** ([data/scenes/lookout](data/scenes/lookout/scene.json)): three views, the second glided to, started
  by entering a map;
- **a cinematic** ([data/scenes/lantern](data/scenes/lantern/cinematic.json)): a moving camera, a prop and a sound, played
  around the enemy whose death starts it (`"origin": "enemy"`), its body hidden (`"hide": true`);
- **a folder added in one call** (`scenes.addFolder`), each scene saying itself what starts it;
- **a scene played from code** (`scenes.play`), where the code says, and `done` telling how it ended.

Each plays once in a playthrough, kept in the mod's own `save` store, and the player skips it with Plus.

```sh
Longshot.exe mod test docs/modding/examples/cutscene
```

Permissions: `state.read` (the map Link is in), `camera.write` and `input.write` (the view, and the controller kept from the
game), `storage` (each scene once), `actors.read` and `actors.write` (where Link is, the death, the body hidden), `gfx.world` (the
lantern), `audio` (the chime).

The lantern and the chime were made for this example with a script (boxes and prisms with plain colours; three sines fading
out): nothing in them comes from the game.
