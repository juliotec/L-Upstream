// What the module keeps in a save and takes from it: a scene waiting as the player saves, whatever starts it, at any moment
// of it; the mod changed, or its scenes gone, by the time the save is loaded; a save that holds something else there.

import type { Value } from "longshot";
import { registry } from "longshot/mods";
import type { FakeGame, Tests } from "longshot/testing";

import type { Op } from "../src/main.ts";

type Kept = { readonly [id: string]: unknown };
const FIELD = "TestField";
const BOSS = "Enemy_Octorok";
const said = (game: FakeGame) => game.logs.map((l) => l.text);
const all = (game: FakeGame) => said(game).join(" | ");
const kept = (game: FakeGame, key: string): Kept =>
  (game.storedData("save") as { readonly [key: string]: Kept } | null | undefined)?.[`longshot/cinematics:${key}`] ??
  {};
const own = (game: FakeGame) => kept(game, "flags");
const waiting = (game: FakeGame) => Object.keys(kept(game, "waiting"));
const overridden = (game: FakeGame): boolean => game.camera.view?.overridden === true;

const scene = (id: string, starts: Value, more: { [k: string]: Value } = {}) => ({
  scene: {
    format: "scene/1",
    id,
    map: FIELD,
    starts,
    shots: [{ for: 0.5, eye: [0, 2, 4], look: [0, 1, 0] }],
    ...more,
  },
});

const enter = (game: FakeGame, map = FIELD) => {
  game.enterMap(map);
  game.setPlayer({ position: { x: 0, y: 0, z: 0 } });
};
/** What the mod was asked so far: taken back before its next session, which would be asked it again. */
const asked: { remove(): void }[] = [];
async function add(game: FakeGame, ...of: Op[]) {
  const before = said(game).filter((l) => /^(added|refused:) /.test(l)).length;
  for (const o of of) asked.push(registry<Op>("test/scenes:ops").add(o));
  await until(game, () => said(game).filter((l) => /^(added|refused:) /.test(l)).length >= before + of.length);
  assertNone(said(game).filter((l) => l.startsWith("refused:")));
}
const assertNone = (lines: string[]) => {
  if (lines.length) throw new Error(lines.join(" | "));
};
async function until(game: FakeGame, done: () => boolean, frames = 300): Promise<boolean> {
  for (let n = 0; n < frames && !done(); n++) await game.frames(1);
  return done();
}
async function begin(game: FakeGame, slot = 0) {
  asked.length = 0;
  await game.start();
  game.loadSlot(slot);
  enter(game);
  await game.frames(5);
}
/** The player's next session, that save loaded. */
async function session(game: FakeGame, slot: number, map = FIELD) {
  for (const o of asked.splice(0)) o.remove();
  game.fresh();
  await game.frames(2);
  game.loadSlot(slot);
  enter(game, map);
  await game.frames(5);
}
const boss = (game: FakeGame, key = "boss") =>
  game.setActor(key, { type: BOSS, life: 8, maxLife: 8, visible: true, position: { x: 10, y: 1, z: 20 } });

