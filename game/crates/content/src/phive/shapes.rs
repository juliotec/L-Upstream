//! The bodies of the game's own actors, read from the player's game as quads in the actor's space, so a mod's map can
//! hold them in its compound as the game's maps do: the game bakes every static body into its map's compound
//! (Kakariko's holds its trees and its houses' parts, from its Static and its Dynamic placements alike), and such an
//! actor never makes a body of its own. Without this, a tree or a rock of the game's placed in a mod's map is drawn
//! and has no collision.
//!
//! An actor's bodies are its Physics component's controller set: its entities (`RigidBodyEntityNamePathAry`), each
//! naming a shape of `ShapeNamePathAry`. A shape is a list of primitives (`Box`, `Sphere`, `Capsule`, `Cylinder`,
//! `Polytope`: a convex hull's vertices, in the actor's space as written, its `OffsetTranslation` being its centre of
//! mass, not a move) and meshes (`PhshMesh`: an `hknpMeshShape` in `Phive/Shape/Dcc/<name>.Nin_Ounce_NVN2.bphsh.zs`,
//! the same mesh the compound writes, [`super::mesh`]).
//!
//! Which entities are baked: the static ones the game's own maps bake, a body of no `MotionType` (a moving one's
//! actor makes its own: a box, a pot, a rock to break), on a layer that hits (not `NoHit`: a navmesh cut), with the
//! default hit mask (grass hits only small objects and the camera; some props only the camera's fade). One who walks (a
//! `PathCharacterController`: people, foes, animals) has none, whatever its shapes. A `Land_` prop
//! names its entities in a parent outside its pack (`Ptm_FldObjStatic_*`): its shapes are all baked, but its sensors'.
//!
//! Each part keeps its own [`Surface`], as the game's compounds keep it: a primitive's from its `MaterialPresets`
//! (named in the game's physics settings, [`Config`]), a mesh's primitive from its file's properties (each primitive's
//! by the mesh's tag table). A tree's canopy hits only the camera, its trunk the player too: baked as ground, its
//! canopy is a ledge Link climbs (measured in the game: Kakariko's trees and Hyrule Castle's `Obj_Tree_A_01` in
//! their compounds have exactly these properties).

use std::collections::HashMap;

use crate::byml::{Document, Node};

/// A primitive of a mesh: four corners counter-clockwise seen from outside, a triangle's last two the same.
pub type Quad = [[f64; 3]; 4];

/// What a body's surface is and what it hits: one of a compound's properties (its material, sub material, user shape
/// tags, and the layers and sub layers it hits), as the game writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Surface {
    /// Its material (the physics settings' `MaterialCollection` index: 7 stone, 14 wood, 27 an air wall).
    pub material: u32,
    /// Its sub material (`SubMaterialCollection`).
    pub sub: u32,
    /// Its user shape tags (`UserShapeTagCollection` bits: ladder, slip, no stick...).
    pub tags: u64,
    /// The entity layers it hits (`LayerEntityCollection` bits: 3 the player).
    pub layers: u64,
    /// The entity sub layers it hits.
    pub sublayers: u64,
}

impl Surface {
    /// A mod's own solids': the game's ground's (stone, its sub material 5, no stick; all a static body hits).
    pub const GROUND: Surface =
        Surface { material: 7, sub: 5, tags: 0x200, layers: 0x3f_ffff, sublayers: 0x07ff_ffff_eeff_ffff };
    /// The layer a static entity hits by default (`EnableLayerHitMask` `Default`), sub layers too.
    const DEFAULT_HITS: (u64, u64) = (0x3f_ffff, 0x07ff_ffff_eeff_ffff);
    /// Whether the player bumps into it (the entity layer `Player`, 3).
    #[must_use]
    pub fn hits_player(&self) -> bool {
        self.layers >> 3 & 1 == 1
    }
}

