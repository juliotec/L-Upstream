# Game events

How the mods' reads of the game and its moments work inside the game: `game.state`, `player.state`, `game.flags`, and
the events `mapLoading`, `mapLoaded`, `saveWriting`, `flagChanged`, `paused`, `eventStarted`, `eventEnded`,
`flowStep` and the filter `textShown`. What a mod sees is [Game events](../../modding/game-events.md) in the modding docs.

| What | Where |
|---|---|
| The API: the reads, the events, the filter | `game/crates/api/src/services/game.rs` |
| A map's load, the save requests, the watched flags | `games/oot/crates/game-core/src/watch.rs` |
| The game's state: mode, map, age, time of day, loads | `games/oot/crates/game-core/src/state.rs` |
| Link's numbers: position, velocity, life, rupees, wallet | `games/oot/crates/game-core/src/player.rs`, `games/oot/crates/game-core/src/layout/player.rs` |
| The texts a message box shows | `games/oot/crates/game-core/src/texts.rs`, `games/oot/crates/game-core/src/layout/texts.rs` |
| The pause manager behind `paused` | [Camera: the game's pause manager](camera.md#the-games-pause-manager) |
| An event asked for by name (`game.playEvent`): its queue, sent from Link's update, again for 2 s while the game refuses it; a name the game's table of events (`events.settings`) lacks is refused unsent | `games/oot/crates/game-core/src/events.rs`, `send_request` in `games/oot/crates/game-core/src/travel.rs` |
| The game's skip prompt over a mod's scene (`game.skipPrompt`) | `games/oot/crates/game-core/src/skip_prompt.rs`, `game/crates/api/src/services/skip_prompt.rs` |
| Which features a build has | `games/oot/crates/game-core/src/features.rs` (the game's), `game/crates/api/src/services/features.rs` |
| The checks | `cargo test -p api`, `cargo test -p game-core` |

## Reads and events

Every read is bounded (game-core's, never a fault), made on the main thread at the acquire phase, and carries the frame it was
made in. While a mod listens, the service polls the corresponding watch once per frame. The storage service handles saves independently of the script event watches.

- **A map load** is the game's flag `Sequence_IsLoadingBanc` going on and off again, the map being
  `Sequence_CurrentBanc` (both read by `game_core::state`). The map left is the last one read while nothing loaded and the
  game was not on the title screen. A load that starts and ends between two polls, or a map changed with no load
  seen, is told as both events.
- **`saveWriting`** counts the save manager's requests, at its `save.request` hook after the Transition autosave check. A power menu save is one of them, during play and while paused. `game_core::watch::note_save` counts each observation while the watch is on. `Services::game_events_step` emits one event per count at the next poll. The count can include requests that never reach a write. Saves through the game's built-in System tab can write without incrementing it.
- **A map's hold** (`game.holdMap`) keeps the loading screen up after a load. The game's after-load graph
  (`Sequence/AfterChangeBanc.module.ainb`) sets `Sequence_IsLoadingBanc` false (`mapLoaded`), runs
  `SceneBeginning.module`, then every way through it reaches the one node that releases the `SceneBeginning` pause, and
  after it the sequence that closes the HUD and the loading screen (`CloseLoadingFade.module`). New games, saves loaded,
  travels and retries all go through it. `content::ainb::hold` puts the game's own wait-while loop (a bool selector fed
  by `SeqQueryGetNonStructGameDataBool`, an end going back to it at the next update) before that release, waiting on
  `Longshot_MapHold`: a session flag of Longshot's own, added to the game's flag list by a typed patch of the merge,
  false unless the host sets it (the game's `Sequence_IsAlreadyResetForLoadSave` was tried first: a new game's own
  reset leaves it true, and the first map's screen stayed up for good). `api::map_hold` makes the changed graph when
  the layers are built (one of the merge's files, in `modcache/files/` under its bytes' hash, so a rebuild never
  writes over the one the running game is served) and adds the flag. The resource size table is fitted to it: served
  larger than its entry, the game's load of it fails and no title starts, so a start whose fitted table cannot be
  served has no hold. The services set the flag from
  the frame after `mapLoaded` while a hold of that load is held (never during the load, before the change has read
  it), 10 s at most, and clear it when the last goes, the next load begins or the holding mods stop. A flag that could
  not be cleared is cleared again each frame until it reads false (left true, the screen would never go). Held, the map is loaded and the scene's
  pause keeps Link and the world still under the screen. The graph waits only on the ways without a boot event: a
  map's own boot event (a new game's opening, a story scene) and an entrance's arrival walk have
  their choices read as the graph goes by (a wait before them changed the way taken: a new game, and an arrival, stayed black; played 2026-12-08). The
  arrival waits in its own flow instead (`Event/EventFlow/Dm_SY_BancChangeArrive.bfevfl`,
  `api::map_hold::arrival_patch`): at its start, while the flag is set, its own fade goes black at once and it waits a
  frame at a time, then it fades in and goes on as the game's. Every travel's arrival event (`game_core::travel`'s
  table, `KakarikoVillage_Arrive`, `FromHyruleField_ArriveGerudoValley`, ...) is a row of `RSDB/EventSetting` that
  starts this one flow at an entry point of its own: all are patched: the entry points those rows name, and any other no
  event of the flow calls (`content::evfl::started`). Loads that open with another flow are not held: a new game's opening, the story
  scenes, the warp songs (`OcarinaWarp_Arrive`) and Farore's Wind (`FaroreWindArrive`). A hold on such a load is told
  in the log with the event (`Sequence_ReservedBootEventName`).
  Served only at a start where a loading mod may call `holdMap` (it asks for `state.write` and its scripts name
  `holdMap`: the loader's `may_hold_map`); every other start, modded or not, is served the game's own graph, flag list
  and arrival flow, and `has("game.holdMap")` is false there. It is true only once the graph, the flag and the arrivals
  were all made and published; a rebuild while the game runs serves the hold only when the start did (the game read
  its flag list then). `LONGSHOT_MAP_HOLD=0` leaves the changed graph, the
  flag and the arrival's wait out even then. A load seen late (it began and ended between two polls) may
  have passed the wait before the flag is set: that load is not held.

- **A skip prompt** (`game.skipPrompt`) is the game's own over a mod's cutscene. Over the game's events the prompt
  is its event skip controller's (a table at `0x84b41598`, its per-frame update `f_80592700`): the top face button
  (sead bit 3) shows `UIEventSkipScreen` (the layout `EventSkip_00`: "Skip" and Plus's icon at the bottom right) for
  180 of the game's frames, and Plus (bit 10) while it shows skips (the event fades out and takes its short edge; one
  tap does it, played 2026-12-08). That controller updates only while one of the game's events plays (a trace of
  plain play never enters it), so a mod's scene has none: `game_core::skip_prompt` does what it does with the same
  screen, found with the controller's own find (`skip.screenFind`, `f_828a87d0`: the screens' index by the name's
  hash, cast to UIEventSkipScreen) through the UI's screen manager (`saves.screenMgrRef`), its guide kind set as the
  controller's `f_833fbed0` sets it (`+0x2b8`, 9 for a press), opened and closed with the screen's own `+0x28 (1)` and
  `+0x30 (-1)`. An event that begins under a mod's prompt gets the screen: the mod's prompt is closed once, and at each
  update the event's controller opens a screen it wants shown (by itself as the event begins, kind 3, or on a press,
  kind 9) and finds closed, closing or asked to close. The services step it each frame in the acquire phase while a
  prompt is open, with the player's buttons read before any mod's filter (a scene keeps the controller from the game);
  an open prompt turns the pad watch on. The game has read a press before the services see it, so Plus is kept from the
  game (`host_sys::input::pad_publish`'s consumed buttons) from the frame the prompt shows, not from the press, and a Plus down
  while it was kept stays kept until it is let go: the pause menu, which the game's own events keep shut, would open on
  it in plain play. Debug > Skip cinematics (the developer mod's `skip_cinematics`, `game_core::session::skip_cinematics`)
  skips the game's `Dm_*` events after its fade-in grace (`EVENT_SKIP_GRACE_NS`, `event.skip`); with it on, an open
  prompt skips by itself once open that same grace (`Prompt::skips_by_itself`), so a mod's scene follows the setting
  too. The fake game has the screen (`skipPromptShown`, `allowSkipPrompt(false)` for a build without it, and
  `skipCinematics` for the setting).
- **A watched flag** (up to 1,024, `game_core::watch::FLAGS_MAX`, `flagChanged`'s and `flagsChanged`'s together) is
  read by its hash through `game_core::flags` once a poll and compared with the last read. The game's flags have many
  writers on many threads, so no writer is hooked: a change and its change back between two polls are not seen. The
  poll costs one read per watched flag every frame (a switch one lookup in the game's hash table, a number up to four);
  the service makes the watched list again only when the listeners change. `flagsChanged` is fired to each listener
  with a payload of its own, the changes of its list (`ScriptHost::fire_each`).
- **`paused`** reads the game's pause manager: the pause menu's types and the game over screen's are what its `game`
  means. Loads, warps and cutscenes pause too, and are not `paused`.

## Save storage

The storage service processes request and file observations before the frame's script callbacks. A request supplies a snapshot for ten seconds, which the progress file's open within that time claims. Without one, storage uses the working data at the successful close of `progress.sav`, preserving outgoing data first if a load or return to title intervenes. A power menu request that is withdrawn before any write takes its snapshot back.

The host distinguishes closing `progress.sav` from publishing that write with its matching `caption.sav`. Storage queues the separate mod file writes for the destination slot after publication. The frame's `saveWriting` callbacks run independently of this queue and its worker. [Save timing](../../modding/storage.md#save-timing) describes the behavior mods can rely on.

## The time of day, the wallet and Link's velocity

Three fields read from the game's code since 2026-11-20, each absent (null) when its read fails:

- **`state().timeOfDay`**, 0 up to 24: the world's clock as `QueryWorldGetCurrentTime` reads it (`game_core::state::hours`).
  The world's holder, the world, its clock and the clock's record are followed pointer by pointer, and the read is
  made only when the clock's time method in its vtable is the one the build's locations name
  (`state_worldClockTime`). The record holds whole seconds since midnight in one of two fields, chosen by a flag bit,
  taken modulo a day. Not read on the title screen.
- **`player.state().maxRupees`**: the wallet's size, the Int flag the pouch's caps' struct names for its member Rupee
  (`0xe0010a50`), which `QueryIsRupeeMax` (f_80a876a0) compares the rupees with. Left out (0) while the game has not
  set it.
- **`player.state().velocity`**: the linear velocity, in metres a second, of the body of Link's character
  controller, reached through his actor's components. Read only when the controller's `ChangePosition` method is the
  game's (`actors_cctChangePosition`), and only while he is present; finite and within 10 km/s, else not read.

## Link's air peak

**`player.state().airPeakY`** (since 2026-12-07), metres: the highest y Link reached since he last stood on the
ground, a float of his life component (`game_core::player::air_peak`, build e0f3ccfa). The life component (his
components +0x2b8) keeps its internal damage calculator at +0x1338; the calculator's +0x560 (the component's +0x1898)
is the peak, and +0x564 how far below it he is now. His life component's update (f_804a49e0, called with it by
f_82c43dd0) and the calculator's (f_804a3ed0) set the peak to his y (his actor's +0x320) while he stands, and to the
greater of it and his y in the air state; the fall damage (f_804a2740, the site `rules.fall`'s function) compares the
distance with the parameters' FallHeightThreshold, then deals FallDamageMin plus FallDamagePerMeter for each metre
past it. Sampled on his own thread at his update's site (`player.update`, `game_core::player::seen`), when the
component is of the life components' class (`rules_lifeVtable`) and the calculator's actor (+8, the component's
+0x1340) is him; finite and within 1,000 km, else null. The sample and the actor it is his for are published as one
pair (a sequence count around them), and `player.state()` reads that pair, never the guest's float from another
thread: a byte copy there could mix two of the game's stores, and the main thread never follows his life component's
pointer (a map's teardown can release that memory). Null while he is not present, or when the pair is another actor's.

The game keeps the same point in his player object (his components +0x358, its +24 him): the point his fall is
measured from at +0x18d0 (three floats, its y at +0x18d4), its y again at +0x18ec, and how far below it he is at
+0x190c. f_8061cea0 sets the point from his position (actor +0x31c) while he stands. The life component's peak is
made from it each frame: a write of the life component's peak alone held for one frame in a game run (2026-12-07), then
read the player object's again.

**`player.resetAirPeak()`** queues an actor write for Link (`WriteKinds::AIR_PEAK`, by his address), which the site
`actors.write` makes at the entry of his next update, on his own thread: his y (actor +0x320) into the player object's
+0x18d4 and +0x18ec and the life component's peak, before his update reads them; nothing when either object's actor
is not him or any of the three cannot be written (all checked before the first store). On the ground the game sets them again anyway; in the air the peak grows from there and a fall is
measured from there. Two writes did not hold, both seen in game runs (2026-12-07): from the main thread at the frame's
writes, his update in progress had read the peak already and stored the greater of it and his y after the store; and
the life component's alone was made again from the player object's the next frame. With all three, a reset 0.5 m into
a 3 m drop held the new peak to the landing, which then put it at his y.

## Link's speed rates and his gait

(The rate of his rolls, `player.setRollRate`, is another: [Link's roll](actors.md#links-roll).)

**`player.setSpeedRate(rate, { gait })`**: each mod holds its own rates, one on every path and one for each gait
(`api::services::actors`, `speed_holds`, each hold's release a live effect undone when its mod stops; a call outside
play is false). The API multiplies the mods' rates together, on every path and for each gait (every path's times the
gait's), into the core's (`game_core::debug::set_mod_speed_rates`, 1 when none): as the sum of their logarithms, kept
from 1/16 to 4 before it is raised again (`mod_rate_of_logs`), so 64 holds of 4x stay 4x and rates that cancel cancel
exactly; Movement speed (1 to 4 times) cannot bring a product past those bounds back inside 0.25 to 4. Link's update (`player.update`, the Debug tab's tools:
`Tools::player_speed`) multiplies them into the Cheats mod's Movement speed (`speed_percent`, an input movie's while
one plays): `speed_rates`, one rate with no gait (Movement speed times every path's) and one for each gait (that times
the gait's), each kept from 0.25 to 4 (`combined_speed_rate`). His update notes his character controller while a rate
is not 1 or his gait is classed, and the four speed sites (`player.speedMove`, `player.speedMoveOther` in metres a
frame, `player.speedSet`, `player.speedSetComponent` in metres a second) take the speed the game sets on that
controller (`cct_speed`): they class his gait from it, then scale it by the rate for that gait, in the same call, so a
gait's rate is on his speed with no frame's lag. They scale only while the player steers him and only a speed of 15
m/s or less (a ledge climb's frame sets some 55). Movement speed alone is as it was: 100 to 400%, never below 1, never
capped; with it at 100% and no mod's rate, `combined_speed_rate` returns 1 at once. The mods' rates are not logged at
Link's update (a mod may change its own every frame); the API logs each hold and its release.

**His gait** (`player.state().gait`) is classed only while a mod wants it: one holds a rate for a gait, or a running
mod requires `player.state.gait` (the API works it out as the holds change and each frame, `gait_wanted_publish`, and
hands the core one flag, `set_gait_wanted`). While none does, his update reads one flag for it and nothing more (no
age, no controller found for it) and the sites class nothing. It is classed at those sites from the game's own speed, before any scaling
(`gait_of`): its share of his run for his age now (`own_speeds`: the run speeds of `game_core::layout::debug`, child
4.5 m/s, adult 5.4, his sprint 1.18 his run, measured in runs on 1.1.1, build e0f3ccfa) is a walk below 0.8, a run up
to 1.09 (between his run and the game's sprint) and a sprint from there; below 0.05 m/s, above 15 m/s or with the
stick not held, none. His update reads his age (`Sequence_IsChildhood`) and his run into `RUN_NOW`; on another build
it is 0 and nothing is classed (`speeds_known`; the features `player.state.gait` and `player.speeds` are absent). The
gait is kept with the number of his update it was classed in (`GAIT_SEEN`, `LINK_UPDATES`): `gait_now` answers it
while it is from his last update or the one before, none after that (he left the ground, a ledge, a cutscene). Each
change is logged at his update, at most four times a second: `player: gait run at 4.48 m/s, 0.996 of his run (4.5
m/s)` (a debug line), which shows where the game's own speeds fall against the thresholds.

"Steers him" is `hos_move_stick_held` (`host/nn_hid.c`). On a live read it is set from the stick **before** the mods'
pad filters (`hos_pad_hook`), so a stick only a mod's `input.pad.intercept` pushes does not count. While an input
recording records or plays, a frame's later reads and every played read take the frame's stick from the recording
(`hos_input_movie_begin`), which is the stick as recorded **after** the filters: there a filter's stick counts. A
recording keeps Movement speed's percent (knob 36), not the mods' rates: in a replay the mods hold theirs again, live.

## Event flows

`eventStarted`, `eventEnded` and `flowStep` (`game_core::flows`). The game runs its flows with NintendoWare's evfl
library; `FlowchartContext::ProcessContext` (`f_81248840` in e0f3ccfa) steps each work item of a context. For a query
(a switch event) it finds the actor's query by name, calls it, and matches the answer with the event's cases; for an
action it finds the actor's action by name and calls it with a done handler. The structures are the `.bfevfl` file's,
relocated in memory (every offset a pointer is a pointer; `content::evfl` reads the file).

| Site | At | Registers |
|---|---|---|
| `flows.query` | `f_81248840` +0x258, just after the query returned (before `mov w22, w0`) | `x19` the context, `x21` the event (`ResEvent`), `x25` the work item, `w0` the answer |
| `flows.action` | `f_81248840` +0xb60, before the action's lookup (before `mov x0, x24`) | the same, `x8` the action's name |

- **A step** is read on the game's thread from the work item (its first word the flowchart's binding, whose first word
  is the `ResFlowchart`: name +0x20, actors +0x28 at 0x38 each) and the event (name +0x00, actor index +0x0c, action or
  query index +0x0e, parameters +0x10). An actor's name is +0x00, its sub name +0x08, its actions' and queries' name
  tables +0x18 and +0x20. Parameters are a container (type 1, count at +2, its names' `ResDic` at +8, items' pointers
  from +16); an item's type is its first byte, its value (or an array's count at +2, items) from +16. A `ResDic`'s
  entry 0 is its root: the names are entries 1 to n. Names are bounded to 255 bytes, 64 parameters, 16 array items.
- **The steps are queued** (256 between two takes, more counted and dropped) and taken by the API at the acquire phase,
  after the frame's other events. The sites are owned only while a mod listens to `flowStep`, `eventStarted` or
  `eventEnded` (an event whose context cannot be read is named by its first step), and both are placed. A step is kept
  only in the watch's generation it was read in, checked under the queue's lock, so a step a site read before the watch
  went off is never handed to a later listener. The first step seen logs `flows: first step seen here:`, whose thread
  prefix names the thread the flows run on. Both rows are `require = false`: a build with no place for them has no
  `game.flowStep`, and tells an event with no context inline unnamed (only a step leads to that context).
- **The event playing** is EventMgr's (`state.eventMgr`, the pointer `game_core::state::event` reads). Its flowchart
  context is inline in that event, but at an offset that depends on the event's kind (+0x13c8 in the title's event,
  +0x1398 in a save's load, +0x2828 in the boot's, as the step sites' `x19` showed in game). It is found by its +0x48, a
  word that points back to the context, searched for between +0x1000 and +0x3000 of the event and checked by the names
  it gives. The search is made at each sample until it finds one, copying the range without faulting (the event may be
  smaller than it, and what follows given back); the one found is kept for the event while it still points to itself.
  The context's flowchart index and entry point index are its +0x88 and +0x8c, its flowchart bindings at +0x28 (0x30
  each), and the entry point's name is entry index + 1 of the flowchart's entry points' `ResDic` (+0x38).
- **An event with no context inline** (a map change's `Dm_SY_BancChangeGo`, and in some runs the save's load): in
  game its context was elsewhere (0x28f8 to 0x3588 below the event), with pointers to it in the event (at +0x3988,
  +0x14f0 and +0x1d28 for a map change's; only at +0x4540, +0x7ec8 and +0x8b90 for a load's). A step's context (`x19`)
  is the event's when it is inline or a word of the event's first 0x10000 bytes points to it; an unnamed event takes
  that context's names, or else the flowchart of its last step. The save's load can take all its steps some frames
  before its event is seen, so the contexts of the last 120 frames' steps (16 at most) are asked at each frame an
  event's start is held. When an event ends, the contexts that stepped while it played, and those it holds, are
  forgotten.
- **Start and end** (`api`'s `services::event_flows`): another event pointer than the last frame's is an end and a
  start. An unnamed event's start is held 60 frames at most.

## textShown

`game.textShown` lets a mod's filter change a message box's text. It is **Preview**: built and tested without the game,
not yet run in it, so the API's `features.rs` lists it as absent (`has("game.textShown")` is false). Two sites, both on the
game's job threads, are on only while something watches (`game_core::texts::watch`):

- **`text.opened`**, before the dialog's text lookup is tested (f_80a8c460 +0x50): the lookup answered 0, so the text is
  at the screen's text fields, from the file and label the call was given (x20, x21). The text (up to 4,096 bytes), its
  file and label are copied into a queue the main thread empties at the acquire phase. Nothing of the game is changed.
- **`text.set`**, before the screen's update hands the text to its letter animation's set-text (f_80795090 +0x4d0: x0
  the animation control, x1 the text, w2 its bytes). A text a mod changed has a buffer waiting, found by the text's
  hash and length: x1 and w2 are pointed at it. The pane keeps the pointer and copies nothing, so the buffer lives
  until that control's next text.

The buffers are a pool of 16 entries of 4,096 bytes from the system region, each free, filling, ready or shown; the
state is the only word both threads write, by compare-and-swap. A ready entry no set-text took within 600 frames is
freed.

### What a game run must show

- Whether a frame passes between the two sites. The filters run at the acquire phase between them: if the box sets the
  text in the same frame it took it, the change comes too late for that text, and the box needs holding for a frame.
- That a changed text is shown whole and the buffer is freed at the control's next text.
- That with no filter the sites stay off and cost nothing.
