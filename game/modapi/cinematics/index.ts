// longshot/cinematics: a mod's own cutscenes (docs/modding/cinematics.md). TypeScript Longshot ships, compiled by the game
// at its first import as longshot/ui/kit is. It runs in the mod that imports it: its files, its permissions, its flags
// and its claims, so what a scene does is what the mod may do.
//
// - A scene is a file (`data/scenes/<id>/scene.json`: what starts it, what it plays), read by
//   longshot/cinematics/content. It plays shots written in the file, or a cinematic made in Blender.
// - `scenes.add` keeps one and plays it as its trigger comes; `scenes.play` plays one now and says how it ended.
// - One scene of a mod plays at a time. It takes the `camera` and `input.pad` claims, waiting while another mod holds
//   one, and gives everything back at its end: the camera, the controller, Link's and the NPCs' bodies, what it drew.

import type { Actor, CameraOverride, Permission, Subscription, Vec3 } from "longshot";
import { ArgumentError, ContextError, PermissionError, UnknownNameError, stopping } from "longshot";
import {
  animSlots,
  animation,
  clearAnimationRules,
  damaged,
  died,
  direct,
  info,
  letGo,
  list as actorList,
  play,
  pose,
  setAnimationRules,
  setPosition,
  setRotation,
  setVisible,
} from "longshot/actors";
import audio from "longshot/audio";
import camera from "longshot/camera";
import {
  At,
  type CineEvent,
  type Cinematic,
  CinematicError,
  DataError,
  ENEMY,
  type Json,
  type Place,
  type Point,
  type Scene,
  type Shot,
  type Spot,
  type Starts,
  type Vec,
  assetFiles,
  checkTogether,
  endFlag,
  hasEnemy,
  isMoment,
  lengthOf,
  namesPlace,
  placeAt,
  placedScene,
  placedShot,
  placesApart,
  readCinematic,
  readPlace,
  readScene,
} from "longshot/cinematics/content";
import { reloading } from "longshot/dev";
import files from "longshot/files";
import * as game from "longshot/game";
import { mapLoading, skipsCutscenes, songPlayed, state as gameState, update } from "longshot/game";
import gfx from "longshot/gfx";
import { pad } from "longshot/input";
import { checked, granted } from "longshot/items";
import * as modLog from "longshot/log";
import { claimant, self as thisMod } from "longshot/mods";
import permissions from "longshot/permissions";
import player from "longshot/player";
import { skips as gameSkips } from "longshot/rules";
import { save } from "longshot/storage";

/** How a scene played by the mod ended. */
export type SceneEnd = "finished" | "skipped" | "stopped";
/** A scene given: its file, or its data and the folder its files are in. */
export type SceneGiven = string | { readonly scene: unknown; readonly cinematic?: unknown; readonly folder?: string };
export type SceneOptions = {
  readonly actor?: (name: string) => string | null | undefined;
  readonly flags?: {
    readonly ready?: () => boolean;
    readonly get: (id: string) => number;
    readonly set: (id: string, value: number) => void;
  };
  readonly places?: readonly unknown[] | (() => readonly unknown[]);
  readonly mesh?: (item: string) => string | null | undefined;
  readonly look?: (item: string, want: { hidden?: boolean; effects?: number; over?: number }) => void;
  readonly skip?: (id: string) => boolean;
};
export type PlayOptions = SceneOptions & { readonly at?: { readonly at: Vec3; readonly face?: number } };

/** The module's own set of animation rules, beside the mod's own. */
const RULES = "longshot/cinematics";
/** The claims a scene that takes the camera needs. */
const CLAIMS = ["camera", "input.pad"] as const;

/** The module's lines in the mod's log. */
const log = {
  info: (line: string) => modLog.info(`scenes: ${line}`),
  warn: (line: string) => modLog.warn(`scenes: ${line}`),
  error: (line: string) => modLog.error(`scenes: ${line}`),
};

// ---- bodies ----

/** An NPC's actor (and its key), the state its body played before (null: none, or not read), whether its body is held
 *  (not one whose own state could not be asked for again) and whether the module told every mod so (`directs`), by the
 *  NPC as the file names it. */
type Before = Map<
  string,
  {
    readonly actor: Actor;
    readonly key: string;
    readonly state: string | null;
    readonly held: boolean;
    told: boolean;
  }
>;

/** Every mod told that this one moves the actor (`ActorInfo.directedBy`): one that walks its own characters leaves this
 *  one alone until it is given back. Not told for one the mod itself, or another, directs already: theirs to end. Only a
 *  notice, so a scene plays the same without it (64 told already). */
function directs(actor: Actor): boolean {
  try {
    return !info(actor)?.directedBy && direct(actor);
  } catch {
    return false;
  }
}

/** The held ones no mod was told of yet, asked for again: whoever directed one as the scene took him may have let him go
 *  since. Each frame of a scene. */
function tellHeld(before: Before): void {
  for (const b of before.values()) if (!b.told) b.told = directs(b.actor);
}

/** The state an actor's body plays now (null: none, or not read: a Longshot without actors.animation). */
function bodyState(actor: Actor): string | null {
  try {
    return animation(actor)?.find((x) => x.slot === animSlots.body)?.name ?? null;
  } catch {
    return null;
  }
}

/** Whether NPC `npc`'s body, now the actor `actor` of key `key`, may be held. What it plays is kept, once, before it is
 *  first held, and asked for there and then: refused (an error or a false), its body is left to the game, said once. The
 *  name may come to mean another actor while a scene plays (the character made again, another one nearer, the mod telling
 *  another): the one held till then is given back, and the new one's own state kept.
 *  A `fallen` one (the enemy whose death the scene plays) is held as it is and nothing asked of it after: its own state
 *  is its death. */
function holdFrom(
  before: Before,
  npc: string,
  { actor, key, fallen }: { readonly actor: Actor; readonly key: string; readonly fallen?: boolean },
  say: (line: string) => void,
): boolean {
  const known = before.get(npc);
  if (known?.key === key) return known.held;
  if (known) giveBack(before, npc, say);
  const state = fallen ? null : bodyState(actor);
  let refused: string | null = null;
  try {
    if (state && !play(actor, animSlots.body, state)) refused = "play answers false";
  } catch (e) {
    refused = String(e);
  }
  if (refused)
    say(`${npc}'s body is left to the game: its own ${state} could not be asked for again after (${refused})`);
  before.set(npc, { actor, key, state, held: !refused, told: directs(actor) });
  return !refused;
}

/** NPC `npc`'s body given back (its rules cleared already): the state it played before asked for again. */
function giveBack(before: Before, npc: string, say: (line: string) => void): void {
  const was = before.get(npc);
  before.delete(npc);
  if (was?.told) letGo(was.actor);
  if (!was?.held || !was.state) return;
  try {
    if (!play(was.actor, animSlots.body, was.state)) say(`${npc}'s own ${was.state} not played again now`);
  } catch (e) {
    say(`${npc}'s own ${was.state}: ${String(e)}`);
  }
}

/** Link asked to a place, and the game did not take it. */
const notPut = (at: Vec3): string =>
  `Link not put at his place (${[at.x, at.y, at.z].map((n) => n.toFixed(1)).join(" ")})`;

/** Whether "Link not turned" was said: the game turns Link itself, so every play would say it again. */
let notTurnedSaid = false;

/** Link's actor turned to `yaw` (degrees, 0 facing +z); not turned, said once a run. */
function turnLink(link: Actor, yaw: number, say: (line: string) => void): void {
  if (setRotation(link, { yaw, pitch: 0, roll: 0 }) || notTurnedSaid) return;
  notTurnedSaid = true;
  say("Link not turned (the game turns him itself; said once)");
}

// ---- the skip ----

/** What a pad filter sees (`longshot/input`'s `pad.intercept`): the buttons held, and the cancel that keeps them
 *  from the game. */
type PadFrame = { readonly buttons: { readonly [button: string]: unknown }; cancel(): void };
/** The longest the skip's press is kept from the game, in frames. */
const UP_MAX = 120;

/** After a skip by the player: the game reads no controller until every button is up (at most `UP_MAX` frames), so
 *  the press that skipped (Plus, held a few frames) does nothing after the scene, as the game's own skip takes it:
 *  without it, the pause menu opens on the same press. */
function holdUntilUp(intercept: (filter: (frame: PadFrame) => void) => { off(): void }): void {
  let frames = 0;
  const h = intercept((d) => {
    if (++frames <= UP_MAX && Object.values(d.buttons).some((b) => b === true)) d.cancel();
    else h.off();
  });
}

// ---- a cinematic played ----

type CinematicHooks = {
  /** Where the origin is in the game (metres) and which way it faces (degrees about y, 0 facing +z). */
  readonly origin: { readonly at: Vec3; readonly face: number };
  /** A file of the cinematic's folder, as the playing mod reads it (`scenes/altar-kindled/strike.wav`). */
  readonly file: (name: string) => string;
  /** Link's actor, if the game lists him. */
  readonly link: () => Actor | undefined;
  /** An item's mesh (its file, as the playing mod reads it), for a prop. */
  readonly meshOf: (item: string) => string | undefined;
  /** A flag set by the timeline. */
  readonly setFlag: (name: string) => void;
  /** An NPC the playing mod knows: one the mod says, or (`fallen`) the enemy whose death it plays,
   *  by its actor's name; its actor and its key (the actors' list's), if it is there. Any other of the game's own is
   *  found by the player itself (its actor's name, the nearest to the origin). */
  readonly npc?: (id: string) => { readonly actor: Actor; readonly key: string; readonly fallen?: boolean } | undefined;
  /** An item's look on Link staged (hidden, its effects scaled over `over` seconds); given back at the end. */
  readonly stageLook?: (item: string, want: { hidden?: boolean; effects?: number; over?: number }) => void;
  readonly log: (line: string) => void;
  /** Skipped: only what stays after it (Link's place, its flags, its looks given back), in its first frames. */
  readonly skip?: boolean;
};

type CinePlaying = {
  /** Plays `dt` seconds more; false once it is over (then stopped). */
  frame(dt: number): boolean;
  /** Stops it: the camera given back, everything it drew taken away, Link's body and the looks given back; before its
   *  end, its sounds still heard stopped too. */
  stop(): void;
  /** Skipped from here (the player's skip): the next frame ends it as it would have ended, its events not yet done
   *  (all but its sounds) done in their order. */
  skip(): void;
};

type Shape = ReturnType<typeof gfx.world.billboard>;
type Model = ReturnType<typeof gfx.world.model>;
type M = readonly number[];
type Bone = {
  readonly alias: string | null;
  readonly parent: number;
  readonly rotation: { yaw: number; pitch: number; roll: number };
  readonly translation: Vec3;
};

const RAD = Math.PI / 180;
/** How far (a fraction) a picture's size may move before its billboard is made again at its new size. */
const SIZE_STEP = 0.12;
/** At most this many billboards made in a frame (each made costs the API's time): the rest wait a frame, standing as
 *  they were. */
const MAKES = 2;
/** Metres Link is lifted to be put at his place over a step. */
const LIFT = 0.6;
/** Link's pose read every this many frames at most (each read costs 1 to 3 ms). */
const POSE_EVERY = 3;
/** A sprite's alpha set in this many steps. */
const ALPHA_STEPS = 8;

