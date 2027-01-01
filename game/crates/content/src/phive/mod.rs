//! A map's collision written as the game stores it: a Phive static compound (`.bphsc`), the file the game loads a
//! map's static collision from (`Phive/StaticCompoundBody/<folder>/<map>.Nin_Ounce_NVN2.bphsc`).
//!
//! The game bakes every static actor's collision into its map's compound, so a map of a mod's own has none unless its
//! compound is written: this writes one from solid boxes and the game's actors placed in it. The map's actor holds
//! the solids' bodies (one a mesh), on the ground's layer (6) with the ground's material (7, sub material 5); each
//! game actor placed has its own actor (its placement's hash), holding its bodies, each of its own layer and
//! property ([`shapes::Body`]), as Kakariko's compound holds each of its trees: what the player bumps into is its
//! actor's (a tree that shakes when Link rolls into it).
//!
//! The file (version 2, type 2, 160 section slots, each section on 8 bytes; offsets and sizes little-endian):
//!
//! | Section | What |
//! |---|---|
//! | 0 | the head, 51888 bytes: 4096 entity groups (six bytes: `00 00 00 <layer> 00 00`, one a layer its bodies are on, unused `00 00 00 ff ff 00`), 4096 sensor groups, the counts at 49152 (entity bodies, sensor bodies, entity groups, sensor groups, actors, bodies, properties twice), the water counts at 49208 (four u16: boxes the second), 64 placement slots (40 bytes, an unused one's id 0xffff), the name at 51744 (128 bytes), the water a map makes at 51872 (four u32: boxes, cylinders, the third kind, a fourth; the game makes as many as these say, none at 0) |
//! | 1 | actors, 32 bytes: first and last body (i32; -1 and -1 for one of no body: a water plane), the Banc hash (u64), the SRT hash (u32: a placement's own, the map's 0), 12 reserved |
//! | 2 | the actors' hashes as an open-addressed map: twice as many slots as actors, a hash's slot its value modulo the slots, probing forward |
//! | 3 | each slot's actor (u16) |
//! | 4 | bodies, 20 bytes: index, info (sensor, layer, sub layer, persistence: a byte each; persistence 2 a body its actor drives, 1 the others), actor (u16), instance (u16), first property, property count |
//! | 5 | properties: material, sub material (u32 each), user shape tags (u64) |
//! | 6 | properties: the layers and sub layers it hits (u64 each) |
//! | 7 | properties: 16 zero bytes each (one property a body here: each primitive of a mesh its first) |
//! | 8-10 | empty |
//! | 11.. | one shape tagfile a group, in the head's order of groups (the game reads as many as it has groups, entity then sensor: the next section is its water) ([`tagfile`]: an `hknpCompoundShape` of the group's bodies, an instance's shape tag its body's index, a body's instance its place in its group's) |
//! | then | its water boxes when it has any (their count the u16 at 49210): 72 bytes each, then 8 zero bytes |
//! | then | two empty (a field tile's transform and terrain mesh, which a room has not) |
//!
//! A water box (as Kokiri Forest's stream and Zora's Domain's pools are written): 8 zero bytes, 1.0, its size
//! (x, y, z), its rotation (x, y, z radians), its actor's translate (the centre of the box's top: the water's surface,
//! the box hanging below it; measured in the game: a box of size 8, 4, 8 at y 104 is water from 100 to 104, 4 m wide), the material 28 (water) and a zero u32, the
//! placement hash of the actor it belongs to (Zora's Domain's: each of its water planes'), 8 zero bytes. A record of
//! no actor's (hash 0) makes water too (Jabu-Jabu's Belly has one). The game makes only as many as the counts after
//! the name say (the u32s at 51872): at 0 it reads the records and makes none.
//!
//! Found by reading the game's files (the counts and tables of a room's compound written again byte for byte from
//! its parts) and in the game: Link stands on written floors and walls stop him.
//!
//! **What runs.** [`edit`], and [`shapes`]: a map of a mod's own has the shapes of the game's actors placed in it
//! ([`crate::collision::scenery`]), written by [`crate::collision`]'s writer. What writes a whole compound here (this
//! module's items, `mesh`, `schema`, `tagfile`) is built for the tests only, which edit the compounds it writes.

