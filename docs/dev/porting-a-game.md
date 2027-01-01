# Porting a game

How to take another Switch 2 game from a dump to a playable, supported one. Most of the work is not in the game's own
code: it is finding what the shared layers do not do yet, and fixing it there, so the next game has it too.

The layers and what goes in each are in [architecture](reference/architecture.md#the-layers); a package's files and keys
are in [`games/README.md`](../../games/README.md).

## Before you start

- **Your own dump of the game**, copied whole (a file still being copied is refused as incomplete), and about 30 GB free
  beside it. Never a file of the game, or anything made from one, in a commit, an issue or a chat ([the
  rule](../../CONTRIBUTING.md#the-rule-with-no-exceptions)). Notes from reverse engineering, frame dumps and builds are
  made from the game: they stay in `work/`, which is git-ignored.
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

A first build takes from a few minutes to a quarter of an hour and more, by the size of the game's code. Leave `host/`, `gpu/` and
`builder/` alone until it is done: it lists what the host lacks at its start and compiles the host later, so a call added in
between is there twice (`duplicate symbol`), and the whole game is compiled again. To check an edit meanwhile, use a second checkout.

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

The builder is `build-linux/longshot-builder` once step 1 has made it. A list by service, the most used first. The
number is in how many places of the game's code, not how often it runs: one call in the loop of every frame matters more
than thirty in an online mode. Each line works like this in the game:

| Service | What the game gets now | Where to add it |
|---|---|---|
| `nn::...`: the console's system | 0 from every call, and `unimplemented import` in the log at the first | `HLE(<symbol>)` in the service's `host/nn_*.c`, at the start of a line: the build looks for it there, so not inside a macro of your own |
| `nvn`: the console's graphics | nothing is done, and `nvn: ... is not implemented` in the log at the first call | a row in the table of `host/nvn_native.c`, its work in `gpu/vk/` |

What a call takes and does is often written down already. [ScarletNX](https://scarletnx.github.io/), another recompiler (GPL-3.0),
documents the calls it implements: the console's system in its [nn API](https://scarletnx.github.io/manual/nn/), and the
graphics in its [NVN API](https://scarletnx.github.io/manual/nvn/), where what only the Switch 2 has is marked. The nn pages
are of the first Switch: a Switch 2 game's SDK is newer, so compare the symbol and its arguments with your game's.

A stub's 0 is an answer the game believes. It means "worked" from a call that returns a result, with nothing written where the
game looks for the value; the first socket from one that opens a socket; "never" from one the game waits on. Look first for
calls that fill something in, open something or say something is done.

Do not write them all first. Read the list for what the game cannot do without (a font, a sound output, a draw), and
keep it beside you: when something is missing in a later step, look here before you search. What it cannot show: a call
through a pointer made by hand, a service the SDK reaches by messages (`ipc: ... answered empty` in the log), and what a
shader does. Those show in a run.

A build of a game with no package says the same in a player's words, and puts the whole list in the game folder's
`compatibility.txt`. After each play through the builder, `compatibility-last-play.txt` (in the folder's diagnostics) has
what that play ran into: the calls and the shader programs that failed, names alone. For a developer's run, ask its log:

```sh
longshot-builder dev missing --log <run>/log.txt
```

Start with that one: what the game did call matters more than what it could.

## 3. Get it to its title, then into play

First let it run and look at what it shows, a picture every five seconds on one sheet, and under it what the run met that
Longshot lacks:

```sh
python -I scripts/dev.py look --watch --seconds 60 --runtime work/<id>/game
python -I scripts/dev.py look --watch --steps "wait 15; A; wait 5; A" --runtime work/<id>/game
```

A headless picture leaves the Insert menu out. To see what it has for the game, let the renderer take the pictures, one
each 60 presents:

```sh
python -I scripts/dev.py look --watch --steps "wait 10; menu insert; wait 4; menu tab_next; wait 4" --runtime work/<id>/game \
    --env RX_VK_SHOTS=<folder> --env RX_VK_SHOT_MENU=1 --env RX_VK_SHOT_EVERY=60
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
| `does not lower at ...` | A shader in a form the lowering does not have: its draws are left out | `gpu/vk/eden/shader_recompiler/frontend/ampere/lower_to_maxwell.h`, with a test in `gpu/vk/tests/recompiler/` |
| `has no Vulkan format` | A texture format not mapped yet | `gpu/vk/vk_formats.cpp` |
| Presents about a second apart | The present waits for work that only starts after it | a switch in the package (below) |

**It stops with no error**, no picture and no new log lines: its threads wait for each other. `HOS_HOSTCALL_STATS=1
HOS_STATS_AFTER=<seconds>` writes the last calls of the host and each stopped fiber with the game's calls that led
there; `HOS_SAMPLE_ALL=<file>` samples every thread's stack ([profiling](reference/profiling.md)). A lost answer is the
usual cause: an event of ours nobody signals, a read never told done.

A game that has shown nothing for 30 seconds says so by itself, in its log and in `compatibility-last-play.txt`: `no picture after
30 s. Its threads are in: ...`, with the console's function each thread waits in, or the game's own when that has a name.

An engine that runs its work in fibers and changes between them with **its own hand-written code** stops there too:
lifted code returns by the host's stack, so a change made by writing the return address never arrives. The build finds
such code by its shape and the host does the change in its place ([own
fibers](reference/builder.md#a-games-own-change-of-stack)). The build's log says which of these it is:

- `the game changes stacks by itself at <address>: the host does it there`: nothing to do.
- `This game may change between its tasks in a way of its own ...`, in `compatibility.txt` too: there are several, or
  one of a shape the builder does not take. Look at the addresses it names; the shape is in
  `builder/crates/image/src/own_fibers.rs`.

Some engines have an option that uses the console's fibers instead: look for it in the game's strings. `HOS_GAME_ARGS="<arguments>"`
gives a program its command line; keep it in the package's `[switches]`.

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

- **Say where the programs are.** A list names the programs by their hashes, and the first start can prepare a pipeline only
  with the programs themselves, which the build takes out of the player's own files: the finish step `shader-list`, with the
  places in `[[programs]]` ([the keys](../../games/README.md), [how they are found](reference/shader-preparation.md#the-shader-list)).
  The build's log says how many it found (`the shader list: 652 of the 659 shaders ...`). Without the step, or with few found,
  the shipped lists do next to nothing at a first start. An archive of another kind takes a reader in
  `builder/crates/build-assets/src/archives.rs`.
- **Look at a first start with the list beside one without.** The shaders are then prepared before the game has said its depth range.
  A log line `nvn: the depth mode is not the one the prepared shaders were made for` asks for `HOS_NVN_DEPTH_ZERO = "1"` in the
  package's `[switches]`: without it they draw at a wrong depth (dark holes in the ground).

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

**Sound.** There are two ways out. Most games build a graph with `nn::audio`'s renderer; an engine with a mixer of its own (Wwise)
writes finished sound to an output stream (`audio out: stream ... opened` in the log), and what is wrong there is before it, in the
game. In a graph, some sounds playing and others not is a routing fault, not an output one. `HOS_AUDIO_TRACE=1` logs the graph the
game sets up (voices, mixes, splitters, effects), and `HOS_AUDIO_STATS=1` logs each second which mixes carry a signal: find
the mix that has one and whose destination does not. `HOS_AUDIO_DUMP=<file>` writes the output as a WAV.

5.1 needs nothing of a game's own when the game asks how many speakers there are (`GetActiveAudioDeviceChannelCountForOutput`):
it is told what Speaker layout says and makes its mix for that many. Check it without the speakers: run with
`HOS_AUDIO_CHANNELS=6` and `HOS_AUDIO_DUMP=<file>`. The log says whether the game sends six channels (`device sink on mix ..., 6
channels`, or a stream opened with `6 channels`), and the file has them in the order front left, front right, centre, subwoofer, rear
left, rear right. The order is right when the subwoofer has low sound only, each rear channel is more like the front one of its own
side than the other, and something that comes from behind is heard there first. A silent channel may be the game's choice.

**HDR** ([how it works](reference/hdr.md)). A game with its own needs nothing: with the HDR row on Native or Auto it is told its
display has HDR10 (`QueryDisplayHdrStatus`, `QueryDisplayHdrPaperWhite`) and presents PQ in 10 bits, which the log says (`the
game's PQ picture (Native)`). `RX_VK_OFFSCREEN_HDR=1` shows it [without an HDR screen](developing.md). Look at how bright white
and the HUD are beside the paper white, whether anything is brighter, whether black is 0, and turn the row and its page's rows
while it runs. A game without one has Expanded, by Auto too. If the rows change nothing while it runs, it asks for the
brightness once only: see [paper white and peak](reference/hdr.md#paper-white-peak-and-contrast).

Keep three rules, since other games run the same code:

- **Fix the cause for every game.** What the console does is right for all of them. No `if this game` in `host/`, `gpu/` or
  `builder/`, and no comment there that explains itself by one game alone.
- **A test with each fix**, on made-up data, that fails without it ([fix-with-test
  skill](../../.claude/skills/fix-with-test/SKILL.md)).
- **Another value, not another path.** Where a game only needs a different setting of something that exists, it is a switch
  in its package's `[switches]`, with the reason beside it.

## 5. Add its package

Copy the template's `game.toml` to a folder named by the game's id, a short name in lower-case letters and digits (`racer`
here):

```sh
mkdir games/racer
cp docs/dev/game-template/game.toml games/racer/
```

That one file is a whole package. [The template's page](game-template/README.md) says what each other file adds: take
them from there when [step 6](#6-make-the-options-work) needs them. Nothing else in the tree changes: the folder is
found by the build. Then put a value for each word in capitals:

| In the template | Put | From |
|---|---|---|
| `GAME_ID` | the folder's name | you |
| `GAME_NAME` | the game's name, as the game writes it | its title screen |
| `TITLE_ID` | 16 digits | `title` on the build log's line `the game: ...` ([step 1](#1-build-it-with-no-package)) |
| `BUILD_ID` | 32 or 40 digits | `build` on the same line |

The comments in its [`game.toml`](game-template/game.toml) say what the rest is for, and
[`games/README.md`](../../games/README.md) has every key. Two of its tables are worth filling in now:

- **`[[needs]]`**: the files the game cannot start without. A game that stops at once on a dump with a folder missing
  names one: its log has the file it opened last.
- **`[switches]`**: what you set by hand to get this far, with the reason beside it. When `compatibility.txt` says that the game
  reads the mouse sensor of a Joy-Con 2, try it with `HOS_JOYCON_MOUSE=1`: it goes here if the game plays with the mouse, with
  `system/controls:mouse_aiming` in `[own]`. It is off otherwise, since a game may then take the player for one who holds the
  controller as a mouse.

A game that several can play on one screen says how many with `players = 4`, above the tables: each then has a
controller of their own, and may have controls of their own ([Several players](reference/input.md#several-players)). Try
it with one controller and the [control bridge](reference/control-bridge.md#several-players)'s test controllers.

A name the game asks for is typed on Longshot's own on-screen keyboard, with nothing to add
([The software keyboard](reference/input.md#the-software-keyboard)); a test run answers it with `HOS_KEYBOARD_TEXT`.

A text of the game that names the console ("the console's microphone") stays as it is until the package has a `texts.toml`
([`games/README.md`](../../games/README.md)). It can wait until you see one.

Then check it, as often as you like. It says what is wrong and where the right value comes from:

```sh
longshot-builder dev package games/racer --image work/racer/w/image
```

`--image` also checks that the package is made for that build and that its hook sites are where it says. Without it, only
the package's files are read. `cargo test -p games -p game-code -p sites` checks the package together with the others.

From here another version of the game is built only when the player says so, with the base alone, and the builder and
the menu name the version to use. Mods and settings that are one game's are in that game's `[own]`: when you see one
that makes no sense in yours, that is where it belongs. One that works in some games is in the `[own]` of each: the
**Anti-aliasing** row shows only in a game whose anti-aliasing can be left out (a program with the role `aa-weights`, or
code of the game's).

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

**Look for the engine's own settings first.** Many engines read what they do by name (`render.refresh_rate`,
`render.volumetric_fog_enabled`), and the names are in the game's strings. Each read of one is a place where a row can answer
instead, and the engine then does the rest itself: it leaves the passes out, sizes its targets, keeps its own
exceptions. A frame rate, a render resolution, fog and anti-aliasing are often such reads, or a number made from one.

Four things to know before you call a row done:

- **Use the row that is there.** The same meaning is the same row and key in every game; a row of the game's own is for what no other
  has. Its text is shown in every game that has it, so it names no place of one.
- **What is drawn in place of what you turned off?** An engine often falls back to something simpler that nobody has looked at: with
  its volumetric fog off, one drew a violet sky. Compare in several places, a dark one too.
- **At the row's default nothing changes**, to the last value handed back.
- **Look at it in motion.** A trail, a flicker or a sight that fades does not show in one picture: take a few frames in a row while
  the camera turns.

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

**Frame rate.** Find out how the game counts time before you raise its cap. One that reads the clock follows any rate.
It may still ask the display for its rate: `HOS_DISPLAY_RATE=1` in the package's `[switches]` answers the cap. Look at
its cutscenes too, which may be made for half the rate, and compare how long one takes at 30, 60 and uncapped. One that
advances in fixed steps runs too fast above its own: decide the number of steps from the clock instead. Its speed is
then right at any rate. Check presses in its menus above its own rate: if it reads the controllers once a frame but
looks for a press in a step only, those read before a frame without a step are lost, so leave the read out of such a
frame. A frame above its own rate repeats the last step. To make those frames smooth, draw what moves between its last
two steps: [`step-blend`](../../game/crates/step-blend/README.md) keeps the poses and makes the one between, and the
game's code finds the places a camera and a model's matrices go from the game's state to the draw. Blend the camera and
everything it looks at by the same fraction, or they shake against each other; never write a blended pose where the game
reads it back. It needs no setting: with 60 frames a second or fewer there is nothing between the steps, so leave it out
there, for it shows the picture up to a step later.

**Upscalers.** Does the game call the console's DLSS (`nvnDlss...` in its strings, `the game's DLSS` in the log)? Then colour, depth,
motion, jitter and mask are handed over, and the upscalers work with no pass named: what is left is the 3D's size
([how](reference/upscalers.md#a-game-that-calls-the-consoles-dlss)). Check that play asks for it, not only the menus. Else the
renderer has to be told where the scene is ([in another game](reference/upscalers.md#in-another-game)).

**Output resolution.** Check that the picture has the size the row says: the window, and a screenshot, have it even when the game
draws smaller and stretches its last draw. Dump a menu's frame with `RX_VK_DUMP_ARGS=1` at 1920x1080, 2560x1440 and 3840x2160: the
size after the program's key in each `dump-in` line is its target's, and the interface's own draws must have the row's, not only
the last. When they do not, look for where the game makes the buffer it draws the frame in. Larger targets need more memory than
the game sets aside: grow its heaps by `wide_size::shown::for_pixels`, and say how much in `GameCode::picture_memory`, which the
host adds to the console's. Try the largest sizes with the most players at once: a pool that is full may hang or crash the game.

**Aspect ratio.** Try it before you look for anything: the game is told that its display has the picture's size, and one
that makes its window as large as its display has its targets, cameras and 2D follow. Otherwise there are three things,
each with places of its own: the size of the targets, the cameras' ratio (culling follows it where it is made from the
same projection) and the 2D. Leave the 2D in the middle 16:9 first: look for the one place where its projection is set
for drawing, and divide it there by `wide_size::shown::canvas`: that keeps the 2D whole on a picture narrower than 16:9
(16:10, 4:3) too, whose cameras are opened up and down by the same. Moving the HUD to the edges is a system mod of the
game's own after that; what a menu has beside it is the renderer's work, told through `wide_size::shown`. That module
has what every game needs of the picture: its size, how much wider than 16:9 it is, a camera's angle, the canvas, and
what the Ultrawide menus row's values show beside a menu. Which panes go where is the game's alone.

### Name its buttons, and show the player's

The Bindings page works in every game: the player's inputs become the Switch's buttons before the game reads them. Two things
are the game's:

- **What each button does**: the package's `[names]` ([the keys](../../games/README.md)), a name for a row
  (`"system/controls:bind_a" = "A: Jump"`). Take them from the game's own controls screen and hints, and press each
  button to see. Leave a button you are not sure of with its own name.
- **Its button icons**, so its menus show the player's controller, keys and bindings: a `prompts/src/lib.rs` in the
  package ([`game-prompts`](../../builder/crates/game-prompts/README.md)), which says where the game's icons are. Look
  in the RomFS's `Font/` and `Layout/`. An icon font whose glyphs are outlines is `Prompts::Font`; a sheet of pictures
  (a `.bffnt`, `build_assets::bffnt`) or a picture with a button drawn in it is `Prompts::Pictures`: give each file's
  cells, the control each shows and how the game draws a button (its size, its greys, its line), and the rest is done
  for you, the change while the game runs too. A picture of the whole controller with lines to its labels takes one
  description more, a [`Guide`](../../builder/crates/build-assets/src/prompts/guide.rs): the game's colours and line,
  where each label's line starts, where the controller goes, and where each control is on the game's own. Longshot's
  drawings and the way of the lines are shared. See what it made with `PROMPTS_DUMP=<folder> cargo run --release -p
  game-prompts --example prompts -- games/<id> <romfs> <out>`. No picture goes in the package: they are made at the
  build from the player's own files.

### Name its shader programs

Upscalers work best when the renderer knows the game's own upscale, and a few surfaces and driver faults need a program named too.
The renderer does the work under a *role*; the package's `games/<id>/shaders.txt` says which program has it. The roles and the
file's lines are in [a game's own shader programs](reference/game-shaders.md). None is needed to run a game.

**Letters.** A game made for one size draws its text soft on a larger picture. When it keeps its letters as pictures in a texture of
their own, name the program that draws them (the role `letters`) and the texture, at a hook site where the game makes or fills it:
[how to find both](reference/game-shaders.md#letters). Check the Output resolution first, for it settles how much the letters grow.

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
- **Everything still compiles**: `cargo test --workspace --no-run`, above all when a file moved. A test may read it by its path.
- **The other games still build, start and play.** A change under `host/`, `gpu/`, `builder/` or `game/` is theirs too:
  `dev.py rt` and `dev.py smoke`, and an [A/B](developing.md#measure-a-change) where it could cost time.
- What was not tried, written down: other GPUs, Windows, other versions of the game.

## Sending it

Shared fixes first, one pull request each, each true and tested without the new game. The package last, or kept apart. A pull
request says what was run, on which hardware.