function mul(a: M, b: M): number[] {
  const out: number[] = [];
  for (let r = 0; r < 3; r++)
    for (let c = 0; c < 3; c++) out.push(a[r * 3] * b[c] + a[r * 3 + 1] * b[3 + c] + a[r * 3 + 2] * b[6 + c]);
  return out;
}
const ry = (d: number): M => [
  Math.cos(d * RAD),
  0,
  Math.sin(d * RAD),
  0,
  1,
  0,
  -Math.sin(d * RAD),
  0,
  Math.cos(d * RAD),
];
const rx = (d: number): M => [
  1,
  0,
  0,
  0,
  Math.cos(d * RAD),
  -Math.sin(d * RAD),
  0,
  Math.sin(d * RAD),
  Math.cos(d * RAD),
];
const rz = (d: number): M => [
  Math.cos(d * RAD),
  -Math.sin(d * RAD),
  0,
  Math.sin(d * RAD),
  Math.cos(d * RAD),
  0,
  0,
  0,
  1,
];
/** The game's yaw, pitch and roll as a matrix (R = Ry(yaw) Rx(-pitch) Rz(roll)), and back. */
const matrixOf = (r: { yaw: number; pitch: number; roll: number }): M => mul(mul(ry(r.yaw), rx(-r.pitch)), rz(r.roll));
function anglesOf(m: M): { yaw: number; pitch: number; roll: number } {
  const s = Math.max(-1, Math.min(1, m[5]));
  if (Math.abs(s) > 0.99999) return { yaw: Math.atan2(-m[6], m[0]) / RAD, pitch: Math.asin(s) / RAD, roll: 0 };
  return { yaw: Math.atan2(m[2], m[8]) / RAD, pitch: Math.asin(s) / RAD, roll: Math.atan2(m[3], m[4]) / RAD };
}
/** A unit quaternion (x y z w) as a matrix. */
function quatMatrix(x: number, y: number, z: number, w: number): M {
  return [
    1 - 2 * (y * y + z * z),
    2 * (x * y - z * w),
    2 * (x * z + y * w),
    2 * (x * y + z * w),
    1 - 2 * (x * x + z * z),
    2 * (y * z - x * w),
    2 * (x * z - y * w),
    2 * (y * z + x * w),
    1 - 2 * (x * x + y * y),
  ];
}
const apply = (m: M, v: Vec3): Vec3 => ({
  x: m[0] * v.x + m[1] * v.y + m[2] * v.z,
  y: m[3] * v.x + m[4] * v.y + m[5] * v.z,
  z: m[6] * v.x + m[7] * v.y + m[8] * v.z,
});
const add = (a: Vec3, b: Vec3): Vec3 => ({ x: a.x + b.x, y: a.y + b.y, z: a.z + b.z });

/** The point `along` (metres, in the bone's axes) of Link's bone named `alias`, in his own space (his feet). */
function onBone(bones: readonly Bone[], alias: string, along: Vec3): Vec3 | undefined {
  let i = bones.findIndex((b) => b.alias === alias);
  if (i < 0) return undefined;
  const chain: Bone[] = [];
  for (let n = 0; i >= 0 && n < bones.length; n++, i = bones[i].parent) chain.unshift(bones[i]);
  let m: M = [1, 0, 0, 0, 1, 0, 0, 0, 1];
  let t: Vec3 = { x: 0, y: 0, z: 0 };
  for (const b of chain) {
    t = add(t, apply(m, b.translation));
    m = mul(m, matrixOf(b.rotation));
  }
  return add(t, apply(m, along));
}

/** A track's values at `t` seconds (its time left out: `[0]` is the first value), mixed in a line between the two keys
 *  around it; before the first and after the last, that key's. */
function sample<T extends readonly number[]>(frames: readonly T[], t: number): number[] {
  let lo = 0;
  let hi = frames.length - 1;
  if (t >= frames[hi][0]) return frames[hi].slice(1);
  if (t <= frames[0][0]) return frames[0].slice(1);
  while (hi - lo > 1) {
    const mid = (lo + hi) >> 1;
    if (frames[mid][0] <= t) lo = mid;
    else hi = mid;
  }
  const a = frames[lo];
  const b = frames[hi];
  const k = (t - a[0]) / (b[0] - a[0]);
  const out: number[] = [];
  for (let n = 1; n < a.length; n++) out.push(a[n] + (b[n] - a[n]) * k);
  return out;
}

/** The sounds loaded, by their file as the playing mod reads it: loaded once for every play of every cinematic, and kept
 *  (a mod may hold 64 sounds: one loaded again at each play would use them up, and the cinematics after go silent;
 *  released at a play's end, its sounds still ringing would be cut). */
const loaded = new Map<string, ReturnType<typeof audio.load>>();
function soundOf(path: string): ReturnType<typeof audio.load> {
  let s = loaded.get(path);
  if (!s) loaded.set(path, (s = audio.load(path)));
  return s;
}
/** Every sound let go, which ends its voices and needs no permission: loaded again at its next play. */
function dropSounds(): void {
  for (const s of loaded.values()) s.release();
  loaded.clear();
}

/** How far from a cinematic's origin a character of the game's it names is looked for, in metres. */
const NPC_NEAR = 60;

/** A model read (`gfx.model`'s), as readProps holds it. */
type ReadModel = { release(): void };

/** Props' meshes read at once, at most: Longshot reads 4 of a mod's models at once (LimitError past that), and the
 *  mod that plays the cinematic may be reading its own. */
const PROP_READS = 2;

/** The props' meshes read (`read`), PROP_READS at a time, each drawn by `draw` (its index, its model) while `live()`,
 *  then its model let go (the shape drawn holds the mesh until it is released; a model read once the cinematic has
 *  stopped is let go undrawn); a fault told to `log`. Once not live, no more is read. */
function readProps<M extends ReadModel>(
  meshes: readonly (string | undefined)[],
  read: (mesh: string) => Promise<M>,
  draw: (k: number, m: M) => void,
  live: () => boolean,
  log: (k: number, e: unknown) => void,
): void {
  let next = 0;
  let reading = 0;
  const more = (): void => {
    while (reading < PROP_READS && next < meshes.length && live()) {
      const k = next++;
      const mesh = meshes[k];
      if (!mesh) continue;
      reading++;
      // (asked inside the chain: a read refused at the call, as Longshot does with four models being read already, is
      // told as any other fault, and the props after it are still read)
      Promise.resolve()
        .then(() => read(mesh))
        .then((m) => {
          try {
            if (live()) draw(k, m);
          } finally {
            m.release();
          }
        })
        .catch((e: unknown) => log(k, e))
        .finally(() => {
          reading--;
          more();
        });
    }
  };
  more();
}

/** A cinematic started: the camera taken now; each `frame` plays on. A start that fails gives the camera back. */
function playCinematic(c: Cinematic, hooks: CinematicHooks): CinePlaying {
  // (skipped: the game's camera stays)
  const view = hooks.skip === true ? null : camera.override();
  try {
    return playOn(c, hooks, view);
  } catch (e) {
    try {
      view?.release();
    } catch {
      // (given back already)
    }
    throw e;
  }
}

