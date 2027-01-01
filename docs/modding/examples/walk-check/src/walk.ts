// Walk Check's walk: the ground around Link swept by the game's own collision, place by place, and drawn (see main.ts).

import type { RayHit, RayOptions, ShapeHit, Vec3, WorldShape } from "longshot";
import log from "longshot/log";
import type { CastShape } from "longshot/world";

const REACH = 10;       // places out from Link
const APART = 1;        // metres between two
const HEIGHT = 1.1;     // the body's, above the steps, metres
const BODY: CastShape = { kind: "capsule", radius: 0.3, height: HEIGHT };
const STEP = 0.5;       // the highest step, metres
const CLIMB = 2.2;      // the highest ledge he climbs, metres
const STEEP = 0.5;      // the least a floor's normal points up: steeper than 60 degrees he slides
const FALL = 20;        // how far down ground is looked for
const AT_ONCE = 16;     // ways walked together (at most four casts a way, one after the other: at most 64 a frame)
const MOST = 1900;      // shapes drawn (a mod has 2,000)
const SOLID: RayOptions = { characters: false, water: false };

interface Place { x: number; z: number; at: Vec3 }
interface Way { from: Place; x: number; z: number; to: Vec3 }

/** Where the walk starts, the game's casts it asks and the lines it draws (Link's place, `longshot/world`'s and
 * `longshot/gfx`'s; a test gives its own). */
export interface Ask {
  /** Where Link stands, or nothing with no Link. */
  start(): Vec3 | undefined;
  cast(shape: CastShape, from: Vec3, to: Vec3, options: RayOptions): Promise<ShapeHit | null>;
  ray(from: Vec3, to: Vec3, options?: RayOptions): Promise<RayHit | null>;
  /** A line drawn over the scene. */
  line(from: Vec3, to: Vec3, color: string): WorldShape;
}

const shapes: WorldShape[] = [];
let run = 0;   // the check that is being made: a later one, a map change or a clear ends it
let shown = false;   // a check was started and not cleared since (it may have drawn nothing)

function draw(ask: Ask, from: Vec3, to: Vec3, color: string) {
  if (shapes.length < MOST)
    shapes.push(ask.line(from, to, color));
}

/** Whether a check was started and not cleared since. */
export const isShown = () => shown;

/** Ends the check being made, and takes away what it drew. */
export function clear() {
  run++;
  shown = false;
  for (const s of shapes.splice(0))
    s.release();
}

const over = (p: Vec3, h: number): Vec3 => ({ x: p.x, y: p.y + h, z: p.z });

/** One way walked: the place it comes to, what is in the way (something solid, or ground too steep to stand on), or that
 * its ground ends; null when the game was not asked.
 *
 * Level first. Something in the way may be ground that rises: a ramp, or a ledge he climbs. So the ground of the next
 * place is looked for from as high as he climbs, and the body swept there again at that ground's height, then as high as
 * he climbs (over a low wall): a wall is what stops it at each. */
async function walk(ask: Ask, way: Way): Promise<{ place: Vec3 } | { wall: { position: Vec3 } } | "ends" | null> {
  const sweep = (up: number) => {
    const middle = up + STEP + HEIGHT / 2;
    return ask.cast(BODY, over(way.from.at, middle), over(way.to, middle), SOLID);
  };
  const wall = await sweep(0);
  if (!wall)
    return null;
  const ground = await ask.ray(over(way.to, wall.hit ? CLIMB : STEP), over(way.to, -FALL), SOLID);
  if (!ground)
    return null;
  if (!ground.hit)
    return wall.hit ? { wall } : "ends";
  const steep = ground.normal.y < STEEP;
  // (down a steep slope the body meets nothing, and he slides)
  if (!wall.hit)
    return steep ? { wall: ground } : { place: ground.position };
  if (steep)
    return { wall };
  const rise = ground.position.y - way.from.at.y;
  for (const up of rise > 0 ? [rise, CLIMB] : [CLIMB]) {
    const above = await sweep(up);
    if (!above)
      return null;
    if (!above.hit)
      return { place: ground.position };
  }
  return { wall };
}

/** Walks the ground around Link and draws it; nothing is asked with no Link to walk from. */
export async function check(ask: Ask) {
  const start = ask.start();
  if (!start)
    return;
  clear();
  shown = true;
  const mine = run;
  // (the heights of the places reached at each x, z: a mezzanine over a floor is another place, not the same one again)
  const placed = new Map<string, number[]>([["0,0", [start.y]]]);
  const known = (key: string, y: number) => placed.get(key)?.some((h) => Math.abs(h - y) <= STEP) ?? false;
  let reached = 1;
  let todo: Place[] = [{ x: 0, z: 0, at: start }];
  let walls = 0, ends = 0;
  while (todo.length) {
    const ways: Way[] = [];
    for (const from of todo)
      for (const [dx, dz] of [[1, 0], [-1, 0], [0, 1], [0, -1]] as const) {
        const x = from.x + dx, z = from.z + dz;
        // (walked even to an x, z reached already: its landing, once the ray finds it, says whether it is another place)
        if (Math.abs(x) > REACH || Math.abs(z) > REACH)
          continue;
        ways.push({ from, x, z, to: { x: from.at.x + dx * APART, y: from.at.y, z: from.at.z + dz * APART } });
      }
    todo = [];
    for (let k = 0; k < ways.length; k += AT_ONCE) {
      const some = ways.slice(k, k + AT_ONCE);
      let came: Awaited<ReturnType<typeof walk>>[];
      try {
        came = await Promise.all(some.map((way) => walk(ask, way)));
      } catch (e) {
        // (the game's casts are shared among the mods: a full queue fails one here though this mod is within its own)
        if (run === mine) {
          clear();
          log.warn(`walk check stopped: ${e instanceof Error ? e.message : e}`);
        }
        return;
      }
      if (run !== mine)
        return;
      // (the game asked nothing for a while, as when it is paused: what is drawn would look like all there is)
      if (came.includes(null)) {
        clear();
        log.warn("walk check stopped: the game did not answer (is it paused?)");
        return;
      }
      for (const [i, way] of some.entries()) {
        const c = came[i], from = over(way.from.at, 0.1), key = `${way.x},${way.z}`;
        if (!c)
          continue;   // (a way not asked stopped the check above)
        if (c === "ends") {
          ends++;
          draw(ask, over(way.to, 0.1), over(way.to, 1.5), "#ff3030");
          draw(ask, from, over(way.to, 0.1), "#ff3030");
        } else if ("wall" in c) {
          walls++;
          draw(ask, over(c.wall.position, -0.4), over(c.wall.position, 0.4), "#ffd030");
        } else if (!known(key, c.place.y)) {
          // (one green line to each place, the first way there: the shapes go further)
          draw(ask, from, over(c.place, 0.1), "#40e060");
          placed.set(key, [...(placed.get(key) ?? []), c.place.y]);
          reached++;
          todo.push({ x: way.x, z: way.z, at: c.place });
        }
      }
    }
  }
  log.info(`walk check: ${reached} places walked, ${walls} ways blocked, ${ends} where the ground ends`);
}
