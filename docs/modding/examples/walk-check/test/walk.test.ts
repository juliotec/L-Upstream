// Walk Check's tests, against the fake game, which has no collision to ask: what the mod does without one. What it draws over
// a real ground is a game run's to show.

import type { RayHit, ShapeHit, Vec3, WorldShape } from "longshot";
import type { FakeGame, Tests } from "longshot/testing";
import type { CastShape } from "longshot/world";
import { check, clear, isShown } from "../src/walk.ts";

/** Casts that hit nothing, counted: every way's ground ends. Link stands at `at`, or there is none. The lines drawn are
 * counted too, and how many are still up. */
const counted = (at?: Vec3) => {
  const asked: string[] = [];
  const lines = { drawn: 0, up: 0 };
  const none = (from: Vec3) => ({ hit: false, position: from }) as unknown;
  return {
    asked,
    lines,
    start: () => at,
    cast: async (shape: CastShape, from: Vec3) => (asked.push(shape.kind), none(from) as ShapeHit),
    ray: async (from: Vec3) => (asked.push("ray"), none(from) as RayHit),
    line: () => (lines.drawn++, lines.up++, { release: () => void lines.up-- }) as unknown as WorldShape,
  };
};

const press = async (game: FakeGame) => {
  game.input.holdKey("G");
  await game.frames(1);
  game.input.releaseKey("G");
  await game.frames(2);
};

const BODY_MIDDLE = 1.05;   // the middle of the swept body over the ground it is swept from (walk.ts: STEP + HEIGHT / 2)

/** A game whose ground is `height(x, z)` (none where it gives none), with a `wall` a body is stopped at. A body swept from
 * one place to another is stopped where the ground on its way comes above its lowest point. Where the walk drew: the places
 * reached (green), walls (yellow) and ends (red), by their x, z. */
const over = (height: (x: number, z: number) => number | undefined, wall?: (x: number, y: number) => boolean) => {
  const drawn: Record<string, Set<string>> = { "#40e060": new Set(), "#ffd030": new Set(), "#ff3030": new Set() };
  const slope = (x: number, z: number) => ((height(x + 0.01, z) ?? 0) - (height(x - 0.01, z) ?? 0)) / 0.02;
  const ask = {
    start: () => ({ x: 0, y: height(0, 0) ?? 0, z: 0 }),
    cast: async (_shape: CastShape, from: Vec3, to: Vec3) => {
      for (let k = 0; k <= 20; k++) {
        const x = from.x + (to.x - from.x) * k / 20, z = from.z + (to.z - from.z) * k / 20;
        const low = from.y - BODY_MIDDLE + 0.5;
        // (its round end touches a slope before its middle is over it)
        const near = Math.max(height(x + 0.2, z) ?? -99, height(x, z) ?? -99);
        if (near > low + 0.05 || wall?.(x, low))
          return { hit: true, position: { x, y: from.y, z } } as unknown as ShapeHit;
      }
      return { hit: false, position: to } as unknown as ShapeHit;
    },
    ray: async (from: Vec3, to: Vec3) => {
      const y = height(from.x, from.z);
      if (y === undefined || y > from.y || y < to.y)
        return { hit: false, position: to } as unknown as RayHit;
      const s = slope(from.x, from.z), n = Math.hypot(s, 1);
      return { hit: true, position: { x: from.x, y, z: from.z }, normal: { x: -s / n, y: 1 / n, z: 0 } } as unknown as RayHit;
    },
    line: (_from: Vec3, to: Vec3, color: string) => {
      drawn[color]?.add(`${Math.round(to.x)},${Math.round(to.z)}`);
      return { release() {} } as unknown as WorldShape;
    },
  };
  return { ask, green: drawn["#40e060"]!, yellow: drawn["#ffd030"]!, red: drawn["#ff3030"]! };
};

