// Cellar's tests against the fake game: the content stage takes every entry of the map's file.

import type { FakeContent, FakeGame, Tests } from "longshot/testing";
import data from "../maps/cellar.json" with { type: "json" };

async function content(game: FakeGame): Promise<FakeContent> {
  await game.start();
  if (!game.content)
    throw new Error("no content stage ran");
  return game.content;
}

export default {
  "the map and every entry of its file are taken": async (game, assert) => {
    const { error, results } = await content(game);
    assert.equal(error, null);
    assert.ok(results.some((r) => r.kind === "map" && r.id === data.id), "the map is declared");
    const lists = { model: data.models, place: data.places, light: data.lights, entrance: data.entrances, exit: data.exits };
    for (const [kind, list] of Object.entries(lists))
      for (const d of list)
        assert.ok(results.some((r) => r.kind === kind && r.id === d.id), `${kind} ${d.id} is declared`);
  },

  "the exit leads to an entrance of the file, in Kakariko": async (game, assert) => {
    assert.equal((await content(game)).error, null);
    const yard = data.entrances.find((e) => e.id === "Yard");
    assert.deepEqual(data.exits.map((e) => e.to), [":Yard"]);
    assert.equal(yard?.map, "KakarikoVillage");
  },
} satisfies Tests;
