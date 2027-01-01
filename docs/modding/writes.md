# Writes: changing the game from a script

A script mod with the permission `state.write` can change the game's flags (`flags.set` of `longshot/game`), three of
Link's values, his heart containers, his life and his rupees (`player.set` of `longshot/player`), and where he stands (`player.setPosition`).
This page says what is allowed, why some flags are refused, and what a write means for the player's save.
The tables themselves are in [the reference's Writes](reference.md#writes), generated from the same schema the game
and the fake game apply, so the three never disagree. The design is the
[Modding API Spec](https://git.magicbean.dev/MagicBeanDev/Longshot/wiki/Modding-API-Spec)'s 9.3 ("Writes check type
and range, and a short deny list covers flags a mod must not write blind") and 12.4, milestone M7's first piece in the
[Plan](https://git.magicbean.dev/MagicBeanDev/Longshot/wiki/Modding-API-Plan).

> **Status:** written and tested without the game (the fake game, and the runtime with a scripted game); **not yet run
> in the game**, but for `player.setSpeedRate` and `clearSpeedRate`: run in the game on Windows (walk, run and swim
> at 2x and 0.5x and after the clear, with the Cheats mod's Movement speed too, the hold let go when its mod stopped;
> Linux and the Steam Deck not yet; several mods' rates multiplied and the rates by gait not yet). `player.state().gait`
> read a full run as `"run"` in a game run on Linux; its walk and sprint, not yet. What a game run has to confirm for the rest is
> listed [at the end](#not-yet-checked-in-the-game).

## What a mod can write

| Function | Writes | Values |
|---|---|---|
| `flags.set(name, value)` (`longshot/game`) | any flag that is a switch, a counter or an enum, by its name, except the [deny list](#flags-no-mod-writes) | a switch 0 or 1; a counter a 32-bit whole number; an enum the hash of one of its value names (MurmurHash3 x86 32, seed 0, of the name: what `flags.get` reads, and `flags.enumValues` lists the names; `has("game.flags.set.enum")`); a flag with a [range](#ranges) within it |
| `player.set({ maxLife?, life?, rupees? })` (`longshot/player`) | Link's heart containers (`PlayerStatus.MaxLife`, quarter hearts), his health (`PlayerStatus.Life`) and the rupees he carries (`PlayerStatus.CurrentRupee`): the fields given, all of them or none | `maxLife` 4 to 80, whole hearts (a multiple of 4: 1 to 20 hearts); life 0 (a defeat, as `player.kill`) to his heart containers (`player.state().maxLife`, or the `maxLife` given in the same call); rupees 0 to his wallet's size (`player.state().maxRupees`) |
| `player.setPosition(position)` (`longshot/player`) | where Link stands in his map: his character controller is asked to go there at his next update, as the Debug tab's Mark and Return move him | metres, finite, within 1,000 km of the origin |
| `player.resetAirPeak()` (`longshot/player`) | the highest point of Link's jump (`player.state().airPeakY`), set to his y now, as the game sets it while he stands: a jump after it peaks from here, and a fall (his fall damage too) is measured from here. For a practice tool that measures each try from the same start | none |
| `player.setSpeedRate(rate, { gait })`, `player.clearSpeedRate({ gait })` (`longshot/player`) | Link's movement speed while the player steers him (walk, run, swim), held at `rate` times his own until cleared or the mod stops, as the Cheats mod's Movement speed scales it and multiplied with it; with a `gait` (`"walk"`, `"run"`, `"sprint"`), only while `player.state().gait` is that one. Each mod holds its own rates (one on every path, one for each gait), and every mod's multiply: Movement speed, the rates on every path and the rates for his gait now together 0.25 to 4 times his own. `setSpeedRate` is taken in play only (`false` outside it, and with a gait on a build where `player.state.gait` is absent). `clearSpeedRate` ends the mod's own hold for a gait, or with none all of its holds, at any time, a load too (`true` when it held one) | 0.25 to 4 |
| `player.roll(direction?)` (`longshot/player`) | Link rolls, locked on or not: the game's own roll, toward `direction` (degrees, as `Rotation.yaw`), or the way the stick is pushed, or ahead. A Promise of `{ done, why }` ([below](#links-roll)) | any finite number of degrees |
| `player.setRollRate(rate)`, `player.clearRollRate()` (`longshot/player`) | how fast Link rolls, his own rolls and the mods', at `rate` times the game's until cleared or the mod stops; each mod holds one rate, and they multiply, together 0.25 to 4. Taken in play only (`false` outside it); cleared at any time (`true` when the mod held one) | 0.25 to 4 |
| `world.travel(map, { starter })` (`longshot/world`), `player.setAge(age)` (`longshot/player`) | the map Link is in, or his age (the game's own `Sequence_IsChildhood`, then the map loaded again for that age): through the game's own map change, the event request an entrance sends, as the Debug tab's Teleport and Switch age do. [`world.destinations()`](reference.md) lists the maps | a destination's map; `"child"` or `"adult"` |

The first four, `player.setSpeedRate` and `player.setRollRate` return a boolean: **`true`** when the write is taken, **`false`** when the game is not in play now and nothing was
written (see [When](#when-a-write-lands)). A rule a write breaks whenever it is asked (the deny list, a kind no mod
writes, an enum whose values are not known, a value out of range) throws instead. For `player.resetAirPeak()`, `true` means the reset was accepted into the
queue for Link's next update: one he does not take within three frames is dropped. It is a write of its own, never
joined to the mod's other writes to him, and counts toward the writes to actors a mod may make each frame (64): past
them, or with the game's table of waiting writes full, it throws `LimitError`.

```js
import { flags } from "longshot/game";
import player from "longshot/player";
import log from "longshot/log";

if (!player.set({ life: 12, rupees: 50 })) log.debug("not in play: try again later");
flags.set("example.switch", 1);
```

`player.set`'s fields are each `flags.set` of the flag the field is, with the same checks: a mod that writes
`PlayerStatus.Life` by name meets the same range. Every field given is checked before any is written, so a refused
field leaves the others unwritten too. A field left out (or `undefined`) is not changed; a field `PlayerChanges` does
not have is an `ArgumentError`.

**The permission.** Each needs `state.write`, which the player is told as "Can change your game and what gets saved",
a medium risk (the spec's 12.4). Ask for it in `mod.toml` beside `state.read`:

```toml
permissions = ["state.read", "state.write"]
multiplayer = "all"
```

Without it every write throws `PermissionError`, before anything else is looked at. A mod that changes the game is not
`"local"` (the default `multiplayer`): say `"all"` or `"host"`, or the manifest is refused
([manifest.md](manifest.md)).

## When a write lands

Your script only ever runs at the frame's serial point on the game's main thread (the `acquire` phase), and so do its
writes. Two rules say when:

- **Only in play.** A write is taken only while `state().mode` is `play` (Link in a map, nothing loading, no event or
  movie playing). On the title screen, the file select, in a load, the pause menu or a cutscene, the call writes
  nothing and returns `false`: a "not now", which a mod waits out (as [rupee-rain](#an-example) does by checking the
  mode first) rather than catches. In a load the game is replacing the very data a write would change, and on the title
  screen the flags still hold the last save's values, which the file select is about to load over.
- **Reads within a frame see the frame's snapshot; writes take effect by the next frame.** A taken write is checked at
  the call and made **after the frame's `update` listeners** (every mod's) have run, at the same phase, in the order the
  calls were made, so a later write of the same flag wins. Within the frame, `player.state()` and `state()` are the
  frame's frozen records, and `flags.get` reads the value before the writes: every mod sees the same frame, whatever
  the others write. From the next frame on, reads see the new values.

How the game takes it: a **switch** (a Bool flag) goes through the game's own setter, the one it uses itself, and a
**counter** (an Int flag: rupees, keys, the game's other counts) through the game's own adder, by its difference from
the value it has; both also queue the save's copy and are applied at the game's next update (#3719: a counter written
in place was not in the next save). Link's life and magic are the exception: written in place, as they are kept up
against his own records frame by frame. Either way the next frame reads it.

**A speed rate is a hold, not a queued write.** `player.setSpeedRate` follows the first rule (taken in play only, `false`
outside it), but nothing waits for the frame's writes: a taken call sets the rate at once, in Longshot's own state, and
Link's next update takes it, and each update after it, across maps and loads, until it is cleared.
`player.clearSpeedRate` is not a write either: it ends the mod's own hold at any time, in a load or on the title
screen too. From his next update his speed is what the Cheats mod's Movement speed and the other mods' rates make it:
his own at 100% with no other rate, twice it at 200%, as before the hold (all of them multiply while it lasts).
Neither counts toward the frame's 64 writes, and the table below is the flags' and `player.set`'s.

**A roll rate is the same kind of hold.** `player.setRollRate` is taken in play only and lasts across maps and loads until
`player.clearRollRate` or the mod's stop; neither counts toward the frame's 64 writes.

**A lock-on block is a hold too.** `player.blockLockOn()` returns a handle at any time, in a load too, and Link's next
update keeps him from locking on, and each update after it, across maps and loads, until the last block any mod holds
is released or its mod stops ([Link's lock-on](actors.md#what-link-is-z-targeting)). It counts toward no frame's
writes. `player.blockLockOnGuard()` holds his guard at a lock-on down the same way, and its handle's `setGuard` gives it
back and takes it again ([a lock-on without the guard](actors.md#a-lock-on-without-the-guard)).

**What is refused, and how.** In this order (the game and the fake game alike):

| Check | Result |
|---|---|
| the permission `state.write` | `PermissionError` |
| the flag is on the [deny list](#flags-no-mod-writes) | `WriteRefusedError`, `reason` `"deny"` |
| the game is not in play | `false`, nothing written |
| the flag does not exist in this game build | `UnknownNameError` (`player.set`: `false`, its flags are not there now) |
| the flag is not a switch, a counter or an enum (a text, a float, an unsigned number) | `WriteRefusedError`, `reason` `"kind"` |
| the flag is an enum whose values the game's flag list does not name (or the list cannot be read) | `WriteRefusedError`, `reason` `"unlisted"` |
| the flag is an enum and that list is still being read, in the game's first frames | `false`, nothing written |
| the value is outside the flag's kind, or its [range](#ranges), or is the hash of none of an enum's values | `ArgumentError` (for an enum, it names the values) |
| more than 64 writes queued in one frame, all mods together | `LimitError`, nothing of the call written |

`WriteRefusedError`'s `flag` names the flag (for `player.set`, the flag its field is) and `reason` says why. (It is
`flag`, not `name`: an error's `name` is its class's.)

A value outside the range is **refused, not clamped**: the mod learns it asked for too much, and nothing changes.
Clamp it yourself (`Math.min(p.rupees + 5, p.maxRupees)` (from `player.state()`)). The error's message says which rule refused it.

## Link's roll

```js
import player from "longshot/player";
import { update } from "longshot/game";
import log from "longshot/log";

player.setRollRate(1.5);                        // every roll from now: half as fast again
const { done, why } = await player.roll();      // the way the stick is pushed, or ahead; roll(90): toward +x
if (!done) log.info(`no roll: ${why}`);
update.on(() => {
  if (player.state()?.rolling) { /* he rolls, by the button or by a mod */ }
});
```

`player.roll()` starts the game's own roll where the player's button would give something else: locked on, where it is a
side hop, a backflip or a jump attack; with the sword in his hand; beside someone to talk to or something to pick up. It
does not put him in a state the game would not: each of Link's actions asks the game's one question whether he rolls
now, and the call answers the player's part of it (the button, the stick, the lock-on, the sword, the prompt). What
stays the game's is whether that question is asked at all (not in the air, in water, on a ladder or a horse), that his
hands are free and that he has not just hopped.

- **It waits 0.1 s of play** for the game to allow the roll, as the roll's button is remembered, and at least two of
  Link's updates, so longer when frames are slow; then it settles with `done` false, sooner when play stops. It settles
  with `done` true once the roll began (one the game agreed to just before a pause: once play goes on);
  `player.state().rolling` says when it ends.
- **One at a time.** While a roll asked for waits, another call, this mod's or another's, settles at once with `done`
  false.
- **A direction is kept**: with one given, the stick does not turn the roll. With none, the player steers it.
- **`rolling`** is true from a roll's start to its end, a bump into a wall that ends it too, and false in a hop, a
  backflip and a jump attack.
- **The rate** is on the roll's animation, which is what carries him: on level ground he covers the same distance in
  1/`rate` of the time. A roll the player runs on out of loses a frame or so of its way, which shows at a high rate (at
  rate 4 it goes 71% as far at 30 fps and 89% at 120). Over a bump a fast roll can leave the ground and land further on.
  `setSpeedRate` scales how far he gets as well.

Features `player.roll`, `player.setRollRate` and `player.state.rolling`, for a game build that has them.

## Flags no mod writes

The deny list is short on purpose: it is the flags that Longshot itself drives or relies on, and flags whose change the
game cannot recover from. The host compares a flag's hash, not its spelling, so a name that happens to hash the same
is refused too. The full text is in [the reference](reference.md#flags-no-mod-writes).

| Flag | Why |
|---|---|
| `Sequence_IsChildhood` | Link's age. The game changes it only together with a map change that loads the other age's Link and map; written alone it leaves the wrong Link in the map, and a save that loads him there. Longshot's own Debug tab writes it only with that map change |
| `Sequence_IsLoadingBanc` | Whether a map is loading. The game's loader owns it, and Longshot's teleport and `game.state()` read it to keep out of a load |
| `MapIconDeactivateByAreaActor` | A saved switch that hides the minimap in certain areas. Set anywhere else, the minimap stays hidden in that save for good (the bug the Debug tab's teleport works around) |
| `OptionData.VoiceLanguage` | The Voice Language option, which Longshot follows to load the matching voices: a mod would change it under the player's choice |
| `OptionData.CameraRotateSpeed`, `.ControllerRumble`, `.DisplayMode`, `.LockOnType`, `.OcarinaKeyAssign`, `.OcarinaSongEstimateMode`, `OptionData.ZeldaNoteState` | The player's own choices, in the game's options |

Every other switch and counter can be written. That includes progress (a song learned, a chest opened, a boss
beaten): a mod can change a playthrough in ways the player did not plan, which is why `state.write` says "what gets
saved", and why a mod that changes progression should say so in its description.

## Heart containers

`player.set({ maxLife: 40 })` gives Link ten hearts (`maxLife` is in quarter hearts, as `life` is). Three things to know:

- **Life goes with it.** `life` given in the same call is bounded by the new `maxLife`, so `player.set({ maxLife: 40, life: 40 })`
  adds hearts and fills them. A `maxLife` below his life lowers his life to it (a `flags.set` of `PlayerStatus.MaxLife` does too); a `maxLife` that
  leaves his life as it is leaves it.
- **Whole hearts, 1 to 20.** Part of a heart, fewer than 1 heart or more than 20 is an `ArgumentError`, never clamped. The
  top, 20, is this API's own bound (a full HUD row is the game's to confirm: [not yet checked](#not-yet-checked-in-the-game)).
- **The pieces-found count follows the hearts.** The game gives a heart with a Heart Container or a fourth Piece of
  Heart, and `player.state().heartPieces` is 4 × (hearts − 3 − the boss containers taken) + the pieces held. Hearts a mod
  sets count in it as found (it is null whenever the counts no longer add up: fewer than 3 hearts, or fewer than the 3 he starts with plus the boss containers taken); a mod that takes hearts away or adds them takes that on, and says so in its description.

```js
import player from "longshot/player";
player.set({ maxLife: 4 * 10, life: 4 * 10 });   // ten hearts, all full
```

It undoes as every write does: turning the mod off puts the hearts back as they were, unless the game saved them.
A mod that raises the hearts for the length of a game mode stays within that.

**What the game does with it.** Link's heart containers are kept in three places: the flag `PlayerStatus.MaxLife`, his
life component's most life (the game copies it into the flag each frame, so a flag written alone is put back), and the
HUD's heart gauge, which draws from a copy of its own and takes the flags only when the game gives a heart. A write of
his hearts writes the first two, and then tells the gauge as the game's own `ExecuteStartRecoverOrAddHeartGauge` does
(`game_core::heart_gauge`); without that, hearts drawn went missing their fill and the gauge stuck for good after a few changes in
quick succession. The gauge is told once a frame, after that frame's writes, when his hearts changed in it; it plays its animation for the change.

## Ranges

| Flag | Values | Why |
|---|---|---|
| `PlayerStatus.MaxLife` | 4 to 80, a multiple of 4 | Link's heart containers in quarter hearts: 1 to 20 hearts, whole ones, as the game keeps them |
| `PlayerStatus.Life` | 0 to `PlayerStatus.MaxLife` now (in `player.set`, the `maxLife` given with it) | quarter hearts, never more than the hearts Link has; 0 defeats him through the game's damage path, as `player.kill` does, and is not undone |
| `PlayerStatus.CurrentRupee` | 0 to `maxRupees` now | the wallet's size (200, 500 or 1000 rupees), the same `player.state().maxRupees` reads |

Every switch is 0 or 1, and every counter fits 32 bits (−2,147,483,648 to 2,147,483,647), as the game keeps them.

## What happens to saves

A write changes the game's own data, and **the game saves its data as it always does**: the next save, by the player or
the game's own autosave, is meant to keep the change (a switch's, written through the game's setter, goes to the
save's copy with it, and so does a counter's, through the game's adder; Link's life and magic, written in place,
are [not yet checked](#not-yet-checked-in-the-game)). There is no separate copy:

- turning the mod off (or any stop of it) **undoes its changes not saved yet**, each only where the game still has the
  mod's value; changes already in a save stay ([lifecycle](scripting.md#undoing-a-mods-changes)). A mod whose folder
  is removed is off from the next start: what it wrote and the game saved stays;
- reloading a save made **before** the write gives the game back as it was;
- the game can set its own quest steps back when it loads a save: `Step_Meet_GreatFairy`, moved back from `Ready` to
  `NotReady`, was in the save file as written and read `Ready` again after the load, while six other enum flags, each
  moved one step forward, stayed. A mod that needs such a step reads it again after a load;
- the save's format does not change (a mod's own flags are its [save flags](storage.md#save-flags), kept beside the
  game's save, never in it), so a save a mod wrote to stays loadable by the unmodded game.

A debug mod (infinite rupees, full health) is therefore best played on a save you do not mind. The spec's profiles
(9.6: a mod that changes progression playing in a profile of its own, so the player's saves are never opened) are not
built yet; until they are, saying what your mod changes is up to you.

## Writes in dev mode, and in tests

Every write is recorded, taken or refused. In the game, the log has the first write each mod makes at info level
(`mod runtime: <id>: changed the game (state.write; later writes at debug): player.set PlayerStatus.CurrentRupee
10 -> 15`, logged when it is made, after update), so a bug report shows a mod wrote, and every write after it at debug
level; the host keeps the last 64 for dev mode. In the fake game, `game.writes`
has every attempt the test made happen, `result` `"ok"` (taken), `"later"` (not in play: `false`) or the error's name:

```js
assert.deepEqual(game.writes.map((w) => [w.call, w.flag, w.before, w.value, w.result]),
  [["player.set", "PlayerStatus.CurrentRupee", 10, 15, "ok"]]);
```

and `game.flag(name)` reads a flag as the game holds it after the mod's writes (the fake game makes a frame's writes
after its `update` listeners and their promises, as the game does). `game.setFlag(name, value, { kind })`
makes a flag of a kind (`"bool"` for a switch, `"int"` for a counter, the default, `"enum"` for an enum (its value a
name's hash); `"uint"`, `"float"` or `"text"` for the kinds no mod writes), and Link's life, heart containers and rupees are the flags `PlayerStatus.Life`,
`PlayerStatus.MaxLife` and `PlayerStatus.CurrentRupee` while he is in a map, as in the game (`setPlayer({ maxLife })` sets his
hearts for a test directly, with no range).

## An example

[rupee-rain](examples/rupee-rain) is a debug mod: while its switch is on, Link gets 5 rupees every half
second up to 999, then it turns its switch off. It waits outside play, clamps before it writes, and its tests check
each of those and when a write lands. [misbehaving](examples/misbehaving) breaks each rule on purpose, and its tests show the
error each one gets.

`world.travel` and `player.setAge` are asked, not written: each returns a Promise that settles `{ done, map, why }` once
the game took the ask at Link's next update in play (or did not: an event playing, another travel asked after it, his
age having no map at that destination, 30 s without play). One travel waits at a time for the whole game, and the game
takes one every 8 s. Link arrives at the map's first entrance, or at the start position `{ entrance }` names, as the
game's own map changes do (`world.travel("DeathMountainTrail_Adult", { entrance: "DodongoCavernFront" })`); an entrance
is a name of 1 to 127 ASCII letters, digits, `_`, `-` or `.`. `player.setPosition` after `mapLoaded` puts him anywhere
else a mod wants. A travel goes to the map of Link's age, but an entrance is the named map's own: one asked for with
the other age's map is refused (`done: false`, `why` names the map of his age), when it is asked if his age is known
then, else when it is sent. A start position the map lacks is not checked first: the game has been seen both to refuse
it (Link stays; the travel settles with `why`) and to take the travel, Link arriving at the map's own arrival.

A door that a mod sends Link through gives its actor's key as `starter` (`has("world.travel.starter")`): the
game walks him through it as it fades. An input recording keeps the travel, not its starter: replayed, Link starts it.

```ts
import { list } from "longshot/actors";
import log from "longshot/log";
import world from "longshot/world";

// Link leaves for another map by the doorway nearest to him (`state.write` and `actors.read`)
async function leave(map: string) {
  const here = list({ type: "Player" })[0]?.position;
  const doors = { file: "FieldAndDungeonEntranceEventRequestActor", nearest: true, limit: 1 };
  const door = here && list({ ...doors, near: { position: here, within: 20 } })[0];
  const { done, why } = await world.travel(map, door ? { starter: door.key } : {});
  if (!done) log.info(`still here: ${why}`);
}
```

For an action that belongs to the current map, use `world.travel(destination, { whileHere: true })` or
`player.setAge(age, { whileHere: true })`. List the corresponding feature in the manifest's `requires` or check
`has("world.travel.whileHere")` or `has("player.setAge.whileHere")` before calling. If the action needs the guard
and that check fails, skip the request. Older APIs may ignore the extra argument or reject the option. A build
that knows the option but cannot provide the guard raises `NotAvailableError` when asked to use it.

The call requires play and a known player and map. An observed load, event, return to the title, change of working
save, map, age or player, or stopping the mod cancels the waiting request. Withdrawing `state.write` cancels it
even if restored in the same frame. A long pause can lose the current player. The game checks the player, map, age
and load state again when taking the request. A cancelled request settles with `done: false` while the mod runs.
Once the game takes a trip it cannot be withdrawn. Check `mapLoaded` and `game.state()` for the actual arrival.

Leave both options out for a randomizer's starting age or another request that should wait for play.
By default the other age uses the usual entrance, including the Market fallback. The API tracks up to
eight unresolved requests across both calls. A ninth refused at capacity leaves the last accepted ticket in place.

On a build with `player.setAge.keepPosition` use
`player.setAge(age, { whileHere: true, keepPosition: true })` to carry the departure point through the map change.
Require both options in the manifest. The game still loads the other age's map and player. When both destinations
are the same map or its child/adult versions and the arrival is a normal doorway walk, the walk is omitted
and the game receives the departure point at its own player placement. A different layout, a special arrival
event or the Market fallback keeps the ordinary arrival. No terrain check is made. Water, ground, obstacles and
gravity can move the player after placement. The Promise reports the trip, not the final position. A missing
player or an interrupted arrival never triggers a later scripted move.

## The world's state

`world.setState(name, value)` (`longshot/world`) turns a part of the game's story state on or off by name, for a
randomizer's settings: each name is a few of the game's saved switches, written through the game's setter, in play
only. `world.states()` lists the names, `world.state(name)` reads one (null with no save loaded).

| Name | On means |
|---|---|
| `openForest` | the Kokiri Forest's exit is not blocked |
| `openDoorOfTime` | the Door of Time is open |
| `kakarikoGate` | the guard lets Link up Death Mountain |
| `gerudoCard` | Link has the Gerudo membership card (the guards are friendly) |
| `ganonCastleGate` | Ganon's castle's main gate is open |
| `trialForest` ... `trialLight` | one trial's barrier is down |
| `trialsCleared` | the tower's barrier is gone |
| `ganonBossKey` | Link has Ganon's boss key |

The names are this API's own. The host knows each state's flags by their hashes only (the game keys its flags so), and
checks them in your game when you ask: a flag your game has not leaves the state null and unset. A test sets them in
the fake game by those hashes (`WORLD_STATES` of the mod tools' `lib/services.js`).

Not there yet: Zora's Fountain (King Zora's moved state was not found), the rainbow bridge (the game shows it at a step
of the `Step_Defeat_Ganon` story enum, whose values are not named here yet) and the carpenters (counters and four switches not
named with certainty). The game's level logic may write a flag back: set the state at a new playthrough's start. What a
run must confirm is in [the reference](../dev/reference/world.md#the-worlds-state).

## The clock

`longshot/world` sets the time of day and how fast it runs. The three that change it need `state.write`, and
`world.timeScale()` needs `state.read`, as `game.state().timeOfDay` reads the time. `has("world.setTimeScale")` and the
others (`longshot`'s `has`) say whether this build has them: in one that does not, a call throws `NotAvailableError`.

| Function | What it does |
|---|---|
| `world.setTime(hours)` | Sets the time of day at once, through the game's own set of its clock (`ExecuteWmSetTime`): the sky, the people's schedules and the shops follow. True when set; false outside play and while the story holds the clock (below) |
| `world.setTimeScale(scale)` | How fast the time of day runs from the next frame: 1 the game's own, 0.2 a day 5 times as long, 3 three times as fast, 0 stopped, at most 60 |
| `world.holdTime(hold)` | Stops the clock while any mod holds it (`true`), whatever the speeds; `false` or the mod's stop lets it go |
| `world.timeScale()` | The speed the mods run the clock at now, all of theirs together (`state.read`) |

```js
import world from "longshot/world";

world.setTimeScale(0.25); // a day and night of about 48 minutes of play
world.setTime(20);        // straight to 20:00
```

The speed is the game's own step of the time of day (the 2 game seconds a frame it adds at 60 fps), multiplied at the
site `frame.wholeTimeOfDay` with its fractions kept, so a slower day keeps its length at any frame rate cap and Game
speed. Only the clock changes speed: Link, the people and the story keep theirs. What the game counts from the same
step goes with it. The game's own jumps of the time (the Sun's Song, a story's place, `setTime`) are not slowed.

Each mod has a speed of its own, and the clock runs at their product (0.5 and 0.4 make 0.2), so the order the mods
start in does not matter. A mod's speed and its hold end when it stops, or when the
player takes its `state.write` back. `game.hourPassed` tells each whole hour
that passes, and a [content flag](content.md#flags-that-follow-the-clock) can be bound to hours of the clock
(`bind: { hours: [20, 6] }`).

The story holds the clock twice: at 6:00 until Link first comes to Hyrule Field, and at 20:00 on his first night as an
adult. The game drops a time set meanwhile, so `world.setTime` sets nothing then and returns false. It never lets the
hold go: that is a flag of the player's save. Set the time again later, on `mapLoaded` for example.

The player's cheats (Debug > Cheats) come on top of the mods. **Day speed** multiplies with their speeds, 60 at most in
all, and **Freeze day passage** stops the clock whatever they are. `world.timeScale()` counts neither, so a mod doesn't
work against a cheat the player chose.

## Not written, and why

| What | Why not yet |
|---|---|
| Link's position as a flag | Not a flag: `player.setPosition` moves him through his character controller's own method, as the Debug tab's Mark and Return do, within his map (a change of map is the game's own event's) |
| Link's velocity | Read (`player.state().velocity`, his controller's), not written |
| The wallet | Read (`player.state().maxRupees`), not written; it bounds the rupee range |
| Options, floats, texts and other kinds of flag | Their meanings are not known well enough to check a value; refused with `WriteRefusedError` (`reason` `"kind"`) |

## Not yet checked in the game

These need a run in the game before the writes leave preview:

- Link's gait (`player.state().gait`): a slow walk read as `"walk"` and a sprint (the dash held) as `"sprint"`, child and
  adult; a rate for one gait (`setSpeedRate(rate, { gait })`) only while he moves at it, and several mods' rates
  multiplied (a full run read as `"run"` in a run on Linux);
- a switch written through the game's setter shows up by the next frame, and is in the next save;
- Link's life and magic, written in place, are in the next save;
- the HUD follows a life or rupee write (the hearts and the rupee count redraw). It follows a `maxLife` write: run in the
  game on Windows with up to 20 hearts, set every frame at random (the game's own heart gauge is told, below). The pause
  menu shows the hearts written, and a save keeps them through its reload (run in the game on Windows, 2026-12-10). His
  life is not kept: the game starts a loaded file with 3 hearts filled, whatever was saved (2 hearts of 7 saved came
  back as 3);
- the moment a write is made (after the last `update` listener, at the acquire phase): that the game's own update in
  that frame does not overwrite a counter the mods just wrote. Link's life is the exception found so far: the game copies
  his life component into `PlayerStatus.Life` each frame, so a write of the flag alone was undone a frame later (the
  feature suite's first game run, 2026-11-20). A write of his life (`player.set`, or `PlayerStatus.Life` by name) now
  also sets his life component at his next update. The second run found the game's copy comes before that update, so
  the flag read his old life for one frame after the write; for a few frames after one the host now sets the flag to
  his component's value at the start of the frame, before any mod reads, and logs what each frame found
  (`Link's life written ...`). His heart containers are a second: one frame after a write `PlayerStatus.MaxLife` still
  read the old value (PR 3656's game run, 2026-12-14), so they are held the same way (`Link's heart containers
  written ...`). In the run after it, every write of either read correctly from the first frame after it, with no
  frame of his life above his hearts;
- a rupee count above the wallet the player has: whether the game clamps it;
- `world.travel` and `player.setAge` from a mod (the Debug tab's and the tests' runner's are the same path): the map
  loads, the Promise settles `done` with it, a second travel asked before the first is taken settles the first
  `done: false`, and `setAge("adult")` on a new file's first frame in play (after the opening) reloads the Kokiri Forest
  as the Market's Temple of Time for the adult (the age switch's fallback destination), with the save keeping his age;
- the clock: `setTimeScale(0.2)` makes the sun move at a fifth of its speed at caps of 30, 60 and 144, `holdTime(true)`
  stops it, `setTime` moves it and the sky follows, and `hourPassed` tells each hour once (a jump's all at once);
- a flag bound to the hours when the hour turns while a map loads: the value the new map's flow reads first;
- what else the game counts from the clock's step (its second counter after the seconds of the day): whether any scene
  timer goes slower with a slower day.

## For people working on Longshot

The rules are `[[writable]]`, `[[deny]]` and `[[range]]` in
[`game/modapi/schema/game.flags.toml`](../../game/modapi/schema/game.flags.toml), each entry with its reason. The
schema crate puts them into the API's generated bindings (`api::bindings`: `FLAG_KINDS`, `FLAG_DENY`, `FLAG_RANGES`),
into the fake game's `schema.json` and into the reference. The game applies them in `api::services::writes`
(`game/crates/api/src/services/writes.rs`), from its own copy of the tables (`DENY`, `RANGES`), which a change of the
rules changes in the same commit; the fake game's `lib/services.js` applies them in the same order. Both queue what
passes and make it after `update` (`Services::writes_apply_step`, in the services' frame after the update event; the
fake game's `_applyWrites`). The writes themselves are `game_core::flags`': `set_bool_queued` (the game's Bool setter,
through `game_call`), `add_int_queued` (the game's Int adder, for a counter) and `set_int` (Link's life and magic),
called by `api::services::writes`. To deny a flag or bound one, add an entry
with its reason to the schema and to `api::services::writes`' table, and run `cargo run -p schema-gen`. `player.set`
takes the options record `PlayerChanges`, whose fields must be exactly the ranges' `field`s (the generator checks both
ways); a record parameter is the generator's (an options record whose fields the adapter hands over by name, as a
`Value::Record`, and the thunk checks: [the API schema](api-schema.md#rules-the-generator-enforces)).
