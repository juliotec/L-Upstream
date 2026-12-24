// The game's cutscenes a scene ends early (`ends`): what its content module declares, as Longshot's own reader of patches
// takes it, and the content flag that stands in the flow for a flag of the mod's own.

import { registry } from "longshot/mods";
import type { FakeGame, Tests } from "longshot/testing";

import type { Op } from "../src/main.ts";
import { content } from "./content.ts";

export default {
  "declared from the content module: one patch for the flow, a check before each event, an own flag's stand-in": async (
    game: FakeGame,
    assert,
  ) => {
    await game.start();
    const made = game.content;
    assert.equal(made?.error, null);
    // (the patch as the game's merge reads it, too)
    assert.deepEqual(made?.problems, []);
    const stand = content.endFlag({ id: "gate-shut" }, 0);
    const patches = Object.values(made?.outputs ?? {}).filter(
      (o) => typeof o === "object" && o.target === "Event/EventFlow/Gate.bfevfl.zs",
    );
    assert.equal(patches.length, 1, JSON.stringify(made?.outputs));
    const text = JSON.stringify(patches[0]);
    for (const has of [stand, "Event3", "Event7", "Event.GateSeen"]) assert.ok(text.includes(has), `${has}: ${text}`);
    assert.deepEqual(
      made?.results.filter((r) => r.kind === "flag").map((r) => `${r.kind} ${r.id}`),
      [`flag ${stand}`],
      "the own flag's stand-in, the game's flag as it is",
    );
  },

  "an own flag's stand-in is set in the call that sets it": async (game: FakeGame, assert) => {
    await game.start();
    game.loadSlot(0);
    game.enterMap("TestField");
    game.setPlayer({ position: { x: 0, y: 0, z: 0 } });
    const stand = game.content?.results.find((r) => r.id === content.endFlag({ id: "gate-shut" }, 0))?.name ?? "";
    game.setFlag(stand, 0);
    registry<Op>("test/scenes:ops").add({ add: "data/ends/scene.json" });
    for (let n = 0; n < 200 && game.flag(stand) !== 1; n++) await game.frames(1);
    assert.equal(game.flag(stand), 1, `${stand}: ${game.logs.map((l) => l.text).join(" | ")}`);
  },

  "a stand-in the game refuses, a load running, is written once the game is in play": async (
    game: FakeGame,
    assert,
  ) => {
    await game.start();
    game.loadSlot(0);
    game.enterMap("TestField");
    game.setPlayer({ position: { x: 0, y: 0, z: 0 } });
    const all = () => game.logs.map((l) => l.text).join(" | ");
    const stand = game.content?.results.find((r) => r.id === content.endFlag({ id: "gate-shut" }, 0))?.name ?? "";
    game.setFlag(stand, 0);
    // (a death's scene cut short by the load sets its flags in it)
    const view = { for: 5, eye: [0, 2, -4], look: [0, 1, 0] };
    const shots = [view, { ...view, sets: ":GateDone" }];
    registry<Op>("test/scenes:ops").add({
      add: {
        scene: {
          format: "scene/1",
          id: "gate-shut",
          map: "TestField",
          starts: { death: "Enemy_Octorok" },
          shots,
          ends: [{ flow: "Gate", before: "Event3", while: ":GateDone" }],
        },
      },
    });
    await game.frames(75);
    game.setActor("octo", {
      type: "Enemy_Octorok",
      life: 8,
      maxLife: 8,
      visible: true,
      position: { x: 0, y: 0, z: 9 },
    });
    await game.frames(2);
    game.damage({ target: "octo", hit: 8 });
    await game.frames(5);
    game.setState({ mode: "loading" });
    await game.frames(3);
    assert.equal(game.flag(stand), 0, `not while it loads: ${all()}`);
    game.enterMap("OtherField");
    await game.frames(5);
    assert.equal(game.flag(stand), 1, all());
    assert.deepEqual(game.faults, []);
  },

  "an own flag's stand-in follows it whoever sets it, and as another playthrough comes in": async (
    game: FakeGame,
    assert,
  ) => {
    await game.start();
    game.loadSlot(0);
    game.enterMap("TestField");
    game.setPlayer({ position: { x: 0, y: 0, z: 0 } });
    const ops = registry<Op>("test/scenes:ops");
    const all = () => game.logs.map((l) => l.text).join(" | ");
    const stand = game.content?.results.find((r) => r.id === content.endFlag({ id: "gate-shut" }, 0))?.name ?? "";
    const till = async (value: number, why: string) => {
      for (let n = 0; n < 60 && game.flag(stand) !== value; n++) await game.frames(1);
      assert.equal(game.flag(stand), value, `${why}: ${all()}`);
    };
    game.setFlag(stand, 0);
    game.saveGame(1);
    ops.add({ add: "data/ends/scene.json" });
    for (let n = 0; n < 200 && !all().includes("gate-shut played"); n++) await game.frames(1);
    await till(1, "its scene played");
    game.saveGame(2);
    // (the game keeps a content flag until it quits, whichever save is loaded: 0 after a new start, else as it was)
    game.loadSlot(2);
    game.setFlag(stand, 0);
    game.enterMap("OtherField");
    await till(1, "the save where it is set");
    game.loadSlot(1);
    game.setFlag(stand, 1);
    game.enterMap("OtherField");
    await till(0, "an older save, where it is not");
  },

  "an own flag kept by the mod's flags option: its stand-in follows it, no scene having set it": async (
    game: FakeGame,
    assert,
  ) => {
    await game.start();
    game.loadSlot(0);
    game.enterMap("TestField");
    game.setPlayer({ position: { x: 0, y: 0, z: 0 } });
    const ops = registry<Op>("test/scenes:ops");
    const stand = game.content?.results.find((r) => r.id === content.endFlag({ id: "gate-shut" }, 0))?.name ?? "";
    game.setFlag(stand, 0);
    ops.add({
      add: {
        scene: {
          format: "scene/1",
          id: "gate-shut",
          map: "OtherField",
          shots: [{ for: 1, eye: [0, 2, -4], look: [0, 1, 0] }],
          starts: { enter: true },
          ends: [{ flow: "Gate", before: "Event3", while: ":GateDone" }],
        },
      },
      with: "flags",
    });
    ops.add({ flag: "GateDone" });
    await game.frames(60);
    assert.equal(game.flag(stand), 0, "the mod's flags not ready yet");
    ops.add({ flag: "ready" });
    await game.frames(30);
    assert.equal(game.flag(stand), 1, game.logs.map((l) => l.text).join(" | "));
    assert.deepEqual(game.faults, []);
  },
} satisfies Tests;
