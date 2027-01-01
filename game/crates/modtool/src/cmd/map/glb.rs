//! The files `mod map` makes of a scene's faces and colours: a `.glb` in the game's axes, and a PNG of one colour.

use std::collections::HashMap;

use content::json::Json;

use super::make::{point, rounded};
use crate::cmd::blender::scene::Face;

/// What a `.glb`'s numbers are: their accessor's type and component type.
const VEC3: (&str, f64) = ("VEC3", 5126.0);
const VEC2: (&str, f64) = ("VEC2", 5126.0);
const INDEX: (&str, f64) = ("SCALAR", 5125.0);

/// An object of these members.
pub(super) fn object<const N: usize>(members: [(&str, Json); N]) -> Json {
    Json::Object(members.map(|(k, v)| (k.to_owned(), v)).into())
}

/// A text as JSON.
pub(super) fn text(s: impl Into<String>) -> Json {
    Json::String(s.into())
}

/// Numbers as JSON.
pub(super) fn numbers(v: &[f64]) -> Json {
    Json::Array(v.iter().map(|n| Json::Number(*n)).collect())
}

fn whole(n: usize) -> Json {
    Json::Number(n as f64)
}

#[derive(Default)]
struct Glb {
    data: Vec<u8>,
    views: Vec<Json>,
    accessors: Vec<Json>,
}

impl Glb {
    /// Numbers put in the file, `count` of a kind: their accessor's number.
    fn add(&mut self, numbers: impl Iterator<Item = [u8; 4]>, (kind, component): (&str, f64), count: usize) -> Json {
        let at = self.data.len();
        self.data.extend(numbers.flatten());
        let length = whole(self.data.len() - at);
        self.views.push(object([("buffer", whole(0)), ("byteOffset", whole(at)), ("byteLength", length)]));
        self.accessors.push(object([
            ("bufferView", whole(self.views.len() - 1)),
            ("componentType", Json::Number(component)),
            ("count", whole(count)),
            ("type", text(kind)),
        ]));
        whole(self.accessors.len() - 1)
    }
}

/// A `.glb` of `parts`, each a material's name and its faces, in the game's axes: positions, normals, UVs, the
/// materials' names.
pub(super) fn write<'f>(parts: impl IntoIterator<Item = (&'f str, &'f [Face])>) -> Vec<u8> {
    let (mut glb, mut primitives, mut materials) = (Glb::default(), Vec::new(), Vec::new());
    for (name, faces) in parts {
        let (mut seen, mut order, mut indices) = (HashMap::new(), Vec::<[f64; 8]>::new(), Vec::<u32>::new());
        for c in faces.iter().flat_map(|f| &f.corners) {
            let ([x, y, z], [i, j, k]) = (point(c.at), point(c.normal));
            let corner = [x, y, z, i, j, k, fifth(c.uv[0]), fifth(1.0 - c.uv[1])];
            // (-0 and 0 are one number)
            let index = *seen.entry(corner.map(|v| (v + 0.0).to_bits())).or_insert_with(|| {
                order.push(corner);
                order.len() as u32 - 1
            });
            indices.push(index);
        }
        let each = |from: usize, to: usize| {
            order.iter().flat_map(move |v| v[from..to].iter().map(|c| (*c as f32).to_le_bytes()))
        };
        let most = |pick: fn(f64, f64) -> f64| {
            numbers(&[0, 1, 2].map(|k| order.iter().map(|v| v[k]).reduce(pick).unwrap_or_default()))
        };
        let position = glb.add(each(0, 3), VEC3, order.len());
        if let Some(Json::Object(accessor)) = glb.accessors.last_mut() {
            accessor.push(("min".to_owned(), most(f64::min)));
            accessor.push(("max".to_owned(), most(f64::max)));
        }
        let normal = glb.add(each(3, 6), VEC3, order.len());
        let uv = glb.add(each(6, 8), VEC2, order.len());
        primitives.push(object([
            ("attributes", object([("POSITION", position), ("NORMAL", normal), ("TEXCOORD_0", uv)])),
            ("indices", glb.add(indices.iter().map(|i| i.to_le_bytes()), INDEX, indices.len())),
            ("material", whole(materials.len())),
        ]));
        materials.push(object([("name", text(name))]));
    }
    let doc = object([
        ("asset", object([("version", text("2.0")), ("generator", text(super::files::MADE_BY))])),
        ("scene", whole(0)),
        ("scenes", Json::Array(vec![object([("nodes", numbers(&[0.0]))])])),
        ("nodes", Json::Array(vec![object([("mesh", whole(0))])])),
        ("meshes", Json::Array(vec![object([("primitives", Json::Array(primitives))])])),
        ("materials", Json::Array(materials)),
        ("accessors", Json::Array(glb.accessors)),
        ("bufferViews", Json::Array(glb.views)),
        ("buffers", Json::Array(vec![object([("byteLength", whole(glb.data.len()))])])),
    ]);
    let mut head = doc.to_text().into_bytes();
    head.resize(head.len().next_multiple_of(4), b' ');
    let size = |n: usize| (n as u32).to_le_bytes();
    let mut out = [&b"glTF"[..], &size(2), &size(28 + head.len() + glb.data.len())].concat();
    for (kind, body) in [(b"JSON", &head), (b"BIN\0", &glb.data)] {
        out.extend(size(body.len()));
        out.extend(kind);
        out.extend(body);
    }
    out
}

/// `v` to five digits after the point.
fn fifth(v: f64) -> f64 {
    format!("{v:.5}").parse().unwrap_or(rounded(v))
}

/// A PNG of one colour, red, green and blue, and alpha or none, 4 pixels a side.
pub(super) fn flat_png<const N: usize>(color: [u8; N]) -> Vec<u8> {
    let row = [&[0][..], &color.repeat(4)].concat();
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let head = [&4u32.to_be_bytes()[..], &4u32.to_be_bytes(), &[8, if N == 4 { 6 } else { 2 }, 0, 0, 0]].concat();
    let pixels = miniz_oxide::deflate::compress_to_vec_zlib(&row.repeat(4), 6);
    for (kind, body) in [(b"IHDR", head), (b"IDAT", pixels), (b"IEND", Vec::new())] {
        let marked = [&kind[..], &body].concat();
        out.extend((body.len() as u32).to_be_bytes());
        out.extend(&marked);
        out.extend(content::crc::crc32(&marked).to_be_bytes());
    }
    out
}
