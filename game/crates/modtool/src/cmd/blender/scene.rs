//! A Blender file's scene as `scene.py` writes it, read: its objects, their meshes, their materials and their
//! properties, as Blender has them (Z up) and with nothing said of what they mean.

use std::path::Path;
use std::rc::Rc;

use content::json::{self, Json};
use serde_json::json;

use super::job;
use crate::error::{Error, Result};

/// The script that writes it.
const SCRIPT: (&str, &str) = ("scene.py", include_str!("scene.py"));
/// Bytes of a scene's JSON and values in one of its lists, at most: a stop for a file that is not the script's.
const MOST: usize = 1 << 30;
/// The name of the material of what has none.
pub(crate) const NO_MATERIAL: &str = "NoMaterial";

/// Custom properties, in their order.
pub(crate) type Props = Vec<(String, Json)>;

/// What is in a scene.
#[derive(Debug, Default)]
pub(crate) struct Scene {
    /// The scene's custom properties.
    pub(crate) props: Props,
    /// The metres a unit is shown as.
    pub(crate) unit: f64,
    /// What is shown, in Blender's order.
    pub(crate) things: Vec<Thing>,
    /// The meshes, by [`Thing::mesh`].
    pub(crate) meshes: Vec<Mesh>,
    /// The materials of what is shown.
    pub(crate) materials: Vec<Material>,
    /// Every data-block of the file: its kind (`meshes`), its name and the names of its properties.
    pub(crate) blocks: Vec<(String, String, Vec<String>)>,
}

/// An object as it is shown, or one of its instances.
#[derive(Debug, Clone, Default)]
pub(crate) struct Thing {
    pub(crate) name: String,
    pub(crate) props: Props,
    /// Its axes and its place, as rows.
    pub(crate) matrix: [[f64; 4]; 3],
    /// What its normals are turned by, as rows.
    pub(crate) normals: [[f64; 3]; 3],
    /// The same as a place, a turn (its rows) and a scale.
    pub(crate) at: [f64; 3],
    pub(crate) turn: [[f64; 3]; 3],
    pub(crate) scale: [f64; 3],
    /// Its box in its own axes: of its mesh, or of an empty as large as it is shown.
    pub(crate) bounds: Option<[[f64; 3]; 2]>,
    /// Its mesh in [`Scene::meshes`].
    pub(crate) mesh: Option<usize>,
    /// Its materials' names, by a triangle's number of one.
    pub(crate) slots: Vec<Option<Rc<str>>>,
    pub(crate) lamp: Option<Lamp>,
    pub(crate) instance: Option<Instance>,
}

/// What an instance is made by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Instance {
    Collection,
    Particles,
    Nodes,
}

/// A lamp: its kind (`POINT`), watts, linear colour, temperature (0 for none) and radius.
#[derive(Debug, Clone, Default)]
pub(crate) struct Lamp {
    pub(crate) kind: String,
    pub(crate) watts: f64,
    pub(crate) color: [f64; 3],
    pub(crate) kelvin: f64,
    pub(crate) radius: f64,
}

/// A mesh in its object's axes: its points; its corners' normals and texture places; its triangles' points, corners and
/// numbers of a material.
#[derive(Debug, Clone, Default)]
pub(crate) struct Mesh {
    pub(crate) points: Vec<[f32; 3]>,
    pub(crate) normals: Vec<[f32; 3]>,
    pub(crate) uv: Option<Vec<[f32; 2]>>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) corners: Vec<[u32; 3]>,
    pub(crate) materials: Vec<u32>,
}

/// A triangle's corner in the scene's axes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Corner {
    pub(crate) at: [f64; 3],
    pub(crate) normal: [f64; 3],
    pub(crate) uv: [f64; 2],
}

/// A triangle as it stands in the scene, seen from the side its corners go round against the clock.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Face {
    pub(crate) material: Rc<str>,
    pub(crate) corners: [Corner; 3],
}

/// A material: its properties, its colour (linear) and roughness, and what its Principled BSDF's inputs are given.
#[derive(Debug, Clone)]
pub(crate) struct Material {
    pub(crate) name: Rc<str>,
    pub(crate) props: Props,
    pub(crate) color: [f64; 3],
    pub(crate) rough: f64,
    /// `Base Color`, `Normal`, `Roughness`: those a node gives.
    pub(crate) inputs: Vec<(String, Given)>,
}

/// What a node gives an input.
#[derive(Debug, Clone)]
pub(crate) enum Given {
    /// A PNG in the folder kept, by its path in it.
    Kept(String),
    /// A picture, as a PNG.
    Png(Rc<[u8]>),
    /// An image that does not read: its name, and why.
    Unread(String, String),
    /// Another node than an image's, by its type.
    Node(String),
}

