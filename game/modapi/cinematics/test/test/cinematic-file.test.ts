// A cinematic's file, read with no game (longshot/cinematics/content): its parts, its faults, and the files of
// test/cases/verdicts.json, each read or refused as the table says.

import type { FakeGame, Tests } from "longshot/testing";

import { content } from "./content.ts";
import verdicts from "./cases/verdicts.json" with { type: "json" };

const { readCinematic } = content;

/** A made-up cinematic of `length` seconds: the camera still, looking ahead (one key). */
function made(length: number, more: object = {}): object {
  return { format: "cinematic/1", length, camera: [[0, 0, 1, -3, 0, 1, 0, 40]], ...more };
}

/** The table of test/cases/verdicts.json: a case is `base` with its `with` fields put over it, its `without` fields
 *  taken out and each `many` field made of that many of the item. */
type Verdicts = {
  base: { [field: string]: unknown };
  cases: {
    what: string;
    with: { [field: string]: unknown };
    without?: string[];
    many?: { [field: string]: [number, unknown] };
    reads: boolean;
  }[];
};

function caseFile(table: Verdicts, c: Verdicts["cases"][number]): { [field: string]: unknown } {
  const file: { [field: string]: unknown } = { ...table.base, ...c.with };
  for (const field of c.without ?? []) delete file[field];
  for (const [field, [count, item]] of Object.entries(c.many ?? {}))
    file[field] = Array.from({ length: count }, () => item);
  return file;
}

