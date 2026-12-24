// longshot/cinematics/content: the scenes' and cinematics' files read, and the game's own cutscenes a scene ends early
// (docs/modding/cinematics.md). TypeScript Longshot ships, compiled by the game at its first import as longshot/ui/kit
// is. It needs no running game: a content module imports it (`declareEnds`), a mod's own tools and tests may
// (`readScene`, `readCinematic`), and longshot/cinematics plays what it reads.
//
// Three parts: the readers of a data file, each fault with its file and where in it; the cinematic ("cinematic/1"), made
// in Blender; the scene ("scene/1"), what starts it and what it plays. The places a mod lays in the game's maps, and
// the flow patches of a scene's `ends`, come after them.

import { flag, patch } from "longshot/content";
import files from "longshot/files";

// ---- a data file's reader ----

/** A value of a data file: JSON. */
export type Json = null | boolean | number | string | readonly Json[] | { readonly [key: string]: Json };

/** A broken file: the file, the path inside it, and what its structure wants there. */
export class DataError extends Error {
  constructor(
    readonly file: string,
    readonly at: string,
    readonly why: string,
  ) {
    super(`${file}${at ? ` at ${at}` : ""}: ${why}`);
  }
}

/** A place in a data file, for the reads of one structure: each read names the path it reads. */
export class At {
  constructor(
    readonly file: string,
    readonly path: string = "",
  ) {}

  /** A field of this object. */
  field(name: string): At {
    return new At(this.file, this.path ? `${this.path}.${name}` : name);
  }

  /** An entry of this list. */
  index(i: number): At {
    return new At(this.file, `${this.path}[${i}]`);
  }

  fail(why: string): never {
    throw new DataError(this.file, this.path, why);
  }
}

/** A data file's text as JSON. Text that is not JSON (a trailing comma, a missing quote) is a broken file like any
 *  other: said with the file's name, which the parser's own error does not have. */
export function parsed(file: string, text: string): Json {
  try {
    return JSON.parse(text) as Json;
  } catch (e) {
    return new At(file).fail(`is not JSON: ${e instanceof Error ? e.message : String(e)}`);
  }
}

/** An object, whose fields are only those named: a field the structure does not have is a mistake (a typo, or a
 *  field of a newer version), said with its name. `x-` fields are the author's own notes, never read. */
export function object(v: Json | undefined, at: At, fields: readonly string[]): { readonly [key: string]: Json } {
  if (v === null || typeof v !== "object" || Array.isArray(v)) at.fail("wants an object");
  const o = v as { readonly [key: string]: Json };
  for (const k of Object.keys(o)) {
    if (!fields.includes(k) && !k.startsWith("x-")) at.fail(`has no field "${k}" (it has ${fields.join(", ")})`);
  }
  return o;
}

export function text(v: Json | undefined, at: At, opts: { pattern?: RegExp; max?: number } = {}): string {
  if (typeof v !== "string" || v.length === 0) at.fail("wants a text");
  if (opts.max !== undefined && v.length > opts.max) at.fail(`wants at most ${opts.max} characters`);
  if (opts.pattern && !opts.pattern.test(v)) at.fail(`"${v}" is not of the form ${opts.pattern.source}`);
  return v;
}

export function number(
  v: Json | undefined,
  at: At,
  opts: { min?: number; max?: number; whole?: boolean } = {},
): number {
  if (typeof v !== "number" || !Number.isFinite(v)) at.fail("wants a number");
  if (opts.whole && !Number.isInteger(v)) at.fail("wants a whole number");
  if (opts.min !== undefined && v < opts.min) at.fail(`wants at least ${opts.min}`);
  if (opts.max !== undefined && v > opts.max) at.fail(`wants at most ${opts.max}`);
  return v;
}

export function list(v: Json | undefined, at: At, opts: { min?: number; max?: number } = {}): readonly Json[] {
  if (!Array.isArray(v)) at.fail("wants a list");
  const l = v as readonly Json[];
  if (opts.min !== undefined && l.length < opts.min) at.fail(`wants at least ${opts.min} entries`);
  if (opts.max !== undefined && l.length > opts.max) at.fail(`wants at most ${opts.max} entries`);
  return l;
}

/** A field that may be left out: `undefined` then, else its value read by `read`. */
export function optional<T>(
  o: { readonly [key: string]: Json },
  name: string,
  at: At,
  read: (v: Json, at: At) => T,
): T | undefined {
  const v = o[name];
  return v === undefined ? undefined : read(v, at.field(name));
}

/** A file of the asset's own, written from the data file's folder (`cinematic.json` in
 *  `data/scenes/altar/scene.json`), read as its path in the mod (`data/scenes/altar/cinematic.json`): every file of an
 *  asset is in its folder. */
export function path(v: Json, at: At, ext: readonly string[]): string {
  const p = text(v, at, { pattern: /^[a-z0-9_][a-z0-9_./-]*$/, max: 200 });
  if (p.split("/").some((part) => part === "" || part === "." || part === ".."))
    at.fail("is not a path inside the asset's folder");
  if (!ext.some((e) => p.endsWith(e))) at.fail(`wants a ${ext.join(" or ")} file`);
  const dir = at.file.includes("/") ? at.file.slice(0, at.file.lastIndexOf("/") + 1) : "";
  return dir + p;
}

/** A structure's files under `dir`: each asset a folder of its own, `<dir>/<id>/<kind>.json` (`data/scenes/altar/scene.json`),
 *  sorted; a folder's other JSON (its `cinematic.json`) is not one. `list` is files.list. */
export function assetFiles(list: (dir: string) => readonly string[], dir: string, kind: string): string[] {
  let all: readonly string[];
  try {
    all = list(dir);
  } catch (e) {
    // (a mod with no such folder: none of that structure)
    if ((e as { name?: string }).name === "NotFoundError") return [];
    throw e;
  }
  return all
    .filter((f) => {
      const rest = f.startsWith(`${dir}/`) ? f.slice(dir.length + 1).split("/") : [];
      return rest.length === 2 && rest[1] === `${kind}.json`;
    })
    .sort();
}

/** An id: lower case words with `-` (`altar-lit`), unique among its structure's files. */
export const ID = /^[a-z][a-z0-9]*(-[a-z0-9]+)*$/;
/** A name of the game's (an actor, an item): letters, digits and `_` (`Weapon_Sword_Kokiri`). */
export const GAME_NAME = /^[A-Za-z][A-Za-z0-9_]{0,62}$/;

/** A flag a structure names: this mod's own (`:SmithDone`, kept with the playthrough) or the game's by its
 *  name (`HaveTalked.Npc_Hylia_022_Shop_Child`), only read. */
export const FLAG = /^(:[A-Za-z][A-Za-z0-9._-]{0,63}|[A-Za-z][A-Za-z0-9_.]{0,63})$/;

