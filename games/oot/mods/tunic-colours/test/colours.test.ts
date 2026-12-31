import type { Tests } from "longshot/testing";

// (a hook whose part is back to the game's colour stays, its tint cleared to -1: the library keeps its hooks, so a shape is never made twice)
const live = <T extends { tint: ArrayLike<number> }>(hooks: readonly T[]): T[] => hooks.filter((h) => h.tint[0] !== -1);

/** The index counts of each shared draw's levels of detail, by one of them */
const LEVELS: Record<string, number[]> = {
  4638: [9282, 4638, 2316], 2160: [2646, 2160, 1872, 1704, 1554, 1338, 936, 549, 54], 4602: [9204, 4602, 2298], 3726: [7458, 3726, 1860],
  3390: [6786, 3390, 1692], 4764: [9528, 4764, 2382], 5238: [10482, 5238, 2616], 4620: [9246, 4620, 2310], 5286: [5286, 1896, 1221],
  3540: [3540, 2142, 930], 8784: [8784, 2499], 28953: [28953, 14472, 7233], 7866: [7866, 3930, 1962], 8415: [8415, 4203, 2103],
};
/** "program:draw" and what follows it, for each level of the draw */
const levels = (list: string[]) => list.flatMap((h) => {
  const [, program, draw, rest] = /^(\w+):(\d+)(.*)$/.exec(h)!;
  return (LEVELS[draw!] ?? [draw]).map((n) => `${program}:${n}${rest}`);
});