function playOn(c: Cinematic, hooks: CinematicHooks, view: CameraOverride | null): CinePlaying {
  const turn = ry(hooks.origin.face);
  /** A point around the origin, in the game. */
  const here = (p: readonly number[]): Vec3 => add(hooks.origin.at, apply(turn, { x: p[0], y: p[1], z: p[2] }));
  let skipping = hooks.skip === true;
  let t = 0;
  let next = 0;
  /** The bodies held (Link's, and each NPC's by its key, as the cinematic names it), as last handed to the game. */
  let linkHeld = false;
  const npcsHeld = new Map<string, string>();
  /** What each held NPC's body played before the cinematic held it, asked of it again as it is given back. */
  const npcsBefore: Before = new Map();
  let ruled = "[]";
  let over = false;
  const looks = new Set<string>();
  const voices: ReturnType<typeof audio.play>[] = [];

  // (the props: each drawn once its mesh is read)
  const shown = skipping ? [] : c.props;
  const props: { shape: Model | null; frames: Cinematic["props"][number]["frames"] }[] = shown.map((p) => ({
    shape: null,
    frames: p.frames,
  }));
  // (the pictures: each emitter's billboards, placed each frame; a billboard's size is its own once made, so one is
  // made again at its new size when that has changed by more than SIZE_STEP, and none stands while its size is 0)
  // (Link looked for only by a cinematic that uses him: finding him needs actors.read)
  const link0 = c.link || c.fx.some((f) => f.bone) ? hooks.link() : undefined;
  type Sprite = {
    shape: Shape | null;
    made: number;
    off: Vec3;
    k: number;
    phase: number;
    alpha: number;
    styled: Shape | null;
  };
  const fx = (skipping ? [] : c.fx).map((x) => ({
    x,
    sprites: Array.from({ length: x.count }, (_, k): Sprite => {
      const a = k * 2.39996;
      const d = x.spread * Math.sqrt((k + 0.5) / x.count);
      return {
        shape: null,
        made: 0,
        off: { x: Math.cos(a) * d, y: (((k * 37) % 11) / 11) * x.spread * 0.3, z: Math.sin(a) * d },
        k: (k + 0.5) / x.count,
        phase: (k * 0.618) % 1,
        alpha: -1,
        styled: null,
      };
    }),
  }));
  let makes = 0;
  let bones: readonly Bone[] | null | undefined;
  let poseAge = 0;
  /** The sprite's billboard at `size` metres high, standing at `at`: made again when its size has moved enough. */
  const sized = (x: (typeof fx)[number]["x"], g: Sprite, size: number, at: Vec3): Shape | null => {
    if (size < 0.02) {
      g.shape?.release();
      g.shape = null;
      return null;
    }
    if ((!g.shape || Math.abs(size - g.made) / g.made > SIZE_STEP) && makes < MAKES) {
      makes++;
      g.shape?.release();
      g.shape = gfx.world.billboard(at, { image: hooks.file(x.image), size, occlude: "hide" });
      if (x.bone && link0) g.shape.follow(link0);
      g.made = size;
    } else g.shape?.moveTo(at);
    return g.shape;
  };

  // (Link put where the cinematic starts him, in its first frames. setPosition moves his character controller, which a
  // step's edge stops (the altar's dais): so he is lifted first, then moved across above the ground and let down)
  const mark = c.link ? here(c.link.at) : null;
  let put = 0;
  let putFrames = 0;
  if (mark && link0) {
    const now = actorList({ type: "Player", limit: 1 })[0]?.position;
    // (his whole way, up and down too: a mark straight above or below him moves him as well)
    if (now && Math.hypot(now.x - mark.x, now.y - mark.y, now.z - mark.z) > 0.15) {
      if (setPosition(link0, { x: now.x, y: Math.max(now.y, mark.y) + LIFT, z: now.z })) put = 1;
      else hooks.log(notPut(mark));
    }
    turnLink(link0, hooks.origin.face + c.link!.face, hooks.log);
  }
  /** One frame of putting Link: lifted (a frame later), then across, then let down; false once done. */
  const putting = (): boolean => {
    if (put === 0 || !mark || !link0) return false;
    putFrames++;
    if (put === 1 && putFrames >= 4) {
      if (!setPosition(link0, { x: mark.x, y: mark.y + LIFT / 2, z: mark.z })) hooks.log(notPut(mark));
      put = 2;
    } else if (put === 2 && putFrames >= 8) {
      // (put again on his mark a few frames: the move across left him its speed, and he would slide on)
      setPosition(link0, mark);
      if (putFrames >= 18) put = 0;
    }
    return put !== 0;
  };

  /** The game's own plays of the held bodies cancelled (Link's, the NPCs'), or every body given back: a set of the
   *  module's own, beside the mod's rules (RULES). */
  const rule = () => {
    const rules = [
      ...(linkHeld ? [{ type: "Player", slot: animSlots.body, cancel: true }] : []),
      ...[...npcsHeld.values()].map((key) => ({ key, slot: animSlots.body, cancel: true })),
    ];
    const now = JSON.stringify(rules);
    if (now === ruled) return;
    try {
      if (rules.length) setAnimationRules(rules, { set: RULES });
      else clearAnimationRules({ set: RULES });
      ruled = now;
    } catch (e) {
      hooks.log(`the bodies ${rules.length ? "not held" : "not given back"}: ${String(e)}`);
    }
  };

  /** NPC `npc`'s body given back (its rules cleared already): the state it played before the cinematic asked for again. */
  const back = (npc: string) => giveBack(npcsBefore, npc, (line) => hooks.log(`${line}`));

  /** An NPC the cinematic names: one the mod says (`hooks.npc`), or one of the game's own by its
   *  actor's name, the nearest to the origin within NPC_NEAR metres. */
  const npcOf = (who: string): { actor: Actor; key: string; fallen?: boolean } | undefined => {
    const known = hooks.npc?.(who);
    if (known || !/^[A-Z]/.test(who)) return known;
    const found = actorList({
      file: who,
      near: { position: hooks.origin.at, within: NPC_NEAR },
      nearest: true,
      limit: 1,
    })[0];
    return found ? { actor: found.actor, key: found.key } : undefined;
  };

  const fire = (e: CineEvent) => {
    if ("sound" in e) {
      try {
        const s = soundOf(hooks.file(e.sound));
        voices.push(
          e.at
            ? audio.playAt(s, here(e.at as Vec), { volume: e.volume, near: 4, far: 60 })
            : audio.play(s, { volume: e.volume }),
        );
      } catch (err) {
        // (a sound not loaded, or its play refused (a mod's 32 voices at once): said, the cinematic plays on)
        hooks.log(`the sound ${e.sound}: ${String(err)}`);
      }
    } else if ("set" in e) {
      hooks.setFlag(e.set);
      hooks.log(`${e.set} set`);
    } else if ("play" in e && e.npc !== undefined) {
      if (!e.play) {
        npcsHeld.delete(e.npc);
        rule();
        return back(e.npc);
      }
      const n = npcOf(e.npc);
      if (!n) return hooks.log(`${e.npc} is not here: its ${e.play} not played`);
      // (what it played before: read once, as it is first held)
      // (another actor by this name now: the one held till then let go first, holdFrom gives it back)
      if (npcsHeld.has(e.npc) && npcsHeld.get(e.npc) !== n.key) {
        npcsHeld.delete(e.npc);
        rule();
      }
      if (!holdFrom(npcsBefore, e.npc, n, (line) => hooks.log(`${line}`))) return;
      npcsHeld.set(e.npc, n.key);
      rule();
      try {
        if (!play(n.actor, animSlots.body, e.play)) hooks.log(`${e.npc}'s ${e.play} not played now`);
      } catch (err) {
        hooks.log(`${e.npc}'s ${e.play}: ${String(err)}`);
      }
    } else if ("play" in e) {
      const l = hooks.link();
      linkHeld = e.play !== null;
      rule();
      if (!e.play) return;
      try {
        if (l && !play(l, animSlots.body, e.play)) hooks.log(`Link's ${e.play} not played now`);
      } catch (err) {
        hooks.log(`Link's ${e.play}: ${String(err)}`);
      }
    } else if (hooks.stageLook) {
      looks.add(e.look);
      hooks.stageLook(e.look, {
        ...(e.hidden !== undefined ? { hidden: e.hidden } : {}),
        ...(e.effects !== undefined ? { effects: e.effects } : {}),
        over: e.over ?? 0,
      });
    }
  };

  /** Its sounds still heard cut off (skipped, or stopped before its end). */
  const hush = () => {
    try {
      for (const v of voices) v.stop();
    } catch {
      // (`audio` taken back: a voice's `stop` needs it, the release of its sound does not)
      dropSounds();
    }
    voices.length = 0;
  };

  const stop = () => {
    if (over) return;
    over = true;
    try {
      view?.release();
    } catch {
      // (given back already)
    }
    for (const p of props) p.shape?.release();
    for (const f of fx) for (const s of f.sprites) s.shape?.release();
    linkHeld = false;
    npcsHeld.clear();
    rule();
    for (const npc of [...npcsBefore.keys()]) back(npc);
    for (const item of looks) hooks.stageLook?.(item, { hidden: false, effects: 1, over: 0.5 });
  };

  const draw = () => {
    if (!view) return;
    makes = 0;
    const cam = sample(c.camera, t);
    view.setPosition(here(cam));
    view.setTarget(here(cam.slice(3, 6)));
    view.setFov(cam[6]);
    for (const p of props) {
      if (!p.shape) continue;
      const s = sample(p.frames, t);
      const q = Math.hypot(s[3], s[4], s[5], s[6]) || 1;
      p.shape.moveTo(here(s));
      p.shape.setRotation(anglesOf(mul(turn, quatMatrix(s[3] / q, s[4] / q, s[5] / q, s[6] / q))));
      p.shape.setScale(Math.max(0.001, s[7]));
    }
    // (Link's pose: read at most every POSE_EVERY frames, the sprites following him meanwhile)
    poseAge++;
    for (const { x, sprites } of fx) {
      const s = sample(x.frames, t);
      const size = s[3];
      // (an emitter showing nothing: its sprites taken away once, and no work for it)
      if (size < 0.02) {
        for (const g of sprites)
          if (g.shape) {
            g.shape.release();
            g.shape = null;
          }
        continue;
      }
      for (const g of sprites) {
        const life = x.rise > 0 ? (t / x.life + g.phase) % 1 : 0;
        const flick = 1 + 0.12 * Math.sin(t * 17 + g.phase * 40) + 0.06 * Math.sin(t * 37 + g.phase * 13);
        // (a sprite's size is its track's: made again only when that moves; a rising one fades by its alpha)
        const want = size;
        let at: Vec3 | undefined;
        if (x.bone) {
          if (bones === undefined || poseAge >= POSE_EVERY) {
            poseAge = 0;
            const l = hooks.link();
            bones = l ? ((pose(l) as readonly Bone[] | null) ?? null) : null;
          }
          const along = x.along ?? [0, 0, 0.5];
          const len = Math.hypot(...along) || 1;
          const k = g.k + (x.rise * x.life * life) / len;
          at = bones
            ? onBone(bones, x.bone, {
                x: along[0] * k + g.off.x * 0.3,
                y: along[1] * k + g.off.y * 0.3,
                z: along[2] * k + g.off.z * 0.3,
              })
            : undefined;
        } else {
          const up = x.rise * x.life * life;
          at = here([s[0] + g.off.x * (1 + life), s[1] + g.off.y + up, s[2] + g.off.z * (1 + life)]);
        }
        const shape = at ? sized(x, g, want, at) : null;
        // (flickering by its alpha; a rising one fading as it goes)
        const alpha = Math.max(
          0,
          Math.min(
            1,
            (x.rise > 0 ? Math.min(1, 2.5 * (1 - life)) * (1 - 0.5 * life) : 1) * (0.85 + (0.15 * (flick - 1)) / 0.18),
          ),
        );
        // (its alpha set only when it has moved by a step: each call is the API's time)
        const step = Math.round(alpha * ALPHA_STEPS);
        if (shape && (step !== g.alpha || shape !== g.styled)) {
          g.alpha = step;
          g.styled = shape;
          shape.setStyle({
            color: `#ffffff${Math.round((255 * step) / ALPHA_STEPS)
              .toString(16)
              .padStart(2, "0")}`,
          });
        }
      }
    }
  };

  // (its sounds, each loaded once before it plays: one a frame, the timeline held at its start until all are, as a
  // load costs the API a few milliseconds)
  const toLoad = skipping ? [] : [...new Set(c.events.flatMap((e) => ("sound" in e ? [e.sound] : [])))];
  // (the props' meshes last: nothing after this can fail, and a start that failed before it has none being read, to be
  // drawn once the cinematic is gone)
  const meshes = shown.map((p) => {
    const mesh = hooks.meshOf(p.item);
    if (!mesh) hooks.log(`the prop ${p.item} has no mesh`);
    return mesh;
  });
  readProps(
    meshes,
    (mesh) => gfx.model(mesh),
    (k, m) => {
      props[k].shape = gfx.world.model(m, hooks.origin.at, { scale: 0.001, occlude: "hide" });
    },
    () => !over,
    (k, e) => hooks.log(`the prop ${shown[k].item}'s mesh ${meshes[k]}: ${String(e)}`),
  );
  return {
    frame(dt: number): boolean {
      tellHeld(npcsBefore);
      if (over) return false;
      if (skipping) {
        // (Link put as at its start, then every event not yet done but its sounds done in its order, and ended as
        // at its end)
        if (putting()) return true;
        // (each event may end it: a flag set, and the mod that hears of it stops the run. Nothing is done after)
        for (const e of c.events.slice(next)) if (!over && !("sound" in e)) fire(e);
        next = c.events.length;
        t = c.length;
        stop();
        return false;
      }
      // (its first frames: Link put, its sounds loaded, the timeline held at its start meanwhile)
      const name = toLoad.shift();
      if (name !== undefined) {
        try {
          soundOf(hooks.file(name));
        } catch (err) {
          hooks.log(`the sound ${name}: ${String(err)}`);
        }
      }
      if (putting() || toLoad.length > 0) {
        draw();
        return true;
      }
      t += dt;
      while (!over && next < c.events.length && c.events[next].t <= t) fire(c.events[next++]);
      if (over) return false;
      if (t >= c.length) {
        stop();
        return false;
      }
      draw();
      return true;
    },
    // (stopped from outside, before its end: a map loading, the game out of play. Its sounds stop with it; at its own
    //  end they ring out)
    stop() {
      if (!over) hush();
      stop();
    },
    skip() {
      if (over || skipping) return;
      skipping = true;
      hush();
    },
  };
}

// ---- the scenes and what they were added with ----

/** What each scene was added with, by the scene read, and by the scene as it plays in a place. */
const known = new WeakMap<Scene, Known>();
const optionsOf = (s: Scene): SceneOptions => known.get(s)?.options ?? {};
const isKept = (s: Scene): boolean => known.get(s)?.kept === true;
const cinematicOf = (s: Scene): Cinematic | null => known.get(s)?.cinematic ?? null;
const comesOnce = (s: Scene): boolean => s.starts !== undefined && isMoment(s.starts);
const playsAtEnemy = (s: Scene): boolean => s.around === ENEMY || s.cinematic?.origin === ENEMY;
const hidesBody = (s: Scene): boolean => s.starts !== undefined && "death" in s.starts && s.starts.hide;
/** The enemy that starts a scene, as its file names it. */
const enemyNamed = (s: Scene): string | undefined =>
  s.starts && "death" in s.starts ? s.starts.death : s.starts && "life" in s.starts ? s.starts.life : undefined;

const linkActor = (): Actor | undefined => actorList({ type: "Player", limit: 1 })[0]?.actor;
const linkAt = (): Vec3 | undefined => player.state()?.position ?? undefined;

/** Who a name of the file's means: what the mod's `actor` option says (an actor's key), else a character of the game's by
 *  its actor's name, the nearest to Link. */
function npcOf(name: string, scene: Scene): { readonly actor: Actor; readonly key: string } | undefined {
  const key = optionsOf(scene).actor?.(name);
  if (key) return actorList({ key })[0];
  const at = /^[A-Z]/.test(name) ? linkAt() : undefined;
  return at && actorList({ file: name, near: { position: at, within: NPC_NEAR }, nearest: true, limit: 1 })[0];
}

/** A prop's mesh: what the mod's `mesh` option says, else `<item>.glb` beside the cinematic. */
function meshOf(scene: Scene, item: string): string | undefined {
  const own = optionsOf(scene).mesh?.(item);
  if (own) return own;
  const c = scene.cinematic!.file;
  const file = `${c.slice(0, c.lastIndexOf("/") + 1)}${item}.glb`;
  return files.exists(file) ? file : undefined;
}

/** A line said once a run: a mistake met again at each look for a scene. */
const saidOnce = new Set<string>();
function mistake(line: string, say: (line: string) => void = log.error): void {
  if (saidOnce.has(line)) return;
  saidOnce.add(line);
  say(line);
}

/** Each mod's list of places as it was last read. */
const placesRead = new WeakMap<object, { readonly of: string; readonly read: readonly Place[] }>();
/** The lists read in the look under way, each asked for once in it; null out of one. */
let placesNow: Map<object, readonly Place[]> | null = null;
/** A look at the scenes: each list of places read once in it, however many scenes ask. */
function oneLook<T>(look: () => T): T {
  if (placesNow) return look();
  placesNow = new Map();
  try {
    return look();
  } finally {
    placesNow = null;
  }
}
/** The places a scene's mod lays in the game's maps now (they may come late: a scene of one not told yet waits). */
function placesOf(s: Scene): readonly Place[] {
  const given = optionsOf(s).places;
  if (!given) return [];
  let read = placesNow?.get(given);
  if (!read) placesNow?.set(given, (read = readPlaces(given)));
  return read ?? readPlaces(given);
}
function readPlaces(given: NonNullable<SceneOptions["places"]>): readonly Place[] {
  let list: readonly unknown[] | undefined;
  try {
    list = typeof given === "function" ? given() : given;
  } catch (e) {
    // (the mod's own function: none told, so a scene of a place waits, and the others play on)
    mistake(`places: ${String(e)}`);
  }
  if (!list?.length) return [];
  // (the last list alone kept: a place that moves gives another at each look)
  const of = JSON.stringify(list);
  let last = placesRead.get(given);
  if (last?.of !== of) {
    const told: { where: string; place: Place }[] = [];
    list.forEach((p, i) => {
      try {
        told.push({ where: `places[${i}]`, place: readPlace(`places[${i}]`, p as Json) });
      } catch (e) {
        log.error(e instanceof Error ? e.message : String(e));
      }
    });
    last = { of, read: placesApart(told, (why) => log.error(why)) };
    placesRead.set(given, last);
  }
  return last.read;
}

