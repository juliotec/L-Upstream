// Scenes that cannot go on: a map load, a permission taken back, the mod turned off, the mod's own functions throwing.
// Each ends with the camera and the controller given back, its run told, and the scenes after it still playing; and what a
// scene's author is told of a name that is wrong.

import type { Value } from "longshot";
import { registry } from "longshot/mods";
import type { Assert, FakeGame, Tests } from "longshot/testing";

import type { Op } from "../src/main.ts";

const FIELD = "TestField";
const OTHER = "OtherField";
const ENEMY = "Enemy_Octorok";
const said = (game: FakeGame) => game.logs.map((l) => l.text);
const all = (game: FakeGame) => said(game).join(" | ");
const overridden = (game: FakeGame): boolean => game.camera.view?.overridden === true;
const own = (game: FakeGame): { readonly [id: string]: number | undefined } =>
  (game.storedData("save") as { readonly [key: string]: { readonly [id: string]: number } } | null | undefined)?.[
    "longshot/cinematics:flags"
  ] ?? {};
const ops = registry<Op>("test/scenes:ops");
const ends = (game: FakeGame) => said(game).filter((l) => /^run [a-z]+$/.test(l));
const scene = (id: string, more: { [k: string]: Value } = {}, seconds = 0.5) => ({
  scene: { format: "scene/1", id, map: FIELD, shots: [{ for: seconds, eye: [0, 2, -4], look: [0, 1, 0] }], ...more },
});
const enter = (game: FakeGame, map: string) => {
  game.enterMap(map);
  game.setPlayer({ position: { x: 0, y: 0, z: 0 } });
};
async function until(game: FakeGame, done: () => boolean, frames = 300): Promise<boolean> {
  for (let n = 0; n < frames && !done(); n++) await game.frames(1);
  return done();
}
async function begin(game: FakeGame, ...first: Op[]) {
  await game.start();
  game.loadSlot(0);
  enter(game, FIELD);
  for (const op of first) ops.add(op);
  await until(game, () => said(game).filter((l) => /^(added|refused:) /.test(l)).length >= first.length);
  await game.frames(75);
}

/** A short film with a prop and a sound beside it, none of Link nor of an actor. */
const film = (id: string, more: { [k: string]: Value } = {}, seconds = 0.5) => ({
  scene: {
    format: "scene/1",
    id,
    map: FIELD,
    cinematic: "cinematic.json",
    origin: { at: [0, 0, 0] },
    ...more,
  } as { readonly [k: string]: Value },
  cinematic: {
    format: "cinematic/1",
    length: seconds,
    camera: [[0, 0, 2, -4, 0, 1, 0, 40]],
    props: [{ item: "box", frames: [[0, 0, 1, 0, 0, 0, 0, 1, 1]] }],
    events: Array.from({ length: Math.ceil(seconds * 15) }, (_, i) => ({ t: i / 15, sound: "tick.wav" })),
  } as { readonly [k: string]: Value },
  folder: "data/film",
});

/** The smith's body, as a scene holds it and as the game plays it. */
const smith = (game: FakeGame) => {
  game.setActor("smith", { type: "NpcCommon", file: "Npc_Smith", position: { x: 1, y: 0, z: 2 } });
  game.setFaces("smith", ["Idle", "Talk"]);
  game.playAnimation("smith", 0, "Idle");
};
/** The camera, the controller, every body and every prop are the game's again. */
async function givenBack(game: FakeGame, assert: Assert, why: string) {
  assert.equal(overridden(game), false, why);
  game.input.setPad({ buttons: { a: true } });
  await game.frames(3);
  assert.equal(game.input.gameReads.buttons.a, true, `${why}: the controller is the game's`);
  assert.equal(game.playAnimation("smith", 0, "Idle"), true, `${why}: his body plays the game's own animations`);
  assert.equal(game.gfx.world.shapes.length, 0, `${why}: nothing left drawn`);
  assert.equal(game.audio.voices.length, 0, `${why}: nothing left heard`);
  assert.deepEqual(game.faults, [], why);
}

type Lost =
  | "state.read"
  | "camera.write"
  | "input.write"
  | "actors.read"
  | "actors.write"
  | "actors.animate"
  | "gfx.world"
  | "audio";
