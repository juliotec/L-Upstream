# The navmesh: what the mods' navmesh queries use

How `longshot/nav` ([the guide](../../modding/nav.md)) is made in the game (`game_core::nav`, which implements
`game_api::NavGame` for `api::services::nav`), what was read of build `e0f3ccfa`, and what the runs showed. Addresses are
guest addresses, as in [`games/oot/sites.toml`](../../../games/oot/sites.toml).

## The game's navmesh

- Havok AI 2025.2 (`hkaiNavMesh`, `hkaiWorld`, its query mediators), under the game's own navmesh manager. The
  manager's object is held in the variable `0x84eaedb0` (`nav.manager`), 0 while the game has none.
- Each map's navmesh is a baked file, `Phive/NavMesh/<Map>.Nin_Ounce_NVN2.bphnm.zs` (a Havok tagfile in a small "Phive"
  header); Hyrule Field's are tiles, `Phive/StitchedNavMesh/<Field>/X<i>_Z<j>...`. A map's `GameBancParam.NavMeshMgrMode`
  picks one file or tiles.
- The manager's update, `f_80781b00` (x0 the manager), runs as a job (`f_80781ae0`'s delegate): it takes the manager's
  reader/writer lock (`+0x98`, its state `+0xc0`) exclusively, steps the navmesh world (`hkaiWorld::step`, `f_81f2e500`,
  through `f_81f2e278`), releases it, then takes and releases its other lock (`+0xc8`). Its one return comes after every
  release.
- An actor's `DynamicNavMesh` component (the Shadow Temple's paddle ship; the carrier of a mod's map's walking mesh,
  `content::collision::walking`) keeps its navmesh in a holder (the component's `+0x20`, made by the generator `f_83a07b10` or read from a file). The component's
  activation asks the manager to add it (`f_81140e20`, the holder's request word `+0`: bit 0 add, bit 1 remove, bit 2
  set the transform); the manager's update (`f_80bf54d0`) runs each request (`f_80bf3be0`): the add (`f_80bf43c0`)
  puts the navmesh in its world and places it with the transform the holder holds then
  (`hkaiStreamingCollection::setSectionTransform`, `f_81e0f0e0`), sets the holder's runtime index (`+0x18`) and marks it
  added this update (`+0xad` bit 0, cleared by `f_83a02da0` on a later update). The component's transform update
  (`f_82e14100`, from the actor's component dispatch `f_82c3fab0`; a still actor runs it only in its first few frames,
  and on a move) copies the body's transform into the holder (`f_839fb970`, `+0x28`, and a set-transform request), but
  the game dropped it while the holder was not yet added (index -1) or added only this update. A carrier whose every
  such update came before then kept its navmesh at the origin for the session (about one load in three: no face near
  any query). The core's `nav.transformUnadded` (`game_core::fixes::navmesh_place`) lets the update of a holder not
  yet added copy the transform, so the add places the navmesh where its actor is.

## The closest point (`nav.closest`)

`f_80542dc0` (`nav.closest`): x0 the manager, x1 a request, x2 the point out (`float[3]`), x3 0 (or a face's info out);
w0 whether a point was found. It takes the manager's lock shared, hands the manager's query object (`[[mgr] + 0x158]`,
its vtable `+0x20`) a query built from the request, and releases the lock. The game's callers (the AI node
`QueryGetClosestNavMeshPoint`'s `f_80545ca0`, the movement code's `f_80855f80`, `f_8041dc20`, about twenty in all) build
the request on their stack (`game_core::layout::nav`):

| Offset | What | The AI node's | A mod's |
|---|---|---|---|
| `+0x00` | the asker's character type (i32), an index into the map's character types | its path-finding component's `+0xc0` | 0, the map's first |
| `+0x04` | the position (three floats) | the node's input | the position asked |
| `+0x10` | how far to look, along the ground and up and down alike (a float) | the node's input | the radius asked |
| `+0x18` | a face filter | 0: the call puts the game's default, `0x84eaeea0`, in its place | 0 |
| `+0x20` | the asker's own navmesh object, whose cuts the query passes over | its component's `+0x50` | 0 |
| `+0x28` | 16 bits of flags | 0 | 0 |

**Where it is made.** The call takes the manager's lock shared, and the update holds it exclusively while it steps the
navmesh world, which may wait on job batches the main thread runs: a query from the main thread could wait on an update
that waits on the main thread (the reason `world.ray` is cast after the physics step). So a mod's query is asked on the
main thread (`game_core::nav::ask`), made at the update's return on the update's own thread (the site `nav.updated`,
`f_80781b00`'s return; its signature the step's call at `+0x104`), with every lock released, and taken at a later
serial point (`take`). The game's own readers (the AI's query nodes, the movement code) take the same lock shared from
their own threads all the while. The hand-over is the rays' (`game_core::rays`): fixed slots, no lock; with nothing
asked the site is off. Each update makes at most 32 closest points across all mods, starting at a rotating slot; the
rest wait for a later update, subject to the service's four-frame timeout. Paths have a limit and a rotating slot of
their own (below), so neither kind keeps the other waiting.