/** A map the mod made with `map()`, as a scene names it (`:Hollow`): the game's name of it ends with that id. */
const ownMap = (map: string, now: string): boolean => /^[A-Z][0-9a-f]{8}_/.test(now) && now.slice(10) === map.slice(1);

/** Whether Link is in a scene's map: in its place, for a scene of a place; in a place, he is not in its game map. */
function isHere(s: Scene): boolean {
  if (s.map === undefined) return true;
  const now = gameState().map ?? undefined;
  if (!now) return false;
  const places = placesOf(s);
  const place = places.length ? placeAt(places, now, linkAt()) : undefined;
  if (place) return s.map === place.id;
  return s.map.startsWith(":") ? ownMap(s.map, now) : s.map === now;
}

/** Whether the game map Link is in is a scene's, or the one its place lies in, wherever he stands there: asked of a run's
 *  later scenes, as the one before may have put him out of the place. */
function inGameMap(s: Scene): boolean {
  if (s.map === undefined) return true;
  const now = gameState().map ?? undefined;
  if (!now) return false;
  const place = placesOf(s).find((p) => p.id === s.map);
  if (place) return place.map === now;
  return s.map.startsWith(":") ? ownMap(s.map, now) : s.map === now;
}

/** A scene as it plays: one of a place moved to where the place lies (one each, while the place stays as it is). */
const moved = new WeakMap<Scene, { readonly place: Place; readonly scene: Scene }>();
function asPlayed(k: Known): Scene {
  const place = placesOf(k.scene).find((p) => p.id === k.scene.map);
  if (!place) {
    if (k.scene.map !== undefined && namesPlace(k.scene.map))
      mistake(`${k.scene.id} waits: your "places" have no "${k.scene.map}" now`, log.info);
    return k.scene;
  }
  let m = moved.get(k.scene);
  if (m?.place !== place) {
    m = { place, scene: placedScene(k.scene, place) };
    moved.set(k.scene, m);
    known.set(m.scene, k);
  }
  return m.scene;
}

/** Whether the mod could take the camera and the controller now, asked without a refusal's line in the log. */
const claimsFree = (): boolean => heldBy() === null;
/** The other mod that holds one of them, and which; null when none does. */
function heldBy(): { readonly mod: string; readonly claim: string } | null {
  for (const claim of CLAIMS) {
    const mod = claimant(claim);
    if (mod !== null && mod !== thisMod) return { mod, claim };
  }
  return null;
}

// ---- flags ----
//
// A flag of a scene's own (`:id`) is the mod's: kept in its save store under KEY, or where its `flags` option says. Any
// other name is read from the game's flags; no scene writes those. An own flag that ends one of the game's cutscenes
// (`ends`) has a content flag standing for it in the game's flow. The game keeps that one until it quits, the same in
// every playthrough, so it is set with the own flag and made to follow it in play, whoever sets it (a quest, a talk, a
// playthrough come in). The game takes a flag's write in play alone: one refused is written again at each frame until it
// is taken.

const KEY = "longshot/cinematics:flags";
/** The content flags that stand for an own flag: whose scene's, and which. */
const standIns = new Map<string, { readonly scene: Scene; readonly own: string }>();
const pending = new Map<string, number>();
let retrying: Subscription | null = null;

/** Whether the game took it, or never will: `state.write` taken back by the player is said, and not asked again. */
function setStandIn(content: string, value: number): boolean {
  try {
    return game.flags.set(`:${content}`, value);
  } catch (e) {
    mistake(`:${content} not set: ${String(e)}`);
    return true;
  }
}

function writeStandIn(content: string, value: number): void {
  if (setStandIn(content, value)) {
    pending.delete(content);
    return;
  }
  pending.set(content, value);
  retrying ??= update.on(() => {
    for (const [c, n] of [...pending]) if (setStandIn(c, n)) pending.delete(c);
    if (pending.size > 0) return;
    retrying?.off();
    retrying = null;
  });
}

/** Each stand-in as its own flag is now. */
function followOwnFlags(): void {
  for (const [content, { scene, own }] of standIns) {
    try {
      if (!flagsReady(scene)) continue;
      const value = getFlag(scene, `:${own}`) !== 0 ? 1 : 0;
      if ((pending.get(content) ?? Number(game.flags.get(`:${content}`))) !== value) writeStandIn(content, value);
    } catch (e) {
      mistake(`${scene.id}: :${own} not followed: ${String(e)}`);
    }
  }
}

/** What the save has under `key`, by its ids: its own ones alone (":constructor" is a flag's name like another), and
 *  nothing when it is no table of them. */
function keptIn<T>(key: string): { readonly [id: string]: T } {
  const kept = save.get(key);
  const table = kept !== null && typeof kept === "object" && !Array.isArray(kept) ? kept : {};
  return { __proto__: null, ...table } as unknown as { readonly [id: string]: T };
}
const ownFlags = () => keptIn<number>(KEY);

/** Whether a scene's flags can be read: its mod's own store in play, else what its `flags` option says. */
const flagsReady = (s: Scene): boolean => optionsOf(s).flags?.ready?.() ?? true;

/** A flag's value: 0 for one not set, and for a game flag the game cannot read now. */
function getFlag(s: Scene, name: string): number {
  if (name.startsWith(":")) {
    const id = name.slice(1);
    return Number(optionsOf(s).flags?.get(id) ?? ownFlags()[id] ?? 0);
  }
  try {
    return Number(game.flags.get(name));
  } catch (e) {
    // (a name the game does not have is the author's to hear of: such a scene never plays)
    if (e instanceof UnknownNameError) {
      mistake(`${s.id}: the game has no flag ${name}`);
      // (nor the game's cutscenes skipped for it: a scene added at the mod's start hears of its flags only later)
      const k = known.get(s);
      if (k) {
        k.never = true;
        playAgain(k);
      }
    }
    return 0;
  }
}

/** One of the scene's own flags set (its id, without ":"). Not set (the mod's own `flags` threw, `storage` taken back by
 *  the player), it is said, and the scene goes on to its end: what it holds must be given back whatever happens here. */
function setFlag(s: Scene, id: string, value: number): void {
  const flags = optionsOf(s).flags;
  try {
    if (flags) flags.set(id, value);
    else save.set(KEY, { ...ownFlags(), [id]: value });
  } catch (e) {
    log.error(`${s.id}: :${id} not set: ${String(e)}`);
  }
  try {
    for (const [content, x] of standIns) if (x.own === id) writeStandIn(content, value !== 0 ? 1 : 0);
  } catch (e) {
    // (`state.read` taken back: asked again as the scenes look at their flags, once it is given again)
    mistake(`${s.id}: :${id} not followed: ${String(e)}`);
  }
}

/** The scenes whose death (hit, item...) has come and which have not ended: what came, by their id. It does not come
 *  again, so a save made before they end must know: loaded, it has each of them end as if skipped. Kept with the
 *  playthrough, so an older save knows nothing of them. (A hit's enemy may be whole again after a load, and hit again.
 *  Its scene ends all the same: that enemy may as well be dead by then, and the scene's flags never set.) */
const WAITING = "longshot/cinematics:waiting";
/** What starts a scene that comes once, and in which map, as a save names it: a scene of the same id with another start,
 *  or the same in another map, is another one, whose own start is still to come. Its `while` and `near` are left out:
 *  they say when a start counts, and it did. A mod that narrows them later would else leave a player whose boss is dead
 *  with a scene that never comes and flags never set. */
const startOf = ({ map, starts }: Scene): string =>
  Object.entries({ map, ...starts })
    .filter(([key]) => key !== "hide")
    .map(([key, value]) => `${key} ${String(value)}`)
    .join(", ");
const waitingNow = () => (permissions.has("storage") ? keptIn<string>(WAITING) : {});
function setWaiting(s: Scene, on: boolean): void {
  // (one that leaves no flag has nothing to lose; it may be told of all the same, by a save older than that)
  if (on && !flagsLeft(s, cinematicOf(s)).length) return;
  try {
    const { [s.id]: was, ...rest } = waitingNow();
    const now = on ? startOf(s) : undefined;
    if (was !== now) save.set(WAITING, now === undefined ? rest : { ...rest, [s.id]: now });
  } catch (e) {
    log.error(`${s.id}: ${on ? "a save made before it ends will not know of it" : "still waited for"}: ${String(e)}`);
  }
}

// ---- the runner ----

/** Seconds between looks for a scene to start. */
const EVERY = 0.25;
/** Seconds the game plays on its own (no load, no cutscene of its own) before a scene starts: a map's arrival event,
 *  which comes a moment after its load, goes first. */
const SETTLE = 1;
/** Seconds of play between an enemy's death and its scene: a boss's own cutscene begins a moment after its death, and
 *  goes first (a body hidden before it would be missing from it, and the game takes no change of it then). */
const FALL = 0.5;

/** A scene the module knows: read, with what it was added with. */
type Known = {
  readonly scene: Scene;
  readonly cinematic: Cinematic | null;
  /** What names it in a fault: its file, or "scene <id>". */
  readonly where: string;
  readonly options: SceneOptions;
  /** The game's cutscenes it skips while it is added. */
  readonly skipped: { remove(): void }[];
  /** Still to play: not removed. */
  kept: boolean;
  /** It names a flag the game does not have: it never plays, and skips nothing. */
  never: boolean;
};
/** The game's cutscenes scene `k` skips, the game's again. */
const playAgain = (k: Known) => k.skipped.splice(0).forEach((r) => r.remove());
/** Scenes `play` runs one after another: one skip, one end. */
type Run = {
  readonly list: readonly Known[];
  /** Where they play, in place of where each says. */
  readonly at: Spot | undefined;
  i: number;
  /** The player skipped a scene of it: those after it only put Link where they would have. */
  skipped: boolean;
  readonly end: (how: SceneEnd) => void;
};

type View = { eye: Vec3; look: Vec3 };
/** What started a scene that comes once (a death, a hit, an item...): the enemy and where it was, for one that has one. */
type Moment = {
  readonly scene: Scene;
  readonly actor?: Actor;
  readonly key?: string;
  readonly place?: Spot;
  /** Its enemy died of it. */
  readonly fell?: boolean;
};
type Playing = {
  scene: Scene;
  /** The game map it began in: it ends if Link leaves that one. Its place is asked for its start alone, as a shot may put
   *  Link over the place's edge. */
  readonly map: string | null;
  /** Its shots in the map's own metres (a scene around where the enemy is: placed there). */
  shots: readonly Shot[];
  t: number;
  shot: number;
  /** The shots' camera (null when a cinematic plays: the camera is its). */
  view: CameraOverride | null;
  /** The scene's cinematic playing, if it has one. */
  cine: CinePlaying | null;
  hold: Subscription;
  from: View;
  to: View;
  /** The shot's NPC play still to be made (its actor spawned a few frames late). */
  play: { id: string; state: string } | null;
  /** The shot's NPC going somewhere: from where it stood as it was found, to `to` (the game's metres), by `end`. */
  walk: { id: string; from: Vec3 | null; to: Vec3; start: number; end: number } | null;
  /** The shot's Link still to be put and posed (the game's metres), and whether his body's plays are ruled now. */
  link: { play?: string; at?: Vec3; face?: number } | null;
  /** The rules held now (Link's body, the shot's NPC's body), as a text to tell a change. */
  ruled: string;
  /** Whether Link's body is held in the shot's pose. */
  linkHeld: boolean;
  /** The NPC whose body is held in the shot's state (its key): the game's own plays of it (its waiting) cancelled, so
   *  its run plays through the shot, not a frame. */
  npcHeld: string | null;
  /** What each NPC a shot held played before, asked of it again once it is let go (a shot without it, the scene's end). */
  before: Before;
  /** Skipped by the run, or by the player: only what stays after it. */
  skipped: boolean;
  /** The player skipped it: ended at the next frame. */
  wantSkip: boolean;
  /** Who skips it, when not the player (said once, as it is skipped). */
  skipBy?: string;
  /** Held by the pause menu: the controller given back to the game, the scene's time stopped. */
  paused: boolean;
};