export default {
  "without the game's collision nothing is drawn": {
    fake: true,
    run: async (game, assert) => {
      game.enterMap("test-field");
      game.setPlayer({ position: { x: 0, y: 0, z: 0 } });
      await press(game);
      assert.equal(game.gfx.world.shapes.length, 0);
      if (!game.hasFeature("world.cast"))
        assert.deepEqual(game.logs.map((l) => l.text), ["walk check: this build asks the game's collision nothing"]);
    },
  },

  "with no Link there is nothing to walk from": {
    fake: true,
    run: async (game, assert) => {
      await press(game);
      assert.equal(game.gfx.world.shapes.length, 0);
      // (the build's own refusal is for a Link who is there: without him nothing is said, so the guard is what stopped it)
      assert.deepEqual(game.logs.map((l) => l.text), []);
    },
  },

  "the walk asks no cast with no Link, and asks with him": {
    fake: true,
    run: async (game, assert) => {
      const none = counted();
      await check(none);
      assert.deepEqual(none.asked, [], "no Link: nothing asked");
      assert.equal(none.lines.drawn, 0, "no Link: nothing drawn");
      const ask = counted({ x: 0, y: 0, z: 0 });
      await check(ask);
      // (the same casts, asked: four ways from him, a sweep then a ray each, and every ground ends)
      assert.equal(ask.asked.filter((a) => a === "capsule").length, 4);
      assert.equal(ask.asked.filter((a) => a === "ray").length, 4);
      assert.ok(ask.lines.drawn > 0, "the ends are drawn");
      clear();
      assert.equal(ask.lines.up, 0, "a clear takes them away");
    },
  },

  "a ramp of 30 degrees and one of 50 are walked, one of 70 is a wall": {
    fake: true,
    run: async (_game, assert) => {
      for (const [degrees, walked] of [[30, true], [50, true], [70, false]] as const) {
        const up = Math.tan(degrees * Math.PI / 180);
        const { ask, green, yellow } = over((x) => Math.max(0, x - 1.5) * up);
        await check(ask);
        assert.equal(green.has("5,0"), walked, `${degrees} degrees`);
        assert.equal(yellow.size > 0, !walked, `${degrees} degrees`);
        clear();
      }
    },
  },

  "a slope down of 50 degrees is walked, one of 70 is where he slides": {
    fake: true,
    run: async (_game, assert) => {
      for (const [degrees, walked] of [[50, true], [70, false]] as const) {
        const down = Math.tan(degrees * Math.PI / 180);
        const { ask, green, yellow } = over((x) => -Math.max(0, x - 1.5) * down);
        await check(ask);
        assert.equal(green.has("3,0"), walked, `${degrees} degrees`);
        assert.equal(yellow.size > 0, !walked, `${degrees} degrees`);
        clear();
      }
    },
  },

  "a ledge he climbs is walked, one too high is a wall": {
    fake: true,
    run: async (_game, assert) => {
      for (const [high, walked] of [[0.4, true], [1.5, true], [2.1, true], [2.6, false]] as const) {
        const { ask, green, yellow } = over((x) => (x > 2.5 ? high : 0));
        await check(ask);
        assert.equal(green.has("6,0"), walked, `${high} m`);
        assert.equal(yellow.size > 0, !walked, `${high} m`);
        clear();
      }
    },
  },

  "a low wall is gone over and a high one is not": {
    fake: true,
    run: async (_game, assert) => {
      for (const [high, walked] of [[1, true], [4, false]] as const) {
        const { ask, green } = over(() => 0, (x, low) => x > 2.4 && x < 2.6 && low < high);
        await check(ask);
        assert.equal(green.has("6,0"), walked, `${high} m`);
        clear();
      }
    },
  },

  "the ground's end is red, and a drop he lands from is walked": {
    fake: true,
    run: async (_game, assert) => {
      const { ask, green, red } = over((x) => (x < -2.5 ? undefined : x > 2.5 ? -6 : 0));
      await check(ask);
      assert.ok(red.has("-3,0"));
      assert.ok(!green.has("-3,0"));
      assert.ok(green.has("6,0"));
      clear();
    },
  },

  "a game that does not answer stops the check": {
    fake: true,
    run: async (_game, assert) => {
      const { ask, green } = over(() => 0);
      let asked = 0;
      await check({ ...ask, cast: (...a) => (++asked > 20 ? Promise.resolve(null) : ask.cast(...a)) });
      assert.ok(green.size > 0, "it had begun");
      assert.ok(!isShown(), "what it drew is taken away: it would look like all there is");
      assert.ok(asked <= 40, "and it asked no more");
    },
  },
} satisfies Tests;
