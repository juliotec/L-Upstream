//! What the collision's tests are made of, laid out by hand (the `testkit` feature gives [`small`], [`glb`] and
//! [`game_with`] to other crates' tests): a compound as small as the writer takes, a model, and actors with a solid shape.

use std::collections::BTreeMap;

use super::V3;
use super::compound::{BODIES, BODY, COUNTS, ENTRIES, FILTERS, INFO, SHAPES, a16, write_tree};
use super::mesh::{self, Bounds, Mesh, put_f32};
use super::phive::{Body, Chunk, Phive, tagfile_bytes};
use crate::bin::{put_u16, put_u32};
use crate::byml::{Dict, Document, Node};

/// A template's classes, as many as the writer asks for.
pub(crate) const CLASSES: [&str; 8] = [
    "hknpCompoundShape",
    "hknpMeshShape",
    "hknpMeshShape::ShapeTagTableEntry",
    "hkcdSimdTreeNamespace::Node",
    "hknpMeshShape::GeometrySection",
    "hknpAabb8TreeNode",
    "hknpMeshShape::GeometrySection::Primitive",
    "hkUint8",
];

/// A chunk of data.
pub(crate) fn data(tag: &[u8; 4], d: &[u8]) -> Chunk {
    Chunk { tag: *tag, body: Body::Data(d.to_vec()) }
}

/// A tagfile of these classes (none of them a template's) and these objects.
pub(crate) fn tag0(classes: &[&str], objects: Vec<u8>, items: &[[u32; 3]]) -> Chunk {
    let names: Vec<u8> = classes.iter().flat_map(|n| n.bytes().chain([0])).collect();
    let mut list = vec![classes.len() as u8 + 1];
    list.extend((0..classes.len()).flat_map(|k| [k as u8, 0]));
    let ty = Body::Chunks(vec![data(b"TST1", &names), data(b"TNA1", &list)]);
    let empty = Body::Chunks(vec![data(b"ITEM", &[]), data(b"PTCH", &[])]);
    let tops = vec![
        data(b"SDKV", b"20250200"),
        data(b"DATA", &[]),
        Chunk { tag: *b"TYPE", body: ty },
        Chunk { tag: *b"INDX", body: empty },
    ];
    Chunk { tag: *b"TAG0", body: Body::Chunks(tops) }.with_objects(objects, items)
}

/// A small compound as the game's are: a group of two instances (the second below the first) and one of one, three bodies
/// of a material each.
#[must_use]
pub fn small() -> Phive {
    small_of(0.0, 1, 2)
}

/// [`small`], its first instance's rotation about y (the quaternion's y), its second's body and the other group's as
/// given.
pub(crate) fn small_of(turn: f32, second: u16, other: u16) -> Phive {
    let one = Mesh {
        vertices: vec![[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
        triangles: vec![[0, 1, 2]],
        materials: vec![0],
    };
    let classes = tag0(&CLASSES, Vec::new(), &[]);
    let child = mesh::build(&one, &classes, 1).unwrap();
    let shape = |places: &[(V3, u16)]| {
        let n = places.len();
        let (inst, tree) = (0xC0, 0xC0 + 0x40 * n);
        let mut d = vec![0u8; tree + 0x100];
        d[0x18] = 9;
        d[0x38..0x40].copy_from_slice(&(inst as i64 - 0x38).to_le_bytes());
        put_u32(&mut d, 0x40, n as u32);
        d[0x50..0x58].copy_from_slice(&(tree as i64 - 0x50).to_le_bytes());
        put_u32(&mut d, 0x58, 2);
        let mut items = vec![
            [0, 0, 0],
            [1 | 0x10 << 24, 0, 1],
            [8 | 0x20 << 24, inst as u32, n as u32],
            [4 | 0x20 << 24, tree as u32, 2],
        ];
        let mut boxes = Vec::new();
        for (k, (t, body)) in places.iter().enumerate() {
            let (o, at) = (inst + 0x40 * k, d.len());
            let y = if k == 0 { turn } else { 0.0 };
            put_f32(&mut d, o + 4, y);
            put_f32(&mut d, o + 0xC, (1.0 - y * y).sqrt());
            for (a, v) in t.iter().enumerate() {
                put_f32(&mut d, o + 0x10 + 4 * a, *v);
            }
            put_u16(&mut d, o + 0x2C, *body);
            d[o + 0x30..o + 0x38].copy_from_slice(&(at as i64 - (o as i64 + 0x30)).to_le_bytes());
            d.extend_from_slice(&child.data);
            items.extend(child.items[1..].iter().map(|t| [t[0], t[1] + at as u32, t[2]]));
            boxes.push(Bounds { lo: *t, hi: [t[0] + 1.0, t[1], t[2] + 1.0] });
        }
        write_tree(&mut d, tree, &boxes);
        tagfile_bytes(&classes.with_objects(d, &items))
    };
    let mut info = vec![0u8; INFO];
    put_u32(&mut info, COUNTS + 8, 2);
    put_u32(&mut info, COUNTS + 20, 3);
    put_u32(&mut info, COUNTS + 24, 3);
    put_u32(&mut info, COUNTS + 28, 3);
    let mut bodies = vec![0u8; a16(3 * BODY)];
    for k in 0..3 {
        put_u32(&mut bodies, BODY * k, k as u32);
        put_u32(&mut bodies, BODY * k + 12, k as u32);
        put_u32(&mut bodies, BODY * k + 16, 1);
    }
    let mut sections = vec![Vec::new(); 160];
    (sections[0], sections[BODIES]) = (info, bodies);
    (sections[ENTRIES], sections[FILTERS]) = (vec![7; 48], vec![9; 48]);
    sections[SHAPES] = shape(&[([0.0, 100.0, 0.0], 0), ([120.0, -250.0, 0.0], second)]);
    sections[SHAPES + 1] = shape(&[([120.0, -250.0, 0.0], other)]);
    Phive { version: 0x202, file_type: 2, sections, used: SHAPES + 3 }
}

/// A body's shape as the paddle ship's is: a mesh, two materials and their filters.
#[must_use]
pub fn shape() -> Phive {
    let tag = tagfile_bytes(&tag0(&CLASSES, Vec::new(), &[]));
    Phive { version: 0x202, file_type: 0, sections: vec![tag, vec![7; 32], vec![9; 32], Vec::new()], used: 4 }
}

/// A model of two triangles, a floor and a wall, each of a material of its own.
#[must_use]
pub fn glb() -> Vec<u8> {
    let mut bin = Vec::new();
    for p in [[0.0f32, 0.0, 0.0], [0.0, 0.0, 10.0], [10.0, 0.0, 0.0], [0.0, 5.0, 0.0], [10.0, 5.0, 0.0]] {
        p.iter().for_each(|c| bin.extend_from_slice(&c.to_le_bytes()));
    }
    for i in [0u16, 1, 2, 0, 2, 4] {
        bin.extend_from_slice(&i.to_le_bytes());
    }
    let mut doc = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1,"material":0},
                                 {"attributes":{"POSITION":0},"indices":2,"material":1}]}],
        "materials":[{"name":"Floor"},{"name":"Wall"}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":5,"type":"VEC3"},
                     {"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"},
                     {"bufferView":1,"byteOffset":6,"componentType":5123,"count":3,"type":"SCALAR"}],
        "bufferViews":[{"buffer":0,"byteLength":60},{"buffer":0,"byteOffset":60,"byteLength":12}],
        "buffers":[{"byteLength":72}]}"#
        .as_bytes()
        .to_vec();
    while !doc.len().is_multiple_of(4) {
        doc.push(b' ');
    }
    let total = 12 + 8 + doc.len() + 8 + bin.len();
    let mut out = b"glTF".to_vec();
    for v in [2u32, total as u32, doc.len() as u32, 0x4E4F_534A] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&doc);
    for v in [bin.len() as u32, 0x004E_4942] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&bin);
    out
}

