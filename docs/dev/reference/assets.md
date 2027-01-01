# Assets

How a content mod's skins, models and animations are made into the game's files on the player's PC, and what is known
of those formats. What a mod sees is [Assets](../../modding/assets.md) in the modding docs. Everything is
made from the mod's own files and the player's own game the first time the game starts with the mod, and kept in
`modcache/`: never a file of the game or one made from it in a mod or the repository.

| What | Where |
|---|---|
| Skins and the checks of a mod's model and animations | `game/crates/content/src/assets/mod.rs` |
| Models (BFRES): read, checked, renamed | `game/crates/content/src/assets/bfres.rs` |
| Textures (BNTX), BC7 blocks, a mod's PNG or KTX2 images | `game/crates/content/src/assets/{bntx,bc7,png,ktx2}.rs` |
| A mod's sound made one of the game's streams (BWAV) | `game/crates/content/src/assets/bwav.rs` |
| The output recipes (`bntx:`, `bwav:`, `zs:`; an alias's `game:` is the stage's, `make_copy`) | `game/crates/content/src/assets/recipe.rs`, `game/crates/api/src/loader/stage.rs` |
| An animation file of the game's clips (`animationFile`): the copy, the clips' events, the writer it shares with `mod anim` | `game/crates/content/src/assets/{clips,animevents,resfile}.rs`; made by `make_clips`, `game/crates/api/src/loader/stage.rs` |
| What an actor's commands play (`commands`): the actor's command file (ASB) copied and changed | `game/crates/content/src/asb.rs`; made and served by `Step::commands`, `merge.rs` |
| A mod's glTF model, drawn by the world layer (not a game file) | `game/crates/content/src/assets/gltf.rs`; [World](world.md#shapes-and-models-in-the-scene) |
| The checks | `cargo test -p content` |

## Skins

The copied actor's model is `Model/<ModelProjectName>.<FmdbName>.bfres.zs` (its ModelInfo component's names). A skinned
actor's model is a copy of it, `Model/<project>.<FmdbName>.bfres`, `project` being its own `<word>_<id>` (its
ModelInfo's ModelProjectName and its ActorInfo row set to it by the content stage), whose materials name `<project>_<n>`
for each texture the skin gives, in place of the game's. `Tex/<project>_<n>.bntx` is the mod's PNG made a BNTX in the
game texture's own colour space and channels, encoded BC7 or left RGBA8; a texture the game has no file of is taken as
sRGB colour. Every other texture and byte of the model is the game's.

## The formats

- **BFRES** (`bfres.rs`): the header `"FRES    "`, version 10.x (the game's are 10.4.0); a string pool (`_STR`) and a
  relocation table (`_RLT`); one model (FMDL) with its skeleton and materials; a material (FMAT, 0xB0 bytes) names its
  textures by an array of string pointers at +0x20, the count at +0xA2; a skeleton (FSKL) its bones (0x58 bytes each,
  the count at +0x38). A rename changes no structure: the new names are strings added to the pool (in the room between
  the pool and the GPU buffers, or before the relocation table, which moves), and the pointers are set to them. Every
  offset is checked before it is read.
- **BNTX** (`bntx.rs`): header version 4.1.1, platform `"Ounc"`, one BRTI, its data in a BRTD at 0x1000, the
  relocation table after it; the texture block-linear in the Switch 2's GOB (the Tegra X1's with the offset bits 5 and 6
  swapped), the block height of a level the first's lowered to its rows. R8G8B8A8 and BC7, unorm or sRGB, are written;
  BC7 by the port of bc7enc (`bc7`).
- **BWAV** (`bwav.rs`): DSP-ADPCM, one or two channels, with a loop; the layout is the one `host/audio_source.h` reads.
  Opus (codec 2, `bwav/opus.rs`), the title's music stream (`Sound/Resource/Stream/Dm_Title_0005.bwav`): 6 channels,
  pans 0 to 5, each its own data (an Opus header chunk `0x80000001`, a data chunk `0x80000004`, then each 20 ms packet
  as a big-endian length, its final range and its bytes), every channel's data the same size (833,170 bytes: 4,930
  packets of about 161 bytes, 64.4 kb/s) at a fixed stride from 0x200 (0xCB6C0). The stream's first second is a
  prefetch in `Sound/Resource/Event_Dm_Title_0005.bars.zs` (a BWAV at 0x700 with the stream's CRC and its channel
  table, the stream's offsets included: 0xCB8C0, 0x196F80... at each channel's +0x30), and the game reads each channel
  on from those offsets: a made stream keeps every channel where the game's is (measured 2026-12-01: six tones, one a
  channel, only the first heard while the channels sat elsewhere).