export default {
  "young and adult colours follow the material into water and Original clears both variants": async (game, assert) => {
    const pieces = ["kokiri_tunic", "goron_tunic", "zora_tunic", "leather", "hair"];
    pieces.forEach((piece, i) => game.setSetting(piece + "_colour", i + 1));
    await game.frames(2);
    const tint = (key: string) => live(game.gfx.baseColours).find((h) => h.program === key)?.tint;
    for (const [dry, wet] of [
      ["afa7580f0337ef76", "9de2ac4b06d9df49"], ["d8f431bdd24e3ad1", "ee32fad0d42b389a"],
      ["9acf3344aba5ab44", "d1638b4ffa46d928"], ["9acf3344aba5ab44", "5da55ad4976889bd"],   // (the vest)
      ["23677364611b9855", "c2327ff49d17586a"],
      ["7cfc5944a7f3d422", "abe968b1e89c8b8b"], ["57bc2c53da5bb0f1", "0795f9fb56f8bf50"],
      ["05d2df85e6a68ff8", "51e2f29237d97abb"], ["4fd48a5fa703090d", "c71216a1110be7e6"],
      ["93dd9516b32ede4c", "79ea44250e7c63bc"], ["714474b2813f5664", "990ee0dc36adcab5"],
      ["4b2dfaae8a08b2bf", "e33c0e6f5f875390"], ["c4ed0952c0deaac0", "5e42c279d42f11f3"],
      ["895803344c2ec122", "62c56a2c0e8072f6"], ["9b7252bbe3d926a4", "924f6c51887888ec"],
      ["edebf3150322ed4c", "83255a6ee1757141"], ["22412f4b555c8582", "d4474e51baeb2570"],
    ] as const) {
      assert.ok(tint(dry), dry);
      assert.deepEqual(tint(wet), tint(dry), wet);
    }
    for (const piece of pieces) game.setSetting(piece + "_colour", 0);
    await game.frames(2);
    assert.equal(live(game.gfx.baseColours).length, 0);
  },
  "each piece updates on its own, Original clears its hooks, and a colour change keeps the hooks": async (game, assert) => {
    await game.frames(2);
    assert.equal(live(game.gfx.baseColours).length, 0);
    game.setSetting("kokiri_tunic_colour", 1);
    game.setSetting("hair_colour", 2);
    await game.frames(2);
    assert.equal(live(game.gfx.baseColours).length, 22, "nineteen tunic and three hair programs");
    game.setSetting("kokiri_tunic_colour", 0);
    game.setSetting("leather_colour", 6);
    game.setSetting("leather_colour_hex", "#ff0000");
    await game.frames(2);
    const hooks = live(game.gfx.baseColours);
    assert.equal(hooks.length, 18, "fifteen leather and three hair programs");
    const belt = hooks.find((h) => h.program === "23677364611b9855")!;
    assert.deepEqual(belt.tint.slice(0, 3), [1, 0, 0], "#ff0000, in linear light");
    assert.ok(Math.abs(belt.tint[4]! - Math.cos((25 * Math.PI) / 180)) < 1e-5, "the leather's hue");
    game.setSetting("leather_colour_hex", "#0000ff");
    await game.frames(2);
    const blue = live(game.gfx.baseColours).find((h) => h.program === belt.program)!;
    assert.deepEqual(blue.tint.slice(0, 3), [0, 0, 1]);
    game.setSetting("leather_colour_hex", "#00f");
    await game.frames(2);
    assert.deepEqual(live(game.gfx.baseColours).find((h) => h.program === belt.program)!.tint.slice(0, 3), [0, 0, 1],
      "a half-typed colour: as it was");
    const hair = live(game.gfx.baseColours).find((h) => h.program === "22412f4b555c8582")!;
    assert.ok(hair.tint[6]! < -1, "the hair: every hue");
  },
  "a colour typed picks Custom, whatever was picked": async (game, assert) => {
    game.setSetting("hair_colour", 1);
    await game.frames(2);
    game.setSetting("hair_colour_hex", "#00ff00");
    await game.frames(3);
    assert.equal(game.setting("hair_colour"), 6, "Custom");
    const hair = live(game.gfx.baseColours).find((h) => h.program === "22412f4b555c8582")!;
    assert.deepEqual(hair.tint.slice(0, 3), [0, 1, 0], "the colour typed");
    game.setSetting("hair_colour", 0);
    await game.frames(2);
    game.setSetting("hair_colour_hex", "#0000f");
    await game.frames(3);
    assert.equal(game.setting("hair_colour"), 0, "a half-typed colour picks nothing");
  },
  "another mod sets a part's colour, the player's pick wins, and the game's colour comes back": async (game, assert) => {
    game.addMod("test/callers/a");
    game.addMod("test/callers/b");
    const driver = game.fakeMod("test/driver", {});
    const ask = (to: string, part: string, colour: string | null) => driver.emit("do", { to, part, colour });
    const answers = (id: string) => game.mod(id).logs.map((l) => l.text).filter((t) => /^(answer|error) /.test(t));
    const hair = () => live(game.gfx.baseColours).filter((h) => h.program === "22412f4b555c8582");
    await game.frames(2);

    ask("test/caller-a", "hair", "#ff0000");
    await game.frames(3);
    assert.deepEqual(hair()[0]!.tint.slice(0, 3), [1, 0, 0], "a mod's colour");
    assert.equal(answers("test/caller-a")[0], 'answer {"shown":true}');

    ask("test/caller-b", "hair", "#0000ff");
    await game.frames(3);
    assert.deepEqual(hair()[0]!.tint.slice(0, 3), [0, 0, 1], "the latest call shows");
    assert.equal(hair().length, 1, "one hook, whoever set it");

    game.setSetting("hair_colour", 3);
    await game.frames(3);
    assert.notDeepEqual(hair()[0]!.tint.slice(0, 3), [0, 0, 1], "the player's pick wins");
    ask("test/caller-a", "hair", "#00ff00");
    await game.frames(3);
    assert.equal(answers("test/caller-a")[1], 'answer {"shown":false}', "told it is not shown");

    game.setSetting("hair_colour", 0);
    await game.frames(3);
    assert.deepEqual(hair()[0]!.tint.slice(0, 3), [0, 1, 0], "Original: the latest mod's colour again");

    ask("test/caller-a", "hair", null);
    ask("test/caller-b", "hair", null);
    await game.frames(3);
    assert.equal(hair().length, 0, "no colour left: the game's own");

    ask("test/caller-a", "boots", "#ff0000");
    ask("test/caller-a", "hair", "red");
    await game.frames(3);
    assert.deepEqual(answers("test/caller-a").slice(-2), ["error ArgumentError", "error ArgumentError"]);
  },
  "the hood trim takes the tunic's colour until a mod gives it one, and a part with no menu row is a mod's": async (game, assert) => {
    game.addMod("test/callers/a");
    const driver = game.fakeMod("test/driver", {});
    const ask = (part: string, colour: string | null) => driver.emit("do", { to: "test/caller-a", part, colour });
    const trim = () => live(game.gfx.baseColours).find((h) => h.program === "05d2df85e6a68ff8")?.tint.slice(0, 3);
    await game.frames(2);
    assert.equal(trim(), undefined, "no colour: the game's");
    game.setSetting("kokiri_tunic_colour", 6);
    game.setSetting("kokiri_tunic_colour_hex", "#ff0000");
    await game.frames(3);
    assert.deepEqual(trim(), [1, 0, 0], "the tunic's colour");
    ask("hat_trim", "#0000ff");
    await game.frames(3);
    assert.deepEqual(trim(), [0, 0, 1], "its own colour");
    ask("hat_trim", null);
    await game.frames(3);
    assert.deepEqual(trim(), [1, 0, 0], "the tunic's again");
    game.setSetting("kokiri_tunic_colour_hex", "#f");   // (half-typed: the tunic keeps its last colour)
    ask("hat_trim", "#0000ff");
    await game.frames(3);
    ask("hat_trim", null);
    await game.frames(3);
    assert.deepEqual(trim(), [1, 0, 0], "the tunic's last whole colour, though the trim's own went while it was half-typed");
    game.setSetting("kokiri_tunic_colour_hex", "#ff0000");
    await game.frames(3);
    game.setSetting("kokiri_tunic_colour", 0);
    await game.frames(3);
    assert.equal(trim(), undefined, "Original: the game's");
    ask("hylian_shield", "#00ff00");
    await game.frames(3);
    assert.deepEqual(live(game.gfx.baseColours).find((h) => h.program === "47e9a235a5464f19")?.tint.slice(0, 3), [0, 1, 0]);
  },
  "two parts of one program are two layers: each its own colour, one cleared while the other stays": async (game, assert) => {
    game.addMod("test/callers/a");
    const driver = game.fakeMod("test/driver", {});
    const ask = (part: string, colour: string | null) => driver.emit("do", { to: "test/caller-a", part, colour });
    const field = () => game.gfx.baseColours.filter((h) => h.program === "47e9a235a5464f19").map((h) => h.tint.slice(0, 3));
    await game.frames(2);
    ask("hylian_shield", "#ff0000");
    ask("hylian_crest", "#0000ff");
    await game.frames(3);
    assert.deepEqual(field(), [[1, 0, 0], [0, 0, 1]], "the field, then the crest");
    ask("hylian_shield", null);
    await game.frames(3);
    assert.deepEqual(field(), [[-1, -1, -1], [0, 0, 1]], "the field cleared, its layer kept: the crest stays");
    ask("hylian_shield", "#00ff00");
    await game.frames(3);
    assert.deepEqual(field(), [[0, 1, 0], [0, 0, 1]], "the field again, on its own hook");
    ask("hylian_shield", null);
    ask("hylian_crest", null);
    await game.frames(3);
    assert.deepEqual(field(), [[-1, -1, -1], [-1, -1, -1]], "none on: every hook of the program cleared, none released");
  },
  "hooks are listed in the order they were made, whatever order the pieces are cleared and turned on in": async (game, assert) => {
    await game.frames(2);
    game.setSetting("hair_colour", 2);
    game.setSetting("kokiri_tunic_colour", 1);
    await game.frames(2);
    game.setSetting("hair_colour", 0);
    await game.frames(2);
    game.setSetting("leather_colour", 3);
    await game.frames(2);
    const programs = live(game.gfx.baseColours).map((h) => h.program);
    assert.equal(programs.length, 34, "nineteen tunic (with the hood trim's) and fifteen leather programs");
    assert.equal(programs[0], "afa7580f0337ef76", "the tunic, made first, is first though the leather was made after its hair and tunic were cleared");
    assert.equal(programs[19], "23677364611b9855", "the leather, made last, follows");
  },
  "one hilt colour reaches the wrap and the metal, and clearing it releases both": async (game, assert) => {
    game.addMod("test/callers/a");
    const driver = game.fakeMod("test/driver", {});
    const hilt = (colour: string | null) => driver.emit("do", { to: "test/caller-a", part: "master_sword", colour });
    await game.frames(2);
    for (const [colour, rgb] of [["#ff0000", [1, 0, 0]], ["#00ff00", [0, 1, 0]]] as const) {
      hilt(colour);
      await game.frames(3);
      assert.deepEqual(live(game.gfx.baseColours).map((h) => [h.program, h.draw, h.tint.slice(0, 3)]), [
        ...["cc6dea46ab9f8aa3", "e87fd70e2e947b3c", "f930bbda98ea43f4"].flatMap((p) => LEVELS[5286]!.map((n) => [p, n, rgb])),
        ...["81c9d8625f9fe88f", "707644475a9da0f2"].flatMap((p) => LEVELS[3540]!.map((n) => [p, n, rgb])),
      ], "the wrap and the guard, dry and in water, use the current colour");
    }
    hilt(null);
    await game.frames(3);
    assert.equal(live(game.gfx.baseColours).length, 0, "Original removes both hooks");
  },
  "the boots, the Lens and the masks each hook their own programs and draws": async (game, assert) => {
    game.addMod("test/callers/a");
    const driver = game.fakeMod("test/driver", {});
    const ask = (part: string, colour: string | null) => driver.emit("do", { to: "test/caller-a", part, colour });
    await game.frames(2);
    const seen = () => live(game.gfx.baseColours).map((h) => `${h.program}:${h.draw ?? 0}`).sort();
    const cases: [string, string[]][] = [
      ["iron_boots", ["6559312396cab535:0", "69c235750430a1be:0", "c6c4d7ac7e856f75:0", "f90a0ff1470dad91:0"]],
      ["hover_boots", ["1e608fe9f6298925:0", "b31575ef14156c75:0", "dc7832450d511444:0"]],
      ["lens_of_truth", ["8d2f3cd8ccf397dd:0", "b2e893ff6135eba6:0", "e35e45e1fc7b9974:0"]],
      ["keaton_mask", ["74f6c103ed3f6253:4638", "d4923546e0b7de9b:4638", "f9cf808ac75a7876:4638"]],
      ["bunny_hood", ["03556ab9c6b008bc:0", "0b4800f199930523:0", "74f6c103ed3f6253:2160", "d4923546e0b7de9b:2160", "f9cf808ac75a7876:2160"]],
      ["skull_mask", ["cc6dea46ab9f8aa3:4602", "e87fd70e2e947b3c:4602", "f930bbda98ea43f4:4602"]], ["goron_mask", ["cc6dea46ab9f8aa3:3390", "e87fd70e2e947b3c:3390", "f930bbda98ea43f4:3390"]],
      ["spooky_mask", ["cc6dea46ab9f8aa3:3726", "e87fd70e2e947b3c:3726", "f930bbda98ea43f4:3726"]], ["zora_mask", ["cc6dea46ab9f8aa3:4764", "e87fd70e2e947b3c:4764", "f930bbda98ea43f4:4764"]],
      ["gerudo_mask", ["cc6dea46ab9f8aa3:5238", "e87fd70e2e947b3c:5238", "f930bbda98ea43f4:5238"]], ["mask_of_truth", ["cc6dea46ab9f8aa3:4620", "e87fd70e2e947b3c:4620", "f930bbda98ea43f4:4620"]],
    ];
    for (const [part, want] of cases) {
      ask(part, "#ff0000");
      await game.frames(3);
      assert.deepEqual(seen(), levels(want).sort(), part);
      ask(part, null);
      await game.frames(3);
      assert.equal(live(game.gfx.baseColours).length, 0, part + " cleared");
    }
  },
  "the hammer and the bow's grip are draws of the scabbard's program: each hook names its draw": async (game, assert) => {
    game.addMod("test/callers/a");
    const driver = game.fakeMod("test/driver", {});
    const ask = (part: string, colour: string | null) => driver.emit("do", { to: "test/caller-a", part, colour });
    const shared = () => live(game.gfx.baseColours).filter((h) => h.program === "cc6dea46ab9f8aa3").map((h) => [h.draw, h.tint.slice(0, 3)]);
    await game.frames(2);
    const of = (draw: number, rgb: number[]) => LEVELS[draw]!.map((n) => [n, rgb]);
    ask("master_sheath", "#ff0000");
    ask("hammer", "#0000ff");
    ask("bow_grip", "#00ff00");
    ask("master_sword", "#ffff00");
    await game.frames(3);
    assert.deepEqual(shared(), [...of(7866, [1, 0, 0]), ...of(28953, [0, 0, 1]), ...of(8784, [0, 1, 0]), ...of(5286, [1, 1, 0])],
      "the scabbard, the hammer, the bow's grip and the Master Sword's wrap, each on its own draws");
    ask("master_sword", null);
    await game.frames(3);
    assert.equal(live(game.gfx.baseColours).some((h) => h.program === "81c9d8625f9fe88f"), false,
      "the scabbard's blue band cannot recolour the guard when the hilt is Original");
    assert.deepEqual(shared()[0], [7866, [1, 0, 0]], "the scabbard keeps its own colour");
    ask("hammer", null);
    await game.frames(3);
    assert.deepEqual(game.gfx.baseColours.filter((h) => h.program === "cc6dea46ab9f8aa3").map((h) => [h.draw, h.tint.slice(0, 3)]),
      [...of(7866, [1, 0, 0]), ...of(28953, [-1, -1, -1]), ...of(8784, [0, 1, 0]), ...of(5286, [-1, -1, -1])],
      "the hammer and the wrap cleared, their hooks kept");
  },
  "a scabbard or Kokiri Sword coloured alone hooks its own draws, dry, in water and under the surface": async (game, assert) => {
    game.addMod("test/callers/a");
    const driver = game.fakeMod("test/driver", {});
    const ask = (part: string, colour: string | null) => driver.emit("do", { to: "test/caller-a", part, colour });
    await game.frames(2);
    for (const [part, draw] of [["master_sheath", 7866], ["kokiri_sword", 8415]] as const) {
      ask(part, "#ff0000");
      await game.frames(3);
      assert.deepEqual(live(game.gfx.baseColours).map((h) => [h.program, h.draw]),
        ["cc6dea46ab9f8aa3", "e87fd70e2e947b3c", "f930bbda98ea43f4"].flatMap((p) => LEVELS[draw]!.map((n) => [p, n])), part);
      ask(part, null);
      await game.frames(3);
    }
  },
  "the Deku Shield is coloured on land and in water": async (game, assert) => {
    game.addMod("test/callers/a");
    const driver = game.fakeMod("test/driver", {});
    await game.frames(2);
    driver.emit("do", { to: "test/caller-a", part: "deku_shield", colour: "#ff0000" });
    await game.frames(3);
    assert.deepEqual(live(game.gfx.baseColours).map((h) => h.program), ["bb065c63d1414662", "fd3b951dd9b825cb"], "dry then wet");
  },
  "the Hookshot is coloured on land and in water": async (game, assert) => {
    game.addMod("test/callers/a");
    const driver = game.fakeMod("test/driver", {});
    await game.frames(2);
    driver.emit("do", { to: "test/caller-a", part: "hookshot", colour: "#ff0000" });
    await game.frames(3);
    assert.deepEqual(live(game.gfx.baseColours).map((h) => h.program),
      ["32a3e20eafeda9c6", "586b962cf5ebd165", "6d2b794be5897b58", "88c45f91c97d1e21"], "body and chain, dry then wet");
  },
  "every part coloured at once stays within a mod's 256 hooks, a program's four layers a draw and its eight shapes": async (game, assert) => {
    game.addMod("test/callers/a");
    const driver = game.fakeMod("test/driver", {});
    await game.frames(2);
    for (const part of ["master_sheath", "kokiri_tunic", "goron_tunic", "zora_tunic", "hat_trim", "leather", "hair", "master_sword", "kokiri_sword",
      "deku_shield", "hylian_shield", "hylian_crest", "mirror_shield", "bow", "bow_grip", "arrow", "hookshot", "hammer", "iron_boots", "hover_boots",
      "lens_of_truth", "keaton_mask", "skull_mask", "spooky_mask", "bunny_hood", "goron_mask", "zora_mask", "gerudo_mask", "mask_of_truth"])
      driver.emit("do", { to: "test/caller-a", part, colour: "#ff0000" });
    await game.frames(3);
    const hooks = game.gfx.baseColours;
    assert.equal(live(hooks).length, hooks.length, "every hook has its colour: none was refused, none left cleared");
    assert.ok(hooks.length <= 256, `${hooks.length} hooks`);
    const layers = new Map<string, string[]>();
    for (const h of hooks) {
      const key = `${h.program}:${h.draw ?? 0}`;
      layers.set(key, [...(layers.get(key) ?? []), Array.from(h.tint).slice(3).join()]);
    }
    for (const [key, list] of layers) assert.ok(list.length <= 4, key);
    for (const program of new Set(hooks.map((h) => h.program))) {
      const shapes = new Set([...layers].filter(([key]) => key.startsWith(program)).map(([, list]) => list.join(";")));
      assert.ok(shapes.size <= 8, `${program}: ${shapes.size} shapes`);
    }
  },
} satisfies Tests;
