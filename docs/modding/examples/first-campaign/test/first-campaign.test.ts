// First Campaign's tests, run with `Longshot.exe mod test` over a fake game: whoever is in data/people.json gets a
// body, a place and a talk, and each slip in the file is said with its place.

import type { ContentPatch, FakeContent, FakeGame, Tests } from "longshot/testing";

import data from "../data/people.json" with { type: "json" };
import cave from "../maps/cave.json" with { type: "json" };
import { people } from "../src/people.ts";

/** What the content module made. */
function content(game: FakeGame): FakeContent {
  if (!game.content) throw new Error("the content module did not run");
  return game.content;
}
const patches = (game: FakeGame): readonly ContentPatch[] =>
  Object.values(content(game).outputs).filter((o): o is ContentPatch => typeof o === "object");
type Op = { readonly op: string; readonly id: string; readonly next?: string; readonly to?: string; readonly cases?: readonly string[] };
/** Each talk's events, in the order they are made. */
const flows = (game: FakeGame): readonly (readonly Op[])[] =>
  patches(game).flatMap((p) => { const { flow } = p as { readonly flow?: readonly Op[] }; return flow ? [flow] : []; });
const one = { id: "Ann", name: "Ann", body: "Npc_Hylia_052_Child", map: "KokiriForest", at: [0, 0, 0], talk: ["Hello."] };

export default {
  "everyone in the file is made, and placed once for each age they are in": async (game, assert) => {
    await game.start();
    assert.equal(content(game).error, null);
    const all = people(data);
    for (const p of all) assert.ok(content(game).names[p.id], `${p.id} was not made`);
    const placed = patches(game).flatMap((p) => p.placements ?? []);
    // (at least: src/content.ts may make more people from code, and a map's file places who has no "map")
    const wanted = all.filter((p) => p.map !== undefined).reduce((n, p) => n + (p.age === "both" ? 2 : 1), 0);
    assert.ok(placed.length >= wanted);
  },

  "every line and every answer is in the texts, in English": async (game, assert) => {
    await game.start();
    const texts = patches(game).filter((p) => p.file?.endsWith("_People.msbt")).flatMap((p) => p.texts ?? []);
    const said = new Set(texts.map((t) => t.text));
    for (const line of ["Oh! A new face.", "Did you come for the lantern?", "Yes", "What lantern?", "You really are new here."])
      assert.ok(said.has(line), `not in the texts: ${line}`);
  },

  "a talk names only events made before, and the answers lead to their own lines": async (game, assert) => {
    await game.start();
    assert.ok(flows(game).length >= people(data).length);
    for (const flow of flows(game)) {
      const made = new Set<string>();
      for (const o of flow) {
        for (const to of [o.next, o.to, ...(o.cases ?? [])]) if (to !== undefined) assert.ok(made.has(to), `${o.id} goes to ${to}`);
        made.add(o.id);
      }
      for (const o of flow) if (o.cases) assert.equal(new Set(o.cases).size, 2);
    }
  },

  "the cave is a map, Wick stands in it, and its way out leads to the forest and back": async (game, assert) => {
    await game.start();
    const { error, results } = content(game);
    assert.equal(error, null);
    assert.ok(results.some((r) => r.kind === "map" && r.id === "Cave"), "no map");
    const wick = cave.places.find((p) => p.actor === "Wick");
    assert.ok(wick && results.some((r) => r.kind === "place" && r.id === wick.id), "Wick is not in it");
    const ends = new Map(cave.exits.map((e) => [e.id, e.to.replace(":", "")]));
    assert.deepEqual([ends.get("Out"), ends.get("In")], ["Forest", "Mouth"]);
    for (const to of ends.values()) assert.ok(cave.entrances.some((e) => e.id === to), `${to} is no entrance`);
  },

  "a slip in the file is said with its place": (_game, assert) => {
    const slip = (change: object, said: string) =>
      assert.throws(() => people({ people: [{ ...one, ...change }] }), undefined, said);
    assert.equal(people({ people: [one] })[0]?.age, "both");
    slip({ id: "two words" }, "an id with a space");
    slip({ at: [0, 0] }, "a place of two numbers");
    slip({ at: undefined }, "a map and no place in it");
    slip({ age: "old" }, "an age the game has not");
    slip({ talks: [] }, "a field that is none");
    slip({ talk: [] }, "a talk of no line");
    slip({ talk: [{ ask: "?", answers: [] }] }, "a question with no answer");
    slip({ talk: [{ ask: "?", answers: [{ answer: "a", then: ["b"] }, { answer: "c", then: ["d"] }] }, "after"] }, "a line after a question");
    assert.throws(() => people({ people: [one, one] }), undefined, "two people of one id");
  },
} satisfies Tests;
