// The scenes an enemy's death starts (`"starts": { "death": … }`), played over the fake game, where a test's own actor
// loses its life. Where the enemy fell, its body hidden or acting, the conditions read at the death, and what a death that
// cannot come again needs: a load in the middle ends its scene as a skip does, its flags set.

import type { Value } from "longshot";
import { animSlots } from "longshot/actors";
import { registry } from "longshot/mods";
import type { FakeGame, Tests } from "longshot/testing";

import type { Op } from "../src/main.ts";

type SceneEntry = { readonly scene: { readonly [k: string]: Value }; readonly cinematic?: Value };

const FIELD = "TestField";
const OTHER = "OtherField";
const BOSS = "Enemy_Octorok";
const said = (game: FakeGame) => game.logs.map((l) => l.text);
const all = (game: FakeGame) => said(game).join(" | ");
/** Frames within which a death's scene starts: half a second after it, the game's own cutscene of it first. */
const SOON = 40;
const overridden = (game: FakeGame): boolean => game.camera.view?.overridden === true;
const own = (game: FakeGame): { readonly [id: string]: number | undefined } =>
  (game.storedData("save") as { readonly [key: string]: { readonly [id: string]: number } } | null | undefined)?.[
    "longshot/cinematics:flags"
  ] ?? {};

/** A scene of the boss's death: one still shot of `seconds` that sets `:WayOpen`. */
const death = (id: string, more: { [k: string]: Value } = {}, seconds = 0.5) => ({
  format: "scene/1",
  id,
  map: FIELD,
  starts: { death: BOSS },
  shots: [{ for: seconds, eye: [0, 2, 4], look: [0, 1, 0], sets: ":WayOpen" }],
  ...more,
});

/** The same with a cinematic in place of its shots, around where the enemy fell. */
const film = (id: string, more: { [k: string]: Value } = {}): SceneEntry["scene"] => {
  const { shots: _, ...rest } = death(id, { origin: "enemy", cinematic: "cinematic.json", ...more });
  return rest;
};

const enter = (game: FakeGame, map: string) => {
  game.enterMap(map);
  game.setPlayer({ position: { x: 0, y: 0, z: 0 } });
};
const place = (game: FakeGame, key: string, x: number, more: { type?: string; yaw?: number } = {}) =>
  game.setActor(key, {
    type: more.type ?? BOSS,
    life: 8,
    maxLife: 8,
    visible: true,
    position: { x, y: 1, z: 20 },
    rotation: { yaw: more.yaw ?? 0, pitch: 0, roll: 0 },
  });
const kill = (game: FakeGame, key: string) => game.damage({ target: key, hit: 8 });

/** The mod started with `scenes` its own, a playthrough loaded, Link in the field, and the game in play for over a
 *  second (a scene starts at once then). */
async function begin(game: FakeGame, scenes: SceneEntry[]) {
  await game.start();
  game.loadSlot(0);
  enter(game, FIELD);
  const ops = registry<Op>("test/scenes:ops");
  for (const s of scenes) ops.add({ add: s });
  await until(game, () => said(game).filter((l) => /^(added|refused:) /.test(l)).length >= scenes.length);
  await game.frames(90);
}

async function until(game: FakeGame, done: () => boolean, frames = 300): Promise<boolean> {
  for (let n = 0; n < frames && !done(); n++) await game.frames(1);
  return done();
}
async function plays(game: FakeGame, frames = 60): Promise<boolean> {
  if (!(await until(game, () => overridden(game), frames))) return false;
  await until(game, () => !overridden(game));
  return true;
}
/** Link gone through a load, to `map`. */
async function load(game: FakeGame, map: string) {
  game.setState({ mode: "loading" });
  await game.frames(3);
  enter(game, map);
  await game.frames(3);
}