const v = (p: readonly [number, number, number]): Vec3 => ({ x: p[0], y: p[1], z: p[2] });
const mix = (a: Vec3, b: Vec3, k: number): Vec3 => ({
  x: a.x + (b.x - a.x) * k,
  y: a.y + (b.y - a.y) * k,
  z: a.z + (b.z - a.z) * k,
});
/** Eased at both ends. */
const ease = (k: number): number => k * k * (3 - 2 * k);

/** The view a shot asks for, in the game's metres: its eye and look, or the shot before's. */
function viewOf(shots: readonly Shot[], shot: number): View {
  let eye: Point | undefined;
  let look: Point | undefined;
  for (let i = shot; i >= 0 && (!eye || !look); i--) {
    eye ??= shots[i].eye;
    look ??= shots[i].look;
  }
  return { eye: v(eye!), look: v(look!) };
}

/** Shot `i`'s NPC going somewhere, begun at `t`. */
function walkOf(shots: readonly Shot[], i: number, t: number): Playing["walk"] {
  const shot = shots[i];
  return shot.to && shot.npc ? { id: shot.npc.id, from: null, to: v(shot.to), start: t, end: t + shot.for } : null;
}

/** Shot `i`'s Link: where (the game's metres) and how he stands, his pose. */
function linkOf(shots: readonly Shot[], i: number): Playing["link"] {
  const l = shots[i].link;
  if (!l) return null;
  return {
    ...(l.play ? { play: l.play } : {}),
    ...(l.at ? { at: v(l.at) } : {}),
    ...(l.face !== undefined ? { face: l.face } : {}),
  };
}

/** Link's body held in the shot's pose and the shot's NPC's in its state (the game's plays of them cancelled), or
 *  given back. */
function rule(p: Playing): void {
  const rules = [
    ...(p.linkHeld ? [{ type: "Player", slot: animSlots.body, cancel: true }] : []),
    ...(p.npcHeld ? [{ key: p.npcHeld, slot: animSlots.body, cancel: true }] : []),
  ];
  const now = JSON.stringify(rules);
  if (now === p.ruled) return;
  try {
    if (rules.length && !setAnimationRules(rules, { set: RULES }))
      log.warn(`${p.scene.id}: the game has no hook for a held pose: it plays for a frame`);
    if (!rules.length) clearAnimationRules({ set: RULES });
    p.ruled = now;
  } catch (e) {
    log.warn(`${p.scene.id}: bodies ${rules.length ? "not held" : "not given back"}: ${String(e)}`);
  }
}

/** Shot `i`'s flag set as it starts, and Link's pose ruled for it, unless the scene is over (`on` false): the mod that
 *  hears of the flag may have stopped it. */
function shotStarts(p: Playing, i: number, on: () => boolean): void {
  const shot = p.scene.shots[i];
  if (shot.sets) {
    setFlag(p.scene, shot.sets, 1);
    log.info(`${p.scene.id}: ${shot.sets} set`);
    if (!on()) return;
  }
  p.linkHeld = !!shot.link?.play;
  // (a shot without an NPC held before gives its body back)
  if (!shot.npc || !p.before.has(shot.npc.id)) p.npcHeld = null;
  rule(p);
  npcsBack(p, shot.npc?.id);
}

/** The NPCs held so far given back (their rule cleared already), but `kept`: each asked for what it played before. */
function npcsBack(p: Playing, kept?: string): void {
  for (const npc of [...p.before.keys()])
    if (npc !== kept) giveBack(p.before, npc, (line) => log.warn(`${p.scene.id}: ${line}`));
}

/** Whether a scene's trigger holds now, Link at `linkAt`: its flag set (or at its value), or Link in its map; its
 *  `while` flag set; Link `near` its point. For a trigger that comes once, asked as it comes. */
function holds(x: Scene, linkAt: Vec3 | undefined): boolean {
  if (x.starts && "flag" in x.starts) {
    const f = getFlag(x, x.starts.flag);
    if (x.starts.value === undefined ? f === 0 : f < x.starts.value) return false;
  }
  if (x.while !== undefined && getFlag(x, x.while) === 0) return false;
  if (x.near) {
    if (!linkAt) return false;
    const [nx, ny, nz] = x.near.at;
    if (Math.hypot(linkAt.x - nx, linkAt.y - ny, linkAt.z - nz) > x.near.within) return false;
  }
  return true;
}

/** How long a scene plays before Debug > Skip cinematics skips it: the game's own grace for its cutscenes (750 ms). */
const AUTO_SKIP = 0.75;