/// One static body of an actor: its quads (in the actor's space, or placed: [`Body::placed`]), all of one surface, on
/// one layer.
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    /// Its quads.
    pub quads: Vec<Quad>,
    /// What they are and hit.
    pub surface: Surface,
    /// Its entity layer (`LayerEntityCollection`: 2 `GroundObject` for an object's, 6 `GroundHighRes` a prop's).
    pub layer: u8,
    /// Its persistence byte, as the game's compounds have it: 2 a body its actor's controller drives (a tree that
    /// shakes), 1 the others.
    pub persistence: u8,
}

impl Body {
    /// The body put where a placement says ([`placed`]).
    #[must_use]
    pub fn placed(&self, at: [f64; 3], rotate: [f64; 3], scale: [f64; 3]) -> Body {
        Body { quads: placed(&self.quads, at, rotate, scale), ..self.clone() }
    }
}

/// The game's physics settings (`Phive/Config/PhiveConfig.byml`, in `Pack/Bootup.Nin_Ounce_NVN2.pack.zs`): the
/// material presets a primitive names, the materials, layers and hit masks they name.
#[derive(Clone, Debug, Default)]
pub struct Config {
    root: Option<Node>,
}

impl Config {
    /// The settings of a document's root.
    #[must_use]
    pub fn new(root: Node) -> Config {
        Config { root: Some(root) }
    }

    /// The player's game's settings; `read` reads a file by its RomFS path, decompressed.
    pub fn of_game(read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Config, String> {
        const PACK: &str = "Pack/Bootup.Nin_Ounce_NVN2.pack.zs";
        let pack = read(PACK).ok_or_else(|| format!("the game has no {PACK}"))?;
        let file = crate::pack::member_bytes(&pack, "Phive/Config/PhiveConfig.byml")
            .ok_or_else(|| format!("{PACK} has no physics settings"))?;
        let doc = Document::read(file).map_err(|e| format!("the physics settings: {e}"))?;
        Ok(Config { root: doc.root })
    }

    fn list(&self, key: &str) -> &[Node] {
        self.root.as_ref().and_then(|r| r.get(key)).and_then(Node::as_array).map(Vec::as_slice).unwrap_or_default()
    }

    /// The index of `name` in a list of names, or of components (`ComponentName`).
    fn index(&self, key: &str, name: &str) -> Option<usize> {
        self.list(key)
            .iter()
            .position(|n| n.text().or_else(|| n.get("ComponentName").and_then(Node::text)) == Some(name))
    }

    /// The mask a list of masks names `name`.
    fn mask(&self, key: &str, name: &str) -> Option<u64> {
        let m = self.list(key).iter().find(|n| n.get("ComponentName").and_then(Node::text) == Some(name))?;
        match *m.get("MaskValue")? {
            Node::UInt64(v) => Some(v),
            Node::Int64(v) => Some(v as u64),
            Node::UInt(v) => Some(u64::from(v)),
            Node::Int(v) => Some(i64::from(v) as u64),
            _ => None,
        }
    }

    /// An entity layer's number.
    fn layer(&self, name: &str) -> Result<u8, String> {
        self.index("LayerEntityCollection", name)
            .and_then(|i| u8::try_from(i).ok())
            .ok_or_else(|| format!("the layer {name} is not one of the game's"))
    }

    /// The surface of a primitive of `presets` (its `MaterialPresets`, each setting its material, sub material,
    /// filtering what it hits or adding tags) on a static entity of the default hit mask.
    pub fn surface(&self, presets: &[&str]) -> Result<Surface, String> {
        let (layers, sublayers) = Surface::DEFAULT_HITS;
        let mut s = Surface { material: 0, sub: 0, tags: 0, layers, sublayers };
        for name in presets {
            let p = self
                .list("MaterialPresetCollection")
                .iter()
                .find(|p| p.get("ComponentName").and_then(Node::text) == Some(name))
                .ok_or_else(|| format!("the material preset {name} is not one of the game's"))?;
            let text = |k: &str| p.get(k).and_then(Node::text).filter(|t| !t.is_empty());
            let unknown = |what: &str, v: &str| format!("the material preset {name}: its {what} {v} is not the game's");
            if let Some(m) = text("Material") {
                s.material = self.index("MaterialCollection", m).ok_or_else(|| unknown("material", m))? as u32;
            }
            if let Some(m) = text("SubMaterial") {
                s.sub = self.index("SubMaterialCollection", m).ok_or_else(|| unknown("sub material", m))? as u32;
            }
            if let Some(m) = text("LayerHitMaskEntity") {
                s.layers &= self.mask("LayerHitMaskEntityCollection", m).ok_or_else(|| unknown("hit mask", m))?;
            }
            if let Some(m) = text("SubLayerHitMaskEntity") {
                s.sublayers &=
                    self.mask("SubLayerHitMaskEntityCollection", m).ok_or_else(|| unknown("sub hit mask", m))?;
            }
            for t in p.get("UserShapeTagMask").and_then(Node::as_array).map(Vec::as_slice).unwrap_or_default() {
                let t = t.text().unwrap_or_default();
                s.tags |= self.mask("UserShapeTagMaskCollection", t).ok_or_else(|| unknown("shape tag", t))?;
            }
        }
        Ok(s)
    }
}

/// The static bodies of the game's actors, read from the player's game (`read`: a file by its RomFS path, decompressed),
/// each actor's once, and the game's physics settings once, for the first actor that needs them.
pub struct Reader<'a> {
    read: &'a dyn Fn(&str) -> Option<Vec<u8>>,
    config: Option<Result<Config, String>>,
    known: HashMap<String, Result<Vec<Body>, String>>,
}

