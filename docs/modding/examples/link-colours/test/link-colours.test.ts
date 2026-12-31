import type { Tests } from "longshot/testing";

/** The library's programs of a part (system/tunic-colours' PIECES) */
const GORON = ["4fd48a5fa703090d", "93dd9516b32ede4c"];
const tint = (game: Parameters<Tests[string]>[0], program: string) =>
  game.gfx.baseColours.find((h) => h.program === program)?.tint.slice(0, 3);

/** The hooks that colour something: the library keeps a hook whose part is back to the game's colour, its tint cleared to -1 */
const live = (game: Parameters<Tests[string]>[0]) => game.gfx.baseColours.filter((h) => h.tint[0] !== -1);

/** The boots, the Lens and the masks, each by its settings' name: the programs and draws it hooks (system/tunic-colours' PIECES) */
const GEAR: [string, string[]][] = [
  ["iron_boots", ["6559312396cab535:0", "69c235750430a1be:0", "c6c4d7ac7e856f75:0", "f90a0ff1470dad91:0"]],
  ["hover_boots", ["1e608fe9f6298925:0", "b31575ef14156c75:0", "dc7832450d511444:0"]],
  ["lens_of_truth", ["8d2f3cd8ccf397dd:0", "b2e893ff6135eba6:0", "e35e45e1fc7b9974:0"]],
  ["keaton_mask", ["d4923546e0b7de9b:4638", "f9cf808ac75a7876:4638", "74f6c103ed3f6253:4638"]],
  ["bunny_hood", ["03556ab9c6b008bc:0", "0b4800f199930523:0", "d4923546e0b7de9b:2160", "f9cf808ac75a7876:2160", "74f6c103ed3f6253:2160"]],
  ["skull_mask", ["cc6dea46ab9f8aa3:4602", "e87fd70e2e947b3c:4602", "f930bbda98ea43f4:4602"]],
  ["goron_mask", ["cc6dea46ab9f8aa3:3390", "e87fd70e2e947b3c:3390", "f930bbda98ea43f4:3390"]],
  ["spooky_mask", ["cc6dea46ab9f8aa3:3726", "e87fd70e2e947b3c:3726", "f930bbda98ea43f4:3726"]],
  ["zora_mask", ["cc6dea46ab9f8aa3:4764", "e87fd70e2e947b3c:4764", "f930bbda98ea43f4:4764"]],
  ["gerudo_mask", ["cc6dea46ab9f8aa3:5238", "e87fd70e2e947b3c:5238", "f930bbda98ea43f4:5238"]],
  ["mask_of_truth", ["cc6dea46ab9f8aa3:4620", "e87fd70e2e947b3c:4620", "f930bbda98ea43f4:4620"]],
];
/** The index counts of each shared draw's levels of detail, by one of them */
const LEVELS: Record<string, number[]> = {
  4638: [9282, 4638, 2316], 2160: [2646, 2160, 1872, 1704, 1554, 1338, 936, 549, 54], 4602: [9204, 4602, 2298], 3726: [7458, 3726, 1860],
  3390: [6786, 3390, 1692], 4764: [9528, 4764, 2382], 5238: [10482, 5238, 2616], 4620: [9246, 4620, 2310],
};
/** "program:draw" and what follows it, for each level of the draw */
const levels = (list: string[]) => list.flatMap((h) => {
  const [, program, draw, rest] = /^(\w+):(\d+)(.*)$/.exec(h)!;
  return (LEVELS[draw!] ?? [draw]).map((n) => `${program}:${n}${rest}`);
});
/** Hooks as "program:draw" (a hook of every draw is draw 0), each with its colour */
const listed = (hooks: Parameters<Tests[string]>[0]["gfx"]["baseColours"]) =>
  hooks.map((h) => `${h.program}:${h.draw ?? 0}=${h.tint.slice(0, 3).join(",")}`).sort();