/** `permission` taken back by the player in the middle of a scene that uses it: once in a scene of shots or of a
 *  cinematic a run plays, once in one that comes by itself. */
const takenBack = (permission: Lost) => ({
  [`${permission} taken back in the middle: everything given back at once, the run told, and the scene plays again once it is given`]:
    async (game: FakeGame, assert: Assert) => {
      const drawn = permission === "gfx.world" || permission === "audio";
      const walk = {
        shots: [
          { for: 2, eye: [0, 2, -4], look: [0, 1, 0], npc: "Npc_Smith", play: "Talk", to: [3, 0, 2] },
          { for: 2, eye: [0, 3, -4], look: [0, 1, 0], glide: true, sets: ":Twice" },
        ],
      };
      const cut = (id: string, more: { [k: string]: Value } = {}) =>
        drawn ? film(id, more, 4) : scene(id, { ...walk, ...more });
      await begin(game);
      smith(game);
      ops.add({ play: cut("cut") });
      assert.ok(await until(game, () => overridden(game)), all(game));
      await game.frames(10);
      if (drawn)
        assert.ok(
          await until(game, () => game.gfx.world.shapes.length === 1 && game.audio.voices.length > 0),
          all(game),
        );
      else assert.equal(game.playAnimation("smith", 0, "Idle"), false, "his body is held");
      game.revoke(permission);
      await game.frames(3);
      assert.deepEqual(ends(game), ["run stopped"], all(game));
      await givenBack(game, assert, permission);
      game.input.setPad({ buttons: { a: false } });
      game.grant(permission);
      await game.frames(90);

      game.setFlag("Event.Again", 0);
      ops.add({ add: cut("again", { starts: { flag: "Event.Again" } }) });
      await until(game, () => said(game).includes("added again"));
      game.setFlag("Event.Again", 1);
      assert.ok(await until(game, () => overridden(game)), all(game));
      await game.frames(10);
      game.revoke(permission);
      await game.frames(3);
      await givenBack(game, assert, `${permission}, on its own`);
      game.input.setPad({ buttons: { a: false } });
      await game.frames(120);
      assert.equal(overridden(game), false, "not without it");
      assert.equal(own(game).SeenAgain, undefined);
      game.grant(permission);
      assert.ok(await until(game, () => own(game).SeenAgain === 1, 900), all(game));
    },
});