- **Animations** (`clips.rs`, `resfile.rs`): a BFRES 10 with no model; each clip an FSKA record (0x50 bytes) and a block
  of its own (bones of 0x38 bytes, their base values, curves of 0x30, the curves' frames and keys), which no other clip
  shares. A curve's value is `key * scale (+0x24) + offset (+0x28)`; with flag 0x0800, as in nearly all, its keys start
  with two floats, the scale and the offset of the slopes. `rootScale` multiplies all four on the root's scale curves.
- **Command files** (`asb.rs`, `AS/*.root.asb`, version 0x41B): a header, the commands (0x30 bytes from 0x80: the
  name, the node each starts at), the nodes (36 bytes: a type, the place of their data, a 16-byte number of their own),
  their data, other tables, the names last. A node of type 3 plays one clip: eight words, the second its clip's name,
  then a count and a start for each of six kinds of links, then the links' places. Several commands may reach one node, so
  no node of the game's is changed. A command given a clip starts at its own node when that plays it, else at the first
  of the game's nodes that does (never one made here for another mod's change). Where none does, it gets a node of
  its own, a copy of the one it started at when that plays a clip (its links kept): the node table is written again
  after everything else, with the new nodes, their data and the names after it, and the header says where. The copy is
  `AS/<actor>.root.asb` for a new actor, `AS/<actor>_Ls.root.asb` for a changed one, the actor's `ASRef` names it, and
  `AnimationEvent/AsNode/<it>.root.baev` is a copy of the game's, which goes by the nodes' numbers. Checked on every
  command file of the game (919): each written again with half its commands changed, and read back.
- **Animation events** (`animevents.rs`, `AnimationEvent/Animation/*.baev`): a `BFFH` header, the same in all but its
  sizes, then a record for each clip by the FNV-1a 32 of its name, sorted; its groups, tracks (`FloorContact`,
  `WeaponBlur`), events and their parameters. The game loads the file only for an animation file that embeds an empty
  `LoadAnimEventSet.flag`, by the name written **inside** the animation file (`<name>.anim`), not by its path: a copy
  under another path has the events of the file it was copied from.

These were read from the game's own files on a PC with the game; each writer remakes the game's files byte for byte, or
renames them leaving every other byte as it was, as the game-free tests check against vectors with no game data.

## Models and animations of a mod

`content.model` serves a model file the mod brings; the start checks it against the copied actor's model and says in the
log which bones the actor's components name that it lacks. An actor's `animations` puts `.anim.bfres` files of the mod in
its Animation component's `AnimationResources`, before or after the game's; each is checked against the actor's model,
and the log names its clips and the bones it moves that the model lacks.

**One the mod's patches make** (`{ made }`) is made by the merge, after the stage, so the stage cannot know whether it
is there. It writes the file's path into the op that adds it, to the component and to the row, as `"$ifFile"`
(`patch::IF_FILE`), and the merge leaves out an op whose file neither the layers nor the game have
(`Patch::without_absent`, in `Step::read_patches` and `pack::make`), once the asset patches are applied; so does the
view of a content module lower in the list (`loader/view.rs`). A patch a mod writes has no such condition: the key is a
note there, as every `$` key. The game does not add an actor whose list names a missing file: in a run, copies of a
cucco with one first or last in the list never appeared, and a copy without one did. Named in another case than its own,
the file was served and the copies did not appear either (most likely as the resource size table has no entry by that
name), so that is a missing file too. The merge asks once for each file (`Step::named`), so an actor's two lists have
one answer. A reload while the game runs may still hold the file back, and then the actor is missing until the next
start. The ops of such a list count on no other: those before the game's all go in at its start, the last of them first.
The spec's `made` line beside the `anim` one has the check say why the file is missing.

