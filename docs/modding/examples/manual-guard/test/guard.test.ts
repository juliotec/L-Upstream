// Manual Guard's tests, against the fake game: game.lockOnGuardBlocked is whether Link's guard at a lock-on is held down,
// as the game would read it.

import type { Tests } from "longshot/testing";

export default {
  "the guard is down until its key is held": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    assert.equal(game.lockOnGuardBlocked, true);
    game.input.holdKey("G");
    await game.frames(2);
    assert.equal(game.lockOnGuardBlocked, false);   // the game's own guard
    game.input.releaseKey("G");
    await game.frames(2);
    assert.equal(game.lockOnGuardBlocked, true);
  },

  "the mod stopped, the guard is the game's again": async (game, assert) => {
    game.enterMap("test-field");
    await game.frames(2);
    game.stop();
    await game.frames(2);
    assert.equal(game.lockOnGuardBlocked, false);
  },
} satisfies Tests;
