# Cutscenes: `longshot/cinematics`

A cutscene of your own in the game: the camera and the controller are taken from the player for a few seconds, then
given back. You write it as a file, a **scene**, and say what starts it: a flag, Link entering a map, an enemy's
death, a hit, an item, a chest, a song. Or you play it from your code and wait for its end.

```ts
import { scenes } from "longshot/cinematics";

await scenes.addFolder("data/scenes");            // every data/scenes/<id>/scene.json, each played as its "starts" comes

const run = await scenes.play("data/scenes/bell/scene.json");
const { end } = await run.done;                   // "finished", "skipped" or "stopped": everything is given back by then
```

```json
{
  "format": "scene/1",
  "id": "bell",
  "map": "KokiriForest_Child",
  "starts": { "flag": "HaveTalked.Npc_Kokiri_012_Child" },
  "near": { "at": [-11.5, 110.3, -1.7], "within": 15 },
  "shots": [
    { "for": 1.4, "eye": [-7.5, 112.6, 2.6], "look": [-11.5, 111, -1.7], "glide": true },
    { "for": 2.6, "eye": [-9.6, 111.6, 0.4], "look": [-11.5, 111.1, -1.7], "npc": "Npc_Kokiri_012_Child", "play": "Talk" }
  ]
}
```

The module runs in your mod: your files, your permissions, your save. No other mod has to be installed. The example is
[cutscene](examples/cutscene): a scene of shots, and a cinematic with a prop and a sound.

> **Preview.** This module is new, and may still change.

## A mod that is only scenes

You need no code but one line. Put each scene in a folder of its own under `data/scenes`, and make this the whole of
your entry:

```ts
// src/main.ts
import { scenes } from "longshot/cinematics";

await scenes.addFolder("data/scenes");
```

