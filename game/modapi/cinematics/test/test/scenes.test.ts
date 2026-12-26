// The scenes in play, the mod installed alone (no campaign, no other mod): the test puts them in the registry src/main.ts
// reads, which adds them with `scenes.add`, and they play over the fake game when their trigger holds: a game flag set or
// at a value, Link entering the map, with `while` and `near`; once, or each time. The pause menu holds a scene; Plus
// skips one; a shot's NPC walks down to a lower point.

import type { Value } from "longshot";
import { animSlots, animation, direct, info, letGo, list, play } from "longshot/actors";
import { registry } from "longshot/mods";
import type { FakeGame, Tests } from "longshot/testing";

import type { Op } from "../src/main.ts";

/** This mod's id, as `directedBy` names it (`self` is the tests' own here). */
const thisMod = "test/scenes";

type SceneEntry = { readonly scene: { readonly [k: string]: Value }; readonly cinematic?: Value };

const FIELD = "TestField";
const OTHER = "OtherField";
const said = (game: FakeGame) => game.logs.map((l) => l.text);
const overridden = (game: FakeGame): boolean => game.camera.view?.overridden === true;
/** The mod's own flags as its save store keeps them now , in the game begun last. */
let G: FakeGame | null = null;
const own = (): { readonly [id: string]: number | undefined } => {
  const d = G?.storedData("save") as { readonly [k: string]: { readonly [id: string]: number } } | null | undefined;
  return d?.["longshot/cinematics:flags"] ?? {};
};

/** A scene of one still shot of `seconds`, in `map`, with `more` (its trigger). */
const shot = (id: string, more: { [k: string]: Value } = {}, seconds = 0.5) => ({
  format: "scene/1",
  id,
  map: FIELD,
  starts: { enter: true },
  shots: [{ for: seconds, eye: [0, 2, -4], look: [0, 1, 0] }],
  ...more,
});

/** A scene of a cinematic (its file inline in the entry). */
const cinematicScene = (id: string) => ({
  format: "scene/1",
  id,
  map: FIELD,
  starts: { enter: true },
  cinematic: "cinematic.json",
  origin: { at: [0, 0, 0] },
});

/** The mod started, a playthrough loaded, Link in the field at its origin; `scenes` added to its own registry (the
 *  test runs as the mod: its entries are its own). */
async function begin(game: FakeGame, scenes: SceneEntry[]) {
  await game.start();
  game.loadSlot(0);
  game.enterMap(FIELD);
  game.setPlayer({ position: { x: 0, y: 0, z: 0 } });
  G = game;
  const ops = registry<Op>("test/scenes:ops");
  for (const s of scenes) ops.add({ add: s });
  await until(game, () => said(game).filter((l) => /^(added|refused:) /.test(l)).length >= scenes.length);
  await game.frames(3);
}

async function until(game: FakeGame, done: () => boolean, frames = 300): Promise<boolean> {
  for (let n = 0; n < frames; n++) {
    if (done()) return true;
    await game.frames(1);
  }
  return done();
}

/** Whether a scene starts within `frames` (and then plays through): a scene starts once the game has played a second on its own. */
async function plays(game: FakeGame, frames = 120): Promise<boolean> {
  if (!(await until(game, () => overridden(game), frames))) return false;
  await until(game, () => !overridden(game));
  return true;
}

/** The state the body of the actor of this file plays now. */
const bodyOf = (file: string): string | null | undefined => {
  const a = list({ file, limit: 1 })[0];
  return a && animation(a.actor)?.find((x) => x.slot === animSlots.body)?.name;
};