/** A structure: its name, its version and its reader. */
export type Versions<T> = {
  readonly structure: string;
  readonly current: number;
  readonly read: (v: { readonly [key: string]: Json }, at: At) => T;
};

/** A data file of a structure: its `format` read, then the rest read. Its top may also name its
 *  JSON Schema (`$schema`), which no structure reads. */
export function readFile<T>(versions: Versions<T>, file: string, value: Json): T {
  const at = new At(file);
  if (value === null || typeof value !== "object" || Array.isArray(value)) at.fail("wants an object");
  let o = value as { readonly [key: string]: Json };
  // (a file may name its JSON Schema, for an editor to check it as it is written: `"$schema": "<the schema's address>"`
  // at its top, as the structures' schemas allow. It is the file's own, not the structure's: dropped here, before any
  // version's reader. Nowhere deeper, where the schemas do not allow it either)
  if ("$schema" in o) {
    if (typeof o.$schema !== "string" || !o.$schema)
      at.field("$schema").fail("wants its JSON Schema's address, a text");
    const { $schema: _schema, ...rest } = o;
    o = rest;
  }
  const f = typeof o.format === "string" ? /^([a-z]+)\/([1-9][0-9]*)$/.exec(o.format) : null;
  if (!f) return at.field("format").fail(`wants "${versions.structure}/${versions.current}" first`);
  if (f[1] !== versions.structure) at.field("format").fail(`is a ${f[1]}, not a ${versions.structure}`);
  const version = Number(f[2]);
  if (version > versions.current)
    at.field("format").fail(`is version ${version}: this Longshot reads up to ${versions.current} (update it)`);
  return versions.read(o, at);
}

// ---- a cinematic ----
//
// Each moving thing is a track of keyed frames (`[t, ...values]`, mixed in a line between two keys). Everything is around
// its origin (an empty of the Blender file) in glTF's axes (metres, +y up, +z the origin's front): the scene says where
// the origin is in the game and which way it faces, so one cinematic plays at any place it fits.

export type Vec = readonly [number, number, number];

/** A camera's key: its time (seconds), its eye, the point it looks at, and its vertical field of view (degrees). */
export type CameraFrame = readonly [number, number, number, number, number, number, number, number];
/** A prop's key: its time, its place, its turn (a unit quaternion, x y z w) and its scale (0: not drawn). */
export type PropFrame = readonly [number, number, number, number, number, number, number, number, number];
/** An emitter's key: its time, its place and the size of its pictures (metres high; 0: none shown). */
export type FxFrame = readonly [number, number, number, number, number];

export type Prop = { readonly item: string; readonly frames: readonly PropFrame[] };
export type Fx = {
  /** A picture of the cinematic's folder (`spark.png`). */
  readonly image: string;
  /** How many of it, scattered within `spread` metres of the emitter (or along `along` on Link's `bone`). */
  readonly count: number;
  readonly spread: number;
  /** Metres a second each rises, for `life` seconds, then born again (0: standing). */
  readonly rise: number;
  readonly life: number;
  /** On a bone of Link's (the API's name: `weapon`, what his hand holds), spaced along `along` (metres, in the bone's
   *  axes): then the frames' place is not read, only their size. */
  readonly bone?: string;
  readonly along?: Vec;
  readonly frames: readonly FxFrame[];
};

/** Something the timeline does at `t` seconds. */
export type CineEvent =
  | { readonly t: number; readonly sound: string; readonly at?: Vec; readonly volume: number }
  | { readonly t: number; readonly set: string }
  | { readonly t: number; readonly play: string | null; readonly npc?: string }
  | {
      readonly t: number;
      readonly look: string;
      readonly hidden?: boolean;
      readonly effects?: number;
      readonly over?: number;
    };

export type Cinematic = {
  /** Seconds. */
  readonly length: number;
  readonly camera: readonly CameraFrame[];
  readonly props: readonly Prop[];
  readonly fx: readonly Fx[];
  /** Where Link stands as it starts (around the origin) and which way he faces (degrees about y from the origin's
   *  front), if it puts him somewhere. */
  readonly link?: { readonly at: Vec; readonly face: number };
  /** In their time order. */
  readonly events: readonly CineEvent[];
};

type J = unknown;

/** A fault of a cinematic's file, with where in it. */
export class CinematicError extends Error {}

function fail(at: string, why: string): never {
  throw new CinematicError(`${at}: ${why}`);
}

const isObject = (v: J): v is { [k: string]: J } => typeof v === "object" && v !== null && !Array.isArray(v);

function obj(v: J, at: string, fields: readonly string[]): { [k: string]: J } {
  if (!isObject(v)) fail(at, "wants an object");
  for (const k of Object.keys(v))
    if (!fields.includes(k) && !k.startsWith("x-")) fail(`${at}.${k}`, `is not a field (${fields.join(", ")})`);
  return v;
}

function num(v: J, at: string, min: number, max: number): number {
  if (typeof v !== "number" || !Number.isFinite(v) || v < min || v > max)
    fail(at, `wants a number from ${min} to ${max}`);
  return v;
}

function str(v: J, at: string, pattern: RegExp): string {
  if (typeof v !== "string" || !pattern.test(v)) fail(at, `wants a text matching ${pattern}`);
  return v;
}

function arr(v: J, at: string, min: number, max: number): readonly J[] {
  if (!Array.isArray(v) || v.length < min || v.length > max) fail(at, `wants a list of ${min} to ${max}`);
  return v;
}

function nums<T extends readonly number[]>(v: J, at: string, n: number): T {
  return arr(v, at, n, n).map((x, i) => num(x, `${at}[${i}]`, -1e5, 1e5)) as unknown as T;
}

/** A track: 1 to 4096 keys of a time and `n` numbers, the first at 0 s, each later than the one before, none past
 *  `length` (after the last, its values hold). Checked in one tight loop, the place of a fault written only when there
 *  is one: the game stops a mod whose script runs over its few milliseconds in a frame. */
function frames<T extends readonly number[]>(v: J, at: string, n: number, length: number): readonly T[] {
  const list = arr(v, at, 1, 4096);
  let last = -1;
  for (let i = 0; i < list.length; i++) {
    const f = list[i];
    if (!Array.isArray(f) || f.length !== n + 1) fail(`${at}[${i}]`, `wants a list of a time and ${n} numbers`);
    for (let k = 0; k <= n; k++) {
      const x = f[k];
      if (typeof x !== "number" || !(x >= -1e5 && x <= 1e5))
        fail(`${at}[${i}][${k}]`, "wants a number from -100000 to 100000");
    }
    const t = f[0] as number;
    if (i === 0 ? t !== 0 : t <= last)
      fail(`${at}[${i}][0]`, i === 0 ? "the first key is at 0 s" : "each key later than the one before");
    if (t > length + 1e-3) fail(`${at}[${i}][0]`, `is past the cinematic's length (${length} s)`);
    last = t;
  }
  return list as unknown as readonly T[];
}