/// The scene `file` opens with, read by the Blender at `program`; a PNG in the folder `keep` (a whole path, no link in
/// it) is named, not copied.
pub(crate) fn read(program: &Path, file: &Path, keep: &Path, scratch: &Path) -> Result<Scene> {
    let said = job(program, &[SCRIPT], Some(file), json!({"keep": keep}), scratch)?;
    super::answered(&said)?;
    let at = |name: &str| scratch.join(name);
    let bytes = |name: &str| std::fs::read(at(name)).map_err(|e| Error::io(at(name), e));
    let text = bytes(said["scene"].as_str().unwrap_or("scene.json"))?;
    let doc = json::parse_sized(&text, MOST, MOST).map_err(|e| Error::Failed(format!("Blender's scene: {e}")))?;
    let folder = keep.to_string_lossy();
    let mut scene = of(&doc, &bytes("meshes.bin")?, &|image| given(image, &folder, &|n| std::fs::read(at(n)).ok()))
        .ok_or_else(|| Error::Failed("Blender's scene is not as scene.py writes one".into()))?;
    scene.read_bumps(keep)?;
    Ok(scene)
}

impl Scene {
    /// The normal maps that are files of the folder `keep`, read: the game's form of one is made of its pixels.
    pub(crate) fn read_bumps(&mut self, keep: &Path) -> Result<()> {
        for (_, from) in self.materials.iter_mut().flat_map(|m| &mut m.inputs).filter(|(input, _)| input == "Normal") {
            if let Given::Kept(path) = from {
                let file = keep.join(&*path);
                *from = Given::Png(std::fs::read(&file).map_err(|e| Error::io(file, e))?.into());
            }
        }
        Ok(())
    }
}