export default {
  "whatever comes once: saved as its scene waits, that scene ends in the next session as if skipped, and only then":
    async (game: FakeGame, assert) => {
      const kinds: { readonly [kind: string]: [Value, () => unknown] } = {
        death: [{ death: BOSS }, () => game.damage({ target: "boss", hit: 8 })],
        life: [{ life: BOSS, below: 0.5 }, () => game.damage({ target: "boss", hit: 5 })],
        item: [{ item: "Item_Bomb" }, () => game.takeItem("Item_Bomb", 5)],
        check: [{ check: "TestField/00a1b2c3d4e5f607" }, () => game.checkPlace("00a1b2c3d4e5f607")],
        song: [{ song: "sunsSong" }, () => game.playSong("sunsSong")],
      };
      for (const [kind, [starts, come]] of Object.entries(kinds)) {
        await (kind === "death" ? begin(game) : session(game, 0));
        await add(game, { add: scene(kind, starts, { after: 5 }) });
        boss(game);
        await game.frames(5);
        come();
        await game.frames(3);
        assert.deepEqual(waiting(game), [kind], `${kind}: ${all(game)}`);
        game.saveGame(1);
        await session(game, 1);
        assert.deepEqual(own(game), {}, `${kind}: its scene not added yet`);
        await add(game, { add: scene(kind, starts, { after: 5 }) });
        await game.frames(90);
        assert.deepEqual([Object.values(own(game)), waiting(game)], [[1], []], `${kind}: ${all(game)}`);
      }
    },

  "two scenes of one death, saved in the half second after it and as the first plays: both end, wherever Link is then":
    async (game: FakeGame, assert) => {
      const two: Op[] = ["one", "two"].map((id) => ({ add: scene(id, { death: BOSS }) }));
      await begin(game);
      await add(game, ...two);
      await game.frames(90);
      boss(game);
      await game.frames(5);
      game.damage({ target: "boss", hit: 8 });
      await game.frames(3);
      game.saveGame(1);
      assert.ok(await until(game, () => overridden(game)), all(game));
      await game.frames(5);
      game.saveGame(2);
      for (const slot of [1, 2]) {
        await session(game, slot, slot === 1 ? FIELD : "OtherField");
        assert.deepEqual(waiting(game).sort(), ["one", "two"], `slot ${slot}`);
        await add(game, ...two);
        await game.frames(90);
        assert.deepEqual([own(game), waiting(game)], [{ SeenOne: 1, SeenTwo: 1 }, []], `slot ${slot}: ${all(game)}`);
      }
    },

  "a waiting scene that leaves no flag by the load: ended once, not at each look": async (game: FakeGame, assert) => {
    await begin(game);
    await add(game, { add: scene("fall", { death: BOSS }, { after: 5 }) });
    boss(game);
    await game.frames(5);
    game.damage({ target: "boss", hit: 8 });
    await game.frames(3);
    game.saveGame(1);
    await session(game, 1);
    await add(game, { add: scene("fall", { death: BOSS }, { once: false }) });
    await game.frames(200);
    assert.ok(said(game).filter((l) => /ended as if skipped/.test(l)).length <= 1, all(game));
    assert.deepEqual(waiting(game), []);
  },

  "a save with something else in the module's place: nothing ends by it, and the scene plays": async (
    game: FakeGame,
    assert,
  ) => {
    const odd: Value[] = [{ fall: 1 }, { fall: null }, { fall: { death: BOSS } }, ["fall"], "fall", 7, null];
    odd.forEach((v, slot) => {
      game.seedStorage("save", { "longshot/cinematics:waiting": v }, { slot });
    });
    for (const [slot, v] of odd.entries()) {
      await (slot === 0 ? begin(game, 0) : session(game, slot));
      await add(game, { add: scene("fall", { item: "Item_Bomb" }) });
      await game.frames(90);
      assert.deepEqual(own(game), {}, `${JSON.stringify(v)}: ${all(game)}`);
      game.takeItem("Item_Bomb", 5);
      assert.ok(await until(game, () => own(game).SeenFall === 1), `${JSON.stringify(v)}: ${all(game)}`);
      assert.deepEqual(waiting(game), []);
    }
  },

  "a scene and flags named as what every object of the language has: not set, not waiting, by that": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(game);
    await add(
      game,
      { add: scene("constructor", { item: "Item_Bomb" }) },
      { add: scene("by-flag", { flag: ":constructor" }) },
      { add: scene("by-while", { enter: true }, { while: ":toString" }) },
    );
    await game.frames(200);
    assert.deepEqual([own(game), waiting(game)], [{}, []], all(game));
    game.takeItem("Item_Bomb", 5);
    assert.ok(await until(game, () => own(game).SeenConstructor === 1), all(game));
  },

  "a scene whose flags cannot be read as an enemy falls: said, and the next scene of that death still plays": async (
    game: FakeGame,
    assert,
  ) => {
    await begin(game);
    boss(game);
    // (another scene plays meanwhile: a look for one to start would leave the faulty one out first)
    await add(game, {
      add: scene("long", { enter: true }, { shots: [{ for: 3, eye: [0, 2, 4], look: [0, 1, 0] }] }),
    });
    assert.ok(await until(game, () => overridden(game)), all(game));
    await add(
      game,
      { add: scene("faulty", { death: BOSS }), with: "throws-ready" },
      { add: scene("fine", { death: BOSS }) },
    );
    game.damage({ target: "boss", hit: 8 });
    assert.ok(await until(game, () => own(game).SeenFine === 1), all(game));
    assert.ok(
      said(game).some((l) => /faulty left out: .*no flags yet/.test(l)),
      all(game),
    );
    assert.deepEqual(game.faults, []);
  },

  "another playthrough come in as a flag's scene plays, no map load told: it is not seen in that one": async (
    game: FakeGame,
    assert,
  ) => {
    game.setFlag("Event.Go", 0);
    await begin(game);
    await add(game, { add: scene("by-flag", { flag: "Event.Go" }) });
    await game.frames(90);
    game.saveGame(1);
    game.setFlag("Event.Go", 1);
    assert.ok(await until(game, () => overridden(game)), all(game));
    game.loadSlot(1);
    await game.frames(90);
    assert.equal(own(game).SeenByFlag, undefined, all(game));
  },
} satisfies Tests;
