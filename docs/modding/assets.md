# Assets: skins, models and animations

A content mod can give its actors a look of their own: the **images** on a copied actor's model (a skin), a **model** of
its own, and **animations** of its own. Everything the game needs is made on the player's PC, from the mod's own files
and the player's own copy of the game, the first time the game starts with the mod, and kept in `modcache/`: a mod ships
only what its author made (PNG images, glTF sources, the animation files `Longshot.exe mod anim` writes), never a file of the
game or one made from it.

> **Preview, little of it run in the game yet.** The files are made after the game's own (read on a PC with the game: every
> texture and model writer here re-makes the game's files byte for byte, or renames them leaving every other byte as it
> was), and checked by game-free tests. Game runs have shown [models from glTF](#models-from-gltf), with an image of the
> mod's and with the game's textures, and a mod's [clips](#animations); none has shown a skin on a game's own model or a
> `.bfres` model. What a run must still confirm is in
> [docs/dev/reference/assets.md](../dev/reference/assets.md#what-a-game-run-has-to-confirm).

The examples: [red-cucco](examples/red-cucco) (a skin) and [puffed-cucco](examples/puffed-cucco)
(a clip).

## Skins

```ts
import { actor } from "longshot/content";

actor({
  id: "RedCucco",
  from: "Animal_Cucco",
  skin: {
    Mt_Body_Animal_Cucco_Alb: "skins/red_body.png",                          // BC7, in the game texture's colour space
    Mt_Hair_Animal_Cucco_Alb: { file: "skins/red_hair.png", format: "rgba8" },  // not compressed: exact, 4 bytes a pixel
  },
});
```

`skin` is an object of **texture names** of the copied actor's model and **PNG images** of the mod's (at most 32). The
new actor gets a model of its own: a copy of the copied actor's (`Model/<word>_<id>.<its FmdbName>.bfres.zs`, its
ModelInfo's `ModelProjectName` and its ActorInfo row's set to `<word>_<id>`), whose materials name `<word>_<id>_<n>` in
place of each texture the skin gives, and each of those is the mod's image made a texture of the Switch 2's
(`Tex/<word>_<id>_<n>.bntx.zs`: mipmaps down to 1x1, laid out in the Switch 2's tiling). The game's own actor and every
other actor using that model keep their textures: only this copy's references change.

- **The texture names** are the names the model's materials give: `Mt_Body_Animal_Cucco_Alb`, `CmnTex_...` for a shared
  one (a skin of a shared texture renames it only in this model). A name the model does not use: the skin is not made,
  and the log says which. The game's names follow a pattern: `_Alb` the colour, `_Nrm` the normal map, `_Rgh` the
  roughness, `_AO` the ambient occlusion, `_Emm` the glow. Your game's models and textures are its `models` and
  `textures` lists ([`Longshot.exe mod data`](tools.md#data)), made on your PC.
- **The image**: a PNG (any colour type and bit depth, not interlaced), at most 4096 pixels a side; any size, though the
  game texture's own is the one its UVs were painted for. Its alpha is kept.
- **`format`**: `"auto"` (when left out) or `"bc7"`: BC7, compressed as the game's textures are (a quarter of RGBA8), in
  the game texture's colour space (sRGB for colour, linear for data). `"rgba8"`: not compressed, exact. Encoding is done once (a
  1024x1024 BC7 texture takes about a second at the first start), then kept.
- **A normal map** (`_Nrm`) of a skin, or of a [glTF model's](#models-from-gltf), has the game's channels: X in red (green
  and blue the same) and **Y in alpha**, the other way up from Blender's and OpenGL's: alpha is 255 less their green. One with
  no alpha is lit as if it lay on its side: a floor is black at noon. The flat one is 128 in all four. [`mod map`](content.md#build-it-in-blender) makes that form of a Blender material's by itself, and a
  [prop's](content.md#props) is a plain one, X in red and Y in green.
- **Not with `model`**, and an actor's id that is also a `content.model`'s id is refused (they would share a name).
- A skin applies to one actor: of the mod's own (`actor` or `item`), or of the game's through
  [`changeActor`](content.md#changing-the-games-actors). To change a texture for every actor that has it, use a
  [texture pack](textures.md).
- **Two mods' skins of one of the game's actors** both show; a texture both replace is the one of the mod lower in the
  list. A skin whose texture the actor's model has not is not made, nor is anything else of that `changeActor` (its
  `components`, `commands` and `rows` too): the actor stays as the mods above made it, and the log says so.

## Static meshes

A static mesh is a `.lsmesh` file of your own (exported as below). For an object of the world (a table, a crate),
make it a [prop](content.md#props): your mesh and textures, a box collision fitted to it, and no game actor's
behaviour. An actor or item can also replace its visible geometry with one static mesh, while reusing a named shape's
material from the copied actor, and keeping all of that actor's behaviour. Conversion happens on the player's PC, as
skins do:

```ts
const table = actor({
  id: "PicnicTable", from: "Obj_Common_Bed_A_01",
  mesh: { file: "models/table.lsmesh", shape: "pCube6_low__Mt_Cloth_Bed_A1" },
  skin: {
    Cloth_Bed_A_Alb: "skins/table_basecolor.png",
    Cloth_Bed_A_Nrm: "skins/table_normal.png",
    Cloth_Bed_A_Rgh: "skins/table_roughness.png",
  },
  remove: ["AttentionSenderRef"], // no "sleep" prompt
});
place({ id: "TableSpot", map: "KakarikoVillage", age: "adult", actor: table, position: [-77.84, 96.76, 39.24] });
```

`mesh` works with `skin`, and cannot be combined with `model`. The copied model's bone names, transforms, materials and
helper bones remain. Only the named shape draws the imported geometry, attached to its identity root bone. The
template's shader skinning layout is retained, with one matrix slot bound to the root and full weight on it. Other shapes
have empty draws. All of the selected shape's LODs use this mesh, with updated bounds. One material, no skeletal
deformation, no animation retargeting, and no custom collision mesh in this version. The template's physics and
behaviour remain in effect: the table above is still a bed to the game (it draws where placed, but has
no collision yet). Test those separately before using a mesh for a moving NPC or equipment.

Make the `.lsmesh` with the mod tool, from a glTF (`.glb`, or `.gltf` with its files beside it) exported from
Blender, Maya or any other tool:

```sh
Longshot.exe mod mesh table.glb --out models/table.lsmesh --height 0.8
```

It writes `models/table.lsmesh` and `models/table_basecolor.png` (`--image` names another file): pass both to `prop`
or to `mesh` and `skin`. No game file is read. The model stands on its base, centred on X and Z, at its own size in
metres (glTF's unit), `--scale`d, or at `--height` metres; `--yaw` turns it about Y first. glTF's axes are the game's:
Y up, +Z forward.

What it reads of the glTF: every triangle of the default scene with its nodes' transforms, normals, the base colour
texture's coordinates, and each material's base colour (its PNG texture times its factor). Several materials, or a
texture that repeats (coordinates outside 0 to 1), make one atlas: each base colour gets a padded tile, and a triangle
that repeats its texture is cut at each repeat's edge so every piece maps into its tile. `--atlas` sets its side
(2048 pixels; at most 4096, the largest image a skin reads). For large lineups, keep 2K atlases: many independent 4K
material sets can exhaust the game's actor resource pools even when the PC has free memory, and a PNG's file size does
not reflect its resident memory cost. One material whose coordinates stay within 0 to 1 keeps its texture as it is.

Not read: JPEG textures (export PNG: Blender's glTF exporter's Images option), normal, roughness and other maps of an
atlas, alpha (`MASK` and `BLEND` draw opaque, and the tool says so), vertex colours, skins, animations and morph
targets (the rest pose is exported). With one material and coordinates within 0 to 1, that material's own normal and
roughness images fit the mesh: pass them to `prop`'s `textures`. Bake node-based (procedural) materials to images in
your tool before exporting. There is no triangle reduction: reduce detail in your tool, within the limits below (a
triangle cut at its texture's repeats counts as its pieces).

The `.lsmesh` contains only the author's geometry, never game data. Limits: 200,000 vertices, 200,000 triangles,
finite attributes and a resulting model under 256 MiB. Unsupported template attributes, non-identity roots, missing
shape names and malformed files are refused. Generated models and textures are cached locally; changing the mesh
invalidates the cache.
A shape with a baked light's UV (`bake`) takes the mesh with that UV the same at every vertex, the shape's most common
one: it has no baked light of its own, and can be close to black in the shade.

## Models from glTF

```ts
import { actor, item, model } from "longshot/content";

const ember = model({
  id: "Ember",
  gltf: "models/ember.glb",                           // your Blender model, exported as glTF
  from: "Land_Kakariko_FlagStone_A_05",               // the game model whose material it wears (this one: in the sun)
  skin: { Road_Kakariko_Soil_A_Alb: "models/ember.png" },
});
item({ id: "EmberItem", from: "Item_Ore_A", model: ember });   // any actor or item: its behaviour its own, its look the model
```

A **glTF model** is a glTF file of the mod's (`.glb`, or `.gltf` with its buffers inside) put in a game model's mesh:
every triangle of it, its nodes' transforms applied, with its normals, tangents and UVs. `from` names that model (an
actor's name, or a model's `<project>.<fmdb>`); the mesh is put in a copy of it on the player's PC, made from their own
copy of the game, and the model is served as `Model/<word>_<id>.<its FmdbName>.bfres.zs`. A model the
game keeps as `.bfres.mc` alone cannot be copied: the content stage refuses it and says so. It keeps that model's
**material and shader**: the game draws your mesh as it draws that model. Every actor or item whose `model` it is
draws it, made once. Its `skin` gives its textures (`_Alb` the colour; the copied material's normal and roughness maps
stay unless the skin gives them too). A mesh of one material in a copied actor's own model, with no glTF read in the
game, is a [static mesh](#static-meshes).

Some map pieces' materials (`Land_...`), the examples' among them, are black or very dark where the sun does not reach
when added to one of the game's maps. The game's own Lake Hylia rock added there is too. A placement with no
[baked light](content.md#placements) of its own is a likely cause, not a proven one. Use them for a sunlit place, and look
in the game. The small rock Link lifts (`Obj_Rock_A.Obj_LiftRock_A_01`) stays visible in the same shade.

- **The vertices** are written in the copied shape's own layout. A UV outside 0..1 makes the UV a float one.
- **When the glTF changes** (dev mode), the content stage makes the model again and the map is reloaded; a model that
  grew past the size the game read at its start shows from the next start.

```ts
// a wall wearing the game's own wood: no image shipped, the player's copy of the texture drawn
const wall = model({
  id: "Wall",
  gltf: "look/wood-1.glb",
  from: "Land_Kakariko_FlagStone_A_05",
  gameTextures: {
    Road_Kakariko_Soil_A_Alb: "CmnTex_Map_CityPartsWoodA_Alb",
    Road_Kakariko_Soil_A_Nrm: "CmnTex_Map_CityPartsWoodA_Nrm",
    Road_Kakariko_Soil_A_Rgh: "CmnTex_Map_CityPartsWoodA_Rgh",
  },
});
```

- **`gameTextures`** names, for textures of `from`'s material, other textures of the game's that it samples instead
  (`Tex/<name>.bntx.zs` in the player's game; at most 32). Nothing is made or shipped. A texture the player's game lacks
  leaves the model's own there, and the log says so. A texture is in `skin` or in `gameTextures`, not both. A map made of the game's textures (a campaign's look) is drawn
  this way: one model a material, its pieces placed as static actors.
- **`color`** (`"#rrggbb"` or `"#rrggbbaa"`) is written in every vertex's colour (`_c0`) where the shape has one. Left
  out, the vertices take the shape's own most common colour. What the colour does is the shape's material's: many of
  the game's materials do not read it as a tint (a Lake Hylia rock's, `Land_LakeHrl_Rock_B_01`, ignores it; the town's
  two-layer walls and roofs read it as the blend of their layers), so a model is not tinted by it unless its
  material is one that is: look in the game. To change a model's colour, wear a game texture of that colour
  (`gameTextures`).
- **`wears`** picks the shape of a `from` with several: the one whose material names that texture. Its other shapes
  are drawn as nothing. Without it, `from` is a model of one shape.
- Any shape, its vertices one buffer: rigid in its bone's space (the maps' pieces), each vertex on one bone (most
  items), or weighted to bones (the letter item). The mesh's vertices take the shape's most common bones and weights, so
  the whole mesh moves as most of the shape does: a shape whose bones the game animates bends nothing of the mesh, it
  moves it whole. Positions and UVs past 8 (metres, tiles)
  make the mesh's positions and UVs 32-bit floats (the game's half floats are 4 mm steps there): a large piece costs
  more memory, nothing else.

## Models

```ts
import { actor, model } from "longshot/content";

const lantern = model({
  id: "Lantern",
  file: "models/lantern.bfres.zs",
  textures: ["models/M37444242_Lantern_Alb.png", { file: "models/M37444242_Lantern_Nrm.png", srgb: false }],
});
actor({ id: "Lamp", from: "Obj_Lamp", model: lantern });
```

A model is **your own** `.bfres.zs` file (BFRES version 10, one model named `<word>_<id>`), served as
`Model/<word>_<id>.<word>_<id>.bfres.zs`. Its textures are your own files named `<word>_<name>`: `.bntx.zs` files
served as they are, or **PNG images**, made BNTX files on the player's PC as the skins' are (`{ file, format: "bc7" |
"rgba8", srgb }`: BC7 and sRGB colour when left out; `srgb: false` for data, as normal maps and masks).

Before an actor uses it, the game's start checks it, and leaves the actor out (the log says why) when:

- it is not a BFRES of version 10, or holds no model or more than one, or its model is named otherwise than its file (the
  game finds the model by its file's name);
- its skeleton has no bones;
- its materials name a texture neither the mod nor the game has. A texture the engine makes as it starts, with no file
  of its own, counts as the game's: a baked model's `bake1` sampler may name `CmnTex_BakeLightDefault` (the light map
  it has until the map's bake gives it one) as the game's `Land_` models do, with no entry in `textures`.

- **its skeleton lacks a bone the actor uses** (the skeleton check): a bone its animations move (each file its Animation
  component's AnimationResources name: the copied actor's, and yours), its components name (its physics' helper bones,
  the bones things are attached to, its look and foot IK, its locators: every component value under a key with `Bone` in
  it) or its behaviour trees attach to (a tree node's own value under a name with `Bone` in it: `BoneName`,
  `AttachBoneName`, `BindBoneName`), and that the copied actor's own model has. The log names each one: `its skeleton lacks the bones Head, Weapon_R
  that its animations move`. A bone the copied actor's own model lacks too is not counted (the game does without it
  already); when that model is not known (the game keeps it in another form) the check says so and lets the model through.

The same check holds a game model you give an actor ([`modelOf`](content.md#a-game-model)) and a changed game actor's
model ([`changeActor`](content.md#changing-the-games-actors)), but for its textures: the game draws its own models, and
some name textures that are no `Tex/` file (Dark Link's). Such a texture does not leave the actor out: at each start
the log warns of the first one (`its game model ...'s materials name the texture ..., which is no Tex/ file of the
game's`), so look at the actor in the game, and if it is drawn without that texture, the model is not one to give it.
A mod's file served at that model's path is checked as a mod's model is, textures and all. Keep the copied actor's bone names where your model has
the same parts. The bones the copied actor's components name that its own model lacks too are said in the log.

**You seldom need a model file of the game's own kind.** They are BFRES 10.4, with data the community's tools do not
write (the mesh programs' per-shape data). Your model made in Blender and exported as glTF goes in with
`model({ gltf })`, a mesh of one material put in a copy of a game model on the player's PC
([Models from glTF](#models-from-gltf); how it is done:
[docs/dev/reference/assets.md](../dev/reference/assets.md#gltf-to-bfres-a-mesh-in-a-copied-model)). An object that
doesn't move can be a [static mesh](#static-meshes), which takes several materials in one picture. `content.model` is
for a file of the game's own kind that you already have.

## Animations

```ts
import { actor } from "longshot/content";

actor({
  id: "PuffedCucco",
  from: "Animal_Cucco",
  animations: ["anims/extra.anim.bfres", { file: "anims/puff.anim.bfres", order: "last" }],
});
```

An actor's clips are in **animation files** its Animation component and its `ActorInfo` row name, in their
`AnimationResources`; its animation state machine plays a clip **by name** (`Wait`, `Move_Walk`, `Jump`...).
`animations` puts files in both lists for the new actor (at most 8; not with a change of its `Animation` component in
`components`, which the list goes into): before the game's (`order: "first"`, when left out) or after them (`"last"`).
Each is a file of the mod's (`.anim.bfres`, or `.anim.bfres.zs` already compressed), one of the player's own game
([below](#the-games-own-animations)), one made of clips you pick from the game's
([below](#clips-of-the-games-animationfile)), or one your mod makes from the game's with a patch
([below](#an-animation-file-your-mod-makes)). A clip of yours named as one the actor plays already is played in its
place when your file is the last to have it (`order: "last"`: in a game run, of two clips of one name the last file's
was played), and the actor's other clips stay the game's. A clip with a new name is played by the
[command](#what-a-command-plays) you give it to.

The start checks each file (an animation file, inside its bounds) against the actor's model and says, in the log, which
clips it holds and the bones it moves that the model lacks (the game moves the bones it finds by name and leaves the
others).

### The game's own animations

```ts
import { actor } from "longshot/content";

actor({
  id: "Watchman",
  from: "Npc_SomeSeatedVillager",
  animations: [{ from: "Npc_SomeWalkingVillager" }],        // every animation file that one has and this one lacks
});
actor({
  id: "Runner",
  from: "Npc_SomeVillager",
  animations: [{ game: "SomeVillagers_Animation" }],        // one animation file, by its name
});
```

Many of the game's people have only the clips the game has them play. One that sits behind a counter may have no clip of
standing or walking, so a copy that is placed elsewhere holds its arms out, and one given a path may stay where it is. A body
with the **same skeleton** has the clips. Name it with `from`, or one of the game's animation files with `game`: no file
of the game's ships, and a name the player's game does not have is the stage's error. Ask for it in the manifest with
`content.actor.gameAnimations`.

- `from` is a game actor: each animation file it has and the copied actor lacks is put in, in its order (one the copied
  actor's own copies were given already counts as had). A file it plays retargeted (`IsRetarget`) is retargeted in yours
  too, from the same model. A file it names that the player's game lacks is the stage's error. `game` is a file's name
  (`Model/<name>.anim.bfres.zs`), its capital and small letters as you like; `read.component(actor, "Animation")` gives an actor's, as `AnimationResources`.
- **Both lists.** The files go into the actor's Animation component and its `ActorInfo` row, each list made where it has
  none. The actor needs an Animation component (one without is the stage's error), and `rows.ActorInfo` may not write
  `AnimationResources` beside `animations`.
- **Choose the same skeleton.** The bones are found by name, and those the model lacks are left as they are. The log names
  them, so a long list there is another kind of body.
- **The log says what is missing** when your content is made: a character of a [patrol or a
  schedule](content.md#paths-and-patrols) with no walk (`Def_Move_Walk`, or an animal's `Move_Walk`: a copy with none was
  seen to stay where it was placed, though one of the game's floats along with none), and one of them, or a new actor
  with a schedule, with no way of standing (`Def_Wait`, `Wait`). An actor that brings animation files of the mod's is not
  looked at: they may hold the clip.

### Clips of the game's: animationFile

```ts
import { actor, animationFile } from "longshot/content";

const moves = animationFile({
  id: "Moves",
  clips: [
    // these two play where the boss plays its own clips of these names, one at half as large again
    { game: "Enemy_SomeThief_Animation", clip: "Run_F" },
    { game: "Enemy_SomeThief_Animation", clip: "Attack_A", rootScale: [1.5, 1.5, 1.5] },
  ],
});
actor({ id: "Boss", from: "Enemy_SomeBoss", animations: [{ made: moves, order: "last" }] });
```

**Any clip of any animation file of the game's**, put together in one file of the mod's on the player's PC. The mod
ships the names alone: nothing of the game's is in it, and there is no patch to make or to make again after a game
update.

- **`game`** is an animation file by its name: `Enemy_SomeThief_Animation` for
  `Model/Enemy_SomeThief_Animation.anim.bfres.zs`. An actor's are in `read.component(actor, "Animation")`, as
  `AnimationResources`; `Longshot.exe mod asset files Model/` lists every one ([tools](tools.md)).
- **`clip`** is a clip's name in that file, in its own capital and small letters. To see the names a file has, ask for
  one it has not: the log lists them, those that start alike first.
- **With no `id`** the clip keeps its name, and plays wherever the actor plays its own clip of that name, when the file
  is the last to have it: give the file `order: "last"`. **With an `id`** it is `<the file's name>_<id>`, a name of the
  mod's that no clip of the game's has. No actor plays such a clip by itself: give it to one of the actor's
  [commands](#what-a-command-plays).
- **`rootScale`** multiplies the scale of the clip's root bone, along its x, y and z, each 0.01 to 100: the character's
  size while the clip plays. A clip that changes that scale as it plays keeps its changes, multiplied.
- **The events come with the clip**: its footsteps, its weapon trails and what else it sets off, at the same frames.
- The clips are the game's own: what other mods change of its files is not in them. Clips of any of the game's files
  can be in one file; choose those made for the **same skeleton**, since bones are found by name.
- **What the game has not is left out**: a file or a clip that is not there (another game version, a mistyped name) is
  named in the log, `Moves: Enemy_SomeThief_Animation's Run_G is not a clip it has (it has Run_F, Attack_A and 12
  more); Run_G is left out`, and the rest is made. With no clip left there is no file, and the actor is added without it.
- **What is copied is the clip's movement and its events.** An animation of the same name of another kind in the file (a
  material's, a part shown or hidden) is not, and the log says so. A clip that holds something Longshot does not know,
  or whose root's scale cannot be multiplied, is left out as one that is not there; one whose events are like that
  is made without them.
- An actor names the file by what `animationFile` gave back, so call it first. `changeActor` takes it too.
- At most 256 clips of 16 of the game's files, a file. One past 64 MB is not made at all: split it. It is made at the
  first start and kept: later starts read none of the game's animation files for it. `mod test` has no game to make it
  from, and takes it as made.
- Ask for it in the manifest with `content.animationFile`, and `content.actor.madeAnimations` for the actor's `made`.

### What a command plays

```ts
import { actor, animationFile } from "longshot/content";

const moves = animationFile({
  id: "Moves",
  clips: [
    { id: "RunF", game: "Enemy_SomeThief_Animation", clip: "Run_F", rootScale: [1.5, 1.5, 1.5] },
    { id: "Stand", game: "Enemy_SomeThief_Animation", clip: "Wait" },
  ],
});
actor({
  id: "Boss",
  from: "Enemy_SomeBoss",
  animations: [{ made: moves }],
  commands: {
    Run: { clip: ":RunF" },             // a clip of the mod's file, by its id
    Wait: { clip: ":Stand" },
    SmallDamage: { clip: "Parry_St" },  // a clip the boss has, by its name
    Flee: "Run",                        // what another command plays: Run's new clip here
  },
});
```

A character's behaviour asks for its animations by **command** (`Run`, `Wait`, `SmallDamage`), and the actor's state
machine (`AS/<actor>.root.asb`) says what each one plays: a clip, or a group of them. `commands` changes that for the
commands you name, in an `actor()` or, for the game's own, a `changeActor()`. **No other command changes**, not one that
played the same clip or group, and no other actor that has the same state machine.

- **`{ clip: ":RunF" }`** is a clip of an `animationFile` of the mod's, by the `id` it has there (by its name when it has
  none). The file is one of this actor's `animations`, or of those of the actor of yours it copies.
- **`{ clip: "Parry_St" }`** is a clip of any animation file the actor has, by its name there, with its capital and
  small letters. When the actor's state machine plays that clip somewhere, the command plays it as it does there: with
  the hits, the sounds and the effects that go with it. A clip it plays nowhere takes the place of the clip the command
  plays in the game, and keeps what that one sets off; where the command plays a group, only the clip's own events come
  with it.
- **The actor's files come from the actor it copies and `animations`**: a `{ clip }` does not go with a change of its
  Animation component (`components`, `add`, `remove`).
- **`"Run"`** is what that command plays in the actor it is copied from, or the new clip these `commands` give it. Two
  commands may take each other's place: `{ Run: "Walk", Walk: "Run" }`.
- **What is not there changes nothing**: a command or a clip the actor has not is named in the log, with the names it
  has that start alike, and that command plays what it did. The other commands change. A `:` name that no file has, or two
  have, is an error in the content module.
- **A group becomes one clip.** Where the game's command blends clips or picks one by the speed (a walk that turns into
  a run), a command given a `{ clip }` plays that one alone, from its start. Give the group's clips new ones by name
  instead (an `animationFile` clip with no `id`, `order: "last"`) to keep the group.
- **Two mods may change one actor's commands**, one over the other. Where both give one command something
  different, the mod lower in the list is used, and the log and both mods' Mods tab lines say so.
  A mod lower in the list that sets the actor's whole list of animations takes the clips above it away: add to the
  list with `animations` instead.
- At most 256 commands an actor, not in an `item()`. The state machine is copied on the player's PC at the first start,
  as the game has it: the mod ships nothing of it. Nothing runs in a frame for it.
- Ask for it in the manifest with `content.actor.commands` (`content.changeActor.commands` for `changeActor`).

To see an actor's commands, ask for one it has not: the log lists them, those that start alike first.
[`setAnimationRules`](actors.md#animations) works on the same names while the game runs: it stops, slows or replaces a
command's play by another command, and cannot give one a new clip.

### An animation file your mod makes

A clip can only be changed by hand (its frames, its keys) in a file that is patched.
A file changed from one of the game's cannot ship whole: it goes out as an [asset patch](files.md#asset-patches), and
the player's PC makes it from their own game. To keep the game's own file as it is, make yours at a new path, with a
patch that names [the game's files it is made from](files.md#a-file-made-from-several) (one is enough). With your
finished file at `extracted-assets/Model/Boss_Animation.anim.bfres` in your mod's folder:

```text
Longshot.exe mod asset diff Model/Boss_Animation.anim.bfres.zs --from Model/SomeEnemy_Animation.anim.bfres
```

Then name it with `made`:

```ts
import { actor } from "longshot/content";

actor({
  id: "Boss",
  from: "Enemy_SomeEnemy",
  // Model/Boss_Animation.anim.bfres.zs, its clips played in place of the game's of the same names
  animations: [{ made: "Boss_Animation", order: "last" }],
});
```

- `made` is the file's name, without its folder and ending (or what `animationFile` gave you). `changeActor` takes it
  too. Ask for it in the manifest with `content.actor.madeAnimations`, beside the patch's own
  `content.patch.assetSources`: an older Longshot refuses the word, and none of your content is added there.
- **A file that was not made is left out.** The game does not add an actor whose list names a file that is not there, so
  Longshot looks once the asset patches are applied (a file that only a
  [typed patch](files.md#typed-patches-changing-keys-not-whole-files) makes does not count). If the patch was refused (a
  game update changed a file it is made from) or the name is mistyped, the actor is added with its other changes and
  without the file, and the log says so: `Model/Boss_Animation.anim.bfres.zs is not there, and the actor does without
  it`. It gets the file at the first start that makes it.
- `made` has the file's own capital and small letters: with `boss_animation` the file above is left out as one that is
  not there, and the log gives its right name.
- A file at that path counts whoever has it: your mod's patch, [alias](content.md#a-game-file-at-another-path-alias) or
  `romfs/`, another mod's (not one of its `animationFile`), or the game's. An alias's copy is there even when a patch on
  it is refused, so the actor then gets the game's clips as they are.
- `mod test` has no game to make the file from, and takes it as made.

**What a clip sets off is in another file.** The footsteps, weapon trails and other events of the game's clips are not in
the animation file: they are in `AnimationEvent/Animation/<name>.anim.baev.zs`, by the clips' names. The game takes
`<name>` from the name written **inside** the animation file, not from its path, so a file made from one of the game's,
by an alias or a patch, has the events of the game's file with nothing more to do (seen in a game run: a boss that was
given a copy of another enemy's file at a new path had its footsteps). They follow the clips' names and frames:

- A clip you gave a new name has none. [`animationFile`](#clips-of-the-games-animationfile) copies a clip under a new
  name with its events.
- A clip whose timing you changed keeps the times of the game's.
- A clip made with `mod anim` has none.

### Making a clip: glTF and `mod anim`

1. **The skeleton**, from your own game, to animate against: the model's bones, their names and rest poses (the model
   is the copied actor's ModelInfo's `<ModelProjectName>.<FmdbName>`, as `read.component(actor, "ModelInfo")` gives
   them). `Longshot.exe mod skeleton --model <ModelProjectName>.<FmdbName>` ([tools](tools.md#skeleton)) writes it as a
   `.skeleton.gltf`. That file is made of your game's file:
   **never commit or ship it** (`Longshot.exe mod pack` leaves `*.skeleton.gltf` out).
2. **Animate** it in your 3D tool (Blender imports and exports glTF): each animation named as the clip it is (`Wait`),
   moving bones by their names. Keep the skeleton's units and rest pose; translation, rotation and scale are each taken
   where the animation gives them (a bone part it does not animate is left as the skeleton has it). Export glTF 2.0
   (`.glb`, or `.gltf` with its buffers), with float keys.
3. **Write the game's file**:

   ```sh
   Longshot.exe mod anim anims/puff.glb --loop    # anims/puff.anim.bfres: every animation of the glTF, 60 frames a second
   ```

   It holds your curves only (the bones' names and your keys), so it ships with the mod. `--fps` samples at another rate
   (the game plays 60 frames a second, so a clip written at 30 plays twice as fast), `--loop` marks the clips looping,
   `--out` names the file, `--name` the name written inside it (the file's name without `.anim.bfres` when left out). A
   clip is at most 1023 frames.

`Longshot.exe mod check` reads the mod's PNGs and glTF files as the game and `anim` take them, and says which would be refused.
A glTF the content module gives as `gltf: "models/x.glb"` is read as `model({ gltf })` reads it: its mesh, with its buffers
inside the file. None of its images is read, so a JPEG in it is no matter. A file named in another way (a path in a
constant, or made in code) may be `gfx.model`'s instead: when only one of the two could read it, the check warns and says
which one could not.

## In the fake game

`game.content.outputs` has what the game's start would make of them: a skin's images as `skins/<actor>/<n>.png` and its
`skin-model` and `skin` lines in `packs/<actor>.txt`; a model's PNG texture as `romfs/Tex/<name>.bntx.zs` with `{ from:
"bntx:bc7-srgb:<file>" }`; an animation as `romfs/Model/<word>_<id>_A<n>.anim.bfres.zs` and its place in
`packs/<actor>/AnimationRef.json`; an `animationFile` as `romfs/Model/<its name>.anim.bfres.zs` with `{ clips: [{ game,
clip, name, rootScale }] }`; `commands` as `packs/<actor>/commands.json`. The fake game makes no texture or model: what the files look like in the game is for a
run of it.

## What is not yet

- **New states**: a command the actor's animation state machine does not have, a group of clips of your own. What a
  command it has plays can be changed ([commands](#what-a-command-plays)).
- **glTF models** of several materials, skinned models and their animations (a mesh of one material: [Models from glTF](#models-from-gltf)).
- **New skeletons**: a model with bones of its own needs a clip for every state the copied state machine uses.
- **Retargeting** in `animations`: a file of another skeleton is not fitted to the actor's, but for one its `from` plays
  so already. A [typed patch](files.md#typed-patches-changing-keys-not-whole-files) of the actor's Animation component
  can give it one, retargeted, when the skeleton it was made for is beside it
  ([alias](content.md#a-game-file-at-another-path-alias)).
