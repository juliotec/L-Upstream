// The mod the tests drive: what a test puts in its registry "ops" is done here, in the mod's own runtime, and said.
import type { Value } from "longshot";
import { animSlots, clearAnimationRules, list, play, setAnimationRules } from "longshot/actors";
import camera from "longshot/camera";
import { mapLoading } from "longshot/game";
import * as log from "longshot/log";
import { registry } from "longshot/mods";
import { save } from "longshot/storage";

import { type SceneOptions, scenes } from "longshot/cinematics";

type SceneGiven = string | { readonly scene: Value; readonly cinematic?: Value; readonly folder?: string };
export type Op =
  | { readonly add: SceneGiven; readonly with?: string }
  | { readonly folder: string }
  /** The scene the guide adds from code. */
  | { readonly lookout: true }
  | { readonly remove: string }
  | {
      readonly play: SceneGiven | readonly SceneGiven[];
      readonly at?: { x: number; y: number; z: number };
      readonly with?: string;
    }
  /** Played by the mod as it hears of a save loaded, or of a map loading. */
  | { readonly onLoad: SceneGiven }
  | { readonly onMapLoading: SceneGiven; readonly with: string }
  | { readonly stop: true }
  | { readonly flag: string }
  | { readonly lay: Value }
  /** Every place laid before gone, this one in their stead. */
  | { readonly relay: Value }
  | { readonly rule: string | null }
  /** The mod itself plays these states on the character of this file. */
  | { readonly states: readonly string[]; readonly of: string }
  | { readonly view: boolean };

const ops = registry<Op>("ops");
const handles = new Map<string, { remove(): void }>();
/** Options a test names, as they hold functions. */
const kept = new Map<string, number>();
const laid: unknown[] = [];
export const options: { [name: string]: SceneOptions } = {
  // (flags kept somewhere of the mod's, read once "ready" is one of them)
  flags: {
    flags: { ready: () => kept.has("ready"), get: (id) => kept.get(id) ?? 0, set: (id, v) => void kept.set(id, v) },
  },
  places: { places: () => laid },
  // (each time the places are asked for, said)
  "places-counted": {
    places: () => {
      log.info("places asked");
      return laid;
    },
  },
  // (a mod that stops its run as it hears of its flag "Halt", from inside the write of it)
  halts: {
    flags: {
      get: (id) => kept.get(id) ?? 0,
      set: (id, v) => {
        kept.set(id, v);
        if (id === "Halt") run?.stop();
      },
    },
  },
  smith: { actor: (name) => (name === "smith" ? (list({ file: "Npc_Mine" })[0]?.key ?? null) : undefined) },
  // (a mod's own mistakes: its flags, its places, its characters each throw)
  throws: {
    flags: {
      get: () => 0,
      set: () => {
        throw new Error("no such flag here");
      },
    },
  },
  "throws-places": {
    places: () => {
      throw new Error("no places yet");
    },
  },
  "throws-actor": {
    actor: () => {
      throw new Error("no cast");
    },
  },
  "throws-ready": {
    flags: {
      ready: () => {
        throw new Error("no flags yet");
      },
      get: () => 0,
      set: () => {},
    },
  },
  "throws-skip": {
    skip: () => {
      throw new Error("cannot say");
    },
  },
  "left-out": { skip: (id) => id === "intro" },
  "all-left-out": { skip: () => true },
  look: { look: (item, want) => log.info(`look ${item} ${JSON.stringify(want)}`) },
};
let run: { stop(): void } | null = null;
let view: { release(): void } | null = null;
let done = 0;
async function act(op: Op): Promise<void> {
  if ("lookout" in op) {
    await scenes.add({
      scene: {
        format: "scene/1",
        id: "lookout",
        map: "KokiriForest_Child",
        starts: { enter: true },
        shots: [{ for: 3, eye: [0, 14, -30], look: [0, 4, 0] }],
      },
    });
  } else if ("add" in op) {
    const h = await scenes.add(op.add, op.with ? options[op.with] : undefined);
    handles.set(h.id, h);
    log.info(`added ${h.id}`);
  } else if ("folder" in op) {
    log.info(`added ${(await scenes.addFolder(op.folder)).ids.join(" ")}`);
  } else if ("onLoad" in op) save.loaded.on(() => void act({ play: op.onLoad }));
  else if ("onMapLoading" in op) mapLoading.on(() => void act({ play: op.onMapLoading, with: op.with }));
  else if ("remove" in op) handles.get(op.remove)?.remove();
  else if ("stop" in op) run?.stop();
  else if ("flag" in op) {
    kept.set(op.flag, 1);
    log.info(`flags ${[...kept].map(([k, v]) => `${k}=${v}`).join(" ")}`);
  } else if ("lay" in op) laid.push(op.lay);
  else if ("relay" in op) laid.splice(0, laid.length, op.relay);
  else if ("view" in op) {
    if (op.view) view = camera.override();
    else view?.release();
  } else if ("states" in op) {
    const { actor } = list({ file: op.of })[0]!;
    log.info(`played ${op.states.filter((s) => play(actor, animSlots.body, s)).length} states`);
  } else if ("rule" in op) {
    if (op.rule) setAnimationRules([{ type: op.rule, slot: animSlots.body, cancel: true }]);
    else log.info(`rules cleared: ${clearAnimationRules()}`);
  } else {
    const r = await scenes.play(op.play, {
      ...(op.with ? options[op.with] : {}),
      ...(op.at ? { at: { at: op.at } } : {}),
    });
    run = r;
    log.info(`run of ${r.length.toFixed(1)} s`);
    log.info(`run ${(await r.done).end}`);
  }
}
const next = () => {
  for (const { entry } of ops.list().slice(done)) {
    done++;
    act(entry).catch((e: unknown) =>
      log.error(`refused: ${e instanceof Error ? `${e.name}: ${e.message}` : String(e)}`),
    );
  }
};
ops.changed.on(next);
log.info("ready");
