# Campaigns: a story of its own

> **Preview, API 0.x.** The manifest field and the switch into a pack are tested without the game (the vectors, the
> fake game), and the switch and its restart were seen in the game.

A **campaign** is a [mod pack](mod-packs.md) whose root mod has `[campaign]` in its `mod.toml`. The pack is what keeps
the campaign apart: its own list of mods, its own saves, settings and approvals, as any pack. `[campaign]` adds the
story: the player picks it as a mod pack, the game's own story or one of the campaign packs installed. Most campaigns
tell another story than the game's (their own enemies, items, placements, map connections and flags), but nothing
requires one to: everything a campaign changes is done by its pack's mods with the API's usual tools
([content](content.md), [actors](actors.md), [behaviour](behaviour.md), [rules](rules.md), [storage](storage.md)).

**At its barest, a campaign is a pack with a root mod that says `[campaign]`**, and no code. Picking it (as a mod pack
is picked) plays the game in the pack: its mods, its saves.

```toml
id = "mooki/new-playthrough"
name = "A new playthrough"
version = "0.1.0"

[campaign]                     # title and description: the pack's name and summary when left out
title = "A new playthrough"
```

```sh
Longshot.exe modpack new --name "A new playthrough"      # the pack: profile/modpacks/local.a-new-playthrough
Longshot.exe mod --modpack local.a-new-playthrough add ~/mods/new-playthrough
```