export default {
  "the enemy's death plays it half a second after, around where it fell, turned as it faced; no other's death, nor its coming":
    async (game: FakeGame, assert) => {
      await begin(game, [{ scene: death("fall", { origin: "enemy" }) }]);
      place(game, "keese", 3, { type: "Enemy_Keese" });
      place(game, "boss", 10, { yaw: 90 });
      await game.frames(30);
      kill(game, "keese");
      assert.equal(await plays(game), false, `neither its coming nor another's death:`);
      kill(game, "boss");
      assert.ok(await until(game, () => overridden(game), SOON), `soon after:`);
      await game.frames(1);
      // (4 m before it: it faced +x)
      const eye = game.camera.view!.position;
      assert.ok(
        Math.abs(eye.x - 14) < 0.01 && Math.abs(eye.y - 3) < 0.01 && Math.abs(eye.z - 20) < 0.01,
        `4 m before the enemy: ${JSON.stringify(eye)}`,
      );
      assert.ok(await until(game, () => !overridden(game)), "played");
      assert.deepEqual([own(game).WayOpen, own(game).SeenFall], [1, 1]);
      assert.deepEqual(game.actorWrites, [], "its body left as it is");
      place(game, "again", 5);
      await game.frames(5);
      kill(game, "again");
      assert.equal(await plays(game), false, "once in the playthrough");
      assert.equal(game.faults.length, 0, JSON.stringify(game.faults));
    },

  "its body hidden as the scene starts (hide), once, and left so": async (game: FakeGame, assert) => {
    await begin(game, [{ scene: death("fall", { starts: { death: BOSS, hide: true } }) }]);
    place(game, "boss", 10);
    await game.frames(5);
    assert.deepEqual(game.actorWrites, [], "not before");
    kill(game, "boss");
    assert.ok(await plays(game), all(game));
    await game.frames(30);
    assert.deepEqual(
      game.actorWrites,
      [{ key: "boss", visible: false }],
      `hidden once, and left so: ${JSON.stringify(game.actorWrites)} ${all(game)}`,
    );
  },

  "while and near are read at the death: one that falls without them never counts": async (game: FakeGame, assert) => {
    game.setFlag("Gate.Open", 0);
    await begin(game, [{ scene: death("fall", { while: "Gate.Open", near: { at: [0, 0, 0], within: 5 } }) }]);
    for (const k of ["a", "b", "c"]) place(game, k, 10);
    await game.frames(5);
    kill(game, "a");
    await game.frames(5);
    game.setFlag("Gate.Open", 1);
    assert.equal(await plays(game), false, "its while flag clear as it fell, set after");
    game.setPlayer({ position: { x: 30, y: 0, z: 0 } });
    await game.frames(2);
    kill(game, "b");
    await game.frames(5);
    game.setPlayer({ position: { x: 0, y: 0, z: 0 } });
    assert.equal(await plays(game), false, "Link too far as it fell");
    kill(game, "c");
    assert.ok(await plays(game), all(game));
  },

  "two deaths in one frame, and one while the scene plays: one scene; each time (once false) plays again at the next":
    async (game: FakeGame, assert) => {
      await begin(game, [{ scene: death("fall", { once: false }, 1) }]);
      for (const k of ["a", "b", "c", "d"]) place(game, k, 10);
      await game.frames(5);
      kill(game, "a");
      kill(game, "b");
      assert.ok(await until(game, () => overridden(game), SOON), all(game));
      kill(game, "c");
      assert.ok(await until(game, () => !overridden(game)), "played");
      assert.equal(await plays(game), false, `one scene:`);
      kill(game, "d");
      assert.ok(await plays(game), "the next death: again");
      assert.equal(said(game).filter((l) => l.startsWith("scenes: fall starts")).length, 2, all(game));
      assert.equal(game.faults.length, 0, JSON.stringify(game.faults));
    },

  "a map load before the scene starts, or as it plays, ends it as a skip does: its flags set, seen, not played after":
    async (game: FakeGame, assert) => {
      const timeline = {
        format: "cinematic/1",
        length: 3,
        camera: [
          [0, 0, 2, -4, 0, 1, 0, 40],
          [3, 1, 2, -4, 0, 1, 0, 40],
        ],
        events: [{ t: 2.5, set: "FilmOver" }],
      };
      await begin(game, [
        { scene: death("due", { after: 5 }) },
        {
          scene: film("film", { map: OTHER }),
          cinematic: timeline,
        },
      ]);
      place(game, "first", 10);
      await game.frames(5);
      kill(game, "first");
      await game.frames(30);
      assert.equal(overridden(game), false, "due, not started");
      await load(game, OTHER);
      assert.deepEqual([own(game).WayOpen, own(game).SeenDue], [1, 1], all(game));
      place(game, "second", 10);
      await game.frames(90);
      kill(game, "second");
      assert.ok(await until(game, () => overridden(game), SOON), all(game));
      await game.frames(10);
      assert.equal(own(game).FilmOver, undefined, "its timeline not there yet");
      await load(game, FIELD);
      assert.equal(overridden(game), false, "the camera given back");
      assert.deepEqual([own(game).FilmOver, own(game).SeenFilm], [1, 1], all(game));
      await load(game, OTHER);
      assert.equal(await plays(game, 120), false, "over: it does not play again");
      assert.equal(game.faults.length, 0, JSON.stringify(game.faults));
    },

  "the player skips it: its flags set, seen": async (game: FakeGame, assert) => {
    await begin(game, [{ scene: death("fall", {}, 5) }]);
    place(game, "boss", 10);
    await game.frames(5);
    kill(game, "boss");
    assert.ok(await until(game, () => overridden(game), SOON), all(game));
    await game.frames(5);
    game.input.setPad({ buttons: { plus: true } });
    assert.ok(await until(game, () => !overridden(game), 10), "skipped");
    game.input.setPad({ buttons: { plus: false } });
    assert.deepEqual([own(game).WayOpen, own(game).SeenFall], [1, 1]);
  },

  "a cutscene of the game's at the death, as a boss's own: the scene plays once it is over": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(game, [{ scene: death("fall") }]);
    place(game, "boss", 10);
    await game.frames(5);
    kill(game, "boss");
    game.setState({ mode: "movie" });
    await game.frames(120);
    assert.equal(overridden(game), false, "the game's first");
    assert.equal(own(game).SeenFall, undefined);
    game.setState({ mode: "play" });
    assert.ok(await plays(game, 120), `after it:`);
  },

  // (a boss's own cutscene begins a few frames after its life is gone: a body hidden by then would be missing from it)
  "a cutscene of the game's that begins a few frames after the death goes first: the body still seen, no flag set":
    async (game: FakeGame, assert) => {
      await begin(game, [{ scene: death("fall", { starts: { death: BOSS, hide: true } }) }]);
      place(game, "boss", 10);
      await game.frames(5);
      kill(game, "boss");
      await game.frames(20);
      game.setState({ mode: "movie" });
      await game.frames(120);
      assert.deepEqual(game.actorWrites, [], `its body as it was: ${all(game)}`);
      assert.deepEqual(own(game), {}, "no flag");
      game.setState({ mode: "play" });
      assert.ok(await plays(game, 120), "after it");
      assert.deepEqual(game.actorWrites, [{ key: "boss", visible: false }]);
    },

  "a save made between the death and the scene's end: loaded, its flags are set, as a skip's; an older save has none":
    async (game: FakeGame, assert) => {
      await begin(game, [{ scene: death("fall", { after: 5 }) }]);
      game.saveGame(1);
      place(game, "boss", 10);
      await game.frames(5);
      kill(game, "boss");
      await game.frames(20);
      game.saveGame(2);
      await game.frames(5);
      assert.deepEqual(own(game), {}, "still waiting as it is saved");
      const back = async (slot: number) => {
        game.setState({ mode: "loading" });
        game.loadSlot(slot);
        await game.frames(3);
        enter(game, FIELD);
        await game.frames(60);
      };
      await back(1);
      assert.deepEqual(own(game), {}, `the enemy is alive in this one: ${all(game)}`);
      await back(2);
      assert.deepEqual([own(game).WayOpen, own(game).SeenFall], [1, 1], all(game));
      assert.equal(await plays(game, 400), false, "over");
      assert.equal(said(game).filter((l) => l.includes("ended as if skipped")).length, 1, all(game));
      assert.equal(game.faults.length, 0, JSON.stringify(game.faults));
    },

  // (the save is of a mod whose scene "fall" was started by a death; the mod it's loaded with has another scene of that id)
  "a save made while a scene waited, loaded once its id is another scene's: not marked seen before its own start comes":
    async (game: FakeGame, assert) => {
      const ops = registry<Op>("test/scenes:ops");
      const back = async () => {
        game.setState({ mode: "loading" });
        game.loadSlot(2);
        await game.frames(3);
        enter(game, FIELD);
        await game.frames(60);
      };
      await begin(game, [{ scene: death("fall", { after: 5 }) }]);
      place(game, "boss", 10);
      await game.frames(5);
      kill(game, "boss");
      await game.frames(20);
      game.saveGame(2);
      ops.add({ remove: "fall" });
      await game.frames(5);
      await back();
      ops.add({ add: { scene: death("fall", { starts: { item: "Item_Boomerang" } }) } });
      await game.frames(90);
      assert.deepEqual(own(game), {}, `nothing started this one: ${all(game)}`);
      game.takeItem("Item_Boomerang", 1);
      assert.ok(await plays(game, 200), `its own start still does: ${all(game)}`);
      assert.deepEqual([own(game).WayOpen, own(game).SeenFall], [1, 1]);
      // (and the scene the save was made with, added again only after the load: its death doesn't come again)
      ops.add({ remove: "fall" });
      await game.frames(5);
      await back();
      ops.add({ add: { scene: death("fall", { after: 1 }) } });
      await game.frames(90);
      assert.deepEqual([own(game).WayOpen, own(game).SeenFall], [1, 1], all(game));
      assert.equal(game.faults.length, 0, JSON.stringify(game.faults));
    },

  "a save made while a scene waited, loaded once that scene was changed: ended by the same start in the same map alone":
    async (game: FakeGame, assert) => {
      const ops = registry<Op>("test/scenes:ops");
      const half = { life: BOSS, below: 0.5 };
      // (what is saved, what the mod has under that id by the load, whether that one ends as if skipped)
      const cases: [string, { [k: string]: Value }, { [k: string]: Value }, boolean][] = [
        ["the same hit", { starts: half }, { starts: { below: 0.5, life: BOSS } }, true],
        ["a hit further down", { starts: half }, { starts: { life: BOSS, below: 0.25 } }, false],
        ["another map", { starts: half }, { starts: half, map: OTHER }, false],
        ["where and when it counts", { starts: half }, { starts: half, near: { at: [90, 0, 90], within: 2 } }, true],
        ["its body hidden", {}, { starts: { death: BOSS, hide: true } }, true],
      ];
      await begin(game, []);
      for (const [n, [what, was, is, ends]] of cases.entries()) {
        const id = `case-${n}`;
        const flags = { shots: [{ for: 0.5, eye: [0, 2, 4], look: [0, 1, 0], sets: `:Way${n}` }] };
        ops.add({ add: { scene: death(id, { ...was, ...flags, after: 5 }) } });
        await game.frames(30);
        place(game, id, 10);
        await game.frames(5);
        game.damage({ target: id, hit: "life" in ((was.starts ?? {}) as object) ? 5 : 8 });
        await game.frames(20);
        game.saveGame(2);
        assert.equal(own(game)[`Way${n}`], undefined, `${what}: still waiting as it is saved: ${all(game)}`);
        ops.add({ remove: id });
        await game.frames(5);
        game.setState({ mode: "loading" });
        game.loadSlot(2);
        await game.frames(3);
        enter(game, FIELD);
        await game.frames(60);
        ops.add({ add: { scene: death(id, { ...is, ...flags }) } });
        await game.frames(90);
        assert.equal(own(game)[`Way${n}`], ends ? 1 : undefined, `${what}: ${all(game)}`);
        ops.add({ remove: id });
        await game.frames(5);
      }
      assert.equal(game.faults.length, 0, JSON.stringify(game.faults));
    },

  "a death's scene that has ended, or was taken back, leaves nothing waiting in the save": async (
    game: FakeGame,
    assert,
  ) => {
    const waiting = () =>
      Object.keys(
        (game.storedData("save") as { readonly [k: string]: { [id: string]: number } } | null)?.[
          "longshot/cinematics:waiting"
        ] ?? {},
      );
    await begin(game, [{ scene: death("fall") }, { scene: death("late", { after: 5 }) }]);
    place(game, "boss", 10);
    await game.frames(5);
    kill(game, "boss");
    await game.frames(3);
    assert.deepEqual(waiting().sort(), ["fall", "late"]);
    assert.ok(await plays(game), all(game));
    assert.deepEqual(waiting(), ["late"], "played");
    registry<Op>("test/scenes:ops").add({ remove: "late" });
    await game.frames(5);
    assert.deepEqual(waiting(), [], "taken back");
    assert.deepEqual([own(game).SeenFall, own(game).SeenLate], [1, undefined]);
  },

  "a death in another map does not count, nor one of a playthrough left for another": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(game, [{ scene: death("fall", { after: 5 }) }]);
    await load(game, OTHER);
    place(game, "elsewhere", 10);
    await game.frames(5);
    kill(game, "elsewhere");
    await game.frames(5);
    await load(game, FIELD);
    assert.equal(await plays(game, 400), false, "not in its map");
    place(game, "boss", 10);
    await game.frames(5);
    kill(game, "boss");
    await game.frames(20);
    game.reload();
    await game.frames(3);
    await load(game, FIELD);
    assert.deepEqual([own(game).WayOpen, own(game).SeenFall], [undefined, undefined], `not its flags:`);
    assert.equal(await plays(game, 400), false, "nor its scene");
  },

  // (the enemy named by a shot is the one that fell, not the nearest of its kind)
  "a shot or a cinematic naming the enemy has the fallen body play the state, nothing asked of it after": async (
    game: FakeGame,
    assert,
  ) => {
    const body = (key: string) => game.animation(key).slots.find((s) => s.slot === animSlots.body)?.name;
    game.setFlag("Event.Film", 0);
    const act = { npc: BOSS, play: "Collapse" };
    await begin(game, [
      {
        scene: death("fall", { while: "Event.Shots", shots: [{ for: 0.5, eye: [0, 2, 4], look: [0, 1, 0], ...act }] }),
      },
      {
        scene: film("film", { while: "Event.Film" }),
        cinematic: {
          format: "cinematic/1",
          length: 1,
          camera: [[0, 0, 2, 4, 0, 1, 0, 40]],
          events: [{ t: 0.2, ...act }],
        },
      },
    ]);
    for (const [key, x] of [
      ["near", 1],
      ["shots", 10],
      ["film", 10],
    ] as const) {
      place(game, key, x);
      game.setFaces(key, ["Idle", "Collapse"]);
      game.playAnimation(key, animSlots.body, "Idle");
    }
    await game.frames(5);
    for (const [flag, key] of [
      ["Event.Shots", "shots"],
      ["Event.Film", "film"],
    ] as const) {
      game.setFlag("Event.Shots", 0);
      game.setFlag(flag, 1);
      await game.frames(2);
      kill(game, key);
      assert.ok(await plays(game), `${key}:`);
      await game.frames(5);
      assert.equal(`${body(key)} ${body("near")}`, "Collapse Idle", `${key}:`);
    }
    assert.equal(game.faults.length, 0, JSON.stringify(game.faults));
  },
} satisfies Tests;
