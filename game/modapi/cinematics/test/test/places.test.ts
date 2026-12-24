// The places a mod lays, with no game: a place read and what it refuses, which place Link is in, a place's scene moved to where the
// place lies (its points turned and moved, its faces turned).

import type { FakeGame, Tests } from "longshot/testing";

import { type Place, content } from "./content.ts";

const { namesPlace, placeAt, placedPoint: placed, placedScene, placesApart, readPlace, readScene } = content;

/** What the reader says of a place: "read", or its fault's words. */
function said(o: { [k: string]: unknown }): string {
  try {
    readPlace("probe's places[0]", o as never);
    return "read";
  } catch (e) {
    return e instanceof Error ? e.message : String(e);
  }
}

const near = (a: readonly number[], b: readonly number[]) => a.every((v, i) => Math.abs(v - b[i]) < 1e-9);

const room: Place = { id: "room", map: "Maps_Room", at: [10, 100, -5], turn: 90 };

export default {
  "a place is read with its defaults: the map's origin, no turn, the whole map": (_g: FakeGame, assert) => {
    assert.equal(
      JSON.stringify(readPlace("p", { id: "old-mill", map: "Maps_OldMill" })),
      JSON.stringify({ id: "old-mill", map: "Maps_OldMill", at: [0, 0, 0], turn: 0 }),
    );
    const p = readPlace("p", { id: "a", map: "Maps_A", at: [1, 2, 3], turn: -90, area: { x: [-4, 4], z: [0, 8] } });
    assert.equal(JSON.stringify(p.area), JSON.stringify({ x: [-4, 4], z: [0, 8] }));
    assert.equal(p.turn, -90);
  },

  "a place that breaks its structure is refused, said where and why": (_g: FakeGame, assert) => {
    assert.ok(/at id/.test(said({ id: "OldMill", map: "Maps_E" })), "an id is lowercase, as a scene's");
    assert.ok(/at map/.test(said({ id: "e", map: "old-mill" })), "its map is one of the game's, by its name");
    assert.ok(/at area\.x: wants its from first/.test(said({ id: "e", map: "M", area: { x: [4, -4], z: [0, 1] } })));
    assert.ok(/at turn/.test(said({ id: "e", map: "M", turn: 720 })));
    assert.ok(/size/.test(said({ id: "e", map: "M", size: 3 })), "a field it does not have");
    assert.ok(/^probe's places\[0\]/.test(said({ map: "M" })), "the entry named");
  },

  "a scene's map names a place by its id, a game map by its name": (_g: FakeGame, assert) => {
    assert.equal(namesPlace("old-mill"), true);
    assert.equal(namesPlace("stone-hall"), true);
    assert.equal(namesPlace("KakarikoVillage"), false);
    const s = readScene("scene.json", {
      format: "scene/1",
      id: "x",
      map: "stone-hall",
      shots: [{ for: 1, eye: [0, 1, 0], look: [0, 0, 1] }],
    });
    assert.equal(s.map, "stone-hall");
  },

  "Link is in the place whose area holds him, the nearest centre's of two, else the one with no area": (
    _g: FakeGame,
    assert,
  ) => {
    const west: Place = { id: "west", map: "M", at: [0, 0, 0], turn: 0, area: { x: [-20, 2], z: [-10, 10] } };
    const east: Place = { id: "east", map: "M", at: [0, 0, 0], turn: 0, area: { x: [-2, 20], z: [-10, 10] } };
    const rest: Place = { id: "rest", map: "M", at: [0, 0, 0], turn: 0 };
    const other: Place = { id: "other", map: "N", at: [0, 0, 0], turn: 0 };
    const all = [rest, west, east, other];
    assert.equal(placeAt(all, "M", { x: -15, z: 0 })?.id, "west");
    assert.equal(placeAt(all, "M", { x: 15, z: 0 })?.id, "east");
    assert.equal(placeAt(all, "M", { x: 1, z: 0 })?.id, "east", "in both areas: the nearer centre's");
    assert.equal(placeAt(all, "M", { x: 0, z: 50 })?.id, "rest", "out of every area: the one with none");
    assert.equal(placeAt(all, "M", undefined)?.id, "rest", "Link's place not known");
    assert.equal(placeAt([west, east], "M", { x: 0, z: 50 }), undefined, "no place without an area: the game map");
    assert.equal(placeAt(all, "N", { x: 0, z: 0 })?.id, "other");
    assert.equal(placeAt(all, "Q", { x: 0, z: 0 }), undefined);
    assert.equal(placeAt(all, undefined, { x: 0, z: 0 }), undefined);
  },

  "a room above other ground is Link's place only at its height": (_g: FakeGame, assert) => {
    const p = readPlace("p", { id: "loft", map: "M", area: { x: [-5, 5], y: [95, 110], z: [-5, 5] } });
    assert.equal(placeAt([p], "M", { x: 0, y: 2, z: 0 }), undefined, "on the ground below it");
    assert.equal(placeAt([p], "M", { x: 0, y: 100, z: 0 })?.id, "loft");
    assert.ok(/at area\.y/.test(said({ id: "e", map: "M", area: { x: [0, 1], y: [3, 1], z: [0, 1] } })));
  },

  "a place's point is turned as an actor's yaw (90: +z to +x), then moved": (_g: FakeGame, assert) => {
    assert.ok(near(placed(room, [0, 0, 1]), [11, 100, -5]), JSON.stringify(placed(room, [0, 0, 1])));
    assert.ok(near(placed(room, [1, 2, 0]), [10, 102, -6]), JSON.stringify(placed(room, [1, 2, 0])));
    assert.ok(near(placed({ ...room, turn: 0 }, [1, 2, 3]), [11, 102, -2]));
  },

  "a place's scene has every point moved and every face turned, the rest as it was": (_g: FakeGame, assert) => {
    const s = readScene("scene.json", {
      format: "scene/1",
      id: "arrival",
      map: "room",
      near: { at: [0, 0, 2], within: 3 },
      shots: [
        { for: 1, eye: [0, 1, 1], look: [0, 0, 2], link: { at: [0, 0, 1], face: 0 } },
        { for: 1, npc: "smith", play: "Talk", to: [0, 0, 3] },
        { for: 1, link: { at: [0, 0, 0], face: 135 } },
      ],
    });
    const p = placedScene(s, room);
    assert.ok(near(p.near!.at, [12, 100, -5]));
    assert.equal(p.near!.within, 3);
    assert.ok(near(p.shots[0].eye!, [11, 101, -5]));
    assert.ok(near(p.shots[0].look!, [12, 100, -5]));
    assert.ok(near(p.shots[0].link!.at!, [11, 100, -5]));
    assert.equal(p.shots[0].link!.face, 90);
    assert.ok(near(p.shots[1].to!, [13, 100, -5]));
    assert.equal(p.shots[1].eye, undefined, "a shot's left-out eye stays left out (the shot before's)");
    assert.equal(p.shots[2].link!.face, -135, "wrapped to -180 up to 180");
    assert.ok(near(p.shots[2].link!.at!, [10, 100, -5]));
    assert.equal(p.id, s.id);
    assert.equal(p.map, "room");
    assert.equal(s.shots[0].eye![0], 0, "the scene read is left as it was");
    const c = placedScene(
      readScene("scene.json", {
        format: "scene/1",
        id: "c",
        map: "room",
        cinematic: "cinematic.json",
        origin: { at: [0, 0, 1], face: 10 },
      }),
      room,
    );
    assert.ok(near(c.cinematic!.origin.at, [11, 100, -5]));
    assert.equal(c.cinematic!.origin.face, 100);
  },

  "a scene around an enemy in a place: its shots stay as in the file (from the enemy, not the place), its near moved": (
    _g: FakeGame,
    assert,
  ) => {
    const s = readScene("scene.json", {
      format: "scene/1",
      id: "fall",
      map: "room",
      starts: { death: "Enemy_Octorok" },
      origin: "enemy",
      near: { at: [0, 0, 2], within: 3 },
      shots: [{ for: 1, eye: [0, 2, 4], look: [0, 1, 0], link: { at: [0, 0, 3], face: 180 } }],
    });
    const p = placedScene(s, room);
    assert.deepEqual(p.shots, s.shots);
    assert.ok(near(p.near!.at, [12, 100, -5]));
  },

  "a place told twice is the first mod's: the later one left out, said with both mods": (_g: FakeGame, assert) => {
    const faults: string[] = [];
    const kept = placesApart(
      [
        { where: "probe/a", place: { ...room } },
        { where: "probe/b", place: { ...room, map: "Maps_Else" } },
        { where: "probe/b", place: { ...room, id: "hall" } },
      ],
      (w) => faults.push(w),
    );
    assert.equal(kept.map((p) => `${p.id}@${p.map}`).join(" "), "room@Maps_Room hall@Maps_Room");
    assert.equal(faults.join("|"), "probe/b: the place room is probe/a's already: left out");
  },
} satisfies Tests;
