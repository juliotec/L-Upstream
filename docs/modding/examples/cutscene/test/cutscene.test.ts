// Cutscene's tests, against the fake game: game.camera.view.overridden says whether a scene has the camera, and
// game.audio.plays has the chime. The scenes' files are read from the mod's folder, so a test first waits for the mod to say
// it has them.

import type { FakeGame, Tests } from "longshot/testing";

const FOREST = "KokiriForest_Child";
const said = (game: FakeGame) => game.logs.map((l) => l.text);
const shown = (game: FakeGame) => game.camera.view?.overridden === true;

async function until(game: FakeGame, done: () => boolean, frames = 900): Promise<boolean> {
  for (let n = 0; n < frames && !done(); n++)
    await game.frames(1);
  return done();
}
/** A playthrough with the scenes added, Link in `map`. */
async function begin(game: FakeGame, map: string) {
  game.loadSlot(0);
  game.enterMap(map).setPlayer({ position: { x: 0, y: 0, z: 0 } });
  await until(game, () => said(game).some((l) => l.startsWith("scenes: ")));
}
const defeat = async (game: FakeGame, key: string) => {
  game.setActor(key, { type: "Enemy_Dekubaba_Withered", life: 8, maxLife: 8, visible: true, position: { x: 4, y: 0, z: 9 } });
  await game.frames(2);
  game.damage({ target: key, hit: 8 });
};

export default {
  "both scenes are read": async (game, assert) => {
    await begin(game, "HyruleField_Child");
    assert.ok(said(game).includes("scenes: lantern, lookout"), said(game).join(" | "));
    assert.ok(!(await until(game, () => shown(game), 120)), "nothing plays in another map");
  },

  "the forest is looked over once": async (game, assert) => {
    await begin(game, FOREST);
    assert.ok(await until(game, () => shown(game)), said(game).join(" | "));
    assert.ok(await until(game, () => !shown(game)), "and the camera is the player's again");
    game.enterMap("HyruleField_Child");
    await game.frames(60);
    game.enterMap(FOREST);
    assert.ok(!(await until(game, () => shown(game), 300)), "not a second time");
  },

  "the first Deku Baba to fall leaves a lantern, with its chime": async (game, assert) => {
    await begin(game, FOREST);
    await until(game, () => shown(game));
    await until(game, () => !shown(game));
    await defeat(game, "baba");
    assert.ok(await until(game, () => shown(game), 120), said(game).join(" | "));
    assert.ok(await until(game, () => game.audio.plays.length > 0), "the chime");
    const [chime] = game.audio.plays;
    assert.ok(chime.sound.endsWith("chime.wav"), chime.sound);
    assert.deepEqual([chime.at?.x, chime.at?.z], [4, 9], "where it fell");
    await until(game, () => !shown(game));
    await defeat(game, "another");
    assert.ok(!(await until(game, () => shown(game), 300)), "the first one only");
    assert.deepEqual(game.faults, []);
  },

  "the key plays the lantern in front of Link": async (game, assert) => {
    await begin(game, "HyruleField_Child");
    game.enterMap(FOREST).setPlayer({ position: { x: 10, y: 0, z: 0 } });
    await until(game, () => shown(game));
    await until(game, () => !shown(game));
    game.input.holdKey("F7");
    await game.frames(1);
    game.input.releaseKey("F7");
    assert.ok(await until(game, () => said(game).includes("the lantern again: finished")), said(game).join(" | "));
    const [chime] = game.audio.plays;
    // (the fake game's Link faces +z)
    assert.deepEqual([chime.at?.x, chime.at?.z], [10, 4], "four metres in front of him");
  },
} satisfies Tests;
