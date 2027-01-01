# Your first campaign

A campaign is a story of your own, played in Longshot with saves of its own. This page starts one and makes it yours,
a part at a time. Each part stands alone: stop where you like, and come back when Longshot can do more, as every new
feature for campaigns adds its part here.

There are two ways to do each thing, and they mix:

- **With plain files** (JSON): what each part shows first. You need no code, and can make a whole story so.
- **From code** (TypeScript): the **Advanced** section at the end of each part, for what a list in a file can't say: a
  hundred of something, a place worked out, something that depends on a setting. Skip it until you need it.

> **The mod API is a preview (0.x)**, so a file here may change between versions. The page follows the version you read
> it in.

**Parts:** [1. Start it](#1-start-it) · [2. Somebody who talks](#2-somebody-who-talks) ·
[3. A map of your own](#3-a-map-of-your-own) · [Share it](#share-it)

## What you need

- Longshot, with your game built by it. Below, `Longshot.exe` is the program you start Longshot with
  ([where it is](getting-started.md#finding-longshotexe)).
- A text editor.

## 1. Start it

**What it is for:** a folder that already plays, so each change you make can be seen at once.

**Set it up.** Copy the folder [`examples/first-campaign`](examples/first-campaign) from Longshot's repository and
name the copy as your story. In its `mod.toml`, change three lines:

```toml
id = "yourname/lantern-story"      # your name, a slash, the story's name: small letters, digits and -
name = "The Lantern"

[campaign]
title = "The Lantern"              # its name where a story is chosen
```

**Use it.** In a terminal, in the folder:

```sh
Longshot.exe mod check      # is everything in the files right?
Longshot.exe mod run        # play it
```

`check` names the file and the place of each mistake. `run` starts your game with the campaign in it. Start a new game
as a child: **Mira** stands in Kokiri Forest. Talk to her, and answer her question.

More on what a campaign is: [Campaigns](campaigns.md).

### Advanced: the code of the folder

`mod.toml`'s `content = "src/content.ts"` names a module that runs once as the game starts, before it reads its first
file: the [content module](content.md#the-content-module). The folder's own reads `data/people.json` and declares what
is in it, so both ways end in the same calls. You can add yours below it. `Longshot.exe mod types` writes the API's
types for your editor, `Longshot.exe mod check --types` checks your code against them, and `Longshot.exe mod test` runs
the tests of `test/`.

## 2. Somebody who talks

**What it is for:** the people of your story. They stand in the game's maps, have a name, and talk as the game's own
do: its Talk prompt, its message box, its questions.

**Set it up.** Nothing more: they are all in `data/people.json`.

**Use it.** Each person of the list has:

| Field | What it is |
|---|---|
| `id` | A short name for the files: letters and digits |
| `name` | The name shown over their lines |
| `body` | The game's character they look like |
| `map` | The map they are in |
| `age` | When they are there: `"child"`, `"adult"`, or `"both"` (when left out) |
| `at` | Where they stand: `[x, y, z]` |
| `face` | Which way they look, in degrees (0 when left out) |
| `talk` | What they say, a line after the other |

A text is `"Hello."`, or one for each language: `{ "en": "Hello.", "fr": "Bonjour." }`.

**A question** is the last line of a talk. Each of its two answers goes on with lines of its own, and those may end with
another question:

```json
{
  "ask": "Will you help me?",
  "answers": [
    { "answer": "Yes", "then": ["Thank you! The cave is behind the falls."] },
    { "answer": "No", "then": ["Oh. Maybe later, then."] }
  ]
}
```

**An example to copy.** A second person, beside Mira. Put it after her in the list, with a comma between the two:

```json
{
  "id": "Tom",
  "name": "Tom",
  "body": "Npc_Hylia_035_Child",
  "map": "KokiriForest",
  "age": "child",
  "at": [-74, 117, -5],
  "talk": ["Mira has lost her lantern again.", "That's the third one this week!"]
}
```

Run `check`, then `run` again: people are made as the game starts.

**When it doesn't work**

- *Somebody isn't there.* They may stand inside a wall, or below the ground: try a place where you stood yourself. Some
  of the game's bodies can't stand on the ground by themselves, most Kokiri children among them
  ([which, and why](content.md#actors)): take another `body`.
- *`check` or the game's log says `data/people.json: Tom, "talk", line 2: ...`.* That is the place of the mistake.

### Advanced: people from code

In `src/content.ts`, a person is the same fields, so a list made by code goes where the file's does. Four guests in a
ring, each looking at its middle: change the line that reads the file to

```ts
const ring = [0, 1, 2, 3].map((i) => {
  const turn = (i * Math.PI) / 2;
  return {
    id: `Guest${i + 1}`,
    name: `Guest ${i + 1}`,
    body: "Npc_Hylia_035_Child",
    map: "KokiriForest",
    age: "child",
    at: [-80 + 2 * Math.sin(turn), 117, -6 + 2 * Math.cos(turn)],
    face: i * 90 + 180,
    talk: [`I am guest ${i + 1} of 4.`],
  };
});
const all: readonly Person[] = people({ people: [...data.people, ...ring] });
```

`people()` checks them as it checks the file's. Below it are the calls of the API, which you can use by themselves for
what the file has no field for:

| Call | What it does here | All it can do |
|---|---|---|
| `actor({ id, from, name, talk })` | a body of the game's under a new name | what they hold, how far they are seen, other moves: [characters](content.md#characters) |
| `place({ map, actor, position, rotation })` | puts them in a map | [placements](content.md#placements) |
| `messages()` and `patch({ flow })`, in `src/talk.ts` | the lines, and the talk as an event of the game's | checks of a flag, gifts, a call of another talk: [event flows](files.md#event-flows) |

A script that runs while you play (`entry` in `mod.toml`) is for what happens later: [your first
mod](getting-started.md#4-a-first-script) starts one.

## 3. A map of your own

**What it is for:** a place that is only in your story. Here, a cave Link walks into from Kokiri Forest, and out of again.

**Set it up.** Install [Blender](https://www.blender.org/download/), 4.2 or later (the cave that comes with the folder was
saved by 5.3, which an older one may not open). That is all: no add-on, and nothing of the game goes into your file.

**Use it.** The folder has one that plays already: `maps/cave.blend`, with the `maps/cave.json` made from it. Play it
first: in the forest, a few steps beside Mira (at -74, 117, -12), Link walks into it. To make your own, in a terminal:

```sh
Longshot.exe mod blender new map maps/den.blend --like inside
```

It writes a small map that works: `maps/den.blend`, and the `maps/den.json` made from it. Run `check`, then `run`: **Den** is in
the Teleport list of the Cheats tab. `--like` says what it starts from: here a plain room; left out, a place under
the sky. Now make it yours:

1. **Open it**: `Longshot.exe mod catalog --open maps/den.blend`. In the 3D view, *N* and the *Longshot* tab show two parts.
   **Map** has its base, and the settings over it (the sky, the sounds...), each in a list: leave them all for now. **The
   game's objects** is for the next steps: each object of the game is drawn in the 3D view out of your own copy of it, and your
   file only keeps its name. One unit is one metre. The text *READ ME* (*Text Editor*) says what each object can be.
2. **The ground and the walls** are the meshes `Ground`, `Walls` and `Steps`: change them, delete them, add others. Every mesh
   is solid. The start of a material's name says what Link walks on (`Stone`, `Wood`, `Grass`, `Sand`...), and its colour or its
   picture is what you see. A cave has a roof: *Add > Mesh > Plane* over it, turned so that it faces down.
3. **Where Link arrives** is the empty `DenArrival`. He looks where its front is, towards you in the front view (*Numpad 1*):
   turn it (*R*, *Z*) to have him look another way. What it is, its property `entrance` says: *Object Properties > Custom
   Properties*.
4. **The way out** is the box `DenWayOut`: who walks into it leaves.
5. **A torch** is the empty `DenTorch`, with the property `actor` = `Obj_CandleStick_A_01`: the game puts its own torch there.
   In Blender it stays a cross with its name, as the catalog can't read this model yet.
   `DenTorchLight` over it gives its light. Copy the two (*Shift+D*) for another one.
6. **More of the game's objects**: **Add an object of the game**, in the *Longshot* tab.
   [The game's objects in Blender](catalog-tutorial.md) says how to find one and take it.

Save, then in a terminal:

```sh
Longshot.exe mod map maps/den.blend
```

**The way in.** The forest is the game's own map, so what stands there is not in your Blender file. It is in `maps/den.json`:
`DenBack`, where the way out leads, is there from the start. Write the way in beside it, in the list `exits`:

```json
{ "id": "ToDen", "map": "KokiriForest", "age": "child", "center": [-84, 118, -9], "size": [2, 3, 2], "to": "DenArrival" }
```

What you write in the file stays when you export again. Then `check`, and `run`.

**Somebody in it.** A person of `data/people.json` with no `map` and no `at` is placed by a map: one more empty in
Blender, with `actor` = the person's `id`. Wick stands in the cave so.

**An example to copy.** The cave itself: `maps/cave.blend` has each of these steps, and `maps/cave.json` the two ends
written by hand.

**When it doesn't work**

- *`mod map` says Blender isn't found.* Say where it is:
  `--blender "C:/Program Files/Blender Foundation/Blender 4.2/blender.exe"`.
- *Link falls.* `DenArrival` is beside the floor or under it, or the floor faces down. *Overlays > Face Orientation* shows in
  blue the side that is solid.
- *`check` says the `.blend` was saved after the map was made.* Run `mod map` again. `mod pack` makes no package until you
  do.
- *You can't tell where a place in the game is.* Stand there, and ask `Longshot.exe mod status --output json`: its `pos`.

All a map can have is in [Maps](content.md#maps), and every property of an object in [Build it in
Blender](content.md#build-it-in-blender).

### Advanced: a map from code

A map is a call too, for what you'd not place by hand. In `src/content.ts`, a hall on the cave's own ground, with a ring
of eight torches. The first line here takes the place of the file's own `longshot/content` line; the rest goes at its end:

```ts
import { actor, entrance, exit, map, place } from "longshot/content";

const hall = map({ id: "Hall", like: "BottomOfTheWell", collision: { model: "maps/cave/ground.glb" } });
entrance({ id: "HallDoor", map: hall, age: "none", position: [0, 0, 3], face: 180, title: "The Hall" });
const back = entrance({ id: "HallBack", map: "KokiriForest", age: "child", position: [-72, 117, -7], listed: false });
exit({ id: "HallOut", map: hall, age: "none", center: [0, 1, 4.5], size: [2, 2, 1], to: back });
for (let i = 0; i < 8; i++) {
  const turn = (i * Math.PI) / 4;
  const position: [number, number, number] = [4 * Math.sin(turn), 0, 4 * Math.cos(turn)];
  place({ id: `HallTorch${i}`, map: hall, age: "none", actor: "Obj_CandleStick_A_01", position });
}
```

It has no walls to see, as it has a ground and no look. **The Hall** is in the Teleport list of the Cheats tab, under
Places from mods. What the calls take: [a map from code](content.md#advanced-a-map-from-code), and a model of your own as its
look: [Models](content.md#models).

## Share it

[Making a mod pack](mod-packs.md) puts your campaign in one file for others. It holds only what you made: never put
files of the game in the folder. A `.blend` can hold one thing you did not mean to share: Blender itself notes in it the last
folder you browsed, which can show your user name.