/** A file of the cinematic's own folder (`strike.wav`, `sounds/Strike.WAV`), as the mods' file APIs take a path: parts
 *  of letters, digits, `_`, `-` and `.` between `/`, none starting or ending with a dot, none a name a disk refuses
 *  (`con`, `nul`, `com1`...) or `node_modules`; at most 200 bytes. */
const FILE = /^[A-Za-z0-9_-]([A-Za-z0-9_.-]*[A-Za-z0-9_-])?(\/[A-Za-z0-9_-]([A-Za-z0-9_.-]*[A-Za-z0-9_-])?)*$/;
const DEVICE = /^(con|prn|aux|nul|conin\$|conout\$|com[1-9]|lpt[1-9])$/i;
const NAME = /^[A-Za-z][A-Za-z0-9_.-]{0,63}$/;
function file(v: J, at: string, ext: readonly string[]): string {
  const ok =
    typeof v === "string" &&
    v.length <= 200 &&
    FILE.test(v) &&
    !v.split("/").some((p) => DEVICE.test(p.split(".")[0]) || p === "node_modules") &&
    ext.some((e) => v.toLowerCase().endsWith(e));
  if (!ok)
    fail(
      at,
      `wants a ${ext.join(" or ")} file of the cinematic's folder (its path: letters, digits, _ - and ., '/' between folders)`,
    );
  return v;
}

function readEvent(v: J, at: string, length: number): CineEvent {
  const o = obj(v, at, ["t", "sound", "at", "volume", "set", "play", "npc", "look", "hidden", "effects", "over"]);
  const t = num(o.t, `${at}.t`, 0, length);
  const kinds = ["sound", "set", "play", "look"].filter((k) => k in o);
  if (kinds.length !== 1) fail(at, 'wants one of "sound", "set", "play" or "look"');
  // (a field of another kind of event does nothing here: a mistake, said)
  const own: { [kind: string]: readonly string[] } = {
    sound: ["at", "volume"],
    set: [],
    play: ["npc"],
    look: ["hidden", "effects", "over"],
  };
  for (const k of Object.keys(o)) {
    if (k !== "t" && k !== kinds[0] && !k.startsWith("x-") && !own[kinds[0]].includes(k))
      fail(`${at}.${k}`, `is not a field of a "${kinds[0]}" event`);
  }
  if (kinds[0] === "sound") {
    return {
      t,
      sound: file(o.sound, `${at}.sound`, [".wav", ".ogg"]),
      ...(o.at !== undefined ? { at: nums<Vec>(o.at, `${at}.at`, 3) } : {}),
      volume: o.volume === undefined ? 1 : num(o.volume, `${at}.volume`, 0, 2),
    };
  }
  if (kinds[0] === "set") return { t, set: str(o.set, `${at}.set`, NAME) };
  if (kinds[0] === "play") {
    // (an NPC's body: a character of the game's own by its actor's name, or a name the mod's `actor` option knows)
    const npc = o.npc === undefined ? undefined : str(o.npc, `${at}.npc`, NPC);
    return { t, play: o.play === null ? null : str(o.play, `${at}.play`, NAME), ...(npc !== undefined ? { npc } : {}) };
  }
  const hidden =
    o.hidden === undefined
      ? undefined
      : typeof o.hidden === "boolean"
        ? o.hidden
        : fail(`${at}.hidden`, "is true or false");
  const effects = o.effects === undefined ? undefined : num(o.effects, `${at}.effects`, 0.2, 5);
  if (hidden === undefined && effects === undefined) fail(at, 'a look wants "hidden", "effects" or both');
  return {
    t,
    look: str(o.look, `${at}.look`, ID),
    ...(hidden !== undefined ? { hidden } : {}),
    ...(effects !== undefined ? { effects } : {}),
    ...(o.over !== undefined ? { over: num(o.over, `${at}.over`, 0, 30) } : {}),
  };
}

/** A cinematic's file, read and checked (`file` names it in a fault). */
export function readCinematic(file_: string, v: J): Cinematic {
  // (its top may name its JSON Schema, for an editor: read by nothing, as in every structure's file)
  const o = obj(v, file_, ["$schema", "format", "length", "camera", "props", "fx", "link", "events"]);
  if (o.$schema !== undefined && typeof o.$schema !== "string")
    fail(`${file_}.$schema`, "wants its JSON Schema's address, a text");
  if (o.format !== "cinematic/1") fail(`${file_}.format`, 'wants "cinematic/1"');
  const length = num(o.length, `${file_}.length`, 0.1, 120);
  const camera = frames<CameraFrame>(o.camera, `${file_}.camera`, 7, length);
  // (the player mixes the eye and the point it looks at in a line between two keys: the point minus the eye mixes the
  // same way, and its nearest to nothing on the way, not only at the keys, is checked. The camera refuses a view
  // looking at its own eye)
  for (let i = 0; i < camera.length; i++) {
    const a = camera[i];
    if (a[7] < 5 || a[7] > 140) fail(`${file_}.camera[${i}][7]`, "a field of view of 5 to 140 degrees");
    const b = camera[i + 1] ?? a;
    const x = a[1] - a[4],
      y = a[2] - a[5],
      z = a[3] - a[6];
    const dx = b[1] - b[4] - x,
      dy = b[2] - b[5] - y,
      dz = b[3] - b[6] - z;
    const dd = dx * dx + dy * dy + dz * dz;
    const s = dd === 0 ? 0 : Math.min(1, Math.max(0, -(x * dx + y * dy + z * dz) / dd));
    const nx = x + s * dx,
      ny = y + s * dy,
      nz = z + s * dz;
    if (nx * nx + ny * ny + nz * nz < 1e-4) {
      fail(
        `${file_}.camera[${i}]`,
        s === 0
          ? "looks at its own eye"
          : `looks at its own eye on its way to the next key (at ${a[0] + s * (b[0] - a[0])} s)`,
      );
    }
  }
  const props = arr(o.props ?? [], `${file_}.props`, 0, 8).map((p, i) => {
    const a = `${file_}.props[${i}]`;
    const q = obj(p, a, ["item", "frames"]);
    const keys = frames<PropFrame>(q.frames, `${a}.frames`, 8, length);
    // (a turn is a unit quaternion: its parts are written to 5 decimals, so within 0.001 of a length of 1; a scale is 0
    //  or more: one below would draw the prop mirrored, which the player cannot)
    for (let k = 0; k < keys.length; k++) {
      const n = Math.hypot(keys[k][4], keys[k][5], keys[k][6], keys[k][7]);
      if (!(Math.abs(n - 1) <= 1e-3))
        fail(`${a}.frames[${k}]`, `its turn (x y z w) is not a unit quaternion (its length ${n})`);
      if (!(keys[k][8] >= 0)) fail(`${a}.frames[${k}][8]`, `its scale is 0 or more (0: not drawn), not ${keys[k][8]}`);
    }
    return { item: str(q.item, `${a}.item`, ID), frames: keys };
  });
  const fx = arr(o.fx ?? [], `${file_}.fx`, 0, 16).map((x, i) => {
    const a = `${file_}.fx[${i}]`;
    const q = obj(x, a, ["image", "count", "spread", "rise", "life", "bone", "along", "frames"]);
    if (q.along !== undefined && q.bone === undefined)
      fail(`${a}.along`, 'is along a bone of Link\'s: wants its "bone"');
    return {
      image: file(q.image, `${a}.image`, [".png"]),
      count: Math.round(num(q.count ?? 1, `${a}.count`, 1, 32)),
      spread: num(q.spread ?? 0, `${a}.spread`, 0, 5),
      rise: num(q.rise ?? 0, `${a}.rise`, 0, 10),
      life: num(q.life ?? 1, `${a}.life`, 0.1, 10),
      ...(q.bone !== undefined
        ? {
            bone: str(q.bone, `${a}.bone`, /^[A-Za-z]{1,16}$/),
            along: q.along === undefined ? ([0, 0, 0.5] as const) : nums<Vec>(q.along, `${a}.along`, 3),
          }
        : {}),
      frames: frames<FxFrame>(q.frames, `${a}.frames`, 4, length),
    };
  });
  let link: Cinematic["link"];
  if (o.link !== undefined) {
    const l = obj(o.link, `${file_}.link`, ["at", "face"]);
    link = { at: nums<Vec>(l.at, `${file_}.link.at`, 3), face: num(l.face ?? 0, `${file_}.link.face`, -360, 360) };
  }
  const events = arr(o.events ?? [], `${file_}.events`, 0, 64).map((e, i) =>
    readEvent(e, `${file_}.events[${i}]`, length),
  );
  events.forEach((e, i) => {
    if (i > 0 && e.t < events[i - 1].t)
      fail(`${file_}.events[${i}].t`, "is before the event before it: the events go in their time order");
  });
  return { length, camera, props, fx, ...(link ? { link } : {}), events };
}