impl<'a> Reader<'a> {
    /// One that has read nothing yet.
    #[must_use]
    pub fn new(read: &'a dyn Fn(&str) -> Option<Vec<u8>>) -> Reader<'a> {
        Reader { read, config: None, known: HashMap::new() }
    }

    /// An actor's static bodies, from its pack's Physics component. None for an actor of no pack (an anchor's name the
    /// game knows otherwise) or of no Physics component. Or why they cannot be read.
    pub fn bodies(&mut self, actor: &str) -> &Result<Vec<Body>, String> {
        let (read, config) = (self.read, &mut self.config);
        self.known.entry(actor.to_owned()).or_insert_with(|| {
            let Some(pack) = read(&format!("Pack/Actor/{actor}.pack.zs")) else { return Ok(Vec::new()) };
            let Ok((doc, _)) = crate::pack::component(&pack, actor, "Physics") else { return Ok(Vec::new()) };
            let Some(root) = doc.root.as_ref() else { return Ok(Vec::new()) };
            let config = config.get_or_insert_with(|| Config::of_game(read));
            bodies(root, config.as_ref().map_err(Clone::clone)?, read)
        })
    }
}

/// The bodies of an actor, from its Physics component as [`crate::pack::component`] gives it (its controller set and
/// the files it names put in it), one per surface and layer; `mesh` reads a mesh's file from the player's game by its
/// RomFS path, decompressed. Empty for an actor of no static body.
pub fn bodies(physics: &Node, config: &Config, mesh: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Vec<Body>, String> {
    let Some(set) = physics.get("ControllerSetPath").filter(|s| s.as_dict().is_some()) else { return Ok(Vec::new()) };
    // (who walks, a person, a foe or an animal, is never the ground: its shapes are its own body's, standing, sitting
    //  and lying down)
    if set.get("PathCharacterController").is_some_and(|c| c.text().is_none_or(|path| !path.is_empty())) {
        return Ok(Vec::new());
    }
    let named = |key: &str| -> Vec<(String, &Node)> {
        set.get(key)
            .and_then(Node::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|e| Some((e.get("Name").and_then(Node::text)?.to_owned(), e.get("FilePath")?)))
            .collect()
    };
    let shapes = named("ShapeNamePathAry");
    let shape = |name: &str| shapes.iter().find(|(n, _)| n == name).map(|(_, s)| *s);
    // (a body its actor's controller drives, as a tree's that shakes: the game's compounds write it so)
    let driven = !named("ControllerEntityNamePathAry").is_empty();
    // (a stair with both: its ramp and its steps are each on a layer of its own, as Kakariko's are)
    let stair = [RAMP, STEPS].iter().all(|n| shape(n).is_some());
    let outside = |name: &str| match name {
        RAMP if stair => RAMP_LAYER,
        STEPS if stair => STEPS_LAYER,
        _ => PROP_LAYER,
    };
    // (each shape chosen, on its entity's layer; a prop's entities outside its pack on the ground's, as Kakariko's)
    let mut chosen: Vec<(&Node, u8)> = Vec::new();
    if set.get("RigidBodyEntityNamePathAry").is_some() {
        for (name, entity) in named("RigidBodyEntityNamePathAry") {
            // (an entity's file outside the pack stays its path: a shared static one, its shape by its own name)
            let Some(param) = entity.as_dict().map(|_| entity) else {
                chosen.extend(shape(&name).map(|s| (s, outside(&name))));
                continue;
            };
            let text = |k: &str| param.get(k).and_then(Node::text);
            if param.get("MotionType").is_some()
                || text("LayerEntity") == Some("NoHit")
                || text("EnableLayerHitMask").is_some_and(|m| m != "Default")
            {
                continue;
            }
            let layer = text("LayerEntity").map_or(Ok(PROP_LAYER), |l| config.layer(l))?;
            chosen.extend(shape(text("ShapeName").filter(|s| !s.is_empty()).unwrap_or(&name)).map(|s| (s, layer)));
        }
    } else {
        // (the entities in a parent outside the pack: every shape but its sensors')
        let sensors: Vec<&str> = named("RigidBodySensorNamePathAry")
            .iter()
            .filter_map(|(_, s)| s.get("ShapeName").and_then(Node::text))
            .collect();
        chosen.extend(shapes.iter().filter(|(n, _)| !sensors.contains(&n.as_str())).map(|(n, s)| (*s, outside(n))));
    }
    let mut out: Vec<Body> = Vec::new();
    for (s, layer) in chosen {
        for (surface, q) in shape_parts(s, config, mesh)? {
            let persistence = if driven { 2 } else { 1 };
            match out.iter_mut().find(|b| b.surface == surface && b.layer == layer && b.persistence == persistence) {
                Some(b) => b.quads.push(q),
                None => out.push(Body { quads: vec![q], surface, layer, persistence }),
            }
        }
    }
    Ok(out)
}

/// What the game names the two shapes of a stair: the ramp over its steps, and the steps.
const RAMP: &str = "StairSlope";
const STEPS: &str = "StairStep";
/// Their layers, `GroundHighResSmooth` and `GroundHighResRough`: who walks goes up the ramp, and his feet are put on the
/// steps.
pub const RAMP_LAYER: u8 = 7;
/// See [`RAMP_LAYER`].
pub const STEPS_LAYER: u8 = 8;

/// The layer of a prop's bodies and of an entity of no layer: `GroundHighRes`, as the game's compounds write a
/// `Land_` prop's.
const PROP_LAYER: u8 = 6;

/// One shape's quads, each with its surface: its primitives' hulls and its meshes.
fn shape_parts(
    shape: &Node,
    config: &Config,
    mesh: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Result<Vec<(Surface, Quad)>, String> {
    let list = |k: &str| shape.get(k).and_then(Node::as_array).map(Vec::as_slice).unwrap_or_default();
    let v3 = |n: Option<&Node>| -> [f64; 3] {
        let c = |k: &str| n.and_then(|n| n.get(k)).and_then(Node::as_f64).unwrap_or(0.0);
        [c("X"), c("Y"), c("Z")]
    };
    let num = |n: &Node, k: &str| n.get(k).and_then(Node::as_f64).unwrap_or(0.0);
    let surface = |p: &Node| -> Result<Surface, String> {
        let presets: Vec<&str> = p
            .get("MaterialPresets")
            .and_then(Node::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(Node::text)
            .collect();
        config.surface(&presets)
    };
    let mut out = Vec::new();
    for m in list("PhshMesh") {
        let Some(path) = m.get("PhshMeshPath").and_then(Node::text) else { continue };
        let file = mesh_path(path).ok_or_else(|| format!("a mesh's path {path} is not one of the game's"))?;
        let bytes = mesh(&file).ok_or_else(|| format!("the game has no {file}"))?;
        let at = |e: String| format!("{file}: {e}");
        let surfaces = mesh_surfaces(&bytes).map_err(at)?;
        for (prop, q) in mesh_file(&bytes).map_err(at)? {
            // (a mesh of no properties (none of the game's): the default surface)
            let s = surfaces.get(prop).copied().map_or_else(|| config.surface(&[]), Ok)?;
            out.push((s, q));
        }
    }
    let mut hulls: Vec<(&Node, Vec<[f64; 3]>)> = Vec::new();
    for b in list("Box") {
        let (c, h) = (v3(b.get("Center")), v3(b.get("HalfExtents")));
        hulls.push((b, (0..8).map(|i| [0, 1, 2].map(|k| c[k] + if i >> k & 1 == 1 { h[k] } else { -h[k] })).collect()));
    }
    for s in list("Sphere") {
        hulls.push((s, ball(v3(s.get("Center")), num(s, "Radius"))));
    }
    for c in list("Capsule") {
        let mut pts = ball(v3(c.get("CenterA")), num(c, "Radius"));
        pts.extend(ball(v3(c.get("CenterB")), num(c, "Radius")));
        hulls.push((c, pts));
    }
    for c in list("Cylinder") {
        let mut pts = ring(v3(c.get("CenterA")), v3(c.get("CenterB")), num(c, "Radius"));
        pts.extend(ring(v3(c.get("CenterB")), v3(c.get("CenterA")), num(c, "Radius")));
        hulls.push((c, pts));
    }
    for p in list("Polytope") {
        let pts = p.get("Vertices").and_then(Node::as_array).map(Vec::as_slice).unwrap_or_default();
        hulls.push((p, pts.iter().map(|v| v3(Some(v))).collect()));
    }
    for (p, pts) in hulls {
        let s = surface(p)?;
        out.extend(hull(&pts).into_iter().map(|q| (s, q)));
    }
    Ok(out)
}

/// A mesh's file as the RomFS has it: `"Work/Phive/Shape/Dcc/X.phsh"` to
/// `"Phive/Shape/Dcc/X.Nin_Ounce_NVN2.bphsh.zs"` (and so `X.phsh.usd`, as a few of the game's are named).
fn mesh_path(work: &str) -> Option<String> {
    let stem = work.strip_prefix("Work/")?;
    let stem = stem.strip_suffix(".usd").unwrap_or(stem).strip_suffix(".phsh")?;
    (!stem.contains("..") && stem.len() < 300).then(|| format!("{stem}.Nin_Ounce_NVN2.bphsh.zs"))
}

/// Points on a sphere: its poles and three rings of eight.
fn ball(c: [f64; 3], r: f64) -> Vec<[f64; 3]> {
    let mut out = vec![[c[0], c[1] + r, c[2]], [c[0], c[1] - r, c[2]]];
    for lat in [-1.0f64, 0.0, 1.0] {
        let (y, w) = ((lat * std::f64::consts::FRAC_PI_4).sin() * r, (lat * std::f64::consts::FRAC_PI_4).cos() * r);
        for k in 0..8 {
            let a = f64::from(k) * std::f64::consts::FRAC_PI_4;
            out.push([c[0] + w * a.cos(), c[1] + y, c[2] + w * a.sin()]);
        }
    }
    out
}

/// Eight points about `at` at `r`, on the plane across the axis from `at` to `to`.
fn ring(at: [f64; 3], to: [f64; 3], r: f64) -> Vec<[f64; 3]> {
    let axis = norm(sub(to, at)).unwrap_or([0.0, 1.0, 0.0]);
    let other = if axis[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
    let u = norm(cross(axis, other)).unwrap_or([1.0, 0.0, 0.0]);
    let v = cross(axis, u);
    (0..8)
        .map(|k| {
            let (s, c) = (f64::from(k) * std::f64::consts::FRAC_PI_4).sin_cos();
            [0, 1, 2].map(|i| at[i] + r * (c * u[i] + s * v[i]))
        })
        .collect()
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn norm(a: [f64; 3]) -> Option<[f64; 3]> {
    let l = dot(a, a).sqrt();
    (l > 1e-9).then(|| a.map(|x| x / l))
}

/// The corners of a flat face, counter-clockwise about its normal `nrm`: its points `on` it that no others hold
/// between them (one on an edge, or within `eps` of it, or inside the face, is none). `along`: a direction in the face.
fn corners(on: &[[f64; 3]], nrm: [f64; 3], along: [f64; 3], eps: f64) -> Vec<[f64; 3]> {
    let Some(u) = norm(along) else { return Vec::new() };
    let v = cross(nrm, u);
    let mut flat: Vec<([f64; 2], [f64; 3])> = on.iter().map(|p| ([dot(*p, u), dot(*p, v)], *p)).collect();
    flat.sort_by(|(a, _), (b, _)| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    // (one side from the first point to the last: each point that does not turn left of the line past it is dropped)
    let side = |points: &mut dyn Iterator<Item = &([f64; 2], [f64; 3])>| {
        let mut ring: Vec<([f64; 2], [f64; 3])> = Vec::new();
        for p in points {
            while let [.., a, b] = &ring[..] {
                let (ab, ap) = ([b.0[0] - a.0[0], b.0[1] - a.0[1]], [p.0[0] - a.0[0], p.0[1] - a.0[1]]);
                if ab[0] * ap[1] - ab[1] * ap[0] > eps * ap[0].hypot(ap[1]) {
                    break;
                }
                ring.pop();
            }
            ring.push(*p);
        }
        // (its last point is the other side's first)
        ring.pop();
        ring
    };
    let (below, above) = (side(&mut flat.iter()), side(&mut flat.iter().rev()));
    below.into_iter().chain(above).map(|(_, p)| p).collect()
}

/// The convex hull of points as triangles counter-clockwise from outside: each plane that has no point outside it
/// and three points on it is a face, its corners ([`corners`]) in order and fanned (a face of `n` corners is `n - 2`
/// triangles, whatever other points lie on it). Points closer than a millimetre are one.
pub fn hull(points: &[[f64; 3]]) -> Vec<Quad> {
    let mut pts: Vec<[f64; 3]> = Vec::new();
    for p in points {
        if !pts.iter().any(|q| dot(sub(*p, *q), sub(*p, *q)) < 1e-6) {
            pts.push(*p);
        }
    }
    let n = pts.len();
    let size = pts.iter().flat_map(|p| p.iter()).fold(0.0f64, |m, v| m.max(v.abs())).max(1.0);
    let eps = 1e-5 * size;
    let mut planes: Vec<([f64; 3], f64)> = Vec::new();
    let mut out = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            for k in j + 1..n {
                let Some(mut nrm) = norm(cross(sub(pts[j], pts[i]), sub(pts[k], pts[i]))) else { continue };
                let (mut above, mut below) = (false, false);
                for p in &pts {
                    let d = dot(nrm, sub(*p, pts[i]));
                    above |= d > eps;
                    below |= d < -eps;
                    if above && below {
                        break;
                    }
                }
                if above && below {
                    continue;
                }
                if above {
                    nrm = nrm.map(|v| -v);
                }
                let d = dot(nrm, pts[i]);
                if planes.iter().any(|(m, e)| dot(*m, nrm) > 1.0 - 1e-9 && (e - d).abs() < eps) {
                    continue;
                }
                planes.push((nrm, d));
                let on: Vec<[f64; 3]> = pts.iter().filter(|p| (dot(nrm, **p) - d).abs() <= eps).copied().collect();
                let ring = corners(&on, nrm, sub(pts[j], pts[i]), eps);
                for t in 1..ring.len().saturating_sub(1) {
                    out.push([ring[0], ring[t], ring[t + 1], ring[t + 1]]);
                }
            }
        }
    }
    out
}

/// The surfaces of a mesh shape's file: its properties (the `Phive` head's sections 1, material, sub material and
/// tags, 16 bytes each, and 2, the layers and sub layers it hits, 16 bytes each), each hitting at most what a static
/// entity of the default hit mask hits (as the game's compounds write a mesh's). None in a file of no such sections.
pub fn mesh_surfaces(b: &[u8]) -> Result<Vec<Surface>, String> {
    let n = usize::from(*b.get(11).ok_or("cut short")?);
    if !b.starts_with(b"Phive\0") || n < 3 {
        return Ok(Vec::new());
    }
    let u32_at = |at: usize| -> Result<u32, String> {
        b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])).ok_or_else(|| "cut short".to_owned())
    };
    let u64_at = |at: usize| -> Result<u64, String> { Ok(u64::from(u32_at(at)?) | u64::from(u32_at(at + 4)?) << 32) };
    let section = |i: usize| -> Result<(usize, usize), String> {
        Ok((u32_at(12 + 4 * i)? as usize, u32_at(12 + 4 * n + 4 * i)? as usize))
    };
    let ((props, size), (hits, hsize)) = (section(1)?, section(2)?);
    if size % 16 != 0 || hsize != size || size > 16 * 4096 {
        return Err(format!("properties of {size} bytes, what they hit of {hsize}"));
    }
    let (layers, sublayers) = Surface::DEFAULT_HITS;
    (0..size / 16)
        .map(|k| {
            let (p, h) = (props + 16 * k, hits + 16 * k);
            Ok(Surface {
                material: u32_at(p)?,
                sub: u32_at(p + 4)?,
                tags: u64_at(p + 8)?,
                layers: u64_at(h)? & layers,
                sublayers: u64_at(h + 8)? & sublayers,
            })
        })
        .collect()
}

/// The entries of a mesh shape's tag table at most, read or written: the last one, past its primitives, with them.
pub const MOST_TAGS: usize = 1 << 16;

/// The quads of a mesh shape's file (`.bphsh`: a `Phive` head, then the tagfile of one `hknpMeshShape`), in the
/// actor's space: each section's vertices (three u16s) over its origin (three i32s), times the mesh's vertex scale.
/// Each with its property ([`mesh_surfaces`]): the mesh's tag table (each entry a primitive's key, a u32, from which on
/// the primitives have its tag, a u16, the next two bytes 0; the last's tag 0xffff) by its key, its section's index
/// times 512 and its own index times 2.
pub fn mesh_file(b: &[u8]) -> Result<Vec<(usize, Quad)>, String> {
    let tag = b.windows(4).position(|w| w == b"TAG0").filter(|&p| p >= 4).ok_or("no tagfile")? - 4;
    let word = |at: usize| -> Result<u32, String> {
        b.get(at..at + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]])).ok_or_else(|| "cut short".to_owned())
    };
    let end = tag + (word(tag)? & 0x3fff_ffff) as usize;
    let mut at = tag + 8;
    let mut data = None;
    while at + 8 <= end.min(b.len()) {
        let size = (word(at)? & 0x3fff_ffff) as usize;
        if size < 8 {
            return Err("a section of no length".to_owned());
        }
        if &b[at + 4..at + 8] == b"DATA" {
            data = Some(at + 8);
            break;
        }
        at += size;
    }
    let d = data.ok_or("no DATA")?;
    let get = |at: usize, n: usize| b.get(at..at + n).ok_or_else(|| "cut short".to_owned());
    let i32_at =
        |at: usize| -> Result<i32, String> { get(at, 4).map(|s| i32::from_le_bytes([s[0], s[1], s[2], s[3]])) };
    let u32_at =
        |at: usize| -> Result<u32, String> { get(at, 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])) };
    let f32_at =
        |at: usize| -> Result<f32, String> { get(at, 4).map(|s| f32::from_le_bytes([s[0], s[1], s[2], s[3]])) };
    // (an `hkRelArrayView`: an offset from the field itself, then the count)
    let view = |field: usize| -> Result<(usize, usize), String> {
        let to = field as i64 + i64::from(i32_at(field)?);
        let to = usize::try_from(to).map_err(|_| "an array before the file".to_owned())?;
        Ok((to, u32_at(field + 4)? as usize))
    };
    if get(d + 24, 2)? != [7, 2] {
        return Err("not a mesh shape".to_owned());
    }
    let scale = [f32_at(d + 80)?, f32_at(d + 84)?, f32_at(d + 88)?].map(f64::from);
    let (sections, count) = view(d + 136)?;
    if count > 4096 {
        return Err(format!("{count} sections"));
    }
    let (table, entries) = view(d + 96)?;
    if entries > MOST_TAGS {
        return Err(format!("{entries} tags"));
    }
    let tags: Vec<(u32, u16)> = get(table, 8 * entries)?
        .as_chunks::<8>()
        .0
        .iter()
        .map(|e| (u32::from_le_bytes([e[0], e[1], e[2], e[3]]), u16::from_le_bytes([e[4], e[5]])))
        .collect();
    let tag_of = |key: u32| {
        let past = tags.partition_point(|(k, _)| *k <= key);
        past.checked_sub(1).map_or(0, |k| usize::from(tags[k].1))
    };
    let mut out = Vec::new();
    // (what the sections hold, all together, is in the file once: many that name the same bytes are refused, never
    //  read over and over)
    let mut left = b.len();
    for s in 0..count {
        let sec = sections + 64 * s;
        let (prims, np) = view(sec + 8)?;
        let (verts, nb) = view(sec + 16)?;
        let origin = [i32_at(sec + 32)?, i32_at(sec + 36)?, i32_at(sec + 40)?].map(f64::from);
        left =
            np.checked_mul(4).and_then(|n| left.checked_sub(n.checked_add(nb)?)).ok_or("sections over each other")?;
        let raw = get(verts, nb)?;
        let pos: Vec<[f64; 3]> = raw
            .as_chunks::<6>()
            .0
            .iter()
            .map(|v| {
                let c = |k: usize| f64::from(u16::from_le_bytes([v[2 * k], v[2 * k + 1]]));
                [0, 1, 2].map(|k| (c(k) + origin[k]) * scale[k])
            })
            .collect();
        for (k, p) in get(prims, 4 * np)?.as_chunks::<4>().0.iter().enumerate() {
            let q = [p[0], p[1], p[2], p[3]].map(|i| pos.get(i as usize).copied());
            let [Some(a), Some(b2), Some(c), Some(e)] = q else {
                return Err("a primitive past the vertices".to_owned());
            };
            out.push((tag_of(((s as u32) << 9) + ((k as u32) << 1)), [a, b2, c, e]));
        }
    }
    Ok(out)
}