export default {
  ...takenBack("state.read"),
  ...takenBack("camera.write"),
  ...takenBack("input.write"),
  ...takenBack("actors.read"),
  ...takenBack("actors.write"),
  ...takenBack("actors.animate"),
  ...takenBack("gfx.world"),
  ...takenBack("audio"),

  "storage taken back in the middle: the scene goes on to its end, its flags said not set": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(game);
    smith(game);
    ops.add({ play: scene("kept", {}, 1) });
    assert.ok(await until(game, () => overridden(game)), all(game));
    game.revoke("storage");
    assert.ok(await until(game, () => ends(game).length > 0), all(game));
    assert.deepEqual(ends(game), ["run finished"]);
    assert.ok(
      said(game).some((l) => /kept: :SeenKept not set/.test(l)),
      all(game),
    );
    await givenBack(game, assert, "storage");
  },

  "storage taken back as a death's scene waits: ended as if skipped in this save, never in another; so is the next one":
    async (game: FakeGame, assert) => {
      const falls = (key: string) => {
        const type = key === "a" ? ENEMY : "Enemy_Tektite";
        game.setActor(key, { type, life: 8, maxLife: 8, visible: true, position: { x: 0, y: 0, z: 9 } });
      };
      const flags = () =>
        said(game)
          .filter((l) => l.startsWith("flags "))
          .at(-1);
      await begin(
        game,
        { flag: "ready" },
        { add: scene("fell", { starts: { death: ENEMY } }), with: "flags" },
        { add: scene("next", { starts: { death: "Enemy_Tektite" } }), with: "flags" },
      );
      falls("a");
      falls("b");
      await game.frames(20);
      game.claimHeldBy("camera", "other/cam");
      game.damage({ target: "a", hit: 8 });
      await game.frames(60);
      game.revoke("storage");
      await game.frames(3);
      ops.add({ flag: "one" });
      await game.frames(3);
      assert.equal(flags(), "flags ready=1 SeenFell=1 one=1", all(game));
      game.damage({ target: "b", hit: 8 });
      await game.frames(3);
      ops.add({ flag: "two" });
      await game.frames(3);
      assert.equal(flags(), "flags ready=1 SeenFell=1 one=1 SeenNext=1 two=1", all(game));
      game.claimHeldBy("camera", null);
      await game.frames(120);
      assert.ok(!said(game).some((l) => /(fell|next) starts/.test(l)), all(game));
      assert.deepEqual(game.faults, []);
    },

  "storage taken back as a death's scene plays: it ends there, as if skipped": async (game: FakeGame, assert) => {
    await begin(game, { flag: "ready" }, { add: scene("fell", { starts: { death: ENEMY } }, 5), with: "flags" });
    game.setActor("octo", { type: ENEMY, life: 8, maxLife: 8, visible: true, position: { x: 0, y: 0, z: 9 } });
    await game.frames(20);
    game.damage({ target: "octo", hit: 8 });
    assert.ok(await until(game, () => overridden(game)), all(game));
    game.revoke("storage");
    await game.frames(3);
    assert.equal(overridden(game), false, all(game));
    ops.add({ flag: "end" });
    await game.frames(3);
    assert.equal(said(game).at(-1), "flags ready=1 SeenFell=1 end=1", all(game));
    assert.deepEqual(game.faults, []);
  },

  "state.read taken back: a scene that comes once ends as if skipped, and the runs waiting are told": async (
    game: FakeGame,
    assert,
  ) => {
    const sets = {
      starts: { death: ENEMY },
      shots: [
        { for: 0.5, eye: [0, 2, -4], look: [0, 1, 0] },
        { for: 5, eye: [0, 2, -4], look: [0, 1, 0], sets: ":WayOpen" },
      ],
    };
    await begin(game, { add: scene("fell", sets) });
    game.setActor("octo", { type: ENEMY, life: 8, maxLife: 8, visible: true, position: { x: 0, y: 0, z: 9 } });
    await game.frames(2);
    game.damage({ target: "octo", hit: 8 });
    assert.ok(await until(game, () => overridden(game)), all(game));
    ops.add({ play: scene("waits") });
    await game.frames(5);
    game.revoke("state.read");
    await game.frames(3);
    assert.equal(overridden(game), false);
    assert.deepEqual([own(game).WayOpen, own(game).SeenFell], [1, 1], all(game));
    assert.deepEqual(ends(game), ["run stopped"]);
    assert.deepEqual(game.faults, []);
  },

  "a mod without actors.read: a cinematic with a camera, a prop and a sound plays, and nothing of it stays drawn":
    async (game: FakeGame, assert) => {
      game.revoke("actors.read", "actors.write", "actors.animate");
      await begin(game, { add: film("plain", { starts: { enter: true } }, 1) });
      assert.ok(await until(game, () => game.gfx.world.shapes.length === 1), all(game));
      assert.equal(overridden(game), true);
      assert.ok(await until(game, () => own(game).SeenPlain === 1), all(game));
      assert.equal(overridden(game), false);
      assert.equal(game.gfx.world.shapes.length, 0);
      assert.equal(game.audio.plays.length, 15);
      assert.equal(said(game).filter((l) => /could not start/.test(l)).length, 0, all(game));
      assert.deepEqual(game.faults, []);
    },

  "a map load in a run played where an enemy is: stopped, and the scene after it never starts": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(game);
    const there = { starts: { death: ENEMY }, origin: "enemy" };
    ops.add({ play: [scene("first", there, 5), scene("second", {}, 5)], at: { x: 0, y: 0, z: 9 } });
    assert.ok(await until(game, () => overridden(game)), all(game));
    game.setState({ loading: true });
    await game.frames(2);
    enter(game, OTHER);
    game.setState({ loading: false });
    assert.ok(await until(game, () => ends(game).length > 0), all(game));
    assert.deepEqual(ends(game), ["run stopped"]);
    assert.equal(overridden(game), false);
    assert.ok(!said(game).some((l) => /second starts/.test(l)), all(game));
    assert.equal(own(game).SeenFirst, undefined);
  },

  "the mod's own flags throwing: said, the scene's end told, and the next one plays": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(game);
    const sets = { shots: [{ for: 0.5, eye: [0, 2, -4], look: [0, 1, 0], sets: ":Rung" }] };
    ops.add({ play: scene("faulty", sets), with: "throws" });
    assert.ok(await until(game, () => ends(game).length > 0), all(game));
    assert.equal(overridden(game), false);
    assert.ok(
      said(game).some((l) => /faulty: :Rung not set: .*no such flag here/.test(l)),
      all(game),
    );
    ops.add({ play: scene("after") });
    assert.ok(await until(game, () => ends(game).length > 1), all(game));
    assert.equal(ends(game)[1], "run finished");
    assert.deepEqual(game.faults, []);
  },

  "the mod's own places or characters throwing: said once, the other scenes play": async (game: FakeGame, assert) => {
    await begin(
      game,
      { add: scene("placed", { starts: { enter: true }, map: "old-mill" }), with: "throws-places" },
      {
        add: scene("cast", {
          starts: { enter: true },
          shots: [{ for: 0.5, eye: [0, 2, -4], look: [0, 1, 0], npc: "smith", play: "Talk" }],
        }),
        with: "throws-actor",
      },
      { add: scene("fine", { starts: { enter: true } }) },
    );
    assert.ok(await until(game, () => own(game).SeenFine === 1, 600), all(game));
    assert.equal(overridden(game), false);
    assert.equal(said(game).filter((l) => /no places yet/.test(l)).length, 1, all(game));
    assert.ok(said(game).filter((l) => /no cast/.test(l)).length >= 1, all(game));
    assert.deepEqual(game.faults, []);
  },

  "a scene that cannot start gives way: those after it play, and it is tried again": async (game: FakeGame, assert) => {
    game.setFlag("Event.Both", 0);
    const starts = { flag: "Event.Both" };
    await begin(game, { add: scene("first", { starts }), with: "throws-skip" }, { add: scene("second", { starts }) });
    game.setFlag("Event.Both", 1);
    assert.ok(await until(game, () => own(game).SeenSecond === 1), all(game));
    assert.equal(own(game).SeenFirst, undefined);
    assert.equal(said(game).filter((l) => l.startsWith("scenes: first could not start")).length, 1, "said once");
  },

  "a scene left out for a fault, then added again corrected under its id, plays": async (game: FakeGame, assert) => {
    game.setFlag("Event.Go", 1);
    const starts = { flag: "Event.Go" };
    await begin(game, { add: scene("mended", { starts }), with: "throws-ready" });
    await game.frames(30);
    assert.ok(
      said(game).some((l) => l.startsWith("scenes: mended left out: ")),
      all(game),
    );
    ops.add({ remove: "mended" });
    ops.add({ add: scene("mended", { starts }) });
    assert.ok(await until(game, () => own(game).SeenMended === 1), all(game));
  },

  "the mod loaded again as a scene plays: the character it held does what he did before": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(game);
    smith(game);
    const talk = [{ for: 5, eye: [0, 2, -4], look: [0, 1, 0], npc: "Npc_Smith", play: "Talk" }];
    const run = ops.add({ play: scene("talks", { shots: talk }) });
    const body = () => game.animation("smith").slots.find((x) => x.slot === 0)?.name;
    assert.ok(await until(game, () => body() === "Talk"), all(game));
    run.remove();
    await game.hotReload();
    await game.frames(3);
    assert.equal(body(), "Idle", all(game));
    assert.equal(overridden(game), false);
  },

  "the mod turned off as a death's scene plays: its flags set, as nothing starts it again": async (
    game: FakeGame,
    assert,
  ) => {
    const sets = {
      starts: { death: ENEMY },
      shots: [
        { for: 0.5, eye: [0, 2, -4], look: [0, 1, 0] },
        { for: 5, eye: [0, 2, -4], look: [0, 1, 0], sets: ":WayOpen" },
      ],
    };
    await begin(game, { add: scene("fell", sets) });
    game.setActor("octo", { type: ENEMY, life: 8, maxLife: 8, visible: true, position: { x: 0, y: 0, z: 9 } });
    await game.frames(2);
    game.damage({ target: "octo", hit: 8 });
    assert.ok(await until(game, () => overridden(game)), all(game));
    await game.turnOff();
    assert.equal(overridden(game), false);
    assert.deepEqual([own(game).WayOpen, own(game).SeenFell], [1, 1], all(game));
  },

  "a scene written in code, as the guide shows it: it starts as its map is entered": async (game: FakeGame, assert) => {
    await begin(game);
    ops.add({ lookout: true });
    await game.frames(120);
    assert.equal(overridden(game), false, "in another map: nothing plays");
    enter(game, "KokiriForest_Child");
    assert.ok(await until(game, () => overridden(game)), all(game));
    assert.ok(await until(game, () => !overridden(game)), all(game));
    assert.ok(
      said(game).some((l) => /lookout played/.test(l)),
      all(game),
    );
  },

  "the mod's own camera.override still on: said so, and the scene plays once it is released": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(game);
    ops.add({ view: true });
    await game.frames(3);
    ops.add({ add: scene("mine", { starts: { enter: true } }) });
    await game.frames(120);
    assert.equal(
      said(game).filter((l) => /mine could not start .*camera\.override is still on: release it first/.test(l)).length,
      1,
      all(game),
    );
    assert.equal(own(game).SeenMine, undefined);
    ops.add({ view: false });
    assert.ok(await until(game, () => own(game).SeenMine === 1), all(game));
    assert.equal(overridden(game), false);
  },

  "names that are wrong, told to the scene's author: a flag the game has none of, a character who is not there": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(
      game,
      { add: scene("typo", { starts: { flag: "HaveTalked.Npc_Nobody" } }) },
      {
        add: scene("alone", {
          starts: { enter: true },
          shots: [{ for: 0.5, eye: [0, 2, -4], look: [0, 1, 0], npc: "Npc_Nobody", play: "Talk" }],
        }),
      },
    );
    assert.ok(await until(game, () => own(game).SeenAlone === 1), all(game));
    assert.equal(
      said(game).filter((l) => /typo: the game has no flag HaveTalked\.Npc_Nobody/.test(l)).length,
      1,
      all(game),
    );
    assert.equal(
      said(game).filter((l) => /alone: Npc_Nobody is not here: its Talk not played/.test(l)).length,
      1,
      all(game),
    );
  },

  // (a mod skips at most 256 of the game's events at once, a scene 8: one left skipped by a scene that is not there takes
  //  a place, and the scenes after it are refused)
  "a scene that never plays skips none of the game's cutscenes: a flag the game has none of, one refused half way":
    async (game: FakeGame, assert) => {
      let n = 0;
      const skips = (many: number) => Array.from({ length: many }, () => `Dm_Test_${n++}`);
      const wrong = (i: number): { [k: string]: Value } =>
        i % 2
          ? { starts: { flag: "HaveTalked.Npc_Nobody" } }
          : { starts: { enter: true }, while: "HaveTalked.Npc_Nobody" };
      const fine = (id: string, many: number) => ({
        add: scene(id, { map: OTHER, starts: { enter: true }, skips: skips(many) }),
      });
      const refused = () => said(game).filter((l) => l.startsWith("refused: "));
      await begin(
        game,
        ...Array.from({ length: 33 }, (_, i) => ({ add: scene(`typo-${i}`, { ...wrong(i), skips: skips(8) }) })),
      );
      assert.deepEqual(refused(), []);
      assert.equal(said(game).filter((l) => l.includes("skips the game's event")).length, 0, all(game));
      const told = async (op: Op) => {
        const before = said(game).filter((l) => /^(added|refused:) /.test(l)).length;
        ops.add(op);
        await until(game, () => said(game).filter((l) => /^(added|refused:) /.test(l)).length > before);
      };
      for (let i = 0; i < 31; i++) await told(fine(`all-${i}`, 8));
      await told(fine("four", 4));
      assert.deepEqual(refused(), [], "252 skipped");
      await told(fine("half-way", 8));
      assert.equal(refused().length, 1, "four too many");
      await told(fine("the-rest", 4));
      assert.equal(refused().length, 1, `none of its left: ${refused().join(" | ")}`);
      ops.add({ remove: "the-rest" });
      await game.frames(3);
      await told(fine("again", 4));
      assert.equal(refused().length, 1, "and a scene removed gives its back");
    },
} satisfies Tests;