// ---- a scene ----

/** A point of a map, in the game's metres. */
export type Point = readonly [number, number, number];

/** A place a scene plays around (the game's metres), and which way its front faces: degrees about y, 0 facing +z. */
export type Spot = { readonly at: Point; readonly face: number };

/** Where the enemy that starts the scene is, facing as it does: read as its death or its hit is told
 *  (`"origin": "enemy"`). */
export const ENEMY = "enemy" as const;

/** What starts a scene, in one field: each kind its own name first. */
export type Starts =
  /** A flag set, or at `value` and up: one of the game's by its name (`HaveTalked.Npc_...`), another mod's content flag
   *  (`owner/name:Rung`) or the mod's own (`:BellRung`). Only read. */
  | { readonly flag: string; readonly value?: number }
  /** Link in the scene's map (near its `near` point, if it has one). */
  | { readonly enter: true }
  /** An enemy's death, by its type or its actor file's name; `hide`: its body hidden as the scene starts. */
  | { readonly death: string; readonly hide: boolean }
  /** An enemy's life hit down to that share of its most (0.5: half), once an enemy. */
  | { readonly life: string; readonly below: number }
  /** An item come to Link, whatever gave it, by its actor's name (`Item_Bomb`). */
  | { readonly item: string }
  /** A place checked: a chest opened, a piece of heart taken, by its place (`KokiriForest/00a1b2c3d4e5f607`). */
  | { readonly check: string }
  /** A song the ocarina recognised (`sunsSong`). */
  | { readonly song: string };

/** What tells a trigger that comes once (a death, a hit, an item, a place, a song), not one that holds (a flag, a map). */
export const isMoment = (s: Starts): boolean => !("flag" in s || "enter" in s);
/** Whether a trigger has an enemy, whose place a scene may play at. */
export const hasEnemy = (s: Starts | undefined): boolean => s !== undefined && ("death" in s || "life" in s);

/** One shot: held `for` seconds. */
export type Shot = {
  readonly for: number;
  /** Where the eye is (the game's metres): left out, the shot before's. */
  readonly eye?: Point;
  /** The point it looks at: left out, the shot before's. */
  readonly look?: Point;
  /** Moved there over the shot from the shot before's view (the first shot: from the game's camera); else a cut. */
  readonly glide: boolean;
  /** An NPC of the map playing one of its body's animation states (a graph state: `Ball_To_Stand`) as the shot starts:
   *  a character of the game's by its actor's name, or a name the mod's `actor` option knows. */
  readonly npc?: { readonly id: string; readonly play: string };
  /** Where that NPC goes over the shot: moved there in a straight line from where it stands as the shot starts, turned
   *  along the way, and down a slope or a stair as it comes (the ground's height under it, when lower). */
  readonly to?: Point;
  /** Link in the shot: put at `at` turned to `face` (degrees about y, 0 facing +z) as it starts, his body playing `play`
   *  (one of his graph's states) held through the shot (the game's own plays of his body cancelled meanwhile). */
  readonly link?: { readonly play?: string; readonly at?: Point; readonly face?: number };
  /** A flag of this mod's set as the shot starts (its id, without the ":"). */
  readonly sets?: string;
};

/** One of the game's cutscenes ended early: its flow (`Event/EventFlow/<flow>.bfevfl`) goes no further than `before`
 *  (one of its events, or `@<entry point>`) while `while` is set (this mod's `:id`, or one of the game's flags by its
 *  name), and is the game's own while it is clear. */
export type End = { readonly flow: string; readonly before: string; readonly while: string };