/// Quads of an actor's space put where its placement says: scaled, turned (the placement's `Rotate`, radians: about
/// x, then y, then z), moved.
pub fn placed(quads: &[Quad], at: [f64; 3], rotate: [f64; 3], scale: [f64; 3]) -> Vec<Quad> {
    let (sx, cx) = rotate[0].sin_cos();
    let (sy, cy) = rotate[1].sin_cos();
    let (sz, cz) = rotate[2].sin_cos();
    let put = |p: [f64; 3]| {
        let p = [p[0] * scale[0], p[1] * scale[1], p[2] * scale[2]];
        let p = [p[0], cx * p[1] - sx * p[2], sx * p[1] + cx * p[2]];
        let p = [cy * p[0] + sy * p[2], p[1], -sy * p[0] + cy * p[2]];
        let p = [cz * p[0] - sz * p[1], sz * p[0] + cz * p[1], p[2]];
        [p[0] + at[0], p[1] + at[1], p[2] + at[2]]
    };
    // (a mirror (one scale below 0) turns faces inside out: their corners go the other way)
    let flip = scale.iter().filter(|s| **s < 0.0).count() % 2 == 1;
    quads
        .iter()
        .map(|q| {
            let m = q.map(put);
            match (flip, q[2] == q[3]) {
                (false, _) => m,
                (true, true) => [m[0], m[2], m[1], m[1]],
                (true, false) => [m[0], m[3], m[2], m[1]],
            }
        })
        .collect()
}
