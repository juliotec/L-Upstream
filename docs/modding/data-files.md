# A mod's own files: JSON modules and `longshot/files`

A mod can keep data beside its scripts: a table of values, names, a level layout, a binary file it parses itself. It
reads them in two ways:

- **a JSON module**, for a JSON file it needs from the start: `import table from "./data/table.json" with { type: "json"
  }`, read as its scripts are, before its entry runs;
- **`longshot/files`**, for any file of its folder at run time: as text, as bytes or as JSON, and the list of what it
  has.

Both read only the mod's own folder (a packaged mod's from its package), read-only, and need no permission: the files
are the mod's. A mod that declares [`anchor`](manifest.md#every-field) in its manifest instead reads `longshot/files` calls
from a folder of the campaign it is a submod of ([campaigns.md](campaigns.md#data-in-the-campaigns-folder)); JSON
modules are always its own. [`map-journal`](examples/map-journal) imports its table of flags from
[`data/watch.json`](examples/map-journal/data/watch.json). [The reference](reference.md#longshotfiles) has
every member; files in a mod's `romfs` are another thing, the game's files a mod replaces
([Files in a mod](files.md)).

## JSON modules

```ts
import log from "longshot/log";
import items from "../data/items.json" with { type: "json" };   // in src/main.ts: the mod's data/items.json

for (const item of items.rewards) log.info(`${item.name}: ${item.price} rupees`);
```

- The `with { type: "json" }` is needed, as in a browser and in Node: a `.json` file imported without it is refused,
  and so is the attribute on any other file, or any other attribute.
- The default export is the file's value, parsed once when the mod starts. Two modules that import the same file get
  the same value (change it in one, the other sees it). A hot reload reads the file again.
- The file is strict JSON ([below](#json)), at most 4 MB, by the path rules of every file of the mod's.
- In TypeScript, `"resolveJsonModule": true` in `tsconfig.json` types the value from the file (the examples' and
  [the guide's settings](scripting.md#typescript-settings) have it): `items.rewards[0].price` is a `number`, and a
  name the file does not have is a type error.
- A JSON module works in the mod's entry, its other modules, a [worker](workers.md) and the
  [content module](content.md).

## `longshot/files`

```ts
import files from "longshot/files";

const names = await files.text("data/names.txt");           // a string (UTF-8)
const level = await files.json("levels/forest.json");       // a value
const heights = new Uint8Array(await files.bytes("data/heights.dat"));   // an ArrayBuffer
const levels = files.list("levels");                        // ["levels/cave.json", "levels/forest.json"]
if (files.exists("data/extra.json")) { /* ... */ }
const size = files.size("data/heights.dat");                // bytes, or null when there is no such file
```

| Member | Returns | Where |
|---|---|---|
| `text(path)` | `Promise<string>`: the file as UTF-8 text | the mod's script |
| `bytes(path)` | `Promise<ArrayBuffer>`: its bytes, a frozen `ArrayBuffer` of the mod's (`new Uint8Array(buffer)` reads it) | the mod's script |
| `json(path)` | `Promise<Value>`: its value, a fresh copy at each read; for a file of [at most 262,144 bytes](#json) | the mod's script |
| `textSync(path)`, `bytesSync(path)` | the same, read at the call | a worker, the content module |
| `list(folder)` | `string[]`: the files under the folder and the folders below it, [12 deep](#limits-and-errors) (`""` for the whole mod) | everywhere |
| `exists(path)` | `boolean`: whether the mod has that file (a folder is not one) | everywhere |
| `size(path)` | `number \| null`: its size in bytes | everywhere |
| `campaign()` | `string \| null`: the id of the campaign this mod serves in this run ([Which campaign](#which-campaign)) | everywhere |

**In the mod's script a read is a Promise.** The file is read on a thread of the host's, never the game's, so a read
costs the game's frame nothing; the Promise settles at a later frame (the next, for a small file), and the code after
the `await` runs then, at a serial point, as the rest of the mod's code does. Read what you need once, at the start,
and keep it.

**A worker and the content module read at the call** (`textSync`, `bytesSync`): they run off the game's thread
already, and the content module runs once, while the game starts, with no frames for a Promise to settle in. The
mod's own script has no sync read: it would hold the game's frame while the disk answers (`textSync` there is
`ContextError`). `json` has no sync form: a worker or the content module imports its JSON, or parses `textSync`'s text
with `JSON.parse`.

**`list`, `exists` and `size`** look at the folder at the call, in every context: a few calls to the system, no read.
`list` gives paths relative to the mod's folder, as the reads take them, `/` between folders, sorted by their bytes
(`"B.json"` before `"a.json"`); it walks the folder at each call, so list once and keep the list.

**Nothing is kept.** Each read is the file as it is on disk at that moment: edit a file while the game runs and the
next read has the change. A changed file of a script mod's folder also [reloads the mod](dev.md) (its JSON modules are
read again then).

### Which campaign

`files.campaign()` is the id of the campaign this mod serves in this run, or `null`. It exists for a mod written once
and used by several campaigns, above all a system mod installed alone: it learns which story it plays for (and can
name that campaign's save flags, its log lines, its own data) without a campaign's id in its code. The campaign is the
one played when it is this mod or brings it, through its dependencies, any of [a campaign's three
ways](campaigns.md#a-campaigns-mods-its-packs-a-reused-packs-its-own): its pack's mods, a reused pack's, its inline
submods, and a frozen copy (which answers the campaign's id, never its copy's key). A mod the played campaign does not
reach answers `null`, as every mod does when no campaign is played. It is the rule an [`anchor`](campaigns.md)
folder follows: an anchored mod reads the folder of that same campaign. No permission. In `mod test` the fake game's
campaign answers it: the tested mod when it is one, else one added beside it (`game.addMod`).

## Paths

A path is the one `audio.load` takes, relative to the mod's folder with `/` between folders: `data/names.txt`, not
`./data/names.txt` or `/data/names.txt`. Refused with `ArgumentError`, before anything is read:

- an absolute path (`/x`), a drive letter or any `:` (`C:/x`, a Windows stream), a `\`;
- an empty, `.` or `..` part (`data/../x`): a path never leaves the mod's folder;
- a part that starts with `.` (`.env`, `.git/config`) or is `node_modules`: the author's, which
  [`Longshot.exe mod pack`](tools.md#pack) never puts in a package. A mod that read them would work in its folder and
  fail once packed, and a `.` file is where secrets live;
- a control character or one of `< > " | ? *`, which no system's file name holds; more than 511 bytes, or not UTF-8.

Then, as the file is looked for (`NotFoundError` when it fails):

- **no link**, on the way or at the end: a folder or file that is a symbolic link (or a Windows junction) is not
  followed, so a link cannot reach out of the mod's folder;
- **the case is the disk's**: `Data/names.txt` does not find `data/names.txt`, on Windows too, where the system would
  (each part is matched against the folder's own name). A mod that works on one system works on the others;
- a folder where a file is asked for is not found either.

Everything else of the mod's folder is the mod's own and can be read: its scripts, `mod.toml`, its sounds, `native/`
and its build. `list` leaves out what a read refuses (`.` names, `node_modules`, links).

## JSON

`json()` and JSON modules take strict JSON (RFC 8259), as `JSON.parse` does, with three more refusals, so a file reads
the same everywhere:

- no byte order mark (some Windows editors write one: save as "UTF-8", not "UTF-8 with BOM");
- no string with a lone surrogate (`"\ud800"`), which has no UTF-8 form;
- at most 255 arrays and objects inside each other for a JSON module, 64 for `json()`.

No comments and no trailing commas: JSON has neither. A file that is not JSON is `ArgumentError` for `json()` and a
`SyntaxError` naming the file for a JSON module (the mod does not start).

**`json()` takes a file of at most 262,144 bytes**, its spaces and line ends included: what it gives is one of the API's
[values](reference.md#values), with their limits. A larger file, or one more than 64 deep, is `ArgumentError`. For a
larger one, up to the 4 MB of every read, import it as a [JSON module](#json-modules), or parse its text
yourself:

```ts
const map = JSON.parse(await files.text("data/map.json"));   // up to 4 MB
```

## Limits and errors

| What | Limit | Past it |
|---|---|---|
| A file read (`text`, `bytes`, `json`, a JSON module, the sync reads) | 4 MB | `LimitError` (a JSON module: the mod does not start) |
| `json`'s file, under those 4 MB | 262,144 bytes, 64 arrays and objects deep | `ArgumentError`: [import it, or parse its text](#json) |
| The mod's reads waiting at once | 16 MB | `LimitError` at the call: await some first |
| The mod's Promises of the API waiting at once, its reads among them | 256 | `LimitError` at the call |
| `list`'s files | 4,096 | `LimitError`: list a folder inside |
| `list`'s folders inside each other, below the one listed | 12 | no error: the files deeper down are left out |
| A path | 511 bytes | `ArgumentError` |

| Error | When |
|---|---|
| `ArgumentError` | the path breaks a [rule above](#paths) (thrown at the call); `text` of a file that is not UTF-8; `json` of one that is not [JSON](#json), or is past `json`'s own [limit](#limits-and-errors) |
| `NotFoundError` | no such file (or a folder, a link, a name in another case); `list` of a folder the mod does not have |
| `LimitError` | a read of a file over 4 MB; `text`, `bytes` or `json` while too many reads wait; `list` of a folder with more than 4,096 files |
| `ContextError` | `text`, `bytes` or `json` in a worker or the content module; `textSync` or `bytesSync` in the mod's script |

A missing file, one over a size or depth limit, one that is not UTF-8 or not JSON reject the Promise; a bad path and a
full queue throw at the call. In an `async` function a `try` around the `await` catches both:

```ts
import { NotFoundError } from "longshot";

try {
  table = await files.json("data/table.json");
} catch (e) {
  if (!(e instanceof NotFoundError)) throw e;
  table = DEFAULTS;
}
```

## Packages, lint and tests

A packaged mod (`.lsmod`) is unpacked whole before it starts ([packages](packages.md)), and its files are read from
there, as its modules are: the same paths, the same rules. [`Longshot.exe mod pack`](tools.md#pack) puts in every file of
the mod's folder but the author's (tests, `node_modules`, `.` files, the npm and TypeScript files): keep data in a folder
of its own, `data/`, and it ships.

[`Longshot.exe mod check`](tools.md#check) reads the source for what would fail: a JSON import without `with { type: "json"
}`, or of a file that is missing, not JSON or left out of the package; and each `files.text`, `bytes`, `json`, sync
read or `list` written with a literal path (`files.text("data/names.txt")`) that breaks a path rule, names no file (or
folder), is over 4 MB (for `json`, past its own [limit](#limits-and-errors)), is not UTF-8 or JSON for `text` and
`json`, or that the package leaves out. A path built at run time is not checked, and `list`'s files are not counted: a
folder with more than 4,096 passes here, and `list` throws `LimitError` when the mod runs. The rule that no game file
ships still holds: a file of the game's kind outside `romfs/` (a `.bin`, a `.byml`, a SARC...) is refused, so name your
own binary data otherwise (`.dat`). A Blender file (`.blend`) of yours is fine, saved with Compress or not.

In [the fake game](scripting.md#testing-with-the-fake-game) a mod reads its own folder by the same rules, limits and
messages; its reads settle at the next frame, and the 16 MB is that of the reads of one frame.

## What a game run confirms

The checks are game-free (the fake game's disk is `game/crates/modtool/src/testing_game/disk.rs`, over the API's own
reads). A game run confirms the rest: a read settled in play, a JSON module of a
packaged mod in the profile's mods folder, a changed file read fresh while the game runs, and Windows' rules (a junction refused,
a name in another case not found).