export default {
  "a scene on one of the game's flags plays once the game sets it: the camera and the controller the scene's, then given back, seen once":
    async (game: FakeGame, assert) => {
      game.setFlag("HaveTalked.Npc_Bell", 0);
      await begin(game, [{ scene: shot("bell", { starts: { flag: "HaveTalked.Npc_Bell" } }) }]);
      assert.equal(await plays(game), false, "not before its flag");
      game.setFlag("HaveTalked.Npc_Bell", 1);
      assert.ok(await until(game, () => overridden(game)), `the camera taken: ${said(game).join(" | ")}`);
      game.input.setPad({ buttons: { a: true } });
      await game.frames(2);
      assert.equal(game.input.gameReads.buttons.a, false, "the controller the scene's");
      game.input.setPad({ buttons: { a: false } });
      assert.ok(await until(game, () => !overridden(game)), "given back");
      assert.equal(own().SeenBell, 1, "seen, kept with the playthrough");
      assert.ok(said(game).includes("scenes: bell played, SeenBell set"), said(game).join(" | "));
      game.setFlag("HaveTalked.Npc_Bell", 0);
      await game.frames(10);
      game.setFlag("HaveTalked.Npc_Bell", 1);
      assert.equal(await plays(game), false, "once: not again");
      assert.equal(game.faults.length, 0, JSON.stringify(game.faults));
    },

  "with no starts, Link entering the map plays it: once by default, each time with once false": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(game, [{ scene: shot("arrival") }, { scene: shot("gate", { map: OTHER, once: false }) }]);
    assert.ok(await plays(game), "entering the field plays it");
    game.enterMap(OTHER);
    game.setPlayer({ position: { x: 0, y: 0, z: 0 } });
    assert.ok(await plays(game), "the other map's, the first time");
    game.enterMap(FIELD);
    game.setPlayer({ position: { x: 0, y: 0, z: 0 } });
    assert.equal(await plays(game), false, "the field's, seen: not again");
    game.enterMap(OTHER);
    game.setPlayer({ position: { x: 0, y: 0, z: 0 } });
    assert.ok(await plays(game), "the other map's again: each time");
    await game.frames(30);
    assert.equal(overridden(game), false, "not again while Link stays: its trigger has to let go first");
    assert.equal(own().SeenGate, undefined, "a scene played each time keeps no seen flag");
  },

  "a map's scene waits for the game's own arrival event, a moment after the load: it starts once, after it": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(game, [{ scene: shot("castle", { map: OTHER }) }]);
    game.setState({ mode: "loading" });
    await game.frames(2);
    game.enterMap(OTHER);
    game.setPlayer({ position: { x: 0, y: 0, z: 0 } });
    await game.frames(20);
    assert.equal(overridden(game), false, "not in the moment between the load and the game's event");
    game.setState({ mode: "movie" });
    await game.frames(90);
    assert.equal(overridden(game), false, "not while the game's event plays");
    game.setState({ mode: "play" });
    assert.ok(await plays(game), "after it");
    const starts = said(game).filter((l) => l.startsWith("scenes: castle starts")).length;
    assert.equal(starts, 1, said(game).join(" | "));
    assert.ok(!said(game).some((l) => l.includes("castle let go")), "never let go");
  },

  "a scene played each time, let go before its end, plays again while its trigger holds; played to its end, not until it lets go":
    async (game: FakeGame, assert) => {
      game.setFlag("Event.Gate", 0);
      await begin(game, [{ scene: shot("gate", { starts: { flag: "Event.Gate" }, once: false }, 2) }]);
      game.setFlag("Event.Gate", 1);
      assert.ok(await until(game, () => overridden(game)), "started");
      await game.frames(20);
      game.setState({ mode: "movie" });
      await game.frames(5);
      assert.equal(overridden(game), false, "let go to the game's cutscene");
      assert.ok(said(game).includes("scenes: gate stopped before its end: it plays again"), said(game).join(" | "));
      game.setState({ mode: "play" });
      assert.ok(await plays(game, 200), `again, its trigger still holding: ${said(game).join(" | ")}`);
      assert.ok(said(game).includes("scenes: gate played"), said(game).join(" | "));
      assert.equal(await plays(game, 200), false, "played to its end: not again while its trigger holds");
      game.setFlag("Event.Gate", 0);
      await game.frames(30);
      game.setFlag("Event.Gate", 1);
      assert.ok(await plays(game, 200), "its trigger let go and came again");
    },

  "a scene played each time, due and cancelled by a load of its map, comes due again after it": async (
    game: FakeGame,
    assert,
  ) => {
    game.setFlag("Event.Late", 0);
    await begin(game, [{ scene: shot("late", { starts: { flag: "Event.Late" }, once: false, after: 3 }) }]);
    game.setFlag("Event.Late", 1);
    await game.frames(40);
    assert.equal(overridden(game), false, "due, not started yet");
    game.setState({ mode: "loading" });
    await game.frames(2);
    game.enterMap(FIELD);
    game.setPlayer({ position: { x: 0, y: 0, z: 0 } });
    assert.ok(await plays(game, 400), `due again after the load: ${said(game).join(" | ")}`);
  },

  "a map load while a cinematic plays: all it held given back at once, nothing more of it done, unseen; it plays again after":
    async (game: FakeGame, assert) => {
      game.setActor("smith", { type: "NpcCommon", file: "Npc_Smith", position: { x: 2, y: 0, z: 0 } });
      game.setFaces("smith", ["Talk", "Work"]);
      game.playAnimation("smith", animSlots.body, "Work");
      game.setFlag("Event.Film", 0);
      await begin(game, [
        {
          scene: { ...cinematicScene("film"), starts: { flag: "Event.Film" } },
          cinematic: {
            format: "cinematic/1",
            length: 2,
            camera: [
              [0, 0, 2, -4, 0, 1, 0, 40],
              [2, 1, 2, -4, 0, 1, 0, 40],
            ],
            events: [
              { t: 0.1, play: "Talk", npc: "Npc_Smith" },
              { t: 0.2, set: "Early" },
              { t: 1.5, set: "Late" },
            ],
          },
        },
      ]);
      const all = () => said(game).join(" | ");
      game.setFlag("Event.Film", 1);
      assert.ok(await until(game, () => own().Early === 1 && bodyOf("Npc_Smith") === "Talk"), `playing: ${all()}`);
      game.enterMap(OTHER);
      await game.frames(2);
      assert.equal(overridden(game), false, "the camera given back");
      game.input.setPad({ buttons: { a: true } });
      await game.frames(2);
      assert.equal(game.input.gameReads.buttons.a, true, "the controller given back");
      game.input.setPad({ buttons: { a: false } });
      await game.frames(90);
      assert.equal(overridden(game), false, "not in another map");
      assert.ok(!own().Late && !own().SeenFilm, `what came after it not done, unseen: ${JSON.stringify(own())}`);
      assert.ok(said(game).includes("scenes: film stopped before its end: it plays again"), all());
      game.enterMap(FIELD);
      game.setPlayer({ position: { x: 0, y: 0, z: 0 } });
      assert.ok(await plays(game, 400), `back in its map, it plays again: ${all()}`);
      assert.equal(`${own().Late} ${own().SeenFilm}`, "1 1", "to its end");
      assert.deepEqual(game.faults, []);
    },

  "Link not turned by a scene of shots is said once, not each time one turns him, played or skipped": async (
    game: FakeGame,
    assert,
  ) => {
    game.setFlag("Event.Turn", 0);
    const turns = {
      ...shot("turn", { starts: { flag: "Event.Turn" }, once: false }),
      shots: [{ for: 0.5, eye: [0, 2, -4], look: [0, 1, 0], link: { at: [0, 0, 0], face: 90 } }],
    };
    await begin(game, [{ scene: turns }]);
    const count = (what: RegExp) => said(game).filter((l) => what.test(l)).length;
    for (const skip of [false, false, true]) {
      game.setFlag("Event.Turn", 1);
      assert.ok(await until(game, () => overridden(game)), `started: ${said(game).join(" | ")}`);
      if (skip) game.input.setPad({ buttons: { plus: true } });
      assert.ok(await until(game, () => !overridden(game)), "over");
      game.input.setPad({ buttons: { plus: false } });
      game.setFlag("Event.Turn", 0);
      await game.frames(30);
    }
    assert.equal(count(/scenes: turn played/), 2, said(game).join(" | "));
    assert.equal(count(/scenes: turn skipped by the player/), 1, said(game).join(" | "));
    assert.equal(count(/Link not turned/), 1, said(game).join(" | "));
  },

  "another mod holding the camera: the scene waits, said once, the controller left to the game; it plays once the camera is free":
    async (game: FakeGame, assert) => {
      game.setFlag("Event.Held", 0);
      await begin(game, [{ scene: shot("held", { starts: { flag: "Event.Held" } }) }]);
      game.claimHeldBy("camera", "other/cam");
      game.setFlag("Event.Held", 1);
      await game.frames(150);
      assert.equal(overridden(game), false, "not started");
      const tries = said(game).filter((l) => l === "scenes: held waits: other/cam holds camera");
      assert.equal(tries.length, 1, said(game).join(" | "));
      game.input.setPad({ buttons: { a: true } });
      await game.frames(2);
      assert.equal(game.input.gameReads.buttons.a, true, "the controller the game's");
      game.input.setPad({ buttons: { a: false } });
      assert.equal(game.faults.length, 0, JSON.stringify(game.faults));
      game.claimHeldBy("camera", null);
      assert.ok(await plays(game, 200), `the camera free: ${said(game).join(" | ")}`);
      assert.ok(said(game).includes("scenes: held played, SeenHeld set"), said(game).join(" | "));
    },

  "the controller taken alone by another mod under the pause menu: the scene ends there, camera given back, and plays again once free":
    async (game: FakeGame, assert) => {
      await begin(game, [{ scene: shot("menu", {}, 2) }]);
      assert.ok(await until(game, () => overridden(game)), "started");
      await game.frames(10);
      game.setState({ mode: "paused" });
      await game.frames(5);
      game.claimHeldBy("input.pad", "other/pad");
      game.setState({ mode: "play" });
      await game.frames(3);
      assert.equal(overridden(game), false, "the camera given back");
      assert.ok(
        said(game).some((l) => l.startsWith("scenes: menu cannot go on:")),
        said(game).join(" | "),
      );
      assert.ok(said(game).includes("scenes: menu stopped before its end: it plays again"), said(game).join(" | "));
      assert.equal(game.faults.length, 0, JSON.stringify(game.faults));
      game.claimHeldBy("input.pad", null);
      assert.ok(await plays(game, 200), `again once the controller is free: ${said(game).join(" | ")}`);
      assert.equal(own().SeenMenu, 1, "seen at its end");
    },
  "a counter's value, a while flag and Link near a point: it starts once all three hold": async (
    game: FakeGame,
    assert,
  ) => {
    game.setFlag("Counter.Bells", 0, { kind: "int" });
    game.setFlag("Gate.Open", 0);
    await begin(game, [
      {
        scene: shot("third-bell", {
          starts: { flag: "Counter.Bells", value: 3 },
          while: "Gate.Open",
          near: { at: [10, 0, 0], within: 2 },
        }),
      },
    ]);
    game.setFlag("Counter.Bells", 2);
    game.setFlag("Gate.Open", 1);
    game.setPlayer({ position: { x: 10, y: 0, z: 0 } });
    assert.equal(await plays(game), false, "the counter at 2");
    game.setFlag("Counter.Bells", 3);
    game.setFlag("Gate.Open", 0);
    assert.equal(await plays(game), false, "the while flag clear");
    game.setFlag("Gate.Open", 1);
    game.setPlayer({ position: { x: 0, y: 0, z: 0 } });
    assert.equal(await plays(game), false, "Link 10 m away");
    game.setPlayer({ position: { x: 11, y: 0, z: 0 } });
    assert.ok(await plays(game), "all three hold");
  },

  "the pause menu holds a scene: the controller the menu's meanwhile, the scene going on from where it was": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(game, [
      {
        scene: {
          ...shot("long", {}, 2),
          shots: [
            { for: 1, eye: [0, 2, -4], look: [0, 1, 0] },
            { for: 1, eye: [4, 2, 0], look: [0, 1, 0], sets: ":Halfway" },
          ],
        },
      },
    ]);
    assert.ok(await until(game, () => overridden(game)), "started");
    await game.frames(10);
    game.setState({ mode: "paused" });
    await game.frames(90);
    assert.ok(overridden(game), "still the scene's camera under the menu");
    game.input.setPad({ buttons: { a: true } });
    await game.frames(2);
    assert.equal(game.input.gameReads.buttons.a, true, "the menu reads the controller");
    game.input.setPad({ buttons: { a: false } });
    assert.equal(own().Halfway, undefined, "its time held: the second shot not begun");
    game.setState({ mode: "play" });
    assert.ok(await until(game, () => !overridden(game), 120), "it goes on to its end");
    assert.equal(own().Halfway, 1, "the second shot played");
    assert.equal(said(game).filter((l) => l === "scenes: long starts (2 shots, 2.0 s)").length, 1, "started once");
    assert.ok(
      said(game).includes("scenes: long held: the game in paused") && said(game).includes("scenes: long goes on"),
      said(game).join(" | "),
    );
  },

  "Plus skips a scene: what it leaves done, seen; the press kept from the game": async (game: FakeGame, assert) => {
    await begin(game, [
      { scene: { ...shot("rung", {}, 3), shots: [{ for: 3, eye: [0, 2, -4], look: [0, 1, 0], sets: ":Rang" }] } },
    ]);
    assert.ok(await until(game, () => overridden(game)), "started");
    game.input.setPad({ buttons: { plus: true } });
    assert.ok(await until(game, () => !overridden(game), 10), "skipped: the camera given back");
    await game.frames(5);
    assert.equal(game.input.gameReads.buttons.plus, false, "the skip's press kept from the game (no pause menu)");
    game.input.setPad({ buttons: { plus: false } });
    assert.equal(own().Rang, 1, "its shot's flag set");
    assert.equal(own().SeenRung, 1, "seen");
    assert.ok(said(game).includes("scenes: rung skipped by the player"), said(game).join(" | "));
  },

  "a shot's NPC walks down to a lower point: it ends there, not at the height it set off from": async (
    game: FakeGame,
    assert,
  ) => {
    game.setActor("smith", { type: "NpcCommon", file: "Npc_Smith", position: { x: 2, y: 4, z: 0 } });
    game.setFaces("smith", ["Walk"]);
    await begin(game, [
      {
        scene: {
          ...shot("stairs"),
          shots: [{ for: 1, eye: [0, 2, -6], look: [2, 1, 3], npc: "Npc_Smith", play: "Walk", to: [2, 0, 6] }],
        },
      },
    ]);
    assert.ok(await until(game, () => overridden(game)), "started");
    assert.ok(await until(game, () => !overridden(game)), "played");
    const smith = list({ file: "Npc_Smith", limit: 1 })[0];
    const at = smith ? info(smith.actor)?.position : undefined;
    assert.ok(at && at.y < 0.5 && Math.abs(at.z - 6) < 0.5, `ends at the stair's foot: ${JSON.stringify(at)}`);
  },

  "an NPC a shot had play goes back to what it did: at a shot without it, one with another, the scene's end": async (
    game: FakeGame,
    assert,
  ) => {
    for (const [key, x] of [
      ["smith", 2],
      ["baker", 4],
    ] as const) {
      game.setActor(key, {
        type: "NpcCommon",
        file: key === "smith" ? "Npc_Smith" : "Npc_Baker",
        position: { x, y: 0, z: 0 },
      });
      game.setFaces(key, ["Talk", "Work", "Wave"]);
      game.playAnimation(key, animSlots.body, "Work");
    }
    const view = { eye: [0, 2, -6], look: [2, 1, 3] };
    await begin(game, [
      {
        scene: {
          ...shot("market"),
          shots: [
            { for: 0.5, ...view, npc: "Npc_Smith", play: "Talk" },
            { for: 0.5, ...view, npc: "Npc_Smith", play: "Wave" },
            { for: 0.5, ...view, npc: "Npc_Baker", play: "Talk" },
            { for: 0.5, ...view },
            { for: 0.5, ...view, npc: "Npc_Smith", play: "Talk" },
          ],
        },
      },
    ]);
    const both = () => `${bodyOf("Npc_Smith")} ${bodyOf("Npc_Baker")}`;
    assert.equal(both(), "Work Work", "at their work");
    const seen: string[] = [];
    assert.ok(await until(game, () => overridden(game)), "started");
    await until(game, () => {
      if (seen[seen.length - 1] !== both()) seen.push(both());
      return !overridden(game);
    });
    await game.frames(2);
    assert.equal(both(), "Work Work", `at their work again: ${seen.join(", ")}`);
    for (const want of ["Talk Work", "Wave Work", "Work Talk"])
      assert.ok(seen.includes(want), `${want} in ${seen.join(", ")}`);
    assert.equal(seen.lastIndexOf("Work Work") > seen.indexOf("Work Talk"), true, `the shot without either: ${seen}`);
  },

  "an NPC whose own state cannot be asked for again keeps it: in a shot and in a cinematic, said once a scene": async (
    game: FakeGame,
    assert,
  ) => {
    game.setActor("smith", { type: "NpcCommon", file: "Npc_Smith", position: { x: 2, y: 0, z: 0 } });
    game.setFaces("smith", ["Talk", "Wave", "Sway"]);
    game.playAnimation("smith", animSlots.body, "Sway");
    game.setFlag("Event.Film", 0);
    const view = { eye: [0, 2, -6], look: [2, 1, 3], npc: "Npc_Smith" };
    const camera = [
      [0, 0, 2, -4, 0, 1, 0, 40],
      [1, 1, 2, -4, 0, 1, 0, 40],
    ];
    await begin(game, [
      {
        scene: {
          ...shot("still"),
          shots: [
            { for: 0.5, ...view, play: "Talk" },
            { for: 0.5, ...view, play: "Wave" },
          ],
        },
      },
      {
        scene: { ...cinematicScene("film"), starts: { flag: "Event.Film" } },
        cinematic: {
          format: "cinematic/1",
          length: 1,
          camera,
          events: [
            { t: 0.1, play: "Talk", npc: "Npc_Smith" },
            { t: 0.5, play: "Wave", npc: "Npc_Smith" },
          ],
        },
      },
    ]);
    // (the mod plays 128 states on another character: all the names a mod may have, so `play` refuses it one more)
    const names = Array.from({ length: 128 }, (_, n) => `Step${n}`);
    game.setActor("cucco", { type: "NpcCommon", file: "Npc_Cucco", position: { x: 40, y: 0, z: 0 } });
    game.setFaces("cucco", names);
    await game.frames(1);
    for (const from of [0, 64]) {
      registry<Op>("test/scenes:ops").add({ states: names.slice(from, from + 64), of: "Npc_Cucco" });
      await game.frames(2);
    }
    assert.equal(said(game).filter((l) => l === "played 64 states").length, 2, said(game).join(" | "));
    const states = new Set<string>();
    const watch = () => {
      states.add(String(bodyOf("Npc_Smith")));
      return !overridden(game);
    };
    const left = () => said(game).filter((l) => l.includes("Npc_Smith's body is left to the game")).length;
    const by = () => info(list({ file: "Npc_Smith" })[0]!.actor)?.directedBy ?? null;
    assert.ok(await until(game, () => overridden(game)), "the shots started");
    assert.ok(await until(game, () => left() === 1), said(game).join(" | "));
    assert.equal(by(), thisMod, "the scene's all the same, so every mod is told");
    assert.ok(await until(game, watch), "the shots played");
    assert.equal(left(), 1, said(game).join(" | "));
    await game.frames(3);
    assert.equal(by(), null, "let go after");
    game.setFlag("Event.Film", 1);
    assert.ok(await until(game, () => overridden(game)), "the cinematic started");
    assert.ok(await until(game, watch), "the cinematic played");
    assert.equal(left(), 2, said(game).join(" | "));
    await game.frames(5);
    watch();
    assert.equal([...states].join(", "), "Sway", "his own state all along");
  },

  // (some of the game's characters wait in a state no list of theirs names: `play` takes one the game played on them)
  "an NPC waiting in a state his list does not name acts, and goes back to it": async (game: FakeGame, assert) => {
    game.setActor("smith", { type: "NpcCommon", file: "Npc_Smith", position: { x: 2, y: 0, z: 0 } });
    game.setFaces("smith", ["Talk", "Wave"]);
    game.playAnimation("smith", animSlots.body, "Wait");
    const view = { eye: [0, 2, -6], look: [2, 1, 3], npc: "Npc_Smith" };
    await begin(game, [
      {
        scene: {
          ...shot("still"),
          shots: [
            { for: 0.5, ...view, play: "Talk" },
            { for: 0.5, ...view, play: "Wave" },
          ],
        },
      },
    ]);
    const states: string[] = [];
    const watch = () => {
      const now = String(bodyOf("Npc_Smith"));
      if (states.at(-1) !== now) states.push(now);
      return !overridden(game);
    };
    assert.ok(await until(game, () => overridden(game)), "started");
    assert.ok(await until(game, watch), "played");
    await game.frames(5);
    watch();
    assert.deepEqual(states.slice(-3), ["Talk", "Wave", "Wait"], said(game).join(" | "));
    assert.equal(said(game).filter((l) => l.includes("left to the game")).length, 0);
  },

  "an NPC made again while a scene holds him, or another one nearer: each given back what he played": async (
    game: FakeGame,
    assert,
  ) => {
    const put = (key: string, x: number, state: string) => {
      game.setActor(key, { type: "NpcCommon", file: "Npc_Smith", position: { x, y: 0, z: 0 } });
      game.setFaces(key, ["Talk", "Wave", "Work", "Rest"]);
      game.playAnimation(key, animSlots.body, state);
    };
    const body = (key: string) => game.animation(key).slots.find((s) => s.slot === animSlots.body)?.name;
    /** The mods told to direct the smiths there now, nearest first. */
    const directed = () =>
      list({ file: "Npc_Smith", near: { position: { x: 0, y: 0, z: 0 }, within: 50 }, nearest: true }).map(
        (a) => info(a.actor)?.directedBy ?? null,
      );
    const view = { eye: [0, 2, -6], look: [2, 1, 3], npc: "Npc_Smith" };
    put("first", 6, "Work");
    game.setFlag("Event.Film", 0);
    await begin(game, [
      {
        scene: {
          ...shot("still"),
          shots: [
            { for: 0.5, ...view, play: "Talk" },
            { for: 0.5, ...view, play: "Wave" },
          ],
        },
      },
      {
        scene: { ...cinematicScene("film"), starts: { flag: "Event.Film" } },
        cinematic: {
          format: "cinematic/1",
          length: 1,
          camera: [
            [0, 0, 2, -4, 0, 1, 0, 40],
            [1, 1, 2, -4, 0, 1, 0, 40],
          ],
          events: [
            { t: 0.1, play: "Talk", npc: "Npc_Smith" },
            { t: 0.5, play: "Wave", npc: "Npc_Smith" },
          ],
        },
      },
    ]);
    const all = () => said(game).join(" | ");
    assert.ok(await until(game, () => body("first") === "Talk"), `the shot's: ${all()}`);
    game.removeActor("first");
    put("second", 6, "Rest");
    assert.ok(await until(game, () => body("second") === "Wave"), `the second shot has the new one act: ${all()}`);
    assert.ok(await until(game, () => !overridden(game)), "the shots played");
    await game.frames(3);
    assert.equal(body("second"), "Rest", `the new one's own state: ${all()}`);
    assert.deepEqual(directed(), [null], `directed by nobody after the scene: ${JSON.stringify(directed())}`);
    game.setFlag("Event.Film", 1);
    assert.ok(await until(game, () => body("second") === "Talk"), `the cinematic's: ${all()}`);
    assert.deepEqual(directed(), [thisMod], `every mod told who directs him: ${JSON.stringify(directed())}`);
    put("third", 2, "Work");
    assert.ok(await until(game, () => body("third") === "Wave"), `the nearer one acts: ${all()}`);
    await game.frames(3);
    assert.equal(body("second"), "Rest", `the one held till then given back at once: ${all()}`);
    assert.deepEqual(directed(), [thisMod, null], `the nearer one directed now, the other let go: ${JSON.stringify(directed())}`);
    assert.ok(await until(game, () => !overridden(game)), "the cinematic played");
    await game.frames(3);
    assert.equal(`${body("second")} ${body("third")}`, "Rest Work", all());
    assert.deepEqual(directed(), [null, null], `both let go: ${JSON.stringify(directed())}`);
  },

  "a shot walks the one it began with to its end, a nearer one by his name or not; he is gone: the other, held for him": async (
    game: FakeGame,
    assert,
  ) => {
    const put = (key: string, x: number, state: string) => {
      game.setActor(key, { type: "NpcCommon", file: "Npc_Smith", position: { x, y: 0, z: 0 } });
      game.setFaces(key, ["Walk", "Work", "Rest"]);
      game.playAnimation(key, animSlots.body, state);
    };
    const body = (key: string) => game.animation(key).slots.find((s) => s.slot === animSlots.body)?.name;
    /** The smiths there now, in the order they came: how far along the walk, and who directs them. */
    const smiths = () =>
      list({ file: "Npc_Smith" })
        .map((a) => info(a.actor)!)
        .map((a) => ({ z: a.position!.z, by: a.directedBy ?? null }));
    const all = () => `${JSON.stringify(smiths())} ${said(game).join(" | ")}`;
    put("first", 6, "Work");
    await begin(game, [
      {
        scene: {
          ...shot("still"),
          shots: [{ for: 3, eye: [0, 2, -6], look: [2, 1, 3], npc: "Npc_Smith", play: "Walk", to: [6, 0, 9] }],
        },
      },
    ]);
    assert.ok(await until(game, () => (smiths()[0]?.z ?? 0) > 1), `he walks: ${all()}`);
    put("nearer", 2, "Rest");
    await game.frames(10);
    const [first, nearer] = smiths();
    assert.ok(first!.z > 1.2 && first!.by === thisMod, `the one it began with walks on, directed: ${all()}`);
    assert.deepEqual(nearer, { z: 0, by: null }, `the nearer one is not the scene's: ${all()}`);
    assert.equal(`${body("first")} ${body("nearer")}`, "Walk Rest", all());
    game.removeActor("first");
    await game.frames(5);
    const [other] = smiths();
    assert.ok(other!.z > 0 && other!.z < 1, `the other sets off from where he stands: ${all()}`);
    assert.equal(other!.by, thisMod, `directed from then on: ${all()}`);
    assert.equal(body("nearer"), "Walk", all());
    assert.ok(await until(game, () => !overridden(game)), "played");
    await game.frames(3);
    assert.ok(Math.abs(smiths()[0]!.z - 9) < 0.5, `he ends where the shot says: ${all()}`);
    assert.equal(smiths()[0]!.by, null, `let go: ${all()}`);
    assert.equal(body("nearer"), "Rest", `his own state again: ${all()}`);
  },

  "a character directed by someone as a scene takes him, let go in the middle: the scene's from then on": async (
    game: FakeGame,
    assert,
  ) => {
    game.setActor("smith", { type: "NpcCommon", file: "Npc_Smith", position: { x: 6, y: 0, z: 0 } });
    game.setFaces("smith", ["Talk", "Work"]);
    game.playAnimation("smith", animSlots.body, "Work");
    for (const flag of ["Event.Shots", "Event.Film"]) game.setFlag(flag, 0);
    await begin(game, [
      {
        scene: {
          ...shot("shots"),
          starts: { flag: "Event.Shots" },
          shots: [{ for: 1, eye: [0, 2, -6], look: [2, 1, 3], npc: "Npc_Smith", play: "Talk" }],
        },
      },
      {
        scene: { ...cinematicScene("film"), starts: { flag: "Event.Film" } },
        cinematic: {
          format: "cinematic/1",
          length: 1,
          camera: [
            [0, 0, 2, -4, 0, 1, 0, 40],
            [1, 1, 2, -4, 0, 1, 0, 40],
          ],
          events: [{ t: 0.1, play: "Talk", npc: "Npc_Smith" }],
        },
      },
    ]);
    const smith = () => list({ file: "Npc_Smith" })[0]!.actor;
    const body = () => game.animation("smith").slots.find((s) => s.slot === animSlots.body)?.name;
    for (const flag of ["Event.Shots", "Event.Film"]) {
      assert.equal(direct(smith()), true, flag);
      game.setFlag(flag, 1);
      assert.ok(await until(game, () => body() === "Talk"), `he acts: ${said(game).join(" | ")}`);
      assert.equal(letGo(smith()), true, `let go in the middle: ${flag}`);
      await game.frames(3);
      assert.ok(overridden(game), `still playing: ${flag}`);
      assert.equal(info(smith())?.directedBy ?? null, thisMod, `told again: ${flag}`);
      assert.ok(await until(game, () => !overridden(game)), "played");
      await game.frames(3);
      assert.equal(info(smith())?.directedBy ?? null, null, `let go at its end: ${flag}`);
    }
  },

  "a character the mod directs itself stays its own; one that can't be told of is played all the same": async (
    game: FakeGame,
    assert,
  ) => {
    const put = (key: string, file: string) =>
      game.setActor(key, { type: "NpcCommon", file, position: { x: 6, y: 0, z: 0 } });
    const smith = () => list({ file: "Npc_Smith" })[0]!.actor;
    const view = { eye: [0, 2, -6], look: [2, 1, 3], npc: "Npc_Smith" };
    const film = (n: number) => ({
      scene: { ...shot(`film-${n}`), starts: { flag: `Event.Film${n}` }, shots: [{ for: 0.5, ...view, play: "Talk" }] },
    });
    put("smith", "Npc_Smith");
    game.setFaces("smith", ["Talk", "Work"]);
    game.playAnimation("smith", animSlots.body, "Work");
    for (const n of [1, 2]) game.setFlag(`Event.Film${n}`, 0);
    await begin(game, [film(1), film(2)]);
    const body = () => game.animation("smith").slots.find((s) => s.slot === animSlots.body)?.name;
    const played = async (n: number, by: string | null) => {
      game.setFlag(`Event.Film${n}`, 1);
      assert.ok(await until(game, () => body() === "Talk"), `he acts: ${said(game).join(" | ")}`);
      assert.equal(info(smith())?.directedBy ?? null, by, "during the scene");
      assert.ok(await until(game, () => !overridden(game)), "the scene played");
      await game.frames(3);
      assert.equal(body(), "Work", "given back");
      assert.equal(info(smith())?.directedBy ?? null, by, "after it");
    };
    assert.equal(direct(smith()), true);
    await played(1, thisMod);
    letGo(smith());
    for (let n = 0; n < 64; n++) put(`other${n}`, `Npc_Other_${n}`);
    await game.frames(2);
    for (let n = 0; n < 64; n++) assert.equal(direct(list({ file: `Npc_Other_${n}` })[0]!.actor), true);
    await played(2, null);
  },
} satisfies Tests;