## The path search (`nav.path`)

`hkaiPathfindingUtil::findPath` (`f_81e9b600`, `nav.findPath`: x0 a streaming collection, x1 a `FindPathInput`, x2 a
`FindPathOutput`) is Havok's search; the game's path requests reach it through the world's request processing
(`f_81f32e60` → `f_81f336c0`), which hands it the world's streaming collection, `[world + 0x158]`. The world is the
manager's `[manager + 0]` (its update steps it: `f_80781b00` → `f_81f2e278(world)`). A mod's path is made as the
closest point is (on the update's thread, at its return) and as `f_81f336c0` makes one (`game_core::layout::nav`):

- The input (0x120 bytes) by its constructor, `f_81e9a9e4` (`nav.pathInput`; the navigator `f_81f0ec80` allocates
  and makes one so): its start point at `+0x20` (a position, its face's packed key at `+0x30`, its up vector at
  `+0x40`, a flag byte at `+0x50`); its goals a Havok array at `+0x60` of 64-byte points (the same
  fields); how far each end's face is looked for at `+0x70` and `+0x74` (the navigator writes its agent's; the
  constructor 2 and 2); the most nodes opened at `+0x7c` (the constructor 100000, the navigator 10000). Both ends'
  keys are left -1 and their flag bytes 0 as the navigator leaves them (`f_81e9b320` writes a point so): the search
  finds their faces (`f_81e9e110`: a set flag takes the key as the face, and -1 is then no face). Each point's up
  vector is the navigator's own (`[navigator + 16]`, the world's up, (0, 1, 0)): the constructor leaves the start's
  zero, and along a zero up no face is found (status 5, nothing visited). Longshot gives both ends as `nav.closest`'s
  points: with Link's own position, 7 cm off the navmesh, 22 searches of 22 in Hyrule Field ended with status 5; from the
  closest point the same goals were reached. The layer at `+0x90` (the navigator's
  `[navigator + 136]`) must be a navmesh instance's (`f_81e10100`: an instance of the collection whose navmesh's
  `+388` is it); Kakariko's one instance and Hyrule Field's nine are layer 0, the constructor's. Its
  search buffers (`+0xf8` to `+0x110`, which `f_81e9b4b8` gives it from the world's) are left 0.
- The output (0x90 bytes) allocated by Havok's allocator, the table in `0x84ca78c0` (`nav.allocator`; its first
  function, w0 0, x1 the size's word, w2 0), and made by its constructor `f_81ea1278` (`nav.pathOutput`): reference
  counted (`+0x10`), released by `f_803bd7e4` (`nav.release`: the last reference deletes it through its vtable's
  slot 3). Its constructor sets four Havok arrays, at `+0x40` (the goal reached: one 32-byte entry, a position and its
  face's key), `+0x50` (the path: 0x30-byte points, `hkaiPath::PathPoint`: a position, a normal, its edge's data, its
  section, flags; the start first), `+0x70` (empty in every run) and `+0x80` (the edges passed, 8-byte keys); then
  at `+0x60` the nodes opened (u32), `+0x64`, the path's length (f32, `FLT_MAX` for none) at `+0x68` and the status
  (u16) at `+0x6c`: 1 found, 5 an end with no face.

**Its cost.** The search runs on the update's own thread, so the navmesh's update ends that much later. One opens at
most 10,000 nodes (`PATH_ITERATIONS`), the navigator's own limit. A mod asks at most four paths a frame and has at most
eight waiting. An update makes at most four, one after the other, and no more once they have taken 1 ms together
(`PATHS_TIME`), so the worst one makes a single long search after less than 1 ms of others. A path waits its turn for
as long as paths are being answered: it is given up once none was for four frames. The log gives the first four searches' time, then each longest one yet from 1 ms up.

## Runs

- **`nav.path`'s cost** (2026-12-25, a test build, the game windowed at 60 fps on Linux, Hyrule Field). A search for a
  goal 40 m away opened 7,300 to 9,400 nodes when it reached it, else all 10,000: 7.7 ms in the middle, 13.1 ms at most
  (18.0 ms in an earlier run). Its thread is not the frame's: with one such search asked every frame, over 295 frames,
  the middle frame took 0.1 to 0.2 ms longer than with none, and the one longer than 95 of 100 took 1.0 to 1.4 ms
  longer. With 1,000 nodes at most (1.3 ms) none of eight 40 m paths was complete, and four of eight at 20 m.
- **`nav.path`** (2026-12-06, build `840b653a8`+, the dev game in Kakariko, Link at (-119.0, 96.7, 58.7)): to points
  6, 6 and 18 m away found by `nav.closest`: status 1, lengths 5.97, 5.64 and 29.45 m, 5, 2 and 10 points, the
  first Link's; to a point off the navmesh, status 5 and none. Before the up vector was given: every path status 5.

- **`nav.closest`** (2026-11-28, build `e0f3ccfa`, sandboxed, headless; a probe mod's test in Kokiri Forest, Link at
  (-46.09, 118.44, 15.39)): from Link, the point 0.05 m below his feet; from 1.5 m above him (radius 3), the ground
  below, 1.55 m away; from 30 m above (radius 2), null; 40 queries in one frame along a 20 m line 1 m up (radius 4),
  each settled: 34 points, 6 null where the line left the walkable ground. Each point was made at the update's return
  site. (A null does not say whether nothing was near or the 4 frames ran out.) 70 asked in one frame: 64 asked, the
  other 6 thrown as a `LimitError` when asked. The same again after a rebase. A mod's request as
  built here (type 0, no object, the default filter) is answered as the game's own are.
- **The runtime bake** (2026-11-28, headless): a content copy of the Shadow Temple boat with its
  `DynamicNavMeshParam.NavMeshSourceFileName` emptied had its navmesh generated by the game while it ran (206 stack
  samples in the generator, `f_82e13bf0` → `f_83a07b10` → `f_83a086a0` → `f_83a0b3e0`, about 1.5 s, on the actor
  creation thread `BaseProcCreateAndDeleteThread`, no frame stalled); with the file name kept it loaded its file. So an
  actor's navmesh can be baked from its own collision at runtime (its generator's settings, and whether the mesh joins
  the map's, are still to read).

## What comes next

Present in `main`, each a candidate for a call: path requests (the AI's `OneShotPathfindingRequestPath`, `f_803fc940`;
`hkaiPathfindingUtil`), line of sight along the navmesh (`QueryPathfindingCheckLineOfSight`, `f_805466c0`), a cast along
it (`QueryPathFindingNavMeshCharacterCastRay`), cuts (the actors `NavMeshCutBoxArea` and `NavMeshCutCylinderArea`;
`hkaiNavMeshCutter`), painted materials (`hkaiMaterialPainter`), dynamic user edges (jump and climb links), and an
actor's path-finding component (`ExecutePathfindingSetDesiredSpeedPerSec`, `...SetGoalReachedDistance`,
`QueryPathfindingGetState`) to move one along a path. Each of the game's query nodes takes the same manager's lock
shared; the same site serves them.