`mod.toml` asks for what your scenes do ([Permissions](#permissions)):

```toml
runtime = "js"
entry = "src/main.ts"
permissions = ["state.read", "storage", "camera.write", "input.write", "actors.read", "actors.animate"]
```

A new scene is then a new folder: nothing else changes.

## In code

| Call | What it does |
|---|---|
| `scenes.add(scene, options?)` | Adds one scene, by its file's path or as data (`{ scene, cinematic?, folder? }`). It plays each time what starts it comes, until its `remove()` (or the end of a `using` block): one playing then ends there |
| `scenes.addFolder(folder, options?)` | Adds every `<folder>/<id>/scene.json`. A file with a fault is left out, said in the log, and the others are added |
| `scenes.play(scene, options?)` | Plays one now, or a list of them as one: the camera stays yours from the first to the last, and one skip ends them all. Gives `{ length, done, stop() }`. The scene needs no `starts` |

A scene made in code is the same data as a file's, and may say what starts it:

```ts
await scenes.add({
  scene: {
    format: "scene/1",
    id: "lookout",
    map: "KokiriForest_Child",
    starts: { enter: true },
    shots: [{ for: 3, eye: [-33, 121.5, 6], look: [0, 111, 0] }],
  },
});
```

A path is one of your mod's files, as `longshot/files` takes it. **With `anchor = "data"` in your `mod.toml`, paths
start inside `data`**: write `scenes.addFolder("scenes")`.

A fault in a file rejects with an `ArgumentError` that names the file, the field and why. A scene that does what your
mod may not do rejects with a `PermissionError` naming the permission and what for.

### Options

All may be left out. `add`, `addFolder` and `play` take the same ones.

| Option | What it is for |
|---|---|
| `actor: (name) => key \| null` | Your own characters: the actor a name in a scene means now, by its key. It is asked at each shot, so a character made again is found again. `null`: not there now. `undefined`: not a name of yours, so one of the game's characters by its actor's name |
| `flags: { ready?, get, set }` | Your own flags (`:BellRung`), when you keep them yourself. Left out, the module keeps them with the playthrough in your `save` store. No scene plays while `ready()` is false |
| `places` | Your own places in the game's maps ([below](#places)), a list or a function |
| `mesh: (item) => path` | The glTF file for a name a cinematic's prop has; left out, `<item>.glb` beside the cinematic |
| `look: (item, want) => void` | What a cinematic's `look` events ask of something you draw |
| `skip: (id) => boolean` | A scene to leave out: its flags are set as at its end, and nothing is shown |
| `at: { at, face? }` | `play` only: where the enemy is, for a scene with `"origin": "enemy"` |

### One at a time

One scene of your mod plays at a time; the others wait for it. A scene also waits, and says so once in the log:

- while the game is not in play (a menu, a load, a cutscene or a talk of its own), and for one second after it: a map's
  own arrival event goes first. No scene plays behind a loading screen;
- while another mod holds the camera or the controller (the claims `camera` and `input.pad`). **Do not name those two in
  your manifest's `claims`** for this: a mod that does keeps every other mod's scenes waiting for as long as it runs.

The pause menu holds a scene where it is. A map load ends it. Another save loaded ends it too, and stops the runs of
`scenes.play` still waiting. A mod without `storage` isn't told of another save, so there every map load stops them, a
door's too, and they don't come back by themselves: their `done` says `stopped`, and your mod plays them again if it
still wants them. A scene that a flag starts isn't lost: it plays once Link is in its map with the flag still set.

**The player can skip it**: Plus while it plays, and Debug > Skip cinematics ends it after 0.75 s, as it does the game's
own. A skipped scene leaves everything as its end would: its flags, and where it puts Link. For a list, that is the end
of the last one.
`"skippable": false` is for a scene the player must see.

## A scene's file: `scene/1`

| Field | What | Left out |
|---|---|---|
| `format` | `"scene/1"` | required |
| `id` | Lowercase words joined by `-`, at most 32 characters; each once in your mod | required |
| `map` | Where it plays: a game map by its name (`KokiriForest_Child`), one you made with `map()` (`:Hollow`), or a [place](#places) (`old-mill`). Its points are metres of that map, y up | any map, for a scene with no point of a map in it |
| `starts` | [What starts it](#what-starts-it) | only `scenes.play` plays it |
| `while` | A flag that must be set too | none |
| `near` | `{ "at": [x, y, z], "within": metres }`: Link must be there | anywhere in the map |
| `once` | `true`: once in a playthrough. `false`: each time what starts it comes again | `true` |
| `seen` | Your flag set once it has played (`:id`), for `once`; a play from code sets it too | `Seen` and the id (`bell-rung`: `:SeenBellRung`) |
| `after` | Seconds to wait first, 0 to 10 | 0 |
| `shots` or `cinematic` | What is shown: one of the two | required |
| `origin` | With `cinematic`: where it plays and how it is turned, `{ "at": [x, y, z], "face": degrees }` (0 faces +z). Or `"enemy"`: around the enemy that starts it | |
| `skippable` | `false`: the player cannot skip it | `true` |
| `skips`, `ends` | [The game's own cutscenes](#the-games-own-cutscenes) it replaces | none |

### What starts it

`starts` is an object with one of these:

| `starts` | It starts |
|---|---|
| `{ "flag": "HaveTalked.Npc_Bell" }` | Once that flag is set: one of the game's ([flag names](flag-names.md)), another mod's content flag (`owner/name:Rung`), or your own (`:BellRung`). With `"value": 3`, once it reaches 3 |
| `{ "enter": true }` | As Link enters its map (or its place, or comes `near`) |
| `{ "death": "Enemy_Octorok" }` | As such an enemy dies, by its type or its actor file's name. [More](#an-enemys-death) |
| `{ "life": "Enemy_Octorok", "below": 0.5 }` | As a hit takes such an enemy to half its life or less, a hit that kills it too |
| `{ "item": "Item_Bomb" }` | As Link gets that item, whatever gives it: picked up, in a chest, bought, borrowed, given by a character, an event or a mod, or a song learned. Not an item he only puts back, nor ammunition he has no room for. A rupee picked up or from a chest is told too (`Obj_Rupee_Green`); hearts are not items |
| `{ "check": "KokiriForest/00a1b2c3d4e5f607" }` | As that place is checked: a chest opened, a piece of heart taken. The name is what [`items.checked`](items.md) gives as `location` |
| `{ "song": "sunsSong" }` | As the ocarina recognises that song |

Most of what happens in the game already sets a flag, so `flag` covers an event of the game's that has played
(`HavePlayedEvent.<event>`), a rock broken, a switch pressed or a room cleared. For anything else, set a flag of your
own as it happens.

**After a talk**: `HaveTalked.<character>` is set when the first talk with that character ends (seen in the game with
one character), so the scene plays after it. It stays set, so it tells of the first talk only, and many talks never set
it (Navi's hints, scenes, minigames, some characters'): check yours in the game first.

A flag stays set, so a scene cut short by a map load plays again when Link comes back. A death, a hit, an item, a
place or a song does not come again: cut short, such a scene ends as if it had been skipped, and its flags are set. So
does one still waiting or playing when the player saved, once that save is loaded: your mod's save remembers it, which
needs `storage`. If an update of your mod gave the scene another start or map by then, its flags are left alone: it
plays when its new start comes. A save knows a scene by its `id`, so do not
rename one that players may have in a save.

### Shots

1 to 16, at most 30 seconds together.

| Field | What |
|---|---|
| `for` | Seconds, 0.1 to 10 |
| `eye`, `look` | Where the camera is, and the point it looks at. Left out: the shot before's |
| `glide` | `true`: moves there from the view before, over the shot (the first shot: from the game's own camera). Left out: a cut |
| `npc`, `play` | A character, and the animation state its body plays through the shot. Its name is one of yours (the `actor` option) or a game character's actor name, the nearest to Link within 60 m. At the end it goes back to what it did |
| `to` | Where that character walks over the shot |
| `link` | `{ "at", "face", "play" }`: where Link is put, how he is turned, and the state his body plays |
| `sets` | Your flag set as the shot starts (`:id`) |

A character whose own animation your mod can no longer ask for (it has used its 128 animation names) is left to the
game, said in the log, as nothing could give it back.

While a scene plays a character, every mod can read so: its `directedBy` is your mod's id, unless another mod directs it
already, or yours directs 64
([Telling other mods you direct an actor](actors.md#telling-other-mods-you-direct-an-actor)). A mod that walks its
characters about should leave alone one that has it.

**A talk cannot run inside a scene**: the dialogue box needs the controller, which the scene holds. End the scene, then
start the talk; or start the scene [after the talk](#what-starts-it).

### When a scene does not play

A fault in a file is said as the scene is added, with the file and the field. These are said in the log, once each:

| The log says | Why |
|---|---|
| `<scene>: the game has no flag <name>` | The flag's name is wrong: such a scene never plays, and skips none of the game's cutscenes |
| `<scene> waits: <mod> holds camera` | Another mod has the camera or the controller; the scene plays once it lets go |
| `<scene>: <name> is not here: its <state> not played` | The shot ran without that character: a wrong name, or nobody of that name near Link |
| `<scene>: <name> has no state <state>` | The character is there, and has no animation state of that name |
| `<scene>: :<flag> not set: …` | Your `flags` option threw, or the player took `storage` back. The scene goes on; with `storage` gone, one that comes once ends as if skipped |
| `<scene> could not start …` | What it met, such as your own `camera.override` still on. The scenes after it have their turn, and it is tried again while what starts it holds |
| `<scene> waits: your "places" have no "<id>" now` | Its `map` names a [place](#places) your `places` option does not tell (yet) |
| `<scene> ends: the player took <permission> back` | It needs that permission to play. A scene that comes once ends as if skipped; any other plays again once the permission is given |
| `<scene> left out: …` | What it met. It is not tried again in this run of the game, unless you remove it and add it again |

Nothing tells a wrong `map` or a wrong enemy, item, place or song apart from one that has not come yet: when a scene
stays silent, look at those names first (`Longshot.exe mod data` lists your game's). A scene that has played once also
stays silent: its `seen` flag is in your mod's save.

However a scene ends (played, skipped, a map load, a fault, a permission taken back, your mod turned off or loaded
again), the camera, the controller and every body it held are given back. With `actors.animate` taken back, a
character's body is the game's again, but what he did before cannot be asked of him any more: he keeps the scene's state
until the game plays another.

## A cinematic's file: `cinematic/1`

A longer piece with a moving camera, models, pictures and sounds, in one `.json` beside the files it names. It is made
to be exported from a Blender scene; that exporter comes later, so for now the file is written by hand or by a script
of yours. Every track is keys of a time in seconds then values, mixed in a line between two
keys, and everything is in metres around the cinematic's own origin (+y up, its front +z). So one cinematic plays
anywhere: the scene's `origin` says where.

```json
{
  "format": "cinematic/1",
  "length": 6,
  "camera": [[0, 0.2, 2.4, -4.1, 0, 1.2, 0, 40], [6, 1.8, 1.6, -2.2, 0, 1.4, 0, 32]],
  "props": [{ "item": "lantern", "frames": [[0, 0, 0, 0.4, 0, 0, 0, 1, 1], [3, 0, 1.2, 0.4, 0, 0, 0, 1, 1]] }],
  "events": [{ "t": 3, "sound": "chime.wav", "at": [0, 1.2, 0.4] }, { "t": 3, "set": "LanternUp" }]
}
```

| Field | What |
|---|---|
| `length` | Seconds, 0.1 to 120 |
| `camera` | Keys `[t, eye x y z, look x y z, field of view]` (degrees, upright, 5 to 140) |
| `props` | At most 8 models: `item` (its `<item>.glb` beside the cinematic, or what the `mesh` option gives) and `frames`, keys `[t, x, y, z, turn x y z w, scale]`; scale 0 is not drawn |
| `fx` | At most 16 groups of pictures standing in the world: `image` (a `.png`), `count` (1 to 32), `spread` (metres), `rise` (metres a second) and `life` (seconds), `frames` with keys `[t, x, y, z, size]`; or on a bone of Link's, `bone` and `along` |
| `link` | `{ "at", "face" }`: where Link stands as it starts |
| `events` | At most 64, in their time order (below) |

A track has 1 to 4096 keys, the first at 0. A field starting `x-` is a note, read by nothing.

| Event | What |
|---|---|
| `{ "t": 1, "sound": "chime.wav" }` | A `.wav` or `.ogg` played, heard `at` a point if it has one, `volume` 0 to 2 |
| `{ "t": 1, "set": "LanternUp" }` | Your flag set (`:LanternUp`) |
| `{ "t": 1, "play": "CutS3" }` | Link's body plays a state until the next one; `null` gives it back. With `npc`, a character's body |
| `{ "t": 1, "look": "blade", "hidden": true }` | Asks your `look` option to hide something you draw, or to scale its `effects`, `over` some seconds |

The game's light is what lights it: the module changes no light. The hearts and the rest of the HUD stay on the screen.
For a scene you play from code, hold [`hideGameHud()`](camera.md#pausing-the-game-and-hiding-the-hud) until its `done`.

## An enemy's death

A death played your way: the scene plays around where the enemy fell, with its body hidden and a model of yours in its
place.

```json
{
  "format": "scene/1",
  "id": "baba-falls",
  "map": "KokiriForest_Child",
  "starts": { "death": "Enemy_Dekubaba_Withered", "hide": true },
  "cinematic": "cinematic.json",
  "origin": "enemy"
}
```

- It starts half a second after the death, or `after` seconds when that is more.
- `while` and `near` are read at the death itself. Of two deaths at once, one plays the scene.
- With `"origin": "enemy"` a scene of shots is around the enemy too: its points are metres from where it fell, +z the
  way it faced. It is where the enemy was when it died: in the air, for one that flew. For a `life` scene, where it is
  as it is hit. **The camera goes where you say, through walls and rocks too**: keep it within about 3 m of the enemy
  and a little above it, and try the scene where that enemy lives.
- **Hide the body and use your own model.** A state played on the dying body (`npc` with the enemy's own name) does
  not show: the game plays its death over it. The smoke and the drops of the death still come.
- **A boss** has a death scene of its own (`Dm_<dungeon>_BossOut`). Yours waits for it, as for any cutscene of the
  game's, and plays once it is over.

A hit's scene (`life`) starts at the hit that crosses the share, once for each time it is crossed. The enemy is not
held: it goes on while the scene plays. When that hit kills it, the scene waits half a second, as a death's does.

## Places

A part of a game map can be a place of your own: a room you built in a corner of a big map. Tell where it lies with the
`places` option, and name it in a scene's `map` by its `id`:

```ts
await scenes.addFolder("data/scenes", {
  places: [{
    id: "old-mill",
    map: "HyruleField_Child",
    at: [100, 4, -60],                            // where its origin is (left out: the map's)
    turn: 90,                                     // degrees about y
    area: { x: [90, 120], z: [-80, -40] },        // the ground it covers (left out: the whole map); a room above
                                                  // other ground gives its heights too: y: [100, 110]
  }],
});
```

The scene starts while Link is in the area, and its points are the place's own metres. While he is there he is not in
the game map: that map's scenes wait. Once a scene plays the area no longer matters, so a shot may put Link outside it.
Give a function when a place comes later: a scene of a place not there yet waits. Your places are yours alone: another
mod's may have the same `id`.

## The game's own cutscenes

- **Skip one**: `"skips": ["Dm_Gate"]`. The game's event is skipped for as long as your scene is added. **Skip only
  what you have seen skip cleanly**: an event skipped does what its own skip does, and one with none may leave the
  game waiting.
- **End one early**: `"ends": [{ "flow": "Gate", "before": "Event12", "while": ":GateDone" }]`. The game's flow goes no
  further than that event while the flag is set. This is part of the game's files, so your [content module](content.md)
  declares it, with `content.add` and `content.patch`:

```ts
// content.ts
import { declareEnds } from "longshot/cinematics/content";

declareEnds("data/scenes/gate/scene.json");
```

## Permissions

A scene needs what it does, and the error names the one that is missing:

| A scene | Needs |
|---|---|
| any | `state.read` |
| shots, a cinematic | `camera.write`, `input.write` |
| a flag of yours, `seen` too (unless you give `flags`) | `storage` |
| an enemy's death or life; a character or Link in it | `actors.read` |
| a body that plays a state | `actors.animate` |
| someone put or walked somewhere, a body hidden | `actors.write` |
| an item, a place checked | `items.read` |
| props, pictures | `gfx.world` |
| sounds | `audio` |
| `skips`, `ends` with a flag of yours | `state.write` |

## In a campaign, or installed twice

A mod inside a campaign that says `anchor = "data"` reads its scenes from the campaign's folder. A mod with no anchor
that is both installed and inside a campaign runs twice, so its scenes would play twice: add them only where
[`mods.running`](mods-together.md) says the other is not there.

## Testing

The fake game plays scenes as the game does ([testing.md](testing.md)): `game.camera.view.overridden` says whether a
scene has the camera, `game.damage`, `game.takeItem`, `game.checkPlace` and `game.playSong` start one,
`game.input.setPad` skips one, and `game.skipCutscenes()` turns Debug > Skip cinematics on. Files are read for real,
so wait for the scene to be added before you count frames. `readScene` and `readCinematic` of
`longshot/cinematics/content` check a file with no game.

## For contributors

`game/modapi/cinematics/`: `content.ts` reads the files and declares `ends`, `index.ts` plays them. TypeScript
Longshot ships, compiled at its first import ([api-schema.md](api-schema.md)); it uses only what mods can use. Its
tests are a mod, `game/modapi/cinematics/test`, which `cargo nextest run -p modtool the_cinematics_module` runs.
