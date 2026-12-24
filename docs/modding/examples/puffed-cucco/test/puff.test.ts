// Puffed Cucco's tests against the fake game: its animation file named in the copy's AnimationResources, last.
// (In a game run the mod's "Wait" then plays in place of the game's own: docs/dev/reference/assets.md.)

import type { FakeContent, FakeGame, Tests } from "longshot/testing";

const WORD = "M594d9a2d";   // (the FNV-1a 32 of "local/puffed-cucco")
const PUFFED = `Animal_${WORD}_PuffedCucco`;

function content(game: FakeGame): FakeContent {
  if (!game.content)
    throw new Error("no content stage ran");
  return game.content;
}

export default {
  "the animation file is served under the cucco's name, as a zstd frame": async (game, assert) => {
    await game.start();
    assert.equal(content(game).error, null);
    assert.deepEqual(content(game).outputs[`romfs/Model/${WORD}_PuffedCucco_A0.anim.bfres.zs`], { from: "zs:anims/puff.anim.bfres" });
  },

  "it goes last in the copy's AnimationResources": async (game, assert) => {
    await game.start();
    const ops = content(game).outputs[`packs/${PUFFED}/AnimationRef.json`];
    assert.ok(typeof ops === "object" && JSON.stringify(ops.ops) === JSON.stringify(
      [{ op: "add", path: "AnimationResources/-", value: { ModelProjectName: `${WORD}_PuffedCucco_A0` } }]));
    assert.ok(game.logs.some((l) => l.text.startsWith(`content: ${PUFFED} at 0x`)));
  },
} satisfies Tests;
