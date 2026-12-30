# Pipeline state lists

Every release ships a list of the pipelines play asks for, so the first start's shader preparation builds them before
the title instead of in play. This page covers the lists, how one is added, and the pipeline tour that records the main
one. The record format is in [`games/oot/pipeline_states/README.md`](../../../games/oot/pipeline_states/README.md).

## The lists

The sources are in the package's `games/<id>/pipeline_states/`:

- `tour.bin.xz`, written only by the pipeline tour and replaced whole each time;
- `contrib/<name>.bin.xz`, one per contributed list.

Each has a `<name>.md` note (who, GPU, driver, build, settings, route). The build's finish merges them into the game
folder's `longshot_pipeline_states_shipped.bin` at every build (`builder/crates/build-assets/src/pipelines.rs`). A record holds shader hashes, formats and draw state,
never game code.

A game run writes `longshot_pipeline_states.bin` into the game folder's `cache/`. To add it as a list:

```sh
python -I scripts/pipeline_states.py add <name> <game folder>/cache/longshot_pipeline_states.bin --who ... --gpu ... --build ... --settings ... --route ...
python -I scripts/pipeline_states.py check      # every source and the merge, as the release checks read them
```

`add` keeps only pipelines no other contributed list has. A list depends on its settings: one recorded at 1440p with
DLSS shares few pipelines with one at 360p. Players send theirs with the Insert menu's **Save my pipeline list** (Debug
tab), or `longshot-builder dev share <game folder>`, which zips it for the "Submit your pipelines" issue.

Refresh the tour's list before each release, and after a change to the shader translation or to the state a pipeline is
made from. When the record format changes (`MAGIC2` and `SIZE2` in `scripts/pipeline_states.py` for the current version 2
records, `HKSTATE2`; `MAGIC` and `SIZE` are version 1's), convert or re-record every source, and change the build's
merge (`pipelines.rs`) with it. `scripts/pipeline_states.py` is a developer tool, not part of the build: `add` and `check`
above, and the pipeline tour, run it.

## The pipeline tour

`scripts/pipeline_tour.py` plays a game unattended on Linux through the [control bridge](control-bridge.md) and
writes the tour's list. A game has a tour when its package has a `tools/tour.py` (`games/oot` does);
for another the script says so and does nothing.

```sh
python -I scripts/pipeline_tour.py tour --game <game folder> --out <tour dir> --name play --publish
python -I scripts/pipeline_tour.py run --game <copy> --out <dir> --part child-overworld --first "Market" --stops 3 --skip-opening
python -I scripts/pipeline_tour.py run --game <id> --out x --dry-run      # a package's route, without the game
python -I scripts/pipeline_tour.py compare <new>/play.bin <old>/play.bin  # what the new list lost and gained
```

- `tour` runs the parts (`--parts`; none: the ones the game's tour names) one game at a time in a copy of the game folder (`<game folder>-tour`; without reflinks, `romfs/` is hard-linked and the rest copied, about 12 GB),
  at nice 19, a fresh game every `--chunk` stops (8, or the game's own number). `--publish` writes
  `tour.bin.xz` and `tour.md` of the game's package.
- Each game starts with no save, its own data folder and none of your switches. It runs headless at settings that change
  no pipeline's key, and leaves a stop once no new pipeline came for `--settle-quiet` frames (60).
- `--resume` goes on with a tour that was stopped: a game whose report says it was completed is not played again.
  It goes on only with the tour of the same `--out` and `--name` that had the same build, game, route and settings
  (`<out>/<name>.tour.json`), and says what differs otherwise. A `<game folder>-tour` in the way is removed only when that
  tour made it and nothing runs in it; any other is left alone and the tour refused.
- One tour at a time of a game folder: a second start, `--resume` or not, is refused and says which process has it
  (`<game folder>-tour.lock`; the file stays, a tour that ended or died holds it no more).
  `--through '<command>'` starts each game through a command, such as the PC's job queue.
- A memory guard waits for 8 GB available and stops a game that grows too large (`--mem key=value`; `--no-mem-guard`).
- Each run writes `states.bin`, `report.txt` / `report.json` (each step's new pipelines, frames, seconds, memory),
  `log.txt`, `steps.txt` and small pictures in `shots/`. The game folder's own lists are put aside for the run and
  restored after.
- `value <run dirs>` shows each step's pipelines no other step or contributed list has, to decide what to cut.
- Check a changed route or wait by its lists, not the clock: a tour each way on the same PC, then `compare` (or
  `tour --compare-to <old list>`). A change that only saves time loses nothing.
- `--vk-profile <dir>` also records the renderer's play profile
  ([developing](../developing.md#record-the-renderers-play-profile)).

### A game's own part

`tools/tour.py` says where to go, how to get there and what to do at a stop. The game's start, the wait for new pipelines to
stop, the memory guard, going on after a stop that failed, the lists and the report are the script's. The plain form
([`scripts/tours/stops.py`](../../../scripts/tours/stops.py)) is three names:

| Name | What it is |
|---|---|
| `PARTS` | `{part: [stop, ...]}`, each stop a name of its own |
| `begin(g, part, stops)` | From the game's start to where the first of `stops`, this game's, can be gone to |
| `visit(g, part, stop)` | Goes there and plays a little: `g.ask("teleport", ...)`, `g.press(...)`, `g.frames(n)` |

`SETTINGS`, `INI` and `ENV` add settings of its own, `TOUR_PARTS` and `CHUNK` change what a tour runs by default, `MEM` the
memory guard's limits. A stop that cannot be reached is in the report as missed, and the tour goes on; three in a row
(`MISSES`) end that game. With `MISSES = 1` a missed stop ends its game alone, and the next stop starts a fresh one: for a
game whose place after a miss is not known.

Never press a button blind in a game whose menus go online: an event that ends early, or a choice left on another row, and the
next press lands there. Have the game say which of its screens is up
([`GameCode::screen`](../../../game/crates/game-code/src/lib.rs), `screen` in the bridge's `status`), name the screen each press
is for, and end the game on any other.
A route that is more than a list
of stops gives the script's own functions itself, as [`games/oot`'s](../../../games/oot/tools/tour.py) does: every teleport
destination as child and as adult, the items, the menus and the opening.

`tests/py/test_pipeline_tour.py` checks the tours against a fake bridge.
