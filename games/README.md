# games/: the games Longshot runs

Longshot is three layers. Each knows only the ones under it.

| Layer | Folders | What it knows |
|---|---|---|
| Base | `builder/`, `host/`, `gpu/` | The Switch 2: reading a dump, lifting its code, the system calls, NVN2 to Vulkan |
| Game side | `game/` | What every game gets: the menu, mods and their API, settings, input |
| Games | `games/<id>/` | One game |

A game's folder is its **package**: `game.toml`, read by the crate here (`games`) for the builder and for the running
game. The package is chosen by the game's build id; a game with none runs with the base alone
(`generic`), and a player's build of it needs `--allow-unsupported`.

| Key | What it is |
|---|---|
| `id`, `name` | The package's folder's name; the game's name |
| `default` | `true` in one package: the game whose mods, settings and texts the tree's are, taken by the tools and tests when no game runs |
| `title` | The program id in the game's `main.npdm`, 16 lower-case hex digits: tells another build of this game (refused: the package is not made for it) from a game with no package (built with the base alone) |
| `builds` | The builds it is made for: `main`'s build ids |
| `dump_size` | How a whole dump's size tells it from a damaged one, as words for a player whose dump has damaged files |
| `finish` | The builder's finish steps this game's files have what it takes for: `shader-list`, `pipelines` |
| `[banner]` | The picture `longshot-builder steam-art` makes: `movie`, a file of its RomFS; `frame`, a keyframe of it; `top`, the first row of the band taken from the frame |
| `[[needs]]` | What its RomFS must hold: one of `file`'s names, or one of `folder`'s |
| `[own]` | What is this game's and shows only in the games that list it: `settings` (`system/<mod>:<id>`), of [every game's mods](../game/mods); `pages`, tabs and pages of the Insert menu ([`layout.ts`](../game/mods/menu/src/layout.ts)) |
| `[switches]` | Switches (`gpu/vk/switches.def`) this game needs another value of. The builder gives them to the game under the player's own: the environment and `longshot_env.txt` go first |

Beside `game.toml` a package may have, each found by its folder:

| File | What it is |
|---|---|
| `sites.toml` | The game's hook sites, named locations and data rules' values, in the [site tables](../docs/dev/reference/hooks.md)' format, placed in its builds alone |
| `shaders.txt` | Its shader programs the renderer does something for, each with its [role](../docs/dev/reference/game-shaders.md): the game's own upscaler, flowing water, a program one driver builds wrongly |
| `mods/<name>/` | The game's own [system mods](../docs/modding/system-mods.md), as in [`game/mods/`](../game/mods). They load in no other game, and a name is one mod's in the whole tree |
| `texts.toml` | The strings of its text archives that name the console, and their wording for a PC ([how each is told](../builder/crates/build-assets/src/texts.rs)) |
| `modapi/schema/` | The game's [own part of the mod API](../docs/modding/api-schema.md#a-games-own-part): modules no other game has, their code in `src/` |
| `guest.profile.xz` | Its [guest profile](../docs/dev/reference/builder.md): how often its functions ran, which its builds compile with. None: compiled without one |
| `pipeline_states/` | The [pipeline state lists](../docs/dev/reference/pipeline-states.md) its builds ship, prepared at the first start (with the finish step `pipelines`) |
| `saves/<name>/`, `routes/` | Saves and input recordings of the tools and tests ([the rules](../CONTRIBUTING.md)). No release carries them |
| `tools/play.toml` | How the developer tools play it (below). No release carries `tools/` |
| `tools/tour.py` | The [pipeline tour](../docs/dev/reference/pipeline-states.md#the-pipeline-tour)'s route through it: where it goes, and what it does there |
| `src/lib.rs` | The game's own code: a module of [`game-code`](../game/crates/game-code/README.md), its `CODE` naming what runs at its sites, at the start, at each present and at each read of the controller, the parts of the mod API it implements ([`game-api`](../game/crates/game-api/README.md)), and the services of its own part |
| `crates/<name>/` | Crates of its own, for a game whose code is more than `src/` holds: members of the workspace |
| `prompts/` | Its [button prompts](../builder/crates/game-prompts/README.md) for other controllers: `src/lib.rs`, a module of `game-prompts`, its `PROMPTS` naming the game's icon font and what else of its files shows buttons; `faces/`, the pictures of controllers drawn by hand. None: the game keeps its own icons |

The developer tools name no game: `scripts/devtools/games.py` finds the package of the game folder a tool runs, by its
build, and the default one when no folder says. `tools/play.toml` has what they need of a game, each key when a tool
that reads it is wanted. With none of them, `dev.py smoke` still checks that the game starts, draws and opens the menu.

| Key | What it is | Who reads it |
|---|---|---|
| `save` | The save of `saves/` a run starts from | every tool that plays |
| `skip_title` | The setting that goes straight into that save, `system/<mod>:<setting>=<value>` | every tool that plays |
| `[ab.scenes.<name>]` | A place to measure: `about`, `age` and, when it is not where the save loads, `to` (a destination of the Debug tab's teleport) and `hour` | [`dev.py ab`](../docs/dev/developing.md#measure-a-change) |
| `[ab]` | `scene`: the one measured when none is named; `release_scenes`: those of a release's benchmark | `dev.py ab`, `release_bench.py` |
| `memtour` | The destinations of the memory tour, by number | `memtour.py` |
| `[parity]` | The [parity gates](../docs/dev/reference/parity-gates.md)' scenario: `version`, `steps` | `parity_gates.py` |

**Adding a game** ([the whole way, from its dump](../docs/dev/porting-a-game.md)): copy
[the template](../docs/dev/game-template) here, fill it in, and check it with `longshot-builder dev package games/<id>`.
Nothing else in the tree changes, so a package can be kept outside it and put in `games/` for a build. No game files, and nothing made from them, go in it
([the rule](../CONTRIBUTING.md#the-rule-with-no-exceptions)).