export type Scene = {
  readonly id: string;
  /** The map it plays in: the game's by its name (`KakarikoVillage`), one the mod made with `map()` by its id
   *  (`:Hollow`), or a place the mod lays in one by its id (`old-mill`, the `places` option: the scene's points are then
   *  in the place's own metres). Left out: any map, for a scene with no point of a map in it. */
  readonly map?: string;
  /** What starts it; left out, the mod plays it itself (`scenes.play`). */
  readonly starts?: Starts;
  /** A flag that must be set too (its full name, as a `starts` flag): left out, none. */
  readonly while?: string;
  /** Link within `within` metres of `at` (the game's metres): left out, anywhere in the map. */
  readonly near?: { readonly at: Point; readonly within: number };
  /** Played once (its `seen` flag set then, never again in the playthrough), or each time its trigger comes again. */
  readonly once: boolean;
  /** This mod's flag set once it has played (its id, without the ":"); a scene played each time has none. */
  readonly seen?: string;
  /** Seconds after the trigger is seen before it starts (the blast over), 0 to 10. */
  readonly after: number;
  /** Its shots, made here; or none: its cinematic made in Blender (`cinematic`). */
  readonly shots: readonly Shot[];
  /** Its shots' points around where the enemy is, turned as it faces (metres); left out, the map's own. */
  readonly around?: typeof ENEMY;
  /** A cinematic of its folder (`cinematic.json`, cinematic/1), played around `origin`: a place of the map, or where the
   *  enemy is. */
  readonly cinematic?: { readonly file: string; readonly origin: Spot | typeof ENEMY };
  /** The game's own cutscenes this file skips by name (rules.skips): opt-in, a file at a time. */
  readonly skips: readonly string[];
  /** The game's own cutscenes this file ends early, each at one of its events while a flag is set. */
  readonly ends: readonly End[];
  /** Whether the player may skip it (true unless the scene says `"skippable": false`):
   *  skipped, it ends as it would have (its flags, Link's place, seen). */
  readonly skippable: boolean;
};

/** A flag of this mod's written with its ":" (`:BellRung`), kept as its id. */
const own = (v: Json | undefined, at: At): string =>
  text(v, at, { pattern: /^:[A-Za-z][A-Za-z0-9_.-]{0,63}$/ }).slice(1);
/** A flag a scene reads: FLAG, or another mod's content flag (`owner/name:Rung`, as `game.flags` names it). */
const READS = new RegExp(`${FLAG.source}|^[a-z][a-z0-9-]*/[a-z][a-z0-9.-]*:[A-Za-z][A-Za-z0-9_]{0,63}$`);
/** A map of the game's, by its name. */
export const MAP = /^[A-Z][A-Za-z0-9_]{0,63}$/;
/** Where a scene plays: a map of the game's, one of the mod's own (`:Hollow`), or a place's id. */
const WHERE = new RegExp(`${MAP.source}|^:[A-Za-z][A-Za-z0-9_]{0,63}$|${ID.source}`);
/** A checked place's name (`items.checked`'s `location`), and a song's (`game.songPlayed`'s). */
const PLACED = /^[A-Za-z][A-Za-z0-9_]{0,63}\/[0-9a-f]{16}$/;
const SONG = /^[a-z][A-Za-z0-9]{0,31}$/;
/** A game event's name: an EventSetting row's (`Dm_SY_BancChangeGo`), as rules.skips takes it. */
const EVENT = /^[A-Za-z0-9_]{1,79}$/;
/** A game flow's name (`Event/EventFlow/<flow>.bfevfl`), and one of its events (or `@<entry point>`). */
const FLOW = /^[A-Za-z][A-Za-z0-9_]{0,63}$/;
const FLOW_EVENT = /^@?[A-Za-z][A-Za-z0-9_]{0,63}$/;
/** An animation state's name, as the game's graphs write one. */
const STATE = /^[A-Za-z][A-Za-z0-9_]{0,63}$/;
/** An NPC a shot names: a game character's actor name (a capital first), or a name the mod's `actor` option knows. */
const NPC = /^([A-Z][A-Za-z0-9_]{0,62}|[a-z][a-z0-9]*(-[a-z0-9]+)*)$/;

export function readPoint(v: Json, at: At): Point {
  const [x, y, z] = list(v, at, { min: 3, max: 3 }).map((n, i) =>
    number(n, at.index(i), { min: -100000, max: 100000 }),
  );
  return [x, y, z];
}

/** Where a cinematic's origin is (metres) and which way it faces (degrees about y). */
export function readOrigin(v: Json, at: At): Spot {
  const g = object(v, at, ["at", "face"]);
  return {
    at: readPoint(g.at, at.field("at")),
    face: optional(g, "face", at, (x, a) => number(x, a, { min: -360, max: 360 })) ?? 0,
  };
}

/** A shot's points around a place, turned to its front, as the map's own. */
export function placedShot(shot: Shot, { at, face }: Spot): Shot {
  const [c, s] = [Math.cos((face * Math.PI) / 180), Math.sin((face * Math.PI) / 180)];
  const here = ([x, y, z]: Point): Point => [at[0] + x * c + z * s, at[1] + y, at[2] - x * s + z * c];
  const l = shot.link;
  return {
    ...shot,
    ...(shot.eye ? { eye: here(shot.eye) } : {}),
    ...(shot.look ? { look: here(shot.look) } : {}),
    ...(shot.to ? { to: here(shot.to) } : {}),
    ...(l?.at ? { link: { ...l, at: here(l.at), ...(l.face !== undefined ? { face: l.face + face } : {}) } } : {}),
  };
}

/** How near the point a shot looks at may come to its eye, in metres (the camera refuses a view looking at its own
 *  eye, under a centimetre: a shot's keeps more room). */
const APART = 0.05;

/** Each shot's view as it plays (an eye or a look left out is the shot before's), and each glide's way from the view
 *  before it, kept APART from its own eye: the eye and the point mix in a line with the same ease, so the point minus
 *  the eye mixes in a line too and its nearest to nothing on the way is checked, as the cinematic reader checks its
 *  camera's keys. */
function checkViews(shots: readonly Shot[], at: At): void {
  let eye: Point | undefined;
  let look: Point | undefined;
  shots.forEach((shot, i) => {
    const from = eye && look ? { eye, look } : undefined;
    eye = shot.eye ?? eye;
    look = shot.look ?? look;
    if (!eye || !look) return;
    const d = [eye[0] - look[0], eye[1] - look[1], eye[2] - look[2]];
    if (Math.hypot(d[0], d[1], d[2]) < APART)
      at.index(i).fail(
        shot.eye && shot.look
          ? 'its "look" is at its eye'
          : `looks at its own eye (its ${shot.eye ? '"look"' : '"eye"'} the shot before's)`,
      );
    // (the first shot's glide is the camera's own blend from the game's view: not this mod's line)
    if (!shot.glide || !from) return;
    const a = [from.eye[0] - from.look[0], from.eye[1] - from.look[1], from.eye[2] - from.look[2]];
    const dd = (d[0] - a[0]) ** 2 + (d[1] - a[1]) ** 2 + (d[2] - a[2]) ** 2;
    const k =
      dd === 0
        ? 0
        : Math.min(1, Math.max(0, -(a[0] * (d[0] - a[0]) + a[1] * (d[1] - a[1]) + a[2] * (d[2] - a[2])) / dd));
    const n = [a[0] + k * (d[0] - a[0]), a[1] + k * (d[1] - a[1]), a[2] + k * (d[2] - a[2])];
    if (Math.hypot(n[0], n[1], n[2]) < APART)
      at.index(i)
        .field("glide")
        .fail(`looks at its own eye on its way from the shot before's view (${Math.round(k * 100)}% of the way)`);
  });
}

