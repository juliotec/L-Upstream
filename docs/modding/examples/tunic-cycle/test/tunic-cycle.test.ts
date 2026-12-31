import type { Tests } from "longshot/testing";

/** The programs of the library's Kokiri tunic (system/tunic-colours' PIECES). */
const TUNIC = [
  "afa7580f0337ef76", "d8f431bdd24e3ad1", "9de2ac4b06d9df49", "ee32fad0d42b389a", "bfe9ea44070bf69c", "20938063602b8ab2",   // young: dry, wet, under the surface
  "9acf3344aba5ab44", "d1638b4ffa46d928", "5da55ad4976889bd",   // young, the vest: the same
  "7cfc5944a7f3d422", "57bc2c53da5bb0f1", "abe968b1e89c8b8b", "0795f9fb56f8bf50", "1b166a62425ebee6", "81933083cd115614", "c5b317dad469914f",   // adult
  "05d2df85e6a68ff8", "51e2f29237d97abb", "5a08c5ce2c988a38",   // the hood trim, which follows the tunic
];

export default {
  "the key starts the cycle, each colour on every tunic program, and stops it": async (game, assert) => {
    game.systemMod("tunic-colours");   // (the library, as the build ships it)
    await game.start();
    game.enterMap("test-field");   // (in play: `after` counts play time)
    await game.frames(2);
    assert.equal(game.gfx.baseColours.length, 0, "nothing until the key");
    game.input.tapKey("F9");
    await game.frames(2);
    const hooks = game.gfx.baseColours;
    assert.deepEqual(hooks.map((h) => h.program).sort(), [...TUNIC].sort(), "a hook on each tunic program");
    assert.deepEqual(hooks[0]!.tint.slice(0, 3).map((v) => Math.round(v * 1000) / 1000), [0.716, 0.008, 0.034],
      "#dc1634 in linear light");
    await game.frames(130);   // (2 s of play at 60 a second, and a little)
    assert.ok(game.gfx.baseColours[0]!.tint[2]! > 0.9, "two seconds on: the second colour, blue");
    assert.equal(game.gfx.baseColours.length, TUNIC.length, "the same hooks, a new tint");
    game.input.tapKey("F9");
    await game.frames(2);
    assert.deepEqual(game.gfx.baseColours.filter((h) => h.tint[0] !== -1), [], "the key again: the game's green (the library keeps its hooks, cleared)");
  },
} satisfies Tests;
