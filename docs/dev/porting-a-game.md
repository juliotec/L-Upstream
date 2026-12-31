# Porting a game

How to take another Switch 2 game from a dump to a playable, supported one. Most of the work is not in the game's own
code: it is finding what the shared layers do not do yet, and fixing it there, so the next game has it too.

The layers and what goes in each are in [architecture](reference/architecture.md#the-layers); a package's files and keys
are in [`games/README.md`](../../games/README.md).

## Before you start

- **Your own dump of the game** and about 30 GB free. Never a file of the game, or anything made from one, in a commit, an
  issue or a chat ([the rule](../../CONTRIBUTING.md#the-rule-with-no-exceptions)). Notes from reverse engineering, frame
  dumps and builds are made from the game: they stay in `work/`, which is git-ignored.
- **The exact version.** A build id is one version of one game: another update is another program, whose hook sites are
  elsewhere. `longshot-builder check --game <dump>` prints its first digits and says whether a package is made for it.
- **What others found.** Search the forge for the game, and look for other ports of it. Read their licence before you reuse
  anything, and credit it in the code and the commit.

The tools, each used in a step below:

| Tool | What it answers |
|---|---|
| A build's log | Which game it is: its ids, its modules, its SDK ([step 1](#1-build-it-with-no-package)) |
| `longshot-builder dev missing` | What the game uses that Longshot does not have ([step 2](#2-see-what-longshot-lacks-for-it)) |
| [`docs/dev/game-template/`](game-template) | A package to copy ([step 5](#5-add-its-package)) |
| `longshot-builder dev package` | What is wrong with a package ([step 5](#5-add-its-package)) |

## 1. Build it with no package

A game with no package is built and run with the base alone, so begin with nothing written:

```sh
python -I scripts/dev.py builder -- build --game <dump> --out work/<id>/game --work work/<id>/w \
    --store work/<id>/store --no-prepare-shaders
```

Run it through the [job queue](developing.md#share-a-pc-the-job-queue) on a shared PC. A build that stops says where:
[when a build stops](reference/build.md#when-a-build-stops). A new game often brings an instruction, a jump table or a
module layout no other had. Fix that in `builder/`, with a test on made-up code
([write a check](developing.md#write-a-check)), never by leaving the function out.

Its first lines say which game it is. Keep them: the package needs both ids.

```
the game: a game with no package, title 0100000000001000, build 00112233445566778899aabbccddeeff, named ...
image: rtld, main, subsdk0, sdk (SDK 19.3.3), 76 MB, ...
```

(`longshot-builder dev image --root . --game <dump> --work work/<id>/w --out work/<id>/game` prints the same lines in
seconds, with no compile.)

## 2. See what Longshot lacks for it

The build left the game's code laid out in `work/<id>/w/image`. From the checkout, ask what it uses that the host does not
have:

```sh
longshot-builder dev missing --image work/<id>/w/image
```

```
nvn:
     17 nvnCommandBufferClearColori
nn::pl:
      6 nn::pl::RequestSharedFontLoad  _ZN2nn2pl21RequestSharedFontLoadENS0_14SharedFontTypeE
```

A list by service, the most used first. The number is in how many places of the game's code, not how often it runs: one call
in the loop of every frame matters more than thirty in an online mode. Each line works like this in the game:

| Service | What the game gets now | Where to add it |
|---|---|---|
| `nn::...`: the console's system | 0 from every call, and `unimplemented import` in the log at the first | `HLE(<symbol>)` in the service's `host/nn_*.c` |
| `nvn`: the console's graphics | nothing is done, and `nvn: ... is not implemented` in the log at the first call | a row in the table of `host/nvn_native.c`, its work in `gpu/vk/` |

Do not write them all first. Read the list for what the game cannot do without (a font, a sound output, a draw), and
keep it beside you: when something is missing in a later step, look here before you search. What it cannot show: a call
through a pointer made by hand, a service the SDK reaches by messages (`ipc: ... answered empty` in the log), and what a
shader does. Those show in a run.

## 3. Get it to its title, then into play

First let it run and look at what it shows, a picture every five seconds on one sheet, and under it what the run met that
Longshot lacks:

```sh
python -I scripts/dev.py look --watch --seconds 60 --runtime work/<id>/game
python -I scripts/dev.py look --watch --steps "wait 15; A; wait 5; A" --runtime work/<id>/game
```

Then start it in a run folder of its own and drive it from the shell, so each run is the same
([control bridge](reference/control-bridge.md)):

```sh
python -I scripts/longshot_ctl.py launch work/<id>/game --headless --run work/<id>/run1 --data work/<id>/data
python -I scripts/longshot_ctl.py --run work/<id>/run1 shot
python -I scripts/longshot_ctl.py --run work/<id>/run1 press A --frames 6
```

Write the presses from the title to play into `games/<id>/tools/play.toml` early, as its
[places](../../games/README.md) `title`, `menu` and `play`: `dev.py look` then goes there in one command, for two builds or
several settings at once, and `dev.py smoke` checks play. Every later check starts with it. A press too short, or made
while a screen fades, is lost: look at a picture after each step before you call a game stuck.

Then read the run's log. These lines are the work list, worst first:

| In the log | What it means | Where the fix goes |
|---|---|---|
| `FATAL`, a crash report | A wrong assumption of ours, or a call answered wrongly before it | `host/`, `gpu/` or `builder/` |
| `unimplemented import <symbol>` | The game called an SDK function we do not have. It got whatever was in the register, so a later fault may come from it | `host/nn_*.c` |
| `nvn...: is not implemented` | A graphics call left out: something is not drawn, or drawn wrongly | `host/nvn_native.c`, `gpu/vk/` |
| `no image`, `cannot make` | A texture format, size or copy the renderer refused | `gpu/vk/vk_texture.cpp` |
| Presents about a second apart | The present waits for work that only starts after it | a switch in the package (below) |

An import that is only asked for at the start may be harmless. Answer it properly all the same: a float or a size read from
a missing function is a random number.

### Keep the pipelines every run records

From the first picture on, each run writes the pipelines it drew with into the game folder's
`cache/longshot_pipeline_states.bin`. A person's session and a script's go to different places, so keep both. With them in the
package, the first start prepares them before the title, and a player has fewer stutters than you had.

- **Never empty `cache/` between runs.** A copy of the build into the folder you play from leaves it out
  (`rsync --delete --exclude=/cache/`).
- **After each session, and before you delete a game folder,** put its list aside in `work/<id>/recorded/`, under a name of its
  own. `python -I scripts/pipeline_states.py work/<id>/recorded/*.bin` counts them, `--out <file>` makes one of all.
- **Once the game has a package**, add them, and again after each longer session:

  ```sh
  python -I scripts/pipeline_states.py add <name> work/<id>/recorded/*.bin --dir games/<id>/pipeline_states \
      --who ... --gpu ... --build ... --settings ... --route ...
  ```

A list holds the programs' hashes and the drawing state, never code or pictures, so it may be committed. A change to the shader
translation or to the state's record can make one useless ([the lists](reference/pipeline-states.md#the-lists)): play the same
places again then.

### A pipeline tour, where the game can be sent to its places

A [tour](reference/pipeline-states.md#the-pipeline-tour) is a script that goes everywhere and records what is drawn.

- **Worth it** when a script can send the game to its places: levels, missions, a teleport. It needs a way there (a
  [`Travel`](../../game/crates/game-code/src/lib.rs) in the game's code gives the control bridge's `teleport` its destinations)
  and a short `games/<id>/tools/tour.py`: where to go, how to get there, what to do at a stop. The rest is shared.
  A game whose menus go online says its screens too (`GameCode::screen`), and the tour looks before each press.
- **Recorded play is enough** when the places open only by playing through a story. Leave `tools/tour.py` out, and keep adding
  the lists of real sessions as above.

## 4. Fix the picture and the sound in the shared layers

**Picture.** Do not guess from a screenshot which pass is wrong. Dump one frame's passes with `RX_VK_DUMP_DIR=<folder>` and
`RX_VK_DUMP_FILE=<path>` (the frame after that file appears is dumped) and walk back from the wrong picture to the first
pass that is wrong. Then look at what that pass reads: its textures, its constants, its depth. A surface that is black but
shaped right usually reads a texture that was never filled. `RX_VK_VALIDATION=1` turns Vulkan's own checks on.

**Sound.** Some sounds playing and others not is a routing fault, not an output one. `HOS_AUDIO_TRACE=1` logs the graph the
game sets up (voices, mixes, splitters, effects), and `HOS_AUDIO_STATS=1` logs each second which mixes carry a signal: find
the mix that has one and whose destination does not. `HOS_AUDIO_DUMP=<file>` writes the output as a WAV.

**HDR** ([how it works](reference/hdr.md)). A game with its own needs nothing: with the HDR row on Native or Auto it is told its
display has HDR10 (`QueryDisplayHdrStatus`, `QueryDisplayHdrPaperWhite`) and presents PQ in 10 bits, which the log says (`the
game's PQ picture (Native)`). `RX_VK_OFFSCREEN_HDR=1` shows it [without an HDR screen](developing.md). Look at how bright white
and the HUD are beside the paper white, whether anything is brighter, whether black is 0, and turn the row and its page's rows
while it runs. A game without one has Expanded, by Auto too.

Keep three rules, since other games run the same code:

- **Fix the cause for every game.** What the console does is right for all of them. No `if this game` in `host/`, `gpu/` or
  `builder/`, and no comment there that explains itself by one game alone.
- **A test with each fix**, on made-up data, that fails without it ([fix-with-test skill](../../.claude/skills/fix-with-test/SKILL.md)).
- **Another value, not another path.** Where a game only needs a different setting of something that exists, it is a switch
  in its package's `[switches]`, with the reason beside it.

## 5. Add its package

Copy the template to a folder named by the game's id, a short name in lower-case letters and digits (`racer` here):

```sh
cp -r docs/dev/game-template games/racer
```

Nothing else in the tree changes: the folder is found by the build. Then put a value for each word in capitals:

| In the template | Put | From |
|---|---|---|
| `GAME_ID` | the folder's name | you |
| `GAME_NAME` | the game's name, as the game writes it | its title screen |
| `TITLE_ID` | 16 digits | `title` on the build log's line `the game: ...` ([step 1](#1-build-it-with-no-package)) |
| `BUILD_ID` | 32 or 40 digits | `build` on the same line |

The comments in its [`game.toml`](game-template/game.toml) say what the rest is for, and
[`games/README.md`](../../games/README.md) has every key. Two are worth filling in now:

- **`[[needs]]`**: the files the game cannot start without. A game that stops at once on a dump with a folder missing
  names one: its log has the file it opened last.
- **`[switches]`**: what you set by hand to get this far, with the reason beside it.

Then check it, as often as you like. It says what is wrong and where the right value comes from:

```sh
longshot-builder dev package games/racer --image work/racer/w/image
```

`--image` also checks that the package is made for that build and that its hook sites are where it says. Without it, only
the package's files are read. `cargo test -p games -p game-code -p sites` checks the package together with the others.

From here another version of the game is refused with a message that says so. Mods and settings that are one game's are in
that game's `[own]`: when you see one that makes no sense in yours, that is where it belongs.

A package can be kept outside the tree, in a commit of its own on top or in another repository, and put in `games/` for a
build.

## 6. Make the options work

The Insert menu's rows are the same in every game; what serves them differs. For each one, find out which kind it is:

| Kind | Examples | What it needs |
|---|---|---|
| The base's | window, output device, filters, texture filtering | A test in this game |
| The game's, at a place of its own | frame rate, aspect ratio, field of view, render resolution, shadow size | Hook sites in `games/<id>/sites.toml` and code in `games/<id>/src/` |
| The renderer's, at a pass of the frame | upscalers, frame generation | Its place in the frame found: the scene's colour, its depth, the camera, the pass that writes the output |
| Another game's | a mod for that game's own systems | Its row in that game's `[own]` |

Find the places with [reverse engineering](reference/reverse-engineering.md): `re.py index` over the build's image, then
from a string, a constant or a value you can see to the function. Two games on one engine share its libraries: a routine
known in the first is often in the second under another address, and its objects have the same layout.

Then:

1. **Add the site**, with a signature, so a wrong place stops the build and is never hooked by guess
   ([adding a site](reference/hooks.md#adding-a-site)). Its name begins with the package's id. `longshot-builder dev
   package games/<id> --image <image>` places it without a build.
2. **Add its callback** to the `CODE` in `games/<id>/src/lib.rs` ([`game-code`](../../game/crates/game-code/README.md)).
   Use what the host already works out (the picture's size, the fixed resolution, the frame's clock), and change nothing at
   the game's own values.
3. **Say which features of the mods' API it serves**, so mods can ask for them: the `has` of the `GameParts` you give in
   `CODE` ([`game-api`](../../game/crates/game-api/README.md)). A service that needs the game itself (its map screens, its
   navmesh) is a trait there to implement.

**Frame rate.** Find out how the game counts time before you raise its cap. One that reads the clock follows any rate. One
that advances in fixed steps runs too fast above its own: decide the number of steps from the clock instead. Its speed is
then right at any rate, and frames above its own rate repeat the last step.

**Aspect ratio.** Three things, each with places of its own: the size of the targets, the cameras' ratio (culling follows it
where it is made from the same projection) and the 2D. Leave the 2D in the middle 16:9 first; moving it to the edges is
separate work.

### Name its shader programs

Upscalers work best when the renderer knows the game's own upscale, and a few surfaces and driver faults need a program named too.
The renderer does the work under a *role*; the package's `games/<id>/shaders.txt` says which program has it. The roles and the
file's lines are in [a game's own shader programs](reference/game-shaders.md). None is needed to run a game.

To draw or compute something in place of the game's own, the package brings [rendering of its own](reference/game-renderer.md):
a little Rust and its shaders, in `games/<id>/renderer/`.

A program is known by its key, 16 hex digits, the same on every PC. To find the one behind something on the screen:

1. **From a pass.** Dump the frame (`RX_VK_DUMP_DIR` and `RX_VK_DUMP_FILE`, as in [step 4](#4-fix-the-picture-and-the-sound-in-the-shared-layers)) with `RX_VK_DUMP_ARGS=1`: the log has the
   program of each draw of that frame (`vk: dump-draw <step> prog <key>`) and of each dispatch (`vk: dump-in <step>
   dispatch`), the pictures the same steps.
2. **By leaving it out.** Put keys, one a line, in the file `RX_VK_SKIP_FILE` names while the game runs. Its draws vanish at once, so
   halving the list finds the one that draws what you look at.
3. **Make sure of it** with `RX_VK_IR=<key>`, which writes its code to the run's folder. A role's values (`time=9:81` is binding 9, word 81) are
   read there.

Then add the line, with a comment that says what it is, where it was seen and how you know:

```text
# The river by the first village: its flow map and speeds, read from the fragment stage
uv-scroll 00112233445566aa time=10:80 speed-a=12:74 speed-b=12:75
```

Start the game again: no build is needed for a run from this checkout. The log counts the programs it was given.

## 7. Check it

`dev.py smoke --runtime work/<id>/game` is the first check, and works from the day the game draws: it starts, presents its
frames, opens the menu, takes a picture before and after, and has a clean log. Once you have a save that shows the game in
play, put it in `games/<id>/saves/` and name it in `games/<id>/tools/play.toml`
([its keys](../../games/README.md)): the same command then checks play, and the other tools find their scenes there.

- From the title into play, driven by the script, at normal settings, with pictures and a clean log.
- Each option at two values, not only the default. Speed against a clock at 30, 60 and uncapped.
- A longer session played by a person, then a restart: saves, sounds and what a script does not notice.
- **The other games still build, start and play.** A change under `host/`, `gpu/`, `builder/` or `game/` is theirs too:
  `dev.py rt` and `dev.py smoke`, and an [A/B](developing.md#measure-a-change) where it could cost time.
- What was not tried, written down: other GPUs, Windows, other versions of the game.

## Sending it

Shared fixes first, one pull request each, each true and tested without the new game. The package last, or kept apart. A pull
request says what was run, on which hardware.