export default {
  "Randomize colours fills every field and keeps each switch": async (game, assert) => {
    game.systemMod("tunic-colours");
    game.ui.host("local/link-colours");
    game.setSetting("goron_tunic_on", true);
    await game.frames(3);
    const parts = ["kokiri_tunic", "goron_tunic", "zora_tunic", "hat_trim", "leather", "hair", "master_sword",
      "master_sheath", "kokiri_sword", "deku_shield", "hylian_shield", "hylian_crest", "mirror_shield",
      "bow", "bow_grip", "arrow", "hookshot", "hammer",
      "iron_boots", "hover_boots", "lens_of_truth", "keaton_mask", "skull_mask", "spooky_mask", "bunny_hood", "goron_mask", "zora_mask", "gerudo_mask", "mask_of_truth"];
    const colours = () => parts.map((part) => String(game.setting(part)));
    const changed = new Set<string>();
    for (let i = 0; i < 2; i++) {
      const before = colours();
      game.ui.click(game.ui.find({ focusKey: "randomize" }).id);
      await game.frames(3);
      const after = colours();
      assert.ok(after.every((hex) => /^#[0-9a-f]{6}$/.test(hex)));
      after.forEach((hex, j) => {
        if (hex !== before[j]) changed.add(parts[j]!);
      });
      assert.ok(new Set(after).size > 1);
      for (const part of parts) assert.equal(game.setting(part + "_on"), part === "goron_tunic");
      const hex = String(game.setting("goron_tunic"));
      const rgb = tint(game, GORON[0]!);
      for (let channel = 0; channel < 3; channel++) {
        const start = 1 + channel * 2;
        const s = parseInt(hex.slice(start, start + 2), 16) / 255;
        const linear = s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
        assert.ok(rgb && Math.abs(rgb[channel]! - linear) < 1e-6, "the enabled tunic uses the new colour");
      }
    }
    assert.equal(changed.size, parts.length, "each field changed across the two clicks");
  },
  "a part switched on takes its colour, a colour changed shows, and off gives the game's back": async (game, assert) => {
    game.systemMod("tunic-colours");   // (the library, as the build ships it)
    await game.frames(3);
    assert.equal(game.gfx.baseColours.length, 0, "every part off: the game's colours");
    game.setSetting("goron_tunic", "#ff0000");
    game.setSetting("goron_tunic_on", true);
    await game.frames(3);
    assert.deepEqual(GORON.map((p) => tint(game, p)), [[1, 0, 0], [1, 0, 0]], "the Goron tunic, red");
    game.setSetting("goron_tunic", "#0000ff");
    await game.frames(3);
    assert.deepEqual(tint(game, GORON[0]!), [0, 0, 1], "the new colour");
    game.setSetting("goron_tunic_on", false);
    await game.frames(3);
    assert.equal(live(game).length, 0, "off: the game's colour");
  },
  "Cycle colours changes every part while on, keeps the settings, and gives the player's colours back when off": async (game, assert) => {
    game.systemMod("tunic-colours");
    game.setSetting("goron_tunic", "#ff0000");
    game.setSetting("goron_tunic_on", true);
    await game.frames(3);
    game.setSetting("cycle", true);
    await game.frames(3);
    assert.ok(game.gfx.baseColours.some((h) => h.program === "47e9a235a5464f19"), "a part switched off is coloured too");
    const seen = new Set<string>();
    for (let i = 0; i < 4; i++) {
      await game.frames(31);   // (a little over half a second)
      seen.add(JSON.stringify(tint(game, GORON[0]!)));
    }
    assert.ok(seen.size > 1, "the colour changes while on");
    for (let i = 0; i < 30; i++) {
      const before = tint(game, GORON[0]!)!;
      await game.frames(1);
      const after = tint(game, GORON[0]!)!;
      assert.ok(before.every((v, k) => Math.abs(v - after[k]!) < 0.05), "a fade: one frame moves the colour a little");
    }
    assert.equal(game.setting("goron_tunic"), "#ff0000", "the settings are not written");
    game.setSetting("cycle", false);
    await game.frames(3);
    assert.deepEqual(GORON.map((p) => tint(game, p)), [[1, 0, 0], [1, 0, 0]], "off: the player's colour again");
    assert.ok(!game.gfx.baseColours.some((h) => h.program === "47e9a235a5464f19" && h.tint[0]! >= 0), "a part switched off: the game's");
    const now = JSON.stringify(tint(game, GORON[0]!));
    await game.frames(62);
    assert.equal(JSON.stringify(tint(game, GORON[0]!)), now, "and it stays");
  },
  "each boot, the Lens and each mask takes its colour from its switch and gives the game's back": async (game, assert) => {
    game.systemMod("tunic-colours");
    await game.frames(3);
    for (const [part, programs] of GEAR) {
      assert.equal(game.setting(part + "_on"), false, part + " starts off");
      assert.ok(/^#[0-9a-f]{6}$/i.test(String(game.setting(part))), part + " has a colour");
      game.setSetting(part, "#ff0000");
      await game.frames(3);
      assert.equal(live(game).length, 0, part + ": a colour picked with the switch off does nothing");
      game.setSetting(part + "_on", true);
      await game.frames(3);
      assert.deepEqual(listed(live(game)), levels(programs).map((p) => p + "=1,0,0").sort(), part + ": red");
      game.setSetting(part, "#0000ff");
      await game.frames(3);
      assert.deepEqual(listed(live(game)), levels(programs).map((p) => p + "=0,0,1").sort(), part + ": the new colour");
      game.setSetting(part + "_on", false);
      await game.frames(3);
      assert.equal(live(game).length, 0, part + ": off, the game's colour");
    }
  },
  "masks that share a program keep their own colours, and clearing one leaves the others": async (game, assert) => {
    game.systemMod("tunic-colours");
    const colours: [string, string][] = [["skull_mask", "#ff0000"], ["goron_mask", "#00ff00"], ["zora_mask", "#0000ff"],
      ["keaton_mask", "#ffff00"], ["bunny_hood", "#ff00ff"], ["iron_boots", "#00ffff"]];
    for (const [part, colour] of colours) {
      game.setSetting(part, colour);
      game.setSetting(part + "_on", true);
    }
    await game.frames(4);
    // (each dry program and its others alike, in water then under the surface: the scabbard's, Keaton's, the Iron Boots' in water)
    const everyWater = (list: string[]) =>
      levels(list).flatMap((h) => {
        const others: Record<string, string[]> = {
          cc6dea46ab9f8aa3: ["e87fd70e2e947b3c", "f930bbda98ea43f4"], d4923546e0b7de9b: ["f9cf808ac75a7876", "74f6c103ed3f6253"],
          "6559312396cab535": ["c6c4d7ac7e856f75"], f90a0ff1470dad91: ["69c235750430a1be"],
        };
        return [h, ...(others[h.slice(0, 16)] ?? []).map((w) => w + h.slice(16))];
      }).sort();
    assert.deepEqual(listed(game.gfx.baseColours), everyWater([
      "03556ab9c6b008bc:0=1,0,1", "0b4800f199930523:0=1,0,1", "6559312396cab535:0=0,1,1", "cc6dea46ab9f8aa3:3390=0,1,0",
      "cc6dea46ab9f8aa3:4602=1,0,0", "cc6dea46ab9f8aa3:4764=0,0,1", "d4923546e0b7de9b:2160=1,0,1",
      "d4923546e0b7de9b:4638=1,1,0", "f90a0ff1470dad91:0=0,1,1",
    ]), "each draw of the scabbard's and of Keaton's program has its own colour, in water too");
    game.setSetting("goron_mask_on", false);
    game.setSetting("bunny_hood_on", false);
    await game.frames(4);
    const after = listed(game.gfx.baseColours);
    // (a cleared part keeps its hooks, cleared: -1, whether or not another part still colours the program)
    assert.deepEqual(after, everyWater([
      "03556ab9c6b008bc:0=-1,-1,-1", "0b4800f199930523:0=-1,-1,-1",
      "6559312396cab535:0=0,1,1", "cc6dea46ab9f8aa3:3390=-1,-1,-1", "cc6dea46ab9f8aa3:4602=1,0,0", "cc6dea46ab9f8aa3:4764=0,0,1",
      "d4923546e0b7de9b:2160=-1,-1,-1", "d4923546e0b7de9b:4638=1,1,0", "f90a0ff1470dad91:0=0,1,1",
    ]), "Goron and the whole Bunny Hood cleared, the others as they were");
  },
  "Cycle colours reaches the boots, the Lens and the masks, and gives the game's colours back when off": async (game, assert) => {
    game.systemMod("tunic-colours");
    await game.frames(3);
    game.setSetting("cycle", true);
    await game.frames(3);
    const programs = new Set(game.gfx.baseColours.map((h) => `${h.program}:${h.draw ?? 0}`));
    for (const [part, want] of GEAR) for (const program of levels(want)) assert.ok(programs.has(program), `${part}: ${program} is coloured`);
    game.setSetting("cycle", false);
    await game.frames(3);
    assert.equal(live(game).length, 0, "off, with every switch off: the game's colours");
  },
} satisfies Tests;