pub mod edit;
#[cfg(test)]
mod mesh;
#[cfg(test)]
mod schema;
pub mod shapes;
#[cfg(test)]
mod tagfile;

#[cfg(test)]
/// A solid box: its centre, its size (metres), its turn about the up axis (radians), its surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Solid {
    /// Its centre, in the map's metres.
    pub centre: [f64; 3],
    /// Its size along its own axes, in metres.
    pub size: [f64; 3],
    /// Its turn about the up axis, in radians (as a placement's rotation: x' = x cos + z sin).
    pub turn: f64,
    /// What it is and hits: [`shapes::Surface::GROUND`], or that of the game's material presets it names (the
    /// game's lava, a pit's floor: [`shapes::Config::surface`]).
    pub surface: shapes::Surface,
}

#[cfg(test)]
impl Solid {
    /// A box of the ground's surface.
    #[must_use]
    pub fn ground(centre: [f64; 3], size: [f64; 3], turn: f64) -> Solid {
        Solid { centre, size, turn, surface: shapes::Surface::GROUND }
    }
}

#[cfg(test)]
/// A box of water as the game's maps write theirs: one a water plane actor's, which makes its body from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Water {
    /// Where its actor is placed (the actor's translate): the centre of its top, the water's surface.
    pub at: [f64; 3],
    /// Its size along its own axes, in metres, hanging below `at`.
    pub size: [f64; 3],
    /// Its turn about the up axis, in radians (its actor's).
    pub turn: f64,
    /// Its actor's placement hash (its `Phive.Placement.ID`).
    pub actor: u64,
}

#[cfg(test)]
/// A game's actor placed in the map: its placement's hash and its bodies, placed.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    /// Its placement's hash (its `Phive.Placement.ID`; its SRT hash this hash's low word, as content.map writes it).
    pub hash: u64,
    /// Its bodies where it is placed.
    pub bodies: Vec<shapes::Body>,
}

#[cfg(test)]
/// The material of water (a water box's).
const WATER: u32 = 28;

#[cfg(test)]
/// The entity layer of a mod's solids: the game's ground's.
const LAYER: u8 = 6;
#[cfg(test)]
const HEAD: usize = 51888;
#[cfg(test)]
const SLOTS: usize = 160;