function startScenes(): {
  play(run: Omit<Run, "i" | "skipped">): Run;
  stop(run: Run): void;
  forget(id: string): void;
  /** The scenes added are others now: the events that start one listened to, and no more. */
  listen(): void;
} {
  /** The scenes added, as they play now. */
  const scenes = (): readonly Scene[] => added.map(asPlayed);
  /** The runs waiting, and the one begun: one of its scenes plays. */
  const runs: Run[] = [];
  let active: Run | null = null;
  /** The scene the run begun is at, as it plays. */
  let current: Scene | null = null;
  let playing: Playing | null = null;
  let wait = 0;
  /** Seconds to the next look at the flags that end or skip the game's cutscenes: none as a map comes in, whose own
   *  cutscene may be the one. */
  let follow = 0;
  /** A scene whose flag was seen set: it starts once `after` has gone by, Link still in its map. */
  let due: { scene: Scene; in: number; said?: boolean } | null = null;
  /** Seconds the game has been in play since its last load or cutscene of its own. */
  let calm = 0;
  /** Scenes that faulted while playing: not started again this session. */
  const broken = new Set<string>();
  /** Scenes played each time that came to their end (played, or skipped): not again until their trigger has let go (a
   *  load lets it go: Link out of the map). Only an end marks one: a scene let go before it, or due and cancelled, plays
   *  again while its trigger holds. */
  const spent = new Set<string>();
  /** What came once and whose scene has not ended, by the scene's id: one a scene, those after it not counted till it
   *  ends. */
  const moments = new Map<string, Moment>();
  const ended = (scene: Scene) => {
    if (comesOnce(scene)) {
      moments.delete(scene.id);
      setWaiting(scene, false);
    } else if (!scene.once) spent.add(scene.id);
  };
  /** A scene's shots where they play: around where the enemy is, for one that says so. */
  const shotsOf = (scene: Scene): readonly Shot[] => {
    const place = scene.around ? moments.get(scene.id)?.place : undefined;
    return place ? scene.shots.map((s) => placedShot(s, place)) : scene.shots;
  };
  /** The enemy a scene is the death of, when a shot or its cinematic names it. */
  const enemyOf = (npc: string, scene: Scene): Moment | undefined =>
    npc === enemyNamed(scene) ? moments.get(scene.id) : undefined;
  /** That enemy as a body to hold: `fallen` is one whose death the scene plays, not one a hit left alive. */
  const enemyBody = (npc: string, scene: Scene) => {
    const m = enemyOf(npc, scene);
    return m?.actor ? { actor: m.actor, key: m.key!, fallen: m.fell === true } : undefined;
  };
  const bodyOf = (npc: string, scene: Scene): { actor: Actor; key: string; fallen?: boolean } | undefined =>
    enemyBody(npc, scene) ?? npcOf(npc, scene);
  /** Whether what plays now still does, asked later: the mod's own code, called as a flag of the scene's is
   *  set, may stop the run, and nothing more of it is done then. */
  const going = (): (() => boolean) => {
    const [p, run] = [playing, active];
    return () => playing === p && active === run;
  };

  const stop = (seen: boolean, gone = false) => {
    if (!playing) return;
    const p = playing;
    playing = null;
    try {
      p.view?.release();
    } catch {
      // (released already: the mod's claim taken back by the game)
    }
    try {
      p.cine?.stop();
    } catch (e) {
      log.warn(`${p.scene.id}: its cinematic's end: ${String(e)}`);
    }
    p.hold.off();
    // (skipped by the player: the controller kept from the game until the skip's press is let go, so that press
    // does nothing after the scene, as the game's own skip takes it)
    try {
      if (p.wantSkip) holdUntilUp((f) => pad.intercept(f));
    } catch {
      // (`input.write` taken back: the press is the game's)
    }
    p.linkHeld = false;
    p.npcHeld = null;
    rule(p);
    npcsBack(p);
    if (seen && p.scene.seen) setFlag(p.scene, p.scene.seen, 1);
    if (seen) ended(p.scene);
    else if (active) moments.delete(p.scene.id);
    log.info(
      `${p.scene.id} ${seen ? `${p.skipped ? "skipped" : "played"}${p.scene.seen ? `, ${p.scene.seen} set` : ""}` : gone ? "taken back: it ends here, unseen" : comesOnce(p.scene) || active ? "stopped before its end" : "stopped before its end: it plays again"}`,
    );
    if (p.scene === current) runOn(seen ? (p.wantSkip ? "skipped" : "finished") : "stopped");
  };

  /** A scene over without playing here (skipped): its seen flag set, if it has one. */
  const seenNow = (scene: Scene, how: string) => {
    if (scene.seen) setFlag(scene, scene.seen, 1);
    ended(scene);
    log.info(`${scene.id} ${how}${scene.seen ? `, ${scene.seen} set` : ""}`);
    if (scene === current) runOn("finished");
  };
  /** The run begun, its scene over: the next one from this very frame (the camera and the controller never the game's
   *  between two), or the run's end, everything given back by then. */
  const runOn = (how: SceneEnd) => {
    const run = active!;
    if (how === "stopped") return endRun(how);
    if (how === "skipped") {
      // (one skip for all of it: what each of the rest leaves after it done)
      for (const k of run.list.slice(run.i + 1)) {
        if (!setAll(k.scene)) return;
        if (k.scene.seen) setFlag(k.scene, k.scene.seen, 1);
        if (active !== run) return;
      }
      run.skipped = true;
    }
    // (a run skipped goes on to those of the rest that put Link somewhere, each begun as a skipped one, in their order)
    if (run.skipped) while (++run.i < run.list.length && !putsLink(run.list[run.i])) {}
    else run.i++;
    if (run.i >= run.list.length) return endRun(how);
    runNow(run);
  };
  const endRun = (how: SceneEnd) => {
    const run = active!;
    if (run.at && current) moments.delete(current.id);
    active = null;
    current = null;
    // (one skipped is, wherever it was cut after that: its flags are set)
    run.end(run.skipped ? "skipped" : how);
  };
  /** The run's scene begun, Link in its map; one that cannot start ends the run. */
  const runNow = (run: Run) => {
    active = run;
    const scene = (current = asPlayed(run.list[run.i]));
    if (!(run.i === 0 ? isHere(scene) : inGameMap(scene))) {
      if (run.skipped) return runOn("finished");
      log.warn(`${scene.id} not played: Link is not in ${scene.map}`);
      return endRun("stopped");
    }
    if (run.at) moments.set(scene.id, { scene, place: run.at });
    begin(scene);
    if (current === scene && playing?.scene !== scene) endRun("stopped");
  };
  /** Every flag a scene sets on its way: its shots', its cinematic's timeline's. False once one of them had the mod stop
   *  what plays: those after it are not set. */
  const setAll = (scene: Scene): boolean => {
    const on = going();
    const events = scene.cinematic ? (cinematicOf(scene)?.events ?? []) : [];
    for (const id of [...scene.shots.map((s) => s.sets), ...events.map((e) => ("set" in e ? e.set : undefined))])
      if (id !== undefined) {
        setFlag(scene, id, 1);
        log.info(`${scene.id}: ${id} set`);
        if (!on()) return false;
      }
    return true;
  };
  /** The scene of something that comes once, which cannot play any more (Link's map left, a fault): ended as a skipped one, Link left where
   *  he is. */
  const cutShort = (scene: Scene, why: string) => {
    log.info(`${scene.id}: ${why}: ended as if skipped: what started it does not come again`);
    setAll(scene);
    if (playing?.scene === scene) {
      playing.skipped = true;
      stop(true);
    } else seenNow(scene, "skipped");
  };
  /** Link where a scene of shots leaves him: where the last that puts him does. */
  const linkAfterShots = (scene: Scene) => {
    const shots = shotsOf(scene);
    const last = shots.map((_, i) => linkOf(shots, i)).findLast((l) => l?.at);
    const actor = last ? linkActor() : undefined;
    if (!last?.at || !actor) return;
    if (!setPosition(actor, last.at)) log.warn(`${scene.id}: ${notPut(last.at)}`);
    if (last.face !== undefined) turnLink(actor, last.face, (line) => log.warn(`${scene.id}: ${line}`));
  };
  /** What a scene of shots leaves after it: each shot's flag, Link where they leave him. False once stopped by the way. */
  const afterShots = (scene: Scene): boolean => {
    if (!setAll(scene)) return false;
    linkAfterShots(scene);
    return true;
  };
  /** A skipped scene of shots ended as its shots would leave it, then seen. */
  const skipShots = (scene: Scene) => {
    if (afterShots(scene)) seenNow(scene, "skipped");
  };
  /** The controller kept from the game while a scene plays. Plus skips a skippable scene (the button the game's own skip
   *  takes); its press is kept from the game until it is let go (it opens the menu). */
  const held = (d: { readonly buttons: { readonly [button: string]: unknown }; cancel(): void }) => {
    const p = playing;
    if (p && p.scene.skippable && !p.skipped && !p.paused && d.buttons.plus === true) p.wantSkip = true;
    d.cancel();
  };
  /** Scenes whose start failed, said once each. */
  const failed = new Set<string>();
  /** Those whose start failed since the others had their turn: looked at after them, or one that cannot start would keep
   *  every scene behind it waiting. */
  const gaveWay = new Set<string>();
  /** A scene begun; one whose start fails half way gives back what it took (the camera, the controller: held, the
   *  game would read no button again). It is looked for again at the next look: a start fails for a passing reason
   *  too, another mod holding the camera as the scene comes due. */
  const begin = (scene: Scene) => {
    const taken: { view: CameraOverride | null; hold: Subscription | null } = { view: null, hold: null };
    try {
      start(scene, taken);
    } catch (e) {
      // (a mod has one view at a time: with its own `camera.override` on, the scene's is refused as a ContextError)
      const why = e instanceof ContextError ? "the mod's own camera.override is still on: release it first" : String(e);
      if (!failed.has(scene.id)) log.error(`${scene.id} could not start (tried again while its trigger holds): ${why}`);
      failed.add(scene.id);
      gaveWay.add(scene.id);
      if (playing?.scene === scene) return stop(false);
      try {
        taken.view?.release();
      } catch {
        // (released already)
      }
      taken.hold?.off();
    }
  };
  const start = (scene: Scene, taken: { view: CameraOverride | null; hold: Subscription | null }) => {
    // (a permission the player took back: not begun without it, and tried again once it is given)
    for (const { permission, why } of needs(scene, cinematicOf(scene), false))
      if (HELD.has(permission) && !permissions.has(permission))
        throw new PermissionError(`it ${why}, which needs ${permission}`, { permission });
    // (one of a run the player skipped before it: its flags are set already, and Link alone is left to put)
    const rest = active?.skipped === true;
    if (rest && !scene.cinematic) {
      linkAfterShots(scene);
      return runOn("finished");
    }
    const skip = rest || optionsOf(scene).skip?.(scene.id) === true;
    if (skip && !rest) log.info(`${scene.id} skipped by its mod: what stays after it done`);
    if (skip && !scene.cinematic) return skipShots(scene);
    const cine = scene.cinematic ? cinematicOf(scene) : undefined;
    const moment = moments.get(scene.id);
    if (scene.cinematic) {
      if (!cine) {
        log.warn(`${scene.id}: its cinematic ${scene.cinematic.file} was not read`);
        broken.add(scene.id);
        return;
      }
      const look = optionsOf(scene).look;
      const dir = scene.cinematic.file.slice(0, scene.cinematic.file.lastIndexOf("/") + 1);
      const o = scene.cinematic.origin === ENEMY ? moment!.place! : scene.cinematic.origin;
      const hold = (taken.hold = pad.intercept(held, { exclusive: true }));
      playing = {
        scene,
        map: gameState().map ?? null,
        shots: [],
        t: 0,
        shot: 0,
        view: null,
        hold,
        from: { eye: v([0, 0, 0]), look: v([0, 0, 1]) },
        to: { eye: v([0, 0, 0]), look: v([0, 0, 1]) },
        play: null,
        walk: null,
        link: null,
        ruled: "[]",
        linkHeld: false,
        npcHeld: null,
        before: new Map(),
        skipped: skip,
        wantSkip: false,
        paused: false,
        cine: playCinematic(rest ? { ...cine, events: [] } : cine, {
          skip,
          origin: { at: v(o.at), face: o.face },
          file: (name) => dir + name,
          link: linkActor,
          // (who the mod's `actor` option says, and the scene's enemy; the game's others are the player's to find)
          npc: (id) => {
            const body = enemyBody(id, scene);
            return body || /^[A-Z]/.test(id) ? body : npcOf(id, scene);
          },
          meshOf: (item) => meshOf(scene, item),
          setFlag: (name) => setFlag(scene, name, 1),
          ...(look ? { stageLook: look } : {}),
          log: (line) => log.info(`${scene.id}: ${line}`),
        }),
      };
      if (!skip) {
        log.info(`${scene.id} starts (its cinematic, ${cine.length.toFixed(1)} s)`);
        hideBody(scene);
      }
      return;
    }
    const shots = shotsOf(scene);
    const first = shots[0];
    const to = viewOf(shots, 0);
    const view = (taken.view = camera.override(first.glide ? { blendSeconds: Math.min(5, first.for) } : {}));
    view.setPosition(to.eye);
    view.setTarget(to.look);
    const hold = (taken.hold = pad.intercept(held, { exclusive: true }));
    playing = {
      scene,
      map: gameState().map ?? null,
      shots,
      t: 0,
      shot: 0,
      view,
      cine: null,
      hold,
      from: to,
      to,
      play: first.npc ? { id: first.npc.id, state: first.npc.play } : null,
      walk: walkOf(shots, 0, 0),
      link: linkOf(shots, 0),
      ruled: "[]",
      linkHeld: false,
      npcHeld: null,
      before: new Map(),
      skipped: false,
      wantSkip: false,
      paused: false,
    };
    log.info(`${scene.id} starts (${scene.shots.length} shots, ${lengthOf(scene).toFixed(1)} s)`);
    const on = going();
    shotStarts(playing, 0, on);
    if (on()) hideBody(scene);
  };
  /** The enemy's body hidden as its scene starts, if the scene says so and the game still has it. */
  const hideBody = (scene: Scene) => {
    const moment = hidesBody(scene) ? moments.get(scene.id) : undefined;
    if (moment?.actor && !setVisible(moment.actor, false))
      log.info(`${scene.id}: the enemy's body not hidden: the game has none to hide now`);
  };

  /** The shot over: whoever it named and never found said. */
  const missed = (p: Playing) => {
    if (p.play) log.warn(`${p.scene.id}: ${p.play.id} is not here: its ${p.play.state} not played`);
    p.play = null;
  };
  /** The shot `i` begun: its view (cut, or glided to from where the view is), its NPC's play. */
  const enter = (p: Playing, i: number) => {
    missed(p);
    const shot = p.scene.shots[i];
    const was = p.to;
    p.shot = i;
    p.from = was;
    p.to = viewOf(p.shots, i);
    if (!shot.glide) {
      p.view?.setPosition(p.to.eye);
      p.view?.setTarget(p.to.look);
    }
    p.play = shot.npc ? { id: shot.npc.id, state: shot.npc.play } : null;
    p.walk = walkOf(p.shots, i, p.t);
    p.link = linkOf(p.shots, i);
    shotStarts(p, i, () => playing === p);
  };

  /** The shot's Link put and posed, once his actor is there (still to do while it is not). */
  const putLink = (p: Playing) => {
    const l = p.link;
    const actor = l ? linkActor() : undefined;
    if (!l || !actor) return;
    p.link = null;
    try {
      // (his character controller moved there, as the game's own events move him)
      if (l.at && !setPosition(actor, l.at)) log.warn(`${p.scene.id}: ${notPut(l.at)}`);
      if (l.face !== undefined) turnLink(actor, l.face, (line) => log.warn(`${p.scene.id}: ${line}`));
      if (l.play && !play(actor, animSlots.body, l.play)) log.warn(`${p.scene.id}: Link has no state ${l.play}`);
    } catch (e) {
      log.warn(`${p.scene.id}: Link's ${l.play ?? "place"}: ${String(e)}`);
    }
  };

  /** Whether a scene's flags can be read, its mod's own `ready` throwing taken for no (the look that follows says it). */
  const ready = (x: Scene): boolean => {
    try {
      return flagsReady(x);
    } catch {
      return false;
    }
  };

  const frame = (dt: number) => {
    const s = gameState();
    // (a scene taken back, or gone with its mod, while due or playing: it ends there, as a load ends one)
    {
      for (const f of [...moments.values()])
        if (!isKept(f.scene)) {
          moments.delete(f.scene.id);
          if (comesOnce(f.scene)) setWaiting(f.scene, false);
        }
      if (due && !isKept(due.scene)) {
        log.info(`${due.scene.id} taken back before it started`);
        due = null;
      }
      if (playing && !isKept(playing.scene)) stop(false, true);
    }
    if (playing) {
      const p = playing;
      // (the pause menu: the scene held where it is, the controller the menu's; back in play, it goes on)
      if (s.mode === "paused" && !s.loading) {
        if (!p.paused) {
          p.paused = true;
          p.hold.off();
          log.info(`${p.scene.id} held: the game in ${s.mode}`);
        }
        return;
      }
      const here = p.scene.map === undefined || (s.map ?? null) === p.map;
      if (s.mode !== "play" || s.loading || !here) {
        log.info(
          `${p.scene.id} let go: ${s.loading ? "a load" : s.mode !== "play" ? `the game in ${s.mode}` : `Link in ${s.map ?? "no map"}`}`,
        );
        if (!active && comesOnce(p.scene) && (s.loading || (s.mode === "play" && !here)))
          return cutShort(p.scene, "Link gone from its map");
        return stop(false);
      }
      if (p.paused) {
        // (another mod may have taken the controller alone meanwhile: the scene then ends before its end, its camera
        // given back, and plays again once it can, never left half held)
        try {
          p.hold = pad.intercept(held, { exclusive: true });
        } catch (e) {
          log.warn(`${p.scene.id} cannot go on: ${String(e)}`);
          return stop(false);
        }
        p.paused = false;
        log.info(`${p.scene.id} goes on`);
      }
      // (Debug > Skip cinematics: the scene skipped after the game's grace)
      if (p.scene.skippable && !p.wantSkip && p.t >= AUTO_SKIP && skipsCutscenes()) {
        p.wantSkip = true;
        p.skipBy = "Debug > Skip cinematics";
      }
      // (the player's skip: what stays after it done, as a run's skip does; a cinematic's own skip ends it next frame)
      if (p.wantSkip && !p.skipped) {
        p.skipped = true;
        log.info(`${p.scene.id} skipped by ${p.skipBy ?? "the player"}`);
        if (p.cine) p.cine.skip();
        else {
          if (afterShots(p.scene)) stop(true);
          return;
        }
      }
      p.t += dt;
      if (p.cine) {
        if (!p.cine.frame(dt) && playing === p) stop(true);
        return;
      }
      // (the shot it is in now: the time past every shot before)
      let start = 0;
      let i = 0;
      while (i < p.scene.shots.length && p.t >= start + p.scene.shots[i].for) start += p.scene.shots[i++].for;
      // (every shot begun in its turn: a long frame may pass a short shot whole, and what it sets, or where it puts
      //  Link, must not be lost; in a frame of its usual length this is the one shot entered, as it comes)
      for (let k = p.shot + 1; k <= Math.min(i, p.scene.shots.length - 1); k++) {
        putLink(p);
        enter(p, k);
        if (playing !== p) return;
      }
      if (i >= p.scene.shots.length) {
        missed(p);
        putLink(p);
        return stop(true);
      }
      const shot = p.scene.shots[i];
      // (the first shot's glide is the override's own blend from the game's camera)
      if (shot.glide && i > 0) {
        const k = ease(Math.min(1, (p.t - start) / shot.for));
        p.view?.setPosition(mix(p.from.eye, p.to.eye, k));
        p.view?.setTarget(mix(p.from.look, p.to.look, k));
      }
      tellHeld(p.before);
      // (the one a shot walks is gone, and there is another by his name, made again: held in his stead, he sets off from
      //  where he stands. While the first is there he stays the shot's, whoever else comes by that name)
      const walked = p.walk && !p.play ? p.before.get(p.walk.id) : undefined;
      if (walked && !info(walked.actor)) {
        const again = bodyOf(p.walk!.id, p.scene);
        if (again && again.key !== walked.key) {
          p.play = { id: shot.npc!.id, state: shot.npc!.play };
          p.walk!.from = null;
        }
      }
      if (p.play) {
        const body = bodyOf(p.play.id, p.scene);
        if (body) {
          const { actor, key } = body;
          try {
            // (another actor by this name now: the one held till then let go first, holdFrom gives it back)
            if (p.npcHeld !== key) {
              p.npcHeld = null;
              rule(p);
            }
            const say = (line: string) => log.warn(`${p.scene.id}: ${line}`);
            const held = holdFrom(p.before, p.play.id, body, say);
            if (held && !play(actor, animSlots.body, p.play.state))
              log.warn(`${p.scene.id}: ${p.play.id} has no state ${p.play.state}`);
            p.npcHeld = held ? key : null;
            rule(p);
          } catch (e) {
            log.warn(`${p.scene.id}: ${p.play.id}'s ${p.play.state}: ${String(e)}`);
          }
          p.play = null;
        }
      }
      putLink(p);
      if (p.walk) {
        const w = p.walk;
        // (the one held, as every mod was told: not looked for again by his name)
        const actor = p.play ? undefined : p.before.get(w.id)?.actor;
        const at = actor ? info(actor)?.position : null;
        if (actor && at) {
          // (from the frame it is found, its actor made a few frames into the shot: it sets off from where it stands
          //  then, never put part of the way at once)
          if (!w.from) {
            w.from = at;
            w.start = p.t;
          }
          // (a straight line, at the pace that brings it there as the shot ends)
          const k = Math.min(1, (p.t - w.start) / Math.max(0.01, w.end - w.start));
          const next = mix(w.from, w.to, k);
          // (on the way up it is never put below where it stands (the ground rising under the line); on the way down it
          //  follows the line, so it comes down a slope or a stair to a lower `to`)
          setPosition(actor, { x: next.x, y: w.to.y < w.from.y ? next.y : Math.max(next.y, at.y), z: next.z });
          const yaw = (Math.atan2(w.to.x - w.from.x, w.to.z - w.from.z) * 180) / Math.PI;
          setRotation(actor, { yaw, pitch: 0, roll: 0 });
        }
      }
      return;
    }
    if (s.mode !== "play" || s.loading) {
      calm = 0;
      return;
    }
    calm += dt;
    if (!added.length && !runs.length && !active && !standIns.size) return;
    follow -= dt;
    if (follow <= 0) {
      follow = EVERY;
      followOwnFlags();
      // (added before the game had its flags, as the mod started)
      for (const k of added) if (k.skipped.length) readNames(k);
    }
    // (a map's own arrival event comes a moment after its load: a run waits for it too, or it would be cut by it)
    if (!active && runs.length && calm >= SETTLE && claimsFree()) return runNow(runs.shift()!);
    if (active) return;
    if (due) {
      // (its place told anew somewhere else meanwhile: looked for again, at its new points)
      const { scene: waits } = due;
      if (!oneLook(() => isHere(waits) && asPlayed(known.get(waits)!) === waits)) {
        due = null;
        return;
      }
      due.in -= dt;
      if (due.in <= 0 && calm >= SETTLE) {
        const scene = due.scene;
        // (another mod's scene: this one waits its turn, as long as what started it holds)
        const held = heldBy();
        if (held) {
          if (!due.said) log.info(`${scene.id} waits: ${held.mod} holds ${held.claim}`);
          due.said = true;
          if (!comesOnce(scene) && !holds(scene, linkAt())) due = null;
          return;
        }
        due = null;
        begin(scene);
      }
      return;
    }
    wait -= dt;
    if (wait > 0) return;
    wait = EVERY;
    oneLook(nextDue);
  };
  /** The scene whose trigger holds now, if one does: due. */
  const nextDue = () => {
    const all = scenes();
    const at = linkAt();
    let next: Scene | undefined;
    let late: Scene | undefined;
    const waited = all.some(comesOnce) ? waitingNow() : {};
    for (const x of all) {
      // (a save made between what started it and its end, loaded)
      if (comesOnce(x) && waited[x.id] !== undefined && !moments.has(x.id) && ready(x)) {
        if (waited[x.id] === startOf(x)) cutShort(x, "the save was made before it ended");
        // (the mod has changed since: this scene's own start is still to come)
        else setWaiting(x, false);
      }
      if (broken.has(x.id)) continue;
      try {
        const now = flagsReady(x) && isHere(x) && (comesOnce(x) ? moments.has(x.id) : holds(x, at));
        // (a scene played each time: again once its trigger has let go)
        if (!now) spent.delete(x.id);
        if (!now || (x.once ? getFlag(x, `:${x.seen!}`) !== 0 : spent.has(x.id))) continue;
      } catch (e) {
        // (the mod's own `flags` threw, or `storage` was taken back: this scene alone is left out)
        log.error(`${x.id} left out: ${String(e)}`);
        broken.add(x.id);
        continue;
      }
      if (gaveWay.has(x.id)) late ??= x;
      else {
        next = x;
        break;
      }
    }
    if (!next && late) gaveWay.clear();
    next ??= late;
    if (next) due = { scene: next, in: moments.get(next.id)?.fell ? Math.max(FALL, next.after) : next.after };
  };

  /** Something that comes once told: kept for each scene it starts, Link in the scene's map, its `while` and `near`
   *  holding then. `actor` is its enemy, for a death or a hit. */
  const tell = (
    starts: (s: Starts) => boolean,
    what: string,
    actor?: { readonly actor: Actor; readonly key: string },
    fell = false,
  ) => {
    const s = gameState();
    // (in a cutscene of the game's too: a boss's own may begin at the very frame it dies, a chest's as it opens)
    if ((s.mode !== "play" && s.mode !== "movie") || s.loading) return;
    oneLook(() => tellEach(starts, what, actor, fell));
  };
  const tellEach = (
    starts: (s: Starts) => boolean,
    what: string,
    actor: { readonly actor: Actor; readonly key: string } | undefined,
    fell: boolean,
  ) => {
    for (const x of scenes()) {
      if (!x.starts || !comesOnce(x) || !starts(x.starts)) continue;
      if (moments.has(x.id) || broken.has(x.id)) continue;
      try {
        if (!isHere(x) || !flagsReady(x)) continue;
        if ((x.once && getFlag(x, `:${x.seen!}`) !== 0) || !holds(x, linkAt())) continue;
      } catch (e) {
        // (as at a look for a scene: this one alone is left out, and what came still starts the others)
        log.error(`${x.id} left out: ${String(e)}`);
        broken.add(x.id);
        continue;
      }
      const i = actor ? info(actor.actor) : undefined;
      const p = i?.position;
      moments.set(x.id, {
        scene: x,
        ...(actor ? { actor: actor.actor, key: actor.key } : {}),
        fell,
        ...(p ? { place: { at: [p.x, p.y, p.z], face: i?.rotation?.yaw ?? 0 } } : {}),
      });
      log.info(`${x.id}: ${what}${p ? ` at ${[p.x, p.y, p.z].map((n) => n.toFixed(1)).join(" ")}` : ""}`);
      setWaiting(x, true);
      if (!p && playsAtEnemy(x)) cutShort(x, "where the enemy was is not known");
      else if (cannotWait(x)) cutShort(x, "no storage to wait with");
      wait = 0;
    }
  };
  /** What the last hit left each enemy, by its key. */
  const lives = new Map<string, number>();
  /** Each kind of trigger that comes once: the API's event that tells it, listened to only while a scene waits for one. */
  const told: { readonly [kind: string]: () => Subscription } = {
    death: () =>
      died.on((e) =>
        tell((s) => "death" in s && (s.death === e.type || s.death === e.file), `${e.file || e.type} fell`, e, true),
      ),
    life: () =>
      damaged.on((e) => {
        const most = info(e.actor)?.maxLife;
        if (!most) return;
        // (its life before the hit: a hit that kills may be more than it had left, so that one asks what the hit before
        // left it)
        const fell = e.life <= 0;
        const before = fell ? (lives.get(e.key) ?? most) : e.life + e.amount;
        if (fell) lives.delete(e.key);
        else lives.set(e.key, e.life);
        tell(
          (s) =>
            "life" in s &&
            (s.life === e.type || s.life === e.file) &&
            e.life <= s.below * most &&
            before > s.below * most,
          `${e.file || e.type} hit down to ${e.life} of ${most}`,
          e,
          fell,
        );
      }),
    // (every way into the pouch, but an item Link had and puts back)
    item: () =>
      granted.on((e) => {
        if (e.reason !== "putBack") tell((s) => "item" in s && s.item === e.item, `${e.item} received`);
      }),
    check: () => checked.on((e) => tell((s) => "check" in s && s.check === e.location, `${e.location} checked`)),
    song: () => songPlayed.on((e) => tell((s) => "song" in s && s.song === e.song, `${e.song} played`)),
  };
  const listening = new Map<string, Subscription>();
  const listen = () => {
    for (const [kind, on] of Object.entries(told)) {
      const wanted = added.some((k) => k.scene.starts && kind in k.scene.starts);
      if (wanted && !listening.has(kind)) listening.set(kind, on());
      else if (!wanted) {
        listening.get(kind)?.off();
        listening.delete(kind);
      }
    }
  };

  /** With `storage` taken back, a scene that comes once can neither wait nor play on: another save loaded would not be
   *  told, and its flags would be set in that one. */
  const cannotWait = (scene: Scene): boolean =>
    !permissions.has("storage") && needs(scene, cinematicOf(scene), false).some((n) => n.permission === "storage");
  /** The runs waiting stopped. */
  const dropRuns = () => {
    for (const r of runs.splice(0)) r.end("stopped");
  };
  /** Every scene that came once ended as if skipped, but one a run plays (its mod's to play again); none due. */
  const cutAll = (why: string) => {
    for (const m of [...moments.values()]) if (!active || m.scene !== current) cutShort(m.scene, why);
    due = null;
  };

  // (a playthrough come in: what was due, playing, waiting or had come was the one before's, and its flags are not this
  // one's to set. Listened to from the module's import, so before the mod's own listeners: what those play is this one's)
  let loads: Subscription | null = null;
  const followLoads = () => {
    if (loads || !permissions.has("storage")) return;
    loads = save.loaded.on(() => {
      due = null;
      dropRuns();
      stop(false);
      moments.clear();
    });
  };
  followLoads();
  // (a load: Link out of the map, so each trigger lets go; the scene due or playing ends before its end, one that comes
  // once as if skipped. A mod without `storage` is never told of another save, so each load may be one: the runs waiting
  // stop. Those it asks for as it hears of the load itself come after this, and are the new map's)
  mapLoading.on(() => {
    cutAll("a map loading");
    if (!permissions.has("storage")) dropRuns();
    follow = 0;
    spent.clear();
    lives.clear();
    stop(false);
  });
  // (the mod stopping, or its files read again: the game takes back the camera, the controller and the rules by itself, but
  // an NPC's body asked for its own state again is this module's to do)
  const over = (why: string) => {
    cutAll(why);
    stop(false);
  };
  stopping.on(() => over("the mod stopping"));
  reloading.on(() => over("the mod loaded again"));
  /** The scene playing ended, a permission it needs taken back: one that comes once as if skipped, any other to play
   *  again once the permission is given. */
  const lost = (permission: string) => {
    if (!playing) return;
    const { scene } = playing;
    log.warn(`${scene.id} ends: the player took ${permission} back`);
    if (!active && comesOnce(scene)) cutShort(scene, `${permission} taken back`);
    stop(false);
  };
  // (told whatever the mod holds: with `state.read` gone no frame comes any more, nor a load, so nothing else would end
  // what plays or waits)
  permissions.changed.on(({ permission, granted: given }) => {
    if (given) return followLoads();
    if (permission === "state.read") {
      cutAll(`${permission} taken back`);
      dropRuns();
    }
    if (permission === "storage")
      for (const { scene } of [...moments.values()])
        if ((!active || scene !== current) && cannotWait(scene)) {
          if (due?.scene === scene) due = null;
          cutShort(scene, "storage taken back");
        }
    if (playing && needsNow(playing.scene, permission)) lost(permission);
  });
  let faults = 0;
  update.on((e) => {
    try {
      frame(e.dt);
    } catch (err) {
      // (a permission taken back since the last frame, met before `permissions.changed` tells it: no fault of the scene's)
      if (playing && err instanceof PermissionError && needsNow(playing.scene, err.permission))
        return lost(err.permission);
      if (faults++ < 5) log.error(String(err));
      const p = playing;
      if (p) broken.add(p.scene.id);
      if (p && !active && comesOnce(p.scene) && moments.has(p.scene.id)) cutShort(p.scene, "it faulted");
      stop(false);
    }
  });
  return {
    listen,
    forget: (id) => {
      broken.delete(id);
      failed.delete(id);
      gaveWay.delete(id);
    },
    play: (asked) => {
      const run: Run = { ...asked, i: 0, skipped: false };
      runs.push(run);
      return run;
    },
    stop: (run) => {
      const i = runs.indexOf(run);
      if (i >= 0) {
        runs.splice(i, 1);
        run.end("stopped");
      } else if (active === run) {
        if (playing) stop(false);
        else endRun("stopped");
      }
    },
  };
}

