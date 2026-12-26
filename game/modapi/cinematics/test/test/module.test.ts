// What a mod calls, over the fake game: scenes played from code and how each ends, scenes added and removed, a folder of
// them, the options, the triggers that come once, and what is refused. The mod under test (src/main.ts) does what each
// test puts in its registry, in its own runtime.

import type { Value } from "longshot";
import { animSlots } from "longshot/actors";
import { registry } from "longshot/mods";
import type { FakeGame, Tests } from "longshot/testing";

import type { Op } from "../src/main.ts";

const FIELD = "TestField";
const OTHER = "OtherField";
const said = (game: FakeGame) => game.logs.map((l) => l.text);
const all = (game: FakeGame) => said(game).join(" | ");
const overridden = (game: FakeGame): boolean => game.camera.view?.overridden === true;
const own = (game: FakeGame): { readonly [id: string]: number | undefined } =>
  (game.storedData("save") as { readonly [key: string]: { readonly [id: string]: number } } | null | undefined)?.[
    "longshot/cinematics:flags"
  ] ?? {};

const ops = registry<Op>("test/scenes:ops");
/** The mod's answers so far: each thing it was asked is done, or refused, once its files are read. */
const answers = (game: FakeGame) => said(game).filter((l) => /^(added |refused: |run of )/.test(l)).length;
const shot = (id: string, more: { [k: string]: Value } = {}, seconds = 0.5) => ({
  scene: { format: "scene/1", id, map: FIELD, shots: [{ for: seconds, eye: [0, 2, -4], look: [0, 1, 0] }], ...more },
});

async function begin(game: FakeGame, ...first: Op[]) {
  await game.start();
  game.loadSlot(0);
  enter(game, FIELD);
  for (const op of first) ops.add(op);
  await until(game, () => answers(game) >= first.filter((op) => !("flag" in op || "lay" in op)).length);
  await game.frames(75);
}
const enter = (game: FakeGame, map: string) => {
  game.enterMap(map);
  game.setPlayer({ position: { x: 0, y: 0, z: 0 } });
};
async function until(game: FakeGame, done: () => boolean, frames = 300): Promise<boolean> {
  for (let n = 0; n < frames && !done(); n++) await game.frames(1);
  return done();
}
async function plays(game: FakeGame, frames = 90): Promise<boolean> {
  if (!(await until(game, () => overridden(game), frames))) return false;
  await until(game, () => !overridden(game));
  return true;
}
const does = async (game: FakeGame, op: Op, frames = 3) => {
  ops.add(op);
  await game.frames(frames);
};
const ends = (game: FakeGame) => said(game).filter((l) => /^run [a-z]+$/.test(l));