#[cfg(test)]
/// The static compound of a map named `name` whose collision is `solids` (held by its actor `actor`, a placement
/// hash) and the game's actors placed in it (`placed`, [`shapes`]), and whose water is `waters`.
pub fn static_compound(
    name: &str,
    actor: u64,
    solids: &[Solid],
    placed: &[Placed],
    waters: &[Water],
) -> Result<Vec<u8>, String> {
    if waters.len() > u16::MAX as usize {
        return Err(format!("{} water boxes: a compound holds at most {}", waters.len(), u16::MAX));
    }
    if name.len() > 127 {
        return Err(format!("a map's name of {} bytes is too long for its compound", name.len()));
    }
    // (each body: its mesh, its property, layer and persistence, its actor (0 the map's, then each placed one's))
    struct Made {
        mesh: mesh::Mesh,
        surface: usize,
        layer: u8,
        persistence: u8,
        actor: usize,
    }
    // (the solids' meshes, those of each surface apart, the ground's first: one property a mesh)
    let mut surfaces = vec![shapes::Surface::GROUND];
    for s in solids {
        if !surfaces.contains(&s.surface) {
            surfaces.push(s.surface);
        }
    }
    let mut made: Vec<Made> = Vec::new();
    for (k, surface) in surfaces.clone().iter().enumerate() {
        let these: Vec<Solid> = solids.iter().filter(|s| s.surface == *surface).copied().collect();
        if !these.is_empty() {
            made.extend(mesh::meshes(&these)?.into_iter().map(|m| Made {
                mesh: m,
                surface: k,
                layer: LAYER,
                persistence: 1,
                actor: 0,
            }));
        }
    }
    for (k, p) in placed.iter().enumerate() {
        for b in &p.bodies {
            let surface = surfaces.iter().position(|s| *s == b.surface).unwrap_or_else(|| {
                surfaces.push(b.surface);
                surfaces.len() - 1
            });
            for m in mesh::quad_meshes(&b.quads)? {
                made.push(Made { mesh: m, surface, layer: b.layer, persistence: b.persistence, actor: k + 1 });
            }
        }
    }
    if made.is_empty() || made.len() > 4096 {
        return Err(format!("{} meshes: a compound holds 1 to 4096", made.len()));
    }
    let bodies = made.len();
    let mut layers: Vec<u8> = Vec::new();
    for m in &made {
        if !layers.contains(&m.layer) {
            layers.push(m.layer);
        }
    }
    // (a tagfile a group: each layer's bodies, their tags their indices; a body's instance its place in its group's)
    let mut place = vec![0u16; bodies];
    let shapes: Vec<Vec<u8>> = layers
        .iter()
        .map(|&l| {
            let mine: Vec<usize> = (0..bodies).filter(|&k| made[k].layer == l).collect();
            for (n, &k) in mine.iter().enumerate() {
                place[k] = n as u16;
            }
            let instances: Vec<_> =
                mine.iter().map(|&k| tagfile::Instance { mesh: &made[k].mesh, tag: k as u16 }).collect();
            tagfile::compound(&instances)
        })
        .collect();
    let mut head = vec![0u8; HEAD];
    for (table, layers) in [(0, &layers[..]), (24576, &[][..])] {
        for i in 0..4096 {
            let e = match layers.get(i) {
                Some(&l) => [0, 0, 0, l, 0, 0],
                None => [0, 0, 0, 0xff, 0xff, 0],
            };
            head[table + 6 * i..table + 6 * i + 6].copy_from_slice(&e);
        }
    }
    // (its actors: the map's, holding the solids' bodies, each game actor placed, holding its own, then each water
    // plane's, of no body, as Zora's Domain's planes (but one already there: a placed actor's))
    let mut all: Vec<u64> = std::iter::once(actor).chain(placed.iter().map(|p| p.hash)).collect();
    let rows = all.len();
    let planes: Vec<u64> = waters.iter().map(|w| w.actor).filter(|h| !all[1..].contains(h)).collect();
    all.extend(planes);
    // (the counts: entity bodies, sensor bodies, entity groups, sensor groups, actors, bodies, properties twice; the
    // game's every file has the first two adding to the sixth)
    let props = surfaces.len();
    for (k, v) in [bodies, 0, layers.len(), 0, all.len(), bodies, props, props].into_iter().enumerate() {
        head[49152 + 4 * k..49156 + 4 * k].copy_from_slice(&(v as u32).to_le_bytes());
    }
    for k in 0..63 {
        head[49248 + 40 * k..49250 + 40 * k].copy_from_slice(&[0xff, 0xff]);
    }
    head[49210..49212].copy_from_slice(&(waters.len() as u16).to_le_bytes());
    head[51744..51744 + name.len()].copy_from_slice(name.as_bytes());
    // (the water the game makes of the file: its boxes, no cylinder; at 0 the records are read and none is made)
    head[51872..51876].copy_from_slice(&(waters.len() as u32).to_le_bytes());
    // (the bodies are in their actors' order, as made: each actor's first and last, -1 and -1 for one of none)
    let mut actors = Vec::new();
    for (k, &h) in all.iter().enumerate() {
        let mine: Vec<usize> = (0..bodies).filter(|&i| k < rows && made[i].actor == k).collect();
        let (first, last) = match (mine.first(), mine.last()) {
            (Some(&f), Some(&l)) => (f as i32, l as i32),
            _ => (-1, -1),
        };
        actors.extend(first.to_le_bytes());
        actors.extend(last.to_le_bytes());
        actors.extend(h.to_le_bytes());
        // (its SRT hash: a placement's, its hash's low word as content.map writes it; the map's own 0)
        actors.extend((if k == 0 { 0 } else { h as u32 }).to_le_bytes());
        actors.extend([0; 12]);
    }
    // (the actors' hashes: a map of twice as many slots, each at its hash's slot or the next free one after, and each
    // slot's actor; 0 an empty slot's hash)
    let slots = 2 * all.len();
    let (mut map, mut index) = (vec![0u8; 8 * slots], vec![0u8; 2 * slots]);
    for (k, &h) in all.iter().enumerate() {
        if h == 0 || all[..k].contains(&h) {
            return Err(format!("a compound's actor hash {h:#x} is 0 or twice"));
        }
        let mut slot = (h % slots as u64) as usize;
        while map[8 * slot..8 * slot + 8] != [0; 8] {
            slot = (slot + 1) % slots;
        }
        map[8 * slot..8 * slot + 8].copy_from_slice(&h.to_le_bytes());
        index[2 * slot..2 * slot + 2].copy_from_slice(&(k as u16).to_le_bytes());
    }
    // (as the game pads it, when it has more than the one actor)
    if all.len() > 1 {
        index.resize(index.len().div_ceil(16) * 16, 0);
    }
    let mut table = Vec::new();
    for (k, m) in made.iter().enumerate() {
        table.extend((k as u32).to_le_bytes());
        table.extend([0, m.layer, 0, m.persistence]);
        table.extend((m.actor as u16).to_le_bytes());
        table.extend(place[k].to_le_bytes());
        table.extend((m.surface as u32).to_le_bytes());
        table.extend(1u32.to_le_bytes());
    }
    let (mut props, mut hits) = (Vec::new(), Vec::new());
    for s in &surfaces {
        props.extend(s.material.to_le_bytes());
        props.extend(s.sub.to_le_bytes());
        props.extend(s.tags.to_le_bytes());
        hits.extend(s.layers.to_le_bytes());
        hits.extend(s.sublayers.to_le_bytes());
    }
    let blank = vec![0u8; 16 * surfaces.len()];
    let mut water = Vec::new();
    for w in waters {
        water.extend([0; 8]);
        let f = [1.0, w.size[0], w.size[1], w.size[2], 0.0, w.turn, 0.0, w.at[0], w.at[1], w.at[2]];
        for v in f {
            water.extend((v as f32).to_le_bytes());
        }
        water.extend(WATER.to_le_bytes());
        water.extend([0; 4]);
        water.extend(w.actor.to_le_bytes());
        water.extend([0; 8]);
    }
    if !waters.is_empty() {
        water.extend([0; 8]);
    }
    let mut sections: Vec<&[u8]> = vec![&head, &actors, &map, &index, &table, &props, &hits, &blank, &[], &[], &[]];
    sections.extend(shapes.iter().map(Vec::as_slice));
    if !waters.is_empty() {
        sections.push(&water);
    }
    sections.extend([&[][..], &[][..]]);
    let start = (12 + 8 * SLOTS).div_ceil(16) * 16;
    let mut out = vec![0u8; start];
    let (mut offs, mut sizes) = (vec![0u32; SLOTS], vec![0u32; SLOTS]);
    for (i, s) in sections.iter().enumerate() {
        while !out.len().is_multiple_of(8) {
            out.push(0);
        }
        offs[i] = out.len() as u32;
        sizes[i] = s.len() as u32;
        out.extend(*s);
    }
    out[..12].copy_from_slice(&[b'P', b'h', b'i', b'v', b'e', 0, 2, 2, 0xff, 0xfe, 2, SLOTS as u8]);
    for i in 0..SLOTS {
        out[12 + 4 * i..16 + 4 * i].copy_from_slice(&offs[i].to_le_bytes());
        out[12 + 4 * SLOTS + 4 * i..16 + 4 * SLOTS + 4 * i].copy_from_slice(&sizes[i].to_le_bytes());
    }
    Ok(out)
}

