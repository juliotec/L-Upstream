# The game's moments: maps, saves, flags, the pause, songs, event flows and texts

`longshot/game` tells a mod when something happens in the game, so it does not have to read the state every frame
and compare: a map begins and finishes loading, the game asks for a save, a flag the mod named changes, the game is
paused or runs again, the ocarina recognises a song, a whole hour of the game's clock passes. Another,
`textShown`, is a [filter](reference.md#textshown) over the texts the game shows; it is in the API and the fake game,
and Preview in the game (built, not yet run there). Every one needs `state.read` (`textShown`: `state.write`). The [reference](reference.md) has each
signature; [map-journal](examples/map-journal) uses most of them.

```ts
import { flagChanged, mapLoaded, mapLoading, saveWriting } from "longshot/game";
import log from "longshot/log";

mapLoading.on((e) => log.info(`leaving ${e.from ?? "the title screen"}`));
mapLoaded.on((e) => log.info(`in ${e.map}`));
saveWriting.on(() => log.info("save request observed"));
flagChanged.on((e) => log.info(`life ${e.previous} -> ${e.value}`), { flag: "PlayerStatus.Life" });
```

## When they come

The watched events run at the frame's event poll, after `update`. The game applies state writes queued by their listeners, such as `flags.set` and `player.set`, in the write phase after the script callbacks. The `textShown` filter runs earlier, before `update`. [The frame's order](api-schema.md#the-frames-order)

## mapLoading and mapLoaded

`mapLoading` comes the first frame the game says a map is loading, with `from`, the map being left (`null` from the
title screen, or for the first load the mod sees). `mapLoaded` comes the first frame the load is over, with `map`, the
map now loaded, and the same `from`. Map names are the game's own (`state().map` gives the same), until Longshot's
name list exists.

- A load always has both, a frame or more apart. A map that changes with no load seen between two frames is told as
  both in the same frame.
- When a mod starts listening while Link is already in a map, that map is not told: read `state().map`.
- A load that is under way when the mod starts listening is told only at its end, with `from` `null`.
- A load that ends with no map (back to the title screen) tells no `mapLoaded`.

### Keeping the loading screen up: holdMap

What a mod puts in a map as it starts (actors, models, music) takes a moment, and the player would see it appear.
`holdMap()` keeps the loading screen over the map until the mod lets it go: the map is loaded under it, and Link and the
world stand still. It needs `state.write` (and `gfx.world` for the model drawn here).

```ts
import { holdMap, mapLoaded, mapLoading } from "longshot/game";
import type { Model, WorldShape } from "longshot";
import gfx from "longshot/gfx";
import log from "longshot/log";

let model: Model | null = null;               // read once, drawn again at each visit
let sign: WorldShape | null = null;
let loads = 0;

mapLoading.on(() => {
  loads++;
  sign?.release();                            // what the mod draws stays until it is released, on any map
  sign = null;
});

mapLoaded.on(async ({ map }) => {
  if (map !== "KokiriForest_Child") return;
  const load = loads;
  const hold = holdMap();
  try {
    model ??= await gfx.model("models/sign.glb");
    if (load !== loads) return;               // Link left while it was read
    sign = gfx.world.model(model, { x: -11.5, y: 110.3, z: -1.7 });
  } catch (e) {
    log.warn(`no sign: ${e}`);
  } finally {
    hold.release();                           // the screen goes, whatever happened
  }
});
```

- Take it while the map loads (in `mapLoading`) or in its `mapLoaded`. Later it is a `ContextError`.
- The screen goes once every mod has let go of its hold, or after 10 seconds, with a line in the log that names the mod.
- Under the screen the game may not be in play yet (a save just loaded, a doorway's arrival). A call that waits for play
  must not be awaited there: the hold would last its 10 seconds.
- A map that opens with an event of its own (a new game's opening, a story scene, a warp song) is not held: it shows as
  the game has it, and the log names the event.
- `has("game.holdMap")` says whether this start has it. A mod added while the game runs has it from the next start.
- What a [content module](content.md) adds (placements, models) is part of the map: it is there with no hold.

Every detail is in [the reference](reference.md#holdmap).

## saveWriting

`saveWriting` fires at the next event poll for each observed save request, including the player's, an autosave or a Transition autosave enabled in the Insert menu. The power menu uses the same request during play and while paused. The event carries only `{ frame }`. A request can be held back or discarded, so the event gives no confirmation that a write began or succeeded. The game's built-in System Save can write without an observed request.

Keep per-save data current in `storage.save` as the game changes, for example in an `update` listener. The storage service handles request snapshots before that frame's script callbacks, so data written in a `saveWriting` listener can miss the save that prompted it. [Save timing](storage.md#save-timing) describes which snapshot Longshot writes to the slot.

## paused

For a single [pause page](pause-menu.md#when-a-page-becomes-active), use `page.isActive()`,
`page.onEnter.on(listener)` and `page.onExit.on(listener)`. Changing tabs can leave `paused` unchanged.

`paused` tells when the game is paused and when it runs again: `{ frame, paused, game, mod }`. `game` is the game's own
pause (its pause menu and the screens inside it, or its game over screen), `mod` a mod's [`pause()`](camera.md) (this
mod's or another's), `paused` either. It is told the first frame either changes, so opening the pause menu during a
mod's pause tells `game: true` with `paused` still true.

```ts
import { paused } from "longshot/game";
import log from "longshot/log";

paused.on((e) => { if (e.game) log.info("the pause menu is open"); else if (!e.paused) log.info("playing again"); });
```

- It is read from the game's **pause manager**, the one its pause menu, its loads and its events ask
  ([camera.md for contributors](../dev/reference/camera.md#the-games-pause-manager)): the menu asks for its own pause
  types, which are what `game` means. Loads, warps and cutscenes pause the game too, for their own reasons, and do not
  make it `paused`: `mapLoading` and `state().mode` (`loading`, `movie`) tell those.
- When a mod starts listening while the game is paused, that pause is not told: `state().mode` reads `paused`.
- A pause shorter than a frame is not seen. Nothing is read while no running mod listens.

## flagChanged

`flagChanged` tells a listener of **one flag it names**, and only that one: `on(listener, { flag })` without the filter,
or with an empty one, is an `ArgumentError`. The game reads only the flags some running mod's listener names, once a
frame each; nothing else costs anything. To watch several flags, subscribe once for each.

```ts
for (const flag of ["PlayerStatus.Life", "PlayerStatus.CurrentRupee"])
  flagChanged.on((e) => log.info(`${e.flag}: ${e.previous} -> ${e.value}`), { flag });
```

- `value` and `previous` are as `flags.get` reads them: a switch 0 or 1, a counter its number.
- A change and its change back within one frame are not seen: the flag is read once a frame.
- The first read of a flag after a listener names it tells nothing (there is nothing to compare with); nor do the
  frames when the game's flags do not exist yet (before the title screen).
- A name the game does not have is refused at `on()` with `UnknownNameError` once the game's flags exist (before then
  it is taken, and simply never told). A name is 1 to 256 bytes.
- At most 1,024 flags are watched at once, all mods together and `flagsChanged`'s lists with them: one more is a
  `LimitError`. The same flag named by two listeners counts once.

## flagsChanged

`flagsChanged` is `flagChanged` for a mod that follows many flags (a tracker): one listener names a **list** of flags,
`on(listener, { flags })`, and is called once in a frame where some of them changed, with each of those that did, in
the list's order: `{ frame, changes: [{ flag, value, previous }, ...] }`, each change as `flagChanged` would carry it.
It says the frame a flag changes, which reading the list with `flags.getMany` now and then does not.

```ts
import { flagsChanged } from "longshot/game";

flagsChanged.on((e) => { for (const c of e.changes) log.info(`${c.flag}: ${c.previous} -> ${c.value}`); },
  { flags: ["PlayerStatus.Life", "PlayerStatus.CurrentRupee", ":Seen"] });
```

- Its flags are read as `flagChanged`'s are, with the same rules: once a frame, the first read telling nothing, a name
  the game does not have refused at `on()` (`UnknownNameError`), each name 1 to 256 bytes.
- A list holds 1 to 1,024 names (`ArgumentError` otherwise); a name given twice is told once. Its flags count in the
  1,024 the game watches, all mods and both events together (`LimitError` past that).
- A content flag named by its id (`":Seen"`) is told by its game name, as `flagChanged` tells it.
- **A prefix** (`{ prefix: "PlayerStatus." }`, with `flags` or in its place) stands for every name of Longshot's
  [flag list](flag-names.md) beginning with it, as if listed (those this game does not have left out): 1 to 63
  bytes, matching 1 to 1,024 names, which count as a list's do (an `ArgumentError` for one that begins none or too
  many). A name that holds a number of the game's files is not in the list (a chest's
  `IsTreasureBoxOpen.<its placement's id>`): list those in `flags`, from `content.read.placements`' ids, or follow
  `items.checked`.
- Each flag listed costs the frame one read of the game's flags, every frame, whether it changed or not, for as long as
  the listener is on: list only the flags the mod needs. A mod that shows its flags a few times a second (a tracker's
  window) costs less reading them with `flags.getMany` when it shows them, a part a frame, or following the
  Progress catalogue's states (`longshot/progress`), which the game keeps for it.

## Songs

`songPlayed` tells which song the ocarina recognised, and how it was played: `"microphone"` (sung or played on an
instrument, through the game's own Ocarina Mic Input option) or `"buttons"` (the controller's, the keyboard's,
Longshot's note controls, or a mod's presses). A try at the ocarina is told once, at the first frame after the game
recognised the song, whatever the song then does (a warp the player turns down, a song nothing here answers). A filter
keeps a listener to one song, one way of playing, or both:

```ts
import { songPlayed } from "longshot/game";
import log from "longshot/log";

songPlayed.on((e) => log.info(`${e.song} on the ${e.source}`));
songPlayed.on(() => log.info("the sun, sung"), { song: "sunsSong", source: "microphone" });
```

- `song` is one of the game's thirteen, in its own order: `zeldasLullaby`, `eponasSong`, `sariasSong`, `sunsSong`,
  `songOfTime`, `songOfStorms`, the six warps (`minuetOfForest` to `preludeOfLight`) and `scarecrowsSong`.
- A try is `"buttons"` when one note button went down during it (a button already held as the ocarina came out is no
  note until it is let go and pressed again), and `"microphone"` when none did and the game listened on the microphone:
  its option on, and the Insert menu's Microphone not Off.

**A flag bound to how it was played.** By the time `songPlayed` is told, the game has gone on with the song: its event
flow has already branched. A flow that must branch on how the song was played (with a [typed patch](files.md))
reads a content flag Longshot sets at the moment the song is recognised, on the game's own thread, before the flow goes
on: `bind: "ocarina.sung"` on a `bool` [content flag](content.md#flags), true heard and false on the buttons.

```ts
import { flag } from "longshot/content";

flag({ id: "Sung", kind: "bool", bind: "ocarina.sung" });   // a flow patch's "flag": ":Sung" reads it
```

Both come from the hook site `ocarina.melody`: `has("game.songPlayed")` says whether this game build has it, and so
whether a bound flag is set.

## Songbook previews (Preview)

`game.songbookPreview` reports a **Listen to the melody** action accepted by the Songbook. The song is the
one handed to playback. Moving the cursor, closing the list and choosing an unavailable song are silent.
Holding the button through one acceptance produces one event. Choosing the same song again starts a new
activation. Listening to a preview is independent of playing a song in the field (`game.songPlayed`).

A listener needs `state.read`. Check `has("game.songbookPreview")` before subscribing, or list the feature
in `requires` if the mod depends on it. A confirmation reports `{ frame, song, activation }` at acquire. The
activation is a positive, increasing safe integer within this run. Repeated observations of the same action
produce a single notification. A frame keeps the first 16 distinct confirmations. At acquire, a return to title,
a load, a different map or working save, or no eligible listeners discards pending notifications. An observation
cannot change what plays.

To check the hook without installing a mod, run with `HOS_MENU_TRACE=1`. Open the ocarina, hold ZL to show
the list, then try the actions above. Look for one `menu: songbook preview song=N` line per accepted preview.
`N` is the index in [Song](reference.md#song-enum), starting at zero. The Song of Time is 4. A custom
recording only counts once the Songbook offers **Listen** for it. Expect 12 for each accepted preview
of that entry and no line for the blank slot.

In the fake game, call `game.allowSongbookPreview()` before the mod starts, enter a map and advance one frame.
`game.songbookPreview("sunsSong", 1)` then submits an accepted selection. Repeat the number for a duplicate
or use a greater one for a new selection. `game.playSong` still reports recognition independently.

## Event flows

The game runs its cutscenes, conversations, doors, chests and map arrivals as **event flows**: flowcharts of steps
(the `.bfevfl` files a [flow patch](files.md) changes), each an **action** (an actor does something: the event camera
moves, the screen fades, Link waits) or a **query** (an actor is asked, and the flow branches on the answer). Three
events let a mod watch them run; none changes anything.

- `eventStarted` and `eventEnded`: the event the game's event manager plays, by its flowchart and entry point
  (`{ flow: "DefaultBootEvent", entry: "DefaultBootEvent" }`). While one has control `state().mode` is `"movie"`,
  except where the title screen or a load says otherwise. An event that starts and ends between two frames is not seen;
  one that takes another's place is told as an end, then a start, in the same frame.
- `flowStep`: every step of every flow the game runs (events, and the flows actors run on their own), in the order the
  game took them, at the next frame: its `flow`, `event` (the step's name in its flowchart, `"Event12"`), `kind`
  (`"action"` or `"query"`), `actor` and `actorSub`, `name`, `params` (by name, as the flowchart has them) and a
  query's `answer` (`null` for an action). At most 256 steps are kept between two frames.

That is what the game hands out in a frame. A mod whose [50 ms of that frame are spent](scripting.md#a-frame-whose-50-ms-are-spent)
misses the three events told after that, and is not told them later: it can hear an `eventEnded` whose `eventStarted` it
missed, or miss some of a flow's steps. Other mods still hear them.

When to expect `eventStarted` and `eventEnded`:

- Some events (a conversation, a minigame's results) have no name yet as they begin. Their `eventStarted` is held until
  the name can be read, from the event or from one of its own steps, 60 frames at most; then it
  is told with `flow` empty, and its `eventEnded` has the name if one was read since. An event that ends while held is
  told as a start, then an end.
- A mod that starts listening while an event plays gets no `eventStarted` for it, only its `eventEnded`.

Parameters are numbers, booleans, texts and arrays of those: at most 64 a step, an array's first 16 items, a text's
first 255 bytes. A parameter of another kind (wide text, an actor, a value passed in from the calling flow) is `null`.

```ts
import { eventEnded, eventStarted, flowStep } from "longshot/game";
import log from "longshot/log";

eventStarted.on((e) => log.info(`event ${e.flow}:${e.entry}`));
eventEnded.on((e) => log.info(`done ${e.flow}:${e.entry}`));
flowStep.on((s) => {
  if (s.kind === "query") log.info(`${s.actor}.${s.name} ${JSON.stringify(s.params)} -> ${s.answer}`);
});
```

What they are for: learning how the game's own flows work before patching one (which answer of a query means yes,
what a fade's `Length` does, which flowchart a cutscene is), and following a cutscene as it plays. A step is told
after the game took it, so a listener cannot hold the flow or change its branch; a flow that must branch on a mod's
state reads a flag the mod sets ([a typed patch](files.md)'s flag branch). An action the actor has no handler for (a
flow patch's mistake) is told too: the game skips it, so a step that does nothing shows up here.

`flowStep` comes from two hook sites in the game's flow runner, `flows.query` and `flows.action`:
`has("game.flowStep")` says whether this game build has them. They are only on while a mod listens.

## textShown (Preview)

`textShown(filter)` lets a mod change a text the game is about to show in a message box (dialogue, a sign, Navi): the
filter gets a draft `{ frame, file, label, text }` once for each new text, at the frame after the game took it from its
message file, and what the filters leave in `draft.text` is shown when the box sets it on its pane. `file` and `label`
say which message it is (as [`content.text`](content.md) names one) and cannot be changed. Filters chain in load order;
`draft.cancel()` shows an empty text and runs no later filter; `{ exclusive: true }` takes the claim `text`. It needs
`state.write`.

The text's control codes (a colour, a button's icon, a page break, the player's name) are tags in the draft, as
`content.text` writes them: a tag Longshot names by its name (`{page}`), any other by its numbers
(`{tag:<group>.<type>:<hex>}`), and `{{` and `}}` for braces. Keep the tags you do not mean to change; add one as
`content.text` takes it. A text whose tags do not read is shown as the game had it, and the log says why. A text longer
than 4,096 bytes is not filtered.

```ts
import { has } from "longshot";
import { textShown } from "longshot/game";

if (has("game.textShown"))
  textShown((draft) => {
    if (draft.file === "Test/Made.msbt") draft.text = draft.text.replace(/ {2,}/g, " ");
  });
```

**Preview**: the game side is built and tested without the game but not yet run in it, so `has("game.textShown")` is
false and subscribing is `NotAvailableError` in this build ([what a run must show](../dev/reference/game-events.md#textshown)).
Ask `has()` first, as above.

### Closing the message box

`closeMessage()` closes the box on screen as the game's own `EventCloseMessageDialog` step does (played out, or `{
instant: true }`; played out when left out), and `messageShown()` says whether one is up. It works in play and during a
conversation or a cutscene (`state().mode` `movie`), where the event goes on as if the player had closed the box; on the
title, in a load, in the pause menu and for a few frames after it closes, while a mod's `game.pause()` holds play (the
mode `paused`; a mod's pause does not stop them in an event, whose mode stays `movie`), or while the game's pauses
cannot be read, both answer false (the UI's screens may be being made or torn down
there, so the box is not looked for), and with no box up `closeMessage()` is false and
nothing is closed. `true` says the close was accepted: like a write, it is made after the frame's `update`
listeners, so `messageShown()` is still true until the next frame. One close a frame: the first accepted is made with
its options, and a later call in the same frame, any mod's, is false. A close accepted in play is dropped if the game
pauses before it is made, so keep asking while `messageShown()` is true, as the example does. Both are made from a
frame's callback (`update`, a timer, an event), not from a `longshot/hooks` listener running in place at a serial hook
site (`ContextError` there). A player who does not want it disables the mod that calls it.

```js
import { closeMessage, messageShown, update } from "longshot/game";

let up = 0; // (seconds this box has been up)
update.on((e) => {
  if (!messageShown()) {
    up = 0;
    return;
  }
  up += e.dt;
  // (a box left up for 3 seconds: asked each frame until accepted, then again a second later while it is still up,
  // as a pause can refuse a close or drop one accepted)
  if (up >= 3 && closeMessage()) up = 2;
});
```

## Starting an event of the game: playEvent

`playEvent(name, { starter })` starts one of the game's events by its name, as the game's own flows do: an event of the
game's, or one a content patch of the mod added (an EventSetting row). Its starter is Link, or the actor whose key
(`list()`'s `key`) is given: the one who speaks, in a talk. It needs `state.write`.

```ts
import { list } from "longshot/actors";
import { playEvent } from "longshot/game";
import log from "longshot/log";

const host = list({ type: "Npc_Host" })[0];
if (host) {
  const { played, why } = await playEvent("Mb_Talk_Host", { starter: host.key });
  if (!played) log.info(`the talk did not start: ${why}`);
}
```

- It is sent at Link's next update in play, out of an event and a load. Asked elsewhere, it waits up to 30 s, or until
  another save is loaded.
- A name the game has no event of is told as soon as its turn comes: `played` false.
- The game refuses an event at some moments, such as while the skip prompt comes up. It is asked again for two seconds,
  then `played` is false, also when another event or a load came in between.
- One event at a time, every mod together, in the order asked: the next is sent once the one before is over. At most 8
  wait.
- `played` is true when the game took it. What the event does from there, and when it ends, is the game's.

## Letting the player skip a scene: skipPrompt

`skipPrompt()` puts the game's own skip prompt over a scene the mod plays: the top face button shows "Skip", and Plus
while it shows skips. It needs `camera.write`.

```ts
import { skipPrompt } from "longshot/game";

const prompt = skipPrompt();                  // as the scene starts
prompt.skipped.on(() => endScene());          // the player skipped it: closed already
function endScene() {
  prompt.release();                           // as the scene ends (again: nothing)
}
```

- The buttons are heard as the player holds them, also while the mod keeps the controller from the game
  (`pad.intercept`), and the prompt shows over a HUD the mod hides.
- While "Skip" shows, Plus is the prompt's: the game doesn't see it, nor the press that skipped until it is let go, so
  a skip never opens the pause menu. Every other button still reaches the game, unless the mod keeps it.
- With the player's Debug > Skip cinematics on, an open prompt skips by itself after 750 ms, as the game's cutscenes do.
- Several mods may have one open: a press skips them all.
- `has("game.skipPrompt")` and `has("game.playEvent")` say whether this game build has each.

## hourPassed

`hourPassed` comes once for each whole hour the game's clock passes, with `hour` (0 to 23), and `jumped` when several
passed at once (the Sun's Song, `world.setTime`, a load that took time), in order. Nothing is told while a map loads; what
passed meanwhile is told after it.

- A mod is told the hours between two frames it listened at: its first frame, and the first after the title screen, tell
  it nothing. Read `state().timeOfDay` for the time then.
- A clock set back by an hour or more is taken to go round the day to it. A save loaded from the pause menu looks the same,
  so the hours between its clock and the one before are told: count on `state().timeOfDay`, not on how many were told.
- A [content flag](content.md) bound to hours of the clock is already as the new hour has it.

## In the fake game

[`Longshot.exe mod test`](testing.md) runs them all. What a test scripts:

| The game | In a test |
|---|---|
| A map loads | `game.setState({ mode: "loading" })`, frames, then `game.enterMap(map)`: `mapLoading` at the frame the mode became `loading`, `mapLoaded` at the frame after `enterMap` |
| An hour passes | `game.setState({ timeOfDay: 6.9 })`, a frame, then `game.setState({ timeOfDay: 7.1 })`: `hourPassed` at the next frame |
| A map changes with no load | `game.enterMap(map)` alone: both in one frame |
| The title screen | `game.toTitle()`: the next load's `from` is `null` |
| A simulated save | `game.saveGame(slot)` reports a request and a completed save. The next frame delivers `saveWriting`. |
| A flag changes | `game.setFlag(name, value)`: `flagChanged` at the next frame, for a listener that named it, and `flagsChanged` for a listener whose list (or prefix) names it (the flags set in one frame in one call); set the flag before the mod starts, or `on()` refuses the name, as the game does |
| A song | `game.playSong(song, { source })` (`source` `"buttons"`, the default, or `"microphone"`): the running mods' flags bound to `"ocarina.sung"` set at once (the fake game has a content flag once a test sets it: `game.setFlag(name, false, { kind: "bool" })`), `songPlayed` at the next frame |
| An event plays | `game.startEvent(flow, entry?)` (`entry` defaults to `flow`), then `game.endEvent()`: `eventStarted` and `eventEnded` at the next frame; a start while one plays ends that one in the same frame |
| A flow's step | `game.flowStep({ flow, event, kind, actor, actorSub, name, params, answer })` (`kind` `"action"`, the default, or `"query"`; `alone` for a flow of an actor's own, not the event's): `flowStep` at the next frame, while the mod listens |
| The game's pause | `game.setGamePaused(true)` (and `false`): `paused` with `game: true` (`false`) at the next frame; `state().mode` is set apart, with `game.setState` |
| An event asked for (`playEvent`) | `game.events` lists those waiting (`{ name, starter }`), `game.playEvents()` sends them all: `played` true, or false with `game.playEvents(false)` |
| The skip prompt | `game.input.setPad({ buttons: { x: true } })` shows it (`game.skipPromptShown`), `plus` then skips; `game.skipCinematics = true` is the Debug tab's option, `game.allowSkipPrompt(false)` a game build without the prompt |
| A text shown | `game.allowTextShown()` before the first frame, then `game.showText(text, { file, label })` (the text with its tags, as the draft has it): the filters run at the next frame, and `game.texts` has `{ frame, file, label, text, shown }`; its box is up (`messageShown()`) until a mod's `closeMessage()` |
