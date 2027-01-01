# Content: adding items, actors, models, placements, texts, flags and sounds

A mod can **add** to the game, not only change it: a new item, a new enemy or character, a model of its own, an actor
placed in one of the game's maps, a path through a map and a villager's day along it, new texts and message files, flags
of the game's own list, its own music in place of the game's, and any typed patch. The game reads its definition tables while it loads, before a script's first
frame, so what a mod adds is declared in a **content module** that runs once at the start (as Factorio's data stage
does), and Longshot makes the game's own kinds of files of it on your PC. The reference is
[longshot/content](reference.md#longshotcontent); how the game defines these things, and what is confirmed, is
[docs/dev/reference/content.md](../dev/reference/content.md). The example is
[seven-rupee](examples/seven-rupee).

**The game's names** (the actor to copy, the map, the item, the label, the model) are your own game's: these pages show
a few as examples and list none. Your game lists every one on your PC: [`Longshot.exe mod data`](tools.md#data), which the
launcher shows as the docs' Game data page.

> **Preview.** Built from reading the game's files; the feature tests ([a mod's own tests in the game](../dev/developing.md#run-the-game-for-a-test)) are its only runs in the game, and the list below says what they have not yet confirmed. [docs/dev/reference/content.md](../dev/reference/content.md#what-a-game-run-has-to-confirm)
> lists what a first run will confirm.

## In short

A new rupee worth seven, and a pot of the mod's own that drops it, declared by the mod's content module
(`src/content.ts`, named by `mod.toml`'s `"content"`), which runs once while the game starts:

```ts
import { actor, item, place } from "longshot/content";

const rupee = item({                        // a copy of the blue rupee, worth seven green ones
  id: "Rupee7",
  from: "Obj_Rupee_Blue",
  name: { en: "Seven Rupee" },
  pouch: { BundleActorNum: 7 },
});
const pot = actor({ id: "LuckyPot", from: "Obj_Pot_A_01" });
place({ id: "LuckyPot1", map: "KokiriForest", age: "child", actor: pot, position: [-77, 117, -4],
  params: { Drop__DropActor: rupee } });   // each declaration returns its game name, for the next
```

Then the mod's script gives it like any item: `items.grant(":Rupee7")`. The whole mod, with its colour and its tests,
is [seven-rupee](examples/seven-rupee).

## The content module

```toml
id = "local/seven-rupee"
runtime = "js"
content = "src/content.ts"
entry = "src/main.ts"
permissions = ["content.add", "items.grant"]
multiplayer = "all"
```

`"content"` names a module of the mod, TypeScript or JavaScript: the game compiles `src/content.ts` as it loads it, as
it does the entry ([How TypeScript runs](scripting.md#how-typescript-runs)). It runs **once**, while the game starts, before the game reads its first
file, and never again in that session:

- It has **no game**: no frames, no events, no state. It imports only `longshot` (the version, `has()`, the errors),
  `longshot/log`, `longshot/content`, `longshot/settings` (its `get` only: the mod's own values, read only),
  `longshot/files` and the mod's own files, its JSON files too ([a mod's own files](data-files.md): a table of items
  imported `with { type: "json" }`, or read at the call with `files.textSync`). It can read the game's data at the call,
  as the mods above it in the list left it ([ordered reads](#in-the-content-module-ordered-reads)). The entry imports
  `longshot/content` too, for [`read`](#reading-the-games-data), but declares nothing: a declaration there is
  `ContextError`.
- What it declares is kept by the mod's files and the values of its settings marked `restart`: change one of those
  (in the Mods tab, the launcher, or the mod's own `settings.set`) and the content module runs again at the next start,
  with the new values. It also runs again at the first start after Longshot (or the game) is updated, so what it asked
  `has()` is asked anew. A setting without `restart` is read as it is at the start, and a later change of it is not seen
  until the module runs again. A setting of scope `save` reads its default there (no save is loaded).
- It needs the permission **`content.add`** (the player is asked: "Can add new items, characters and places to your
  game"), or, for a module that only gives [typed patches](#typed-patches) and [files of its
  own](#a-file-of-your-own-by-a-setting-serve), **`content.patch`** alone. Without the grant it
  does not run, and nothing is added; each declaration needs its own (`patch`, `serve` and `particleLimit` need
  `content.patch`, the others `content.add`).
- A mod with `content.add` cannot be `multiplayer = "local"`: what it adds is part of the world everyone plays in. A
  module of typed patches and `serve` alone may be, as a mod's `patches/` and `romfs/` files may.
- `"entry"` is optional with a content module: a mod that only adds things needs no script.
- A throw in the content module (a declaration refused, your own bug) adds **nothing** of the mod's content. The rest of
  the mod still loads. The player gets one notice as play begins, and the mod's line in the Mods tab says why and asks
  them to tell you; the log says it too. An update of Longshot runs the module again, so test your mod on the new one.

What it declares is **data**: the same declarations make the same files on every PC. Longshot keeps them by the content
of your script files (and by the path, size and time of writing of the mod's other files, the data it may read), so on
the same Longshot an unchanged mod runs no content script at the next start and makes nothing again. A module that read
the game's data is kept by what it read too: it runs again when a file it read would read otherwise
([kept with the plan](#in-the-content-module-ordered-reads)). A change of
a script file runs the content module again: at the next start, or while the game runs for a folder mod
([hot reload](dev.md#files-content-and-patches)), its new files served from the next time the game reads them (a file it already holds is not read
again: [files](dev.md#files-content-and-patches)). The log says what each mod's content came to, and
whether its module ran or its kept plan was used:

```
mods: mooki/rupees: content: 1 actor, 1 item, 1 place (its module run, made now), 4 ms
```

## Names: ids and game names

Each thing you declare has an **id** of yours (a letter, then letters and digits, at most 24) and gets a **game name**
made of it, which is what the game sees:

| You declare | Its game name |
|---|---|
| `item({ id: "Rupee7", from: "Obj_Rupee_Blue" })` | `Obj_M37444242_Rupee7` |
| `actor({ id: "LuckyPot", from: "Obj_Pot_A_01" })` | `Obj_M37444242_LuckyPot` |
| `model({ id: "Lantern", ... })` | `M37444242_Lantern` |
| `animationFile({ id: "Moves", ... })` | `M37444242_Moves`, and its clip `Go`: `M37444242_Moves_Go` |
| `place({ id: "LuckyPot1", ... })` | `0x` and 16 hex digits: the placement's id |
| `flag({ id: "ChestOpened", kind: "bool" })` | `M37444242.ChestOpened` |
| `light({ id: "Lamp", ... })` | `M37444242_Lamp` |
| `grotto({ id: "Den", ... })` | `M37444242_Den`, in the log; its parts' placements each have an id of their own |

`M37444242` is your mod's **word**: `M` and the FNV-1a 32 of its id (`local/seven-rupee` here). The first part of an
actor's name is the one of the actor it copies (`Obj`, `Enemy`, `Npc`...), as the game names its own. A game name is at
most 63 bytes: a long category leaves less room for your id. No game file and no other mod has your names, and they are
the same at every start, on every PC: a save keeps them, and a placement's check is the same check every session.

For an `item` copied from an `Obj_` actor, `lateName: true` gives it a name like `Zed_M37444242_Rupee7`. Its rows sort
after `Pouch_` rows, so adding the item leaves their indices unchanged. Its pack and rows still copy the actor in
`from`. Check that the pickup works with the new name since the game can use the prefix to identify actors. The default is `false`.

If you set `lateName`, add `"content.item.lateName"` to `requires` in your mod manifest. Older builds can then flag
the missing feature before loading your content. The order of mods' rows no longer decides which item a button has
(the game's own come first), so a new mod does not need `lateName` for that. Before changing this option for an
existing playthrough, migrate any stored references to the old actor name. If your mod cannot migrate them, keep the
original setting for that save.

Each declaration returns its game name, to use in the next: an item placed by a pot's `Drop__DropActor`, a model given to
an actor. The runtime takes your ids too: `items.grant(":Rupee7")` (`:` and an id: your own mod's), or
`items.grant("local/seven-rupee:Rupee7")` from another mod; `items.held` and `actors.list({ type })` the same, and so do
`game.flags` and `flagChanged` for your [flags](#flags): `flags.get(":Seen")`.

## Actors

```ts
import { actor } from "longshot/content";

const red = actor({
  id: "RedOctorok",
  from: "Enemy_Octorok",
  components: { Life: { "LifeParameters/MaxLife": 12 } },   // a component's values (below: Components)
  rows: { GameActorInfo: { ModelVariationFmabFrame: 2 } },   // its row in one of the game's actor tables
});
```

A new actor is a **copy** of an existing one (`from`): its pack (`Pack/Actor/<from>.pack.zs`), as your PC's game has it
(and as the mods above yours in the list changed it), under the new name. It may copy one of your own actors too, one
declared before it. It behaves as the actor it copies; what you change is its parameters, its table rows and its model:

- **`components`** (and `params`, the same with `Ref` always added): changes of its component files, [below](#components).
- **`rows`**: changes of its rows in `ActorInfo` and `GameActorInfo` (and `PouchActorInfo`, for an item): paths in the
  row and their values. Its rows are copies of the copied actor's, set where the row has the path, added where not; a
  relative value (`{ $mul: 2 }`, below) changes the copy's number.
- **`model`**: a model of yours (below), in place of the copied one.
- **`skin`**: images of yours in place of textures of the copied model, and **`animations`**: animation files it gets: yours,
  clips picked from any of the game's ([Assets](assets.md#clips-of-the-games-animationfile)), one your mod makes from
  the game's with a patch ([Assets](assets.md#an-animation-file-your-mod-makes)), or the game's own whole: a
  character's that has no walk, say, from one that does ([Assets](assets.md#the-games-own-animations)).
- **`commands`**: what it plays when its behaviour asks for `Run`, `Wait` or another animation command: a clip of its
  animation files, or what another command plays ([Assets](assets.md#what-a-command-plays)).
- **`name`**, **`holds`** and **`range`**: a character's, [below](#characters).

It behaves as what it copies, unless you give it a behaviour of your own: a [scripted component](behaviour.md) (`scripts`)
or a changed copy of its [behaviour tree](behaviour.md#trees), [new nodes](behaviour.md#new-nodes) and all.

**A copy of a character that passes through the ground falls through it.** Some of the game's characters have a
physics that does not stand on the ground: its character controller's `DefaultMoveState` is `"Free"` (a Kokiri's
physics file is then named `..._ThroughGround`). Several of the Kokiri children are, and a few dozen Hylian, Goron and
Zora characters, shopkeepers among them; so are the flying ones (fairies, Poes), whose copies were not tried. To tell
one, read its physics from your mod's entry script (with `content.read`, [below](#reading-the-games-data)):
`(await read.component("Npc_Kokiri_009_Child", "Physics"))?.ControllerSetPath?.PathCharacterController?.DefaultMoveState`,
the actor by its game name or your actor's id (`":Id"`). The game holds its own one where it is; a copy, under its new name, is
not held. It falls from its first frames and the game takes it away about two seconds later, far below the floor:
after [`actors.spawn`](actors.md#spawning) settles with its key, `actors.list({ key })` comes back empty. A game run
has shown it for copies of `Npc_Kokiri_009_Child`, `Npc_Kokiri_002_Child`, `Npc_Kokiri_011_Child` and
`Npc_Hylia_050_Child`, each beside the game's own, which stood. Give such a copy a physics that stands: the same file
without `_ThroughGround`, when the pack has it (`add: [{ ref: "PhysicsRef", file:
"Component/Physics/Npc_Kokiri_WC_001.engine__component__PhysicsParam.bgyml" }]` for `Npc_Kokiri_009_Child`), or
another actor's (`add: [{ ref: "PhysicsRef", from: "Npc_Kokiri_011_Child_NoThroughGround" }]`), with values of
it changed as it is copied (`set`, paths and values as `components` takes them: `add: [{ ref: "PhysicsRef", from:
"Npc_Kokiri_011_Child_NoThroughGround", set: { "<path in the component>": value } }]`; only with `from`, not with `file`). Both copies of
`Npc_Kokiri_009_Child` stood in the run. Changing only `DefaultMoveState` to `"OnGround"` does not help (tried on
`Npc_Kokiri_009_Child`'s copy).

### Characters

```ts
const guard = actor({
  id: "Guard",
  from: "Npc_SomeVillager",
  name: { en: "Guard", fr: "Garde" },            // over its texts; false: no name
  holds: { right: "Npc_Equipment_003" },         // an actor in a hand
  range: 120,                                    // lives and is drawn within 120 of the player
  animations: [{ from: "Npc_SomeGuard" }],       // the clips its body lacks
});
```

**A name** is the one shown over the character's texts, in every language you give
([texts](#texts)). The game shows the text `<actor>_Name` of `ActorMsg/Npc.msbt` for the actor its ActorInfo row's
`ActorName` says, when its GameActorInfo row has `HasSpeakerName`; `name` writes the three, and `false` takes the last
away. A character copied with neither goes by the name of the one it was copied from, in every language.

#### What a character holds

`holds: { right, left }` puts an actor into a hand (or both): one of the game's `Npc_Equipment_...` (its people's spears,
brooms, buckets and lamps), or your own copy of one with a model of yours. `holds: { from }` takes all that another of the game's
characters holds and wears, where that one has it (a mask on its head, two tools). It is the character's `EquipmentUser`
component, another actor's copied into its pack, so not with a change of that component in the same `actor()`.

The hands are the bones `Weapon_R` and `Weapon_L`, which the body's model must have (the game's people's have). What a
character does with what it holds is its schedule's: a [patrol](#a-patrol) or a [schedule](#a-schedule) keeps it in its hands, or puts it
out of sight with `holds: false`.

#### How far away

A person of the game's lives and is drawn within 80 of the player (the map's units), and its files are read within 180.
Past that it is not there: it does not walk, and stands at its place when the player comes near. `range` changes that for every one
of the actor: one distance for living and being drawn (its files read 100 sooner), or `{ active, drawn, loaded }`, each
from 1: `active` and `drawn` to 2000, `loaded` to 2100. A single
placement is made farther away with `place({ createRange })`. Each actor that lives is work in every frame: widen the
few a scene needs.

### A talk of its own

A copy of one of the game's characters talks as that character does: its schedule (its `AISchedule` component) starts
the character's own talk as Link talks to it, an event flow that names its cast, and the game makes each one of the cast
it does not find (a second of the character, the friend it talks with) for as long as the talk lasts. **`talk`** gives
the copy another talk: the name of an EventSetting row (`RSDB/EventSetting`) that every schedule of its copied schedule
starts in its place (the default's and the story's, each the one talk; its other entries, a near balloon, go). The row is
one of the game's, or yours: a row your [patch](files.md#typed-patches-changing-keys-not-whole-files) adds, copied from
one of the game's, its `FlowchartFileName` the flow it plays. Take a talk whose only character is the one who started it
(`Npc_EventStarter`: whoever Link talks to), so no one else is cast in:

```ts
patch({ target: "RSDB/EventSetting.Product.111.rstbl.byml.zs",
  rows: [{ op: "add", key: "Mb_Talk_Smith", from: "Npc_Hylia_001_Adult_D_T" }] });
patch({ target: "RSDB/GameAnalyzedEventInfo.Product.111.rstbl.byml.zs",   // what its flow uses: without it, no talk starts
  rows: [{ op: "add", key: "Mb_Talk_Smith", from: "Npc_Hylia_001_Adult_D_T" }] });
actor({ id: "Smith", from: "Npc_Hylia_035_Child", talk: "Mb_Talk_Smith" });
```

With a [schedule](#a-schedule) as well, the talk goes into the same schedule, its `states` included. A copy of your own
actor with a `talk` changes the schedule that actor has, its `states` too. The talk is a change of the `AISchedule`
component, so an actor has it or a change of that component of its own (`components`, `add`, `remove`), not both. An
older Longshot refuses the field: ask `has("content.actor.talk")` first.

### Changing the game's actors

A copy is a new actor, placed where you place it. To change **the game's own** actor, every one the game places, give
the same kit to `changeActor`:

```ts
import { changeActor, modelOf } from "longshot/content";

changeActor({
  actor: "Enemy_Octorok",
  components: { Life: { "LifeParameters/MaxLife": 12 } },
  skin: { Mt_Body_Alb: "skins/red_octorok.png" },
});
```

It takes `model` (yours, or a game model's: `modelOf`), `skin`, `components`, `add`, `remove`, `rows` (the actor's own
rows in `ActorInfo`, `GameActorInfo` and `PouchActorInfo`: set where the row has the path), `animations`, `commands`,
`holds`, `range` and [`gameParams`](#game-parameters), as `actor()` does, and `sounds`, another game actor's sounds ([below](#sounds-of-another-actor)); not `scripts`
and not `id` (it is the game's actor, under its own name). Its pack is your copy of the game's actor's
pack, changed in place: its own ActorParam with the references you change, its component files with your changes. One
`changeActor` an actor a mod; your own actors are changed in their `actor()`. It is `changeActor`, not `change.actor`:
`change` is the function that changes a placement.

Two mods may change one actor: their changes are made one over the other, in the list's order. Two that change **one
place** (one component's path, one row's field, a component one takes away and the other changes, or a
[`gameParams`](#game-parameters) entry one copies from another actor and the other changes) are a conflict, named in the
log and on both mods' Mods tab lines ("Both a/tough and b/tougher change Enemy_Octorok's Life/LifeParameters/MaxLife:
b/tougher's is used"): the one lower in the list is used. Two that set the same value are no conflict, and what the
lower mod makes of the upper one's change goes on top of it: a relative value (`{ $mul: 2 }`), a skin on its model. A
component the upper mod takes away cannot be changed: then none of the lower mod's changes of that actor are made, and
both lines say so. Turned off, the game's own actor is back at the next start. **Preview**: game runs have shown adult
Link (`Player_Adult`) given Dark Link's model and two songs given ocarinas' models (below); no other change of a game
actor has been run yet.

**A song's model.** The game's songs (`Item_Melody_SariaSong` and the other `Item_Melody_*`) are actors whose model is
a green rupee's (`Obj_Rupee`: their ModelInfo and their `ActorInfo` row name it), so where the game shows a song as an
item, held up as Link gets it from a chest, it shows a rupee. Give the song another with `changeActor`, and it is still
the song: learned when given, with its own text.

```ts
changeActor({ actor: "Item_Melody_SariaSong", model: modelOf("Item_Ocarina_Fairy") });
```

A new item copied from a song (an `item()` whose `from` is `Item_Melody_ZeldaLullaby`) is not that song: in a game run,
a chest that gave one showed the copy's model, then its get event hung, and no song was learned.

### Sounds of another actor

```ts
changeActor({ actor: "Player_Adult", sounds: "Enemy_MiddleBoss_DarkLink" });
```

`sounds` gives one of the game's actors another game actor's sounds, and keeps its own for whatever that one has no
sound for. Each actor plays its sounds through a **sound set** of the game's sound links
(`SLink2/slink2.Product.<n>.bslnk.zs`), named by its SLink component's `UserName`: for each thing that sets a sound off
(an action of the actor, a value of one of its properties, a sound it always plays), its set names the sound. With
`sounds`, the actor's own set is made again from the two: the other actor's sounds, then the actor's own for each
moment the other has no sound for. Adult Link given Dark Link's set steps, rolls, jumps and swings with Dark Link's
sounds, and keeps his own for climbing, swimming and his items, which Dark Link never uses. The actor's set also loads
the other's archives and choice assets (the sound lists, `Sound/ResourceListPack/BarslistPack.Product.<n>.byml.zs`),
so both sets' sounds are there when it plays them.

This short form can play two sounds for one move: the game's code asks for some of an actor's sounds by name, and those
stay. Adult Link given Dark Link's sounds this way has two voices in most of his sword and dodge moves (a slash, a roll, a
jump), his own and Dark Link's. The options below say which of his own to leave out ([an example](#an-example-dark-links-moves-in-one-voice)).

Changing its SLink's `UserName` instead (`components: { SLink: { UserName: "Enemy_MiddleBoss_DarkLink" } }`) puts the
other set in place of its own: everything the other set has no sound for is silent. A change gives one of the two, not
both.

**Which of its own sounds it keeps.** The game fires one moment of an actor (a roll, a swing) under several names at
once, and two sets often name the same moment differently: Link's roll sound is on one name, Dark Link's on another.
`sounds` as an object says which of the actor's own sounds play beside the other's:

```ts
changeActor({
  actor: "Player_Adult",
  sounds: {
    use: "Enemy_MiddleBoss_DarkLink",
    own: "moves",                 // the default
    voices: "theirs",             // only Dark Link's voice lines, but those kept or mapped
    keep: ["Swim*"],              // own sounds played even where Dark Link's sound the moment
    drop: ["EquipmentNoise"],     // own sounds never played
    skip: ["Death_Omen"],         // Dark Link's sounds no trigger plays
    map: { "Damage_S_*": "Vo_Damage_S" },  // own sounds played as one of Dark Link's
  },
});
```

| `own` | the actor's own sounds |
|---|---|
| `"moves"` (the default, and what the plain name gives) | only for the moments the other set has no sound for: an action the other set has under any name of its slots is the other's alone, and in an action of its own where one of its sounds is one the other set has too (the same name), only that one plays, as the other's. Two sounds of a moment can still play: one the game's code asks for by name (below), or one on an action of another name that the game sets off with it |
| `"all"` | for every action, property and always-played sound the other set lacks by its exact name, even where the other set sounds the same moment under another name: both may play at once (a roll's own sound beside the other's) |
| `"none"` | none, but those `keep` names: the other's sounds, and its own archives loaded for nothing else |

**Sounds the game's code asks for by name** play beside the other's by `"moves"` and `"all"`, unless the other set has
that name too (then the other's plays): they are on no action, so the merge cannot tell which moment they belong to.
With the plain name, adult Link given Dark Link's sounds has two voices as he rolls, jumps, side steps, flips back,
swings, jump attacks, spins and dies (his own line, asked for by name, and Dark Link's, on the action), and most of his
spin attacks play two effects too (his `RotationCut_Charge*` and Dark Link's `ChargeAttack`). `voices: "theirs"` leaves out all of his
voice lines, also where Dark Link has none; `drop` leaves out a sound by its name, in every move that asks for it. Where
the other set sounds only some of those moves, `map` the name to the other's sound and `skip` that sound's own triggers:
it then plays once each time the code asks.

`keep` and `drop` are lists of the actor's own sound names (at most 256 each; `*` stands for any run of characters,
matched with case): `sounds(actor)` of `longshot/actors` lists an actor's while the game runs. A kept sound plays
wherever its trigger is, beside the other's for the same moment; one of a name the other set has too plays as the
other's. Where the other set plays the same sound at that moment (under the same name, or as the sound a `map` of this
mod or an earlier one copied), the actor's trigger is left out, so the sound is not doubled. The game's code asking for
a sound by name still plays it beside a moment's. A dropped one never plays, nor a call of the game's code asking for it
by name; `drop` wins over `keep`. In an action of the actor's own whose shared sound is dropped (or skipped, below), its
own other sounds play, so the moment is not left silent. The archives loaded are the same whatever the choice.

These options, and `voices` and `map` below, name a sound together with what it holds: a sound that is a group of
others (a random pick of several, a sequence) plays whole, its members with it. To silence a member, name the group's
sound; a member's own name changes nothing while its group plays. A moment that plays a member by itself plays it
whatever its group's fate: to silence it everywhere, name both.

`voices` says whose voice lines play. The game files each sound in a sound group, and its voice lines in a group of
voices (Link's in `PlayerVoice`, other actors' in `ActorVoice`): a voice line here is a sound all of whose files are in
such a group. By `"own"` (the default) the actor's own voice lines play as `own` says, like its other sounds, so where
the game's code asks for one by name at a moment the other set voices too (Link's `SwordAttack_S_01` beside Dark Link's
`Vo_SwordAttack_S`), both voices play, and `drop` is how to silence the actor's. By `"theirs"` none of the actor's own
voice lines play, but those `keep` or `map` names: the other set's voice lines play where it has them, no moment of the
sets plays two voices but for a line `keep` or `map` brings back (by `own: "moves"`; by `"all"` a moment of the actor's
under another name may still play one of the other's voice lines beside the other's own), and the actor's own effects
(steps, cloth, items) play as `own` says. A mod then lists only the voice lines it brings back: `keep` for the actor's
own (Link's climbing grunts), `map` for one of the other set's in its place. A voice line kept or mapped that the game's
code asks for by name plays when it asks, whatever voice a moment plays then: such a line is the actor's, and the merge
cannot tell when the code will ask.

`skip` is a list of the other set's sound names (at most 256; `*` any run of characters) that no trigger plays: not
the other set's own actions, properties or always-played sounds, nor one of the actor's own that would play it. Two
actors fire some moments of the same name for different things: Dark Link's set plays `Death_Omen` and `Death_WaterIn`
when he lands at the end of his fight, and adult Link fires that landing after every knockdown, so his knockdowns sound
like Dark Link's defeat. `skip: ["Death_Omen", "Death_WaterIn"]` leaves them out (a moment left with no sound at
all is left out of the set). The sound itself stays in the set, so the game's code asking for it by name still plays
it, and so does a `map` entry that names it: `skip` leaves out the other set's moments, not the actor's mapped sounds.

`map` plays some of the actor's own sounds as sounds of the other set that go by another name. The game's code asks
for many sounds by name rather than by a moment, and it asks for the actor's own names: when adult Link is hurt it asks
for `Damage_S_01`, which Dark Link's set has not (his hurt voice is `Vo_Damage_S`), so Link's own voice plays. Each
entry is one of the actor's own sound names (`*` any run of characters) and the name of one of the other set's sounds
(one of its own, not a member of one of its groups) to play in its place; the first entry that takes a name is used, at
most 256. The game's code asking for a `map` name by name plays the other's sound; a moment of the actor's that plays
the name plays it as `own` says (by `"none"` only where `keep` names it too). A dropped name stays silent, and a name
the other set has itself plays the other's already, so neither is mapped. A target the other set has not fails the
actor's sounds change at the start, and the log names it.

| | |
|---|---|
| `sounds` | the game's actor whose sounds it plays (its name, as for `actor`: the set is the one its SLink names; not a mod's own, as a copy has the sounds of the game's actor it copies, and not the actor itself), or `{ use, own?, voices?, keep?, drop?, skip?, map? }` with that name as `use` |
| what it makes | two typed patches of the content stage, of the sound links and of the sound lists (`"links"`, [typed patches](files.md#sound-sets)), applied to the player's own copies of the two files at the start: nothing of the game ships with the mod |
| what it takes whole | an action or a property both sets have plays the other's, with all of its sounds: the actor's own sounds of it play only where `keep` names them |
| memory | the actor's set holds both sets' archives once it is loaded |
| given alone | the actor's pack stays the game's: only its sounds change |
| a shared set | the change is to the actor's sound set: another game actor whose SLink names the same set plays the new set too |
| refused | an actor the game has not, or one with no sound set, or a game with no sound links; with its SLink's `UserName` changed, or the SLink replaced or removed; an `own` other than the three, a `voices` other than the two, a `keep`, `drop` or `skip` not a list of names, a `map` not an object of names (its targets without `*`): the mod's content fails at the start, and the log says why |
| two mods | both apply, in the list's order, each on what the one before made: the sound of the mod lower in the list where both have one, then the other mod's, then the actor's own. The later mod's options (`own`, `voices`, `keep`, `drop`, `map`) apply to all the set holds by then, the earlier mod's sounds as much as the actor's own: a later `own: "none"` leaves out the earlier mod's sounds too. Its `skip` names only sounds of its own other set |

**Preview**: in a game run, adult Link given Dark Link's sounds loaded both sets' archives (`Player_Adult.bars` and
`Enemy_MiddleBoss_DarkLink.bars`) and Dark Link's choice assets, and his own swimming, water and voice sounds opened
as he swam, rolled and was hit. In the same run with the SLink's `UserName` swapped instead, his own archive never
loaded and not one of those opened. The short sounds the game keeps inside the archives are played from memory, so a
run's file trace cannot show which of them played: listen to it in your game.

#### An example: Dark Link's moves in one voice

```ts
changeActor({
  actor: "Player_Adult",
  sounds: {
    use: "Enemy_MiddleBoss_DarkLink",
    // Link's own voices that the game's code asks for by name in a move Dark Link's set voices too
    drop: [
      "RollAttack_*", "Jump_S_*", "SideStep_*", "BackFlip_*", "Death_0*",
      "SwordAttack_*", "BigSwordAttack_*", "Hammer_0*",               // (one-handed, two-handed, the hammer)
      "JumpAttack_0*", "BS_JumpAttack_*", "H_JumpAttack_*",
      "WaveArms_*",                                                   // (an empty bottle's swing)
    ],
    // The spin attack: the game's code asks for Link's voice and sound in every spin, but Dark Link's action comes only
    // in some. So Link's play as Dark Link's, and Dark Link's action plays nothing
    map: { "RotaryCut_*": "Vo_ChargeAttack", "RotationCut_Charge*": "ChargeAttack" },
    // (and Dark Link's defeat, which Link's landing after a knockdown would play)
    skip: ["ChargeAttack", "Vo_ChargeAttack", "Death_Omen", "Death_WaterIn"],
  },
});
```

Link keeps his other voices: hurt, climbing, the shout as he leaves a ledge (`Jump_B_*`). To hear Dark Link when he is
hurt too, `map` his three hurt voices: `"Damage_S_*": "Vo_Damage_S"`, `"Damage_M_*": "Vo_Damage_M"`, `"Damage_B_*":
"Vo_Damage_B"`.

## Components

An actor is made of **components**: its life, its drops, its model, its physics, its behaviour tree's slots... Each is a
file of parameters its actor names by a **reference** (`LifeRef`, `DropRef`, `BSARef`, `ModelInfoRef`; a few have no
`Ref`: `CppExecutorParam`). A new actor can change any of them, get new ones and lose some:

```ts
import { actor } from "longshot/content";

actor({
  id: "Brave",
  from: "Enemy_Octorok",
  components: {
    Life: { "LifeParameters/MaxLife": { $mul: 3 } },     // three times the Octorok's
    Drop: { "DropTableResourceList/0/SubTableList/0/Items/2/DropCreateCount": 3 },
  },
  add: [{ ref: "LiftableRef", from: "Obj_Pot_A_01" }],   // a pot's liftable component, copied
  remove: ["AttentionSenderRef"],
  scripts: ["mymod.Flee"],                               // behaviour.md
});
```

- **`components`**: by the reference, with or without `Ref` (`Life` is `LifeRef`, found through the actor's parents'
  parameters if it inherits it): an object of [paths](files.md#typed-patches-changing-keys-not-whole-files) inside the
  component's file and their values. The copy gets its own copy of the file, changed. **A path may go through a file the
  component names**: a component's value `"Work/Life/LifeParameters/X.game__life__LifeParameters.gyml"` is another
  file of the pack, and `"LifeParameters/MaxLife"` goes on inside it; that file is copied under your actor's name too,
  and the copy names it (four files down at most: the drop above is three). Each file gets its own copy, under the
  first of these names that is free: `<actor>`, `<actor>_<file>` (the file's own name added), `<actor>_<8 hex digits>`
  (its path's hash). So when paths go through several files of one folder and type (an AttentionSender's `ClientList/0`
  and `ClientList/1`), each takes the first of those names still free: usually `<actor>` for the first and
  `<actor>_<file>` for the others. A name is taken by another copy, by a
  file your actor's other changes and adds put in, or by a file your actor already has; one too long for the pack (255
  bytes with its folder and type) or not ASCII is passed over too. With none free the pack is refused
  ("would be made twice"), never merged. A path the file lacks but its parent file has is added to the copy.
- **Relative values**: `{ $add: x }`, `{ $mul: x }` or `{ $atLeast: x }` in place of a value changes the number the game's file has (an
  integer stays one, rounded and clamped to its type's range; a float past its range is refused): your change follows
  the player's game and the other mods' changes of it.
- **`add`**: components it gets, at most 32: `{ ref, file }`, a component file the pack has
  (`Component/<Folder>/<Name>.<type>.bgyml`), or `{ ref, from }`, another actor's component of that reference, copied
  from that actor's pack with the files it needs.
- **`remove`**: references it loses, at most 32: the game's own way, the reference set to `""`. A removal is
  **refused** (and the actor not added: the log says why) when the actor's own behaviour trees have a node of that
  component's name (`LiftableRef` and a node `Query...Liftable...`). The game's code may also use one it expects:
  whether a removal is safe for an actor is for your own test in the game ([what a run must
  confirm](../dev/reference/actor-components.md#what-a-game-run-has-to-confirm)).
- **`scripts`**: the mod's [scripted components](behaviour.md) every one of these actors runs (at most 16).

Which components an actor has, and which paths each has, are the player's game's: read them with
[`read.component`](#reading-the-games-data), or typed by `Longshot.exe mod types --game` ([below](#component-types)).

### Game parameters

Some of an actor's parameters are not components: they are the entries of its **GameParameterTable** (the component
`GameParameterTableRef`), a file whose `Components` name one file each, as `ShowItemReplaceEventParam` (what the
character does when Link shows it an item), `NpcSpecialParam` or `TerrorReceivePosOffsetParam`. A table has a `$parent`
table too: a character's own entries over its family's. **`gameParams`** gives the actor entries of its own, by the
entry's name (at most 16):

- **`from`**: the actor whose entry is copied, from its pack (its table, then its table's parents'), with the files it
  names that only its pack has. Left out: the actor's own entry.
- **`set`**: [paths](files.md#typed-patches-changing-keys-not-whole-files) inside the entry's file and their values (and
  relative values), as `components`' are.

The actor gets its own table: a copy of its own (its other entries and its parent kept) that names each entry's copy.
Its `components` may change the table as well (`GameParameterTable: { ... }`). That change is made first, so an entry
with no `from` is the one the changed table names; one with `from` is refused where `components` changes the same entry.
An `add` or a `remove` of the table beside `gameParams` is refused. `item()`, `actor()` and `changeActor()` take it: ask `has("content.item.gameParams")`,
`has("content.actor.gameParams")` or `has("content.changeActor.gameParams")` first.

**A character that wants an item.** The game's own: Link picks a trade item (the Wake-Up Cucco) in the pause menu and
uses it before a character; the game holds it up and plays the event the character's `ShowItemReplaceEventParam` names
for that item's type (`ShowItemType`), or Link's "This doesn't seem useful here..." where none does: from where Link
can talk to the character (its Talk prompt shown). Talon's entry wants the cucco; a copy of his, with an event of yours
(`Mb_Smith_Cucco`, a row your patch adds):

```ts
actor({
  id: "Smith",
  from: "Npc_Hylia_035_Child",
  gameParams: {
    ShowItemReplaceEventParam: {
      from: "Npc_Hylia_Talon_Child",           // its ShowItemType: the cucco's
      set: { "ShowItemReplaceEventParamList/0/EventName":
               "Work/Event/EventSetting/Mb_Smith_Cucco.engine__event__EventSettingParam.gyml" },
    },
  },
});
```

The event is an EventSetting row's (`RSDB/EventSetting`), named as the game names its own:
`Work/Event/EventSetting/<row>.engine__event__EventSettingParam.gyml` (a row of the game's, or yours: [a talk of its
own](#a-talk-of-its-own)).

### Component types

`Longshot.exe mod types --game` ([tools](tools.md#types)) reads the actor components of **your own copy of the game**
and writes `longshot-components.d.ts` and `longshot-components.json` beside mod.toml (a type for each component type
with its paths and their types, and `ContentComponents`, which `components` takes, with each reference), and
`longshot-ainb-schema.txt` (the node classes of your game's behaviour trees). These files are made of the game's files:
**never commit or ship them** (the examples' `.gitignore` lists them, and `Longshot.exe mod pack` leaves them out).
With `longshot-components.json` in the mod's folder, `mod test`'s fake game checks each item's and actor's
`components` and `params` against it (a component your game's actors have, a path its type has, a value of the path's
type), and lists what does not fit in `game.content`'s `problems`.

## Items

```ts
import { item } from "longshot/content";

const rupee = item({
  id: "Rupee7",
  from: "Obj_Rupee_Blue",
  name: { en: "Seven Rupee", fr: "Rubis sept" },
  description: "A rupee in purple, worth seven.",
  getMessage: { en: "You got a seven rupee!" },
  params: { PouchContent: { BundleActorNum: 7 }, ModelInfo: { "ModelVariationAnims/0/Frame": 3.0 } },
  rows: { ActorInfo: { ModelVariationFmabFrame: 3.0 }, GameActorInfo: { "ModelVariationAnims/0/Frame": 3.0 } },
  pouch: { BundleActorNum: 7 },
});
```

An item is an actor (all of the above) with its row in the pouch's table (`pouch`: paths in its `PouchActorInfo` row,
a copy of the copied item's) and its texts: `name` (its `_Name`), `description` (its `_Caption` and `_GetCaption`: the
pause menu's and the get box's description; the name when left out, else the get message, since a chest's get box
shows it after the get message) and `getMessage` (its `_GetMessage`; the name when left out), in the
`ActorMsg/PouchContent.msbt` of every language. An item with none of the three has no texts at all, and a chest that
gives it may wait for them for ever (not tried in a game run): give it a name.

**An item for Link's bag needs the permission [`save.flags`](permissions.md)**: put it in your `permissions`. The game
remembers what Link has by flags in its save, and the bag takes an item like the Kokiri Sword only when the game's flag
list knows it. With `save.flags`, your item gets a copy of each flag the list has for the item it is made from (an
[`item` op](files.md#rows-placements-texts-flags-and-rails)): it goes in the bag as that one does and is saved as that
one is. The game then plays in [a save folder of your mod's own](storage.md#a-mods-own-save-folder), so the player's own
saves stay as they are, and a player who adds your mod starts on a new save there.

Without `save.flags` your item gets no flag. The bag refuses it (`items.grant` waits, `items.held` stays 0), and the log
names it at each start: `Link's bag cannot hold Weapon_M37444242_Blade: that needs save.flags`. The
rest of the item is still made: its actor, texts, model and icon. An item made from one the list has no flags for, such
as `Obj_Bomb`, needs none, and is as it was.

On an older Longshot the bag refuses the item with the permission too: a mod that needs it there adds
`"content.patch.flagItem"` to [`requires`](manifest.md#dependencies).

If your mod adds these flags with a patch of its own, as the API guide once said to, you can drop that patch. A mod that
keeps it still works as before: an item with members of its own in the list gets no copies.

With your mod off, the game plays in another save folder: the save with your items stays as it was, and is there again
when your mod is back on.

### A slot and an icon in the pause menu

```ts
const hook = item({
  id: "GrappleHook",
  from: "Item_Hookshot",
  icon: "icons/grapple.png",                 // or { file: "icons/grapple.png", shadow: "icons/grapple-shadow.png" }
  slot: { with: "Item_Hookshot" },           // one more of the actors of the slot that holds Item_Hookshot
});
```

`slot: { with }` puts the item in the pause menu's slot that holds the actor `with` names, as one more of that slot's
actors (the slot of the hookshot and its upgrade holds both, and the menu shows the one Link has). With the game's
item and yours both in his bag, the square and the button show the game's; with yours alone, yours. For a square of
its own whatever else Link has, use `slot: { id }` below. The content stage finds the slot in the player's own
pause-menu table (`UI/Pouch/PouchTable`) when it makes your content, and adds the item to that slot's list: a copy of
`with`'s entry (its strings and switches: the pouch model it shows, the ages that may use it) under your item's name.
A `with` no slot holds stops your content with the stage's error, naming it. A **new** grid button requires a
corresponding pane in the layout.

Use `slot: { id: "Beacon" }` for an independent item. The ID belongs to the mod and follows the same naming rules as
an item ID. The content stage appends a pouch row for both ages using the donor's pouch model. Quick Select Items displays
independent items first and keeps the game's relative order within each group. The + Items page
looks for `Pa_<mod word>_Beacon`. Until the layout supplies that button, the item stays available in Quick Select Items and
the donor keeps its own button. Require `content.item.independentSlot` in the manifest. When migrating a hand-written
selector patch, remove its extra row for the item.

Left out, your item has the icon of the item it is made `from` (the game's file, or the image of an item of yours). Give
`icon` to tell the two apart: a PNG of yours, made the game's icon texture on the player's PC as a [skin](#components)'s
images are, under your item's name. The menu finds an item's icon by its actor's name (`UI/Tex/Icon/<name>` and its
shadow `UI/Tex/IconSh/<name>_Sh`; the arrows, the hammer and `Item_Ocarina_Time` have a second one,
`<name>_PouchIcon`, which your image is used for too). `shadow` is the shadow's own image (the icon's when left out).
Any size; square, as the game's are. Your mod's own file at one of those paths (`romfs/UI/Tex/Icon/<name>.bntx.zs`), or
an [`alias`](#a-game-file-at-another-path-alias) to it, is used instead. On an older Longshot an item with no `icon` has
an empty square.

Items that need no slot (rupees, an item a script reads with `items.held`) work without either. On an older Longshot an
item with a slot could leave a square empty, its own or that of the game's item it is made from, although Link had the
item.

## Models

```ts
import { actor, model } from "longshot/content";

const lantern = model({ id: "Lantern", file: "models/lantern.bfres.zs", textures: ["models/M37444242_Lantern_Alb.bntx.zs"] });
actor({ id: "Lamp", from: "Obj_Lamp", model: lantern });
```

A model is **your own** `.bfres.zs` file, served as `Model/<its name>.<its name>.bfres.zs`. Its textures are your own
`.bntx.zs` files (at most 64), served as `Tex/<file name>`: each file is named `<your word>_<name>.bntx.zs`, so it can be
no game texture's, and your model's materials must name them so. Only your own files ship: never a file of the game, or
one made from it.

Its textures may also be **PNG images**, made BNTX files on the player's PC, and the model is checked before an actor
uses it (its version, its name, its textures, the bones its actor's components name): [Assets](assets.md#models). No
community tool is known to write this game's models (BFRES 10.4) yet: until one can, `content.model` is for files you can
make yourself, and no mod's model has been run in the game yet. For a new look on a copied actor, a [skin](assets.md#skins)
needs no model file at all.

### A game model

`modelOf` names one of **the game's** models, for an actor's (or item's) `model`: a pot that looks like an Octorok, with
nothing shipped.

```ts
import { actor, modelOf } from "longshot/content";

actor({ id: "OctoPot", from: "Obj_Pot_A_01", model: modelOf("Enemy_Octorok") });
```

It takes an actor's name (the model that actor uses: its ModelInfo component's project and file), or a model's: its
project (`Item_Harp_Sheik`, the file `Model/Item_Harp_Sheik.Item_Harp_Sheik.bfres.zs`) or its project and file
(`Item_Bottle.Item_Bottle_Zora`). It returns the name you gave it, the handle `model` takes; the content stage reads the
model's names from your copy of the game as it makes the outputs, and writes only the reference (the new actor's ModelInfo
and its ActorInfo row name the game's model). No file of the game ships. A name your game has no actor or model of is the
stage's error at the start: your mod's content is not added, and the log says which name.

The copy keeps its own animations and components, and those name bones: the model is checked against them before the
actor is added ([Assets](assets.md#models)). `modelOf` names the game's own models only, never a mod's (a mod's model is
`content.model`'s). It is **Preview** with the rest of this page: a game run has drawn a changed game actor with
another actor's model (adult Link with Dark Link's and two songs with ocarinas', `changeActor`) and a copied one (the pot
above, with the Octorok's).

## Props

A **prop** is an object of the world made of your own mesh: a table, a crate, a statue. It names no game actor, and it
does nothing: no prompt, no behaviour, nothing to pick up. It stands where you place it, drawn with your textures, and
Link stands on it and walks around it.

```ts
import { place, prop } from "longshot/content";

const table = prop({
  id: "PicnicTable",
  mesh: "models/table.lsmesh",                // Longshot.exe mod mesh table.glb (assets.md#static-meshes)
  textures: {
    basecolor: "textures/table_basecolor.png",
    normal: "textures/table_normal.png",      // OpenGL (+Y); optional, as are roughness and metallic
    roughness: "textures/table_roughness.png",
  },
  material: "Wood",                           // its collision's physics material; "Wood" when left out
});
place({ id: "TableSpot", map: "KakarikoVillage", age: "adult", actor: table, position: [-77.84, 96.76, 39.24] });
```

- **`mesh`**: a `.lsmesh` file, feet at its origin, in metres, one material ([Assets](assets.md#static-meshes)).
- **`textures`**: PNG images (or `{ file, format }`, as a [skin's](assets.md#skins)): `basecolor`, and `normal`,
  `roughness` and `metallic` when you have them. One left out is flat: no bumps, roughness 0.6, no metal.
- **`collision`**: `"box"` (when left out), a solid box fitted to the mesh's bounds when the model is made, or `"none"`.
  A box is the mesh's bounds, not its shape: under a table's top is solid too. Split an object that needs its gaps into
  several props.
- **`material`**: the box's physics material, what steps and hits sound like: `Wood` (when left out), `Wood_Thin`,
  `Wood_Thick`, `Stone`, `Stone_Heavy`, `Metal`, `Metal_Light`, `Metal_Heavy`, `Glass`, `Cloth`, `Grass`, `Soil`,
  `Sand`, `Ice` or `Bone`.
- **`scripts`**: [scripted components](behaviour.md) every one of them runs, when you want it to do something.

`prop` returns an actor's game name, as `actor` does: `place` it, spawn it with [`actors.spawn`](actors.md#spawning),
find it with `actors.list`. Its id is shared with your items and actors.

The model and the pack are made on the player's PC from their game, as a skin's are, and cached. Inside, a prop is
made from one fixed recipe of the game's: the pack of a plain fixed object (the Lon Lon Ranch hurdle: simple-actor logic,
spawned as a live actor near and far, the game's fixed-object physics), with your mesh drawn in place of its model in a
plain opaque material and its boxes refitted. Nothing of the hurdle's behaviour comes with it, and a horse does not jump
it. A placement's uniform `scale` scales the box with the model, so one prop can be placed at several sizes. A scale
that differs by axis is not tested.

Tested in the game: in Kakariko, Link came to rest on a table's and a crate's tops (0.75 m and 0.55 m, their meshes'
heights) and fell through a third with `collision: "none"` to the ground. The same crate placed at `scale: [2, 2, 2]`
was drawn twice the size and held him at 1.10 m. By hand, in Market, the box props stopped Link and he walked through the
ones with none.

## Placements

```ts
import { place } from "longshot/content";

const id = place({
  id: "LuckyPot1",
  map: "KokiriForest",
  age: "child",                     // "child", "adult" or "both" (the default): which of the map's two versions
  actor: pot,                       // a game name: the game's, or one your item() or actor() gave
  position: [-77, 117, -4],         // the map's units (player.state().position, standing there)
  rotation: [0, 45, 0],             // degrees about x, y and z
  params: { Drop__DropActor: rupee },
});
```

An actor placed in one of the game's maps (`Banc/<map>/<map>_<Child|Adult>_<Dynamic|Static>.bcett.byml.zs`; `layer:
"static"` for the static file). `params` is the placement's own parameters (its `Dynamic`: a pot's drop, a chest's
contents), and `createRange` makes it that much farther from the player than the game would
([how far away](#how-far-away)). Its id is made of your mod's id, the map's file and your id, so it is the same every
session; `items.checked` names it as `<map>/<its id without 0x>` when the game saves it as a check.

**`bakeable: true`** has the map's baked light looked up for the placement, as for the game's own scenery (`Land_`
pieces): their light maps are kept by placement id in the map's `Bake/Scene` files. It is for a mod that ships a map's bake
itself: its own `romfs/Bake` and `romfs/Tex`, with light for its placements' ids. Neither the game nor Longshot makes a
bake: its author makes it outside the game, with a tool of their own. Without one a `Land_` piece is drawn with no baked
light, near black indoors. Each of the game's `Bake/Scene` files names one set of textures, and in our run ones added to
its list were not loaded: on a map of the game's, put your light maps in the textures the file already names. It works in
both layers (`"dynamic"` and `"static"`), and light under the id of a placement without the flag is not used.

The bake needs the ids first: run the mod once and log what each `place()` returns. An id stays the same as long as the
mod's id, the placement's `id`, its map, its age and its layer do.

A placement for both ages (the default) is two placements, one in each age's map file, and each has **its own placement
id** (made of the map's file): `place()` returns the child's. A bake entry is keyed by one of them, so a mod that bakes
for both ages declares two placements, `age: "child"` and `age: "adult"`, each with an `id` of its own, and gives each
the id its own `place()` returns. (One declared for `"both"` can be baked for both too, but `place()` gives you only the
child's id; the adult's is in `content.read.placements` of the adult's map.)

If you set `bakeable`, add `"content.place.bakeable"` to `requires` in your mod manifest: a Longshot without it refuses
the field, and none of your mod's content would be added.

- **`solid`** is for a [map of your own](#maps), made before the placement. Left out, the game's actor is as solid there as in the game:
  its own shape, read from the player's game, goes into the map's ground where it stands, turned and scaled as it is. Two have
  none: one with `when`, whose shape would stay once it is gone, and an actor of yours with a model of its own. `false` has
  Link walk through it; `true` gives it the game's shape in those two cases as well. An actor that the game gives no shape (a
  small plant) has none here, nor has anyone who walks: people, foes and animals bring their own body. What cannot be made solid is named in the log, and the map is made without it. Require
  `"content.place.solid"` in your mod manifest if you set it.
- **`navmesh`** is for a map of your own too: `"whole"` or `"none"`, its word in
  [where characters walk](#where-characters-walk-by-themselves).

- **`when: { flag, not? }`**: it is there only while a bool flag is set (or clear): the game's by its name, yours by its id
  (`":GateOpen"`). The game checks it as the flag changes: a door that gives way, a crowd for one evening.
- **`age: "none"`**: a map of no age (a dungeon, an interior, one of [your own](#maps)): its name is the map's own,
  `SageRoom`, with its folder where that is another (`DreamWorld/DinolfosStage`).
- **`name`**: its own name in the map, by which the game's events find it (`DestinationAnchor`s have one).
- **`links: [id, ...]`** and **`logic: { module, as, parts }`**: the game's way of tying placements into one thing, a
  dungeon's locked door and its locks. `links` are its `Reference` links to others of your placements (`place()`'s
  results, declared before it, in the same map, age and layer); `logic` names the game's logic module that plays them
  (`DungeonDoorSingleWithChainLockSet_de9c`), this placement's part in it (`as`) and the others' (`parts`). It is the map
  file's AI group, as the game's are, so place them with `layer: "static"`. The parts' names, where each part stands and
  what the door's `params` and `name` are come from a dungeon of the game's that has the same set: copy them from its
  static file. `logic` is refused outside the static layer.
  - A link or a part may also be **a placement of the game's**, by its id in
    [`content.read.placements`](#reading-the-games-data): your lever, the game's gate.
  - A link is a `Reference` unless you say otherwise: `{ to, name, kind }`, as the game's file has them (`Name` and `Gyaml`).
    A sign's text is asked for over an `EventProxyRequestLink`.
  - **Every part has a placement.** As the game starts, the module and its parts are read in the player's game: a part it
    does not have, or one left out, stops your content with the list of its parts. A module of one part takes no `parts`.
  - **A module inside a module** has its parts by a path (`_d396/Area_32ae`): the number is the last four digits of the
    `InstanceName` on its `AiGroup` line in the game's map. The inner module's line is written for you.
  - **Its flags are the module's:** many keep what was done in a flag of the game's own, named in the module. Used a second
    time, both places share it.

```ts
const at = { map: temple, age: "none", layer: "static" } as const;
const lockA = place({ ...at, id: "Lock1a", actor: "Obj_DoorChainLock_A_01", position: [x1, y, z1], rotation: [0, yaw, 0] });
const lockB = place({ ...at, id: "Lock1b", actor: "Obj_DoorChainLock_A_01", position: [x2, y, z2], rotation: [0, yaw + 180, 0] });
const push = place({ ...at, id: "Push1", actor: "PushAirWall_DoorFront", position: [x3, y, z3], rotation: [0, yaw, 0],
  params: { MoveTime: 20, StartPosRate: [0, 0, -1] } });
place({ ...at, id: "Door1", actor: door, position: [x, y, z], rotation: [0, yaw, 0], name: "DungeonDoor",
  params: { DefaultDungeonRoomIndex: 0, NomralEvent: "...", OpenChainEvent: "..." },
  links: [lockA, lockB, push],
  logic: { module: "DungeonDoorSingleWithChainLockSet_de9c", as: "DoorLocator_Dungeon_2733",
           parts: { ChainLockLocator_Door_48e3: lockA, ChainLockLocator_Door_d579: lockB, PushAirWall_DoorFront_f87c: push } } });
```

A sign that can be read, its three placements at one place and turned the same way:

```ts
const at = { map: "KakarikoVillage", age: "child", layer: "static",
  position: [-92.1, 97.4, 49.1], rotation: [0, -76, 0] } as const;
const sign = place({ ...at, id: "Sign", actor: "Obj_SignBoard_A_01",
  params: { IsUseEventNameInstanceParam: true, EventNameFromInstanceParam: "SomeSignsEvent" } });
const stand = place({ ...at, id: "Stand", actor: "DestinationAnchor" }); // where Link stands to read it
place({ ...at, id: "Ask", actor: "EventProxyRequestActor",
  links: [{ to: sign, name: "EventProxyRequestLink", kind: "EventProxyRequestLink" }, sign, stand],
  logic: { module: "Obj_SignBoard_A_01_7a79", as: "EventProxyRequestActor_7076", parts: { Obj_SignBoard_A_01_1dc4: sign } } });
```

## Entrances and exits

The ways in and out of a map: a place where Link may arrive, and a box that takes him to one when he walks in it. A mod needs
`"content.add"` for them, and no script. In the file of [a map](#a-map-by-its-json):

```json
"entrances": [
  { "id": "CaveMouth", "position": [0, 10, 4], "face": 180, "title": "Old Cave" },
  { "id": "Yard", "map": "SomeVillage", "age": "child", "position": [40, 11, -5] }
],
"exits": [
  { "id": "Out", "center": [0, 11, 6], "size": [3, 2, 1], "to": "Yard" },
  { "id": "IntoCave", "map": "SomeVillage", "age": "child", "center": [40, 12, -8], "size": [4, 4, 1], "to": "CaveMouth" }
]
```

The cave's mouth, and the yard one comes out in; the way out, and the way in, which stands in a map of the game's. To find a
`position`, stand there in the game: [`mod status --output json`](tools.md#the-running-game) says where Link is (`pos`).

From code:

```ts
import { entrance, exit } from "longshot/content";

const mouth = entrance({ id: "CaveMouth", map: cave, age: "none", position: [0, 10, 4], face: 180 });
exit({ id: "IntoCave", map: "SomeVillage", age: "child", center: [40, 12, -8], size: [4, 4, 1], to: mouth });
```

An **entrance** is a place Link may arrive at, in any map: your script takes him there (`world.travelTo(":CaveMouth")`),
and an **exit** does, a box he walks into (`face`: the way it is turned; he is in it when the point 0.1 m above his feet
is, so a box resting on the floor holds him standing on it; while the mod is on, with a script or its content module
alone; in a map of the mod's own, also once its script has stopped). A way into another mod's map is refused, with a line
in the log, while that map is not in the game. He arrives facing `face`; `boot` is the event that plays (the
game's plain arrival when left out). `leave` is where he walks to when he leaves by it, through the door or down
the path (13.6 m behind where he arrives when left out; the game's own are mostly 6 to 14 m away). The game walks him
there only when the entrance's own actor starts the leaving (`world.travel`'s `starter`); a travel Link starts, an
`exit`'s too for now, walks him toward the middle of the map.

The game's own entrances are actors that register as they start, and it holds about five that are near each other: with
more, an arrival at a later one never starts (a black screen that stays). So yours are there only as they are needed: each
has a flag of its own, which `travelTo` and the exits set for the one arrived at, clearing the map's others (in the map
Link is in, the one he stands at stays). With `always: true` one is there at every time, for an exit of the **game's**
that leads to it (a `change` of its `NextBancParamNameChild` and `NextStartPosName`): keep those to four near each other,
the game's counted. A save holds Link's map and his spot, not the entrance. The last entrance he came by is kept beside the
save, and is there again as that save loads.

### A save made in your map

The game cannot load a save whose map is gone: your mod was turned off or removed, or an update renamed the map. Longshot
then starts that save somewhere else, so the player never loses it:

- **Where.** At the last place in the game's own maps where Link stood before he came into the mods' maps. A save that has none
  kept, or one of his other age, starts where the game begins for his age: the child in his house, the adult in the Temple of Time.
- **What the player sees.** A notice says where Link is and why. The save's file is not changed: with your mod on
  again, it starts in your map, where it was made.
- **Until the game saves again.** The next save in that slot, an autosave too, keeps Link where he is now, and his place in
  your map is gone.

An entrance of yours in one of the **game's** maps needs none of this: a save made there loads at its spot with your mod on or off.

Give a mod with maps its [own saves](storage.md#a-mods-own-save-folder) (`saves = "separate"` in `mod.toml`), so that the
player's ordinary saves never hold such a place, and keep your maps' names between versions. An update that moves the
ground under a spot where somebody saved is not seen by Longshot: Link starts at that spot, and falls if nothing is there.

`when: { flag: ":GateOpen" }` keeps an exit shut until that flag is set (`not: true`: until it is clear), as a
[placement's](#placements): a way that a burnt web or an opened gate frees.

An exit asks for its travel once each time Link steps into it. Travels are taken one at a time, one every 8 s and not
while a map loads: one that is not taken has the flags it changed put back, and the exit asks again 2 s later while he
stays in it (the log says why it was not taken). Link arriving inside an exit is not taken by it until he has stepped out. Of two mods' exits at one place, the one higher in the list takes him.

An entrance or an exit in a map the game does not have (a name spelled wrong, an age it lacks) stops your content: the log names
it, and nothing of it is added.

Every entrance of a running mod is in the Cheats tab's **Teleport** list too, under **Places from mods**, after the game's
own places: by its `title` (`title: "Old Cave"`), or its `id` when it gives none. `listed: false` leaves one out (a secret,
the back of a door). The list is the running mods': turn a mod off and its places go.

Most of the game's doors lead into a room of the same map; it changes maps where Link walks through an opening, and an exit
is that. For a door that leads to another map, [place](#placements) one of the game's and put the exit's box behind it, so Link opens
it and walks in.

**Preview**: a game run has taken Link by `travelTo` to an entrance of a map made by `map()`, and by its exit to its other
entrance; and from the Teleport list to such an entrance and to one in a map of the game's (Kakariko).

## Maps

A map of your own: a cave, an island, a village, drawn and lit by the game as its own maps are. It is a file, and needs
no script: [built in Blender](#build-it-in-blender), [written by hand](#a-map-by-its-json), or both. A script can make one
too ([from code](#advanced-a-map-from-code)).

**Set it up.** A folder with a `mod.toml` and a folder `maps`. This is all of its `mod.toml`:

```toml
id = "yourname/cave"
name = "Cave"
version = "0.1.0"
license = "CC-BY-4.0"
permissions = ["content.add"]   # it adds to the game
multiplayer = "all"

[game]
builds = ["*"]
```

**Play it** with [`Longshot.exe mod run`](tools.md#run): the map's [entrances](#entrances-and-exits) are in the Cheats tab's
**Teleport** list, under **Places from mods**. [`mod check`](tools.md#check) says what is wrong in the file, by its name and
its place, before you start the game. The [cellar](examples/cellar) is a whole example: a folder to copy.

A map of your own starts from a [base](#what-a-map-starts-from), a plain one under the sky when you say nothing, and has **empty
layouts**: what is in it is what you place, your models as actors among it. `collision` is [its ground](#collision); without
one the map has none. It needs an [entrance](#entrances-and-exits) to be reached by.

A map that starts from one of the game's has that map's sky, light and rules, with its baked light. What is of that map's place is
not in yours: its grass ([plants](#plants) are placed), its lamps' light ([lights](#lights) are placed), its terrain, the
foes the game puts there by itself, its height fog and its people's paths. A map that takes its rules from another's (an
adult's village from the child's, a boss's room from its temple) gives yours both, and the place of neither.

The baked light is that of the map it is `like`, at the same coordinates: where your ground is at another height or place
than that map's, the shade can be wrong, such as walls lit on one side and black on the other. `bake: false` leaves it
out: the shade is then dark, and the water's light on what is in it, a million at noon for a baked map, is a hundred.

Made from reading the game's own maps (their table rows, parameters and baked light). With the game, a map is refused at
the content stage when the game has no map table Longshot reads: nothing could travel to it. **Preview**: a game run has
travelled to maps made by `map()` (`like` Kakariko and Hyrule Field), stood Link in them and taken him out by
their exits; their `params` are yet to be seen.

**How large**: on a ground 4 km a side, like Kakariko Village's, a script took Link 320 m out from the middle in half-metre
steps, with nothing wrong in the picture. Arriving 900 m from the middle, he stood in a white haze that hid the ground, and it
did not clear. Keep the entrances within 300 m of the middle.

**How dark**: a map `like` Kakariko Village, SageRoom or `HyruleField_Child` is lit. One `like` `HyruleField_Adult` is black by day,
its ground and Link alike: it is that map's sky. Give it another (`"sky": "DeathMountainTrail_Child"`), and it is lit; the rest of
`HyruleField_Adult` stays.

### A map by its JSON

Each `maps/<name>.json` with an `id` is a map, and is in the game as the mod is:

```json
{
  "$schema": "https://longshot.magicbean.dev/schemas/map.schema.json",
  "id": "Cave",
  "like": "BottomOfTheWell",
  "collision": { "model": "maps/cave.glb", "materials": { "Planks": "wood" } },
  "entrances": [
    { "id": "CaveMouth", "position": [0, 10, 4], "face": 180, "title": "Old Cave" },
    { "id": "Yard", "map": "KakarikoVillage", "age": "adult", "position": [-77.84, 96.76, 39.24], "listed": false }
  ],
  "exits": [{ "id": "Out", "center": [0, 11, 6], "size": [3, 2, 1], "to": "Yard" }],
  "places": [{ "id": "Torch", "actor": "Obj_CandleStick_A_01", "position": [2, 10, 1] }],
  "lights": [{ "id": "TorchLight", "position": [2, 12, 1], "intensity": 10, "flicker": true }]
}
```

`id` is your name for it, `like` [what it starts from](#what-a-map-starts-from), which the settings beside it change. The map's own
fields (`collision`, `navmesh`, `params`, `bake`: [below](#collision)) follow, and seven lists. An entry is what the list's own
section says:

| List | An entry | |
|---|---|---|
| `entrances`, `exits` | where Link arrives, and a box that takes him elsewhere | [Entrances and exits](#entrances-and-exits) |
| `models` | a part of its look: a model of yours, worn by a plain piece of the game's scenery and drawn within 540 m (`actor` names another, and it is drawn as far away as that one) | [Models](#models) |
| `places` | an actor of the game's, of your mod's or of `models`, and where it stands | [Placements](#placements) |
| `lights` | a light | [Lights](#lights) |
| `plants` | grass, moss, stones | [Plants](#plants) |
| `grottoes` | a hole and the way up | [Grottoes](#grottoes) |

- An entry needs no `map` and no `age`: it is in this map. With a `map` it is in that one, another of yours by its id or
  one of the game's (the `Yard` above), and then says its `age` as anywhere else.
- It names what is yours by its id alone: an exit's `to`, a place's `actor`, the earlier places its `links` lead to. The
  files of a mod may name each other's maps and entrances.
- A script puts things in the map too (`place({ map: "Me5acdc83_Village", age: "none", ... })`), and there it says the name the
  game has for it, not its id: the log says that name when it is the id that was given, and so does `mod check`.
- A file with a mistake adds nothing of its map. The others are added all the same, and the log and the Mods tab say the
  file, the entry and why. Two maps of one `id` are such a mistake.
- An editor that knows JSON Schema (VS Code, Zed) completes the file, lists what each key takes and explains it: that is the
  `$schema` line. With no network, name the copy `mod init` and `mod types` write: `"$schema": "../types/map.schema.json"`.
- It works in any mod: one alone, a campaign (the files in the campaign's own `maps/`), a mod inside a campaign. A file in `maps/` with neither
  an `id` nor a `like` is left alone: it is data of your script's.

### What a map starts from

One word says everything you don't: `like`, the map's **base**.

| `like` | The map you get |
|---|---|
| `"outside"`, or left out | a plain map under the sky, with a day and a night |
| `"inside"` | a plain room, with one light at every hour |
| one of the game's maps (`"SageRoom"`) | that map's sky, sounds, light and rules |
| `"nothing"` | only what the game gives a map that says nothing |

Over it, the **settings**. Each one you leave out is the base's, and stays the base's when you pick another:

| Setting | What it takes | In the game |
|---|---|---|
| `sky` | a map of the game's | its [sky](#sky-and-hours), its sun, and the light of each hour |
| `sound` | a map of the game's | its sounds |
| `camera` | `"wide"`, `"near"` | how far the camera falls behind Link as he runs: as under the game's sky (5.4 m seen), or as in its rooms (4.8 m). Standing still it is the same |

- **Link keeps the age he comes in with**, child or adult, whatever the base is: a map that changed it would change the player's own
  save, where he stays so. An `age` on a map is refused. (That of an entrance, an exit or an object says which of the game's two
  maps it stands in.)
- **In Blender**: `Longshot.exe mod catalog --open maps/cave.blend` opens your file with the **Map** panel (*N* in the 3D view,
  the *Longshot* tab). It shows what the base says of each setting, until you pick another from its list; *From the base* gives it
  back. Save, and [`mod map`](tools.md#map) writes what you picked, and only that. By hand they are the scene's custom properties
  (Scene Properties > Custom Properties).
- **In the map's JSON**, fields of the map:

  ```json
  "like": "inside",
  "sky": "DeathMountainTrail_Child"
  ```

A mod that uses a base of ours or a setting needs `"content.map.settings"` in `requires` in its manifest (and
`"content.map.sky"` for `sky`).

**Starting from nothing** is for a map whose every part you choose. This is what such a map still has, as
seen in the game with a ground and a look and nothing else:

| Still there | To have another |
|---|---|
| an even white light with a shadow under Link, and a grey sky | `sky`: with it, the map has that map's sky and light alone |
| the hour, which goes on | [`world.holdTime`](writes.md#the-clock) from a script |
| Link as he came in: his age, his hearts, his things | |

**Advanced.** `map()` takes the same fields (`map({ id: "Cave", like: "inside", sky: "DeathMountainTrail_Child" })`). `params` sets any of the game's own
parameters of a map, last of all; one that says otherwise than a setting does is refused, and the message names both.
For a horse, that is `params: { IsEnableRide: true }`, as Hyrule Field's own file has it; a map `like` one that has it, as
`KakarikoVillage_Adult`, gets it too. Riding in a map of a mod's hasn't been tried.

### Build it in Blender

Blender (4.2 or later) is the quickest way to make the ground, the look and the places at once. To begin from
a map that works already, `Longshot.exe mod blender new map maps/cave.blend` makes [one to
change](tools.md#starting-files-for-blender). Model the map, put the game's actors in it as empties, and run:

```sh
Longshot.exe mod map maps/cave.blend
```

It writes `maps/cave.json`, the [file of the map](#a-map-by-its-json), and the folder `maps/cave/` with its ground and its look.
Pick its base in the [Map panel](#what-a-map-starts-from), and nothing else is needed: the map is in the game. Its `id` is the `.blend`'s name, or the scene's property `id`. The [cellar](examples/cellar) is made this way.

**Edit the JSON as you like, and export again.** What you wrote or changed in the file is kept: an exit in another map, a
placement's `links`, a `name`. What Blender made and you left alone follows Blender. When both changed one entry, yours stays,
and the command says so and how to take Blender's (delete the entry, and export again).

**After saving the `.blend`, export it again**, also when nothing in it changed: the JSON keeps what the `.blend` was. When it is another
one now, `mod check` warns, and `mod pack` makes no package: your players would get the map of before, and nothing would tell
them. Without the `.blend` in the mod's folder nothing is compared.

Work in metres, Z up: a Blender unit is a metre, whatever the scene's unit scale. What an object is, its **custom
properties** say (Object properties > Custom Properties), and its id is its name's letters and digits, or its property `id`.
An object without rotation faces Blender's front view (-Y), as the game's models do. What is hidden in the viewport is left
out, and drivers written in Python do not run.

| Property | The object | Its other properties |
|---|---|---|
| `actor` = `"Obj_CandleStick_A_01"` | a stand-in (an empty, or a box) where the actor stands, turned and scaled as it is | `params` (an object, or its JSON as text), `name`, `layer`, `when` (`"Flag"`, `"!Flag"`), `createRange`, `bakeable`, `solid`, `navmesh` |
| `entrance` = `1` | an empty where Link arrives, facing as he does | `title`, `listed`, `always`, `boot`, `leave` (the name of an object) |
| `exit` = `"CaveMouth"` | a box (an empty shown as a cube, or a mesh): the entrance it leads to, `"owner/name:Gate"` for another mod's | `when` |
| `water` = `"water"`, `"lava"`, `"bog"` | a box, its top the surface | `surface`: the actor that draws it, or `0` |
| `grotto` = `1` | an empty at the middle of the hole | `floor` (an object on the cave's floor, or its height), `depth`, `out` and `horse` (objects) |
| `plants` = `"turf"`... | a mesh: they grow on the upper side of its faces (a Shrinkwrap modifier lays it on the ground) | `plant` (0), `spacing` (0.5 m) |
| none, a point light | a [light](#lights): its colour or its temperature, its radius; 125 W are a torch's 10 | `intensity` in place of the power, `flicker` |
| none, a mesh | the ground, and the look | `solid` = `0`: only drawn; `drawn` = `0`: only solid; `navmesh` = `1`: neither, [where characters walk](#where-characters-walk-by-themselves) in place of the ground |

An actor's empty scattered by a particle system or by geometry nodes is placed at each instance, and not where it stands
itself (its ids are numbered: another scatter gives other ones). The scene's own properties are its
[settings](#what-a-map-starts-from), `id` and `name`, `ground`, what the ground is where no material says, and `navmesh` = `0` for
none. A scene with no `like` holds what goes in maps of the game's: its `age` is then theirs.

**The game's own scenery is solid**, by the shape the game itself gives it: a stand-in needs nothing for it, whatever its own
shape is. `solid` on a stand-in says otherwise:

| `solid` | What Link meets |
|---|---|
| left out | the game's shape of the actor; nothing for one with `when` |
| `0` | nothing: he walks through it |
| `"game"` | the game's shape, `when` or not |
| `1`, or a ground (`"wood"`) | the stand-in's own faces, in place of the game's shape |

No wall by hand (`drawn` = `0`) is needed where the game's scenery stands. To have one of your own in its place, give the stand-in
`solid` = `0`.

**A material** is the ground its property `ground` says, or its name starts with (`wood`, `Grass.001`); `none` is not solid.
What it looks like is, in this order:

- `game_texture` = `"CmnTex_Map_CityPartsWoodA_Alb"`: that texture of the player's own game, with its bumps and its
  roughness (`_Nrm`, `_Rgh`). Nothing of it ships.
- the pictures of its Principled BSDF (Base Color, Normal, Roughness), yours, or the plain colour and roughness it has. A Normal
  picture is made again in the [game's channels](assets.md#skins) beside the map: export again when you change it.

These two are drawn in the material of a rock of the game's (Lake Hylia's: see [what it does in the shade](assets.md#models-from-gltf)).
`from` names another model whose material it is drawn in, and `wears` the texture of that model's yours takes the place of;
with `from` alone it is drawn as that model is. The look is cut in squares of 16 m, each drawn within 540 m, as the game's own
pieces of that size are.

A [prop](#props)'s mesh is centred by `mod mesh` and stands on its base, so its stand-in goes at its middle, on the ground.

**Not made by it**: `links` and `logic` of a placement (add them in the JSON), paths, and the map's sun, which is that of the
map it is `like`. **Preview**: a village built and exported this way, with its houses, trees, lamps and pond, has been walked and
swum in in a game run.

### Sky and hours

The setting `sky` gives a map the sky of any of the game's maps, over its [base](#what-a-map-starts-from)'s.

The map then has that map's sky and clouds, what flies in its air, its sun and moon, and the light of each hour on everything
in the map, which follows the game's clock by itself. The rest (rules, sounds, baked light) stays that of `like`. Left out, the
sky is `like`'s. Either way, a map with a `sky` needs `"content.map.sky"` in `requires` in your mod manifest: a Longshot
without it refuses the field.

A sky shows the hour only when the map it is of has one. A dungeon (`SageRoom` too), Goron City and Death Mountain's Crater have
one light at every hour: a map like one of them, or `"inside"`, needs a `sky` to have a day. The Lost Woods and the Sacred Forest Meadow have one
light too, and Kokiri Forest, Zora's Domain and the Haunted Wasteland a day and a night.

A sky's clouds throw shadows that move over the ground. Where your map has no baked light that fits, they are near black: with
`DeathMountainTrail_Child`'s sky there were none at the hours seen, with Kakariko Village's there were.

**The hour goes on in every map**, a room too. To stop it while Link is in yours, hold it from a script with
[`world.holdTime`](writes.md#the-clock); `world.setTime` sets it.

**Preview**: a map like `SageRoom` with `DeathMountainTrail_Child`'s sky has been seen in the game at midnight, 6:00, noon and
18:00, with and without baked light, its `sky` set by `map()` and by the Blender scene. The other skies are read from the
game's maps.

### Collision

A map's ground is made of your model on the player's PC: a `.glb` (metres, y up, its data in the one file), every triangle of
it solid. `materials` says what its parts are by the names of the model's materials, and `ground` what the others are:

| | |
|---|---|
| `stone` (when left out), `dirt`, `grass`, `sand`, `snow`, `metal`, `wood`, `ice` | the ground's steps, dust and sounds |
| `none` | not solid: what is only drawn |

A material the model does not have, or a model that cannot be read, is said in the log, and **nothing of your content is
added**: a map with no ground under Link is not made (`mod check` says it before a player's PC does). The model may be the one you draw, or
a plainer one of fewer triangles (at most 500,000). Triangles are solid from the side they face (counter-clockwise, as glTF
has them): give a thin wall both. A triangle over 120 m wide is cut, and corners are kept to a millimetre, within 20 km of
the map's middle; cut, the model still has at most 500,000 triangles (a ground plane kilometres across is cut into
thousands: make it of smaller ones).

`water` is what Link swims in: boxes, `top` the middle of the surface, `size` across, deep and across, `face` the way it is
turned about y. Its `kind` is `"water"` (when left out), `"lava"` or `"bog"`, as the game's own boxes are. A box of water is
drawn too, by the game's water plane (`Obj_WaterPlane_A_01`) over its top. `surface` names another flat actor of the game's, 10 m
a side at scale 1 (a dungeon's own water), or is `false` when you draw it yourself. Lava and bog are drawn only when you give one.

It is a compound of the game's own with its ground changed, so it needs nothing but your model. A `.bphsc` (or `.bphsc.zs`) of your own making
may be given in its place. **No baked light** is made: the light is that of the map it is `like`. **Preview**: grounds made this way by hand have
been walked, climbed and swum in. One made by `map()` has been walked in game runs, up its steps and into its walls, which
stop him; he has swum in its water, in boxes turned about y too, sunk in its bog, and lost a heart in its lava, which puts him back where
he last arrived. **The game's own scenery is solid** in your map as it
is in the game: the game keeps the shape of what does not move (most of what is named `Land_`) in the actor's own files and puts it
in each map's ground, and so does Longshot for the actors [placed](#placements) in yours, from the player's own game. Your model is
the ground round them, and needs no wall where one of them stands. What the game moves or breaks (pots, crates, doors) brings its own.
**Preview**: in a village made this way, child Link was stopped in a game run by its houses, trees and fences, and walked in by
their doorways; a foe chased him round a house. Adult Link has yet to walk one. **Climbing** did not work in that run, so no ground is climbable (no ladder
or vines): a ladder is a placement of the game's own. On each of the eight grounds he has run in a game
run; their steps' sounds have not been told apart by ear.

### Where characters walk by themselves

The game's characters and foes find their way on a **navigation mesh**, and each of the game's maps has one. Yours is made by the
game as the map loads, of the same model as its ground: what is `none` in `materials` is left out of it.

The game's scenery placed in the map is in it too, by the shapes Link is stopped by; of a stair that has both in the game, its ramp and
not its steps. A walking mesh has 8,192 triangles at most: the game makes it as the map loads, and has the memory for no more. While the
map fits, nothing is changed. A map of more is made plainer, no further than it takes:

1. What nobody who walks comes to is left out: roofs, the inside of rocks, what is in the ground.
2. Your own ground is made of fewer triangles, nowhere more than about 5 cm from your model.
3. The scenery is made plainer where that costs the fewest places to walk. For each object, several plainer shapes are tried (within
   5 to 30 cm of its own, its near corners made one, the box round it), and what each takes away is counted: the places it then stands
   in, everything behind a doorway that it closes, a floor that is no more where it was. What costs nothing goes first, the nearest to
   the real shape before the others; what closes a way goes last, the smallest ways first. So a fence or a rock becomes plain before a
   house loses its door.
4. If a way closes all the same, it is tried again with your ground within about 10 cm, then 20, and the best of them is taken.
5. What still does not fit is left out, and characters walk into it.

The same map always gives the same mesh. The log names each object that was changed, and your ground. **If a way is closed, the log says
where, how much is behind it, and by which objects, the largest first.** An object of 12 triangles or fewer is never changed. Link still
walks on the real shapes: this is for characters alone.

**How wide a doorway must be.** Each character looks for ways with a radius of its own, so a way is wide enough from twice that, and some
room to spare: the walking mesh is rounded as it is made.

| Who | Radius | A way of at least | Better |
|---|---|---|---|
| Gerudo, Kokiri and other slim villagers | 0.4 m | 0.8 m | 1.1 m |
| most villagers, ReDeads, Gibdos | 0.5 m | 1.0 m | 1.3 m |
| Stalchildren, Lizalfos | 0.6 m | 1.2 m | 1.5 m |
| Moblins, the Stalfos of the child's time | 0.7 m | 1.4 m | 1.7 m |
| most Gorons | 0.73 m | 1.5 m | 1.8 m |
| Darunia | 1.05 m | 2.1 m | 2.4 m |
| Dodongos | 1.25 m | 2.5 m | 2.8 m |

("Better" leaves 15 cm on each side.) The game's own Kakariko houses have doorways of about 1.4 m: a villager goes in, and such a Stalfos may
stay outside. The build's check of closed ways looks in squares of half a metre and measures no one's width: a way that is not named in
the log can still be too narrow for a large foe.

**Your word on one object**: `navmesh` on its place, in the JSON or as a property of its stand-in in Blender. With it, `requires` in your
mod manifest has `"content.place.navmesh"`.

| `navmesh` | Where characters walk |
|---|---|
| left out | as plain as it takes, by the rule above |
| `"whole"` | as it is: the others are made plainer for it |
| `"none"` | not there: characters walk into it. For what stands where nobody goes |

```json
{ "id": "Inn", "actor": "Land_Kakariko_House_A_02", "position": [14, 0, 8], "navmesh": "whole" }
```

**If someone doesn't get up a stair**, or stops at its top and goes round, write `"navmesh": "whole"` on that stair. One the build made
plainer can turn a character away with nothing in the log.

**A stair of your own** has no ramp in the game's files. Give it one: a slope over its steps, from the foot to the top, as a mesh that is
solid and not drawn (`drawn` = `0` in Blender). Link walks on it too, and goes up smoothly. (Or a walking mesh of your own, below, with the
slope in it alone.)

- `navmesh: "maps/cave-walk.glb"`: made of a model of yours instead, and of nothing else: the scenery is not added to it. For a ground
  that is still too much at 80 cm (there is no walking mesh then, and the log says so), or to keep characters away from a part of the map.
- `navmesh: false`: none. Characters then walk [paths](#paths-and-patrols) only.

A ground that is too much by itself goes as far as it takes, to 80 cm: hills 900 m wide with a corner every 10 m are then 10 cm off on
average. `mod check` says how many triangles your ground has of the 8,192 once it takes more than half of them, and how far off it is
made when it has more. Past 20 cm that is a warning. What helps, for a nearer one: fewer points where nobody walks, or a mesh of your own
of only where characters go (`navmesh` = `1` in Blender). A ground that is too much even at 80 cm gets no walking mesh, and the warning
says how many triangles to aim for.

A map whose `collision` is a `.bphsc` has none unless `navmesh` names a model. It is carried by an actor of the game's own, 60 m under
the map's first entrance, where nobody sees it: `actors.list` names it (its name ends in `_Walk`).

### Advanced: a map from code

A [content module](#the-content-module) makes the same with `map()`, and with a call for each list:

```ts
import { entrance, map, place } from "longshot/content";

const cave = map({
  id: "Cave", like: "BottomOfTheWell",
  collision: { model: "maps/cave.glb", materials: { Planks: "wood", Ivy: "grass", Leaves: "none" } },
});
entrance({ id: "CaveMouth", map: cave, age: "none", position: [0, 10, 4], face: 180 });
place({ id: "Torch", map: cave, age: "none", actor: "Obj_CandleStick_A_01", position: [2, 10, 1] });
```

`map()` takes the whole object too, lists and all, as the file has it: `map({ ...data, bake: false })`, with `data` a map's JSON
your module imports. Such a file has no `id` of its own in `maps/`, or stands in another folder: one the code declares already is not
added twice (the log says so). Code is for what a file can't say: a map made by a rule, a hundred torches on a circle, a
list read from the game's data.

## Adventures

A game of your own in the game. In the file of the
[map](#a-map-by-its-json) it begins in, `start` one of your entrances:

```json
"adventure": { "start": "Shore" }
```

and in `mod.toml`, so that the player's own saves are never opened:

```toml
saves = "separate"
```

Nothing of the game's story is in it: your start, your maps, your people. With
[`saves = "separate"`](storage.md#a-mods-own-save-folder) the mod plays in a save folder of its own; turning the mod off gives
the player's saves back as they were.

- **A new game** begins at `start`: the game's opening is skipped (`opening: "play"` plays it), and once Link is in play he is
  taken there. What he begins with is your script's: a save that has not begun has no data of yours
  (`if (!save.get("met")) ...` of `longshot/storage`, then [`items.grant`](items.md) and your flags).
- **He stays** in your maps: those you made with [`map`](#maps), those you have an entrance or an exit in, and `also`. Coming to
  another (an exit of the game's, an owl, a song) he is taken back to where he last came by. `stays: false` leaves the rest of
  the game open to him. An adult whose last entrance and `start` are the child's alone is taken to
  the first of your entrances that has a place for him; with none he is left where he is, and the log says so.
- **The game's own maps** may be yours: an entrance of yours in one makes it so. What is in it is the game's, with what you
  [place](#placements) and [change](#changing-the-games-placements).

A save made in one of your maps starts where Link last arrived, as the game's saves do: the [entrance](#entrances-and-exits) he
came by is kept with the save. Not changed by an adventure: the title screen, the file list, the map and the quest pages of
the pause menu, and what the game does when he falls in battle (it starts him at his last arrival). **Preview**: a game run has
begun one with no opening, saved it, and found Link where he was after a second start of the game; sent to Kakariko, he was brought back.

### Advanced: an adventure from code

```ts
import { adventure, entrance, map } from "longshot/content";

const isle = map({ id: "Isle", like: "KakarikoVillage_Child", collision: "maps/isle.bphsc" });
const shore = entrance({ id: "Shore", map: isle, age: "none", position: [0, 1, 0] });
adventure({ id: "Castaway", start: shore });
```

## Grottoes

A hole Link falls into, with its cave under it, and the way back up. In the file of [a map](#a-map-by-its-json), with the cave's
floor and walls a part of the map's ground (in Blender: [an empty with `grotto`](#build-it-in-blender)):

```json
"grottoes": [{ "id": "Den", "hole": [12, 0, -6], "floor": -20, "face": 90 }]
```

From code:

```ts
import { grotto, place } from "longshot/content";

grotto({ id: "Den", map: "HyruleField", age: "child", hole: [120, 40, -60], floor: 16, face: 90 });
```

A **grotto** is a hole Link falls into and the way back up, made of the game's own parts. In this game a grotto is no map
of its own: its cave is in the same map, straight under the hole. Falling in, Link goes black and arrives over the cave's
floor; on the bean leaf there he rises up the shaft, and jumps out beside the hole. The call makes these two ways, and
nothing you see but the leaf: the hole's look and the cave are yours. In a map of yours the cave's floor and walls are part of its
[ground](#collision), 20 m or so under the rest; in a map of the game's they are [props](#props), whose boxes are solid.

| Key | What it is | When left out |
|---|---|---|
| `hole` | the middle of the hole, at the height of the ground around it | needed |
| `floor` | the height of the cave's floor straight under it, 8 to 200 m down (the game's are 15 to 77) | needed |
| `age` | `"child"`, `"adult"`, `"both"`, or `"none"` for a map of no age | both |
| `face` | the way Link faces as he arrives and as he jumps out, in degrees about y | 0 |
| `depth` | how far under the ground he is taken in as he falls: `0` for ground with no hole in it, where he has to come down on it from a ledge; at most 5.4 m less than the cave is deep | 1.9 m, as the game |
| `out` | the place he jumps towards as he comes out; he lands about 2 m from the hole, even if it is farther | 2 m ahead of the hole |
| `horse` | where his horse waits | 3.52 m ahead of the hole |

He arrives on the leaf, which waits until he has stepped off it: it lifts him the next time he stands there.

**A hole that leads to another map** is an [exit](#entrances-and-exits) down in it: a box as wide as the hole, its top 2 m
under the edge, so that he is taken as he falls, `to` an entrance of yours in the map below. Stand that entrance 3 m over
the floor and he drops in, as in the game's caves. He comes back by an exit of that map's own.

The game takes him only as he falls. In a map of yours, leave an opening in the ground: he walks in and drops. The game's
own ground is not cut, and there `depth: 0` takes him when he drops onto it, not when he walks over it; he may come up on the
spot then, not beside it. **Preview**: seen in the game, by child Link in Kakariko and by adult Link in a map of a mod's and
in Hyrule Field: in, onto the leaf, up and out. His horse, 165 m away, was not brought to `horse`; one that waits nearer is
yet to be tried.

## Changing the game's placements

```ts
import { change } from "longshot/content";

change({
  file: "Banc/KokiriForest/KokiriForest_Child_Dynamic.bcett.byml.zs",   // the placement's file, as read.placements gives it
  placement: "00a1b2c3d4e5f607",                                        // its id
  actor: "Obj_Heart_Piece",                                             // what is placed there from now on (optional)
  params: { NextStartPosName: "Exit_02" },                              // keys of its Dynamic it has (optional)
});
```

Changes one of the game's own placements: its actor (`Gyaml`) and keys of its own parameters (`Dynamic`) that it already
has, each value a string, a number or a boolean. Its `file` and `placement` are what
[`read.placements`](#reading-the-games-data) gives (each placement's `file` and `id`): the entry reads a map's
placements, decides, and keeps what to change in a setting marked `restart`; the content module reads that setting
([settings in the content module](settings.md#in-the-content-module)) and declares the changes, which take effect at the
next start. For an entrance randomizer (an exit's `NextBancParamNameChild`, `NextBancParamNameAdult`, `NextStartPosName`
and `NextEventName`), a randomizer's freestanding items (the actor placed) and business scrubs (their
`ScrubBusiness_ShopItemActorName0..2`). A placement the file does not have, or a key it lacks, is an error of the stage at
the start (the patch says which): the mod's content is not added.

## Lights

A light where the game has none: a lamp's, a fire's. In the file of [a map](#a-map-by-its-json), or of the same form in one of
the game's (`"map": "SomeVillage", "age": "child"`); in Blender, a point light:

```json
"lights": [{ "id": "Lamp", "position": [4, 1.8, 3.5], "intensity": 10, "color": "#ffce95", "flicker": true }]
```

From code:

```ts
import { light } from "longshot/content";

light({ id: "Lamp", map: "KakarikoVillage", age: "child", position: [12, 42, -8], temperature: 2000, intensity: 10, flicker: true });
```

A **light** is a point light of the game's own kind, as a torch's glow or a door's highlight: it lights every model the
game draws around it. It is the light alone; what seems to shine (a lamp, a fire) is a [placement](#placements).

| Key | What it is | When left out |
|---|---|---|
| `id` | your name for it, in other letters than your other lights' (`Lamp` and `lamp` are one name) | needed |
| `position` | where it shines from | needed |
| `age` | `"child"`, `"adult"`, `"both"`, or `"none"` for a map of no age | both |
| `intensity` | how strong: the game's door highlights are 3, its torches 1 to 10, its lava 500 | 3 |
| `temperature` | its colour in kelvins, as most of the game's: a fire 2000, a lamp 2800, daylight 6500 | 2800 |
| `color` | its colour as `"#rrggbb"`, in place of `temperature` | |
| `radius` | the size of what shines, in metres | 0.2 |
| `flicker` | it flickers as a fire does | false |

Many of the game's maps share one scene of lights: a child's version and the adult's, a temple and its bosses' stages. A map
with a mod's light has a scene of its own, a copy of the one it had, and so has each map that had its lights through it: a
light for the child is not there for the adult, nor a temple's at its boss's. The lights of every mod's `light()` add up in
it. A map of the game's that has no such age is refused by name (a temple is `age: "none"`), and **none of your content is
added** until it is right. A mod that gives the map
another scene, or other parameters, by a patch or a file of its own is not seen by this: one of the two is then kept, and
the log says which.
The game lights each part of the picture with so many lights and no more: sixteen that overlap look right, forty leave
squares on the ground where some are missing. Forty in one place took 1.2 ms more of the graphics card's time a frame (an RTX
laptop, from 6.4 to 7.6 ms; 60 fps held).
**Preview**: seen in the game in both Kakarikos, at Zora's Fountain and in the Deku Tree, with `color`, `temperature` and
`flicker`, on one PC (Linux, NVIDIA).

## Paths and patrols

```ts
import { path, patrol } from "longshot/content";

const loop = path({
  id: "WellLoop",
  map: "SomeVillage",
  age: "adult",
  closed: true,                                   // a circuit: the last point leads back to the first
  points: [                                       // where a walker's feet go, in the order walked
    [12, 40.2, -8],
    [20, 40.2, -8],
    [24, 41.6, -2],                               // the top of a slope
    { at: [20, 41.6, 4], corner: true },          // a point the curve does not round
    [12, 40.3, 2],
  ],
});

patrol({
  path: loop,
  actor: "Npc_SomeVillager",                      // the game's actor that is placed there
  placement: "00a1b2c3d4e5f607",                  // its placement, as read.placements gives it
});
```

> **Preview.** Made from reading the game's own rails and schedules. A game run has confirmed a game character's
> patrol of a closed path, on a slope and round bends, and a mod's own guard walking. The rest is tested without the game: what a run has yet to
> confirm is in [docs/dev/reference/content.md](../dev/reference/content.md#paths-and-patrols).

Three declarations: a **path** is a line through a map, a **patrol** has a placed character walk it at every hour, and
a **schedule** gives a character a day of several actions. From them Longshot makes what the game's own walkers have:
the rail in the map's file, the placement's reference to it, and the character's schedule. Nothing moves the character
from your script: the game's own schedule walks it, as it walks the game's villagers, so it steps around what is in
its way and finds the path again by itself.

### A path

A path is the game's own kind of rail for walkers (a `Guide` rail), put in the map's static file
(`Banc/<map>/<map>_<Child|Adult>_Static.bcett.byml.zs`), where the game keeps its rails.

| Field | What | Left out |
|---|---|---|
| `id` | your name for it: a letter, then letters and digits, at most 24 | (required) |
| `map` | the map: `SomeVillage` | (required) |
| `points` | 2 to 64 points (a closed path 3 or more) in the order walked: `[x, y, z]`, or `{ at: [x, y, z], ... }` with what happens there ([below](#stopping-at-a-point)) | (required) |
| `age` | `"child"`, `"adult"` or `"both"`: which of the map's two versions | `"both"` (a rail in each) |
| `closed` | `true`: a circuit, its last point leading back to its first | `false`: it ends at its last point |
| `curve` | `"smooth"`: a curve through the points; `"straight"`: straight from point to point | `"smooth"` |

It returns the path's id, `0x` and 16 hex digits (the child's, when it is for both ages): the same at every start.

**The curve.** A smooth path is a spline: it goes through every point, and at each one it is rounded by the two points
beside it, the nearer one counting for more, so a short stretch after a long one does not swing wide. Each point gets
the two handles the game's own rails have, each a third as long as its own stretch, and the handles follow the slope.
A point with `corner: true` is not rounded (the path arrives and leaves straight), and `curve: "straight"` rounds
none. A wide bend takes three or four points around it; the further apart they are, the wider it is.

**Choosing the points.** A point is where a walker's feet go:

- Take each standing there with Link (`player.state().position`), on ground the map's walkers can reach.
- Put a point at the bottom and the top of a slope, and where its grade changes: the path's height between two points
  is the curve's, not the ground's. The walker stands on the ground either way; a path near the ground keeps it on the
  right floor.
- Two points that follow each other are at least 0.65 apart (a closed path's last and first too). Closer than that is
  refused, saying which.

### Stopping at a point

```ts
path({ id: "Rounds", map: "SomeVillage", age: "adult", points: [
  { at: [12, 40.2, -8], wait: 6, animation: "Act_LookAround", face: 90 },   // stands 6 seconds, looking about
  [20, 40.2, -8],
  { at: [24, 41.6, -2], wait: 2 },                                           // a short stop, as it arrived
] });
```

A point given as an object may hold the walker a while before it walks on, as the game's own rails do:

| Field | What | Left out |
|---|---|---|
| `corner` | `true`: a smooth path does not round the point | rounded |
| `wait` | seconds it stands there, above 0 and at most 3600 | it walks through |
| `animation` | what it does while it waits: the actor's own name for an animation, with `wait` | it stands |
| `face` | the way it stands on the point, in degrees about y as a placement's rotation (0 faces along z, 90 along x), with `wait` | as it arrived |

An animation's name is the actor's own (`Act_LookAround`, `Act_Think_Wait`): a name the actor does not have is not
played. The game counts a wait in frames, 30 to a second.

### A patrol

| Field | What | Left out |
|---|---|---|
| `path` | the path walked: `path()`'s result, a path of one age | (required) |
| `actor` | the actor that is placed there: the game's, or [your own](#your-own-actors-and-placements) | (required) |
| `placement` | that actor's placement in the path's map: its id, 16 hex digits | (required) |
| `gait` | `"walk"` or `"run"` | `"walk"`: the actor's own walk |
| `holds` | what it [holds](#what-a-character-holds) is in its hands (`true`) or out of sight (`false`) | in its hands, for your own actor given something to hold; else the game's way |

**Not every character can run.** A run plays the actor's own run animation, and many of the game's people have
none: of the five Hylian bodies looked at (`ML`, `MN`, `MO`, `WN`, `WX`) only `MN` has one; the dogs and cuccos do.
A `gait: "run"` for an actor without one is refused when the game starts ("has no run"), since the
character would stand where it is instead. An actor of your own may take another's run
([`animations: [{ from }]`](assets.md#the-games-own-animations)); one that brings animation files of yours is not
checked. A character with **no walk** is not refused, since not every body that moves walks (one of the game's floats
along its path with no walk clip), but the log says so: a copy with none was seen to stay where it was placed.

It returns the placement's id. What it makes:

- **The placement follows the rail.** Its `Rails` names the path's rail, in place of the rail it followed before, and
  its `MoveRadius` (how far from where it is placed the game lets it go) reaches the path's farthest place. The
  placement stays where the game placed it: the character walks to the path first, as the game's own do.
- **The schedule is the walk.** The actor's schedule becomes one action at every hour: the game's own walk along the
  rail its placement names, in place of its other actions for as long as your mod is on. The game keeps a schedule
  for each state of the story the character has something to say in, and the walk goes into every one of them, so
  the character walks your path whatever the player has done, and keeps what the story has it say in each.
- **The character keeps its own settings.** Each new action starts from the settings of the game's own walk in that
  schedule (or of a place gone to, for a schedule's `go`), or of the schedule's first action when it has none of that
  kind: a soldier keeps his spear in hand, a character how it turns to Link, its emotion and balloons. What belongs to
  the game's action is left out: how it moves (its run), its arrival at its place, its sleep, chase, flight, gathering
  and rain settings, and a posture taken from an action of another kind. The gait and the places are yours.

**The schedule is the actor's, not the placement's.** Every placement of that actor follows it. The game itself names
an actor for each place it schedules differently, so most characters are placed once; one placed in several maps
patrols in the map your path is in and would stand in the others. So an actor has one patrol or one schedule (several
placements of one actor may each patrol a path, at the same gait).

### A schedule

```ts
import { path, schedule } from "longshot/content";

const rounds = path({ id: "Rounds", map: "SomeVillage", age: "adult", closed: true, points: [...] });

schedule({
  actor: "Npc_SomeVillager",
  placement: "00a1b2c3d4e5f607",
  map: "SomeVillage",
  age: "adult",
  actions: [
    { at: "6:00", walk: rounds },                                                  // the morning's rounds
    { at: "12:30", go: [14, 40.2, 3], face: 180, animation: "Act_Think_Wait" },    // noon by the well
    { at: "20:00", go: [30, 41.0, -12], gait: "run" },                             // home, in a hurry
  ],
});
```

A schedule is a character's day: each action holds from its hour (`at`) until the next action's, and the last one
through the night until the first. A schedule of one action has no `at`: it holds at every hour (`patrol` is that, with
a walk).

| An action's field | What | Left out |
|---|---|---|
| `at` | when it starts: `"6:30"`, `"18:00"`, or a whole hour (`20`); in the order of the hours | (required, but for a schedule of one action) |
| `walk` | a path walked: `path()`'s result, of the schedule's map and age | one of `walk` and `go` |
| `go` | a place gone to and stayed at: `[x, y, z]` | one of `walk` and `go` |
| `face` | the way it stands at the place, in degrees about y | as it arrived |
| `animation` | what it does at the place: the actor's own name for an animation | it stands |
| `gait` | `"walk"` or `"run"`: how it walks the path or goes to the place | `"walk"` |
| `home` | `true`: it goes [home](#home-bed-and-states) | one of `walk`, `go`, `home` and `sleep` |
| `sleep` | `true`: it goes to its [bed](#home-bed-and-states) and sleeps (`animation`: how) | one of the four |
| `warp` | `true`: it is at the place at once, not walking | it walks |
| `holds` | what it [holds](#what-a-character-holds) is in its hands (`true`) or out of sight (`false`) | as a patrol's |

It returns the placement's id. What it makes, beside what a patrol makes:

- **Each place is an anchor.** A place gone to is put in the map's static file as a placement of the game's own kind
  for it, and the character's placement is linked to it (and reaches it). The game's own characters have theirs the
  same way.
- **The schedule is the day.** Each action is the game's own action of its kind (a walk along the rail, or going to
  the anchor of its number), with its start. The character walks to the place by itself when the hour comes.

A schedule walks **one path** (its placement names one rail; several actions may walk it) and goes to **at most 9
places**. The hours are the game's clock: where the game holds the time still, the action of that hour holds.

#### Home, bed and states

```ts
const closed = flag({ id: "MarketClosed", kind: "bool" });

schedule({
  actor: "Npc_SomeVillager", placement: "00a1b2c3d4e5f607", map: "SomeVillage", age: "adult",
  home: { at: [30, 41, -14], face: 180, door: "0a0b0c0d0e0f0102" },   // inside, behind that door
  bed: { at: [31, 41, -16], inBed: true },
  actions: [{ at: 7, go: [14, 40.2, 3] }, { at: 19, home: true }],
  states: [{ flag: ":MarketClosed", actions: [{ sleep: true, animation: "Rest_Sleep" }] }],
});
```

- **`home`** is where the character goes with `{ home: true }`: it walks there until its next action, as the game's
  villagers do at night, and the game's own homes make it disappear on arrival. `door` is a door of the map it opens on
  its way (its placement's id, in the same static file; yours by `place()`); without one it walks to the spot. The game
  puts the spot a few steps behind the door. A game run saw a character reach its home spot and stay in view there: that
  it disappears, and that it comes out for its next action, is not confirmed.
- **`bed`** is where it sleeps with `{ sleep: true }`. `inBed` for a bed with covers; `animation` how it sleeps (a name of the
  actor's own: the game's sleepers have `Rest_Sleep`, `Act_SitChair_Sleep`, `Sleep`). It is not woken.
- **`states`** are other days, each while a flag is set (`not`: while it is clear): the game's flag by its name, yours by
  its id. Of the states whose flag holds **the last is the day**, after the game's own states of that character. In a state
  the character's talk is that of its default schedule. Only your own flags are checked when the mod is made (`":Id"`, or
  your own id before the colon: a bool flag declared before it). A flag of the game's or another mod's is not checked:
  what the game does with a name it has no flag of is not confirmed, and with `not` a flag that is never set would make
  the state the day.
- A schedule with `states` and **no `actions`** leaves the character its own days, and gives it yours only while a flag
  holds. So the placement of a game character must not already be linked to an anchor of a kind a state goes to
  (`AnchorAction<n>`, `AnchorGoBackHome`, `AnchorSleep`), nor follow a rail a state walks: the content is refused with
  the reason, and `actions` (which replace the day) or another placement avoids it.
- **`warp: true`** on an action of a place, a home or a bed puts the character there at once, not walking. On a change
  of state it is not confirmed that the game warps (a run saw the character not come back with it, and with a walk it did).

Read from the game's schedules. A game run has confirmed a bed (the character goes to it and sleeps), a state that holds
while its flag is clear (`not`), and that of two states that hold the last is the day; a home through a door and `warp`
on a change of state are not confirmed yet.

### Your own actors and placements

```ts
import { actor, path, patrol, place } from "longshot/content";

const guard = actor({ id: "Guard", from: "Npc_SomeVillager" });
const post = place({ id: "Post", map: "SomeVillage", age: "adult", layer: "static", actor: guard, position: [12, 40.2, -8] });
patrol({ path: path({ id: "Beat", map: "SomeVillage", age: "adult", points: [...] }), actor: guard, placement: post });
```

A patrol's or a schedule's `actor` may be one your `actor()` made, and its `placement` one your
`place()` made:

- **The actor gets a schedule of its own**: a copy of the schedule of the actor it copies, changed, in its own pack.
  The game's actor keeps its own, so a copy is how one of several placements, or a stand-in for a game character, gets a
  different day. Not with a change of its `AISchedule` component in the same `actor()`: one of them.
- **A copy of your own actor** starts from the schedule that actor has, its `states` and its `talk` included. Its own
  `actions` are its day in those states too; its own `states` come after them. It is refused where the actor it copies
  changes its `AISchedule` component itself.
- **The placement is in the map's static file**, where the rails are: `layer: "static"`, and one age (the path's).
  A game placement you gave your actor with [`change`](#changing-the-games-placements) walks too.

**Finding the placement.** From your entry, in an earlier session: `await read.placements("SomeVillage_Adult", { actor:
"Npc_SomeVillager" })` gives each placement's `id`. It must be one of the map's static file (`layer: "static"`), the
file of the rail. At the start the stage checks it against your game: a map the game does not have, a placement the
file does not have, one that is another actor's, or an actor with no schedule stops your content, and the log says
which. Your own actor at one of the game's placements needs your `change()` of that placement to it (or a `place()` of
its own): without one the placement is still the game's actor, and the stage says so.

### Not yet for paths

- **Talking to every walker.** In the adult village's test one walker stopped and talked, and two did not answer the
  talk button while on their paths (one of them answers at its other placement, which follows no path). Why is not
  yet known, so try the talk of the character you choose.
- **More than one path a schedule.**
- **A point's wait until a flag**, which the game's rails have beside the wait in seconds.
- **Other kinds of rail** (a moving platform's, a sound's). A typed patch's [`rails`](files.md#rows-placements-texts-flags-and-rails)
  adds any.

## Texts

```ts
import { text } from "longshot/content";

text({ file: "ActorMsg/Npc.msbt", label: "MyMod_Greeting", text: { en: "The woods are quiet today.", fr: "Les bois sont calmes aujourd'hui." } });
```

Sets a label of a message file in every language's text archive, added or in place of the game's text (the label
and the line above are made up: a label of the game's is one you read from your own game's message files). Line breaks
are kept; control tags are written between braces, so a brace of your text is written twice: `{{` and `}}`.

A new language of the game's, with its own choice on the Game language row, is a [game language](i18n.md#game-languages)
instead: its texts are files of the mod's, no content module.

**Languages.** A text is one string (every language), or an object by language: `en`, `fr`, `es`, `de`, `it`, `nl`, `pl`,
`ru`, `pt`, `ja`, `ko`, `zh-Hans`, `zh-Hant`, or an archive's own code (`USen`, `EUfr`: the American and European
English differ). A language you leave out gets your manifest's `defaultLanguage`'s text, else English's, else the first.

### Control tags

A message file's text holds the game's control tags (a colour, a button's icon, a pause, the player's name, a new page)
between its words. Write them between braces:

| Tag | What | In this build |
|---|---|---|
| `{tag:<group>.<type>}`, `{tag:<group>.<type>:<hex>}`, `{/tag:<group>.<type>}` | a tag by its numbers, as the game's file has it: its group and type (0 to 65535) and its parameters' bytes (two hex digits each), or a tag's end | **yes** |
| `{color:highlight}` ... `{/color}` | words in the colour the game uses for key words (places, items, prices) | Preview |
| `{icon:<name>}` | a button's icon: `A`, `B`, `ZL`, `Plus` | Preview |
| `{pause:<n>}` | a pause | not in this game: refused |
| `{name}` | the player's name (Link's) | not in this game: refused |
| `{page}` | a new page of the message box | Preview |

**The named tags are Preview:** Longshot knows which of the game's tags each one is (found from where the game's own
texts use them), but no game run has shown each yet: the highlight's colour and which button each icon draws are for a
run. `{pause}` and `{name}` have no tag in this game, and any other colour or icon name is refused, naming it. The
numbered form always works, taken from the player's own game: read the text with
`read.text(file, label, { tags: true })` and you get it with each of its tags as `{tag:...}`; give that text (your
words changed around its tags) to `text()`, and the same tags are written back.

```ts
// (from the entry: the text with its tags, from the player's own game. It is the game's text: it reaches the content
// module through a setting marked restart, and stays on the player's PC: never in a file the mod ships or a commit)
const line = await read.text("ActorMsg/Npc.msbt", "MyMod_Greeting", { tags: true });   // "Hi {tag:...}there"
```

`{{` is a `{` and `}}` a `}`. Anything else between braces is an unknown tag and refused, naming it, as is a lone `{`
or `}`: the mod's content is not added (the log says why).

### New message files

```ts
import { messages, text } from "longshot/content";

const signs = messages({ file: "EventFlowMsg/Signs.msbt", labels: { Sign1: "Welcome!", Sign2: { en: "Keep out", fr: "Défense d'entrer" } } });
// "EventFlowMsg/M37444242_Signs.msbt": text({ file: signs, ... }) adds labels to it, read.text reads it
```

A message file of the mod's own, in every language's text archive, named with your mod's word so no game file and no
other mod's has it: `<folder>/<name>.msbt` (a folder of letters, digits and `_`, a name as an id) becomes
`<folder>/<word>_<name>.msbt`. Its texts are as `text` takes them. The game reads a message file only where its own
data names it (an event flow, a component of an actor), so it is for your own actors and events: **Preview**, as no game
run has shown the game reading a new one yet.

## Plants

Grass, moss, stones and undergrowth, as thick as the game's own. By hand in the file of [a map](#a-map-by-its-json); from Blender, a mesh
with `plants` = `"turf"`, and they grow all over it:

```json
"plants": [{ "id": "Lawn", "kind": "turf", "plant": 0, "points": [[4, 0, 2], [4.4, 0, 2.3], [5, 0, 1.8]] }]
```

From code:

```ts
import { plants } from "longshot/content";

plants({ id: "Lawn", map: "SomeVillage", age: "child", kind: "turf", plant: 0,
  points: [[4, 40.1, 2], [4.4, 40.1, 2.3], [5, 40.1, 1.8]] });
```

The game's grass, moss, stones and undergrowth are not actors: a map lists each tuft's place, and the renderer draws them
in their thousands, swaying and parting for Link. `plants` adds to a map's own list, at your `points` (each on the ground:
they do not fall to it), and gives a [map of yours](#maps) lists of its own. `plant` is which of the kind's it is, one the map has
(a map of yours: the map it is `like`); the log names those it has. Each takes its size and its colours from one
of the game's, spread over them. A plant the map has not, or a point too far out, is left out and the
others are placed: the log says which. **A map without foliage, or with none of that `kind`, stops your content**: there is
nothing to go by, and none of your items, actors and maps are added.

A file of the game's with your plants in it is served whole: two mods with plants of one kind in one map, the one lower in the list
wins. A file of the game's that Longshot would not write back byte for byte, your plants apart, is left as it is, without
your plants (the log says it cannot be read). The file is made at the first start and kept: it is made again when your plants
or the game change. In a map of yours, plants have `age: "none"`. **Preview**: a game run has drawn turf made by `plants` in a map of the game's and in a map of the mod's, and undergrowth in
the latter, and there moss and stones too: each map of the game's has only some of the plants, and the log names those the map a mod's is `like` has. A map's name in another case is the same map: its plants are one file.
A declaration has at most 4,096 points and 256 KB as JSON. A map of yours that has plants makes its own foliage scene: a
`FoliageScene` in its `params` is refused.

## Typed patches

```ts
import { patch } from "longshot/content";

patch({ target: "Life/LifeParameters/Enemy_Octorok.game__life__LifeParameters.bgyml",
        ops: [{ op: "set", path: "MaxLife", value: 12 }] });
```

Any [patch file](files.md#typed-patches-changing-keys-not-whole-files) a mod's `patches/` folder can hold, as a call: keys of a parameter file
(`ops`), rows of a table (`rows`), placements of a map and its AI groups (`placements`), its rails (`rails`), texts of a message file
(`texts`, with `file`; `create` for a file the archive lacks), new flags (`flags`), events of an event flow (`flow`);
and `from`, to make a new file of another. The content stage writes it as such a file of your mod, so
it applies, conflicts and is logged exactly as the file would be. It needs the permission **`content.patch`** (low: "Can
change the game's data in checked ways"); a content module that only calls `patch`, `serve` or `particleLimit` needs no `content.add`. A patch the file's rules refuse (no `target`, an op that is not one, two kinds
of ops) is refused here with the same reason, and your mod's content is not added; an op that does not apply to the
player's file (a key or path it lacks, a text with an unknown tag) is left out and named in the log, as the file's is.
It returns nothing.

Its ops can say which rows, placements or rails they change and by how much, rather than list them: `where` in place
of a key or hash, and `{ $add: n }`, `{ $mul: n }` or `{ $atLeast: n }` as a `set`'s value ([deferred ops](files.md#deferred-ops-where-and-relative-values)).
These are worked out at the start, on the player's file as the mods above yours in the list left it, so the patch
follows the player's game and the other mods without reading their data first:

```ts
patch({ target: "Banc/KokiriForest/KokiriForest_Child_Dynamic.bcett.byml.zs",
        placements: [{ op: "set", where: { actor: "Obj_Pot*" }, path: "Translate/1", value: { $add: 60 } }] });
```

Use it for patches made at the start, from your settings marked `restart` or your mod's own files
(a table imported as JSON); a patch that never changes is simpler as a file. What your entry read in an earlier session
(`read`) reaches the content module only through a setting marked `restart` that the entry set, of scope `profile` or
`global` (one of scope `save` reads its default there, as no save is loaded) and of a type that holds the value (a
`text` setting holds up to the `maxLength` it declares: 256 bytes when it declares none, 4096 at most), as
[`change`](#changing-the-games-placements) does ([settings in the content module](settings.md#in-the-content-module)):
the content module cannot import `longshot/storage`, and reading data an earlier session stored is not in the API yet.

**More particle effects at once**: `particleLimit(1024)` raises the game's limit on them, with no patch to write
([the game's effect limit](gfx.md#the-games-effect-limit)).

## Sounds: the game's music replaced

```ts
import { sound } from "longshot/content";

sound({ replace: "BGM_Field", file: "music/field.ogg" });   // the stream's name, and your file
```

`sound` puts your file in place of one of the game's **streams**: its music and long sounds, the files of
`Sound/Resource/Stream/` (`replace` is a file's name there without `.bwav`; your game lists them as its `songs` and
`sounds`, [`Longshot.exe mod data`](tools.md#data)). Wherever the game plays that stream, it plays yours. Nothing of the
game ships with your mod: the content stage decodes your `.ogg` (Ogg Vorbis) or `.wav` file on the player's PC, gives it
the stream's channels (a mono file to both sides of a stereo stream, a stereo one mixed for a mono stream), resamples it
to 48 kHz and writes it in the game's own format (a DSP-ADPCM BWAV), once: the next start with the same files writes
nothing. It needs `content.add`, and returns the stream's name.

| Field | What | Left out |
|---|---|---|
| `replace` | the game's stream: letters, digits and `_` | (required) |
| `file` | an `.ogg` or `.wav` file of your mod's folder, at most 16 MB and 20 minutes | (required) |
| `loop` | `true`: it plays again from its start (or `loopStart`) each time it ends; `false`: once | as the game's stream: a looping stream's music loops whole, from its start |
| `loopStart` | where its loop starts, in seconds from its start (on a 14-sample frame, so within 0.3 ms) | its start |

A stream the game does not have, or one of more than two channels or of another format (some cutscenes' 5.1 sound),
is not replaced: the log says why and the game's own plays. Two mods replacing one stream: the one lower in the list is
heard. **Preview**: the format is written from reading the game's files, and a game run has yet to play a replaced
stream (docs/dev/reference/content.md#what-a-game-run-has-to-confirm).

**Not yet: a sound inside a `.bars` archive** (the game's effects, voices and short sounds, which it keeps many to an
archive, `Sound/Resource/*.bars.zs`). The game plays the first part of such a sound (its *prefetch*, about 0.3 s) from
the archive in memory and the rest from a stream of its own, so replacing one means rebuilding the archive, its
metadata and its prefetch exactly; until that writer exists, a mod's own short sounds are played with
[longshot/audio](audio.md). An actor can play another game actor's short sounds, its own kept for the rest:
`changeActor`'s [`sounds`](#sounds-of-another-actor).

## A game file at another path (alias)

```ts
import { alias } from "longshot/content";

alias({
  from: "Model/Player_Adult_Demo_Animation.Skeleton.bfres.zs",   // the game's file
  to: "Model/Player_Adult_02_H_Animation.Skeleton.bfres.zs",     // where the game finds it too
});
```

`alias` serves one of the game's own files at a second path of its RomFS: where the game asks for `to`, it reads a copy
of `from`. The copy is made by the content stage on the player's PC from **their own game**, once (each start reads
`from` to see whether it changed; a game update that changes it makes the copy again), so your mod ships nothing of the
game. It needs `content.add`, and returns `to`.

It is for a file the game expects beside another and lacks. The case it was made for: an actor that plays another
actor's animation file **retargeted** (`IsRetarget: true` in its Animation component's `AnimationResources`, as the
game's young Epona plays the adult horse's) needs the skeleton that file was made for, `<file>.Skeleton.bfres.zs`
beside it in `Model/`. Only some of the game's animation files have one. Name a file without one and the game waits for it
when it loads the actor, and the load never ends. A skeleton of the same model served under the file's name is enough
(the mod needs `content.patch` for the patch and `content.add` for the alias):

```ts
import { alias, patch } from "longshot/content";

// child Link plays adult Link's riding clips, fitted to his own skeleton
patch({
  target: "Component/AnimationParam/Player_Child.engine__component__AnimationParam.bgyml",
  ops: [{ op: "add", path: "AnimationResources/-",
          value: { IsRetarget: true, RetargetModel: "Skeleton", ModelProjectName: "Player_Adult_02_H_Animation" } }],
});
alias({
  from: "Model/Player_Adult_Demo_Animation.Skeleton.bfres.zs",
  to: "Model/Player_Adult_02_H_Animation.Skeleton.bfres.zs",
});
```

| Field | What |
|---|---|
| `from` | the game's file: its RomFS path, at most 255 bytes, `/` between its parts, no leading `/`, no `.` or `..` part, no `\` or `:` |
| `to` | the path it is served at too, the same rules, and a path every system can write: at most 24 parts, each a name Windows holds too (no device name such as `CON`, no `.` or space at its end, none of `<>:"\|?*`), no folder ending in `.zs` (the layers read such a folder as an archive's members), no part ending in `.new` or starting with `.lslink-` (Longshot's own names while it writes), and not ending in `.lspatch` (the layers read such a file as an asset patch of another, [Asset patches](files.md#asset-patches)); it ends in `.zs` when `from` does, and not when it does not (in any case) |

A `from` the game does not have, or cannot read (over 256 MiB, or not decoded), is not served: the log says which
(`mods: <id>: content: romfs/<to> is not made: ...`), and the copy is tried again at the next start, as it is after a
write that failed (a full disk). A `to` the game has already is served the copy in its place, as a file of your mod's
`romfs/` would be, and two mods' files at one path follow the list's order ([files](files.md)). A `to` one of your
mod's own declarations makes already (a `sound`'s stream, an item's icon) is that declaration's: the alias is left
out. One alias or [`serve`](#a-file-of-your-own-by-a-setting-serve) a path in a mod, and none under another's `to`
(`Made/A` and `Made/A/B.bin`): `Made/A` would be both a file and a folder, and the second call throws.

To change the copy, ship your changes rather than the changed file: an [asset patch](files.md#asset-patches) at
`romfs/<to>.lspatch` applies onto the copy (in place of the game's file at `to`, when the game has one), and a
[typed patch](files.md#typed-patches-changing-keys-not-whole-files) of `to` applies to it as to any file of your mod.
(To ship a changed copy at a new path without an alias, name `from` as the patch's source: [a file made from
several](files.md#a-file-made-from-several) does it with one file too.) The asset tools work on game paths, so make the
patch against `from` and move it:

1. `Longshot.exe mod asset extract <from>`, edit `extracted-assets/<from>`, then `Longshot.exe mod asset diff <from>`.
   This writes `romfs/<from>.lspatch`.
2. Rename it to `romfs/<to>.lspatch` (with `.zs` when `to` has it). Do not leave it at `<from>`: there it would
   change the game's own file.

`mod asset status` looks for a game file at `<to>`, so it says `no game file` for this patch, and that it does not check
what your content module makes, though the game applies it. Check it in the log of a start instead: the line `mods: <id>: N RomFS files (M of them asset patches)`
counts it, and a patch that is not applied gets its own line, `mods: <id>: romfs/<to>.lspatch: not applied: <why>`
(after a game update that changed `from`, for one). A file the PC build rewords (a text archive whose button names
it changes) is copied as the player's game serves it, reworded, while `extract` gives the game's original: a patch
made that way names other bytes and is not applied. For such a file, make the patch against the copy itself: the
file `romfs/<to>` in one of the folders of the game folder's `modcache/content/` (one for each mod's content stage),
written at the first start with the alias.

## A file of your own by a setting (serve)

A file in your mod's `romfs/` is always served. `serve` serves one only when your content module says so, so a setting
can choose it:

```toml
# mod.toml
content = "src/content.ts"
permissions = ["content.patch"]
requires = ["content.serve"]

[[settings]]
id = "red_sword"
type = "toggle"
label = "Red sword"
default = false
restart = true            # the content module reads it only at the start
```

```ts
// src/content.ts
import { serve } from "longshot/content";
import settings from "longshot/settings";

if (settings.get("red_sword")) {
  serve({
    file: "variants/red/Weapon_Sword_Master.bntx.zs",    // a file of your mod's
    to: "UI/Tex/Icon/Weapon_Sword_Master.bntx.zs",       // where the game finds it
  });
}
```

Mark the setting **`restart`**: the content module runs while the game starts, so a change shows from the next start.

It is for a file the game finds by a name no patch can change: the pause menu's icons (`UI/Tex/Icon/<actor>.bntx.zs`, and
their shadows, `UI/Tex/IconSh/<actor>_Sh.bntx.zs`) are looked up by the actor's name. Where the game names the file in its
data (an actor's model in its `ModelInfo`), ship each one in `romfs/` under a name of its own and choose with a
[typed patch](#typed-patches) instead.

| Field | What |
|---|---|
| `file` | the file, in your mod's `variants/` folder (small letters, at the mod's top; any folders below it), at most 64 MB. It is served as it is, so a `.zs` is a zstd frame already, as in `romfs/`. Not an asset patch (`.lspatch`) |
| `to` | the RomFS path it is served at, by the rules of [`alias`](#a-game-file-at-another-path-alias)'s `to`; it ends in `.zs` when `file` does, and not when it does not |

It needs `content.patch`, and returns `to`. A mod that uses it adds `"content.serve"` to
[`requires`](manifest.md#dependencies): an older Longshot has no `serve`, and would add nothing of the module's.

- **`variants/` is `romfs/`'s equal for what may be in it**: your own files and changed ones, never an unmodified file of
  the game's. `mod check` warns of each file of the game's formats in it, and a release with a `variants/` folder is
  marked as replacing game files. Anywhere else in the mod such a file is refused.
- **Your `romfs/` wins.** A file of your mod's `romfs/` (or `romfslite/`) at `to` is always served in its place, and the
  log says so: `mods: <id>: content: serve() at <to> has no effect: ...`. Keep a file the setting chooses out of `romfs/`;
  with the setting off and nothing served, the game's own file (or another mod's) is.
- Two mods' files at one path follow the list's order ([files](files.md)). A `to` that one of your other declarations makes
  (a `sound`'s stream) is that declaration's, and the `serve` is left out. One `serve` or `alias` a path, and none under
  another's `to`, as for [`alias`](#a-game-file-at-another-path-alias).
- A [typed patch](files.md#typed-patches-changing-keys-not-whole-files) of `to` applies to the served file, as to any file
  of your mod's.
- A `file` that is not there is not served: the log says which, and it is tried again at the next start.

## Flags

```ts
import { flag } from "longshot/content";

const opened = flag({ id: "ChestOpened", kind: "bool" });                         // "M37444242.ChestOpened"
flag({ id: "Visits", kind: "int", default: 0 });
flag({ id: "Mood", kind: "enum", values: ["Calm", "Angry"], default: "Calm" });
```

Adds a flag to the game's own flag list (`GameData/GameDataList.Product.<n>.byml.zs`), under your game name. The game's
code and data can then name it as one of theirs, and your entry reads and writes it with
[`game.flags`](reference.md#longshotgame) and hears it change in `flagChanged`, as the game's own flags:

```ts
import { flags, flagChanged } from "longshot/game";
import log from "longshot/log";

flagChanged.on((e) => log.info(`opened: ${e.value}`), { flag: ":ChestOpened" });   // e.flag: "M37444242.ChestOpened"
flags.set(":ChestOpened", 1);
```

Your script names your flag by its id, `":ChestOpened"` (another mod's: `"owner/name:ChestOpened"`), as it names your
items; Longshot reads and writes the flag of that game name, your word and the id. `flagChanged` tells its game name
(`e.flag`), whichever way the listener named it. A name with a `:` that is not a declaration's id is `UnknownNameError`.

| `kind` | The game's list | `default` (when left out) | `game.flags` |
|---|---|---|---|
| `bool` | `Bool` | `false` | `get` 0 or 1, `set` |
| `int` | `Int` | `0` (32 bits, signed) | `get`, `set` |
| `uint` | `UInt` | `0` (0 to 4294967295) | `get` |
| `enum` | `Enum` | the first of `values` (1 to 512 names) | `get`, `set`: the value's hash (MurmurHash3 x86 32 of its name); `enumValue`: its name |
| `float` | `Float` | `0.0` | not read (the game's other code can) |
| `string` | `String64` | `""` (at most 63 bytes) | not read |

`reset` (optional) is the game's `ResetTypeValue` bits: which of the game's resets set the flag back to its default. What
each bit means is not known; leave it out (0: no reset) or copy the bits of a game flag that behaves as you want.

`bind` (optional, a `bool` only) has Longshot keep the flag set to something it knows, at the moment the game knows it,
on the game's own thread: an event flow can branch on it with nothing waiting on your script. `"ocarina.sung"` is set
as the ocarina recognises a song, before the flow goes on with it: true when it was heard (the microphone), false when
it was played on the note buttons ([Songs](game-events.md#songs)). A game build without the song's hook site sets
nothing (`has("game.songPlayed")` is false).

**Not saved.** A flag of yours lives from the game's start until it quits, the same in every slot: the game never writes
it into a save. For a value kept with the playthrough, use [`storage.save.flags`](storage.md#save-flags) (kept beside the
save, the game never reads it), or, for one of your placements, a saved flag (below).

### Flags that follow the clock

```ts
const night = flag({ id: "Night", kind: "bool", bind: { hours: [20, 6] } });   // true from 20:00 to 6:00
```

A bool flag with `bind: { hours: [from, to] }` is set by Longshot while the game's clock is in those hours (over midnight
where the second is the earlier), in play and while a map loads, so a map comes up as the hour has it: an event flow of
yours branches on it as on `"ocarina.sung"`, with nothing waiting on your script. Longshot looks at the clock once a
frame and sets the flag's live value then, before `hourPassed` is told: a flow the game runs in the same frame the hour
turns still reads the hour before, and from the next frame on the new one. Longshot follows the clock for a mod
that runs a script (its `main`); a mod of content alone has its hour flags left at their default for now. From a script
the time is `state().timeOfDay`, the hours as they pass `hourPassed` (`longshot/game`), and `world.setTime` and
`world.holdTime` set and hold it.

### Saved flags

```ts
import { flag, place } from "longshot/content";

place({ id: "Chest1", map: "SomeField", actor: "Obj_SomeChest", position: [10, 0, 4], age: "child" });
const done = flag({ id: "Chest1", kind: "bool64", saved: true });   // "0x...": the placement's id, its key
```

A `bool64` flag is the game's own kind for what a placement remembers (a chest opened, a heart taken): its key is the
placement's 64-bit id, and the game keeps it in the save. `flag({ id, kind: "bool64", saved: true })` gives the game
that flag for one of **your** placements: `id` is the placement's (`place`, declared before it; one placed for both ages
has a key for each), and the result is its key, as `items.checked` reports it. Without it the game has no such flag for
your placement, and a chest of yours closes again at the next load. `reset` is as above; there is no `default` (it starts
not set). It needs the permission **`save.flags`** (high: "Can change what your game saves and how"), as a `patch` with
a `bool64` flag does.

The game's list of these flags is sorted by key and a save keeps the keys that are set, so the stage puts yours in at
its sorted place and no offset of the save moves: a save made with your mod loads without it (the game skips a key it
does not have; your flag is dropped at its next save), and a save made before your mod loads with it unset. Only
`bool64` flags are saved yet: `saved: true` on another kind is refused, as such a flag would move the save's offsets.

**Preview**: `has("content.flag.saved")` is false until a game run shows a saved flag kept through a save and a load,
an older save loading with it unset, and a save made with it loading with the mod off
([docs/dev/reference/content.md](../dev/reference/content.md#new-flags-in-the-games-list)).

A name whose hash the game's list has already (any kind) is not added, and the log says so; two mods adding one name
differently are a conflict.

## Reading the game's data

From your entry, `read` of `longshot/content` gives facts from the game's data as it is played: after every mod's
changes, your own content included. Your content module has forms of its own for three of them, read at the call from
the game as the mods above yours left it ([ordered reads](#in-the-content-module-ordered-reads)). It needs the
permission **`content.read`** (low: "Can read the names and data of the game's actors and texts"). These are facts of
play, values never bytes, so a mod may hold it with network permissions (a multiworld client naming items).

```ts
import { read } from "longshot/content";

const row = await read.row("ActorInfo", "Enemy_Octorok");               // { CalcRadius: 80, ModelProjectName: ..., __RowId }
const info = await read.row("GameActorInfo", "Enemy_Octorok");          // null: no such row
const life = info && typeof info === "object" && "Life" in info ? info.Life : null;    // (a row is a Value: narrow it)
const name = await read.actorName("Enemy_Octorok");                     // "Octorok", in the game's language
const mine = await read.actorName(":Rupee7");                           // your own item, by its id
const place = await read.mapName("KokiriForest_Child");                 // the place's name the game shows, or null
const arrows = await read.item("Item_Arrow_10");                        // { name, icon, alias, bundle }, or null
const fr = await read.text("ActorMsg/PouchContent.msbt", "Obj_Rupee_Blue_Name", { language: "fr" });
```

- **`row(table, key)`**: a row of one of the game's tables (`RSDB/<table>.Product.<n>.rstbl.byml.zs`: `ActorInfo`,
  `GameActorInfo`, `PouchActorInfo`, `Location`...) by its key (`__RowId`: an actor's name in the actor tables), or
  `null`. Numbers and strings are as they are; a 64-bit number past 2^53 is its decimal text; a hash map's keys are
  decimal text; binary data is `null`. A table the game does not have is `UnknownNameError`.
- **`text(file, label, { language, tags })`**: a label of a message file in a language's text archive, as plain text (the
  game's control tags, its colours and icons and the player's name, left out), or `null`. With `tags: true`, the text with
  its tags, written as `text()` takes them ([control tags](#control-tags): `{tag:...}`, braces doubled).
- **`component(actor, name)`**: an actor's component as the actor has it (`read.component("Enemy_Octorok", "Life")`):
  its file with what it inherits filled in, and each file it names in that value's place, so a path read
  (`LifeParameters.MaxLife`) is the path `components` changes. `null` when the actor has no such component. For a value
  relative to the game's, `{ $mul: 2 }` in `components` is simpler: it is computed on the player's PC.
- **`placements(map, { param, actor })`** (each with its `file`, which `change` names): the actors placed in one of the game's maps (`state().map`'s name:
  `KokiriForest_Child`, `InsideTheDekuTree`), from its `Banc/.../<map>_Dynamic` and `_Static` files as the layers serve
  them: each `{ id, actor, layer, file, name?, position, rotation, scale, params }`, `name` the placement's `Name` when it has one (a
  Gossip Stone's message label), `rotation` its turn in degrees about x, y and z, to 1e-4 (`[0, 0, 0]` when the file
  has none or it is not three numbers), `scale` its size per axis (`[1, 1, 1]` likewise), `id` the placement id that `items.checked` names a check by and
  `rules.rewards` takes, `params` its placement's parameters (a chest's `Drop__DropActor`). `param` keeps the ones
  whose parameters have that key, `actor` those of that actor (`Obj_GossipStone_A_01`). `null` when there is no such
  map. This is how a randomizer or a tracker learns the
  game's checks from the player's own game at run time, with no table of ids in the mod. Each call reads the files
  again: read a map once. The placements are handed over in parts as they are read; a placement over 256 KiB as JSON
  is `LimitError`, and a map file that cannot be read is `HostError`; either way none of that map is given. The
  placements are made into values in your mod's heap (64 MB): a very large map that
  does not fit there is `LimitError` too, its values let go. A
  placement whose `Translate` is not three numbers, or whose id is 0, is left out.
- **`actorName(actor, { language })`**: what the game calls an actor: its `_Name` label in `ActorMsg/PouchContent.msbt`,
  `ActorMsg/Enemy.msbt` or `ActorMsg/Npc.msbt`, else that of the actor its `ActorInfo` row names for its name
  (`ActorName`: `Npc_Kokiri_Fado_Adult` has none of its own and is named as `Npc_Kokiri_Fado_Child`), or `null` (most
  objects have none). A label of its own comes first even where its row names another actor: a mod's copy of such an
  actor keeps the name its content module gave it, though the game may show the other actor's there.
- **`item(actor, { language })`**: what the game shows of an item, from its pack: `{ name, icon, alias, bundle }`.
  `alias` is the actor the pack's ActorParam names for its name (`ActorNameRef`, along its parents), when it names
  another actor (a bundle of arrows is named as the arrow), else `null`; `name` its `_Name` label in
  `ActorMsg/PouchContent.msbt` under that alias, else under its own name (`null` when neither has one); `icon` the actor
  whose icon the game has (`UI/Tex/Icon/<icon>.bntx.zs`: its own, else its alias's), which `<Icon item={icon}>` shows,
  or `null`; `bundle` the actors its PouchContent component says it gives with it (`BundleActor`), empty when none.
  `null` when the game has no pack for that actor. Your own item by its id too (`:Rupee7`).
- **`mapName(map, { language })`**: the name of the place a map is, as the game shows it to the player (`state().map`'s
  name: `KokiriForest_Child`). It is the label of the map's name in `LocationMsg/Location.msbt`, with `_MQ`, then
  `_Alternative`, then `_Child` or `_Adult` taken off its end. Failing that, it is the label of the `Banc/` folder the
  map's files are in, so a boss's room is named by the place it is in. `null` when neither has a label: show the map's
  own name then.
- **`mapFrame(map)`**: what the game's own picture of a map on its map screen shows of the world, to draw points of
  the world on it (a tracker's checks, from `placements`): `{ location, picture, left, right, top, bottom, drawn,
  floors }`.
  `picture` is the picture's name, which `<Image map={picture}>` shows ([pictures and icons](ui.md#pictures-and-icons));
  `left` and `right` are the world's X at the picture's left and right edges, `top` and `bottom` its Z at its top and
  bottom edges, in the units of the placements' positions. A point `[x, y, z]` is at `(x - left) / (right - left)`
  across the picture and `(z - top) / (bottom - top)` down it, whichever way the picture lies. Its pixels are square:
  the game's capture gives an area's height in metres, of which its picture shows the middle two thirds, and a
  dungeon's picture's width, the other edge by the picture's ratio. `location` is the place as the map screen names it (`KokiriForest`). The child's map has the child's picture
  and the adult's the adult's; an `_Alternative` map the place lists has the picture of the map it stands for. When
  the place named as the map has no picture of its rank, the first place that lists the map is used instead. A
  dungeon's map is drawn floor by floor: `floors` lists them top to bottom, each
  `{ name, back, main, y, places, rooms }` (`name` as the map screen shows it, `3F`, `B1`; `back` the floor's ground and
  `main` its rooms over it, pictures `<Image map>` shows, `null` when the game has none), and `picture` is the whole
  dungeon's (`null` when it has none), every picture over the same edges; an area's `floors` is empty. Which floor a
  point is on, from the game's dungeon maps file: `places` are the ids of the placements the map screen shows on that
  floor (its chests, its Gold Skulltulas, its doors), `rooms` the dungeon's rooms on it (a placement's room is its
  `params.DefaultDungeonRoomIndex`; a room on several floors is on each), and `y` the height the floor starts at, `null`
  (and no places or rooms) when the file says nothing of it. Some places lie above the height of the floor over the one
  the map screen shows them on: by its `places` first. `drawn` is the part of the picture the map is drawn on, its
  opaque pixels' box (a small area's map fills only its middle), `{ left, top, right, bottom }` as fractions of the
  picture's width and height (all of it, 0 to 1, when its pixels cannot be read): to scale that part up to a box. `null`
  when the map screen shows no picture of that map of its own.

  ```tsx
  const frame = await read.mapFrame("KokiriForest_Child");
  const at = (p: [number, number, number]) =>
    frame && [(p[0] - frame.left) / (frame.right - frame.left), (p[2] - frame.top) / (frame.bottom - frame.top)];
  // <Image map={frame.picture} />, and each point at that fraction of its box (its box sized as the picture is)
  ```
- **`mapParam(page)`**: one page of the game's maps file (`Banc/BancBasedResource/MapParam`): what its map screen and
  minimap show of an area or a dungeon, as the file has it after every mod's changes. A page is a map's name as
  `state().map` and the map's `screen().page` ([the map](map.md)) give it (`KokiriForest_Child`, `InsideTheDekuTree`).
  A Master Quest dungeon's page (`InsideTheDekuTree_MQ`) is read from Master Quest's maps file
  (`AoC1/Banc/BancBasedResource/MapParam`), which has it where the normal quest's has none: `file` says which file a
  page came from.

  The keys are the file's own, so a path you read is the path a [typed patch](#typed-patches) of the file changes:

  | Read | What | The patch's `path` (its `target` is `file`) |
  |---|---|---|
  | `Facility[i]` | a place the map shows an icon of: `InstanceID`, `IconType`, `GameDataHashName`, `Trans`, `HeartPieceHash0`, `HeartPieceHash1` | `<page>/Facility/<i>`, `<page>/Facility/-` to add one |
  | `CollectSign[i]`, `CollectSignAll[i]` | a Gold Skulltula: `InstanceID`, `Trans`, `OriginTrans`, `IsUseOriginTrans`, `IsInBox` | `<page>/CollectSign/<i>`, `<page>/CollectSignAll/<i>` |
  | `CollectHeart[i]`, `CollectHeartAll[i]` | a Piece of Heart: `InstanceID`, `ActorHash`, `GameDataHashName`, `Trans`, `Type`, `IsInvisible` | `<page>/CollectHeart/<i>`, `<page>/CollectHeartAll/<i>` |
  | `TBox[i]` | a chest: `InstanceID`, `Trans` | `<page>/TBox/<i>` |
  | `EntranceAnchor[i]` | an entrance the map shows an icon of: `InstanceID`, `IconType`, `IconRotate`, `Location` (the place it leads to), `Trans`, `IsVisible` | `<page>/EntranceAnchor/<i>` |
  | `PlayerIconAnchor[i]` | where the map shows Link after a warp: `InstanceID`, `Trans`, `Rotate` | `<page>/PlayerIconAnchor/<i>` |
  | `CenterTrans[i]` | an area of the page (a few areas have them): `AreaID`, `RoomNo`, `Trans`, `ZoomScale` | `<page>/CenterTrans/<i>` |
  | `Floor[f]` | a dungeon's floor, the lowest first: `TransY` (the height it starts at), its own `Facility`, `CollectSign`, `CollectHeart`, `TBox`, `EntranceAnchor`, `PlayerIconAnchor` | `<page>/Floor/<f>/TBox/-` |
  | `Floor[f].Door[i]` | a door or shutter on the floor: `InstanceID`, `Trans`, `Rotate`, `IsBossRoom`, `IsChainLocked`, `ChainLockHash` | `<page>/Floor/<f>/Door/<i>` |
  | `Floor[f].StoneTablet[i]` | a tablet that changes the water's level: `InstanceID`, `Trans`, `WaterLevelChange` | `<page>/Floor/<f>/StoneTablet/<i>` |
  | `Room[r]` | a dungeon's room `r` (a placement's `params.DefaultDungeonRoomIndex`): `Floor` (the floors it is on, `MinFloor` the first), `CenterTrans`, `ZoomScale`, `IsInvisibleMiniMap` | `<page>/Room/<r>/ZoomScale` |
  | `Room[r].Entrance[i]` | a way into the room (a `DungeonRoomArea` placement): `InstanceID`, `Trans` | `<page>/Room/<r>/Entrance/<i>` |
  | `Room[r].AreaAnchor[i]` | an area of the room: `AreaID`, `Trans`, `ZoomScale` | `<page>/Room/<r>/AreaAnchor/<i>` |
  | `MapMode`, `MinFloor`, `FloorNum`, `BossRoomId` | the page's own numbers | `<page>/MinFloor` |

  `InstanceID` is the placement's id, 16 lower-case hex digits as [`placements`](#reading-the-games-data) gives it, and
  so are the hashes; `Trans` is `[x, y, z]` in the placements' units (on a map picture as `mapFrame` says). A key the
  page lacks is left out, so read a list as `page.TBox ?? []`; an item that is not an entry is `null`, so an index is
  always the file's. Beside the file's keys: `page`; `file`, the maps file it was read from (a patch's `target`); a
  floor's `name` as the map screen shows it (`B1`, `1F`); `menu` and `capture`, the map screen's place
  (`{ location, picture }`) and the top-down capture its picture was made by (`{ x, z, height, dungeon }`: its middle
  and how much it shows, `height`: along Z an area's, across X a dungeon's, the files `mapFrame` reads); and `dungeon`,
  `{ param, name, field }`: the dungeon its map
  belongs to, `name` the one whose `DungeonInfo.<name>` flags hold its map, compass and boss key (`flags.get(
  "DungeonInfo.InsideTheDekuTree.IsGetCompass")`), `null` when it names none (an area's: `field` is true) or one
  of another name: only the DungeonParam's own name (`param`) and that name without `_Child` or `_Adult` are tried, so
  a mod's DungeonParam whose target is a dungeon of another name reads `null` too. Each is `null` when the game has
  none, `menu` and `capture` each on its own (a place with no capture still has its `menu`). A Master Quest page that
  no place of the map screen names has its normal quest's map's `menu` and `capture`: the same rooms, drawn by the
  same pictures. The page's **scale** is its capture's: its picture shows `capture.height` metres of the world, from
  top to bottom for an area and from left to right for a dungeon, so a picture drawn `h` pixels high draws
  `h / capture.height` pixels a metre (a dungeon's, `w` pixels wide, `w / capture.height`; on a map screen that is
  open, `toScreen` places a point for you). `null` when no maps file has such a page; a page past 256 KiB as JSON, or
  one that takes more than 4 Mi steps to read (a byte of the file's key table, an entry or an item looked at, a byte
  of a key compared: a mod's page whose lists point at one big entry many times, or a file whose keys pass 4 MiB, for
  any page), is `LimitError`,
  a file that cannot be read or is broken (a list, an entry or a key the page names outside the file, a key
  without its end) `HostError`. Each call reads the file again (some 120 KiB, on Longshot's reader thread): read the
  pages you need once and keep them.

  ```ts
  const deku = await read.mapParam("InsideTheDekuTree");
  for (const [f, floor] of (deku?.Floor ?? []).entries())
    for (const chest of floor?.TBox ?? []) log.info(`${floor?.name}: chest ${chest?.InstanceID} at ${chest?.Trans}`);
  // a patch of it: target deku.file, path "InsideTheDekuTree/Floor/<f>/TBox/-" (or read.mapParamSync in the content module)
  ```

  A typed patch takes a 64-bit value (an `InstanceID`) as a JSON number, which a script holds exactly only up to 2^53;
  a path to an entry the game already has needs no id.
- **`mapPages()`**: every page `mapParam` takes, `{ page, file, menu, capture }[]`: the normal quest's maps file's
  pages in its order, then those only Master Quest's has, each with the file `mapParam` reads it from and its `menu`
  and `capture` as `mapParam` gives them (so each page's scale without reading the page). A key of a file that is no
  page, or no name `mapParam` takes, is not listed; empty when the game serves no maps file. Past 256 KiB as JSON it
  is `LimitError`, a file that cannot be read or is broken `HostError`.

  ```ts
  for (const { page, capture } of await read.mapPages())
    if (capture) log.info(`${page}: ${capture.height} m ${capture.dungeon ? "left to right" : "top to bottom"}`);
  ```
- **The language**: the game's own (the Insert menu's Game language) unless you give one: an archive's
  code (`USen`, `EUen`, `EUfr`, `USfr`, `JPja`...) or a language (`en`, `en-GB`, `fr`, `fr-CA`, `es-419`, `pt-BR`,
  `zh-Hans`...). One the game has no archive of is `ArgumentError`.
- **Each answers with a Promise**, at a later frame. The first read of a table, or of a language's texts, in a session
  reads that file (some 2 MB) on a thread of Longshot's, never in your callback's time; it is then kept for the session,
  so later reads answer at the next frame. Ask in your start or in `update`, keep what you need.
- **In a worker too** ([workers](workers.md)): a mod that builds its data from many reads (every map's placements, its
  map pages) does it in a worker, which awaits the reads and posts the result to the mod.

### A cache of what you read

`read.version()` is a token of what `read` answers from: the game's build, the files the mods' layers serve (each
enabled mod's files, its `romfs`, `romfslite` and asset patches, the content the mods made, and their order),
Longshot's own version, and the game's language. It is 16 hex digits, made once a session (again after a dev mode's
reload of the mods' files), and asking costs nothing. While it is the same, every read answers the same; a game update,
another mod switched on or changed, or another language changes it. When it changes within a session (a dev mode's
reload), what `read` kept is read again, so its answers follow the token. A mod that builds data from many reads keeps the
data under it, and builds it again when the token changes:

```ts
import { read } from "longshot/content";
import { global } from "longshot/storage";

const version = read.version();
const kept = global.get("checks") as { version: string; checks: Check[] } | null;
const checks = kept?.version === version ? kept.checks : await buildChecks();   // many reads, or a worker's
if (kept?.version !== version)
  global.set("checks", { version, checks });
```

`global` keeps it with the mod across the player's saves ([storage](storage.md)); a cache of one save's data goes in
`save` under the same token.

In the fake game, `game.contentData({ tables: { ActorInfo: [{ __RowId: "Enemy_Octorok", ... }] }, texts: { USen: {
"ActorMsg/Enemy.msbt": { Enemy_Octorok_Name: "Octorok" } } }, language: "en-US", components: { Enemy_Octorok: {
LifeRef: { LifeParameters: { MaxLife: 4 } } } }, placements: { KokiriForest_Child: [{ id: "00a1b2c3d4e5f607", actor:
"Obj_TreasureBox", file: "Banc/KokiriForest/KokiriForest_Child_Dynamic.bcett.byml.zs", params: { Drop__DropActor:
"Item_Bomb" } }] }, maps: { GohmaStage: "DreamWorld" } })` gives the game's data (`maps`: the `Banc/` folder of a map
`read.mapName` asks for, else its placements' folder; a text is written as `text()` takes one, its tags as
`{tag:...}`). `mapFrames: { Meadow_Child: { location: "Meadow", picture: "Meadow_Child_00", left: -100, right: 100,
top: -50, bottom: 50, floors: [] } }` is what `read.mapFrame` answers (a floor's `y`, `places` and `rooms` left out:
`null`, none, none), and its `picture` (and its floors' `back` and `main`) one `<Image map>` shows (made up: one grey, 72 pixels high and as wide as the frame's edges make it); `mapIcons: ["MapIconChest_00"]` the map icons `<Icon
mapIcon>` shows (made up: one grey, 16 x 16). A picture or an icon not given fails, as one the game has not.
`mapParams: { InsideTheDekuTree: { MinFloor: -1, Floor: [{ name: "B1", TransY: 0, TBox: [{ InstanceID:
"00000000000000a1", Trans: [1, 2, 3] }] }] } }` is what `read.mapParam` answers for a page, as written,
with `page` and `file` filled in as the game's (a Master Quest page, `<map>_MQ`, Master Quest's file) and `menu`,
`capture` and `dungeon` `null` unless given; `read.mapPages` lists them, the normal quest's then Master Quest's, each
by name. `placements` are handed over in parts as the game's are, so a whole map is given whole, however large (one
placement past 256 KiB as JSON is `LimitError`, as in the game). `items: {
Item_Arrow_10: { alias: "Item_Arrow", bundle: ["Item_Arrow"], icon: "Item_Arrow" } }` is what the packs say of the
items `read.item` asks for (an actor not given has no pack: `null`), its `name` read from `texts` as the game reads
it. Your content module's texts (`patch`'s too), rows, component changes and changed placements are applied
over it by the game's own code, as its layers apply them: a `change()` to a placement whose `file` is the change's
`file` and whose `id` is its placement; a new actor's `read.component` its copied actor's pack, changed, the packs made
in the game's order. What the game refuses is refused here too: an op on a text, a fraction set into a whole number,
a row it cannot copy, and a pack any of whose lines fails (a new actor then has no component, a changed game actor its
own). The game's values have types JSON has not: a whole number is read as an int (past 2^31 an int64), a fraction as
a 32-bit float, as the game reads a patch's value, so `$mul` clamps to an int's range. Not yet: new placements
(`place`), a component added from a file of the pack (`add: [{ ref, file }]`: the test's packs have no such file, so
such a pack is refused), a path through another file a component names, trees and models.

### In the content module: ordered reads

Your content module reads the game's data at the call with **`read.placementsSync(map, { param, actor })`**,
**`read.rowSync(table, key)`**, **`read.mapParamSync(page)`** and **`read.mapPagesSync()`**. They take the same
arguments, give the same values and have the same limits as `placements`, `row`, `mapParam` and `mapPages` (but
`placementsSync` gives one answer: see below), and
need `content.read` too. A change made from the
player's own game, at the first start, with nothing kept from an earlier session:

```ts
// src/content.ts   permissions: content.read, content.add
import { change, read } from "longshot/content";

// every chest of the forest that gives bombs gives arrows instead
for (const p of read.placementsSync("KokiriForest_Child", { param: "Drop__DropActor" }) ?? []) {
  const params = p.params as Record<string, unknown>;
  if (params.Drop__DropActor === "Item_Bomb") {
    change({ file: p.file, placement: p.id, params: { Drop__DropActor: "Item_Arrow" } });
  }
}
```

- **What a read sees: the mods above yours.** The game's files with the changes of the mods above yours in the Mods
  tab's list: their whole copies of a file (`romfs/`, `romfslite/`, and what their content modules made), their asset
  patches and their typed patches (`patches/`, and those their content modules declared), applied as the game applies
  them. Never your own changes, nor those of a mod below yours. So what you declare from a read never feeds back into
  what you read, and a mod below yours still changes what you changed, by the [usual rule](files.md). To read another
  mod's changes, put yours below it in the list. An emulator mod's `romfs_ext/` (IPS patches and stubs) is not in what
  a read sees.
- **Kept with the plan.** The files your module read are kept with its plan, each by what it was read from: the game
  file's size, each copy's path, size and time of writing, each patch's text; a file looked for and not there by its
  folder's listing. At the next start the plan is used, and your module not run, only while every one of them would
  read the same, and while `content.read` is granted as it was (an optional one granted or taken back runs it again).
  A mod above yours that changed a file you read, or put in a file you looked for, runs your module again; a change of
  a file you did not read, or of a mod below yours, does not. A game update runs it again: the plan keeps the game's
  build too. The log says which file:

  ```text
  mods: me/arrows: content: Banc/KokiriForest/KokiriForest_Child_Dynamic.bcett.byml.zs, which its module read, reads otherwise now: its module runs again
  ```

  A module that reads more than 8192 files keeps no plan: it runs at every start, and counts as having read every
  file (a hot reload or a switch above it treats it so).
- **Hot reload.** A change in a folder mod's files while the game runs ([hot reload](dev.md#files-content-and-patches))
  runs your module again when yours is below that mod and read a file the change touched. When that reload keeps any
  file's old bytes until the next start (it needs a larger entry in the resource size table), nothing of that reload
  is used, neither the files it changed nor what the content modules staged: yours keeps its declarations and outputs
  from before, as every other module does, and reads what it read, and the Mods tab offers **Restart now**. Your module is staged again at the next reload, and its new content is used once
  a reload keeps no file back. A mod above yours switched on or off while the game runs that changes a file you read
  waits for the next start; your module is not run again for a switch.
- **One answer.** `placementsSync` gives a map's placements as one value, at most 8 MiB as JSON together: past it the
  read is `LimitError` (read fewer, with `param` or `actor`). Your entry's `placements` hands them over in parts as
  they are read, with no such limit on the whole (your mod's heap still bounds it).
- **The cost.** Only when your module runs: a table is read and decompressed once for the run (some 2 MB), other
  files (a map's two, the maps file some 120 KiB) each time they are read, the last few kept, before the game starts,
  and counted in your module's time (1 s of CPU). A start that keeps the plan reads no game file, only the sizes of the
  files read, the listings of the folders looked through and the patch files of the mods above yours.
- **Only these four.** Texts, actors' names, components, map names and map frames have no sync form yet: read them
  from your entry.
- In your entry the sync forms are `ContextError`: there `placements`, `row`, `mapParam` and `mapPages` answer with a
  Promise,
  with every mod's changes, your own too.

In the fake game the sync forms answer from `game.contentData`, as the entry's reads do: it has no mods above yours.

## Conflicts

What you declare becomes [typed patches](files.md) of your mod, applied in the list's order with everyone else's: two mods
adding a row of the same key, setting one field of one row or one text's label differently are a conflict, named in the
log and on both mods' Mods tab lines, the lower mod's used. Two mods changing one place of one game actor
([`changeActor`](#changing-the-games-actors)) are too. Your own names never meet another mod's.

## Testing in the fake game

`Longshot.exe mod test` runs your content module before your entry, as the game does, and gives the test what it made:

```js
export default {
  "the rupee is worth seven": async (game, assert) => {
    await game.start();
    assert.equal(game.content.names.Rupee7, "Obj_M37444242_Rupee7");
    assert.deepEqual(game.content.outputs["patches/rows-PouchActorInfo.json"].rows[0].set, { BundleActorNum: 7 });
  },
};
```

Its `settings.get` reads your settings: one the test sets before the start is the player's stored value; at a game's
start a save's setting and a run's (`store = "run"`) have their defaults, as no save is open yet. `game.fresh()` keeps
what it made, as the game keeps it, unless a setting marked `restart` changed: then the next game's start runs it again
with the new values (a setting it reads that is not marked restart does not run it again; nor does `turnOff()` and
`turnOn()`, the same game). It runs again too when the test's Longshot changed: `game.setVersion`, or the features taken
away with `game.removeFeature` (`game.fresh()` puts both back). A module that threw, or a start without a permission it
requires, keeps nothing: the next game's start runs it again. So a test can play the whole round, a restart
setting changed (by the player, or by your entry's `settings.set`) and the content module declaring the change at the
next start:

```js
// src/content.js: item({ id: `Prize${settings.get("prize")}`, from: "Obj_Rupee_Blue" }), "prize" marked restart
export default {
  "a new prize at the next start": async (game, assert) => {
    game.setSetting("prize", 2);       // stored before the start: the content module reads it
    await game.start();
    assert.ok(game.content.names.Prize2);
    game.setSetting("prize", 3);
    game.fresh();                      // the game starts again at the next frame
    await game.frames(1);              // its content module ran again: the setting changed
    assert.ok(game.content.names.Prize3);
  },
};
```

`game.content` has `names` (your items' and actors' ids and their game names), `results` (each declaration's), `plan` (the declarations),
`outputs` (the files the game would make: `patches/*.json`, `packs/<name>.txt` and the component changes, your model files
as `{ from }`, a sound's stream as `{ from: "bwav:<loop>:<file>" }`, what the game makes the BWAV of), `problems` (what
would not apply against the fake RomFS: with `romfs.streams`, a list of stream names, a sound of a stream not in it) and
`error` (the content module's throw, or
`null`). `new FakeGame({ romfs: { actors: [...], maps: [...], mals: [...] } })` gives the fake game a RomFS of names to check
against: an actor you copy that it has no pack of, a map file it lacks, is in `problems`. `romfs.models` (`{ "Enemy_Octorok":
["Enemy_Octorok", "Enemy_Octorok"] }`: a name `modelOf` takes, and its project and file) is the game's models: a name
not there is the stage's error (`error`); without it every name is the model `<name>.<name>`. Your `bool`, `int`, `uint` and
`enum` flags are in the fake game's flags from the start (`game.flag(name)`), as they are in the game's.

## The first preparation, and the ones after it

What a content module declares is made into the game's files on the player's PC, once: the images of a mod with many models
take most of it (a model's textures and an item's icon are encoded on several threads, and the log says how far it is). The
images of an actor's [skin](assets.md#skins) and the [models from glTF](assets.md#models-from-gltf) are made after these, one
at a time, each with a line in the log. A file made by a recipe (a texture,
a sound, a copy of the game's) is kept by its recipe, its place in the mod's folder and the file's size and last write, so
a **new version** of a mod that is a folder (a mod being developed, or one in the profile's mods folder) makes only what
changed in it. A mod installed as a package or from the store has a new folder for each version, and makes its files again.
The outputs of earlier versions are removed as newer ones come: the newest four that no mod that is on uses are kept,
and none that another run of the game on the same PC uses, or that was made or served in the last two days.

In a game started with `HOS_SANDBOX=1`, and on a disk with no hard links, nothing is kept by its recipe: a new version of
your mod makes all its files again.

A mod declares at most **4,096** things, one declaration is at most 64 KB as JSON, and all of them together at most 12 MiB
(the saved plan is read back within 16 MiB: a mod past it would run its module again at every start).

Many placements, changes or paths of one map file, or texts of one message file, are written as several patches. The actors and
items of a mod share one patch for each of the game's tables, which holds at most 10,000 ops and stays under 1 MiB: past
that the content is refused, with an error that says how large the patch would be.

## Your map's ground, checked as it is made

Of a [map of yours](#maps) made of a model, the stage says in the log's `content:` lines, at each start, what its ground has
wrong: an entrance with no ground under it, or well above it; an exit, a character or a door that cannot be walked
to from the entrances; and where Link can walk off the ground with nothing below (not at an exit of yours). It walks the
model in cells of half a metre (larger for a map more than 1,024 m across: up to 1 m, at 2,048), up ledges of at most 2.2 m, down any fall that ends on ground, through
water, down a slope too steep to stand on (over 60 degrees) and up one no higher than a ledge: an estimate of what Link can do, so read its lines as places to look at. A floor is a triangle facing up, as the
collision is solid from the side a triangle faces: one your model has facing down (flipped faces) is no floor, and "no
ground under" or "cannot be walked to" over a floor that is there can mean its faces are the wrong way round. A map more than 2,048 m across, or with too much
ground to walk, is not checked (the log says so). It says too an exit with an entrance inside its box (Link arrives in it, and it takes him only once he has
stepped out and in again), and more entrances that are always there, near each other in one map, than the game holds. What is in no map at all is said as well, for any mod: a placement whose `map` is misspelt, or is your
map's id where a script gives its name, which the line then tells. None of them stops your content. For a map of the game's, and for what a moving thing blocks, the
[walk-check](examples/walk-check) example walks the ground around Link by the game's own collision as you play, with the same
slopes and ledges, and draws where he can go.

## What is not yet

Not made by this Longshot yet (its game side is the Rust rewrite's; the C before it made them):

- Two mods' `changeActor` of one actor are made one over the other, but the log does not name the places both change.
- An actor that copies another mod's new actor made after it (lower in the list): it is not added, as the copied one
  has no pack yet when it is made.

Not in the game at all yet:

- A new slot in the pause menu (its layout's panes are the game's): an item goes into a slot the game has
  ([`slot: { with }`](#a-slot-and-an-icon-in-the-pause-menu)).
- New kinds of behaviour tree nodes: a [tree](behaviour.md#trees) is made of the game's own nodes (its [new
  nodes](behaviour.md#new-nodes) too: each a class of the game's code). A tree reaches your script through your flags
  ([calls and queries](behaviour.md#calling-your-script-from-a-tree)), with one answer for every actor: an answer for
  each actor is not yet ([why](../dev/reference/behaviour-trees.md#calling-a-mods-code-from-a-tree)).
- A map's baked light made from your models: `map()` takes the light of a map of the game's.
- More than one path a schedule ([Paths and patrols](#not-yet-for-paths)).
- Control tags the game has no tag for (`{pause}`, `{name}`), and colours other than the key-word highlight: the numbered
  form (`{tag:...}`) writes any tag the game's own texts use.
- Saved flags of your own of the kinds other than `bool64` (`save.flags`). Your other flags are the session's; the flags
  of your [items](#items) are saved.