// ---- what a mod calls ----

/** The scenes added, in their order. */
const added: Known[] = [];
let runner: ReturnType<typeof startScenes> | null = null;
/** The runner: started as the mod imports this, so it knows how long the game has been in play by the first scene played
 *  from code; with the first scene, for a mod not granted `state.read` till then. */
const started = () => (runner ??= startScenes());

/** A scene's file (or its data) read, with its cinematic. */
async function read(given: SceneGiven, options: SceneOptions): Promise<Known> {
  let scene: Scene;
  let cinematic: Cinematic | null = null;
  let where: string;
  try {
    if (typeof given === "string") {
      where = given;
      scene = readScene(given, (await files.json(given)) as Json);
    } else {
      const folder = given.folder ? `${given.folder.replace(/\/+$/, "")}/` : "";
      where = `${folder}scene.json`;
      scene = readScene(where, given.scene as Json);
      if (given.cinematic !== undefined && scene.cinematic)
        cinematic = readCinematic(scene.cinematic.file, given.cinematic);
    }
    if (scene.cinematic && !cinematic)
      cinematic = readCinematic(scene.cinematic.file, await files.json(scene.cinematic.file));
  } catch (e) {
    if (e instanceof DataError || e instanceof CinematicError) throw new ArgumentError(`scenes: ${e.message}`);
    throw e;
  }
  if (scene.map !== undefined && namesPlace(scene.map) && !options.places)
    throw new ArgumentError(`scenes: ${where}: its map "${scene.map}" is a place of yours, and no "places" are given`);
  for (const { permission, why } of needs(scene, cinematic, !options.flags))
    if (!permissions.has(permission))
      throw new PermissionError(`scenes: ${scene.id} ${why}, which needs ${permission}`, { permission });
  const k: Known = { scene, cinematic, where, options, skipped: [], kept: true, never: false };
  known.set(scene, k);
  return k;
}