export default {
  "a cinematic reads: its camera, props, pictures, Link and events": (_game: FakeGame, assert) => {
    const c = readCinematic(
      "c.json",
      made(1, {
        props: [
          {
            item: "lantern-lit",
            frames: [
              [0, 0, 0, 0, 0, 0, 0, 1, 0],
              [0.5, 0, 1, 0, 0, 0, 0, 1, 1],
              [1, 0, 1, 0, 0, 0, 0, 1, 1],
            ],
          },
        ],
        fx: [
          {
            image: "spark.png",
            count: 4,
            rise: 1,
            frames: [
              [0, 0, 0, 0, 0],
              [0.5, 0, 0, 0, 0.1],
              [1, 0, 0, 0, 0],
            ],
          },
          { image: "glow.png", bone: "weapon", frames: [[0, 0, 0, 0, 0.3]] },
        ],
        link: { at: [0, 0, 1], face: 180 },
        events: [
          { t: 0, sound: "hush.wav" },
          { t: 0.5, play: "CutS3" },
          { t: 0.5, look: "lantern", effects: 2, over: 0.3 },
          { t: 1, set: "Lit" },
          { t: 1, play: null },
        ],
      }),
    );
    assert.equal(c.camera.length, 1);
    assert.equal(c.props[0].item, "lantern-lit");
    assert.deepEqual(
      [c.fx[0].count, c.fx[0].rise, c.fx[0].spread, c.fx[1].bone, c.fx[1].along],
      [4, 1, 0, "weapon", [0, 0, 0.5]],
    );
    assert.deepEqual(c.link, { at: [0, 0, 1], face: 180 });
    assert.deepEqual(
      c.events.map((e: object) => Object.keys(e)[1]),
      ["sound", "play", "look", "set", "play"],
    );
  },

  "an NPC's body: one the mod names, or a character of the game's by its actor's name": (_game: FakeGame, assert) => {
    const c = readCinematic("c.json", {
      ...made(2, {
        events: [
          { t: 0, play: "Act_Hammer", npc: "Npc_Test_Smith" },
          { t: 1, play: "Talk", npc: "smith" },
          { t: 2, play: null, npc: "Npc_Test_Smith" },
        ],
      }),
      format: "cinematic/1",
    });
    assert.deepEqual(c.events, [
      { t: 0, play: "Act_Hammer", npc: "Npc_Test_Smith" },
      { t: 1, play: "Talk", npc: "smith" },
      { t: 2, play: null, npc: "Npc_Test_Smith" },
    ]);
  },

  "a cinematic's faults: its frames each its length's, its events in their order, its files its folder's": (
    _game: FakeGame,
    assert,
  ) => {
    const fault = (v: object, why: RegExp) => {
      try {
        readCinematic("c.json", v);
        assert.ok(false, `read: ${JSON.stringify(v).slice(0, 80)}`);
      } catch (e) {
        assert.ok(why.test(String(e)), String(e));
      }
    };
    fault({ ...made(1), camera: [[0, 1, -3, 0, 1, 0, 40]] }, /camera\[0\]: wants a list of a time and 7 numbers/);
    fault({ ...made(1), camera: [[0.5, 0, 1, -3, 0, 1, 0, 40]] }, /camera\[0\]\[0\]: the first key is at 0 s/);
    fault(
      {
        ...made(1),
        camera: [
          [0, 0, 1, -3, 0, 1, 0, 40],
          [0, 0, 1, -3, 0, 1, 0, 40],
        ],
      },
      /each key later than the one before/,
    );
    fault(
      {
        ...made(1),
        camera: [
          [0, 0, 1, -3, 0, 1, 0, 40],
          [2, 0, 1, -3, 0, 1, 0, 40],
        ],
      },
      /past the cinematic's length/,
    );
    fault(
      made(1, {
        events: [
          { t: 1, set: "A" },
          { t: 0.5, set: "B" },
        ],
      }),
      /events\[1\]\.t: is before the event before it/,
    );
    fault(
      made(1, { events: [{ t: 0, sound: "../game.wav" }] }),
      /sound: wants a text matching|file of the cinematic.s folder/,
    );
    fault(made(1, { events: [{ t: 0, set: "A", play: "B" }] }), /wants one of "sound", "set", "play" or "look"/);
    fault(made(1, { events: [{ t: 0, look: "lantern" }] }), /a look wants "hidden", "effects" or both/);
    fault({ ...made(1), camera: [[0, 0, 1, 0, 0, 1, 0, 40]] }, /looks at its own eye/);
    fault({ ...made(1), format: "cinematic/3" }, /cinematic\/1/);
    fault(made(1, { events: [{ t: 0, play: "Act_Hammer", npc: "the smith" }] }), /events\[0\]\.npc/);
    fault(made(1, { events: [{ t: 0, set: "A", npc: "smith" }] }), /npc: is not a field of a "set" event/);
  },

  "an event takes its own kind's fields only; pictures along a bone want the bone": (_game: FakeGame, assert) => {
    const said = (v: object): string => {
      try {
        readCinematic("c.json", v);
        return "read";
      } catch (e) {
        return String((e as Error).message);
      }
    };
    assert.equal(
      said(
        made(1, {
          events: [
            { t: 0, sound: "hush.wav", at: [0, 1, 0], volume: 0.5 },
            { t: 0.5, look: "lantern", hidden: true, over: 0.3 },
            { t: 1, set: "Lit", "x-why": "a note" },
          ],
        }),
      ),
      "read",
    );
    assert.equal(
      said(made(1, { events: [{ t: 0, set: "Lit", volume: 0.5 }] })),
      'c.json.events[0].volume: is not a field of a "set" event',
    );
    assert.equal(
      said(made(1, { events: [{ t: 0, sound: "hush.wav", hidden: true }] })),
      'c.json.events[0].hidden: is not a field of a "sound" event',
    );
    assert.equal(
      said(made(1, { events: [{ t: 0, play: "CutS3", over: 1 }] })),
      'c.json.events[0].over: is not a field of a "play" event',
    );
    assert.equal(
      said(made(1, { fx: [{ image: "glow.png", along: [0, 0, 1], frames: [[0, 0, 0, 0, 0.3]] }] })),
      'c.json.fx[0].along: is along a bone of Link\'s: wants its "bone"',
    );
    assert.equal(
      said({ ...made(1), $schema: "../schemas/cinematic.schema.json" }),
      "read",
      "its top may name its schema",
    );
  },

  "the camera never looks at its own eye, between its keys too; a prop's turn is a unit quaternion": (
    _game: FakeGame,
    assert,
  ) => {
    const said = (v: object): string => {
      try {
        readCinematic("c.json", v);
        return "read";
      } catch (e) {
        return String((e as Error).message);
      }
    };
    // (the eye still, looking one way then the other: half way, the point it looks at is on the eye)
    assert.equal(
      said({
        ...made(1),
        camera: [
          [0, 0, 1, 0, 0, 1, 5, 40],
          [1, 0, 1, 0, 0, 1, -5, 40],
        ],
      }),
      "c.json.camera[0]: looks at its own eye on its way to the next key (at 0.5 s)",
    );
    assert.equal(
      said({
        ...made(1),
        camera: [
          [0, 0, 1, 0, 0, 1, 5, 40],
          [1, 0, 1, 0, 5, 1, 0, 40],
        ],
      }),
      "read",
      "a quarter turn",
    );
    assert.equal(
      said({
        ...made(1),
        camera: [
          [0, 0, 1, 0, 0, 1, 5, 40],
          [1, 0, 1, 0, 0, 1, 5, 40],
        ],
      }),
      "read",
    );
    const prop = (q: number[]) => made(1, { props: [{ item: "lantern-lit", frames: [[0, 0, 0, 0, ...q, 1]] }] });
    assert.equal(
      said(prop([0, 0, 0, 0])),
      "c.json.props[0].frames[0]: its turn (x y z w) is not a unit quaternion (its length 0)",
    );
    assert.equal(
      said(prop([0, 0, 0, 1.01])),
      "c.json.props[0].frames[0]: its turn (x y z w) is not a unit quaternion (its length 1.01)",
    );
    assert.equal(said(prop([0.70711, 0, 0, 0.70711])), "read", "rounded to 5 decimals");
  },

  "a sound's or a picture's file is a path of the cinematic's folder as the mods' file APIs take it": (
    _game: FakeGame,
    assert,
  ) => {
    const sound = (name: string): string => {
      try {
        readCinematic("c.json", made(1, { events: [{ t: 0, sound: name }] }));
        return "read";
      } catch (e) {
        return String((e as Error).message);
      }
    };
    for (const ok of ["strike.wav", "Sounds/Strike.WAV", "a/b/c.ogg", "a_b-c.d.wav"])
      assert.equal(sound(ok), "read", ok);
    for (const bad of [
      "../up.wav",
      "a/../b.wav",
      "./a.wav",
      ".x.wav",
      "a//b.wav",
      "/a.wav",
      "a\\b.wav",
      "con.wav",
      "x/NUL.wav",
      "node_modules/a.wav",
      "a.mp3",
      "a /b.wav",
      `${"a".repeat(200)}.wav`,
    ])
      assert.ok(/file of the cinematic.s folder/.test(sound(bad)), `${bad}: ${sound(bad)}`);
  },

  "every file of the table: read, or refused": (_game: FakeGame, assert) => {
    const table = verdicts as unknown as Verdicts;
    const said = (v: object): string => {
      try {
        readCinematic("c.json", v);
        return "read";
      } catch (e) {
        return String((e as Error).message);
      }
    };
    assert.ok(table.cases.length >= 90, `the table's cases: ${table.cases.length}`);
    for (const c of table.cases) {
      const file = caseFile(table, c);
      assert.equal(said(file) === "read", c.reads, `${c.what}: ${said(file)}`);
    }
  },
} satisfies Tests;