/// A game's files with these actors, each of one solid box, 1 m by 2 m by 3 m, standing on its origin, of a material
/// preset: `Wood`, or `Leaves`, which stop the camera alone.
#[must_use]
pub fn game_with(actors: &[(&str, &str)]) -> BTreeMap<String, Vec<u8>> {
    let named = |n: &str, more: &[(&str, Node)]| {
        let mut of = vec![("ComponentName", Node::string(n))];
        of.extend(more.iter().cloned());
        dict(&of)
    };
    let presets = vec![
        named("Wood", &[("Material", Node::string("Wood"))]),
        named("Leaves", &[("LayerHitMaskEntity", Node::string("Camera"))]),
    ];
    let config = dict(&[
        ("MaterialCollection", Node::Array(vec![Node::string("Undefined"), Node::string("Wood")])),
        ("MaterialPresetCollection", Node::Array(presets)),
        ("LayerHitMaskEntityCollection", Node::Array(vec![named("Camera", &[("MaskValue", Node::UInt64(0x20_0000))])])),
    ]);
    let boot = crate::sarc::build(&[("Phive/Config/PhiveConfig.byml", &file(config))]).unwrap_or_default();
    let packs = actors.iter().map(|(a, preset)| (format!("Pack/Actor/{a}.pack.zs"), pack(a, preset)));
    packs.chain([("Pack/Bootup.Nin_Ounce_NVN2.pack.zs".to_owned(), boot)]).collect()
}

fn dict(entries: &[(&str, Node)]) -> Node {
    let mut d = Dict::new();
    for (k, v) in entries {
        d.insert(*k, v.clone());
    }
    Node::Dict(d)
}

fn file(root: Node) -> Vec<u8> {
    Document { big_endian: false, version: 7, root: Some(root) }.write().unwrap_or_default()
}

/// The pack of one of [`game_with`]'s actors: its physics component, the controller set it names, and the set's shape.
fn pack(actor: &str, preset: &str) -> Vec<u8> {
    let v3 = |p: V3| dict(&[("X", Node::Float(p[0])), ("Y", Node::Float(p[1])), ("Z", Node::Float(p[2]))]);
    let work = |kind: &str| Node::string(&format!("Work/Phive/{kind}/{actor}.phive__{kind}.gyml"));
    let member = |kind: &str| format!("Phive/{kind}/{actor}.phive__{kind}.bgyml");
    let physics = format!("Component/Physics/{actor}.engine__component__PhysicsParam.bgyml");
    let components = dict(&[("PhysicsRef", Node::string(&format!("?{physics}")))]);
    let shape = dict(&[("Name", Node::string("Physical")), ("FilePath", work("ShapeParam"))]);
    let one = dict(&[
        ("Center", v3([0.0, 1.0, 0.0])),
        ("HalfExtents", v3([0.5, 1.0, 1.5])),
        ("MaterialPresets", Node::Array(vec![Node::string(preset)])),
    ]);
    let files = [
        (format!("Actor/{actor}.engine__actor__ActorParam.bgyml"), file(dict(&[("Components", components)]))),
        (physics, file(dict(&[("ControllerSetPath", work("ControllerSetParam"))]))),
        (member("ControllerSetParam"), file(dict(&[("ShapeNamePathAry", Node::Array(vec![shape]))]))),
        (member("ShapeParam"), file(dict(&[("Box", Node::Array(vec![one]))]))),
    ];
    let members: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    crate::sarc::build(&members).unwrap_or_default()
}