/** The flags of its own a scene sets on its way: its shots', its cinematic's timeline's. */
const flagsOf = (scene: Scene, c: Cinematic | null): string[] =>
  [...scene.shots.map((s) => s.sets), ...(c?.events ?? []).map((e) => ("set" in e ? e.set : undefined))].filter(
    (id): id is string => id !== undefined,
  );

/** Every flag of its own a scene leaves set. */
const flagsLeft = (scene: Scene, c: Cinematic | null): string[] => [
  ...(scene.seen === undefined ? [] : [scene.seen]),
  ...flagsOf(scene, c),
];

/** The permissions a scene needs all through its play: without one it does not start, and ends where it is. (The others
 *  start it, or keep its flags: it goes on without them.) */
const HELD: ReadonlySet<string> = new Set<Permission>([
  "state.read",
  "camera.write",
  "input.write",
  "actors.read",
  "actors.write",
  "actors.animate",
  "gfx.world",
  "audio",
]);
const needsNow = (scene: Scene, permission: string): boolean =>
  HELD.has(permission) && needs(scene, cinematicOf(scene), false).some((n) => n.permission === permission);

/** Whether a scene puts Link somewhere. */
const putsLink = ({ scene, cinematic }: Known): boolean => !!cinematic?.link || scene.shots.some((s) => s.link?.at);

/** What a scene needs of the mod's permissions: each once, with what for. */
function needs(
  scene: Scene,
  c: Cinematic | null,
  ownFlags: boolean,
): { readonly permission: Permission; readonly why: string }[] {
  const out = new Map<Permission, string>();
  const need = (permission: Permission, why: string) => {
    if (!out.has(permission)) out.set(permission, why);
  };
  need("state.read", `waits for Link in ${scene.map ?? "play"}`);
  if (scene.shots.length || c) {
    need("camera.write", "takes the camera");
    need("input.write", "holds the controller");
  }
  if (scene.skips.length) need("state.write", `skips the game's event ${scene.skips[0]}`);
  if (scene.ends.some((e) => e.while.startsWith(":")))
    need("state.write", "ends one of the game's cutscenes by a flag");
  const s = scene.starts;
  if (hasEnemy(s)) need("actors.read", "waits for an enemy");
  if (s && ("item" in s || "check" in s)) need("items.read", "waits for an item or a place");
  if (hidesBody(scene)) need("actors.write", "hides the enemy's body");
  for (const shot of scene.shots) {
    if (shot.npc) need("actors.animate", `plays ${shot.npc.play} on ${shot.npc.id}`);
    if (shot.link?.play) need("actors.animate", `plays ${shot.link.play} on Link`);
    if (shot.to || shot.link?.at) need("actors.write", `moves ${shot.to ? shot.npc!.id : "Link"}`);
    if (shot.npc || shot.link) need("actors.read", `finds ${shot.npc?.id ?? "Link"} among the actors`);
  }
  if (c?.link) need("actors.write", "puts Link somewhere");
  for (const e of c?.events ?? []) if ("play" in e) need("actors.animate", `plays a state on ${e.npc ?? "Link"}`);
  if (c && (c.link || c.fx.some((f) => f.bone) || c.events.some((e) => "play" in e)))
    need("actors.read", "finds who it moves among the actors");
  if (c?.props.length || c?.fx.length) need("gfx.world", "draws in the world");
  if (c?.events.some((e) => "sound" in e)) need("audio", "plays a sound");
  if (flagsLeft(scene, c).length && (ownFlags || comesOnce(scene)))
    need("storage", `keeps ${ownFlags ? "its flags" : "that it waits"} with the playthrough`);
  return [...out].map(([permission, why]) => ({ permission, why }));
}

/** The own flags that end one of the game's cutscenes in scene `k` followed from now on, also once it is removed: the
 *  content module declared them for good. */
const standFor = ({ scene }: Known) =>
  scene.ends.forEach((e, i) => {
    if (e.while.startsWith(":")) standIns.set(endFlag(scene, i), { scene, own: e.while.slice(1) });
  });

/** The game's flags scene `k` waits for read: one whose name is wrong is said now, not once Link is there. */
function readNames({ scene: s }: Known): void {
  if (s.starts && "flag" in s.starts && !s.starts.flag.startsWith(":")) getFlag(s, s.starts.flag);
  if (s.while !== undefined && !s.while.startsWith(":")) getFlag(s, s.while);
}

/** A scene read added: refused when its id or its seen flag is another's; its game's cutscenes skipped from now. */
function keep(k: Known): void {
  try {
    checkTogether([...added, k]);
  } catch (e) {
    throw new ArgumentError(`scenes: ${e instanceof Error ? e.message : String(e)}`);
  }
  const s = k.scene;
  if (!s.starts) throw new ArgumentError(`scenes: ${k.where}: wants what "starts" it (or play it with scenes.play)`);
  readNames(k);
  added.push(k);
  try {
    // (what comes once is listened to from now: it may come while another scene plays)
    started().listen();
    if (!k.never) for (const event of s.skips) k.skipped.push(gameSkips.add({ event }));
  } catch (e) {
    // (refused whole: none of the game's cutscenes left skipped with no scene in their place)
    drop(k);
    throw e;
  }
  for (const event of k.never ? [] : s.skips) log.info(`${s.id} skips the game's event ${event}`);
  standFor(k);
  // (a scene of this id may have faulted before: this one is another, and starts afresh)
  started().forget(s.id);
}

function drop(k: Known): void {
  const i = added.indexOf(k);
  if (i < 0) return;
  added.splice(i, 1);
  k.kept = false;
  playAgain(k);
  runner?.listen();
}

const handle = (of: readonly Known[]) => {
  const remove = () => of.forEach(drop);
  return { ids: of.map((k) => k.scene.id), remove, [Symbol.dispose]: remove };
};

if (permissions.has("state.read")) started();

export const scenes = Object.freeze({
  async add(given: SceneGiven, options: SceneOptions = {}) {
    const k = await read(given, options);
    keep(k);
    const { remove, ...rest } = handle([k]);
    return Object.freeze({ id: k.scene.id, remove, [Symbol.dispose]: rest[Symbol.dispose] });
  },

  async addFolder(folder: string, options: SceneOptions = {}) {
    const dir = folder.replace(/\/+$/, "");
    const kept: Known[] = [];
    for (const file of assetFiles((d) => files.list(d), dir, "scene")) {
      // (one broken file leaves the others: said, with its fault)
      try {
        const k = await read(file, options);
        keep(k);
        kept.push(k);
      } catch (e) {
        log.error(`${file} left out: ${e instanceof Error ? e.message : String(e)}`);
      }
    }
    return Object.freeze(handle(kept));
  },

  async play(given: SceneGiven | readonly SceneGiven[], options: PlayOptions = {}) {
    const list: Known[] = [];
    for (const g of Array.isArray(given) ? (given as readonly SceneGiven[]) : [given as SceneGiven]) {
      const k = await read(g, options);
      if (playsAtEnemy(k.scene) && !options.at)
        throw new ArgumentError(`scenes: ${k.where} plays where an enemy is: wants the option "at"`);
      standFor(k);
      list.push(k);
    }
    if (!list.length) throw new ArgumentError("scenes: play wants a scene");
    const { at, face } = options.at ? { at: options.at.at, face: options.at.face ?? 0 } : { at: undefined, face: 0 };
    let run!: Run;
    const spot: Spot | undefined = at ? { at: [at.x, at.y, at.z], face } : undefined;
    const done = new Promise<{ readonly end: SceneEnd }>((resolve) => {
      run = started().play({ list, at: spot, end: (end) => resolve(Object.freeze({ end })) });
    });
    const stop = () => started().stop(run);
    return Object.freeze({
      length: list.reduce((n, k) => n + (k.cinematic?.length ?? lengthOf(k.scene)), 0),
      done,
      stop,
      [Symbol.dispose]: stop,
    });
  },
});

export default Object.freeze({ scenes });