function readShot(v: Json, at: At, first: boolean): Shot {
  const o = object(v, at, ["for", "eye", "look", "glide", "npc", "play", "to", "link", "sets"]);
  const eye = optional(o, "eye", at, readPoint);
  const look = optional(o, "look", at, readPoint);
  if (first && (!eye || !look)) at.fail('is the first: wants its "eye" and "look"');
  const glide = optional(o, "glide", at, (x, a) => (typeof x === "boolean" ? x : a.fail("is true or false"))) ?? false;
  if ((o.npc === undefined) !== (o.play === undefined)) at.fail('wants "npc" and "play" together');
  const npc =
    o.npc !== undefined
      ? {
          id: text(o.npc, at.field("npc"), { pattern: NPC, max: 63 }),
          play: text(o.play, at.field("play"), { pattern: STATE }),
        }
      : undefined;
  const to = optional(o, "to", at, readPoint);
  if (to && !npc) at.field("to").fail('moves the shot\'s NPC: wants "npc" and "play"');
  const link = optional(o, "link", at, readLink);
  const sets = optional(o, "sets", at, own);
  return {
    for: number(o.for, at.field("for"), { min: 0.1, max: 10 }),
    ...(eye ? { eye } : {}),
    ...(look ? { look } : {}),
    glide,
    ...(npc ? { npc } : {}),
    ...(to ? { to } : {}),
    ...(link ? { link } : {}),
    ...(sets !== undefined ? { sets } : {}),
  };
}

function readLink(v: Json, at: At): NonNullable<Shot["link"]> {
  const o = object(v, at, ["play", "at", "face"]);
  const play = optional(o, "play", at, (x, a) => text(x, a, { pattern: STATE }));
  const where = optional(o, "at", at, readPoint);
  const face = optional(o, "face", at, (x, a) => number(x, a, { min: -360, max: 360 }));
  if (play === undefined && where === undefined) at.fail('wants "play", "at" or both');
  if (face !== undefined && where === undefined) at.field("face").fail('turns Link where he is put: wants "at"');
  return {
    ...(play !== undefined ? { play } : {}),
    ...(where ? { at: where } : {}),
    ...(face !== undefined ? { face } : {}),
  };
}

/** A scene's `seen` flag when it names none: `Seen` and its id in capitals (`bell-rung`: `SeenBellRung`). */
export const seenOf = (id: string): string =>
  `Seen${id.replace(/(^|-)([a-z0-9])/g, (_, _d, c: string) => c.toUpperCase())}`;

/** What starts a scene. */
function readStarts(v: Json, at: At): Starts {
  const kinds = ["flag", "enter", "death", "life", "item", "check", "song"] as const;
  const extra: { readonly [kind: string]: string } = { flag: "value", death: "hide", life: "below" };
  const o = object(v, at, [...kinds, "value", "hide", "below"]);
  const named = kinds.filter((k) => k in o);
  if (named.length !== 1) at.fail(`wants one of ${kinds.map((k) => `"${k}"`).join(", ")}`);
  const kind = named[0];
  for (const k of ["value", "hide", "below"])
    if (k in o && extra[kind] !== k) at.field(k).fail(`is not a field of a "${kind}" trigger`);
  const enemy = (x: Json | undefined, a: At): string => {
    const actor = text(x, a, { pattern: GAME_NAME });
    if (/^Player(_|$)/.test(actor)) a.fail("is Link: he starts no scene this way");
    return actor;
  };
  if (kind === "enter") return o.enter === true ? { enter: true } : at.field("enter").fail("is true");
  if (kind === "death") {
    const hide = optional(o, "hide", at, (x, a) => (typeof x === "boolean" ? x : a.fail("is true or false"))) ?? false;
    return { death: enemy(o.death, at.field("death")), hide };
  }
  if (kind === "life")
    return {
      life: enemy(o.life, at.field("life")),
      below: number(o.below, at.field("below"), { min: 0.01, max: 0.99 }),
    };
  if (kind === "item") return { item: text(o.item, at.field("item"), { pattern: GAME_NAME }) };
  if (kind === "check") return { check: text(o.check, at.field("check"), { pattern: PLACED }) };
  if (kind === "song") return { song: text(o.song, at.field("song"), { pattern: SONG }) };
  const value = optional(o, "value", at, (x, a) => number(x, a, { min: 1, max: 2147483647, whole: true }));
  return {
    flag: text(o.flag, at.field("flag"), { pattern: READS, max: 128 }),
    ...(value !== undefined ? { value } : {}),
  };
}