#[cfg(test)]
/// A mesh shape's own file (`.bphsh`, `Phive/Shape/Dcc/<name>.Nin_Ounce_NVN2.bphsh.zs`, named by a ShapeParam's
/// `PhshMesh`), as the game's are: a `Phive` head of four sections (the tagfile of one `hknpMeshShape`; its
/// properties, 16 bytes each: material, sub material, user shape tags; what each hits, 16 bytes each: layers, sub
/// layers; an empty one), the mesh of `quads` in the shape's own space, each quad with its property (its index in
/// `surfaces`). [`shapes::mesh_file`] and [`shapes::mesh_surfaces`] read it back.
pub fn mesh_shape_file(quads: &[(usize, shapes::Quad)], surfaces: &[shapes::Surface]) -> Result<Vec<u8>, String> {
    if quads.is_empty() {
        return Err("a mesh shape of no quad".to_owned());
    }
    if surfaces.is_empty() || surfaces.len() > 4096 || quads.iter().any(|q| q.0 >= surfaces.len()) {
        return Err(format!("{} properties for its quads", surfaces.len()));
    }
    let sections = mesh::sections(quads)?;
    if sections.len() > 4096 {
        return Err(format!("{} sections: a mesh shape holds at most 4096", sections.len()));
    }
    let tag = tagfile::mesh_shape(&sections)?;
    let (mut props, mut hits) = (Vec::new(), Vec::new());
    for s in surfaces {
        props.extend(s.material.to_le_bytes());
        props.extend(s.sub.to_le_bytes());
        props.extend(s.tags.to_le_bytes());
        hits.extend(s.layers.to_le_bytes());
        hits.extend(s.sublayers.to_le_bytes());
    }
    let mut out = vec![0u8; 48];
    out[..12].copy_from_slice(&[b'P', b'h', b'i', b'v', b'e', 0, 1, 0, 0xff, 0xfe, 0, 4]);
    let parts: [&[u8]; 4] = [&tag, &props, &hits, &[]];
    for (i, part) in parts.iter().enumerate() {
        let at = (48 + parts[..i].iter().map(|p| p.len()).sum::<usize>()) as u32;
        out[12 + 4 * i..16 + 4 * i].copy_from_slice(&at.to_le_bytes());
        out[28 + 4 * i..32 + 4 * i].copy_from_slice(&(part.len() as u32).to_le_bytes());
    }
    for part in parts {
        out.extend(part);
    }
    Ok(out)
}

