//! `mod blender new KIND FILE.blend`: a file to start from, for something a mod makes in Blender. A kind is a
//! description ([`Start`]) made in Rust by the command it belongs to; `start.py` builds whatever it says, and knows
//! nothing of what it means: a new kind is a line of [`KINDS`] and its description. Nothing that is there is written over.

use std::ffi::OsString;
use std::io::Write as _;
use std::path::Path;

use serde::Serialize;
use serde_json::{Value, json};

use crate::args::Args;
use crate::cmd::map::there;
use crate::cx::BuilderCx;
use crate::error::{Error, Result};
use crate::out::Out;

/// The script that builds a description.
const SCRIPT: (&str, &str) = ("start.py", include_str!("start.py"));

/// What makes a kind's file: the command's options, the file's path, and where it says what it did.
type Kind = fn(&Args, &Path, &BuilderCx<'_>, &mut Out) -> Result<()>;

/// What there is a file to start from for.
const KINDS: [(&str, Kind); 1] = [("map", crate::cmd::map::start::new)];

/// Runs `mod blender`.
pub(crate) fn run(args: &[OsString], cx: &BuilderCx<'_>, out: &mut Out) -> Result<()> {
    let a = Args::parse("blender", args, &[], &["--like", "--size", "--blender"])?;
    let kinds = KINDS.map(|(k, _)| k).join(", ");
    let (new, kind, file) = match a.at_most("blender", 3)? {
        [new, kind, file] => (new, kind, file),
        _ => {
            let usage = format!(
                "mod blender: new KIND FILE.blend (KIND: {kinds}). To open a file: mod catalog --open FILE.blend"
            );
            return Err(Error::Usage(usage));
        }
    };
    let make = KINDS.iter().find(|(k, _)| k == kind).filter(|_| new == "new");
    let (_, make) = make.ok_or_else(|| Error::Usage(format!("mod blender {new} {kind}: new, and one of {kinds}")))?;
    make(&a, Path::new(file), cx, out)
}

/// A description of what is built: in Blender's axes, metres and degrees.
#[derive(Debug, Serialize)]
pub(crate) struct Start {
    /// The collection all of it goes in.
    pub(crate) collection: String,
    /// The scene's custom properties.
    pub(crate) scene: Value,
    pub(crate) materials: Vec<Material>,
    pub(crate) objects: Vec<Object>,
    pub(crate) texts: Vec<Text>,
}

/// A material of one colour (linear).
#[derive(Debug, Serialize)]
pub(crate) struct Material {
    pub(crate) name: &'static str,
    pub(crate) color: [f64; 3],
    pub(crate) roughness: f64,
    pub(crate) props: Value,
}

/// An object: its name, the collection it is in, its place, and its custom properties. (One of the game's objects is an
/// empty with the property `actor`.)
#[derive(Debug, Serialize)]
pub(crate) struct Object {
    pub(crate) name: String,
    #[serde(rename = "in")]
    pub(crate) within: &'static str,
    pub(crate) at: [f64; 3],
    pub(crate) turn: [f64; 3],
    pub(crate) scale: [f64; 3],
    pub(crate) props: Value,
    /// Its name is shown beside it.
    pub(crate) label: bool,
    #[serde(flatten)]
    pub(crate) what: What,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum What {
    Mesh(Mesh),
    /// As it is shown (`ARROWS`, `CUBE`: `size` to each side), and how large.
    Empty {
        shown: &'static str,
        size: f64,
    },
    Light {
        kind: &'static str,
        watts: f64,
        color: [f64; 3],
        radius: f64,
    },
}

/// A mesh: its points, its faces' points and number of a material, and a place on a picture for each corner.
#[derive(Debug, Default, Serialize)]
pub(crate) struct Mesh {
    pub(crate) points: Vec<[f64; 3]>,
    pub(crate) faces: Vec<Vec<usize>>,
    pub(crate) slots: Vec<usize>,
    pub(crate) uv: Vec<[f64; 2]>,
    pub(crate) materials: Vec<&'static str>,
}

/// A text kept in the file, to read in Blender's Text Editor.
#[derive(Debug, Serialize)]
pub(crate) struct Text {
    pub(crate) name: &'static str,
    pub(crate) text: String,
}

impl Mesh {
    pub(crate) fn of(materials: &[&'static str]) -> Mesh {
        Mesh { materials: materials.to_vec(), ..Mesh::default() }
    }

    /// A flat face, seen from the side its corners go round against the clock. A point two faces have is one, so that they
    /// stay together when the author moves it; a picture on it is a metre wide.
    pub(crate) fn face(&mut self, slot: usize, corners: [[f64; 3]; 4]) {
        let [a, b, _, d] = corners;
        let (u, v) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| d[k] - a[k]));
        let normal = [0, 1, 2].map(|k| (u[(k + 1) % 3] * v[(k + 2) % 3] - u[(k + 2) % 3] * v[(k + 1) % 3]).abs());
        // (laid on it from the side it looks to most)
        let (across, up) =
            if normal[2] >= normal[0].max(normal[1]) { (0, 1) } else { (usize::from(normal[0] > normal[1]), 2) };
        let mut face = Vec::new();
        for p in corners {
            let there = self.points.iter().position(|q| *q == p);
            face.push(there.unwrap_or(self.points.len()));
            if there.is_none() {
                self.points.push(p);
            }
            self.uv.push([p[across], p[up]]);
        }
        self.faces.push(face);
        self.slots.push(slot);
    }

    /// A box between two corners, the first the lower one on each axis.
    pub(crate) fn block(&mut self, slot: usize, [a, b, c]: [f64; 3], [x, y, z]: [f64; 3]) {
        self.face(slot, [[a, b, z], [x, b, z], [x, y, z], [a, y, z]]);
        self.face(slot, [[a, y, c], [x, y, c], [x, b, c], [a, b, c]]);
        self.face(slot, [[a, b, c], [x, b, c], [x, b, z], [a, b, z]]);
        self.face(slot, [[x, y, c], [a, y, c], [a, y, z], [x, y, z]]);
        self.face(slot, [[x, b, c], [x, y, c], [x, y, z], [x, b, z]]);
        self.face(slot, [[a, y, c], [a, b, c], [a, b, z], [a, y, z]]);
    }
}

/// `start` built by the Blender at `program`, as the new file `file`.
pub(crate) fn write(program: &Path, start: &Start, file: &Path, scratch: &Path) -> Result<()> {
    let made = scratch.join("start.blend");
    let said = super::job(program, &[SCRIPT], None, json!({"start": start, "save": made}), scratch)?;
    super::answered(&said)?;
    create(file, &std::fs::read(&made).map_err(|e| Error::io(&made, e))?)
}

/// Refuses unless nothing is at each of `paths`. One that can't be looked at (its folder is a file, or is not the author's
/// to read) is not free.
pub(crate) fn all_free<'p>(paths: impl IntoIterator<Item = &'p Path>) -> Result<()> {
    for path in paths {
        match there(path) {
            Ok(None) => {}
            Err(e) if path.symlink_metadata().is_err() => return Err(e),
            _ => return Err(Error::Failed(format!("{} is there already: nothing was written", path.display()))),
        }
    }
    Ok(())
}

/// The new file `path`, made and looked for in one step: one that is there stays, also one that came since.
pub(crate) fn create(path: &Path, data: &[u8]) -> Result<()> {
    let new = std::fs::File::create_new(path).and_then(|mut f| f.write_all(data));
    new.map_err(|e| Error::io(path, e))
}
