// A scene's file read (scene/1), with no game: what starts it, what it refuses and why.

import type { FakeGame, Tests } from "longshot/testing";

import { content } from "./content.ts";

const { endFlag, endPatches, endReads, parsed, readScene, seenOf } = content;

const base = {
  format: "scene/1",
  id: "bell-rung",
  map: "KakarikoVillage",
  starts: { enter: true },
  shots: [{ for: 1, eye: [0, 2, -4], look: [0, 1, 0] }],
};

/** What the reader says of a file: "read", or its fault's words. */
function said(o: { [k: string]: unknown }): string {
  try {
    readScene("scene.json", o as never);
    return "read";
  } catch (e) {
    return e instanceof Error ? e.message : String(e);
  }
}

export default {
  "text that is not JSON: said with the file's name": (_g: FakeGame, assert) => {
    let why = "read";
    try {
      parsed("data/scenes/bell/scene.json", '{ "format": "scene/1", }');
    } catch (e) {
      why = e instanceof Error ? e.message : String(e);
    }
    assert.ok(why.startsWith("data/scenes/bell/scene.json: is not JSON: "), why);
  },

  "a scene's defaults: played once, its seen flag named after its id, at once, skippable": (_g: FakeGame, assert) => {
    const s = readScene("scene.json", base);
    assert.deepEqual(s.starts, { enter: true });
    assert.deepEqual([s.once, s.seen, s.after, s.skippable], [true, "SeenBellRung", 0, true]);
    assert.equal(seenOf("altar-kindled-2"), "SeenAltarKindled2");
    assert.equal(readScene("scene.json", { ...base, once: false }).seen, undefined, "each time: none");
  },

  "what starts it, each kind in its one field, with that kind's own": (_g: FakeGame, assert) => {
    const starts = (v: unknown) => said({ ...base, starts: v });
    for (const flag of ["HaveTalked.Npc_Bell", "Zorariver_BrokenRock_Broken", "owner/bells:Rung", ":BellRung"])
      assert.equal(starts({ flag }), "read", flag);
    for (const v of [
      { flag: "Counter.Bells", value: 3 },
      { enter: true },
      { death: "Enemy_Octorok", hide: true },
      { life: "Enemy_Octorok", below: 0.5 },
      { item: "Item_Bomb" },
      { check: "KokiriForest/00a1b2c3d4e5f607" },
      { song: "sunsSong" },
    ])
      assert.equal(starts(v), "read", JSON.stringify(v));
    const cases: [unknown, RegExp][] = [
      [{}, /wants one of "flag"/],
      ["Counter.Bells", /starts/],
      [{ flag: "A.B", song: "sunsSong" }, /wants one of/],
      [{ enter: true, value: 2 }, /value: is not a field of a "enter" trigger/],
      [{ enter: false }, /enter: is true/],
      [{ flag: "Counter.Bells", value: 0 }, /value/],
      [{ flag: "not a flag" }, /flag/],
      [{ flag: ":SeenBellRung" }, /would never start/],
      [{ death: "Player" }, /is Link/],
      [{ life: "Enemy_Octorok" }, /below/],
      [{ life: "Enemy_Octorok", below: 1 }, /below/],
      [{ check: "the-chest" }, /check/],
      [{ talk: "Npc_Bell" }, /talk/],
    ];
    for (const [v, why] of cases) assert.ok(why.test(starts(v)), `${JSON.stringify(v)}: ${starts(v)}`);
  },

  "where it plays: a game map, one of the mod's own, a place it lays; none only for a scene around an enemy": (
    _g: FakeGame,
    assert,
  ) => {
    for (const map of ["KakarikoVillage", ":Hollow", "old-mill"]) assert.equal(said({ ...base, map }), "read", map);
    assert.ok(/map/.test(said({ ...base, map: "goron_chamber" })));
    const { map: _, ...anywhere } = base;
    assert.ok(/wants "map"/.test(said(anywhere)), said(anywhere));
    const flagged = { ...anywhere, starts: { flag: "A.B" } };
    assert.ok(/points of a map/.test(said(flagged)), said(flagged));
    assert.equal(said({ ...anywhere, starts: { death: "Enemy_Octorok" }, origin: "enemy" }), "read");
    assert.ok(/where the enemy is/.test(said({ ...base, origin: "enemy" })), said({ ...base, origin: "enemy" }));
  },

  "refused, each with its reason": (_g: FakeGame, assert) => {
    const seen = { ...base, once: false, seen: ":Seen" };
    const cases: [{ [k: string]: unknown }, RegExp][] = [
      [seen, /plays each time/],
      [{ ...base, near: { at: [0, 0, 0], within: 0.1 } }, /within/],
      [{ ...base, trigger: "song" }, /trigger/],
      [{ ...base, format: "scene/2" }, /reads up to 1/],
      [{ ...base, format: "myth.scene/1" }, /scene\/1/],
      [{ ...base, cinematic: "cinematic.json" }, /one of them/],
      [{ ...base, shots: undefined }, /one of them/],
      [{ ...base, event: "Dm_Gate" }, /event/],
    ];
    for (const [o, why] of cases) assert.ok(why.test(said(o)), `${JSON.stringify(o)}: ${said(o)}`);
  },

  // (the camera refuses a view looking at its own eye: one inherited, or met on a glide, would fail as the scene plays)
  "each shot's view as it plays, and each glide's way, kept from looking at its own eye": (_g: FakeGame, assert) => {
    const shots = (...l: { [k: string]: unknown }[]) => ({ ...base, shots: l });
    const cases: [{ [k: string]: unknown }, RegExp | "read"][] = [
      [shots({ for: 1, eye: [0, 2, -4], look: [0, 2, -4] }), /shots\[0\].*its "look" is at its eye/],
      // (an eye moved onto the point the shot before looked at)
      [
        shots({ for: 1, eye: [0, 2, -4], look: [0, 1, 0] }, { for: 1, eye: [0, 1, 0] }),
        /shots\[1\].*looks at its own eye \(its "look" the shot before's\)/,
      ],
      // (a point moved onto the eye of the shot before)
      [
        shots({ for: 1, eye: [0, 2, -4], look: [0, 1, 0] }, { for: 1, look: [0, 2, -4] }),
        /shots\[1\].*looks at its own eye \(its "eye" the shot before's\)/,
      ],
      // (two views each fine, facing each other's way: half way the point is on the eye)
      [
        shots({ for: 1, eye: [0, 0, -1], look: [0, 0, 1] }, { for: 1, eye: [0, 0, 1], look: [0, 0, -1], glide: true }),
        /shots\[1\]\.glide: looks at its own eye on its way from the shot before's view \(50% of the way\)/,
      ],
      // (the same as a cut: no way between)
      [shots({ for: 1, eye: [0, 0, -1], look: [0, 0, 1] }, { for: 1, eye: [0, 0, 1], look: [0, 0, -1] }), "read"],
      // (a glide that turns round its point keeps it away)
      [shots({ for: 1, eye: [0, 2, -4], look: [0, 1, 0] }, { for: 1, eye: [4, 2, 0], glide: true }), "read"],
    ];
    for (const [o, why] of cases) {
      const got = said(o);
      assert.ok(why === "read" ? got === "read" : why.test(got), `${JSON.stringify(o.shots)}: ${got}`);
    }
  },

  "an end of a game cutscene: one flow patch a flow, its check before the event, an own flag read through its stand-in":
    (_g: FakeGame, assert) => {
      const s = readScene("scene.json", {
        ...base,
        ends: [
          { flow: "Gate", before: "Open", while: ":GateDone" },
          { flow: "Gate", before: "Seen", while: "Event.GateSeen" },
        ],
      });
      const end = endFlag(s, 0).slice(0, -1);
      assert.ok(/^End[0-9a-f]{8}$/.test(end), end);
      assert.equal(endReads(s, 0), `:${end}0`, "an own flag: its stand-in, a content flag of this mod's");
      assert.equal(endReads(s, 1), "Event.GateSeen", "a game flag: read as it is");
      const [p, ...more] = endPatches([s]);
      assert.equal(more.length, 0, "one patch for the flow");
      assert.equal(p.target, "Event/EventFlow/Gate.bfevfl.zs");
      const branches = p.flow.filter((o) => o.op === "branch");
      assert.deepEqual(
        branches.map((o) => [o.before, o.flag, o.then]),
        [
          ["Open", `:${end}0`, `${end}0Done`],
          ["Seen", "Event.GateSeen", `${end}1Done`],
        ],
      );
    },
} satisfies Tests;
