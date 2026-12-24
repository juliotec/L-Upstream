import gfx from "longshot/gfx";
import type { Tests } from "longshot/testing";

export default {
  "switching back releases the old selector and registers the new one": async (game, assert) => {
    await game.frames(1);
    for (const mode of [1, 2, 3, 4, 3, 2, 0]) {
      game.setSetting("mode", mode);
      await game.frames(1);
      if (mode < 2) continue;
      // The script owns this (program, count) pair, even when the hash misses.
      const key = mode === 2 ? "a5ab9e9efb5f0553" : "*";
      assert.throws(() => gfx.programs.replaceMaterial(key, {
        shader: "effects/bands.material.glsl",
        indices: 96,
        stride: 24,
        indexHash: "4e3527114946839a",
      }), /already owns program/);
    }
    assert.deepEqual(game.logs.map((l) => l.text), [
      "Original", "Preload only", "Exact program", "Wildcard", "Wrong hash", "Wildcard", "Exact program", "Original",
    ]);
  },
} satisfies Tests;