function readSceneObject(o: { readonly [key: string]: Json }, at: At): Scene {
  object(o, at, [
    "format",
    "id",
    "map",
    "starts",
    "while",
    "near",
    "once",
    "seen",
    "after",
    "shots",
    "cinematic",
    "origin",
    "skips",
    "ends",
    "skippable",
  ]);
  const id = text(o.id, at.field("id"), { pattern: ID, max: 32 });
  const starts = optional(o, "starts", at, (x, a) => readStarts(x, a));
  const whileFlag = optional(o, "while", at, (x, a) => text(x, a, { pattern: READS, max: 128 }));
  const near = optional(o, "near", at, (x, a) => {
    const n = object(x, a, ["at", "within"]);
    return { at: readPoint(n.at, a.field("at")), within: number(n.within, a.field("within"), { min: 0.5, max: 500 }) };
  });
  const once = optional(o, "once", at, (x, a) => (typeof x === "boolean" ? x : a.fail("is true or false"))) ?? true;
  const seen = once ? (optional(o, "seen", at, own) ?? seenOf(id)) : undefined;
  if (!once && o.seen !== undefined)
    at.field("seen").fail('is the flag a scene played once sets: this one plays each time ("once": false)');
  if (seen !== undefined && starts && "flag" in starts && starts.flag === `:${seen}`)
    at.field("seen").fail("is the flag that starts it: it would never start");
  if ((o.shots === undefined) === (o.cinematic === undefined))
    at.fail('wants its "shots" or a "cinematic", one of them');
  const skips =
    optional(o, "skips", at, (x, a) =>
      list(x, a, { min: 1, max: 8 }).map((n, i) => text(n, a.index(i), { pattern: EVENT })),
    ) ?? [];
  skips.forEach((n, i) => {
    if (skips.indexOf(n) < i) at.field("skips").index(i).fail(`skips ${n} already`);
  });
  const ends =
    optional(o, "ends", at, (x, a) =>
      list(x, a, { min: 1, max: 4 }).map((e, i) => {
        const ea = a.index(i);
        const eo = object(e, ea, ["flow", "before", "while"]);
        return {
          flow: text(eo.flow, ea.field("flow"), { pattern: FLOW }),
          before: text(eo.before, ea.field("before"), { pattern: FLOW_EVENT }),
          while: text(
            eo.while ??
              ea
                .field("while")
                .fail("wants the flag it ends while set: this mod's \":id\" or one of the game's by its name"),
            ea.field("while"),
            { pattern: FLAG },
          ),
        };
      }),
    ) ?? [];
  ends.forEach((e, i) => {
    if (ends.findIndex((f) => f.flow === e.flow && f.before === e.before) < i)
      at.field("ends").index(i).fail(`ends ${e.flow} before ${e.before} already`);
  });
  const there = o.origin === ENEMY;
  if (there && !hasEnemy(starts))
    at.field("origin").fail('is where the enemy is: wants "starts" at its "death" or "life"');
  if (!there && (o.cinematic === undefined) !== (o.origin === undefined))
    at.fail(
      `wants "cinematic" and "origin" together${hasEnemy(starts) ? ` (shots take "origin": "${ENEMY}" alone)` : ""}`,
    );
  const cinematic =
    o.cinematic === undefined
      ? undefined
      : {
          file: path(o.cinematic, at.field("cinematic"), [".json"]),
          origin: there ? ENEMY : readOrigin(o.origin, at.field("origin")),
        };
  const shots =
    o.shots === undefined
      ? []
      : list(o.shots, at.field("shots"), { min: 1, max: 16 }).map((s, i) =>
          readShot(s, at.field("shots").index(i), i === 0),
        );
  checkViews(shots, at.field("shots"));
  shots.forEach((shot, i) => {
    if (
      shot.sets !== undefined &&
      ((starts && "flag" in starts && starts.flag === `:${shot.sets}`) || shot.sets === seen)
    )
      at.field("shots").index(i).field("sets").fail("is the scene's own starts or seen flag");
  });
  const length = shots.reduce((n, s) => n + s.for, 0);
  if (length > 30) at.field("shots").fail(`last ${length.toFixed(1)} seconds: a scene is at most 30`);
  const map = optional(o, "map", at, (x, a) => text(x, a, { pattern: WHERE, max: 64 }));
  // (a point of a map means nothing in another: only a scene with none may go without)
  if (map === undefined) {
    if (starts && "enter" in starts) at.fail('starts as Link enters its map: wants "map"');
    if (near) at.field("near").fail('is a point of a map: wants "map"');
    if (!there) at.fail('plays at points of a map: wants "map"');
  }
  return {
    id,
    ...(map !== undefined ? { map } : {}),
    ...(starts ? { starts } : {}),
    ...(whileFlag !== undefined ? { while: whileFlag } : {}),
    ...(near ? { near } : {}),
    once,
    ...(seen !== undefined ? { seen } : {}),
    after: optional(o, "after", at, (x, a) => number(x, a, { min: 0, max: 10 })) ?? 0,
    shots,
    ...(there && shots.length ? { around: ENEMY } : {}),
    ...(cinematic ? { cinematic } : {}),
    skips,
    ends,
    skippable:
      optional(o, "skippable", at, (x, a) => {
        if (typeof x !== "boolean") a.fail("is true or false");
        return x as boolean;
      }) ?? true,
  };
}

/** The scene's structure: "scene/1". */
export const SCENE: Versions<Scene> = { structure: "scene", current: 1, read: readSceneObject };

/** The content flag that stands for an `ends`' own flag (`:id`) in the game's flow (a flow reads the game's flags
 *  alone): this mod's content flag, set with the own flag each time it is. A content id is 24 letters and digits at
 *  most, and a scene's id may be longer: `End`, eight digits of the scene's id's hash (FNV-1a), the end's number. */
export function endFlag(scene: Scene, k: number): string {
  let h = 0x811c9dc5;
  for (let i = 0; i < scene.id.length; i++) h = Math.imul(h ^ scene.id.charCodeAt(i), 0x01000193) >>> 0;
  return `End${h.toString(16).padStart(8, "0")}${k}`;
}

/** What a flow patch's `branch` reads for an end: the game's flag by its name, or this mod's content flag standing for
 *  its own (`:End...`). */
export const endReads = (scene: Scene, k: number): string =>
  scene.ends[k].while.startsWith(":") ? `:${endFlag(scene, k)}` : scene.ends[k].while;

/** The game's cutscenes ended early, as flow patches: one a flow, each end an action that ends its branch (one frame's
 *  wait, nothing after it) and a check before the event it ends at, on to that action while the flag is set. */
export function endPatches(scenes: readonly Scene[]): {
  target: string;
  description: string;
  flow: (
    | { op: "action"; id: string; actor: string; action: string; params: { [k: string]: number | boolean } }
    | { op: "branch"; id: string; before: string; flag: string; then: string }
  )[];
}[] {
  const by = new Map<string, ReturnType<typeof endPatches>[number]>();
  for (const s of scenes) {
    s.ends.forEach((e, k) => {
      const target = `Event/EventFlow/${e.flow}.bfevfl.zs`;
      let p = by.get(target);
      if (!p) {
        p = {
          target,
          description: `scenes: ${e.flow} ended early while a flag is set`,
          flow: [],
        };
        by.set(target, p);
      }
      const id = endFlag(s, k);
      p.flow.push({
        op: "action",
        id: `${id}Done`,
        actor: "EventSystemActor",
        action: "EventWait",
        params: { Frames: 1, IsWaitEnd: true },
      });
      p.flow.push({ op: "branch", id: `${id}At`, before: e.before, flag: endReads(s, k), then: `${id}Done` });
    });
  }
  return [...by.values()];
}

/** A scene's file, read and checked (`file` names it in a fault, and its folder is where its files are). */
export function readScene(file: string, value: Json): Scene {
  return readFile(SCENE, file, value);
}

/** The scenes a mod adds, read together: ids and seen flags each once. `where` names each scene's source for a fault (its
 *  file, or "scene.json" and its folder for one given as data). */
export function checkTogether(scenes: readonly { readonly scene: Scene; readonly where: string }[]): void {
  const ids = new Map<string, string>();
  const seen = new Map<string, string>();
  for (const { scene: s, where } of scenes) {
    const at = new At(where);
    if (ids.has(s.id)) at.field("id").fail(`the id "${s.id}" is ${ids.get(s.id)}'s too`);
    if (s.seen !== undefined && seen.has(s.seen))
      at.field("seen").fail(`the flag "${s.seen}" is ${seen.get(s.seen)}'s too`);
    ids.set(s.id, where);
    if (s.seen !== undefined) seen.set(s.seen, where);
  }
}