#[cfg(test)]
/// The property of a navmesh source's walkable ground ([`navmesh_source`]): the ground's, hitting nothing (as the
/// game's navmesh sources, `NavMeshDummy`'s `EnableLayerHitMask: NoHit`): its carrier stops no one.
pub const NAV_WALK: usize = 0;
#[cfg(test)]
/// The property of what a navmesh source leaves out but is in the way (a counter, a forge): the game's
/// `DontGenerateNavMesh`.
pub const NAV_OUT: usize = 1;

#[cfg(test)]
/// A navmesh source: the quads the game makes a map's navmesh of, each [`NAV_WALK`] or [`NAV_OUT`], where they are in
/// the map. Each solid's six faces (`false` beside it: left out, still in the way), cut as the compound cuts them;
/// the game's actors placed in it, their bodies the player bumps into (a tree's trunk, not its canopy), each as its
/// box ([`body_box`]: a village's houses' whole meshes, some 23 000 quads, stop the game as it makes its navmesh at
/// the map's load); and `areas`, triangles of walkable ground of the map's own.
#[must_use]
pub fn navmesh_source(
    solids: &[(Solid, bool)],
    placed: &[Placed],
    areas: &[[[f64; 3]; 3]],
) -> Vec<(usize, shapes::Quad)> {
    let mut out = Vec::new();
    for (b, walk) in solids {
        let prop = if *walk { NAV_WALK } else { NAV_OUT };
        for (c, size) in mesh::pieces(b) {
            let p = mesh::corners(c, size, b.turn);
            out.extend(mesh::FACES.iter().map(|f| (prop, f.map(|i| p[i as usize]))));
        }
    }
    for p in placed {
        for body in p.bodies.iter().filter(|b| b.surface.hits_player() && !b.quads.is_empty()) {
            let b = body_box(&body.quads);
            let p = mesh::corners(b.centre, b.size, b.turn);
            out.extend(mesh::FACES.iter().map(|f| (NAV_WALK, f.map(|i| p[i as usize]))));
        }
    }
    out.extend(areas.iter().map(|t| (NAV_WALK, [t[0], t[1], t[2], t[2]])));
    out
}

