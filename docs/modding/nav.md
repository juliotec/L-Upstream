# The navmesh

`longshot/nav` asks the game's navmesh: the surfaces its characters can walk on, as its own AI sees them. The navmesh
is the game's, baked for each map (and the moving ones some actors carry), with the cuts the game makes in it while it
runs (a door shut, a platform moved). The reference has each call's signature ([reference](reference.md#longshotnav));
how it is made in the game is [docs/dev/reference/nav.md](../dev/reference/nav.md).

## The closest point

```ts
import nav from "longshot/nav";
import player from "longshot/player";

const here = player.state()!.position;
const p = await nav.closest(here);                          // within 2 m
if (p) log.info(`stand at ${p.position.x}, ${p.position.y}, ${p.position.z} (${p.distance} m away)`);
const ground = await nav.closest({ ...here, y: here.y + 5 }, { radius: 8 });   // the walkable ground below a spot
```

- `nav.closest(position, { radius })` settles with the point on the navmesh closest to `position`, looked for within
  `radius` metres of it (along the ground and up and down alike: more than 0, at most 50; left out, 2), as a
  `NavPoint`: the point and its distance from `position`.
- Null when no navmesh is within the radius, when the game has none now (the title screen, a load, a map with no
  navmesh), or when it was not made within 4 frames (a pause, a load, or a backlog of queries).
- It needs `state.read`. At most 64 queries a frame a mod.
- It settles at a later frame: up to 32 closest points across all mods are made per navmesh update, on that update's
  own thread, as the game answers its own AI. Others wait for a later update.
- The navmesh asked is the one for the map's first kind of character, with every cut the game has made in it.

Uses: put an actor you spawn where a character could stand (`actors.spawn` at the point), check that a spot is on
walkable ground, snap a marker or a camera target to the ground.

**Preview**: `has("nav.closest")` says whether this game build answers it.

In `mod test`, the fake game has no navmesh at first (`has("nav.closest")` is false). `game.navmesh(areas)` gives it
one of flat walkable areas, each `{ min: { x, z }, max: { x, z }, y }`; a query is answered at the frame's end with the
closest point of them within its radius (null past it), and `game.navmesh([])` is a map without any:

```ts
game.navmesh([{ min: { x: -30, z: 25 }, max: { x: -10, z: 45 }, y: 1.5 }]);   // the arena's ground 1.5 m up
```

## Paths

```ts
import nav from "longshot/nav";

const way = await nav.path(here, there);                    // each end within 2 m of the navmesh
if (way) {
  log.info(`${way.points.length} points, ${way.length.toFixed(1)} m${way.complete ? "" : " (as near as it got)"}`);
  for (const p of way.points) { /* walk to p */ }
}
```

- `nav.path(from, to, { radius })` settles with the way along the navmesh from `from` to `to`, as the game's own
  characters' paths are found (Havok's path search, the one the game's path requests run): a `NavPath`, its `points`
  from the start to the end (each on the navmesh, where the way turns; 256 at most), its `length` along them, and
  `complete`, false when it ends as near the goal as the search came (a goal past a cut, or too far) or was cut at 256
  points.
- `complete` does not say who fits: the search is given no walker's width (`radius` is only how far from each end the
  navmesh is looked for), and the navmesh is the one of the map's first character type. The game's own characters look
  for ways with a radius of theirs: most villagers 0.5 m, a Stalfos of the child's time 0.7 m. To know whether one gets
  through a doorway, send one.
- A search opens 10,000 of the navmesh's faces at most. Over a long way, or on ground with many small faces, it can end
  short: walk to its end, then ask again from there. On open ground even 40 m can.
- Each end is brought onto the navmesh first, to `closest`'s point within `radius` metres of it (left out, 2).
- Null when an end has no navmesh within the radius, when no way joins them, when the game has none now, or when no
  path was answered for 4 frames (a pause or a load).
- An update makes at most 4 paths across all mods, and no more once they have taken 1 ms. Long searches are then made
  one an update: of several asked in one frame, the last is answered some frames later. They keep no `closest` waiting.
- At most 4 paths a frame a mod, and 8 waiting for their answer (one more is a `LimitError`); and 64 queries a frame,
  `closest`'s and `path`'s together. For many characters, ask for one or two of them each frame in turn, and keep each
  one's path until its next. It needs `state.read`.

Uses: walk a spawned character from one spot to another around walls (move it along the points), check that a spot can
be reached, measure how far it is on foot.

**Preview**: `has("nav.path")` says whether this game build answers it. The fake game's `game.navmesh(areas)` answers
it too, with the same cut at 256 points: straight within one area, and from one area to another through the middle of where they meet (their edges
touching or overlapping, their heights within half a metre); null when no area joins the ends.

## What is not here yet

Line of sight along the navmesh, cuts and marked areas of a mod's own, and moving an actor along a path are the next
calls ([docs/dev/reference/nav.md](../dev/reference/nav.md#what-comes-next) has what the game offers
for them).