/** The whole length of a scene's shots, in seconds. */
export const lengthOf = (s: Scene): number => s.shots.reduce((n, x) => n + x.for, 0);

// ---- places: a mod's own maps laid inside the game's ----
//
// A scene's `map` names a place by its id: it plays while Link is in the place's area, and its points are in the place's
// own metres, moved to where the place lies. Link in a place is not in its game map: a scene of that map waits.

/** A place, read. */
export type Place = {
  readonly id: string;
  readonly map: string;
  readonly at: Point;
  readonly turn: number;
  readonly area?: {
    readonly x: readonly [number, number];
    readonly y?: readonly [number, number];
    readonly z: readonly [number, number];
  };
};

/** Ids a place may have: a scene's (lowercase words joined by "-"), so a scene's `map` tells one from a game map. */
export const PLACE = ID;

function readSpan(v: Json, at: At): readonly [number, number] {
  const [a, b] = list(v, at, { min: 2, max: 2 }).map((n, i) => number(n, at.index(i), { min: -100000, max: 100000 }));
  if (a > b) at.fail("wants its from first, then its to");
  return [a, b];
}

/** A place the mod gives (`where`: whose entry it is, for its faults). */
export function readPlace(where: string, v: Json): Place {
  const at = new At(where);
  const o = object(v, at, ["id", "map", "at", "turn", "area"]);
  const id = text(o.id, at.field("id"), { pattern: PLACE, max: 64 });
  const map = text(o.map, at.field("map"), { pattern: MAP, max: 64 });
  const point = optional(o, "at", at, (x, a) => {
    const [px, py, pz] = list(x, a, { min: 3, max: 3 }).map((n, i) =>
      number(n, a.index(i), { min: -100000, max: 100000 }),
    );
    return [px, py, pz] as Point;
  });
  const turn = optional(o, "turn", at, (x, a) => number(x, a, { min: -360, max: 360 })) ?? 0;
  const area = optional(o, "area", at, (x, a) => {
    const g = object(x, a, ["x", "y", "z"]);
    const y = optional(g, "y", a, readSpan);
    return { x: readSpan(g.x, a.field("x")), ...(y ? { y } : {}), z: readSpan(g.z, a.field("z")) };
  });
  return { id, map, at: point ?? [0, 0, 0], turn, ...(area ? { area } : {}) };
}

/** Whether a scene's `map` names a place (a scene's id) and not one of the game's maps (a name, capitalised). */
export const namesPlace = (map: string): boolean => PLACE.test(map);

/** The place Link is in: of those laid in the game map `map`, the one whose area holds him (the nearest area centre's
 *  where several do), else the first with no area; none out of every place. */
export function placeAt(
  places: readonly Place[],
  map: string | undefined,
  at: { readonly x: number; readonly y?: number; readonly z: number } | undefined,
): Place | undefined {
  if (!map) return undefined;
  let best: Place | undefined;
  let bestD = Infinity;
  for (const p of places) {
    if (p.map !== map || !p.area || !at) continue;
    const { x, y, z } = p.area;
    if (at.x < x[0] || at.x > x[1] || at.z < z[0] || at.z > z[1]) continue;
    if (y && at.y !== undefined && (at.y < y[0] || at.y > y[1])) continue;
    const d = Math.hypot(at.x - (x[0] + x[1]) / 2, at.z - (z[0] + z[1]) / 2);
    if (d < bestD) ((best = p), (bestD = d));
  }
  return best ?? places.find((p) => p.map === map && !p.area);
}

/** A point of the place's own, where it is in the game: turned by the place's turn, moved by its `at`. */
export function placedPoint(p: Place, q: Point): Point {
  const t = (p.turn * Math.PI) / 180;
  const [c, s] = [Math.cos(t), Math.sin(t)];
  return [q[0] * c + q[2] * s + p.at[0], q[1] + p.at[1], q[2] * c - q[0] * s + p.at[2]];
}

/** A turn (degrees about y) of the place's own, in the game: wrapped to -180 up to 180. */
const turned = (p: Place, face: number): number =>
  p.turn ? ((((face + p.turn + 180) % 360) + 360) % 360) - 180 : face;

/** A scene of a place, its points where the place lies in the game (its own metres in the file). Around an enemy, its
 *  shots are left as they are: metres from where the enemy is, itself in the game's (placedShot puts them there). */
export function placedScene(scene: Scene, p: Place): Scene {
  const pt = (q: Point) => placedPoint(p, q);
  return {
    ...scene,
    ...(scene.near ? { near: { ...scene.near, at: pt(scene.near.at) } } : {}),
    shots:
      scene.around === ENEMY
        ? scene.shots
        : scene.shots.map((s) => ({
            ...s,
            ...(s.eye ? { eye: pt(s.eye) } : {}),
            ...(s.look ? { look: pt(s.look) } : {}),
            ...(s.to ? { to: pt(s.to) } : {}),
            ...(s.link
              ? {
                  link: {
                    ...s.link,
                    ...(s.link.at ? { at: pt(s.link.at) } : {}),
                    ...(s.link.face !== undefined ? { face: turned(p, s.link.face) } : {}),
                  },
                }
              : {}),
          })),
    ...(scene.cinematic
      ? {
          cinematic: {
            ...scene.cinematic,
            origin:
              scene.cinematic.origin === ENEMY
                ? ENEMY
                : { at: pt(scene.cinematic.origin.at), face: turned(p, scene.cinematic.origin.face) },
          },
        }
      : {}),
  };
}

/** The places kept of those told, in their order: a place whose id an earlier one has is left out (`fault` says it). */
export function placesApart(
  told: readonly { readonly where: string; readonly place: Place }[],
  fault: (why: string) => void,
): Place[] {
  const kept = new Map<string, { where: string; place: Place }>();
  for (const t of told) {
    const was = kept.get(t.place.id);
    if (was) fault(`${t.where}: the place ${t.place.id} is ${was.where}'s already: left out`);
    else kept.set(t.place.id, t);
  }
  return [...kept.values()].map((k) => k.place);
}

// ---- the game's cutscenes ended early ----

/** Declares what the scene in `file` ends early (`ends`), from the mod's content module: each a flow patch, a check
 *  before the event it ends at while the flag is set. A flag of the mod's own (`:id`) stands in the flow as a content
 *  flag, which longshot/cinematics sets with it. A scene with no `ends` declares nothing. */
export function declareEnds(file: string): void {
  const scene = readScene(file, parsed(file, files.textSync(file)));
  scene.ends.forEach((e, k) => {
    if (e.while.startsWith(":")) flag({ id: endFlag(scene, k), kind: "bool" });
  });
  for (const p of endPatches([scene])) patch(p as Parameters<typeof patch>[0]);
}
