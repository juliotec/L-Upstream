# The tools: Longshot.exe mod

Every mod tool is the builder's: the program the launcher runs to build your game (`Longshot.exe` on Windows, the
builder's binary of the same name elsewhere) answers `Longshot.exe mod <command>`. It makes, checks, tests and packs
a mod, and installs mods from sources, on the game's own crates: the same manifest reader, TypeScript compiler (oxc),
script engine and package reader the game uses. Nothing needs Node, npm, Python or a Longshot checkout.
`Longshot.exe mod help` lists every command and its options.

```text
Longshot.exe [--profile DIR] [--output text|json] mod <command> [options]
```

- `--profile DIR` is the launcher profile a command works on (`run`, `install`, `installed`, `add`...); the builder's
  default profile otherwise. The builder's flags go before `mod` or right after it, never after the command. The
  commands that only read (`installed`, `resolve`, `source list`, `search`, `tags`, `emulators`, `permissions`...)
  answer for a profile not set up yet, one whose `profile.json` names no game files: a launcher shows mods and sources
  before the player has chosen the game ([What the game will do](#what-the-game-will-do)).
- The builder's cache, where the mod store and the sources' listings are, is `LONGSHOT_CACHE`'s ([the mod
  store](https://git.magicbean.dev/MagicBeanDev/Longshot/src/branch/main/docs/dev/reference/mod-store.md)).
- `--output json` prints one JSON document and nothing else on stdout, for a launcher or an agent:

  ```json
  {"ok": true, "command": "pack", "result": {}, "notes": ["the lines a person would have read"]}
  {"ok": false, "command": "pack", "error": {"code": "failed", "text": "..."}, "result": null, "notes": []}
  ```

  `result` is the command's own (each is below; `null` when it has none). On a failure what it found is kept in
  `result` (`check`'s problems are the failure's reason).

The exit status is 0, 1 (a failure: a problem found, a test failed), 2 (a usage error) or 77 (a tool it needs is not
installed: `check --types` without tsgo). `run`'s is the game's.

A command that takes a mod's folder takes it as its first argument: the folder with `mod.toml` ([the manifest](manifest.md#modtoml); default: the one you
are in).

| Command | What it does |
|---|---|
| [`init`](#init) | A new mod: its manifest, `src/main.ts`, `tsconfig.json`, the API's types |
| [`types`](#types) | The API's types in `types/` written again |
| [`check`](#check) | The mod as the game would take it; with `--types`, TypeScript's type check too |
| [`format`](#format) | Its sources formatted |
| [`test`](#test) | Its tests, headless, on the game's engine over a fake game; or in the real game |
| [`run`](#run) (`dev`) | The game played with the mod linked in, in dev mode, the control bridge on |
| [`vendor`](#vendor) | The npm packages it imports copied into `vendor/` |
| [`pack`](#pack) | Its `.lsmod` |
| [`anim`](#anim) | A glTF's animations as a file the game plays |
| [`map`](#map), [`blender`](#starting-files-for-blender) | A map built in Blender as the game takes it; a Blender file to start one from |
| [`data`](#data) | Your own game's names, on your PC alone |
| [`re`](#re) | Reverse engineering over your own game's code: its strings, calls, constants and vtables, on your PC alone |
| [`asset`](#asset) | Changed game files as asset patches, edited from your own game's files |
| [`source`, `search`, `tags`, `details`, `install`, `update`, `pin`, `beta`, `enable`, `remove`, `installed`, `show`, `add`, `import`, `emulators`, `gc`](#sources-and-the-store) | Mod sources, the store and the profile's mods |
| [`permissions`](#permissions) | The API's permissions as the game asks for them |
| [`installed`, `resolve`, `build-state`, `settings`](#what-the-game-will-do) | What the game's next start makes of the profile's mods, and a mod's settings |
| [`serve`](#serve) | The mod operations as JSON lines, for a launcher |
| [`where`, `doctor`](#where-and-doctor) | Where everything is, and what is missing |
| [`status`, `log`, `reload`, `restart`, `relaunch`, `eval`, `shot`, `press`, `stick`, `sequence`, `release`, `wait`, `teleport`, `age`, `option`, `saves`, `slots`, `watch`, `mem`, `quit`, `raw`](#the-running-game) | The running game, over its control bridge |
| [`allow`](#allow) | A mod of the profile trusted, in the builder's own window |

## What the tools run on your PC

`check` and `pack` read the mod's files and compile its modules without running any of them. **`test` runs
the mod's code and its test files** on the game's engine, outside the game's sandbox; **`run` plays the game with the mod in it**, under the game's own sandbox and with the permissions you granted.
`check --types` runs tsgo, the mod's own when its `node_modules/.bin` has one. So run `test` and `check --types` only on
mods you trust, as you would `npm test` on a project you cloned. `vendor` copies files and never runs a package's code
or contacts npm; `install` never runs a mod's code either.

## Making a mod

### init

```text
Longshot.exe mod init [folder] [--id OWNER/NAME] [--game ID] [--test]
```

A new mod in the folder (made when it is not there): `mod.toml` (its first line, `#:schema <url>`, naming the
manifest's [schema](#schema) for taplo and Even Better TOML), `src/main.ts` (it logs Link's hearts: change it into yours), `tsconfig.json` for TypeScript 7,
`types/` (as [`types`](#types) writes it), a `.gitignore` and a README. With `--test` it writes a starter test too,
`test/main.test.ts` (two tests of the hearts it logs, which [`test`](#test) runs and passes); without it, no test. The
id is `--id`'s (`owner/name`; `owner.name` is taken too), else `local/<the folder's name>`: the owner `local` is for a
mod never published, and `longshot` and `system` are Longshot's own. A folder that has a `mod.toml` already is refused;
a file of the others that is there already is kept.

The mod is for the game of your profile, or `--game`'s: a game's id, or `*` for a mod of any game. One that is not the
default game's logs a line when it is loaded, which works in every game, and has no starter test. In a profile of a game
Longshot does not support, the new mod is one for any game.

Result: `{"id", "dir", "game", "written": [...], "kept": [...]}`.

The `tsconfig.json` is the one every example uses: `target` and `lib` ES2023, the language the game runs; `module`
ESNext with `moduleResolution` Bundler, so an import names a `.js` file the game finds as its `.ts`; TSX through
`longshot/ui`; `strict`, `isolatedModules`, `verbatimModuleSyntax` and `noEmit`; `include` `src`, `test` and `types`.

### types

```text
Longshot.exe mod types [folder] [--game] [--lib]
```

Writes the API's TypeScript types into the mod's `types/`, for your editor and tsgo (the game never reads them: it
strips types as it compiles):

- `types/longshot.d.ts`: the API's declarations (`longshot`, `longshot/game`, ...), those of the builder that wrote
  them: run `types` again after a Longshot update;
- `types/longshot-testing.d.ts`: the test API (`longshot/testing`: `Tests`, `FakeGame`, `Assert`; [testing](testing.md));
- `types/longshot-env.d.ts`: the mod's own, from `mod.toml`: its required features (the API's types give a field a
  build can lack as `T | null`; a required one is `T`) and its declared settings (`settings.get` and `set` take only
  their ids, each with its value's type). Run `types` again after changing `requires` or `settings`;
- `types/mod.schema.json`: `mod.toml`'s JSON Schema, a copy of what [`schema`](#schema) prints, for an editor with no
  network.
- `types/map.schema.json`: a [map's file](content.md#a-map-by-its-json)'s, for the same: in `maps/`, name it with
  `"$schema": "../types/map.schema.json"`.

A `mod.toml` whose first line names no schema is given the `#:schema` line, and a `mod.toml` that names no
`"$schema"` is given one as its first field, the schema's URL (the rest of the file is kept as it is). A file that already says the same is left alone. None of them ships: `types/` is yours, and the `.gitignore` leaves
them out. Result: `{"api": "<API version>", "files": [{"file", "written"}]}`.

`--game` also writes the types made from **your own copy of the game**, read where the builder has your game's files
(the game it built, as [`data`](#data) reads them), beside mod.toml:

- `longshot-components.d.ts`: a type for each actor component type with its paths (through the files it names:
  `LifeParameters/MaxLife`) and their types, and `ContentComponents` augmented with each component reference, so an
  actor's `components` ([content](content.md#component-types)) is typed;
- `longshot-components.json`: the same as data (`{"written", "refs", "types"}`);
- `longshot-ainb-schema.txt`: the node classes a behaviour tree's [new nodes](behaviour.md#new-nodes) may be, the
  schema the game makes of your game's trees.

They are made of the game's files: **never commit or ship them** (the mod's `.gitignore` lists them, and
[`pack`](#pack) leaves them out); write them again after a game update. With them in the folder, [`test`](#test)'s fake
game checks your content's components and a tree's new nodes against them (`game.content`'s `problems`). With `--game` the result also has `"game":
{"actors", "types", "trees"}`.

`--lib` also writes a library's published declarations, `mod.d.ts` beside mod.toml ([mods
together](mods-together.md)): `declare module "mod:<id>"` with each name of `"exports"` as the entry module exports it
(through `export ... from` and `export *`), each return type `R` as `Promise<Awaited<R>>`, its JSDoc kept, and the
imports of other packages its types need. The types come from oxc's isolated declarations, what a declaration file
can say of a module from its text alone, without TypeScript: write each export's parameter types, and its return type
unless it returns a literal. An export whose types cannot be said, a name the entry does not export or one that is not
a function is listed (`not ok - ...`), nothing is written and the command fails; the result has `"problems"`. Commit
`mod.d.ts`: it ships. [`check`](#check) says when it is stale (not what `--lib` makes now; its first comment lines
aside).

### schema

```text
Longshot.exe mod schema [map]
```

Prints `mod.toml`'s JSON Schema (draft 2020-12): every field with its description, the permissions, the patterns of
ids and versions, and the rules between fields ([the manifest](manifest.md#every-field)). It is made from the game's
own reader of manifests, so it is this Longshot's. A mod's `mod.toml` names the served copy,
`"$schema": "https://longshot.magicbean.dev/schemas/mod.schema.json"`, and [`init`](#init) and [`types`](#types) write a copy into `types/mod.schema.json`.
Longshot's own built-in mods' fields are in it too (`rust`, a setting's `native` and `place`, `ipc`,
`system`), each said to be theirs alone. `mod schema map` prints the one of a [map's file](content.md#a-map-by-its-json)
(`https://longshot.magicbean.dev/schemas/map.schema.json`). Result: `{"url", "schema"}`.

### permissions

```text
Longshot.exe mod permissions
```

Lists the Mod API's permissions as this Longshot's game asks the player for them: each one's name, risk and the words
of its prompt, and whether only Longshot's own built-in mods may hold it. The table is the API schema's, made into the
game at its build, so this command is the stable way to read it: a launcher or a tool asks here, keeps no copy of its
own, and never reads the schema's files (whose folder may move). Result: `{"format": 1, "permissions": [...]}`, in the
schema's order; within a format, keys are only ever added. Each permission: `{"name", "risk", "told", "system",
"off_pc", "raw", "pattern", "held_by"}`: `risk` `low`, `medium`, `high` or `unsafe` (the [tier](permissions.md) the prompt
puts it in), `told` what the player is told at the grant, `system` held by built-in mods alone (a player's mod that
asks for it is refused), `off_pc` a way off the PC (never held with raw data), `raw` raw data that stays on the PC (`romfs.read`,
`memory.read`, `stats.system`: never held with a way off it), `pattern` a name a mod fills in
(`net:<origin>`, asked for as `net:wss://example.org`), `held_by` the permissions whose grant gives it (itself, and for
a hooks tier each tier above it).

### check

```text
Longshot.exe mod check [folder] [--types]
```

The mod as the game would take it, without running it:

- its manifest, by the game's own reader, and the lint rules: permissions declared and used, imports, data reads, the
  package's files, budgets, its `api` against this Longshot's; a warning for each field of `mod.toml`, in any table,
  that the game does not read (`manifest.unknown`: a misspelled name), but for one that starts with `x-`;
- a campaign's own [title screen](campaigns.md#a-title-screen-of-its-own) (`campaign.titleScreen`): each file there, and
  its video one the game plays;
- the games it is for ([`game.ids`](manifest.md)): a warning when it names none, as it then counts as one for the default
  game (`game.ids`); an error when it is not for that game and `requires` has no `games`, or when `requires` names a
  feature that only a game it is not for has (`game.requires`); a warning for a campaign's inline mod that is not for
  every game the campaign is for (`game.ids`);
- every module it ships compiled as the game compiles it (TypeScript by oxc; JavaScript parsed) and linked from its
  entry and its content module as the game links them: each import an API module this version has (the content
  module's only those it may), a `mod:` dependency, or a file of the mod that ships;
- its [maps' files](content.md#a-map-by-its-json) (`maps/*.json`), each as the game takes it and in the game's own words: the file, the
  entry and why. A map older than its `.blend` is a warning (`map.changed`): [`map`](#map) makes it again;
- its images (PNG, as the game decodes them), its glTF models, and its animation files, each made again from the glTF
  beside it so it is the mod's own ([assets](assets.md));
- its own hook sites (`sites.toml`), by the builder's reader of them;
- its [typed patches](files.md#typed-patches-changing-keys-not-whole-files) (`patches/`), each read as the game reads
  it (a file under `node_modules`, which a package leaves out, as a warning); in an
  [event flow patch](files.md#event-flows), a warning for an op that names an id only a later op gives (the ops apply in
  order, so the game leaves it out unless the flow has an event of that name), and one for a character it names without
  a `"create"` (they take part only when they are on the map). What needs the game's own file (its
  keys, a flow's events) the game checks as it applies the patch. A patch the content module makes by a call
  ([`patch`](content.md#typed-patches)) is not checked here, as nothing of the mod runs: [`test`](#test) and the game
  check it at the call;
- its [asset patches](files.md#asset-patches) (`romfs/<path>.lspatch`): that each one's head reads, that the mod makes
  the files of its own a patch names, and that `requires` has the feature [such a
  patch](files.md#a-file-made-from-several) asks for (`modpack check` checks this of the mods a pack bundles too).
  Whether a game file is the one a patch names, [`asset status`](#asset) says;
- that it holds no [`data`](#data) output;
- with `--types`: the API's types written (as `types` writes them) and TypeScript 7's `tsgo --noEmit -p <folder>` run,
  the mod's own (`node_modules/.bin`) else the PATH's. Without tsgo it says so and exits 77.

A folder of a checkout's `game/mods/` is a built-in mod, checked as the game takes its own: its `system/` id
allowed, a Rust one's `mod.toml` by the native reader and its `sites.toml` as the core's. Anywhere else a `system/` id is
refused, as the game refuses a player's mod claiming one.

Errors fail it; warnings and hints do not. Result: `{"id", "version", "problems": [{"file", "line", "col", "severity",
"code", "text"}], "errors", "warnings", "types": "checked" | "not installed" | null}` (`line` and `col` when the
problem has a place).

### format

```text
Longshot.exe mod format [folder] [--check]
```

The mod's JavaScript and TypeScript (`.ts`, `.tsx`, `.mts`, `.cts`, `.js`, `.mjs`, `.cjs`, `.jsx`) formatted with oxc's
formatter, the engine of oxfmt: 120 wide by default, or a `.oxfmtrc.json`'s `printWidth`, `useTabs`, `tabWidth`,
`semi`, `singleQuote`, `jsxSingleQuote`, `trailingComma`, `arrowParens` and `bracketSpacing`. Left out:
`node_modules/`, `dist/`, `vendor/`, dot folders, and the declarations the tools make (`types/`'s, a library's
`mod.d.ts`). A file that does not parse is named, not rewritten. With `--check` nothing is written and the command fails
naming each file that is not formatted. JSON is left as it is.

Result: `{"files", "changed": [...], "failed": [...]}`.

### test

```text
Longshot.exe mod test [folder] [--filter TEXT] [--echo]
```

The mod's tests, headless, in the game's own script engine over the API's own services, with the game under them faked
in Rust: no game, no window, nothing of the game's files. `--filter` runs the tests whose name has the text; `--echo`
prints the mod's log lines as they come. [Testing](testing.md) is the guide.

Result: `{"mod", "tests": [{"name", "file", "ok", "status", "ms", "frames", "error"}], "passed", "failed",
"skipped"}` (`error` null when it passed, why it was skipped when it was).

```text
Longshot.exe mod test [folder] --game [--save NAME] [--window] [--timeout S]
Longshot.exe mod test [folder] --live [--filter TEXT] [--socket ADDR] [--timeout S]
```

The same test files in the real game ([testing](testing.md#in-the-game)):

- `--game` plays the profile in the game's **test mode**: the mod (or every mod of a folder of mods) loads alone, in
  dev mode; its tests run once a save is loaded, then the game quits. Headless and muted unless `--window`. `--save`
  names the save the run says it started from (`HOS_MOD_TESTS_SAVE`, what `game.loadSave` checks); `--timeout` is the
  game's own limit (1800 s; at least 30). The game writes `results.json` and `junit.xml` into a new folder of the
  cache's `mod-tests/`, named in the first line; they are taken only whole and when the game's exit code is the one
  they say.
- `--live` runs them now in the game [`run`](#run) started (dev mode), over the control bridge, beside your play.

Each test's line is printed as above, then `N passed, N failed (in the game)`. Result: the game's `results.json`:
`{"passed", "failed", "skipped", "exit", "mods": [{"mod", "tests": [{"file", "name", "status", "message", "stack",
"frames", "ms"}]}]}`.

### run

```text
Longshot.exe mod run [folder] [--eval] [-- game arguments]
```

The dev loop. The mod is checked as `check` checks it (without `--types`), then the profile is played through the
builder's own play (a build first when it needs one) with the mod's folder **linked in, not copied**: the game reads the
folder where it is, in place of a mod of the same id in the profile, on with no list entry; its sandbox reads it too.
The game starts in **dev mode** (`--mod-dev`: `dev.enabled()`, `log.debug` lines, the control bridge's dev-only
requests; [dev](dev.md)). What follows `--` is passed to the game as it is.

Reloading is the game's own: the loader watches every running folder mod where its folder is, and a folder outside the
profile's `mods/` is walked **every 2 seconds**, so saving a file reloads the mod with nothing more from you. A change
of `mod.toml` waits for the next start, as for any mod. `HOS_MODS_WATCH=0` turns the watch off.

**When the profile has the mod too** (installed from a source, or in its `mods/`), the folder plays in its place for
this run, whether the installed copy is on or off and whatever version the profile pins. The log says
`mods: <id>: the profile's copy (...) is left out of this run: the development mod counts`. The installed copy, its
switch, version, place in the list and permissions stay as they were, and the next ordinary start plays it again.

- **Permissions** are as for an update of the mod: those the player granted the installed copy hold, and the game asks
  for what more the folder requires. The unsafe tier (`memory.write`, `hooks.unsafe`, ...) was granted to the installed
  copy alone, so a folder whose `mod.toml`, scripts or sites differ is asked for it. What you answer lasts the run.
  While the question is open the folder's files are in the game and its script waits: a development mod is not [held
  whole](scripting.md#the-permission-prompt), as an installed one is.
- **Settings and stored data** are kept by the mod's `id`, so the run reads and writes the same ones as the installed
  copy. What a folder with a higher `version` stores, the installed copy cannot read afterwards
  ([`NewerDataError`](storage.md)) until it is updated to that version. To keep the two apart, run in another profile
  (`--profile`) or give the folder another `id`.
- **Its own code** (`sites.toml`, `exefs/`) is never built from a linked folder: the build takes the profile's mods
  alone. A folder with code the game was not built with is held, and the log says so. To run it, take the installed copy out of
  the profile, put the folder in the profile's `mods/`, accept its warning in the Mods tab and restart. An
  [observe-only](unsafe.md) mod runs while its `sites.toml` is the installed copy's.

The game's [control bridge](#the-running-game) is on, at an address of the profile's own (a socket in a private
folder of `$XDG_RUNTIME_DIR` on Linux, a named pipe on Windows; the second line says it), so the commands below find
this game without being told. `--eval` lets [`eval`](#the-running-game) run code in the game (`HOS_CONTROL_EVAL=1`).
`mod dev` is the same command, by its old name.

The command ends when the game does: **its exit status is the game's**. Result: `{"id", "folder", "bridge"}`.

### vendor

```text
Longshot.exe mod vendor [folder] [--condition NAME]...
```

The npm packages the mod imports, copied into `vendor/` with its imports rewritten to them, so the game loads them as
the mod's own files ([packages](packages.md#npm-packages-in-a-mod)). Install them first with the package manager you
like (`npm install left-pad`); `vendor` reads `node_modules/` and never contacts npm or runs a package's code.

- It reads the mod's scripts in `src/`, `test/` and `tests/`, and resolves each import of an npm package in
  `node_modules/` as Node and the bundlers do (package.json's `exports` with the conditions `import`, `module` and
  `default`, and each `--condition` you add; then `module` and `main`). An import used only for its types is left.
- It copies only the files reached, into `vendor/<name>@<version>/`, with each package's licence files and each
  module's TypeScript declarations.
- It rewrites each import into the relative path of the vendored file (`../vendor/left-pad@1.3.0/index.js`).
- It records `vendor/longshot-vendor.json` (it ships): each package's name, version, licence, content hash and files,
  and what each rewritten import was, so the next run updates them and removes a package no longer imported. A folder
  of `vendor/` it did not make is never touched.
- It refuses Node's built-in modules (`node:fs`), native addons, a package exported only for `require`, files the game
  cannot load, and CommonJS that calls `require()`. CommonJS that requires nothing (`module.exports = ...`, UMD) is
  made a module.

Nothing is written unless all of it can be done. Result: `{"packages": [{"name", "version", "license", "sha256",
"files"}], "rewritten": [{"file", "from", "to"}], "removed": ["<name>@<version>"], "record":
"vendor/longshot-vendor.json"}`.

### pack

```text
Longshot.exe mod pack [folder] [--out FILE]
```

The mod's package, `<owner>.<name>_<version>.lsmod` in its folder (or `--out`): its shipped files in a zip. The mod is
checked first, as `check` checks it without `--types`, and a mod with a problem is not packed, nor one with a map older
than its `.blend` ([`map`](#map)); then the package is read
back with the game's own archive reader, so a name or a size the game would refuse fails here. What ships: `mod.toml`,
`src/`, `vendor/`, a library's `mod.d.ts`, the mod's assets, data, README and licences; never tests (`test/`, `tests/`,
`*.test.ts`), `types/`, `node_modules/`, the npm and TypeScript project files or dot files ([packages](packages.md)).

Result: `{"id", "version", "file", "size", "sha256", "files": [...]}`; `sha256` is the mod's [content
hash](publishing.md#the-content-hash), the same for the folder and the package.

### anim

```text
Longshot.exe mod anim <file.gltf|.glb> [--out FILE] [--fps 60] [--loop] [--name NAME]
```

A glTF's named animations written as an animation file the game plays (`.anim.bfres`; [assets](assets.md)): `--out`
defaults to the glTF's name with `.anim.bfres`, `--name` (the name in the file's header) to that file's name, `--fps`
to 60, the frames a second the game plays a clip at. Keep the glTF beside the file under the same name: `check` makes
the file again from it, at 60 or 30, to see it is your own. A file an earlier `mod anim` wrote at its old default, 30,
plays twice as fast: write it again.
Older animations containing rotation channels may play with their bones turned the wrong way. Regenerate them before
packing your mod, since `check` no longer recognizes them as your own. The rotation fix leaves animations without
rotations unchanged.

Result: `{"file", "size", "animations": [{"name", "frames", "bones"}]}`.

### mesh

```text
Longshot.exe mod mesh <file.glb|.gltf> [--out FILE.lsmesh] [--image FILE.png] [--height M | --scale S] [--yaw DEG] [--atlas PX]
```

A glTF you exported made a static mesh (`.lsmesh`) and its base colour image, for `prop` or an actor's `mesh`
([assets](assets.md#static-meshes)). No game file is read. `--out` defaults to the glTF's name with `.lsmesh`,
`--image` to the mesh's name with `_basecolor.png`. The mesh stands on its base, centred, at the glTF's own size in
metres, `--scale`d or `--height` metres tall, turned `--yaw` degrees about Y. Several materials, or a texture that
repeats, make one atlas of `--atlas` pixels a side (2048; at most 4096). It refuses an output that is the glTF, a file
the glTF reads, or the other output. The glTF and its files are at most 256 MiB, its textures at most 4096 pixels a
side and 64 of them, and the whole at most 560 MiB once read (eight textures of the largest size and the geometry).

Result: `{"mesh", "image", "vertices", "triangles", "size": [x, y, z], "tiles", "notes"}`.

### map

```text
Longshot.exe mod map <file.blend> [--out DIR] [--blender FILE]
```

A map built in Blender made a [map's file](content.md#a-map-by-its-json): `maps/cave.blend` gives `maps/cave.json`, which the game
takes with no code, and the folder `maps/cave/` with its ground and its look (`.glb`) and its pictures (PNG). [Build it in
Blender](content.md#build-it-in-blender) says how a scene is made. The files go beside the `.blend`, or in `--out`, a folder of your
mod: keep the `.blend` out of the mod's folder if you do not want it in the package. Nothing is written when something in the scene
is wrong, and each thing wrong is named by its object.

**An export keeps what you wrote.** It changes in the JSON only what an export made, which it knows by the JSON's `made`:

- What you add by hand (an entrance in a map of the game's, a place's `links`, `like`) stays.
- An entry you changed by hand stays as you have it, also when Blender has it otherwise now: the export names it. To take
  Blender's, delete the entry and export again.
- An entry of Blender's that you deleted comes back, and is named. To leave it out, hide or delete its object in Blender.
- An object taken out of the scene takes its entry away, unless you changed it.
- A `maps/cave.json` that is no map's file is yours, and so is a file in `maps/cave/` that is not as the export before wrote it: it
  is named, and nothing is written. One the map has no more is removed only when it is still as it was written. A file of yours
  that is already just what the export would write serves as it is, and stays yours.
- The parts of the look are named by what they are (`look-Stone-2_-1.glb`: a material, and a square of 16 m), so a new part
  leaves the others as they were.

**Export again after you save.** When the `.blend` is in your mod's folder and was saved after the export, [`check`](#check) warns, and
[`pack`](#pack) makes no package: your players would get the map of before. Both say what to run, as in "maps/cave.blend was saved
after maps/cave.json was made: run `mod map maps/cave.blend`".

It runs your own Blender (4.2 or later: on the PATH, where its installer puts it, or `--blender`), without your add-ons, and
without running the scripts and the Python drivers a `.blend` holds: maps are passed between people.
The script it hands to Blender only reads the scene, and is in Longshot's source,
`game/crates/modtool/src/cmd/blender/scene.py`. It is Python because Blender's scripts can be nothing else, and runs in the
Python Blender brings: you install Blender, and nothing more.

It works without a [catalog](#catalog): what is exported of a stand-in is its name, its place and its properties, whatever
it is drawn as. A file into which a model or a picture of a catalog was copied is not exported.

Result: `{"file", "made": {"models", "places", "lights", "entrances", "exits", "plants", "grottoes", "water"}, "notes"}`,
how many of each.

### Starting files for Blender

```text
Longshot.exe mod blender new <kind> <file.blend> [the kind's options] [--blender FILE]
```

**What it is for:** a Blender file that already works, so that you change something instead of starting from nothing. Each
object in it has its custom properties set and a name that says what it is, and a text in the file (*Text Editor > READ ME*)
says what the properties are.

| Kind | What you get | Its options |
|---|---|---|
| `map` | a map to walk in, and its JSON: a ground with a wall round it, steps, a pond, a torch and its light, a place to arrive and a way out to Kokiri Forest | `--like BASE`: [what the map starts from](content.md#a-map-by-its-json) (`outside` when left out, `inside`, or one of the game's maps: `BottomOfTheWell`). With `nothing` the file has a slab to stand on, the place to arrive and the way out, and no more. `--size METRES`: its side, 16 to 200 (24) |

**Set it up.** Blender, 4.2 or later, found as for [`map`](#map), and a mod's folder ([`init`](#init) makes one) with
`"content.add"` in the `permissions` of its `mod.toml`: the command says so when it is missing.

**Use it.** In the mod's folder:

```sh
Longshot.exe mod blender new map maps/cave.blend
Longshot.exe mod check
Longshot.exe mod run
```

The first line writes `maps/cave.blend`, `maps/cave.json` and the folder `maps/cave/`, as an [export](#map) does. In the game,
**Cave** is in the Teleport list of the Cheats tab. Then open the `.blend`, change it, save it, and run
`Longshot.exe mod map maps/cave.blend`. To walk in from a map of the game's, add the exit there to the JSON's `exits`, and a
place to come back to in its `entrances`: [a map by its JSON](content.md#a-map-by-its-json).

**When it doesn't work**

- *"... is there already: nothing was written".* It never writes over a file of yours: give another name, or move that one
  away.
- *"... is in no mod's folder".* There is no `mod.toml` in the folders above the file.
- *Blender is not found.* Say where it is, with `--blender`.

**Open it**, or any `.blend` of yours, with `Longshot.exe mod catalog --open maps/cave.blend`: a map's settings are lists to
pick from, and the game's objects you add are drawn as they are in the game ([`catalog`](#catalog)). The torch stays a cross
with its name: the catalog can't read its model yet.

Nothing of the game is in the file, only names. What is in it is decided in Longshot; the script it hands to Blender
(`game/crates/modtool/src/cmd/blender/start.py`) only builds what it is told, and is Python because Blender's scripts can be
nothing else. **Preview**: no map made from one has been
walked in the game yet.

Result: `{"kind", "file", "json", "made", "notes"}`, `made` as [`map`](#map)'s.

### skeleton

```text
Longshot.exe mod skeleton --model <ModelProjectName>.<FmdbName> [--out FILE.skeleton.gltf]
```

A model's skeleton from **your own copy of the game**, as a glTF to animate against ([assets](assets.md)): a node a
bone, with its name, its children and its rest pose (translation, rotation, scale), and no mesh. The model is the
copied actor's ModelInfo's `<ModelProjectName>.<FmdbName>` (`Model/<that>.bfres.zs` of your game), read where the
builder has your game's files (as [`data`](#data) reads them). `--out` defaults to `<model>.skeleton.gltf` here, and
must end in `.skeleton.gltf`: the file is made of your game's model, so **never commit or ship it**, and
[`pack`](#pack) leaves such files out.

Result: `{"file", "bones"}`.

### catalog

```text
Longshot.exe mod catalog [folder] [--out DIR] [--game DIR] [--actors A,B,...] [--maps M,N,...] [--all-maps] [--renderer FILE]
Longshot.exe mod catalog [folder] [--list] [--kinds K,...] [--find WORDS] [--take KIND:NAME,...] [--yes]
Longshot.exe mod catalog --for FILE.blend|FOLDER [--kinds K,...] [--out DIR] [--game DIR] [--yes]
Longshot.exe mod catalog --open FILE.blend [--blender FILE] [--kinds K,...] [--out DIR] [--game DIR] [--yes]
```

**What it is for:** to build with the game's own objects in Blender, seeing the real ones while your file only keeps
boxes with their names, and to look up what the game has. Nothing of the game gets in what you share.

**What you need:** Longshot with your own game built by it, and Blender for `--open`. There is nothing to set up: the first
run makes the catalog, in the builder's own cache.

**How to use it:** [The game's objects in Blender](catalog-tutorial.md) goes through it step by step. In short (the last
two in a mod's folder, such as one `mod init` made):

| Command | What it does |
|---|---|
| `Longshot.exe mod catalog --open cave.blend` | opens your file in Blender, with the game's models shown in its boxes, and a map's settings |
| `Longshot.exe mod catalog --for cave.blend` | for a file somebody sent you: takes what it uses from your own game, without Blender |
| `Longshot.exe mod catalog --kinds model --find "obj pot"` | lists the game's models with both words in their name |
| `Longshot.exe mod catalog --take "model:Obj_Pot_A.Obj_Pot_A_01"` | takes one of them, with its pictures |

**With none of these options** it takes what the mod's own files name.

The game's models and textures a mod names, from **your own copy of the game**, as a local catalog for Blender: a map's
`actor = "<Actor>"` empties and its `game_texture` materials then show the game's own model and picture while you work
(the mod's own Blender tools do that part). The names are gathered from the mod's own files with no rule per key: every
word with an underscore of its text files (`.ts`, `.js`, `.json`, `.py`, `.toml`, `.md`) and of its `.glb`s' JSON that
is an actor of the game's `ActorInfo` or a texture of its `Tex/` (`vendor/`, `node_modules/`, `dist/` and a catalog's
own folder left out); `--actors` adds names, the only way for an actor without an underscore that no map places.
`--maps` adds whole game maps (as `mod data --lists maps` names them, `KakarikoVillage_Child`): `game/maps/<map>.json`,
each placement of its `_Static` and `_Dynamic` files with its actor, its `hash` (its `Hash`, `"0x"` and 16 hex digits:
what a [placement patch](files.md#rows-placements-texts-flags-and-rails) names it by), its layer, its place, turn
(radians) and size, its links (`links`: `{to, name}`, `to` the linked placement's hash: a character's `AnchorAction<n>`
places) and the rails it follows (`rails`: their hashes), the map's rails (`rails`: `{hash, layer, closed, points}`),
and all their actors' models: an overlay to lay a mod's map out against. Each character the maps place (an `Npc_` actor)
gets `game/characters/<Actor>.json`: its schedule file (`file`, from its pack's `AIScheduleRef`), the actors of the game
whose schedule is that same file (`shares`: a schedule or a talk given to one is theirs too), and its schedules
(`schedules`: the default, then each story state's with its `condition` flag and `reverse`), each with its rows
(`division`, `kind`, `start` `"H:MM"`, null for `Always`, `arrival` its arrival animation; a hash the catalog cannot
name is `"0x"` and 8 hex digits) and the events it starts (`events`: `type` `OnPlayerTalk`, `OnNearPlayer`,
`OnActorGathering`..., `row` the EventSetting row): what a mod changing a character's day ([`schedule`](content.md)) or
talk reads first. `--all-maps` adds every map the game has (child and adult, each variant, the boss stages); the maps a
run before wrote stay in the index, with the actors they place. The game is read where the builder has your game's files (as [`data`](#data) reads
them), or in `--game`'s folder (a built game's: its romfs index there or in its `data/`; this builder's own game is then
not read).

It writes `game/models/<Actor>.glb` (each shape's first LOD in the model's space, a material each, its albedo
`../textures/<Tex>.png`, the normal map's name in the material's extras: the game's hold two channels; earth, sand and
grass are a layer of one picture of the game's, written alone as `MaterialAlb.<layer>.png`, and of a surface that mixes
two, as a path in grass or plaster over bare stone, the first is shown; a colour the game lays over a picture is on it
where that is known, as on tinted plaster),
`game/textures/<Tex>.png` (level 0, decoded by the game's own renderer library `longshot_vk` found in the game folder,
or `--renderer`; without it the models are written untextured) and `index.json` (name to file, what is missing: a map, a
character's schedule, a model, one of its shapes or a texture that does not read is named there with its reason, and
the rest goes on; a map or a schedule stays named until a run that names the map reads it). A name given to `--actors` or `--maps` that the game has not, and a `--renderer` that does not load,
are refused before anything is written. An entry already written from the same build of the game is not made again; a
catalog of another build, or of another game, is made again, its maps too, the files its index lists removed first.
`--out` defaults to the builder's cache (`<cache>/catalog/<mod id>`; for a `.blend` in no mod, its name) and is refused
inside a mod's folder, where an `index.json`, `list.jsonl`, `blender.json` or `.cache.json` is something else's
or can't be read, where one of the catalog's own folders is a link, or inside a git repository (the folder has a
`.gitignore` of its own that passes over all of it, should it be moved into one). A file of yours in one of its folders,
under a name it would write, is never replaced nor removed: a pick names it and goes on with the rest, any other run
stops there. Like [`data`](#data)'s output the catalog is your game's, so **never commit or ship it**: its `index.json` carries
the same notice, and `check` and `pack` refuse a folder holding it, every file under it.

**Everything the game has, by kind.** `--list` writes `list.jsonl` in the catalog's folder: every `map` (the boss rooms
too), every `model` (an actor's or not, such as broken pieces) and `texture`, every `motion`, every `effect`, `material`
and `shader`, and every `sound`, one a line, with the game's file it is from, the actors of a model, a clip or a sound,
how a mod uses it and the files it would be written as. `--kinds` names some of the kinds. Nothing else is written until
you pick it:

- `--find` prints the rows that hold every word.
- `--take model:Fake_Pot*,texture:*_Alb` writes those (`*` stands for any characters), a model with its pictures, in
  `game/map-files/`, `game/model-files/` and `game/textures/`. It says first how many and about how large, and wants
  `--yes` over 2 GB. What is there already is kept, and what can't be read is named with its reason. A run of the mod's
  own names keeps what you picked.

A picture of several layers, or a sky's six faces, is one PNG with them one under the other, at a half or a quarter of
its size (or less) when it would be more than 32 million pixels. A bright-light one (BC6H) has its light brought between
black and white: to look at, not to measure. A 3D picture is not written, and named with its reason.

A `motion` is one clip of a character (`<file>/<clip>`: its bones, by the names [`skeleton`](#skeleton) gives, and what
each does, a key a frame) or one camera move of a scene (`<scene>.camera/<move>`, a camera; `.recb` after it for a list
of views, whose steps from one to the next are not known), in `game/motions/`. Set Blender's scene to 60 frames a second
before the import. The row of a clip says who plays it and the `animations` line that gives an actor of yours its file
(`play()` takes the name of one of the actor's states, which is not always the clip's). The file itself is to look at,
or to pose your own beside: [`anim`](#anim) refuses it by its marked name. A character's own model has the same bones,
with its shapes hung on them; bones a clip moves and that model has not are left out, and the run says which.

How things look has three kinds, whose rows are mostly for searching:

- An `effect` is one of the game's particle effects, by the name [`gfx.particles`](gfx.md#the-games-particle-effects)
  takes: `loaded` says whether every map has it or only those where one of the files in `used` is loaded, `pictures`
  what it draws with. Whether it ends by itself is not known, so try one before you play it for a short effect: one
  that never ends stays until Link leaves the area. Picked, it is a list of its parts, what draws each and its pictures.
- A `material` is how one part of a model is drawn, `<project>.<fmdb>/<material>`: its `how` is the
  [glTF model](assets.md#models-from-gltf) that wears it, and is left out where `wears` can't tell it from the model's
  other materials. `unusual` names the shader options it sets otherwise than most materials do. Picked, it is all its
  options, parameters and pictures.
- A `shader` is one of the shaders the models use, and each of its options, with the values the game's materials give
  it, how many do and one that does. A mod can't set an option: it wears a material that has it. Nothing is written
  for one.

A `sound` is any sound, voice or piece of music, to listen to: a WAV in `game/sounds/`, or an Ogg Opus in
`game/sounds-ogg/` for one the game keeps so. Its row says its `sort` (music, voice or effect), how long it is, whether it
loops, the actors that play it, and the line that plays it or puts yours in its place; one that no call plays by its name
says so, and a voice nothing ties to a character says its speaker is not known.

**What the catalog is for: `--open`.** Your `.blend` keeps stand-ins, and the game's own models and pictures stay in the
catalog alone. `mod catalog --open maps/cave.blend` opens the file in your Blender (4.2 or later; on the PATH, where its
installer puts it, or `--blender`) with a **Longshot** tab in the 3D view's sidebar (N). Blender is all you install for
it: no Python, no add-on. The tab is there while this command runs: nothing is installed in your Blender. It has two
parts, **The game's objects** and **Map**. With no game built here, the boxes stay boxes and the tab says what to do; the
rest works.

The game's objects:

- **Add an object of the game** puts a stand-in at the 3D cursor: a plain box of the size of the actor's model, with its
  name on it (a metre of side for one your catalog has not). Move and turn it as the object it stands for: its origin is
  the actor's own. What makes it one is its custom property `actor`; an empty with that property is one too. Change the
  property and the box is the other actor's, at the next save or when the models are shown again. A box you
  change in anything (its shape, its material, a UV map) is yours from then on: it is never made again, and the terminal
  says so.
- A material with the custom property `game_texture` stands for one of the game's textures. Its picture is shown on a
  material with nodes, in the **Base Color** of its Principled BSDF, when nothing is linked there.
- **Show the game's models** shows those of your catalog in the boxes, and its pictures on the materials (their colour
  alone). They come one after the other as the file opens, and the bar at the bottom says how many are left (Esc: the
  boxes alone). To see their colours, switch the view to **Material Preview** (Z): Blender opens in its grey view, and a
  surface stays white while its shader compiles. What is shown is Blender's runtime data, which it writes in no file you
  save. A PC without a catalog shows the boxes. A material of the game you put on a mesh of yours, or a part of a model
  you put in a folder of yours, is not saved either: the tab names it, for you to put one of your own in its place.

**Map**, for a file that is a map: what it starts from and what you want otherwise (its sky, its sounds, the camera), from
lists. Pick the **Base** first. Each setting under it shows what the base says; pick something else to have your own, and
*From the base* to go back. Save, and run `Longshot.exe mod map maps/cave.blend`: it writes what you picked and only that, and
says both on a line each. The names of the game's maps come from your own copy of the game. The panel keeps what you pick
in *Scene Properties > Custom Properties*, where you can also write it by hand. In a file that is no map, leave it alone.

**Before you send a file whose properties you typed by hand**, open it once with `--open` and save it. The save writes in
the file what each stand-in and each material stands for, which is what `--for` reads on the other PC. Of a file never
saved so, it finds only the names with a `_` in them.

Blender's own safety copies (its autosave and `quit.blend`, in its temporary folder) hold none of it either. One
exception: a copy you make yourself of a part of a model is in them until your next save.

**Only what a map uses: `--for`.** For a map someone sent you, `mod catalog --for cave.blend` takes from your own game
what its stand-ins stand for, with the pictures of those models, and nothing else: no mod is needed around the file. For
a mod's folder it takes what the folder names, of every kind: the names in its code, its data, its `.glb`s and its
`.blend`s, a movement or an actor's own sound only with its actor. It says how much that is before it writes, takes only
what is not there yet, and writes nothing in the file or the folder. `--open` does the same first for its file. What
your game has not (another version's, or another mod's actor) is named, its stand-in stays, and the rest is taken; so is
a model the game packs in clusters (about one in eight: cliffs, walls, ivy, a candlestick), not read yet, and one
nothing of which is drawn (a fade, a shadow). The files are read, nothing is run: a name a script puts together as it
runs (`"Obj_Pot_" + n`) is not seen; `--take` adds it.

**Every model, clip, picture and sound of the catalog is marked** `longshot_catalog`, so one that ends up in a mod is
recognised wherever it lies and whatever it is called: in the names of its mesh, materials and clip and in their custom
properties, and in a picture's or a sound's text. Blender keeps the names when it imports, saves and exports; it exports
the custom properties only with **Include > Custom Properties** on. `check` and `pack` look through every `.glb`,
`.gltf`, `.bin`, `.blend` (saved with Compress too, by Blender 3.0 or later), `.png` and sound of the mod's folder and
refuse a marked one by its name: delete it, or in Blender take the game's object, material, picture or clip out and save
or export again. What the mark can't do: once the names are changed and the properties are gone, or a picture is saved
in another format, nothing is left to find.

Result: `{"folder", "made", "kept", "missing"}`; `index.json` names the maps too (`"maps": {map: {"file", "placements"}}`)
and the characters (`"characters": {actor: file}`). With `--list`, `--find` or `--take` it has `"found"`, how many rows
`--find` found, and `"rows"`, the first 200 of them, too, and `index.json` what was picked (`"taken"`).

### shapes

```text
Longshot.exe mod shapes --model <ModelProjectName>.<FmdbName>
```

A model's shapes and materials from **your own copy of the game**, read as [`skeleton`](#skeleton) reads the model:
each shape with its material, its vertices, its index count at each level of detail (the most detailed first), the
bone it hangs on and the bones its vertices are weighted to. A shape is the part of the mesh one material draws, so a
material's name is what [`actors.setMaterialVisible`](reference.md#longshotactors) hides. Nothing is written; the list names
your game's parts, so keep it on this PC, as [`data`](#data)'s reference. An actor's named groups of materials (the
ones its gear hides) are parameters, not in the model: `await read.component(file, "EquipmentUserParam")` reads them,
`file` the file name of the actor whose pack holds them.

Result: `{"model", "materials": [{"name", "shapes"}], "shapes": [{"name", "material", "bone", "vertices", "skin",
"lods", "skinned"}]}`.

### asset

```text
Longshot.exe mod asset extract <path>...   [--mod DIR] [--force]
Longshot.exe mod asset extract <path> --patch FILE.json [--patch FILE.json]... [--mod DIR] [--force]
Longshot.exe mod asset diff [path...]      [--mod DIR]
Longshot.exe mod asset diff <path> --from <game path> [--from mine:<path>]... [--mod DIR]
Longshot.exe mod asset edit <path>...      [--mod DIR] [--force]
Longshot.exe mod asset status              [--mod DIR]
Longshot.exe mod asset to-patch <path>...  [--mod DIR]
Longshot.exe mod asset files [prefix]
Longshot.exe mod asset json <path>
```

A mod's changed game files as [asset patches](files.md#asset-patches) (`romfs/<path>.lspatch`, [the
format](lspatch.md)), made from copies of **your own game's** files that you edit. A path is the file's in the RomFS,
with or without its `.zs` (`Model/Link.bfres` or `Model/Link.bfres.zs`); a path under `extracted-assets/` or `romfs/`
is taken too. Two files, `X` and `X.zs`, are refused, as both would have the one copy to edit, `X`. The
game's files are read as [`data`](#data) reads them. `--mod` is the mod's folder (default: here).

- `extract`: the game's file, decompressed, written to `extracted-assets/<path>` (its `.zs` left off) to edit, as the
  game serves it with the mod: its whole copy (`romfs/`'s, else `romfslite/`'s) when it ships one, else its patch
  applied. A copy with edits no patch holds yet is not written over without `--force`. After a game update that
  changed the file, the old patch no longer applies: `--force` extracts this game's file and keeps the old patch until
  `diff` writes the new one. A patch that names its sources has no one game file to go back to, so after such an update
  `--force` is refused for it: put your finished file in `extracted-assets/` again, then `diff` it. Before any copy it writes `extracted-assets/.gitignore` (`*`), which git takes over every
  rule above it, so the copies are never committed whatever the mod's own `.gitignore` says (which it leaves as it is). A
  `.gitignore` inside `extracted-assets/`, or (where git is installed) a file there git already tracks, is refused
  first: run `git rm --cached -r extracted-assets` for the latter. When git is installed but cannot say (a damaged
  index), nothing is written either.
- `diff`: each edited file of `extracted-assets/` (or those named) written as its patch (whole or not at all: a
  patch there before is kept until the new one is complete), against the game's file; a
  file that is the game's again has every patch of it removed (`romfs/`'s and `romfslite/`'s, so none is served in
  its place). It says what it wrote. With no path, a file that cannot be saved is named and the others still are; the
  command then ends as an error.
- `diff <path> --from <game path>`: the file written as a patch that names [what it is made
  from](files.md#a-file-made-from-several): each `--from` one of the game's files, or `mine:<path>`, a file another asset
  patch of the mod makes, up to 16. The path may be one the game has no file at. A later `diff` of the path takes the
  sources from the patch there; `--from` again replaces them all. Every `diff` of a file others are made from also makes
  those patches again from the new one (`remade`): the files they make are as before, without the new edit. They are
  written together: when one cannot be (another program has it open), all are put back as they were. A patch the
  game would refuse (files made from each other, or [too deep or too many](files.md#a-file-made-from-several)) is not
  written. One that did not apply before (its sources changed) is `left` as it was, and said: `diff` its own file next.
- `edit`: `extracted-assets/<path>` made again from the game's file and the mod's patch (or whole copy).
- `status`: each patch and whole game file in `romfs/` and `romfslite/` (a patch's suffix in any case, as the game
  takes it); for a patch, whether it was made from your game's file
  (after a game update that changed the file it was not: extract and diff it again), and for one that names its sources,
  each source's own state; and each extracted file whose edits no patch holds yet, or that is the copy of two files
  (a path with and one without `.zs`).
- `to-patch`: a whole game file the mod ships in `romfs/` (or `romfslite/`) made a patch, and the whole file removed (a file the same as
  the game's is only removed). Refused while another patch is made from what the patch there made, if the whole file is
  another: the error says how to save both.
- `files`: the game's paths in the RomFS (those starting with `prefix`), to find the file to extract or patch. No mod
  folder is read. A pack is listed as the one file it is, without its members.
- `json`: a BYML file of the game's as JSON, as the mod API's [`content.read`](content.md#reading-the-games-data) reads
  it (the whole document, up to `mod data`'s limit, past the scripts' own): what a
  [typed patch](files.md#typed-patches-changing-keys-not-whole-files)'s paths name. No mod folder is read. Not a file
  inside a pack.
- `extract <path> --patch FILE.json`: a preview, to see what typed patches make of a file before the mod ships them: the
  file as `extract` has it, with their ops applied too, in the order given (their `target` is not read), written to
  `extracted-assets/.preview/<path>`. Your copy to edit is left alone, each preview writes over the last, and `diff`
  and `status` leave them out: the game applies a typed patch itself, so its changes never go in an asset patch too. One
  path at a time, of a BYML file directly in the RomFS, not one inside a pack; the patches that change BYML (`ops`,
  `rows`, `placements`, `flags`, `rails`), not a text archive's (`texts`), an event flow's (`flow`) or the sound links'
  (`links`). If an op is not applied, or a `"where"` matches nothing, each is named and nothing is written.

**Files inside a pack are not read** by any `asset` command: only files directly in the RomFS. An actor's parameters
(`Life/LifeParameters/Enemy_Octorok.game__life__LifeParameters.bgyml`, the first example of a [typed
patch](files.md#typed-patches-changing-keys-not-whole-files)) are in its pack, `Pack/Actor/Enemy_Octorok.pack.zs`, so
they are not listed, shown or previewed, though a typed patch changes them in the game.

**`extracted-assets/` is your game's data**: `pack`, `check` and the store never ship it and the content hash leaves it
out. No pristine copy is kept beside it: the original is always read from your game.

Result: `{"files": [{"path", "action" | "state", "note", "sources"?}]}`; `files`'s is `{"files": [path...]}`, `json`'s
`{"path", "document"}`.

### sites port

```text
Longshot.exe mod sites port [folder] --to IMAGE [--from IMAGE] [--write] [--json]
```

A mod's own hook sites (`sites.toml`: an [unsafe mod](unsafe.md)'s, or a built-in mod's in `game/mods/<name>`) found in
another game build, and with `--write` each found one's entry for that build added to its row (`builds.<build> = { fn =
"f_..." }`, after the row's last key). IMAGE is what a lift made of that build on this PC from your own dump: a folder
with `image.json` and `image.bin`, or the lift's work folder (`<work>/sa/image`). The table is read by the builder's own
reader, and each site is looked for in the build's code as the build looks for it, so a site found here is one the
build will find:

- **there**: its row has an entry for the build already;
- **found**: a signature finds it there once and its guards hold: its own, else another build's entry's (the `--from`
  build's first), whose offset, signature and guards the new entry then carries;
- **found with a longer signature**: with `--from` (the image of a build the site has an entry for), its code there,
  its signature's words then the words after them, up to 16, finds it once and its guards hold: written as the new
  entry's signature;
- **needs a person**: not there, there several times, or found once where a guard differs (its function changed);
  `--write` still writes the entries of the other sites found.

A function the mod calls (`[[function]]`) is found the same way, and what is found must also be where a function of the
build begins (and not an import's stub): a match anywhere else is passed over for the next signature, and with none left
it needs a person. When the image doesn't give its functions, the match is reported as unverified.

A row that names one of the game's own sites is the game's table's to find, and left out. Nothing is sent anywhere;
the suggestion's words are your build's, so check them before you publish them. `--json` prints the result; the
command fails when a site is not found. Result: `{"build", "sites": [{"name", "ok", "function", "why", "unverified",
"suggest": {"signature", "function"} | null}]}`.

### Screen effects: glslang

A screen effect's shader ([gfx](gfx.md)) is a `.glsl` file, and the game compiles it when the mod makes the effect
(keeping the result in its cache until the file changes): a mod ships the `.glsl` alone. `shaders` is the same compile
here, to see the errors before a start:

```sh
Longshot.exe mod shaders [folder] [--check]
```

`shaders` compiles every `.glsl` in the mod's folder (outside dot folders, `node_modules` and `dist`) as a fragment
shader into SPIR-V 1.0, with the compiler the game has inside (shaderc, glslang inside: nothing to install), and checks
each against the effect template as the game does. An error names the file and line. It writes the `.glsl.spv` beside
each (a look at the SPIR-V; `mod pack` leaves them out, and the game does not read them); `--check` writes nothing and
fails when a `.spv` there is not what its `.glsl` compiles to now.

Result: `{"files", "ok", "failed"}` (the `.glsl` files, `/`-separated, relative to the folder).

## data

```text
Longshot.exe mod data [--out FILE] [--json] [--lists a,b] [--language L]
```

The game data reference, from **your own game**: the names of its actors, maps, items, flags, songs, sounds, messages,
models, textures and tables, which these docs never list (they are the game's data). It reads the game where the
builder has it: the version folder's RomFS index (a game built from a `.nup`), else its `romfs/` folder, else the game
input's when it is a dump's folder; with the game's own readers. It fetches nothing and writes nowhere but `--out`.

- Without `--json` or `--out` it says each list's count; `--json` prints the document; `--out FILE` writes it.
- `--lists actors,flags` takes only those lists (default: all ten). `--language` is the texts' language (an archive's
  code such as `USen`, or a language such as `en-US`; default: the game's).
- The document: `{"data": 1, "notice", "longshot", "made", "game": {"language", "languages"}, "lists": {name:
  [rows]}}`, each row an object with a `"name"`, each list sorted, so two runs on one game give the same lists.
- The game's files name its flags by hash only: a row of `flags` is named from Longshot's [flag name
  list](flag-names.md) when the list has its hash, with its `category` and `meaning`, else by the hash; its `hash`
  is always there.

**Never share it.** It carries a notice near its start: *"longshot mod data: made on this PC from the player's own game
(its names and texts). Keep it on this PC: never put it in a mod, a package, a repository, an issue or a chat."*
**`--out` inside a mod's folder is refused**, and `check` and `pack` refuse a mod folder that holds a file
with the notice. With `--output json` the result is the document when `--json` is given, else `{"file", "counts"}`.

## re

```text
Longshot.exe mod re index [--work DIR | --image DIR]
Longshot.exe mod re fn F | dis F | callers F [--depth N] | callees F [--depth N] | xrefs ADDR
Longshot.exe mod re strings TEXT [--regex] | const VALUE | vtable ADDR | vslot F
```

Reverse-engineering tools for an [unsafe mod](unsafe.md)'s author, who needs a function of the game's to hook (a
[site of their own](unsafe.md#your-own-hook-sites-sitestoml-and-longshothooks)) or to call
([`hooks.call`](unsafe.md#calling-the-games-functions)) that the team has not named. They answer from a **code index
of your own game**, made on your PC: what the lift's discovery finds in your game's image (its functions, its calls, the
addresses, strings and constants its instructions make, the function pointers in its data), the facts Longshot's own
developers use ([reverse engineering](https://git.magicbean.dev/MagicBeanDev/Longshot/src/branch/main/docs/dev/reference/reverse-engineering.md)).

**`re index`** makes it, once for each game build (again after a game update, or a change to the ExeFS mods the build
takes, which change the code). It reads the image the builder lifted your game from: the work folder, in the builder's
cache, of the profile's game folder (so build the game once first); `--work DIR` names another work folder,
`--image DIR` a folder with `image.json` and `image.bin`. Discovery runs on the image alone, as `longshot-builder dev facts` does: an ExeFS patch a player can switch at play time
has its other function bodies lifted too, and what only those bodies hold (a function, a call) is not in the index. It
takes about a minute, and writes the index into the
builder's cache, `<cache>/re/<build>-<generation>` (a few hundred MB; never a mod's folder), where the queries find the one made
last. It fetches nothing and sends nothing. Result: `{"index", "build", "image", "counts"}`.

| Query | What it prints |
|---|---|
| `fn F` | A function: its size in instructions, module, code ranges, how many calls reach it, its calls (a virtual call with its slot), the strings it uses, the vtables it is in |
| `dis F` | Its instructions, each branch's target named and each address it makes with the string there |
| `callers F [--depth N]` | Who calls F (`bl` and tail calls), and who calls them, up to N calls away (default 1) |
| `callees F [--depth N]` | What F calls, the same way, and its virtual calls (`vcall slot N`: their target is not known from the code) |
| `xrefs ADDR` | Every call to ADDR, every instruction that makes its address, loads or stores it, and every data word that holds it |
| `strings TEXT [--regex]` | The strings the code makes the address of that hold TEXT (with `--regex`, that match it: Rust's `regex`), at most 500, each with the functions that use it |
| `const VALUE` | The functions with that constant: a `mov`/`movk` sequence, an immediate (`add`, `cmp`, logical), an `fmov`'s float, or a 4- or 8-byte value the code loads. Decimal or `0x` hex; a negative one is found as 64 and as 32 bits (`mod re const -- -0x10` for a negative hex) |
| `vtable ADDR` | The function pointers from ADDR on, each with its slot (its byte offset in the table) |
| `vslot F` | The vtables F is in, at which slot, and how many virtual calls go through that slot |

F is a function's entry: `f_80123450`, `0x80123450`, `80123450`, or an exported symbol's name. An address inside a
function is refused with the function it is in (`not an entry; it is inside f_...`). Addresses print as hex without
`0x`, and every row is `key=value` pairs. With `--output json` the result is the answer: the rows as an array of
objects, `fn` an object, `dis` an array of lines.

**Never share any of it.** The index, and everything a query prints, is made of your own copy of the game: its code's
addresses, its names and its texts. Keep it on your PC: never put it in a mod, a package, a repository, an issue, a
pull request or a chat, nor paste it to anyone helping you. What a mod ships is what a [`sites.toml`
holds](unsafe.md#your-own-hook-sites-sitestoml-and-longshothooks): a name, an offset and a few instruction words, most
with their operands masked. To remove the index, delete the cache's `re/` folder.

### A worked example

Made up here (your game's names, addresses and texts are its own): you want to know when the game shows a pause
message whose text, in your game's files, is `Paused`.

```console
$ Longshot.exe mod re index
indexing .../work/Longshot-1a2b3c4d/image (its discovery: a minute or so)
index of build 0123456789abcdef... in .../re/0123456789abcdef-18f3c2a1b: 210000 functions, ...
$ Longshot.exe mod re strings Paused
addr=81a00040  text="Paused"  functions=[f_80345600]
$ Longshot.exe mod re callers f_80345600 --depth 2
depth=1  function=f_80300100  from=f_80345600  pc=80300158  kind=bl
depth=2  function=f_80200000  from=f_80300100  pc=80200a10  kind=bl
$ Longshot.exe mod re fn f_80345600
function: f_80345600
entry: 80345600
instructions: 42
labels: 3
module: main
runs: 80345600-803456a8
callers: 1
calls:
  kind=bl target=f_80345900
  kind=vcall slot=28
strings:
  addr=81a00040 text="Paused"
$ Longshot.exe mod re dis f_80345600
80345600  a9bf7bfd  stp x29, x30, [sp, #-0x10]!
80345604  f000b5c0  adrp x0, #23834624
80345608  91010000  add x0, x0, #64  ; 81a00040 "Paused"
8034560c  940000bd  bl #756  -> 80345900 <f_80345900>
...
```

`f_80345600` makes the string's address and is called from one place, `f_80300100`: the candidate. `dis` shows its
words for a signature (a few instructions with the branch targets and the `adrp` pages masked: [signatures](../dev/reference/hooks.md#signatures)),
and its entry is a site's `builds.<your build> = { fn = "f_80345600" }`. A site on it with a listener that logs
([`listen`](unsafe.md#your-own-hook-sites-sitestoml-and-longshothooks)), and one play, confirm it runs when the message
shows. `mod sites port` finds it again in the next game version.

## Sources and the store

A player's mods come from **sources**: a repo (an index of many mods, signed), or a single mod (a git repository, or an
`.lsmod` at an HTTPS URL). What they are and how they are trusted is in [publishing](publishing.md); where installed
mods are kept is the [mod
store](https://git.magicbean.dev/MagicBeanDev/Longshot/src/branch/main/docs/dev/reference/mod-store.md). These commands
are the operations the launcher and the game's Mods tab use ([the mod
operations](https://git.magicbean.dev/MagicBeanDev/Longshot/src/branch/main/docs/dev/reference/mod-ops.md)): with
`--output json`, each result is the operation's.

| Command | What it does |
|---|---|
| `source add <url> [--path DIR] [--follow-branch] [--accept-key KEY] [--yes]` | Shows what the URL is (a repo or a single mod, its name, its key, its mods); with `--yes` adds it. `--path`: a single mod in a sub-folder of a git repository. `--follow-branch`: a single git mod's default branch offered too, as a pre-release. `--accept-key`: a repo's new key accepted |
| `source list [--refresh]` | The sources in your order (refreshed: fetched again), the [default repo](publishing.md#the-default-repo) among them unless you removed it; a source never fetched yet is fetched first |
| `source refresh [url]` | One source fetched again, or every one: the sources list (only the one named) |
| `source remove <url>` | A source removed (its installed mods stay); the default repo, once removed, stays removed until added again |
| `source order <url>...` | Your order of the sources, every one once: the first that offers an id is the one used |
| `search [words] [--tag T]... [--sort relevance\|name\|updated] [--page N] [--per-page N] [--source URL] [--unsafe] [--fits]` | The mods the sources offer, each with the release an install takes (the newest that loads here) and a newer one held back. Mods of the unsafe tier are left out unless `--unsafe`; `--fits`: only those with a release that loads here, a content-only mod (no `api`) among them |
| `tags [--source URL]` | The tags and categories the sources' mods have, each with how many mods |
| `details <id> [--source URL]` | A mod's releases (each with its tier, fit, whether it loads here and why not, licence, dependencies, withdrawn, beta), readme, licences and vendored packages |
| `install <id> [--version V] [--source URL] [--sha256 HASH] [--plan]` | A mod into the store and the profile (by default the newest release that loads here: [betas and what a release needs](publishing.md#betas-and-what-a-release-needs)), with every required dependency the profile lacks. `--plan`: only what it would fetch |
| `update [id] [--refresh]` | One mod, or every one with an update: the newest release that loads here (a pinned mod stays) |
| `pin <id> <version>`, `unpin <id>` | A mod kept at a version (installed at it first), or let move again |
| `beta <id> on\|off` | Get a mod's betas (installs and updates take the newest release that loads here, beta or not), or its stable releases only, the default. Kept by the builder for every profile; set before or after installing. It is about what an install or an update takes on its own: `--version` still installs the beta it names, a source that follows its branch still takes the branch's commit when it loads, and turning betas off never moves an installed beta back to an older stable (its next stable newer than it is its update) |
| `enable <id>`, `disable <id>` | A mod of the profile switched on or off (`profile.json`, in place, under its lock), by the Mods tab's rules |
| `order <id> --up\|--down\|--to N` | A mod moved in the profile's load order (system mods stay first) |
| `remove <id \| mods/folder> [--all-profiles] [--keep-files]` | A mod out of the profile (or of every profile); a mod of your own has its files in `mods/` deleted unless `--keep-files` (a folder that the game lists under another id, or that holds another mod, is kept). A folder of `mods/` that no entry names is deleted the same way |
| `installed` | Every mod the next start sees, as the game reads it, with its updates and pins ([below](#what-the-game-will-do)) |
| `show <id>[@version]` | A version in the store: its files, source, hash and dates, and its other versions |
| `add <file.lsmod \| file.zip \| folder> [--plan] [--replace [ID]]` | A mod of your own copied into the profile's `mods/`. Over a mod of the same id it is refused unless `--replace` names that id (a bare `--replace`, last: any), and a replace with other files drops the old mod's grants. `--plan`: only what it would add |
| `import <folder \| file.zip \| file.rar \| file.7z> [--name NAME] [--plan] [--replace [ID]]...` | Emulator mods (bare `romfs/`, `romfslite/`, `romfs_ext/` ([kept as they are](files.md#emulator-mods-romfslite-and-romfs_ext)), `exefs/`, or `atmosphere/exefs_patches/<name>/` patch files, up to four folders deep; a patch set inside another such mod too) converted once into mods `local/<name>` in the profile's `mods/`. Two that would be one id are refused before anything is written: import each folder alone, with `--name` for one. Over a mod of the profile's of the same id (an earlier import, a mod added) it takes the old mod's place; given `--replace ID` (once for each), only over those it names: another is refused, naming each such mod, and nothing is written then. The result says which it replaced; one with other files drops the old mod's grants. `--name`: the one mod's name; `--plan`: only what it would add (ids, content hashes, code, permissions, which it would replace), nothing written |
| `emulators` | The emulators on this PC (Eden and its forks, yuzu, suyu, sudachi, citron, torzu, Ryujinx) and their mods for this game, for `import` |
| `gc [--dry-run]` | The store's versions no profile uses removed (each mod's previous version kept 14 days) |

A `.zip` is read by the game's own archive rules: no entry out of its folder, no link, the size caps.

Trusting a mod's permissions always goes through the builder's own confirmation window, whoever asks. `show`'s result is
`{"id", "version", "hash", "source", "installed", "last_used", "keep", "size", "files": [{"path", "size", "blob"}],
"missing", "versions"}`.

### The results a launcher reads

With `--output json` these are stable: keys are only ever added. `null` is a value not known.

- A release's **tier**: `risk` (`low`, `medium`, `high`, `unsafe`: its riskiest permission; one the schema does not
  have counts as `unsafe`), `unsafe` (bool), `replaces_game_files` (bool: it ships a whole file in `romfs/`,
  `romfslite/` or `variants/`; [asset patches](files.md#asset-patches) alone do not count. Longshot works it out from the files for
  a single-mod source; for a repository it is the index's own value, `false` when the index leaves it out). Its
  **fit**: `fits`
  (bool, or `null` for a 0.x API release that gives no `api_minor`), by the loader's rule against `game_api`.
- **Held back**: `held`, `{"version", "prerelease", "code", "why"}` or `null`: the newest release this player would
  be offered (a beta only with betas on) when it is newer than the one an install or an update takes and does not
  load here; `code` the loader's reason (`api`, `longshot`, `game`, `game-build`, `feature`), `why` the sentence to show
  (`1.3.0 needs Longshot >= 4.2.0; this is 4.1.0`). `beta`: the player asked for the mod's betas (`beta <id> on`).
- `search`: `{"mods": [{"id", "name", "summary", "description", "source_code", "tags", "categories", "icon", "source", "from_repo", "latest": {"version",
  "api", "sha256", "size", "prerelease"}, "held", "beta", "installed", "clash", "games", "risk", "unsafe", "replaces_game_files", "fits", "licence"}], "total", "page", "revision"}`, the
  `games` the games the mod is for (ids, `["*"]` for any; the default game's id when its index says none; `details` has it
  too), the tier, fit and licence those of `latest`, the release an install takes (the newest that loads here; `null` when
  none does), else of `held`. `icon` is the index's picture, else, for an installed mod, its own
  (below). `revision` names what the page was read from: the sources and their listings, the player's beta
  preferences, and the Longshot, nightly, API and game build it is judged for. It changes when one of those does, so a
  caller reading page by page can tell that two pages are of different lists.
- **A mod's own listing** ([`icon`, `images`, `longDescription`](manifest.md#the-mods-listing)) is given as absolute
  paths of files on the PC, so a launcher shows it offline: `"icon"` (a path or `null`), `"images"` (a list of paths,
  the first the cover; `[]` for none) and `"long_description"` (the Markdown file's path or `null`). A file the mod
  lacks, or one that fails `mod check`'s test of it (a picture that is not a PNG or JPEG of the allowed size, Markdown
  over 64 KiB or not UTF-8, a file reached through a link), is left out. For a mod in the builder's store a path is its
  file's blob (`<cache>/mods/blobs/<2 hex>/<sha256>`, no extension: read pictures by their first bytes); for a mod of
  the profile's own folder it is the file there; a package (`.lsmod`) put in the profile's `mods/` by hand gives none
  (install it, or unpack it into a folder). Read them, never write them.
- `details`: the mod's `id`, `name`, `summary`, `description`, `source_code`, `manifest`, `readme`, `icon`, `screenshots`, `source`, `from_repo`,
  `licences`, `vendored`, `clash`, `categories`, `game_api`, `images`, `long_description` (the stored version's own
  listing, above; `icon` is the index's picture, else the mod's own), `latest` (`{"version", "sha256", "size",
  "prerelease"}`: the release an install takes), `held`, `beta`, that release's `risk`, `unsafe`,
  `replaces_game_files`, `fits`; and `versions`: `[{"version", "api", "api_minor", "sha256", "size", "permissions",
  "git", "files", "prerelease", "dependencies", "requires", "min_nightly", "game_builds", "loads", "why", "licence", "withdrawn",
  "risk", "unsafe", "replaces_game_files", "fits"}]` (`loads`: it passes the loader's check here; `why` the sentence
  when it does not). A withdrawn release is never the newest, an update or a dependency.
- `beta`: `{"id", "beta", "changed"}`.
- `tags`: `{"tags": [{"name", "mods"}], "categories": [{"name", "mods"}]}`, by name, lower case.
- `install --plan`: `{"plan": [{"id", "version", "sha256", "source", "needed_by"}], "missing": [{"id", "needs", "range",
  "why"}]}`, what is needed first; `needed_by` is `null` for the mod asked for. `install`: `{"id", "version", "sha256",
  "code", "dependencies": [plan entries]}`; a missing dependency stops it before anything is fetched (`not_found`),
  one the profile has at an incompatible version too. Its `why` names the matching `mod update <id> --version
  <version>` or `mod pin <id> <version>` command, or says that its source has no matching release.
- `installed`: [what the game will do](#what-the-game-will-do), below. `pin`: `{"id", "pinned", "moved"}` (`moved`: the update
  it made, or `null`); `unpin`: `{"id", "was_pinned"}`.
- `enable`, `disable`: `{"id", "on", "changed", "code", "restart"}`. Refused, with these codes (`set_mods` too):
  `system_required` (a required system mod switched off), `system_not_loaded` (a system mod this build lacks),
  `not_found`, `needs_trust` (switched on while its code or unsafe permissions wait for the player's acceptance).
- `order`: `{"id", "from", "to", "order"}`, places from 1, `order` the ids as they now are; `system_mod` for a
  system mod.
- `allow <id> --yes --sha256 HASH [--permissions a,b]` (a launcher that showed its own prompt): `{"accepted": true}`,
  written as the window's Accept writes it; `content_changed` when the files are not `HASH` now.
- `add --plan`: `{"id", "version", "sha256", "replaces", "same_content", "code", "code_hash", "permissions", "games"}`
  (`games`: the games it is for, `["*"]`: any). `add`: `{"id",
  "version", "sha256", "replaced", "grants_dropped", "code", "restart"}`.
- `import`: `[{"id", "sha256", "left_out", "code", "restart", "replaced", "grants_dropped"}]`; `replaced`: it took
  the place of the profile's mod of that id.
- `remove`: `{"id", "profiles", "deleted"}`; for a folder no entry names, `{"id": null, "path", "profiles": [],
  "deleted"}`.
- `emulators`: `{"emulators": [{"name", "data_folder", "mod_folders", "problem"}], "mods": [{"emulator", "name",
  "folder", "source", "enabled", "code", "romfs_files", "romfs_bytes", "romfs_ext", "patches", "modules", "cheats", "already"}],
  "looked"}`; `enabled` is the emulator's own switch, `already` the profile's `mods/` folder with the same files, or
  `null`.
- `source refresh`: the `source list` array.

A repo's `longshot-repo.json` may give a release `dependencies` (as `mod.toml` writes them), `licence`, `withdrawn`,
`prerelease`, `api_minor`, `requires`, `game_builds` and `replaces_game_files`, and a mod `categories`.

### What the game will do

`installed`, `resolve`, `build-state`, `settings` and `languages` say what the profile's next start makes of its mods, read by the
game's own loader (its manifest reader, resolver, trust and the build's lists) without the game, and they write nothing
but what `settings --set` and `--reset` change. A launcher shows them and keeps no copy of the game's rules.

| Command | What it does |
|---|---|
| `installed` | Every mod the next start sees: the profile's (its `mods/` and the store's), Longshot's built-in ones, then the profile's entries whose files are not there |
| `resolve [--on ID]... [--off ID]...` | The load order at the next start, why each mod that is on does not load, and where each one's dependencies stand; with `--on` and `--off`, as if those mods were switched so (a preview: nothing is written) |
| `build-state` | The code and ExeFS patches the last build put into the game, against what the mods have now |
| `settings <id> [--set KEY=VALUE]... [--reset [KEY]...] [--user DIR]` | A mod's declared settings with their values; `--set` and `--reset` (every key, a save's and a run's left to the game, or those named) change them as the Mods tab does |
| `languages` | The Game language row's choices at the next start: `{format, game, chosen, languages, left_out}`, `languages` the game's 16 then each [game language](i18n.md#game-languages) a mod that is on adds, each `{id, name, base, mod}` (`mod` null for the game's; `id` is what the settings' `game_language` holds), `chosen` that line as written (null for none), `left_out` each mod's language the game leaves out with why. A launcher's own Game language lists these rather than a list of its own |

They read the game folder the profile's next play uses: `builds/<stamp>` of the version folder for the profile's code
mods, else `builds/default` (`game.built` is `false` when the code mods have no build yet: everything with code waits
for one). What the game knows only while it runs is not decided: the API features its build has (`requires`), its game
build (`game.builds`), and its release when neither the game folder nor the version folder has a
`longshot_version.txt`.

Each result is a document with `"format": 1`; within a format, keys are only ever added. `game` is `{"profile",
"version_dir", "folder", "stamp", "built"}`, or `null` while the profile is not set up: its `profile.json` names no game
files yet (no `"game"`). The commands answer all the same, for what they can without the game: `installed` lists the
profile's mods and Longshot's built-in ones, `resolve` the load order of those (the script built-in mods are read from
the program, as the game reads them: no folder of the game holds them). While no game folder is built for the
profile's next start, each built-in mod is `installed`'s state `not-built` ("not built yet": it comes with the game's
build at the next Play), with no `load_order`; a built-in script mod the next start would not read (one that loads
only with a mod of the player's, when the profile has none) is then listed from the build's own table, its `version`
and `manifest` `null`. Only `build-state` needs the game: on a profile not set up it fails with the code `no_game`
(exit status 1).

- `installed`: `{"format", "game", "list", "skipped", "mods": [...]}` (the mod operations' `installed` too: the
  game's Mods tab, `serve` and the command line read the same document), `mods` in the list's order (the system mods
  first). `list` is the list file's own state, `{"state", "path", "old_lists"}`: `state` `profile` (the profile's
  `profile.json`, the one list the game reads), `none` (no profile, or no `profile.json` yet) or `not-a-list` (one the
  game cannot read as a list: no switch of it is read); `old_lists` the lists from before profiles the game folder still holds
  (`mods.json`, `longshot_mods.txt`), which neither the game nor the build reads. `skipped`: the entries of `mods/` left
  out by name (a `-` or `_` first), `[{"path", "why"}]`. Each mod: `{"id", "name", "version", "kind", "system",
  "native", "required", "on", "live", "folder", "state", "why", "load_order", "manifest", "manifest_problem",
  "code_hash", "trust", "warning", "build", "content", "in_profile", "sha256", "source", "pinned", "update" (`{"version", "sha256", "size", "prerelease"}` or `null`), "held", "beta", "games", "path",
  "icon", "images", "long_description"}` (the last three its own listing as files, above).
  - `system`: one of Longshot's built-in mods. `required`: a built-in mod the player cannot switch off (a launcher
    shows its switch on and locked; switching it off answers `system_required`). Every other built-in mod switches as
    the player's own do, its switch kept in `profile.json`, and `on` is that switch.
  - `games`: the games it is for, by their ids; `["*"]` any, and `null` when it can't be said. A mod with no manifest is
    for the profile's game.
  - `in_profile`: `profile.json` has an entry for it. `content`: what it brings, `{"romfs_files", "romfs_more",
    "cheats", "exefs_patches", "modules"}` (`romfs_more`: past 100000 files, not all counted; `cheats` the headers of
    its `cheats/` files, a mod of the emulators' layout).
  - `kind`: `system`, `dev`, `files` (the emulators' layout), `source` (from the store) or `manual` (the profile's
    `mods/`). `state`: `off`, `broken`, `not-loaded`, `held`, `loads` (its files alone), `starts` (its script), or
    `missing` (an entry whose files are not there) or `not-built` (a built-in mod, while the game is not built). `why`: the Mods tab's reason. `load_order`: its place among the
    mods that load (from 0), else `null`.
  - `manifest`: the game's reading of its `mod.toml`, every default filled in: `{"id", "name", "version", "author",
    "description", "sourceCode", "icon", "images", "longDescription" (as the manifest gives them: paths in the mod),
    "licence", "runtime", "entry", "content", "api", "builds", "permissions": {"required", "optional"}, "net", "ipc",
    "exports", "dependencies": [{"kind", "id", "range"}], "minNightly", "requires", "claims", "reads", "replaces", "multiplayer",
    "saves", "saveFlags": [{"id", "kind", "default", "min", "max"}], "defaultLanguage", "sites", "settings", "switch"}`.
    `reads`: the other mods' settings it reads, `"<mod>:<id>"` (with the permission `settings.read`). A dependency's `kind` is `required`, `optional`, `hidden`, `incompatible` or `unordered`, its `range` `>= 1.2.0` or
    `*`. `switch` is how the player switches it: `{"system", "enabled", "required"}`, `enabled`
    `always` or `with-mods` (a system mod) or `player`. `settings` are as `settings` gives them, without values. It is
    `null` when its `mod.toml` is refused, and `manifest_problem` is then `{"field", "text"}`, `field` the top-level key
    at fault (`""` the file itself).
  - `code_hash`: the hash of its own code (its `sites.toml`, and with `exefs` its ExeFS patches), `null` without.
    `trust`: `{"accepted", "asks", "observe_only", "unsafe": {"required", "granted", "missing"}, "net": {"required",
    "confirmed", "missing"}}` (`net`: its network permissions, whose `missing` the builder's own window asks about when the
    game runs in the sandbox): `accepted` its code
    is what the player accepted (or it has none, or needs no acceptance); `asks` the game holds it until the player
    accepts `warning`, the text the Mods tab shows (`null` when it asks nothing); `observe_only` its code is its
    `sites.toml` alone under `hooks.observe` alone, taken with no acceptance and no warning
    ([observe-only](unsafe.md)). A system mod is accepted and granted what it lists.
  - `build`: as `build-state` gives it.
  - `sha256`, `source`, `pinned`, `update`, `held`, `beta`, `path`: the profile's entry, as the mod operations'
    `installed` has them (`null` for a mod the profile has no entry of). `pinned` is the version it is pinned at, and
    a pinned mod's `update` is `null`. `update` is the newest release that loads here and is newer than the one
    installed; `held` a newer one that does not load, and why ([held back](#the-results-a-launcher-reads)).
- `resolve`: `{"format", "game", "switched", "order", "off", "needs"}`. `switched`: `--on` and `--off` as
  `[{"id", "on"}]` (`[]` without them); a mod the profile has no entry of is read as if it had `{"id", "on"}`. `order`: the ids that load, in load order. `off`: each mod
  that is on and does not load, `{"id", "reason", "other", "text"}`: the resolver's reason (`not-installed`,
  `version-not-installed`, `api`, `longshot`, `dependency-missing`, `dependency-disabled`, `dependency-failed`,
  `dependency-version`, `incompatible`, `claim`, `cycle`, `campaign`) or the loader's own (`broken`: its `mod.toml` is refused or
  two copies claim its id; `held`: its code waits for its warning or a build, or the build left it out); `other` the mod, feature or claim it
  names; `text` the Mods tab's words. `needs`: by id, for each mod that is on, its dependencies on other mods,
  `[{"dep": {"kind", "id", "range"}, "state", "have"}]`, `state` `loads`, `wrong-version`, `missing`, `off` or
  `wont-load` (on, and does not load itself), `have` the version that loads, else the newest there.
- `build-state`: `{"format", "game", "rebuild", "mods"}`. `rebuild`: the mods that are on whose code waits for a build
  (the Mods tab's Restart to apply). `mods`: each mod with code, ExeFS patches or code modules, `{"id", "on", "code",
  "held", "needs_build", "exefs", "modules"}`: `code` `none`, `system`, `asks`, `waits` (accepted, not in the build as
  it is now), `left` (the build left it out: `held` says why) or `built`; `exefs` `{"files", "built", "waiting",
  "other", "bad", "note"}` or `null`; `modules` `[{"file", "state", "note"}]`, `state` `built`, `waits` or `left`;
  `needs_build` a build would change what it has in the game.
- `settings`: `{"format", "id", "version", "settings", "changed"}`, `changed` the keys `--set` and `--reset` gave. Each
  setting: `{"id", "type", "label", "help", "default", "store", "scope", "restart", "place", "presetExempt",
  "shownIf", "lockedBy", "presetValues", "hints", "defaultText", "secret", "group", "developer", "experimental", "heading", "readOnly", "value", "text", "is_default",
  "editable"}` and its type's own (`options`;
  `min`, `max`, `step`, `unit`, `displayScale`; `maxLength`). A slider's or a number's `min`, `max`, `step`, `default` and
  `value` are unscaled; its `text` is the value times its `displayScale` (`null`: none), with its `unit`, as the menu's row shows it, except at its default when the setting has a `defaultText`, which the row shows instead. `store` is `options` (a line of the player's settings file: the profile's
  `settings/settings.toml`, under the mod's id), `run`, or its scope's (`global`, `profile`, `save`: the mod's settings store in the game's user
  folder); `place` is `{"tab", "section", "after", "before", "order"}` or `null`; `presetValues` is `{"setting", "values"}` (`values` each
  option's label it names and the value under it; [Set by a preset](settings.md#set-by-a-preset)) or `null`, and
  `presetChanged` is `true` on a preset's row whose option chosen fills in a row that now differs from it; `group`
  is the tab the row goes in on
  a launcher's page and `heading` its heading there, or `null`, and `developer`, `experimental` and `readOnly` are `true`
  or `false` (a `readOnly` row is not `editable`, and its `--set` is refused; so is a `button`'s, whose `value` is `null`:
  it is pressed in the game) ([A launcher's
  layout](settings.md#a-launchers-layout)). A choice setting's `value` is
  the index of its option (0 for the first), and `text` is that option's label, read-only; every other setting's `text`
  is its value as the menu shows it (a slider's or a number's at its default aside, as above). A `--set` value is JSON (`true`, `3`, `"#ff0000"`, `{"key": "F1", "pad": null}`),
  else text; a choice takes the same form as its `value`, the option's index (`--set mode=1`), never its label (a preset's `--set` fills its rows in, as the game's does: [Set by a preset](settings.md#set-by-a-preset)). Refused: `bad_args` (not one of its values), `not_found`,
  `refused` (a setting of scope `save` follows the save slot; one of `store` `run` lives for a run alone; a `readOnly`
  one is the mod's to write), and
  `game_running` while the game plays the profile: the game's own Mods tab and Insert menu edit its settings live,
  holding them in memory and writing them over a change made beside it, so a running game's settings are changed
  there. `--user DIR`: the game's user folder (default the one the game chooses: `%APPDATA%\Longshot`,
  `$XDG_DATA_HOME/longshot` or `~/.local/share/longshot`).

## serve

```text
Longshot.exe mod serve
```

The mod operations as JSON lines on stdin and stdout, for a launcher that keeps one builder open: `{"id": N, "op":
"...", "args": {...}}` in, `{"id": N, "ok": true, "result": ...}` or `{"id": N, "ok": false, "code", "text"}` out, and
the events (`progress`, `done`, `profile_changed`) as they come. The protocol is [the mod
operations](https://git.magicbean.dev/MagicBeanDev/Longshot/src/branch/main/docs/dev/reference/mod-ops.md).

## where and doctor

```text
Longshot.exe mod where [--socket ADDR]
Longshot.exe mod doctor [--socket ADDR]
```

`where` says where the builder keeps what a mod author looks for: the profile and its `mods/`, the game input, the
built game, its program and its log (`logs/longshot_log.txt`), the cache and the store, the control bridge's address,
and whether a game answers there. Result: `{"profile", "profile_mods", "game_input", "game", "exe", "log", "cache",
"store", "bridge", "running"}` (`running`: the bridge's `status`, or `null`).

`doctor` says the same as checks, each with what to do: the built game and a profile are needed (exit 1 when one is
missing); a running game is a note. Its result adds `"checks": [{"what", "ok", "fix"}]`.

## The running game

<!-- the running game's commands -->
```text
Longshot.exe mod status
Longshot.exe mod log [id] [--lines N] [--follow]
Longshot.exe mod reload [id]
Longshot.exe mod restart [id] [--timeout S]
Longshot.exe mod relaunch [--timeout S]
Longshot.exe mod eval <code> | -f FILE [--id ID] [--timeout S]
Longshot.exe mod shot [PATH] [--after FRAME] [--timeout S]
Longshot.exe mod press <BUTTONS> [--frames N] [--at N] [--player N] [--exclusive | --no-exclusive] [--no-wait] [--timeout S]
Longshot.exe mod stick <L|R> <X> <Y> [the same options]
Longshot.exe mod sequence <SCRIPT|FILE> [--units frames|hos] [the same options]
Longshot.exe mod release [--all]
Longshot.exe mod wait <EVENT> [--frames N] [--frame N] [--state S] [--map NAME] [--timeout S]
Longshot.exe mod teleport [INDEX|MAP] [--arrive S] [--no-wait] [--timeout S]
Longshot.exe mod age [child|adult] [--arrive S] [--no-wait] [--timeout S]
Longshot.exe mod option get [NAME] | option set NAME VALUE
Longshot.exe mod saves
Longshot.exe mod slots [--thumbs DIR]
Longshot.exe mod watch [--events LIST] [--every N] [--log TEXT] [--flags LIST] [--changes] [--count N]
Longshot.exe mod mem read ADDR SIZE [--format hex|base64|u8|u16|u32|u64|f32] | mem write ADDR HEX
Longshot.exe mod quit
Longshot.exe mod raw <JSON> [--timeout S]
```

These talk to the game [`run`](#run) started, over its control bridge (a local socket the builder listens on for the
game; [the protocol](https://git.magicbean.dev/MagicBeanDev/Longshot/src/branch/main/docs/dev/reference/control-bridge.md)).
They are the bridge's one command line: the developers' `scripts/longshot_ctl.py` hands its commands to these (the
builder of its run, else on Linux the one listening at the socket, else `LONGSHOT_BUILD`'s, else `longshot-builder` on
`PATH`). Each takes
`--socket ADDR` for another game's bridge (default `HOS_CONTROL`, else `run`'s own). A mod's `id` is the one given, else
the `mod.toml` of `--mod DIR`, else of the folder you are in. With nothing answering they fail with `no_game`; a refusal
of the game keeps its code (`refused`, `busy`, `timeout`...) as `--output json`'s `error.code`. `mod help` lists them.

| Command | What it does |
|---|---|
| `status` | The game (frame, frame rate, state, window, map, version, its snapshot) and each mod's state, faults and last fault, and a question of a mod's that waits for the player |
| `log` | A mod's last lines (50, `--lines`); `--follow` prints the new ones as they come until the game closes |
| `reload` | A folder mod loaded again, at the game's next frame (the game does it by itself when a file changes); it keeps its `dev.keep` values |
| `restart` | A folder mod started again from its entry, in a new runtime (its `dev.keep` values gone) |
| `relaunch` | The game itself started again by its builder (it reads `mod.toml` again); waits until the game started again answers (`--timeout`, 120 s) |
| `eval` | Code run in the mod's own runtime, with its grants and budgets, as a module whose imports are the mod's; its default export printed as JSON, then its log lines and its error. Only with `run --eval`, for a folder mod that is no system mod and is granted nothing of the unsafe tier |
| `shot` | A PNG of the next present (or the first after `--after`): at `PATH`, else in `shots/` beside the socket. The game writes it in its own `temp/` under a name of the command's, which moves it |
| `press`, `stick`, `sequence` | Buttons (`"A"`, `"A+B"`, `"ZL+LUP"`) or a stick (x and y from -1 to 1) held for N frames (8), from `--at` frames on; or steps: `HOS_INPUT_SCRIPT`'s text (`0:A/8,60:A/8`, in seconds and milliseconds with `--units hos`), or a file of it or of JSON steps (`[{"buttons": "A", "at": 0, "frames": 8}]`). `--exclusive` leaves the player's own devices out meanwhile; `--no-wait` answers once queued |
| `release` | This client's queued inputs let go; `--all`, everyone's |
| `wait` | Until an event: `in_play`, `present` (`--frames`), `frame` (`--frame`), `state` (`--state boot\|intro\|menu\|loading\|play`), `loading_start`, `loading_end`, `change`, `map` (`--map`); `--timeout` 60 s |
| `teleport`, `age` | The debug teleport to a destination's index or map (none: the destinations), the Debug tab's Switch age (none: the other age); `--arrive S` then waits for the map (`age`: the reload's end) |
| `option` | The Insert menu's settings: all, one, or one set (`VALUE` a number, `on` or `off`) |
| `saves`, `slots` | The save folder the game uses; its slots (`*` the newest, Continue's), `--thumbs` writing their pictures as `slot_NN.jpg` |
| `watch` | Events as they come (`present`, `state`, `log` with `--log TEXT`, `map`, `game` with `--flags` and `--changes`), every `--every` presents, `--count` of them; with `--output json` one JSON line each |
| `mem` | Guest memory read or written (the game started with `HOS_CONTROL_MEM=ro` or `rw`) |
| `quit` | The game closed |
| `raw` | One request of the bridge's protocol (`'{"cmd": "status"}'`), its reply printed |

Result: the bridge's reply (`status`: its reply with `mods`, the mods' reply, beside its own fields; `shot`: `path` is
where the picture is, `game_path` where the game wrote it; `slots`: the slots).

## allow

```text
Longshot.exe mod allow [id] [--grant PERMISSION]...
```

A mod of the profile trusted as the game's Mods tab asks it: the builder's own window shows the mod (its version,
source, content and code hashes, code files and permissions), and **only the player's Accept** writes anything. Its
code is accepted and the unsafe tier its `mod.toml` requires granted; each `--grant` is one more permission it
declares, granted on Accept too. A coding agent cannot answer the window. Exit 1 when the player declines. Result:
`{"accepted"}`.

A launcher that asked the player in its own prompt passes `--yes --sha256 <content hash shown>` and names every
permission it showed (`--permissions a,b`): no window, and of the unsafe tier only the ones named are granted (`exefs` with
the code it goes with). One the mod requires and the launcher left out is the result's `"missing"`, and the game still asks
for it. A network permission the mod requires, once named, is confirmed for a game in the sandbox too.

## What the builder's tools do not do yet

The game binary's old `longshot mod` (and Node's `longshot-mod` before it) had commands the builder has not taken over:
`lint` (part of `check`). `longshot mod ...` on the game's exe now says to use `Longshot.exe mod`.
