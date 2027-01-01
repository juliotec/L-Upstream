// First Campaign's content module: run once while the game starts (docs/modding/content.md). It makes the people of
// data/people.json. To change the story, change that file: nothing here names anyone in it. The maps of maps/ need no
// line here: the game takes their files by itself.

import { actor, place } from "longshot/content";
import log from "longshot/log";

import data from "../data/people.json" with { type: "json" };
import { type Person, people } from "./people.ts";
import { talks } from "./talk.ts";

const all: readonly Person[] = people(data);
const talk = talks(all);
for (const person of all) {
  const made = actor({ id: person.id, from: person.body, name: person.name, talk: talk(person) });
  if (person.map === undefined || person.at === undefined) continue; // a map's file places them
  place({
    id: `${person.id}Here`,
    map: person.map,
    age: person.age,
    actor: made,
    position: person.at,
    rotation: [0, person.face, 0],
  });
}
log.info(`first campaign: ${all.map((p) => p.id).join(", ")}`);