export default {
  "a scene played from code: at once, its end told once the camera and the controller are the game's": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(game);
    await does(game, { play: shot("now") });
    assert.ok(overridden(game), all(game));
    assert.ok(said(game).includes("run of 0.5 s"));
    assert.deepEqual(ends(game), []);
    await until(game, () => ends(game).length > 0);
    assert.equal(overridden(game), false, "given back by the time it is told");
    assert.deepEqual(ends(game), ["run finished"]);
    assert.equal(own(game).SeenNow, 1);
    await does(game, { play: shot("now") });
    assert.ok(overridden(game), "played again as often as it is asked, seen or not");
    assert.equal(game.faults.length, 0, JSON.stringify(game.faults));
  },

  "several in one run: the camera never the game's between two, one skip for all of it, its flags set": async (
    game: FakeGame,
    assert,
  ) => {
    const list = ["a", "b", "c"].map((id) =>
      shot(id, { shots: [{ for: 0.5, eye: [0, 2, -4], look: [0, 1, 0], sets: `:Did${id}` }] }),
    );
    await begin(game);
    await does(game, { play: list });
    assert.ok(said(game).includes("run of 1.5 s"), all(game));
    for (let n = 0; n < 80 && ends(game).length === 0; n++) {
      assert.ok(overridden(game) || n > 78 || said(game).includes("scenes: c played, SeenC set"), `frame ${n}`);
      await game.frames(1);
    }
    await until(game, () => ends(game).length > 0);
    assert.deepEqual(ends(game), ["run finished"]);
    await does(game, {
      play: list.map((s) => ({ scene: { ...s.scene, id: `${s.scene.id}2`, seen: `:Again${s.scene.id}` } })),
    });
    game.input.setPad({ buttons: { plus: true } });
    assert.ok(await until(game, () => ends(game).length > 1, 10), all(game));
    game.input.setPad({ buttons: { plus: false } });
    assert.equal(ends(game)[1], "run skipped");
    assert.equal(overridden(game), false);
    assert.deepEqual([own(game).Againa, own(game).Againb, own(game).Againc], [1, 1, 1]);
    assert.equal(game.faults.length, 0, JSON.stringify(game.faults));
  },

  "a list skipped: Link is put where the scenes after the skipped one leave him, the last one's place last": async (
    game: FakeGame,
    assert,
  ) => {
    const door = shot("door", {}, 5);
    const stand = (id: string, ...links: { [k: string]: Value }[]) =>
      shot(id, { shots: links.map((link) => ({ for: 0.5, eye: [0, 2, -4], look: [0, 1, 0], link })) });
    const film = (id: string, at: readonly number[]) => ({
      scene: { format: "scene/1", id, map: FIELD, cinematic: "cinematic.json", origin: { at: [10, 0, 0] } },
      cinematic: {
        format: "cinematic/1",
        length: 5,
        camera: [[0, 0, 2, -4, 0, 1, 0, 40]],
        link: { at, face: 0 },
        events: [{ t: 1, set: "Crowned" }],
      },
    });
    // (the fake game's Link has no body to move: asked to, it says where)
    const asked = () =>
      said(game)
        .map((l) => /^scenes: (\S+): Link not put at his place \((.*)\)$/.exec(l))
        .filter((m) => m !== null)
        .map((m) => `${m[1]} ${m[2]}`);
    const skip = async (n: number) => {
      assert.ok(await until(game, () => overridden(game)), all(game));
      game.input.setPad({ buttons: { plus: true } });
      assert.ok(await until(game, () => ends(game).length === n, 60), all(game));
      game.input.setPad({ buttons: { plus: false } });
      await game.frames(5);
      assert.equal(ends(game)[n - 1], "run skipped");
      assert.equal(overridden(game), false);
    };
    await begin(game);
    ops.add({ play: [door, stand("throne", { at: [4, 0, 9] }, { at: [5, 1, 9], face: 180 }), shot("after")] });
    await skip(1);
    assert.deepEqual(asked(), ["throne 5.0 1.0 9.0"], all(game));
    assert.deepEqual([own(game).SeenDoor, own(game).SeenThrone, own(game).SeenAfter], [1, 1, 1]);
    ops.add({ play: [door, stand("hall", { at: [1, 0, 1] }), film("crown", [0, 3, 0])] });
    await skip(2);
    assert.deepEqual(asked().slice(1), ["hall 1.0 0.0 1.0", "crown 10.0 3.0 0.0"], all(game));
    assert.deepEqual([own(game).SeenHall, own(game).Crowned, own(game).SeenCrown], [1, 1, 1]);
    assert.ok(!said(game).some((l) => /(throne|hall|after|crown) starts/.test(l)), "none of them shown");
    assert.deepEqual(game.faults, []);
  },

  "played as a map loads: after its arrival event, which would end it": async (game: FakeGame, assert) => {
    await begin(game);
    game.setState({ mode: "loading" });
    ops.add({ play: shot("arrives") });
    await game.frames(5);
    enter(game, FIELD);
    await game.frames(20);
    assert.equal(overridden(game), false, "the game's own event may still come");
    game.setState({ mode: "movie" });
    await game.frames(60);
    game.setState({ mode: "play" });
    await game.frames(20);
    assert.equal(overridden(game), false, "nor right after it");
    assert.ok(await until(game, () => ends(game).length > 0), all(game));
    assert.deepEqual(ends(game), ["run finished"]);
  },

  "a run still waiting as another save is loaded: stopped, its flags not set in that one": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(game);
    game.saveGame(1);
    game.claimHeldBy("camera", "other/cam");
    await does(game, { play: shot("late") }, 30);
    await does(game, { onLoad: shot("welcome") });
    assert.deepEqual(ends(game), []);
    game.loadSlot(1);
    enter(game, FIELD);
    await game.frames(5);
    assert.deepEqual(ends(game), ["run stopped"], all(game));
    game.claimHeldBy("camera", null);
    assert.ok(await until(game, () => ends(game).length === 2), all(game));
    await game.frames(90);
    assert.deepEqual([ends(game)[1], own(game).SeenWelcome, own(game).SeenLate], ["run finished", 1, undefined]);
    assert.equal(overridden(game), false);
  },

  "the same for a mod with its own flags and no storage, which is not told of a save loaded": async (
    game: FakeGame,
    assert,
  ) => {
    game.revoke("storage");
    await begin(game);
    await does(game, { flag: "ready" });
    game.claimHeldBy("camera", "other/cam");
    ops.add({ play: shot("late"), with: "flags" });
    ops.add({ play: shot("later"), with: "flags" });
    ops.add({ onMapLoading: shot("welcome"), with: "flags" });
    await game.frames(30);
    assert.deepEqual(ends(game), [], all(game));
    game.loadSlot(1);
    game.setState({ mode: "loading" });
    await game.frames(5);
    enter(game, FIELD);
    await game.frames(5);
    assert.deepEqual(ends(game), ["run stopped", "run stopped"], all(game));
    game.claimHeldBy("camera", null);
    assert.ok(await until(game, () => ends(game).length === 3), all(game));
    await game.frames(120);
    // (one asked for as the mod hears of the load is the new map's)
    assert.equal(ends(game)[2], "run finished");
    assert.equal(overridden(game), false);
    await does(game, { flag: "end" });
    assert.deepEqual(
      said(game)
        .filter((l) => l.startsWith("flags "))
        .at(-1),
      "flags ready=1 SeenWelcome=1 end=1",
      all(game),
    );
    assert.deepEqual(game.faults, []);
  },

  "a scene a flag starts, waiting as Link goes through a door, no storage: not lost, it plays once he is back": async (
    game: FakeGame,
    assert,
  ) => {
    game.revoke("storage");
    await begin(game);
    await does(game, { add: shot("bell", { starts: { flag: ":Rung" }, once: true }), with: "flags" });
    await does(game, { flag: "ready" });
    game.claimHeldBy("camera", "other/cam");
    await does(game, { flag: "Rung" }, 60);
    game.setState({ mode: "loading" });
    await game.frames(5);
    enter(game, "OtherField");
    await game.frames(5);
    game.claimHeldBy("camera", null);
    await game.frames(90);
    assert.ok(!said(game).some((l) => /bell starts/.test(l)), all(game));
    game.setState({ mode: "loading" });
    await game.frames(5);
    enter(game, FIELD);
    assert.ok(await until(game, () => overridden(game)), all(game));
    assert.ok(await until(game, () => !overridden(game)), all(game));
    await does(game, { flag: "end" });
    assert.ok(all(game).includes("SeenBell=1"), all(game));
    assert.deepEqual(game.faults, []);
  },

  "stopped: by the mod, by a load, by Link being elsewhere; the run says so, its flag not set": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(game);
    await does(game, { play: shot("a", {}, 5) });
    await does(game, { stop: true });
    assert.deepEqual(ends(game), ["run stopped"]);
    assert.equal(overridden(game), false);
    await does(game, { play: shot("b", {}, 5) });
    assert.ok(overridden(game));
    game.setState({ mode: "loading" });
    await game.frames(3);
    enter(game, OTHER);
    await game.frames(3);
    assert.equal(ends(game).length, 2, all(game));
    await does(game, { play: shot("c") }, 75);
    assert.deepEqual(ends(game), ["run stopped", "run stopped", "run stopped"]);
    assert.deepEqual(own(game), {});
    assert.equal(game.faults.length, 0, JSON.stringify(game.faults));
  },

  "runs wait for each other, and a scene due waits for them": async (game: FakeGame, assert) => {
    game.setFlag("Event.Due", 0);
    await begin(game, { add: shot("due", { starts: { flag: "Event.Due" } }) });
    ops.add({ play: shot("one") });
    ops.add({ play: shot("two") });
    game.setFlag("Event.Due", 1);
    await until(game, () => said(game).includes("scenes: due played, SeenDue set"), 400);
    const order = said(game)
      .filter((l) => / starts \(/.test(l))
      .map((l) => l.split(" ")[1]);
    assert.deepEqual(order, ["one", "two", "due"], all(game));
  },

  "removed: a scene waiting never plays, one playing ends there unseen": async (game: FakeGame, assert) => {
    game.setFlag("Event.Go", 0);
    await begin(game, { add: shot("a", { starts: { flag: "Event.Go" } }, 3) });
    game.setFlag("Event.Go", 1);
    assert.ok(await until(game, () => overridden(game)));
    await does(game, { remove: "a" });
    assert.equal(overridden(game), false);
    assert.equal(own(game).SeenA, undefined);
    assert.equal(await plays(game), false, "gone");
    await does(game, { add: shot("a", { starts: { flag: "Event.Go" } }) });
    assert.ok(await plays(game), "its id free again");
  },

  "a folder's scenes: each <id>/scene.json, a broken one left out alone and said": async (game: FakeGame, assert) => {
    await begin(game, { folder: "data/scenes" });
    assert.ok(said(game).includes("added good"), all(game));
    assert.ok(
      said(game).some((l) => l.startsWith("scenes: data/scenes/broken/scene.json left out: ")),
      all(game),
    );
    // (the folder is read from the disk: on a slow one the scene may have played before this looks)
    assert.ok(await until(game, () => own(game).SeenGood === 1), all(game));
  },

  "an item, whichever way Link gets it; not one he had and puts back": async (game: FakeGame, assert) => {
    await begin(game, { add: shot("bow", { starts: { item: "Weapon_Bow" }, once: false }) });
    game.takeItem("Weapon_Bow", 1, "putBack");
    assert.equal(await plays(game), false, "put back");
    for (const reason of [
      "pickedUp",
      "bought",
      "borrowed",
      "event",
      "script",
      "sequence",
      "museumTrade",
      "museumReturn",
      "used",
      "sold",
      "broke",
    ] as const) {
      game.takeItem("Weapon_Bow", 1, reason);
      assert.ok(await plays(game), `${reason}: ${all(game)}`);
    }
  },

  "what comes once: a hit to half its life, an item, a place, a song": async (game: FakeGame, assert) => {
    await begin(
      game,
      { add: shot("half", { starts: { life: "Enemy_Octorok", below: 0.5 } }) },
      { add: shot("bombs", { starts: { item: "Item_Bomb" } }) },
      { add: shot("chest", { starts: { check: "TestField/00a1b2c3d4e5f607" } }) },
      { add: shot("sun", { starts: { song: "sunsSong" } }) },
    );
    game.setActor("o", { type: "Enemy_Octorok", life: 8, maxLife: 8, position: { x: 3, y: 0, z: 0 } });
    await game.frames(20);
    game.damage({ target: "o", hit: 2 });
    assert.equal(await plays(game), false, "6 of 8");
    game.damage({ target: "o", hit: 2 });
    assert.ok(await plays(game, 5), all(game));
    game.damage({ target: "o", hit: 1 });
    assert.equal(await plays(game), false, "below already");
    assert.deepEqual([own(game).SeenHalf, own(game).SeenBombs], [1, undefined]);
    game.takeItem("Item_Arrow_Normal", 10).checkPlace("ffffffffffffffff").playSong("eponasSong");
    assert.equal(await plays(game), false, "others");
    game.takeItem("Item_Bomb", 5);
    assert.ok(await plays(game), all(game));
    game.checkPlace("00a1b2c3d4e5f607", { map: FIELD });
    assert.ok(await plays(game), all(game));
    game.playSong("sunsSong");
    assert.ok(await plays(game), all(game));
    assert.deepEqual([own(game).SeenBombs, own(game).SeenChest, own(game).SeenSun], [1, 1, 1]);
    game.takeItem("Item_Bomb", 5);
    assert.equal(await plays(game), false, "once");
    assert.equal(game.faults.length, 0, JSON.stringify(game.faults));
  },

  "a hit that takes an enemy below the share and kills it starts the scene; one that kills it already below does not":
    async (game: FakeGame, assert) => {
      await begin(game, { add: shot("half", { starts: { life: "Enemy_Octorok", below: 0.5 }, once: false }) });
      const enemy = (key: string) =>
        game.setActor(key, { type: "Enemy_Octorok", life: 10, maxLife: 10, position: { x: 3, y: 0, z: 0 } });
      enemy("a");
      enemy("b");
      await game.frames(20);
      game.damage({ target: "a", hit: 4 });
      assert.equal(await plays(game), false, "6 of 10");
      game.damage({ target: "a", hit: 6 });
      assert.ok(await plays(game), `killed from 6: ${all(game)}`);
      game.damage({ target: "b", hit: 6 });
      assert.ok(await plays(game), "4 of 10");
      game.damage({ target: "b", hit: 8 });
      assert.equal(await plays(game), false, "killed from 4, by a hit of 8");
      assert.deepEqual(game.faults, []);
    },

  "a mod's first scene of a kind that comes once, added while another plays: what comes before that one ends still starts it":
    async (game: FakeGame, assert) => {
      await begin(game, { add: shot("long", { starts: { enter: true } }, 8) });
      assert.ok(await until(game, () => overridden(game)), all(game));
      for (const [id, starts, comes] of [
        ["bombs", { item: "Item_Bomb" }, () => game.takeItem("Item_Bomb", 5)],
        ["sun", { song: "sunsSong" }, () => game.playSong("sunsSong")],
      ] as const) {
        ops.add({ add: shot(id, { starts }) });
        assert.ok(await until(game, () => said(game).includes(`added ${id}`)), all(game));
        await game.frames(1);
        comes();
        await game.frames(1);
      }
      assert.ok(overridden(game) && own(game).SeenLong === undefined, "the first still plays");
      assert.ok(await until(game, () => own(game).SeenBombs === 1 && own(game).SeenSun === 1, 1200), all(game));
    },

  "a scene in a place the mod lays: only once it is laid, and with Link in it": async (game: FakeGame, assert) => {
    await begin(game, { add: shot("mill", { map: "old-mill", starts: { enter: true } }, 1), with: "places" });
    assert.equal(await plays(game), false, "not told yet");
    await does(game, {
      lay: { id: "old-mill", map: FIELD, at: [100, 0, 0], area: { x: [90, 110], z: [-10, 10] } },
    });
    assert.equal(await plays(game), false, "Link out of it");
    game.setPlayer({ position: { x: 100, y: 0, z: 0 } });
    assert.ok(await until(game, () => overridden(game)), all(game));
    assert.deepEqual({ ...game.camera.view!.position }, { x: 100, y: 2, z: -4 });
  },

  "a scene that puts Link over a place's edge plays to its end: out of its own place, into another, and in a run":
    async (game: FakeGame, assert) => {
      const hall = { id: "hall", map: FIELD, at: [100, 0, 0], area: { x: [95, 105], z: [-5, 5] } };
      const moves = (at: readonly [number, number, number]) => ({
        shots: [
          { for: 0.5, eye: [0, 2, -4], look: [0, 1, 0], link: { at } },
          { for: 0.5, eye: [0, 3, -4], look: [0, 1, 0], sets: ":Last" },
        ],
      });
      game.setFlag("Event.Out", 0);
      game.setFlag("Event.In", 0);
      await begin(
        game,
        { lay: hall },
        { add: shot("out", { map: "hall", starts: { flag: "Event.Out" }, ...moves([20, 0, 0]) }), with: "places" },
        { add: shot("in", { starts: { flag: "Event.In" }, ...moves([100, 0, 0]) }), with: "places" },
      );
      game.setPlayer({ position: { x: 100, y: 0, z: 0 } });
      game.setFlag("Event.Out", 1);
      assert.ok(await until(game, () => overridden(game)), all(game));
      await game.frames(5);
      game.setPlayer({ position: { x: 120, y: 0, z: 0 } });
      await until(game, () => !overridden(game));
      assert.deepEqual([own(game).SeenOut, own(game).Last], [1, 1], `out of its place: ${all(game)}`);
      game.setFlag("Event.In", 1);
      assert.ok(await until(game, () => overridden(game)), all(game));
      await game.frames(5);
      game.setPlayer({ position: { x: 100, y: 0, z: 0 } });
      await until(game, () => !overridden(game));
      assert.equal(own(game).SeenIn, 1, `into another: ${all(game)}`);
      ops.add({
        play: [shot("one", { map: "hall", ...moves([20, 0, 0]) }), shot("two", { map: "hall" })],
        with: "places",
      });
      assert.ok(await until(game, () => overridden(game)), all(game));
      await game.frames(5);
      game.setPlayer({ position: { x: 120, y: 0, z: 0 } });
      assert.ok(await until(game, () => ends(game).length > 0), all(game));
      assert.deepEqual(ends(game), ["run finished"], all(game));
      assert.equal(said(game).filter((l) => l.includes("stopped before its end")).length, 0, all(game));
      assert.equal(game.faults.length, 0, JSON.stringify(game.faults));
    },

  "around an enemy in a place moved and turned: from where it is, as anywhere else; skipped and played from code too":
    async (game: FakeGame, assert) => {
      const mill = { id: "old-mill", map: FIELD, at: [100, 4, -60], turn: 90 };
      const fall = (id: string) =>
        shot(id, {
          map: "old-mill",
          starts: { death: "Enemy_Octorok" },
          origin: "enemy",
          shots: [{ for: 1, eye: [0, 2, 4], look: [0, 1, 0], link: { at: [0, 0, 3], face: 180 } }],
        });
      const fell = async (key: string) => {
        game.setActor(key, {
          type: "Enemy_Octorok",
          life: 8,
          maxLife: 8,
          position: { x: 105, y: 4, z: -50 },
          rotation: { yaw: 0, pitch: 0, roll: 0 },
        });
        await game.frames(5);
        game.damage({ target: key, hit: 8 });
      };
      // (the fake game's Link has no body to move: asked to, it says where)
      const linkPut = (id: string) =>
        said(game).filter((l) => l.startsWith(`scenes: ${id}: Link not put at his place`));
      const there = (id: string) => [`scenes: ${id}: Link not put at his place (105.0 4.0 -47.0)`];
      await begin(game, { lay: mill }, { add: fall("seen"), with: "places" });
      await fell("one");
      assert.ok(await until(game, () => overridden(game)), all(game));
      await game.frames(1);
      assert.deepEqual({ ...game.camera.view!.position }, { x: 105, y: 6, z: -46 }, all(game));
      await until(game, () => !overridden(game));
      assert.deepEqual(linkPut("seen"), there("seen"), all(game));

      ops.add({ add: fall("skipped"), with: "places" });
      await until(game, () => said(game).includes("added skipped"));
      await fell("two");
      assert.ok(await until(game, () => overridden(game)), all(game));
      game.input.setPad({ buttons: { plus: true } });
      assert.ok(await until(game, () => !overridden(game), 10), all(game));
      game.input.setPad({ buttons: { plus: false } });
      assert.equal(linkPut("skipped").at(-1), there("skipped")[0], all(game));

      ops.add({ play: fall("code"), at: { x: 105, y: 4, z: -50 }, with: "places" });
      assert.ok(await until(game, () => overridden(game)), all(game));
      await game.frames(1);
      assert.deepEqual({ ...game.camera.view!.position }, { x: 105, y: 6, z: -46 }, all(game));
      await until(game, () => ends(game).length > 0);
      assert.deepEqual(linkPut("code"), there("code"), all(game));
      assert.deepEqual(game.faults, []);
    },

  "a list played where an enemy is: a cinematic with an origin of its own keeps it": async (game: FakeGame, assert) => {
    const film = (id: string, more: { [k: string]: Value }) => ({
      scene: { format: "scene/1", id, map: FIELD, cinematic: "cinematic.json", ...more },
      cinematic: { format: "cinematic/1", length: 0.5, camera: [[0, 0, 2, -4, 0, 1, 0, 40]] },
    });
    const views: string[] = [];
    await begin(game);
    ops.add({
      play: [
        film("falls", { starts: { death: "Enemy_Octorok" }, origin: "enemy" }),
        film("throne", { origin: { at: [40, 0, 0] } }),
      ],
      at: { x: 10, y: 0, z: 0 },
    });
    await until(game, () => {
      const at = overridden(game) ? `${Math.round(game.camera.view!.position.x)}` : "";
      if (at && at !== views.at(-1)) views.push(at);
      return ends(game).length > 0;
    });
    assert.equal(views.slice(-2).join(" "), "10 40", `${views.join(" ")} ${all(game)}`);
    assert.deepEqual(ends(game), ["run finished"]);
  },

  "an enemy a hit left alive goes back to what it did, after a shot and after a cinematic": async (
    game: FakeGame,
    assert,
  ) => {
    const hit = (id: string, below: number) => ({
      id,
      map: FIELD,
      format: "scene/1",
      starts: { life: "Enemy_Octorok", below },
    });
    const act = { npc: "Enemy_Octorok", play: "Stagger" };
    await begin(
      game,
      { add: { scene: { ...hit("half", 0.5), shots: [{ for: 0.5, eye: [0, 2, 4], look: [0, 1, 0], ...act }] } } },
      {
        add: {
          scene: { ...hit("quarter", 0.25), cinematic: "cinematic.json", origin: "enemy" },
          cinematic: {
            format: "cinematic/1",
            length: 0.5,
            camera: [[0, 0, 2, 4, 0, 1, 0, 40]],
            events: [{ t: 0.1, ...act }],
          },
        },
      },
    );
    game.setActor("o", { type: "Enemy_Octorok", life: 8, maxLife: 8, position: { x: 3, y: 0, z: 0 } });
    game.setFaces("o", ["Idle", "Stagger"]);
    game.playAnimation("o", animSlots.body, "Idle");
    const body = () => game.animation("o").slots.find((x) => x.slot === animSlots.body)?.name;
    await game.frames(20);
    for (const [id, hits] of [
      ["half", 4],
      ["quarter", 2],
    ] as const) {
      game.damage({ target: "o", hit: hits });
      assert.ok(await until(game, () => body() === "Stagger"), `${id}: ${all(game)}`);
      await until(game, () => !overridden(game));
      await game.frames(2);
      assert.equal(body(), "Idle", `${id}: ${all(game)}`);
    }
    assert.deepEqual(game.faults, []);
  },

  "stopped from inside a flag's write: nothing more of the scene is done, in shots, in a cinematic, and in a skip":
    async (game: FakeGame, assert) => {
      game.setActor("smith", { type: "NpcCommon", file: "Npc_Smith", position: { x: 1, y: 0, z: 2 } });
      game.setFaces("smith", ["Idle", "Talk"]);
      game.playAnimation("smith", animSlots.body, "Idle");
      game.setActor("link", { type: "Player", position: { x: 0, y: 0, z: 0 } });
      game.setFaces("link", ["Idle", "Bow"]);
      game.playAnimation("link", animSlots.body, "Idle");
      const eye = { eye: [0, 2, -4], look: [0, 1, 0] };
      const shots = shot("shots", {
        shots: [
          { for: 0.3, ...eye },
          { for: 0.1, ...eye, sets: ":Halt", link: { play: "Bow" } },
          { for: 0.5, ...eye, sets: ":After" },
        ],
      });
      const film = (id: string, t: number): { scene: Value; cinematic: Value } => ({
        scene: { format: "scene/1", id, map: FIELD, cinematic: "cinematic.json", origin: { at: [0, 0, 0] } },
        cinematic: {
          format: "cinematic/1",
          length: 4,
          camera: [[0, 0, 2, -4, 0, 1, 0, 40]],
          events: [
            { t, set: "Halt" },
            { t, play: "Talk", npc: "Npc_Smith" },
            { t, play: "Bow" },
            { t, set: "After" },
          ],
        },
      });
      await begin(game);
      const free = async (n: number, why: string) => {
        assert.ok(await until(game, () => ends(game).length === n), `${why}: ${all(game)}`);
        await game.frames(5);
        assert.deepEqual(ends(game).at(-1), "run stopped", why);
        assert.equal(overridden(game), false, why);
        for (const who of ["link", "smith"]) {
          const now = game.animation(who).slots.find((x) => x.slot === animSlots.body)?.name;
          assert.equal(now, "Idle", `${why}: ${who} asked for nothing after it`);
          assert.equal(game.playAnimation(who, animSlots.body, "Idle"), true, `${why}: ${who}'s body is the game's`);
        }
        assert.ok(!said(game).some((l) => /After set|Error/.test(l)), `${why}: ${all(game)}`);
        assert.deepEqual(game.faults, [], why);
      };
      await does(game, { play: shots, with: "halts" });
      await free(1, "shots");
      await does(game, { play: shots, with: "halts" });
      // (one long frame over both shots: the second of them never begins)
      await game.frames(1, { dt: 0.5 });
      await free(2, "shots passed in one frame");
      await does(game, { play: film("film", 0.3), with: "halts" });
      await free(3, "cinematic");
      for (const [n, what] of [
        [
          4,
          shot("cut", {
            shots: [
              { for: 3, ...eye },
              { for: 1, ...eye, sets: ":Halt" },
              { for: 1, ...eye, sets: ":After" },
            ],
          }),
        ],
        [5, film("filmcut", 3)],
        [6, [shot("first", {}, 3), shots]],
      ] as const) {
        ops.add({ play: what as never, with: "halts" });
        assert.ok(await until(game, () => overridden(game)), all(game));
        game.input.setPad({ buttons: { plus: true } });
        await until(game, () => ends(game).length === n, 60);
        game.input.setPad({ buttons: { plus: false } });
        await free(n, `skip ${n}`);
      }
    },

  "the places are asked for once a look, however many scenes wait": async (game: FakeGame, assert) => {
    const waits = (id: string) => ({
      add: shot(id, { map: "hall", starts: { flag: ":Never" } }),
      with: "places-counted",
    });
    await begin(game, { lay: { id: "hall", map: FIELD, at: [0, 0, 0] } }, waits("a"), waits("b"), waits("c"));
    const asked = () => said(game).filter((l) => l === "places asked").length;
    const before = asked();
    await game.frames(60);
    const looks = asked() - before;
    // (a second of play: a look each quarter of it)
    assert.ok(looks >= 3 && looks <= 5, `${looks} times`);
  },

  "a place laid anew somewhere else while its scene waits: played at its new points": async (
    game: FakeGame,
    assert,
  ) => {
    const hall = (x: number) => ({ id: "hall", map: FIELD, at: [x, 0, 0] });
    game.setFlag("Event.Go", 0);
    await begin(
      game,
      { lay: hall(100) },
      { add: shot("wait", { map: "hall", after: 1, starts: { flag: "Event.Go" } }), with: "places" },
    );
    game.setFlag("Event.Go", 1);
    await game.frames(30);
    await does(game, { relay: hall(300) });
    assert.ok(await until(game, () => overridden(game)), all(game));
    await game.frames(1);
    assert.equal(Math.round(game.camera.view!.position.x), 300, all(game));
  },

  "a scene of a place no places tell of: refused with no places at all, else said, once": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(
      game,
      { add: shot("none", { map: "attic", starts: { enter: true } }) },
      { add: shot("attic", { map: "attic", starts: { enter: true } }), with: "places" },
    );
    await game.frames(60);
    assert.ok(
      said(game).some((l) => /^refused: ArgumentError: .*"attic" is a place of yours/.test(l)),
      all(game),
    );
    assert.equal(
      said(game).filter((l) => l === 'scenes: attic waits: your "places" have no "attic" now').length,
      1,
      all(game),
    );
  },

  "the mod's own flags in place of its save store: nothing plays before they are ready": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(game, { add: shot("a", { starts: { flag: ":Go" } }), with: "flags" }, { flag: "Go" });
    assert.equal(await plays(game), false);
    await does(game, { flag: "ready" });
    assert.ok(await plays(game), all(game));
    await does(game, { flag: "x" });
    assert.ok(
      said(game).some((l) => l.includes("SeenA=1")),
      all(game),
    );
    assert.deepEqual(own(game), {});
  },

  "a name of the mod's for an actor; a scene it leaves out ends as a skip": async (game: FakeGame, assert) => {
    game.setActor("the-smith", { type: "NpcCommon", file: "Npc_Mine", position: { x: 40, y: 0, z: 0 } });
    game.setFaces("the-smith", ["Idle", "Talk"]);
    await begin(
      game,
      { add: shot("intro", { starts: { enter: true } }), with: "left-out" },
      {
        add: shot("talk", {
          starts: { flag: ":SeenIntro" },
          shots: [{ for: 0.5, eye: [0, 2, -4], look: [0, 1, 0], npc: "smith", play: "Talk" }],
        }),
        with: "smith",
      },
    );
    assert.ok(await until(game, () => own(game).SeenIntro === 1), all(game));
    assert.ok(!said(game).some((l) => l.startsWith("scenes: intro starts")), "never on screen");
    assert.ok(await until(game, () => overridden(game)), all(game));
    await game.frames(5);
    assert.equal(game.animation("the-smith").slots[animSlots.body]?.name, "Talk", all(game));
  },

  "refused, each said why": async (game: FakeGame, assert) => {
    await begin(
      game,
      { add: shot("a", { starts: { enter: true } }) },
      { add: shot("a", { starts: { enter: true } }) },
      { add: shot("b") },
      { add: shot("c", { starts: { enter: true }, format: "scene/2" }) },
      { play: { scene: { ...shot("d").scene, starts: { death: "Enemy_Octorok" }, origin: "enemy" } } },
      { add: "data/none/scene.json" },
    );
    const refused = said(game).filter((l) => l.startsWith("refused: "));
    for (const [i, why] of [
      /the id "a" is/,
      /wants what "starts" it/,
      /reads up to 1/,
      /wants the option "at"/,
      /none/,
    ].entries())
      assert.ok(why.test(refused[i] ?? ""), `${i}: ${refused[i]}`);
  },

  "Debug > Skip cinematics: a scene skipped after the game's grace, its flags set; one not skippable plays through":
    async (game: FakeGame, assert) => {
      await begin(game);
      game.skipCutscenes();
      await does(game, { play: shot("auto", {}, 4) });
      assert.ok(overridden(game), "started");
      assert.ok(await until(game, () => ends(game).length > 0, 60), all(game));
      assert.deepEqual([ends(game)[0], own(game).SeenAuto], ["run skipped", 1]);
      await does(game, { play: shot("vowed", { skippable: false }, 2) });
      await game.frames(50);
      assert.ok(overridden(game), "past the grace");
      game.skipCutscenes(false);
      await until(game, () => ends(game).length > 1);
      assert.equal(ends(game)[1], "run finished");
    },

  "the mod's own animation rules hold while a scene holds a body, and after it": async (game: FakeGame, assert) => {
    await begin(game);
    game.setActor("cucco", { type: "Animal_Cucco", position: { x: 2, y: 0, z: 0 } });
    game.setActor("smith", { type: "NpcCommon", file: "Npc_Smith", position: { x: 1, y: 0, z: 2 } });
    game.setFaces("smith", ["Idle", "Talk"]);
    game.playAnimation("smith", animSlots.body, "Idle");
    await game.frames(1);
    const rolls = () => {
      game.playAnimation("cucco", animSlots.body, "Roll");
      return game.animation("cucco").slots.find((x) => x.slot === animSlots.body)?.name === "Roll";
    };
    game.setFaces("cucco", ["Roost", "Roll"]);
    game.playAnimation("cucco", animSlots.body, "Roost");
    await does(game, { rule: "Animal_Cucco" });
    assert.equal(rolls(), false, "the mod's rule cancels the cucco's play");
    await does(game, {
      play: shot("held", { shots: [{ for: 1, eye: [0, 2, -4], look: [0, 1, 0], npc: "Npc_Smith", play: "Talk" }] }),
    });
    assert.ok(overridden(game), all(game));
    assert.equal(game.playAnimation("smith", animSlots.body, "Idle"), false, `the smith held: ${all(game)}`);
    assert.equal(rolls(), false, "while he is held");
    await until(game, () => ends(game).length > 0);
    await game.frames(2);
    assert.equal(rolls(), false, "after it");
    await does(game, { rule: null });
    assert.ok(said(game).includes("rules cleared: true"), all(game));
    assert.equal(rolls(), true, "none left");
  },

  "a cinematic's sound: loaded once for every play (a mod may hold 64), and seventy plays refuse none": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(game);
    const film = {
      scene: {
        format: "scene/1",
        id: "ticking",
        map: FIELD,
        cinematic: "cinematic.json",
        origin: { at: [0, 0, 0] },
      },
      cinematic: {
        format: "cinematic/1",
        length: 0.1,
        camera: [[0, 0, 2, -4, 0, 1, 0, 40]],
        events: [{ t: 0, sound: "tick.wav" }],
      },
      folder: "data/film",
    } as const;
    for (let n = 1; n <= 70; n++) {
      ops.add({ play: film });
      assert.ok(await until(game, () => ends(game).length >= n, 120), all(game));
    }
    assert.ok(!said(game).some((l) => /tick\.wav/.test(l)), all(game));
    assert.deepEqual(game.faults, []);
  },

  "a sound the game refuses is said, and the cinematic plays on to its end": async (game: FakeGame, assert) => {
    await begin(game);
    // (past 100 km from the world's origin, where no play is taken: the file's own place is within it)
    ops.add({
      play: {
        scene: {
          format: "scene/1",
          id: "far",
          map: FIELD,
          cinematic: "cinematic.json",
          origin: { at: [60_000, 0, 0] },
        },
        cinematic: {
          format: "cinematic/1",
          length: 1,
          camera: [[0, 0, 2, -4, 0, 1, 0, 40]],
          events: [
            { t: 0, sound: "tick.wav", at: [60_000, 0, 0] },
            { t: 0.5, set: "After" },
          ],
        },
        folder: "data/film",
      },
    });
    assert.ok(await until(game, () => ends(game).length > 0), all(game));
    assert.ok(
      said(game).some((l) => /the sound tick\.wav: .*100000 m/.test(l)),
      all(game),
    );
    assert.deepEqual([ends(game)[0], own(game).After], ["run finished", 1]);
    assert.equal(overridden(game), false);
  },

  "Link's mark straight above him moves him, played and skipped": async (game: FakeGame, assert) => {
    await begin(game);
    const film = (id: string, y: number) => ({
      scene: { format: "scene/1", id, map: FIELD, cinematic: "cinematic.json", origin: { at: [0, 0, 0] } },
      cinematic: {
        format: "cinematic/1",
        length: 1,
        camera: [[0, 0, 2, -4, 0, 1, 0, 40]],
        link: { at: [0, y, 0], face: 0 },
      },
    });
    // (the fake game's Link has no body to move: asked to, it says so)
    const asked = () => said(game).filter((l) => /Link not put at his place/.test(l)).length;
    ops.add({ play: film("there", 0) });
    assert.ok(await until(game, () => ends(game).length > 0), all(game));
    assert.equal(asked(), 0, "already on his mark");
    ops.add({ play: film("above", 3) });
    assert.ok(await until(game, () => ends(game).length > 1), all(game));
    assert.ok(asked() > 0, all(game));
    const before = asked();
    ops.add({ play: film("above", 3), with: "all-left-out" });
    assert.ok(await until(game, () => ends(game).length > 2), all(game));
    assert.ok(asked() > before, `skipped: ${all(game)}`);
  },
} satisfies Tests;