/// What an image of the scene's gives.
fn given(image: &Json, keep: &str, read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<Given> {
    let text = |key: &str| image.get(key).and_then(Json::as_str);
    if let Some(copy) = text("copy") {
        return Some(Given::Png(read(copy)?.into()));
    }
    if let Some(why) = text("unread") {
        return Some(Given::Unread(text("name")?.to_owned(), why.to_owned()));
    }
    inside(text("path")?, keep, cfg!(windows)).map(Given::Kept)
}

/// `path` as a file of the folder `root`, with `/`: `None` when it is not in it (on Windows: on another drive too).
pub(crate) fn inside(path: &str, root: &str, windows: bool) -> Option<String> {
    let parts = |p: &str| -> Vec<String> {
        let p = if windows { p.replace('\\', "/") } else { p.to_owned() };
        p.split('/').filter(|s| !s.is_empty()).map(str::to_owned).collect()
    };
    let (path, root) = (parts(path), parts(root));
    let same = |a: &String, b: &String| a == b || (windows && a.to_lowercase() == b.to_lowercase());
    let within = path.len() > root.len() && path.iter().zip(&root).all(|(a, b)| same(a, b));
    within.then(|| path[root.len()..].join("/"))
}

fn of(doc: &Json, numbers: &[u8], image: &dyn Fn(&Json) -> Option<Given>) -> Option<Scene> {
    let scene = doc.get("scene")?;
    let images = doc.get("images")?.as_object()?;
    let given = |input: &Json| {
        let mut from = input.get("from")?;
        // (a normal map gives what it is given itself)
        while from.get("node").and_then(Json::as_str) == Some("NORMAL_MAP") {
            from = from.get("through")?;
        }
        let node = from.get("node")?.as_str()?;
        let picture = from.get("image").and_then(Json::as_str).filter(|_| node == "TEX_IMAGE");
        Some(match picture.and_then(|name| images.iter().find(|(k, _)| k == name)) {
            Some((_, i)) => image(i)?,
            None => Given::Node(node.to_owned()),
        })
    };
    let material = |(name, m): &(String, Json)| {
        let inputs = m.get("principled").and_then(Json::as_object).unwrap_or_default();
        let value = |key: &str| inputs.iter().find(|(k, _)| k == key).and_then(|(_, i)| i.get("value"));
        Some(Material {
            name: name.as_str().into(),
            props: props(m)?,
            color: triple(value("Base Color").or(m.get("color"))?)?,
            rough: value("Roughness").or(m.get("roughness"))?.as_f64()?,
            inputs: inputs.iter().filter_map(|(k, i)| Some((k.clone(), given(i)?))).collect(),
        })
    };
    let block = |b: &Json| {
        let text = |key: &str| Some(b.get(key)?.as_str()?.to_owned());
        let keys = b.get("keys")?.as_array()?.iter().filter_map(Json::as_str).map(str::to_owned).collect();
        Some((text("kind")?, text("name")?, keys))
    };
    let meshes: Vec<Mesh> = list(doc, "meshes", |m| mesh(m, numbers))?;
    let things = list(doc, "things", |t| thing(t).filter(|t| t.mesh.is_none_or(|m| m < meshes.len())))?;
    Some(Scene {
        props: props(scene)?,
        unit: scene.get("unit")?.as_f64().unwrap_or(1.0),
        things,
        meshes,
        materials: doc.get("materials")?.as_object()?.iter().map(material).collect::<Option<_>>()?,
        blocks: list(doc, "blocks", block)?,
    })
}

fn list<T>(doc: &Json, key: &str, one: impl Fn(&Json) -> Option<T>) -> Option<Vec<T>> {
    doc.get(key)?.as_array()?.iter().map(one).collect()
}

fn props(of: &Json) -> Option<Props> {
    Some(of.get("props")?.as_object()?.to_vec())
}

/// The first `N` numbers of a list.
fn numbers<const N: usize>(v: &Json) -> Option<[f64; N]> {
    let mut out = [0.0; N];
    for (to, v) in out.iter_mut().zip(v.as_array()?.get(..N)?) {
        *to = v.as_f64()?;
    }
    Some(out)
}

fn triple(v: &Json) -> Option<[f64; 3]> {
    numbers(v)
}

/// The first three rows of a matrix.
fn rows<const N: usize>(v: &Json) -> Option<[[f64; N]; 3]> {
    let v = v.as_array()?;
    Some([numbers(v.first()?)?, numbers(v.get(1)?)?, numbers(v.get(2)?)?])
}

fn thing(t: &Json) -> Option<Thing> {
    let bounds = match (t.get("bounds").and_then(Json::as_array), t.get("size").and_then(Json::as_f64)) {
        (Some(b), _) => Some([triple(b.first()?)?, triple(b.get(1)?)?]),
        (None, Some(size)) => Some([[-size; 3], [size; 3]]),
        (None, None) => None,
    };
    let lamp = |l: &Json| {
        let number = |key: &str| l.get(key).and_then(Json::as_f64);
        Some(Lamp {
            kind: l.get("kind")?.as_str()?.to_owned(),
            watts: number("energy")? * number("exposure")?.exp2(),
            color: triple(l.get("color")?)?,
            kelvin: number("kelvin")?,
            radius: number("radius").unwrap_or(0.2),
        })
    };
    Some(Thing {
        name: t.get("name")?.as_str()?.to_owned(),
        props: props(t)?,
        matrix: rows(t.get("matrix")?)?,
        normals: rows(t.get("normals")?)?,
        at: triple(t.get("at")?)?,
        turn: rows(t.get("turn")?)?,
        scale: triple(t.get("scale")?)?,
        bounds,
        mesh: t.get("mesh")?.as_whole().and_then(|m| usize::try_from(m).ok()),
        slots: list(t, "slots", |s| Some(s.as_str().map(Rc::from)))?,
        lamp: t.get("lamp").filter(|l| !l.is_null()).map_or(Some(None), |l| lamp(l).map(Some))?,
        instance: match t.get("instance")?.as_str() {
            None => None,
            Some("collection") => Some(Instance::Collection),
            Some("particles") => Some(Instance::Particles),
            Some(_) => Some(Instance::Nodes),
        },
    })
}

/// A mesh's numbers out of meshes.bin, each array behind the one before; `None` when they are not all there.
fn mesh(m: &Json, numbers: &[u8]) -> Option<Mesh> {
    let count = |key: &str| usize::try_from(m.get(key)?.as_whole()?).ok();
    let (points, corners, triangles) = (count("vertices")?, count("corners")?, count("triangles")?);
    let mut rest = numbers.get(count("at")?..)?;
    let out = Mesh {
        points: take(&mut rest, points, f32::from_le_bytes)?,
        normals: take(&mut rest, corners, f32::from_le_bytes)?,
        uv: if m.get("uv")?.as_bool()? { Some(take(&mut rest, corners, f32::from_le_bytes)?) } else { None },
        triangles: take(&mut rest, triangles, u32::from_le_bytes)?,
        corners: take(&mut rest, triangles, u32::from_le_bytes)?,
        materials: take::<u32, 1>(&mut rest, triangles, u32::from_le_bytes)?.into_iter().map(|[m]| m).collect(),
    };
    let within = |list: &[[u32; 3]], n: usize| list.iter().flatten().all(|&i| (i as usize) < n);
    (within(&out.triangles, points) && within(&out.corners, corners)).then_some(out)
}

/// `count` groups of `N` numbers off the front of `rest`.
fn take<T: Copy + Default, const N: usize>(
    rest: &mut &[u8],
    count: usize,
    one: fn([u8; 4]) -> T,
) -> Option<Vec<[T; N]>> {
    let (mine, after) = rest.split_at_checked(count.checked_mul(4 * N)?)?;
    *rest = after;
    let group = |b: &[u8]| {
        let mut out = [T::default(); N];
        for (to, b) in out.iter_mut().zip(b.as_chunks::<4>().0) {
            *to = one(*b);
        }
        out
    };
    Some(mine.chunks_exact(4 * N).map(group).collect())
}

impl Scene {
    /// A thing's triangles in the scene's axes, each with its material's name; `None` for what has no mesh.
    pub(crate) fn faces(&self, t: &Thing) -> Option<Vec<Face>> {
        let mesh = self.meshes.get(t.mesh?)?;
        let place = |p: [f32; 3]| t.matrix.map(|[a, b, c, d]| f64::from(line([a, b, c], p, d)));
        let normal = |n: [f32; 3]| unit(t.normals.map(|r| line(r, n, 0.0)));
        let [x, y, z] = t.matrix;
        let mirrored = x[0] * (y[1] * z[2] - y[2] * z[1]) - x[1] * (y[0] * z[2] - y[2] * z[0])
            + x[2] * (y[0] * z[1] - y[1] * z[0])
            < 0.0;
        let order = if mirrored { [2, 1, 0] } else { [0, 1, 2] };
        let names: Vec<Rc<str>> = (0..t.slots.len().max(1)).map(|i| t.material(i)).collect();
        let face = |k: usize| {
            let (points, corners) = (mesh.triangles[k], mesh.corners[k]);
            let corner = |i: usize| Corner {
                at: place(mesh.points[points[i] as usize]),
                normal: normal(mesh.normals[corners[i] as usize]),
                uv: mesh.uv.as_ref().map_or([0.0; 2], |uv| uv[corners[i] as usize].map(f64::from)),
            };
            let material = names[(mesh.materials[k] as usize).min(names.len() - 1)].clone();
            Face { material, corners: order.map(corner) }
        };
        Some((0..mesh.triangles.len()).map(face).collect())
    }

    /// The names of the materials a thing's triangles have, each once, as they come.
    pub(crate) fn worn(&self, t: &Thing) -> Vec<Rc<str>> {
        let mut numbers: Vec<u32> = Vec::new();
        for m in t.mesh.and_then(|m| self.meshes.get(m)).map_or(&[][..], |m| &m.materials) {
            if numbers.last() != Some(m) && !numbers.contains(m) {
                numbers.push(*m);
            }
        }
        let mut out: Vec<Rc<str>> = Vec::new();
        for name in numbers.into_iter().map(|m| t.material(m as usize)) {
            if !out.contains(&name) {
                out.push(name);
            }
        }
        out
    }

    /// The material of this name.
    pub(crate) fn material(&self, name: &str) -> Option<&Material> {
        self.materials.iter().find(|m| &*m.name == name)
    }
}

impl Thing {
    /// The name of its material of this number: its last one's for a number past them, [`NO_MATERIAL`] for none.
    fn material(&self, number: usize) -> Rc<str> {
        let slot = self.slots.get(number).or(self.slots.last()).cloned().flatten();
        slot.unwrap_or_else(|| NO_MATERIAL.into())
    }
}

/// A row of a matrix by a point, and what is added: as Blender makes it, each product a single, their sum a double.
fn line(row: [f64; 3], p: [f32; 3], more: f64) -> f32 {
    ((0..3).map(|k| f64::from(row[k] as f32 * p[k])).sum::<f64>() + more) as f32
}

/// A direction one long (none stays none), as Blender makes it.
fn unit(v: [f32; 3]) -> [f64; 3] {
    let squares: f64 = v.iter().map(|c| f64::from(c * c)).sum();
    let over = if squares > 1.0e-35 { 1.0 / (squares as f32).sqrt() } else { 0.0 };
    v.map(|c| f64::from(c * over))
}

/// A linear colour as `#rrggbb`.
pub(crate) fn srgb(color: [f64; 3]) -> String {
    let one = |v: f64| {
        let v = v.clamp(0.0, 1.0);
        let v = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        format!("{:02x}", (255.0 * v).round_ties_even() as u8)
    };
    color.into_iter().fold("#".to_owned(), |out, v| out + &one(v))
}