#[cfg(test)]
/// The smallest box about the up axis (turned by whole degrees) holding `quads`: a body's room, as a navmesh source
/// has it.
#[must_use]
pub fn body_box(quads: &[shapes::Quad]) -> Solid {
    let pts: Vec<[f64; 3]> = quads.iter().flat_map(|q| q.iter().copied()).collect();
    let span = |t: f64| {
        let (s, co) = t.sin_cos();
        let mut lo = [f64::MAX; 3];
        let mut hi = [f64::MIN; 3];
        for p in &pts {
            let l = [co * p[0] - s * p[2], p[1], s * p[0] + co * p[2]];
            for k in 0..3 {
                lo[k] = lo[k].min(l[k]);
                hi[k] = hi[k].max(l[k]);
            }
        }
        (lo, hi)
    };
    let area = |t: f64| {
        let (lo, hi) = span(t);
        (hi[0] - lo[0]) * (hi[2] - lo[2])
    };
    let turn =
        (0..90).map(|d| f64::from(d).to_radians()).fold(0.0, |b, t| if area(t) < area(b) - 1e-9 { t } else { b });
    let (lo, hi) = span(turn);
    let m = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let (s, co) = turn.sin_cos();
    Solid::ground(
        [co * m[0] + s * m[2], m[1], -s * m[0] + co * m[2]],
        [0, 1, 2].map(|k| (hi[k] - lo[k]).max(0.01)),
        turn,
    )
}

#[cfg(test)]
/// Where a navmesh's carrier stands for `quads` (in the map): under the middle of them, `depth` metres below the
/// lowest (its model drawn there, out of sight), and the quads in its own space.
#[must_use]
pub fn navmesh_carried(quads: &[(usize, shapes::Quad)], depth: f64) -> ([f64; 3], Vec<(usize, shapes::Quad)>) {
    let pts = || quads.iter().flat_map(|q| q.1.iter());
    let lo = [0, 1, 2].map(|k| pts().map(|p| p[k]).fold(f64::MAX, f64::min));
    let hi = [0, 1, 2].map(|k| pts().map(|p| p[k]).fold(f64::MIN, f64::max));
    // (on whole metres: the quads' corners keep their 1/512 m steps)
    let at = [((lo[0] + hi[0]) / 2.0).round(), (lo[1] - depth).floor(), ((lo[2] + hi[2]) / 2.0).round()];
    let moved = quads.iter().map(|(k, q)| (*k, q.map(|p| [p[0] - at[0], p[1] - at[1], p[2] - at[2]]))).collect();
    (at, moved)
}

#[cfg(test)]
mod tests;