**The row too.** The actor's `ActorInfo` row has an `AnimationResources` of its own: the same files in the same order as
the component's in each of the 148 actors compared, people, animals and objects. A run in which only the row of a copied
character was changed showed the clips of the added file, so the row is read; whether the component is read too is not
known, and both are written (`plan/outputs.rs`, `animation_rows`: rows ops that add inside the row, so two mods'
changes of one game actor's are both there). The game's rows have no empty list: a row with no files has no
`AnimationResources`, so a row add at a list's start or end makes the list (`patch/apply.rs`, `apply_row`), as the pack's
component patch does for a list neither the file nor its parents have (`pack.rs`, `patch_doc`). A retargeted file's entry
has `IsRetarget` in both and `RetargetModel` in the component only, as the game's do; `{ from }` copies them. **The game's own files** (`{ game }`, `{ from }`) are read from the player's game
as the outputs are made: `GameFiles::animations_of` is an actor's list. They are named in the lists and checked as a mod's
are; nothing of them is copied.

**What is said of a character.** `Content::notes`, as the outputs are made, kept in their folder (`notes.txt`, with what is
said of the ways, `Content::way_notes`, and of a map's ground, `plan/ground.rs`) and said at each start: no clip of a walk (`WALK_CLIPS`) for a walker of a routine, none of standing (`WAIT_CLIPS`) for a walker or a
new actor with a schedule. Of the game's 342 people and animals with a schedule, 18 have no clip of standing and are given
one by their schedules and talks wherever they are; of the 75 whose schedules walk a rail or go home, one has no walk, a
poe that floats along (its `MovingAS` is another). So both are said and neither is refused.

**Seen in a run** (Windows, RTX 3080, Kokiri Forest as a child, 2026-11-29, hidden): of two copies of one body with no clip
of standing, the one given another actor's files (`{ from }`) stands, the other holds its arms out; of two copies of one
with no walk, each with a patrol of its own, the one given a file of the game's (`{ game }`) walks its path round and round,
the other stays where it is placed (in two places).

`longshot-mod skeleton` writes a model's bones
as glTF from the player's game, and `longshot-mod anim` writes a glTF's animations as an `.anim.bfres` of the mod's own
curves.

## glTF to BFRES: a mesh in a copied model

The game's models are BFRES 10.4 with data the community's tools do not write (the mesh programs' per-shape data among
it), so no model is written from nothing: a mod's mesh is put **in a copy of a game model**, on the player's PC. One
writer, `content::assets::bfres::mesh`, puts both kinds:

- a [static mesh](../../modding/assets.md#static-meshes) (`bfres::static_mesh`: an actor's `mesh`, and props): a
  `.lsmesh` (which `mod mesh` makes of a glTF, with no game file) in the shape of that name, bound to the root bone
  (whose transform must be the identity), every attribute of the shape one it writes, the layout as it is;
- a glTF model (`bfres::model_mesh`: `model({ gltf })`): the model's one shape, or the one whose material names the
  texture `wears` gives, on the shape's own bones (a weighted shape's mesh wholly on the bone most of its vertices are
  mainly on: its `_i0`'s first component), an attribute the mesh does not give the shape's own most common value.

Everything of the copied model stays (its materials, shader assigns and options, skeleton, per-shape data); only the
shape's vertices, indices and bounds are the mod's. A mod ships only its own geometry and image, never the game's model.

- **The shape** (FSHP, 0x60 each from FMDL +0x28, FMDL +0x6A their count): +0x18 its meshes (0x38 each), +0x38 its
  boxes, +0x40 its spheres, +0x52 its material, +0x5A its bone count a vertex (0: rigid in its bone's space; 1: each
  vertex on one bone; 2 and more: weighted), +0x5B its meshes' count (LODs), +0x5C its morph targets (none taken). A
  material (0xB0 each from FMDL +0x38) names its textures at +0x20, their count a u8 at +0xA2.
- **The vertex layout is the shape's own** (FVTX +0x08 attributes, 0x10 each: name, format, offset, buffer; one to 16
  buffers): each attribute written from the mesh by its name (`_p0` position, `_n0` normal, `_t0` tangent, `_u0` UV;
  a static mesh's `_w0`/`_i0` full weight on the root's slot and `_c0` white; a glTF model's `_c0` its `color`
  (`skin-color`) when it has one, anything else the shape's own most common value as written). Formats written:
  16x4, 16x2 and 32-bit floats, 16x2 unorm and snorm, 10:10:10:2 snorm, 8x4, 8x2 and 8 unorm, snorm and uint, and a
  bone index's 16, 16x2 and 32-bit integers. A glTF model's UV past 0..1 makes a 16x2 unorm UV a 16x2 float one, and a
  position or UV past 8 makes `_p0` 0x1805 and `_u0` 0x1705, each buffer's attributes laid out again one after the
  other and its stride (FVTX +0x38's array) theirs: the game's vertex fetch takes the format from the attribute, its
  shaders read floats either way. A static mesh's layout is never changed.
- **The memory pool** (header +0xB0 its info: +4 size, +8 offset; +0xA8 its object) grows: what it held stays (the
  other shapes' buffers), then the indices (u32) and each vertex buffer, 8-aligned, the pool 0x1000-aligned, put where
  the relocation table's section 4 (the pool's object) starts. Everything from there on moves as one, with every
  pointer and section offset past it, the header's table offset and size, `_STR`'s offset of the next block and the
  header's 32-bit offset of the file's name when it is past it.
- **The meshes**: the shape's every LOD draws the mesh, its sub-mesh count set to 1 (a LOD left at five, four of them
  empty, was not drawn by the game); its boxes the mesh's, its one sphere round them.
  Every other shape's meshes draw nothing (index counts 0).
- The copy is then renamed as a skin's (`<word>_<id>.<FmdbName>`): the FMDL keeps the copied model's name, since the
  model dictionary's node is keyed by it. In the same pass a skin's textures are renamed (`<word>_<id>_<k>`, made of
  its images) and a model's `gameTextures` (to other game textures: the game finds each by name, `Tex/<name>.bntx.zs`).
  A glTF model's mesh goes in before the rename, a static mesh's after it.

The world layer still draws a glTF as a static mesh of its own (`content::assets::gltf`,
[world layer](world.md#shapes-and-models-in-the-scene)) as a fallback, and `content.model` takes a BFRES file the
author made. Not yet: skinned meshes and their skeletons (a weighted shape's vertices carry bone indices and weights,
and its skeleton the mod's bones).

**Clips of the game's** (`animationFile`) are an output of the plan with no bytes, `OutputFile::Clips`: the stage copies
them out of the player's own files (`Rom::game_original_later`, never another layer's) as it writes the mod's folder.
Unpacking the game's files is most of that, so up to eight are unpacked at once, on threads (`make_clips`), and no more
are in memory; when one cannot be read, it is tried once more and the rest are read one at a time. Its key (`clips_key`)
has the picks, the game's build and the sizes of the files they come from, so a start that finds the file made reads
none of them. The file and its events' are kept in `made/` as the mod's sounds are, and a change elsewhere in the mod
links them; not when a clip was left out, which is added to the folder's `notes.txt` and said at each start. When a file
of the game's is there and cannot be read, nothing is written, and the next start tries again.

## What a game run has to confirm

Runs have shown a mod's clip ([puffed-cucco](../../modding/examples/puffed-cucco), made by `mod anim`; and a file of the
game's, changed): it plays in place of the game's of the same name with `order: "last"`, and not with `"first"`: of two
clips of one name the last file's was played (seen with copies of a cucco only; no sound was listened to). No
run has shown a skin on a game's own model or a `.bfres` model of a mod yet. A first run should confirm:

- A skinned actor ([red-cucco](../../modding/examples/red-cucco)) draws with the mod's images, the right way
  up and in the right colour space, with BC7 and RGBA8 both.
- A model given with `content.model` draws, and the bones the log names as missing are the ones that do not move.
- A replaced music stream plays and loops (also in [Content](content.md#what-a-game-run-has-to-confirm)).