A campaign that changes the game brings its mods: the pack's other mods, and its own inline submods
([below](#submods)):

```toml
id = "mooki/heros-journey"
name = "Hero's Journey"
version = "0.1.0"
api = "0.1"
runtime = "js"
content = "src/content.ts"
entry = "src/main.ts"
permissions = ["content.add", "storage"]
multiplayer = "all"
dependencies = ["mooki/journey-enemies"]  # a mod of its pack, or an inline submod of its own

[campaign]
title = "Hero's Journey"
description = "Another story of Hyrule, with its own enemies and its own roads."
```

## What the player sees

- **Where it is picked.** A campaign is a mod pack, picked as one: the launcher's mod pack choice plays it, and so does
  a mod with `mods.host` that calls `modsHost.switchPack(folder)`. `modsHost.packs()` lists the installed packs, each
  with its `campaign` (its title and description) or null: what a story chooser offers. A chooser at the title screen
  is for a later version.
- **A choice starts the game again in that pack.** A pack's mods and saves are fixed as the game starts, so another
  story is another start: Longshot Builder starts the game again in the chosen pack (or in the player's own profile for
  `""`, the original story), building first when its mods' code needs it, as the launcher's mod pack choice does.
  Switching to the pack already played restarts nothing. A pack the builder can't start (removed since, or not fitting
  this version) is said in the log, and the game starts again as it was.
- **Each story has its own saves**: the original the player's own, a campaign its pack's
  ([mod packs](mod-packs.md)), so the stories never mix.
- **No campaign pack installed, nothing changes.** The packs a player has are played as before.

## One campaign a run

A campaign's mods are its pack's: the pack is the unit the player picks, and nothing of another story loads beside it.
In one list (a pack's, or the player's own) **one campaign is played**: the first one on in the list. A second campaign
on is off with the reason `campaign` ("another campaign is first in the list, and a run plays one campaign"), whatever
it needs itself, and so is a mod that needs it. Neither is a failure (the Mods tab's notice as play begins does not
count them, and the pack builds and plays without them). A campaign that asks to load last (`order`) comes after the
others here too. When the first cannot load (a dependency of its missing, off or at a version it does not take, its code
not accepted yet), its row says why and no campaign is played: no other takes its place, since the builder built the
game for the first one. Switch it off to play the next. This is the game's resolver's rule ([how the resolver
decides](manifest.md#how-the-resolver-decides)) and the builder's.

## The game it is for

A campaign and each of its inline mods say which game they are for as any mod does
([the games a mod is for](manifest.md#the-games-a-mod-is-for)): one that says none is for the default game, so give an
inline mod the campaign's own `ids`. In a profile of another game the campaign is off with the reason `game`, with its
inline mods: nothing of them loads, asks the player or is built into the game, and the run plays the player's own story
and saves. It keeps its place in the list, as any campaign that cannot load. A campaign that needs an inline mod for
another game is off too; `mod check` warns of such a mod. A campaign's pack is for the games that all its mods and its
campaign's inline mods are for, and does not fit a profile of another. The packs it reuses are the profile's, so of the
same game.

## A campaign's mods: its pack's, a reused pack's, its own

A campaign gets its mods three ways, which combine:

- **Its pack's mods.** The pack's other mods are the campaign's systems, shared: any mod of the run may depend on them.
- **A reused pack** (`[campaign] uses`): an installed pack whose mods it plays with, read only. See
  [reusing a mod pack](#reusing-a-mod-pack).
- **Its inline mods**: `mods/<name>/` folders in the campaign's own folder ([submods](#submods)), its alone.

**A campaign is all on or all off.** Its mods are one unit: the campaign, every mod it reaches through its dependencies
(required and optional ones that are installed; `!` left out), a reused pack's mods and its inline mods. While it is
played their rows in the Mods tab have no switch (their state a line, "With the story") and don't move, marked with the
campaign (`<title>`, `<title>, from <pack>`, `<title> (one of its own mods)`, and for an inline mod whose id the player
has a copy of elsewhere, left out for it: `<title> (one of its own mods: its copy is used, yours is set aside while the
story plays)`); a switch asked anyway (`setMods`, the tab's `edit`) is refused with "<id> is part of the campaign
<title>: choose the story to turn it on or off"; a row dragged in the Mods tab goes back to its place, the focus on it,
and its help says why first. The whole campaign goes on or off only by choosing the story. A mod of the pack the
campaign does not reach (one the player added) keeps its switch. This holds while a mod pack is played: a campaign in
the player's own profile (which loads as any mod there) keeps every switch, its own and its mods', since no choice of
story turns it off there. Its own switch, and that of a mod it needs, takes effect at the next start: until then the
story plays on whole. A campaign copied into the profile while the game runs also waits for the next start.

**It waits as one too.** While the campaign, one of its inline mods or a mod it needs waits for a permission the player
has not given, nothing of the campaign or of its inline mods is in the game, and that run plays the player's own saves.
Once every one is allowed, the story loads at the next start, in its own save folder. While an inline mod waits, the
question, both mods' rows in the Mods tab and a notice as play begins say which campaign is not loaded, and for which mod.
The player's answers of an inline mod or a reused pack's are kept in the profile's own list
([profiles](../dev/reference/profiles.md#mods)).

**Unsafe permissions and the sandbox.** A game that runs in the [sandbox](../user/advanced.md#the-sandbox) cannot keep a
yes to a permission of the unsafe tier: the launcher and `mod allow` give it, to the mods of the profile's list. An inline
mod is not in that list, so in a sandboxed game a campaign with an inline mod that requires one does not load. Have the
campaign itself, or a mod installed beside it, do what needs the permission.

### Reusing a mod pack

```toml
[campaign]
title = "The Lost Lighthouse"
uses = [{ pack = "mooki.toolbox", version = ">=1.2" }]   # a released pack: its id and a version range
# uses = [{ pack = "local.toolbox" }]                    # a pack of this PC's, by its folder (development)
```

- The builder finds it at each start of the campaign's pack: a released pack by its `modpack.json`'s `origin.id`, the
  newest `origin.version` the range takes; a `local.` one by its folder. One level only: a reused pack's own `uses` is
  not followed. At most 8.
- **One missing, or at no version the range takes: the pack does not fit**, "Needs the mod pack <id> <range>: install
  or update it". The launcher's picker shows it, `play` refuses it, and `modsHost.packs()` says so (`fits`): nothing
  starts with half its mods.
- **Its mods load before the pack's own**, in its list's order and with its list's switches, read only: the game is
  given its `profile.json` and `mods/` alone (`LONGSHOT_PACK_USES`), never its saves, settings or `trust.json`, and
  nothing of it is written. Its own campaign, if it has one, is left out (one campaign a run), with its inline submods.
- **An id the pack has too is the pack's**: the reused copy is left out (the log says so). That is how a campaign fixes
  or updates a reused mod.
- **Approvals are the pack's**: a reused mod's code and permissions are asked and kept in the campaign's pack's
  `trust.json`. Its code mods count in the pack's build.

### Inline mods are the campaign's alone

A mod outside the campaign (a mod of the pack, of a reused pack, a development mod) that needs an inline submod's id is
off as if it were not installed (`dependency-missing`: "an inline submod is its campaign's alone"), and so are the mods
that need it.

### An inline mod as a frozen copy

An inline mod may have the id of a mod of the pack (or of a reused pack), to freeze a library at a version of the
campaign's own (a development one too). **Both copies load**:

- Inside the campaign (its root and its inline mods) the id is the inline copy: their dependencies on it are met by it,
  whatever their range says (the author froze it on purpose). The log says it once: "<campaign> uses its own <mod>
  <version>, the pack has <version>". Every other mod of the run has the pack's copy.
- The inline copy runs under an **instance key**, `<campaign>~<id>`: its own row in the Mods tab, its own trust,
  permissions, settings, storage (`modstore/<campaign>~<id>/`) and save namespaces, apart from the pack's copy's.
- **A yes the player gave their own copy is none to the campaign's**, in both cases here: the game asks for what the
  inline copy needs, unless every file of the two is the same
  ([profiles](../dev/reference/profiles.md#mods)).
- **Where both change one thing, the inline copy's change is used**: it comes after the pack's copy, so its file, its
  patch of one row or place and its answer at a hook are the ones kept (the pack's copy turned on while the inline one
  runs waits for the next start). What Longshot gives to the first mod that asks is the exception, and stays with the
  pack's copy: a [reward](rules.md#rewards) or a price for one place, a claim taken while playing, an
  [actor hook's](actors.md) answer.
- **A copy that can't run twice** (code of its own: hook sites, ExeFS patches or native code; `claims`; a setting kept
  in the game's options; an [`anchor`](#data-in-the-campaigns-folder), whose data would be made twice) stays one row:
  while the campaign is played its copy replaces the pack's for the whole run, and the log says why ("<campaign>'s own
  <mod> <version> replaces the pack's <version> for every mod while <campaign> is played (it can't run twice: <why>)").
  In a mod pack it is on with its story, whatever the pack's list says of that id (off, another version, or nothing):
  that entry is the other copy's, and stays as it is. The campaign's own needs of it and the pack's mods' are checked
  against the campaign's version, as usual: one it doesn't fit goes off with its reason, and `modpack check`, `export`
  and `fits` refuse the pack for it.

The same holds for a folder played with [`mod run`](tools.md): a mod's folder is the copy the other mods get, and a campaign that
holds that mod inline keeps its own. A campaign's folder plays in place of the installed campaign, with the inline mods
that are in the folder.

## The rules of `[campaign]`

| Field | | |
|---|---|---|
| `title` | optional | Its name where a story is chosen (`modsHost.packs()`' `campaign.title`): 1 to 64 bytes, not only spaces; left out, its pack's name |
| `description` | optional | A line or two under it, at most 400 bytes; left out, its pack's summary |
| `uses` | optional | The installed mod packs it reuses, at most 8: `{ pack = "<owner>.<name>", version = "<range>" }`, or `{ pack = "local.<slug>" }` for a pack of this PC's ([reusing a mod pack](#reusing-a-mod-pack)) |
| `titleScreen` | optional | Its own title screen: `logo` (`.png`), `video` (`.webm`) and `music` (`.ogg` or `.wav`), each optional and the path of a file of the campaign's folder ([a title screen of its own](#a-title-screen-of-its-own)) |

A campaign is a player's mod (not one of Longshot's own). `saves` is the mod's own choice: its pack keeps the saves. A
manifest that breaks a rule is refused, naming the field `campaign`.

A Longshot from before campaigns ignores `[campaign]` and `anchor`, as it does every field it doesn't know, and would
load the mod as any other. Put `requires = ["files.campaign"]` in the campaign's `mod.toml`, and in a mod with an
`anchor`: such a Longshot then keeps the mod off and says why.

## A title screen of its own

A campaign shows its own logo, video and music on the title screen, with three lines of its `mod.toml` and no code:

```toml
[campaign]
title = "A new playthrough"

[campaign.titleScreen]
logo = "title/logo.png"      # in place of the game's logo
video = "title/title.webm"   # in place of the title's video
music = "title/title.ogg"    # in place of the title's music (.ogg or .wav)
```

```
new-playthrough/
  mod.toml
  title/logo.png
  title/title.webm
  title/title.ogg
```

- **They show in the runs that play the campaign**, from the first title screen on. The player's own story and the other
  campaigns keep theirs.
- **Each is optional.** One that is left out is the game's own. So is one the game cannot show (not there, a video of
  another kind): the log says why, and `Longshot.exe mod check` says it before you ship.
- **No permission is asked.** The player chose the files with the story, as the campaign's `romfs/` files.
- **What each file must be** is on [the title screen](title-menu.md)'s page: [the logo's](title-menu.md#your-logo) shape
  and size, [the video's](title-menu.md#your-video) format with a command that makes it, and
  [the music's](title-menu.md#music) length.
- The logo, video and music are one mod's at a time, and a campaign that gives any of them here has all three while it is
  played: another mod's `setLogo`, `setVideo` and `setMusic` answer `false`.

To see it, play the campaign (`Longshot.exe mod run`) and let the title screen come up.

**Advanced: from code.** The campaign's own code can change them while the game runs (another logo once the story is
finished, say) with [`game.titleMenu`](title-menu.md#one-mod-at-a-time-the-look), which needs the permission
`ui.titlemenu`. When that code stops, or the player takes the permission back, the files of `[campaign.titleScreen]` show
again. In a [test](testing.md), `game.titleMenu`'s `logo`, `video` and `music` say what shows, for both ways.

## The same tools change the original story

Nothing in the API is for campaigns alone. A mod without `[campaign]`, played in the player's own saves, changes the
game's own story with the same declarations a campaign uses: a door that leads elsewhere (`change` of an exit's
`Next*` parameters), an enemy that behaves otherwise (`changeActor`, a [tree](behaviour.md#trees), a scripted
component), a placement moved or swapped. Only a pack with a `[campaign]` root makes a story of its own.

## Where this is going

The campaign framework is the first part of a larger merge. Its goal is to bring
[Zirem's Longshot-ModAPI](https://git.magicbean.dev/Zirem/Longshot-ModAPI) and a second project into Longshot's Mod API,
on top of the `[campaign]` manifest field and mod packs above.

Here now, for a campaign and for any mod:

- flags kept with the playthrough, declared in `mod.toml` and [shared between a campaign's
  mods](storage.md#shared-save-flags);
- [characters](content.md#characters) with a [talk](content.md#a-talk-of-its-own) and a [day](content.md#a-schedule) of
  their own, [lights](content.md#lights), [items](content.md#items) and [models](assets.md#models-from-gltf);
- [cutscenes](cinematics.md) from files, and [the game's own events](game-events.md#starting-an-event-of-the-game-playevent)
  started by name;
- [its own title screen](title-menu.md): logo, video and music;
- [maps](content.md#maps) of its own, from a Blender file and a JSON, with no code ([your first campaign](first-campaign.md)
  makes one).

Planned next: the other things made from data files alone too (a talk, a character, an item, a shop each a file of the
campaign's folder), so that a campaign needs no code for them; then the editors below.

### What moves from Zirem's work

Zirem's project changes the game directly, outside the Mod API. Its systems move to the campaign format: each becomes
a submod of a campaign (below), and where it needs something the API does not give yet, the API gains it, so any
mod can use it. The systems known so far, in the order they move:

| System | As a submod | What it stands on in the API |
|---|---|---|
| **Enemy editor** | A window in play: an enemy kind's stats (life, damage, its enemy parameters) and, later, its behaviour. Edits are kept and applied at the next start | Typed patches (`patch()`) made from what an earlier session stored; [`changeActor`](content.md) for the behaviour |
| **Encounter editor** | A map's enemy spawns: added, removed or swapped for another enemy, each under its conditions (a campaign flag, Link's age, the time of day, the day) | `place` and `change` for what is kept; `actors.spawn` for a preview; [save flags](storage.md#save-flags) for the conditions |
| **New items** | The campaign's own items, given and placed like the game's | [`item`](content.md) and `place` |

What the editors make is exported as the campaign's own data files (`patches/` and placements), so a released campaign
plays without them. The base to start from is a barebone campaign: its own saves and nothing else.

### Submods

A campaign is a mod of mods: **submods** are the mods it plays with, each a whole mod (its own `mod.toml`, code and
tests). **What the framework does not give, a campaign makes as a submod**: its own look, its editors, its items.

A submod is one of two kinds, and a campaign may have both:

| Kind | Where it is | For |
|---|---|---|
| **Inline** | In the campaign's own folder, under `mods/<name>/`, and shipped in its package | What belongs to this campaign alone: its look, its story's scripts, its tables |
| **Installed** | A mod of the player's mods folder (or the builder's mod store), found by its id | What several campaigns share, or a mod that is also played on its own: an editor, a library, an item pack |

The rules keep a campaign's mods from bleeding into other play, while still letting mods be shared:

- **A campaign names each of its submods in `dependencies`.** Each is looked for first **inline**, in the campaign's
  own `mods/`: when it is there, that copy is the one used, even if a mod of the same id is installed. A dependency that
  is not inline must be a mod of its **pack** (in the pack's list). One found in neither keeps the campaign off
  (`missing`), as any dependency does.
- **Inline submods are the campaign's alone** ([inline mods are the campaign's alone](#inline-mods-are-the-campaigns-alone)).
  A dependency on an inline submod's id from outside the campaign is met only by a mod of the pack with that id, never
  by the copy inside the campaign. An inline submod never loads outside its campaign. Two campaigns may each hold a
  copy of one id: each plays its own.
- **A pack's mod is a mod like any other.** It loads when the pack has it on, and any mod of the pack may depend on
  it. That is how a campaign shares an editor or a library: the same mod added to each campaign's pack.
- While its campaign is not the one played, an inline submod is off, its code too: the build and the game treat its
  ExeFS patches and code modules as those of a mod switched off, whatever the player accepted.
- While a campaign is played, it and its submods load (inline and the pack's), with Longshot's own system mods and the
  pack's other mods.

A campaign template is the starting point
for a new campaign; **keep it updated** as this layout, these manifest fields and the development flow change.

A campaign that brings its own systems and editors, for example, is laid out this way:

```
mod.toml               the campaign (its pack's root mod): [campaign], dependencies = its submods
systems/, data/        its systems' code and their data (one folder an asset)
mods/enemy-editor/     inline for now (planned); installed once a second campaign shares it
mods/encounter-editor/ (planned, as the enemy editor)
```

- `Longshot.exe mod check` and `mod test` take each inline submod's folder alone. A folder below a mod's root with a
  `mod.toml` of its own is not that mod's: its files are not the parent's to check. A campaign packs its inline
  submods (`mods/<name>/`) with it.
- **Built:** the pack's submods and inline submods. The loader finds each
  `mods/<name>/` with a `mod.toml` in a campaign's folder, or in its package (unpacked at the start into the game
  folder's `modcache/packages/`), its id any, its folder not held to `mods/<owner>/<name>/`. Each is a row of its own
  in the Mods tab, marked as the campaign's and on or off with it, with no switch of its own
  ([all on or all off](#a-campaigns-mods-its-packs-a-reused-packs-its-own)), its permissions asked and kept as any
  mod's. It loads only while its campaign is played; otherwise it is not loaded, and says so. `mod pack`,
  the content hash and the store take a campaign's inline submods with it, each as its own files would ship (its
  tests left out). A mod of the pack with the id of an inline submod loads beside it: the inline one is a
  [frozen copy](#an-inline-mod-as-a-frozen-copy).

### A submod's own hooks

A mechanic that needs an event the Mod API does not tell yet (Link talked to someone, picked something up) hooks the
game where it happens, in the one site format of [Unsafe
mods](unsafe.md#your-own-hook-sites-sitestoml-and-longshothooks):

- **The submod that needs it declares it**, in a `sites.toml` beside its own `mod.toml`, with the permission its rows
  need (`hooks.observe` for an event at one of the game's own sites, the lowest tier, which asks the player nothing).
  The site goes with the submod: installed alone as a mod, it still has it.
- **The campaign gathers its submods' tables.** The build finds each inline submod's `sites.toml` (in the campaign's
  folder or its package), each the submod's own code, accepted as any mod's. Across one campaign's submods there is
  **one site per name**: a name two submods give is a clash, an error, and the later submod's table is left out (the
  Mods tab says which other submod has it). Every taken submod's table is given its siblings' sites too, those whose
  permissions it holds, so a sibling hooks them by their names as its own (`hooks.on("talked", ...)`). Two submods at
  one site share one slot: one chain, each listener in turn. A table holds 32 sites, the ones given to it counted: a
  mod's sites that no longer fit are not given (the build's log says whose), the campaign's own submods' first in line.
- **A pack's mods share theirs too**, per pack, each given the others' it holds the permissions of, but sharing is
  optional there ([Mod packs](mod-packs.md#a-packs-mods-share-their-hook-sites)): a name two of the pack's mods give
  costs only the sharing, and a shared site this game version lacks never costs a mod its own. A campaign's inline
  submods see their pack's sites too, and a name both have is a clash, the submod's table left out; a pack's mod never
  sees a campaign submod's. The player's own profile (no pack) keeps each mod's table its own.
- **A game function behind a Mod API service is a row of Longshot's own table** (`games/oot/sites.toml`), read by the
  service, never a submod's `[[function]]`: a campaign's submod calls no game function (`hooks.call`), and its table is
  left out if it names one.
- **Upstreaming a hook** moves its row into Longshot's own table (a named hook) and out of the submod's `sites.toml`. A
  submod with no site of its own left runs on Longshot as a plain mod, unchanged.

### Data in the campaign's folder

A submod can be a **library for campaigns**: what it shows is data the campaign owns, not data shipped in the library.
The library declares a folder inside the campaign with `anchor` in its `mod.toml` (by convention `data`):

```toml
id = "mooki/screen-loader"
anchor = "data"                        # the campaign's own folder, not this mod's
```

`longshot/files` then reads from `<campaign folder>/data`: `files.json("main-screen.json")` reads the campaign's
`data/main-screen.json`. The mod's assets are read there too: `gfx.model`, `audio.load`, a billboard's and a UI node's
image, and the files its content module's declarations name (an item's icon, a map's model). What stays in the mod's own
folder is its code: its modules, its strings (`i18n/`), its shaders and its hook sites (`sites.toml`). So a system
written as a library (items, NPCs, maps) reads every file of the campaign it is played with. The loader resolves the
anchor to the campaign that depends on the mod (named in its dependencies directly or through another submod) at the
start; a mod that is played with no campaign has no anchored files, and its reads fail (`ContextError`).
`files.campaign()` names that campaign by the same rule ([Which campaign](data-files.md#which-campaign)). JSON modules
still come from the mod's own folder: an import is compiled into the mod, not read at run time.

The library's **content module** reads the same folder (`files.textSync("items/lantern.json")` is the campaign's
`data/items/lantern.json`), so a library can make a campaign's items, actors and placements from the campaign's data.
Its kept plan follows that data too: change a file of the campaign's anchored folder and the module runs again at the
next start.

A mod with an anchor therefore works both ways: installed globally as a dependency of another mod, or bundled as an
inline submod; the campaign it is played with supplies its data either way. **Two campaigns can share one library mod**:
the loader resolves the anchor to the campaign being played, so each shows its own `data/main-screen.json`.
`Longshot.exe mod check` cannot check literal paths of anchored reads against the library's folder, so it leaves them to
the game and to the mod's tests. In `mod test`, the fake game's campaign is the tested mod when it is one, else a
campaign added beside it (`game.addMod`): an anchored mod reads that campaign's folder whether it is the tested mod or
one added beside it, and an added mod's content module runs at the start as the game runs every mod's (its report is
`content` on what `addMod` returns), so a campaign's tests play its submods' items and placements.

A library that **mounts UI** should wait until the game is actually up before it reads the anchored data: hold off while
`state().loading` is true or `state().mode` is `"loading"`, and start at the title or in play (watch with
`update.on`). A read made during startup would otherwise fault before the campaign's files are in place, and the game
would show a mod error over the startup screen. Mounting after the game is up keeps the campaign's screen out of the
startup path entirely.

### Developing from the campaign folder

You can work on a campaign and its submods without installing anything into your mods folder. Keep the layout above and
work from the campaign's root:

```sh
Longshot.exe mod check .                       # the campaign's manifest and its own files
Longshot.exe mod check --types mods/<name>     # each inline submod, checked on its own
Longshot.exe mod test mods/<name>              # its tests, on the fake game
```

A submod with an `anchor` reads its files from the campaign's folder. Its tests bring that folder in beside the mod
with `game.addMod("../..")` (from `<campaign>/mods/<name>/`), so `files.json("main-screen.json")` finds the campaign's
`data/main-screen.json`. The check cannot see that folder and leaves literal anchored reads alone.

To **play** the same way, link the campaign and its submods as development mods (`LONGSHOT_DEV_MODS`, colon-separated
on Linux, `;` on Windows) and start the game with mod run on the one you are changing:

```sh
LONGSHOT_DEV_MODS="$PWD:$PWD/mods/<name>" Longshot.exe mod run "$PWD/mods/<name>"
```

`mod run` reloads that submod as you save it; a change to a `mod.toml` waits for the next start. The game asks you to
turn each development mod on and to accept its code — only you can answer those questions. Its permissions are the
run's: each development mod is granted what its manifest lists, so its content module runs at every start (the
unsafe tier only as you grant it in the game). Add every submod you are
working on to `LONGSHOT_DEV_MODS`; a folder below the campaign's `mods/` is a mod of its own, not part of the campaign's
own files. A development mod loads beside the campaign played even when the campaign does not name it in its
dependencies. This is what lets one screen library be developed against two different campaigns: point the dev mods at
the other campaign's root instead.

### Planned: extending entities, and behaviour in time

A campaign will be able to **extend** an entity: an existing actor, the game's or a copy, gets state and behaviour of
the campaign's without being replaced. The first use is a story told in time:

- **A campaign clock.** A count of days over the game's own hours, with events when a day or an hour starts, and a
  loop that brings the story back to its first day. The campaign decides what survives a loop: each campaign flag is
  kept or reset (`keep`).
- **Characters with a life in time.** An extended actor lists **variants**, each under a condition `when`
  (`{ day, from, to, flag, notFlag }`): another routine on the second day, another behaviour after dark, another
  place once a flag is set. Each variant is made at the start as a copy of the actor (its components, rows, tree and
  scripts). The runtime switches the instance at a condition's boundary, or the actor's scripted component changes what
  it does.
- **Routines by day.** A [schedule](content.md#a-schedule) for each day of the character's.
- **State of its own.** Values each extended actor keeps across the playthrough (met, a mood, a count), saved with the
  campaign's save.

None of this is for campaigns alone: a mod over the original story extends the game's actors with the same tables.
What it needs of the engine is schedules that depend on the day or a flag, and an actor event that names its placement
(the time of day is set from a script now: [`world.setTime`](writes.md#the-clock)).

## Checking a campaign's data

`Longshot.exe mod check <campaign>` checks a campaign as any mod, then runs its **campaign check**; a campaign's
`mod test` runs the same check as its first test ("the campaign check: ..."), so a campaign's CI has it.

- **Its mods**: those the campaign brings, found as the game's loader finds them: its inline submods (`mods/<name>/`)
  and the mods its dependencies name (and theirs), Longshot's system mods from this build, and the mods of its pack
  (its siblings in the pack's `mods/` folder). A required mod that is not found there (a reused pack's, a player's
  installed mod) is a warning, its check not run, and the flags below are not compared; an optional one is not brought.
- **Each mod's check module** (its manifest's `check`, a path to a `.ts` or `.js` module) runs headless over the
  campaign's data, in the content module's context: anchored as the mod is (`longshot/files` reads the campaign's
  `data/` for a mod with `anchor = "data"`), no game, nothing in play. It throws on a fault of the data (the error is
  the mod's, with its message: a file and a field) and calls `longshot/check`:
  - `brought(id)`: whether the campaign brings a mod, so a check that checks its data against another mod's (a scene
    against the NPCs and maps) does it only when that mod is there;
  - `named(ids)`: the campaign flags the mod's data needs kept (each the id of a save flag, `:Name` or `Name`).
- **The save flags**: the flags named, all mods together, against the campaign's `[[saveFlags]]` ids. One named and not
  declared is an error (the game would never keep it); one declared and named by none is a warning. A campaign can
  write the block from the check's result: `--output json` gives `result.campaign`:
  `{ "id", "mods": [{ "id", "ok", "check", "error", "named" }], "flags": { "named", "missing", "extra" } }`
  (`named` is null when a mod failed or was not found).

```toml
# mods/scenes/mod.toml
check = "src/check.ts"
```

```ts
// mods/scenes/src/check.ts: run by the campaign check, never in play
import files from "longshot/files";
import { brought, named } from "longshot/check";

const scenes = JSON.parse(files.textSync("scenes/index.json"));
if (brought("me/my-campaign.npcs")) {
  // check each scene's NPC against data/npcs/ here; throw new Error("scenes/a.json at npc: no such NPC") on a fault
}
named(scenes.flags);
```

## Testing

`game.modsTab.put({ mods, packs })` gives the fake game a list (each mod's `page.campaign` its `{ title, description }`)
and the builder's packs (`{ active, packs: [{ folder, name, summary, fits, campaign }] }`); `game.modsTab.edits()` is
what a story choice asks (`switchPack "<folder>"`, `""` the original story). The resolver's
cases are `game/crates/api/vectors/resolve.json`'s "campaign:" ones.
