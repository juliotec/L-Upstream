# games/: the games Longshot runs

Longshot is three layers. Each knows only the ones under it.

| Layer | Folders | What it knows |
|---|---|---|
| Base | `builder/`, `host/`, `gpu/` | The Switch 2: reading a dump, lifting its code, the system calls, NVN2 to Vulkan |
| Game side | `game/` | What every game gets: the menu, mods and their API, settings, input |
| Games | `games/<id>/` | One game |

A game's folder is its **package**: `game.toml`, read by the crate here (`games`) for the builder and for the running
game. The package is chosen by the game's build id; a game with none runs with the base alone (`generic`), and a player's
build of it needs `--allow-unsupported`. The builder and the menu then say Longshot does not support it yet, and the menu
shows only the settings that work in any game
([what it lacks](../docs/dev/porting-a-game.md#2-see-what-longshot-lacks-for-it)).

| Key | What it is |
|---|---|
| `id`, `name` | The package's folder's name; the game's name |
| `default` | `true` in one package: the game whose mods, settings and texts the tree's are, taken by the tools and tests when no game runs |
| `title` | The program id in the game's `main.npdm`, 16 lower-case hex digits: tells another version of this game from a game with no package. Longshot builds either only when the player says so, with the base alone |
| `builds` | The builds it is made for: `main`'s build ids. A new one goes after the others: the first has the game folder with no build in its name |
| `versions`, `updates` | Each build's version, in the order of `builds`: as the console shows it (`1.2.0`), and its update number in a dump (0 with no update, `131072` for `v131072`). A player with another version is told which one to use, and how to get it |
| `dump_size` | How a whole dump's size tells it from a damaged one, as words for a player whose dump has damaged files |
| `finish` | The builder's finish steps this game's files have what it takes for: `shader-list`, `pipelines`. None: `pipelines`, which every game has |
| `[[programs]]` | For `shader-list`: where the shader programs its pipeline lists name are, in the order they are looked for (first the places that hold the most). `kind`: `modules` (the game's own code), `folder` (a RomFS `folder` of Nintendo's archives), `lz4-zip` (`file`), `linkdata` (`file`, `index`), `idrk` (`folder`, and the entry `types` that hold programs). The step then keeps [the named programs alone](../docs/dev/reference/shader-preparation.md#the-shader-list). None: every program in the default package's folders |
| `players` | How many players it takes on one screen, a controller each (1 to 8). None: 1, every controller is player 1's. A game with no package takes what its calls say |
| `saves` | How a launcher shows its saves: `slots`, one by one, where it knows their format. None: `whole`, as one |
| `gamebanana` | Its id on GameBanana, for a game whose mods the builder offers from there. None: GameBanana is not offered in its profiles |
| `[banner]` | The picture `longshot-builder steam-art` makes: `movie`, a file of its RomFS; `frame`, a keyframe of it; `top`, the first row of the band taken from the frame |
| `[[needs]]` | What its RomFS must hold: one of `file`'s names, or one of `folder`'s |
| `[own]` | What is this game's and shows only in the games that list it: `settings` (`system/<mod>:<id>`), of [every game's mods](../game/mods); `pages`, tabs and pages of the Insert menu ([`layout.ts`](../game/mods/menu/src/layout.ts)) |
| `without` | Settings of every game's mods that do nothing in this game (`system/<mod>:<id>`): its menu leaves them out, and they stay at their defaults |
| `[names]` | Names of its own for settings of every game's mods, by `system/<mod>:<id>`: what each button does in this game, for the Bindings page's rows (`"system/controls:bind_a" = "A: Accelerate"`). A row without one keeps its mod's |
| `[rows]` | What a row of theirs says otherwise in this game, by the same names: its `help`, a choice's `options`, and `hide-when` in place of its own `hideWhen`. Its value and how it is saved stay (`[rows."system/controls:motion_style"]`) |
| `[keys]` | Default keys of its own, by the control's name in the settings file: one or two [key names](../docs/modding/settings.md) (`r = ["R", "MouseLeft"]`). The other controls keep every game's |
| `[switches]` | Switches (`gpu/vk/switches.def`) this game needs another value of. The builder gives them to the game under the player's own: the environment and `longshot_env.txt` go first |

`id`, `name`, `title`, `builds`, `versions` and `updates` are the whole of what a package must have. Beside `game.toml` it may
have, each optional and found by its folder:

| File | What it is |
|---|---|
| `sites.toml` | The game's hook sites, named locations and data rules' values, in the [site tables](../docs/dev/reference/hooks.md)' format, placed in its builds alone |
| `shaders.txt` | Its shader programs the renderer does something for, each with its [role](../docs/dev/reference/game-shaders.md): the game's own upscaler, flowing water, a program one driver builds wrongly |
| `mods/<name>/` | The game's own [system mods](../docs/modding/system-mods.md), as in [`game/mods/`](../game/mods). They load in no other game, and a name is one mod's in the whole tree |
| `texts.toml` | The strings of its text archives that name the console, and their wording for a PC ([how each is told](../builder/crates/build-assets/src/texts.rs)). None: they go on naming it |
| `modapi/schema/` | The game's [own part of the mod API](../docs/modding/api-schema.md#a-games-own-part): modules no other game has, their code in `src/` |
| `guest.profile.xz` | Its [guest profile](../docs/dev/reference/builder.md): how often its functions ran, which its builds compile with. None: compiled without one |
| `pipeline_states/` | The [pipeline state lists](../docs/dev/reference/pipeline-states.md) its builds ship, prepared at the first start (with the finish step `pipelines`) |
| `saves/<name>/`, `routes/` | Saves and input recordings of the tools and tests ([the rules](../CONTRIBUTING.md)). No release carries them |
| `tools/play.toml` | How the developer tools play it (below). No release carries `tools/` |
| `tools/tour.py` | The [pipeline tour](../docs/dev/reference/pipeline-states.md#the-pipeline-tour)'s route through it: where it goes, and what it does there. None: the game has no tour |
| `src/lib.rs` | The game's own code: a module of [`game-code`](../game/crates/game-code/README.md), its `CODE` naming what runs at its sites, at the start, at each present and at each read of the controller, the parts of the mod API it implements ([`game-api`](../game/crates/game-api/README.md)), and the services of its own part |
| `crates/<name>/` | Crates of its own, for a game whose code is more than `src/` holds: members of the workspace |
| `prompts/` | Its [button prompts](../builder/crates/game-prompts/README.md) for other controllers: `src/lib.rs`, a module of `game-prompts`, its `PROMPTS` making the game's icon font, the pictures it draws buttons from and what else of its files shows buttons; `faces/`, pictures drawn by hand for this game alone. None: the game keeps its own icons |
| `renderer/` | The game's [own rendering](../docs/dev/reference/game-renderer.md): Rust and shaders that stand in for some of its passes, or add to them |

The developer tools name no game: `scripts/devtools/games.py` finds the package of the game folder a tool runs, by its
build, and the default one when no folder says. `tools/play.toml` has what they need of a game, each key when a tool
that reads it is wanted. With none of them, `dev.py smoke` still checks that the game starts, draws and opens the menu.

| Key | What it is | Who reads it |
|---|---|---|
| `save` | The save of `saves/` a run starts from | every tool that plays |
| `skip_title` | The setting that goes straight into that save, `system/<mod>:<setting>=<value>` | every tool that plays |
| `look` | The places pictured when none is named, in their order | [`dev.py look`](../docs/dev/developing.md#look-at-a-game) |
| `[places.<name>]` | A place reached by playing: `about`, `steps` (below) and, when it goes on from another, `from`; `save = true` when it starts from `save` (the first place of a way says it; it begins at the title all the same). `play`, where the player plays, is `dev.py smoke`'s too when there is no `save` | `dev.py look`, `dev.py smoke` |
| `[first_start]` | `about` and `steps`: what a new player goes through once, when it is too long for every run. Its profile is kept in the development folder and each run gets a copy | `dev.py look`, `dev.py smoke` |
| `[ab.scenes.<name>]` | A place to measure: `about`, `age` and, when it is not where the save loads, `to` (a destination of the Debug tab's teleport) and `hour` | [`dev.py ab`](../docs/dev/developing.md#measure-a-change) |
| `[ab]` | `scene`: the one measured when none is named; `release_scenes`: those of a release's benchmark | `dev.py ab`, `release_bench.py` |
| `memtour` | The destinations of the memory tour, by number | `memtour.py` |
| `[parity]` | The [parity gates](../docs/dev/reference/parity-gates.md)' scenario: `version`, `steps` | `parity_gates.py` |

A place's steps, one string each, `dev.py look --steps` too:

| Step | What it does |
|---|---|
| `A`, `L+R 0.5`, `2:A` | Holds buttons, by [the bridge](../docs/dev/reference/control-bridge.md)'s names, for 0.2 s or the seconds said, as player 1 or the one in front, then waits a second |
| `stick L 0 1 2.5` | Holds a stick at x, y (-1 to 1) for so many seconds |
| `wait 3`, `wait in_play` | Waits seconds, or until the player has control (a game whose package says when) |
| `A until 5 10 20 8 #ff8000`, `until ...` | Presses the button every two seconds (or only waits) until the mean colour of that part of the picture is near the one said: x, y, width and height in hundredths of its middle 16:9; a number after it is how near (24 of 255). Better than a long `wait` where a load takes as long as the PC does. Gives up after 90 s |
| `pads 2` | So many controllers |
| `menu insert` | A key for the Insert menu |
| `{ cmd = "...", ... }` | Any other request of the bridge |

**Adding a game** ([the whole way, from its dump](../docs/dev/porting-a-game.md)): copy the `game.toml` of
[the template](../docs/dev/game-template) here, fill it in, and check it with `longshot-builder dev package games/<id>`.
Nothing else in the tree changes (only a Rust crate, in `crates/` or of a system mod, is listed in the workspace too:
[adding a system mod](../docs/modding/system-mods.md)), so a package can be kept outside it and put in `games/` for a build. No game files, and nothing made from them, go in it
([the rule](../CONTRIBUTING.md#the-rule-with-no-exceptions)).
