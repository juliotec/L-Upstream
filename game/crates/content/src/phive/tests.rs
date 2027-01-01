//! The compound read back as the game reads it: vertices at 1/512 m over the section's origin, the 8-bit tree's
//! boxes at `(q + offset) * scale`, a leaf when its third index is above its fourth.

use super::mesh::{self, Mesh};
use super::tagfile::{self, packed};
use super::{Placed, Solid, Water, shapes, static_compound};
use crate::byml::{Dict, Node};

fn solid(centre: [f64; 3], size: [f64; 3], turn: f64) -> Solid {
    Solid::ground(centre, size, turn)
}

/// The vertices of a mesh in the map's metres.
fn world(m: &Mesh) -> Vec<[f64; 3]> {
    m.verts
        .iter()
        .map(|v| [0, 1, 2].map(|k| (i64::from(v[k]) + i64::from(m.origin[k])) as f64 / 512.0 + f64::from(m.centre[k])))
        .collect()
}

/// A box in the mesh's metres.
type Bounds = ([f32; 3], [f32; 3]);

/// Every primitive under the tree's root, with the boxes it is under, as the game walks the tree.
fn walk(m: &Mesh) -> Vec<(usize, Vec<Bounds>)> {
    let mut out = Vec::new();
    fn go(m: &Mesh, i: usize, above: Vec<Bounds>, out: &mut Vec<(usize, Vec<Bounds>)>) {
        let n = &m.bvh[i];
        let leaf = n.data[2] > n.data[3];
        for c in 0..4 {
            let byte = |w: u32| ((w >> (8 * c)) & 0xff) as i32;
            if byte(n.boxes[0]) > byte(n.boxes[1]) {
                continue;
            }
            let at = |w: u32, k: usize| (byte(w) + i32::from(m.offset8[k])) as f32 * m.scale8[k];
            let b = ([0, 1, 2].map(|k| at(n.boxes[2 * k], k)), [0, 1, 2].map(|k| at(n.boxes[2 * k + 1], k)));
            let mut path = above.clone();
            path.push(b);
            if leaf {
                out.push((n.data[c] as usize, path));
            } else {
                go(m, n.data[c] as usize, path, out);
            }
        }
    }
    go(m, 0, Vec::new(), &mut out);
    out
}

#[test]
fn a_box_is_its_eight_corners_and_six_faces_each_facing_out() {
    let ms = mesh::meshes(&[solid([10.0, 98.0, -4.0], [4.0, 2.0, 6.0], 0.0)]).unwrap();
    assert_eq!(ms.len(), 1);
    let m = &ms[0];
    let v = world(m);
    for p in &v {
        assert!((p[0] - 8.0).abs() < 1e-3 || (p[0] - 12.0).abs() < 1e-3, "{p:?}");
        assert!((p[1] - 97.0).abs() < 1e-3 || (p[1] - 99.0).abs() < 1e-3, "{p:?}");
        assert!((p[2] + 7.0).abs() < 1e-3 || (p[2] + 1.0).abs() < 1e-3, "{p:?}");
    }
    assert_eq!(m.prims.len(), 6);
    let centre = [10.0, 98.0, -4.0];
    for f in &m.prims {
        let [a, b, c] = [v[f[0] as usize], v[f[1] as usize], v[f[2] as usize]];
        let (u, w) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
        let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
        let out = [0, 1, 2].map(|k| a[k] - centre[k]);
        assert!(n[0] * out[0] + n[1] * out[1] + n[2] * out[2] > 0.0, "face {f:?} faces in");
        assert_ne!(f[2], f[3], "a quad");
    }
}

/// A tree the game could not leave (a node leading to itself), one that misses a quad and one that names a quad it does
/// not have are refused before anything is written.
#[test]
fn a_tree_the_game_could_not_walk_is_refused() {
    let boxes: Vec<_> = (0..8).map(|i| solid([f64::from(i) * 5.0, 0.0, 2.0], [2.0; 3], 0.0)).collect();
    let made = || mesh::meshes(&boxes).unwrap().remove(0);
    let m = made();
    assert_eq!(mesh::sound(&m.bvh, m.prims.len()), Ok(()));
    assert_eq!(
        mesh::sound(&m.bvh, m.prims.len() + 1).unwrap_err(),
        "a mesh's tree does not reach all its nodes and quads"
    );
    let mut looped = made();
    let root = &mut looped.bvh[0];
    assert!(root.data[2] <= root.data[3], "48 quads: the root is an inner node");
    root.data[0] = 0;
    assert_eq!(mesh::sound(&looped.bvh, m.prims.len()).unwrap_err(), "a mesh's tree meets its node 0 twice");
    let mut past = made();
    let leaf = past.bvh.iter_mut().find(|n| n.data[2] > n.data[3]).unwrap();
    leaf.data[0] = 250;
    assert!(mesh::sound(&past.bvh, m.prims.len()).unwrap_err().contains("its quad 250 twice, or has no such quad"));
}

/// A corner past 20 km or no number, and solids of more pieces than a compound holds, are refused by name (at once:
/// nothing is cut first).
#[test]
fn a_corner_too_far_out_and_a_solid_too_big_are_refused() {
    let refused = |s: Solid| mesh::meshes(&[s]).err().unwrap();
    assert!(mesh::meshes(&[solid([19_990.0, 0.0, 0.0], [10.0; 3], 0.0)]).is_ok());
    assert!(refused(solid([20_000.0, 0.0, 0.0], [10.0; 3], 0.0)).contains("past 20000 m from the middle"));
    assert!(refused(solid([f64::NAN, 0.0, 0.0], [10.0; 3], 0.0)).contains("or no number"));
    assert!(refused(solid([0.0; 3], [1e12, 1.0, 1.0], 0.0)).contains("past 20000 m from the middle"));
    assert!(refused(solid([0.0; 3], [30_000.0; 3], 0.0)).contains("a compound holds no more"));
    let far = [[0.0, 0.0, 0.0], [1e9, 0.0, 0.0], [1e9, 0.0, 1.0], [0.0, 0.0, 1.0]];
    assert!(mesh::quad_meshes(&[far]).err().unwrap().contains("past 20000 m from the middle"));
}

#[test]
fn a_turned_box_turns_about_the_up_axis_as_a_placement_does() {
    let m = &mesh::meshes(&[solid([0.0, 0.0, 0.0], [10.0, 1.0, 2.0], std::f64::consts::FRAC_PI_2)]).unwrap()[0];
    let v = world(m);
    // (a quarter turn: x' = z, z' = -x: the 10 m side along z)
    let span =
        |k: usize| v.iter().map(|p| p[k]).fold(f64::MIN, f64::max) - v.iter().map(|p| p[k]).fold(f64::MAX, f64::min);
    assert!((span(0) - 2.0).abs() < 1e-2 && (span(2) - 10.0).abs() < 1e-2, "{} {}", span(0), span(2));
}

#[test]
fn every_primitive_is_in_one_leaf_inside_every_box_above_it() {
    let solids: Vec<Solid> = (0..30)
        .map(|i| {
            solid(
                [(i % 6) as f64 * 7.0 - 20.0, 100.0 + (i / 6) as f64, (i / 6) as f64 * 9.0 - 20.0],
                [3.0, 1.0 + (i % 3) as f64, 4.0],
                0.3 * i as f64,
            )
        })
        .collect();
    for m in mesh::meshes(&solids).unwrap() {
        let v = world(&m);
        let reached = walk(&m);
        let mut seen = vec![0; m.prims.len()];
        for (p, boxes) in &reached {
            seen[*p] += 1;
            for &i in &m.prims[*p] {
                let q = v[i as usize];
                for (lo, hi) in boxes {
                    for k in 0..3 {
                        let local = q[k] - f64::from(m.centre[k]);
                        assert!(
                            f64::from(lo[k]) <= local && local <= f64::from(hi[k]),
                            "prim {p} vertex {q:?} outside {lo:?}..{hi:?}"
                        );
                    }
                }
            }
        }
        assert!(seen.iter().all(|&n| n == 1), "each primitive in one leaf: {seen:?}");
        for n in &m.bvh {
            let lanes = (0..4).filter(|&c| (n.boxes[0] >> (8 * c)) & 0xff <= (n.boxes[1] >> (8 * c)) & 0xff).count();
            assert!(lanes >= 1, "a node with no lane");
        }
    }
}

#[test]
fn a_big_floor_is_cut_into_meshes_each_within_what_a_u16_spans() {
    let ms = mesh::meshes(&[solid([0.0, 97.5, 0.0], [400.0, 1.0, 300.0], 0.4)]).unwrap();
    assert!(ms.len() >= 48, "{} meshes", ms.len());
    for m in &ms {
        assert!(m.verts.len() <= 255 && m.prims.len() <= 255);
        assert!((0..3).all(|k| m.hi[k] - m.lo[k] < 128.0));
    }
    // (the pieces together are the floor: its area on top)
    let top: f64 = ms.iter().map(|m| m.prims.len() as f64 / 6.0).sum::<f64>() * (400.0 / 8.0) * (300.0 / 6.0);
    assert!((top - 400.0 * 300.0).abs() < 1.0, "{top}");
}

#[test]
fn packed_integers_are_havoks() {
    let p = |v: u64| {
        let mut b = Vec::new();
        packed(&mut b, v);
        b
    };
    assert_eq!(p(0x7f), [0x7f]);
    assert_eq!(p(184), [0x80, 0xb8], "a type's size as the game's files write it");
    assert_eq!(p(0x8204), [0xc0, 0x82, 0x04]);
    assert_eq!(p(0x174605), [0xd7, 0x46, 0x05], "a float's format word");
    assert_eq!(p(0x20_0000), [0xe0, 0x20, 0x00, 0x00]);
}

#[test]
fn the_type_section_interns_a_templates_type_right_after_its_name() {
    let t = tagfile::types();
    assert_eq!(&t[4..8], b"TYPE");
    let at = t.windows(4).position(|w| w == b"TST1").unwrap();
    let strings = &t[at + 4..at + 120];
    let start = b"hknpCompoundShape\0hknpShape\0hkFreeListRelArray\0tVALUE_TYPE\0hknpShapeInstance\0vGROWTH\0";
    assert_eq!(&strings[..start.len()], start);
    assert_eq!(t.len(), 3904, "as long as the game's");
}

#[test]
fn a_compound_has_its_head_its_one_actor_its_bodies_and_its_shapes() {
    let f = static_compound(
        "Mc1_Hollow",
        0x1234_5678_9abc_def1,
        &[solid([0.0, 97.5, 0.0], [120.0, 1.0, 40.0], 0.0)],
        &[],
        &[],
    )
    .unwrap();
    assert_eq!(&f[..12], b"Phive\0\x02\x02\xff\xfe\x02\xa0");
    let off = |i: usize| u32::from_le_bytes(f[12 + 4 * i..16 + 4 * i].try_into().unwrap()) as usize;
    let size = |i: usize| u32::from_le_bytes(f[12 + 640 + 4 * i..16 + 640 + 4 * i].try_into().unwrap()) as usize;
    assert_eq!(off(0), 1296);
    assert_eq!(size(0), 51888);
    assert_eq!(&f[off(0) + 51744..off(0) + 51754], b"Mc1_Hollow");
    let bodies = size(4) / 20;
    assert_eq!(bodies, 2, "a 120 m floor: three 40 m pieces, centred at -40, 0 and 40: two 50 m cells");
    assert_eq!(
        &f[off(0) + 49152..off(0) + 49184],
        &[2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]
    );
    // (the actor: bodies 0 to 1, its hash in the map at its slot, hash % 2)
    assert_eq!(&f[off(1)..off(1) + 8], &[0, 0, 0, 0, 1, 0, 0, 0]);
    assert_eq!(&f[off(2) + 8..off(2) + 16], &0x1234_5678_9abc_def1u64.to_le_bytes());
    assert_eq!(&f[off(11) + 4..off(11) + 8], b"TAG0");
    assert_eq!(off(11) % 8, 0);
    assert_eq!(off(13), off(11) + size(11), "the last two slots empty, at the end");
    assert_eq!(&f[off(0) + 49208..off(0) + 49216], &[0; 8], "no water");
    assert_eq!(&f[off(0) + 51872..off(0) + 51888], &[0; 16], "none to make");
}

#[test]
fn a_compounds_water_is_its_boxes_after_its_shapes_as_the_games_maps_write_theirs() {
    let floor = [solid([0.0, 97.5, 0.0], [40.0, 1.0, 40.0], 0.0)];
    let pool =
        [Water { at: [2.0, 99.0, -3.0], size: [3.0, 2.0, 4.0], turn: std::f64::consts::FRAC_PI_2, actor: 0xabcd }];
    let f = static_compound("Mc1_Hollow", 2, &floor, &[], &pool).unwrap();
    assert!(static_compound("Mc1_Hollow", 0xabcd, &floor, &[], &pool).is_err(), "an actor's hash twice");
    let off = |i: usize| u32::from_le_bytes(f[12 + 4 * i..16 + 4 * i].try_into().unwrap()) as usize;
    let size = |i: usize| u32::from_le_bytes(f[12 + 640 + 4 * i..16 + 640 + 4 * i].try_into().unwrap()) as usize;
    assert_eq!(&f[off(0) + 49208..off(0) + 49216], &[0, 0, 1, 0, 0, 0, 0, 0], "one box, the second count");
    assert_eq!(&f[off(0) + 51872..off(0) + 51888], &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], "one to make");
    assert_eq!(size(12), 72 + 8, "a box and the section's 8 zero bytes");
    let w = &f[off(12)..off(12) + 80];
    let float = |at: usize| f32::from_le_bytes(w[at..at + 4].try_into().unwrap());
    assert_eq!(&w[..8], &[0; 8]);
    assert_eq!(
        (8..48).step_by(4).map(float).collect::<Vec<_>>(),
        [1.0, 3.0, 2.0, 4.0, 0.0, std::f32::consts::FRAC_PI_2, 0.0, 2.0, 99.0, -3.0],
        "1, its size, its rotation, its actor's place"
    );
    assert_eq!(u32::from_le_bytes(w[48..52].try_into().unwrap()), 28, "water's material");
    assert_eq!(&w[52..56], &[0; 4]);
    assert_eq!(u64::from_le_bytes(w[56..64].try_into().unwrap()), 0xabcd, "its actor's");
    assert_eq!(&w[64..80], &[0; 16]);
    // (the plane an actor of the compound with no body, found by its hash)
    assert_eq!(size(1), 64);
    assert_eq!(
        &f[off(1) + 32..off(1) + 52],
        &[[0xff; 8].as_slice(), &0xabcdu64.to_le_bytes(), &0xabcdu32.to_le_bytes()].concat()[..]
    );
    assert_eq!(u32::from_le_bytes(f[off(0) + 49168..off(0) + 49172].try_into().unwrap()), 2, "two actors");
    let slot = (0xabcd % 4) as usize;
    assert_eq!(&f[off(2) + 8 * slot..off(2) + 8 * slot + 8], &0xabcdu64.to_le_bytes());
    assert_eq!(&f[off(3) + 2 * slot..off(3) + 2 * slot + 2], &[1, 0], "its slot's actor, the second");
    assert_eq!(size(3), 16);
    assert_eq!((size(13), size(14)), (0, 0), "then the two empty slots");
    assert_eq!(off(14), off(12) + 80);
}

/// A cube's corners, `h` from the origin each way.
fn cube(h: f64) -> Vec<[f64; 3]> {
    (0..8).map(|i| [0, 1, 2].map(|k| if i >> k & 1 == 1 { h } else { -h })).collect()
}

/// A triangle's outward side: its normal points away from the hull's centre.
fn outward(q: &shapes::Quad, centre: [f64; 3]) -> bool {
    let e1 = [0, 1, 2].map(|k| q[1][k] - q[0][k]);
    let e2 = [0, 1, 2].map(|k| q[2][k] - q[0][k]);
    let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
    (0..3).map(|k| n[k] * (q[0][k] - centre[k])).sum::<f64>() > 0.0
}

#[test]
fn a_hull_is_triangles_counter_clockwise_from_outside() {
    let h = shapes::hull(&cube(1.0));
    assert_eq!(h.len(), 12, "two a face");
    assert!(h.iter().all(|q| q[2] == q[3]), "triangles: the last two corners the same");
    assert!(h.iter().all(|q| outward(q, [0.0; 3])));
    // (a point inside adds nothing)
    let mut inside = cube(1.0);
    inside.push([0.1, 0.2, 0.0]);
    assert_eq!(shapes::hull(&inside).len(), h.len());
}

/// BeanBot's review 9119 (#4531): points on a face that are no corner of it (an edge's middle, the face's centre, in any
/// order) make no triangle of no area and pull no edge inwards: the cube's twelve triangles, its whole surface.
#[test]
fn a_hull_s_faces_are_of_their_corners_alone() {
    let more = [[1.0, 0.0, 1.0], [0.0, 1.0, 0.0], [0.2, 1.0, -0.3], [0.0, 0.0, -1.0]];
    let (mut last, mut first) = (cube(1.0), more.to_vec());
    last.extend(more);
    first.extend(cube(1.0));
    for points in [last, first] {
        let h = shapes::hull(&points);
        assert_eq!(h.len(), 12, "two a face");
        assert!(h.iter().all(|q| outward(q, [0.0; 3])));
        let area = |q: &shapes::Quad| {
            let (a, b) = ([0, 1, 2].map(|k| q[1][k] - q[0][k]), [0, 1, 2].map(|k| q[2][k] - q[0][k]));
            let c = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
            c.iter().map(|v| v * v).sum::<f64>().sqrt() / 2.0
        };
        assert!(h.iter().all(|q| (area(q) - 2.0).abs() < 1e-9), "each half a side: {h:?}");
    }
}

#[test]
fn a_placement_turns_its_bodies_as_a_solid_turns() {
    let q = [[1.0, 0.0, 0.0]; 4];
    let p = shapes::placed(&[q], [10.0, 100.0, 0.0], [0.0, std::f64::consts::FRAC_PI_2, 0.0], [2.0, 1.0, 1.0]);
    let c = p[0][0];
    assert!((c[0] - 10.0).abs() < 1e-9 && (c[1] - 100.0).abs() < 1e-9 && (c[2] + 2.0).abs() < 1e-9, "{c:?}");
    let tri = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
    let m = shapes::placed(&[tri], [0.0; 3], [0.0; 3], [-1.0, 1.0, 1.0]);
    assert_eq!(m[0][2], m[0][3], "a mirrored triangle is still a triangle");
    assert_eq!(m[0][1], [0.0, 1.0, 0.0], "its corners the other way");
}

/// A `.bphsh` made by hand: a `Phive` head, then a tagfile whose DATA is one mesh shape of one section: a unit
/// square's four corners at 1/512 m.
fn mesh_file_of_a_square() -> Vec<u8> {
    let mut d = vec![0u8; 256];
    d[24..26].copy_from_slice(&[7, 2]);
    for k in 0..3 {
        d[80 + 4 * k..84 + 4 * k].copy_from_slice(&(1.0f32 / 512.0).to_le_bytes());
    }
    let view = |d: &mut Vec<u8>, field: usize, to: usize, n: u32| {
        d[field..field + 4].copy_from_slice(&((to as i32) - (field as i32)).to_le_bytes());
        d[field + 4..field + 8].copy_from_slice(&n.to_le_bytes());
    };
    view(&mut d, 136, 144, 1);
    // (the section at 144: its primitives at 208, its vertices at 224, its origin y 100 m)
    view(&mut d, 144 + 8, 208, 1);
    view(&mut d, 144 + 16, 224, 24);
    d[144 + 36..144 + 40].copy_from_slice(&(100 * 512i32).to_le_bytes());
    d[208..212].copy_from_slice(&[0, 1, 2, 3]);
    for (i, v) in [[0u16, 0, 0], [512, 0, 0], [512, 0, 512], [0, 0, 512]].iter().enumerate() {
        for (k, c) in v.iter().enumerate() {
            d[224 + 6 * i + 2 * k..226 + 6 * i + 2 * k].copy_from_slice(&c.to_le_bytes());
        }
    }
    let sec = |sig: &[u8; 4], body: &[u8]| {
        let mut s = ((body.len() + 8) as u32 | 0x4000_0000).to_be_bytes().to_vec();
        s.extend(sig);
        s.extend(body);
        s
    };
    let mut body = sec(b"SDKV", b"20250200");
    body.extend(sec(b"DATA", &d));
    let mut f = b"Phive\0\x01\0".to_vec();
    f.extend(vec![0u8; 40]);
    f.extend(((body.len() + 8) as u32).to_be_bytes());
    f.extend(b"TAG0");
    f.extend(body);
    f
}

#[test]
fn a_mesh_shape_s_file_is_read_as_its_quads_in_metres() {
    let q = shapes::mesh_file(&mesh_file_of_a_square()).unwrap();
    assert_eq!(q, vec![(0, [[0.0, 100.0, 0.0], [1.0, 100.0, 0.0], [1.0, 100.0, 1.0], [0.0, 100.0, 1.0]])]);
    let mut not = mesh_file_of_a_square();
    let at = not.windows(4).position(|w| w == b"DATA").unwrap() + 4 + 24;
    not[at] = 9;
    assert!(shapes::mesh_file(&not).is_err(), "a compound is not a mesh shape");
}

/// A physics component as the pack gives it: its controller set put in, its entities and shapes too.
fn physics(entities: Option<Vec<Node>>, shapes_: Vec<(&str, Node)>, sensors: Vec<&str>) -> Node {
    let mut set = Dict::new();
    if let Some(e) = entities {
        set.insert("RigidBodyEntityNamePathAry", Node::Array(e));
    }
    set.insert("ShapeNamePathAry", Node::Array(shapes_.into_iter().map(|(n, s)| named(n, s)).collect()));
    set.insert(
        "RigidBodySensorNamePathAry",
        Node::Array(sensors.into_iter().map(|s| named(s, dict(&[("ShapeName", Node::string(s))]))).collect()),
    );
    dict(&[("ControllerSetPath", Node::Dict(set))])
}
fn named(name: &str, file: Node) -> Node {
    dict(&[("Name", Node::string(name)), ("FilePath", file)])
}
fn dict(entries: &[(&str, Node)]) -> Node {
    let mut d = Dict::new();
    for (k, v) in entries {
        d.insert(*k, v.clone());
    }
    Node::Dict(d)
}
fn box_shape(h: f64) -> Node {
    let v = |x: f64| dict(&[("X", Node::Float(x as f32)), ("Y", Node::Float(x as f32)), ("Z", Node::Float(x as f32))]);
    dict(&[("Box", Node::Array(vec![dict(&[("HalfExtents", v(h))])]))])
}

/// A stair of the game's has its ramp and its steps each on a layer of its own. One of steps alone is met by everybody, as
/// any other shape is.
#[test]
fn a_stairs_ramp_and_steps_are_on_their_own_layers() {
    let config = shapes::Config::default();
    let layers = |stair: &[(&'static str, Node)]| {
        let all = shapes::bodies(&physics(None, stair.to_vec(), vec![]), &config, &|_| None).unwrap();
        all.iter().map(|b| b.layer).collect::<Vec<_>>()
    };
    let both = [("Physical", box_shape(0.5)), ("StairStep", box_shape(1.0)), ("StairSlope", box_shape(2.0))];
    assert_eq!(layers(&both), [6, shapes::STEPS_LAYER, shapes::RAMP_LAYER]);
    assert_eq!(layers(&both[1..2]), [6]);
}

#[test]
fn an_actor_s_static_bodies_are_baked_and_its_moving_or_filtered_ones_are_not() {
    let none = |_: &str| None;
    let entity = |name: &str, extra: &[(&str, Node)]| {
        let mut e = vec![("ShapeName", Node::string(name))];
        e.extend(extra.iter().cloned());
        named(name, dict(&e))
    };
    // (a tree: its static body, baked)
    let tree = physics(Some(vec![entity("StaticBody", &[])]), vec![("StaticBody", box_shape(0.5))], vec![]);
    assert!(!shapes::bodies(&tree, &shapes::Config::default(), &none).unwrap().is_empty());
    // (a box that moves, grass that hits only small things, a navmesh cut: none)
    for extra in [
        vec![("MotionType", Node::UInt(3_498_399_415))],
        vec![("EnableLayerHitMask", Node::string("FilterSmallObjectAndCameraSight"))],
        vec![("LayerEntity", Node::string("NoHit"))],
    ] {
        let p = physics(Some(vec![entity("Physical", &extra)]), vec![("Physical", box_shape(0.5))], vec![]);
        assert!(shapes::bodies(&p, &shapes::Config::default(), &none).unwrap().is_empty(), "{extra:?}");
    }
    // (a prop whose entities are in a parent outside its pack: its shapes, but its sensor's)
    let prop = physics(None, vec![("Physical", box_shape(0.5)), ("Tgt", box_shape(9.0))], vec!["Tgt"]);
    let q = shapes::bodies(&prop, &shapes::Config::default(), &none).unwrap();
    assert!(
        !q.is_empty()
            && q.iter().flat_map(|b| b.quads.iter().flatten()).all(|p| p.iter().all(|c| c.abs() <= 0.5 + 1e-6)),
        "the sensor's left out"
    );
    // (a mesh the game has not: why)
    let mesh = dict(&[(
        "PhshMesh",
        Node::Array(vec![dict(&[("PhshMeshPath", Node::string("Work/Phive/Shape/Dcc/Land_X__Physical.phsh"))])]),
    )]);
    let p = physics(None, vec![("Physical", mesh)], vec![]);
    let err = shapes::bodies(&p, &shapes::Config::default(), &none).unwrap_err();
    assert!(err.contains("Phive/Shape/Dcc/Land_X__Physical.Nin_Ounce_NVN2.bphsh.zs"), "{err}");
    let read =
        |path: &str| (path == "Phive/Shape/Dcc/Land_X__Physical.Nin_Ounce_NVN2.bphsh.zs").then(mesh_file_of_a_square);
    assert_eq!(shapes::bodies(&p, &shapes::Config::default(), &read).unwrap().len(), 1);
}

/// A villager's shapes are theirs as they stand, sit and lie down: in the ground, they would stand on their own body lying
/// there, 0.7 m up, and leave it behind as they walk off.
#[test]
fn who_walks_is_not_part_of_the_ground() {
    let shapes_of = |controller: Option<Node>| {
        let Node::Dict(mut physics) =
            physics(None, vec![("Standing", box_shape(0.9)), ("Down", box_shape(0.35))], vec![])
        else {
            unreachable!()
        };
        if let (Some(c), Some(Node::Dict(set))) = (controller, physics.get_mut("ControllerSetPath")) {
            set.insert("PathCharacterController", c);
        }
        shapes::bodies(&Node::Dict(physics), &shapes::Config::default(), &|_: &str| None).unwrap().len()
    };
    let file = "Work/Phive/CharacterControllerParam/Npc_Someone.phive__CharacterControllerParam.gyml";
    assert_eq!(shapes_of(Some(Node::string(file))), 0, "its file outside the pack");
    assert_eq!(shapes_of(Some(dict(&[("Mass", Node::Float(60.0))]))), 0, "its file put in");
    // (the same shapes of a thing that does not walk)
    assert_ne!(shapes_of(None), 0);
    assert_ne!(shapes_of(Some(Node::string(""))), 0);
}

#[test]
fn a_compound_holds_the_bodies_beside_its_solids() {
    let floor = [solid([0.0, 97.5, 0.0], [40.0, 1.0, 40.0], 0.0)];
    let quads = shapes::placed(&shapes::hull(&cube(0.5)), [3.0, 110.0, 3.0], [0.0; 3], [1.0; 3]);
    let body = shapes::Body { quads, surface: shapes::Surface::GROUND, layer: 6, persistence: 1 };
    let tree = [Placed { hash: 0x77, bodies: vec![body] }];
    let alone = static_compound("Mc1_Hollow", 2, &floor, &[], &[]).unwrap();
    let both = static_compound("Mc1_Hollow", 2, &floor, &tree, &[]).unwrap();
    let off = |f: &[u8], i: usize| u32::from_le_bytes(f[12 + 4 * i..16 + 4 * i].try_into().unwrap()) as usize;
    let count = |f: &[u8]| u32::from_le_bytes(f[off(f, 0) + 49152..off(f, 0) + 49156].try_into().unwrap());
    assert_eq!(count(&alone), 1);
    assert_eq!(count(&both), 2, "the tree's body a mesh of its own");
    assert!(static_compound("Mc1_Hollow", 2, &[], &tree, &[]).is_ok(), "bodies alone, as a map of no solids");
}

/// A mesh file of two squares, the second of the property 1, its properties in the `Phive` head's sections 1 and 2
/// (as the game's `.bphsh`: the tagfile, then its properties and what they hit).
fn mesh_file_of_two_squares() -> Vec<u8> {
    let one = mesh_file_of_a_square();
    let tag = one.windows(4).position(|w| w == b"TAG0").unwrap() - 4;
    let d = one.windows(4).position(|w| w == b"DATA").unwrap() + 4;
    let mut f = one.clone();
    f.truncate(d);
    let mut data = one[d..].to_vec();
    data.resize(288, 0);
    let view = |data: &mut Vec<u8>, field: usize, to: usize, n: u32| {
        data[field..field + 4].copy_from_slice(&((to as i32) - (field as i32)).to_le_bytes());
        data[field + 4..field + 8].copy_from_slice(&n.to_le_bytes());
    };
    view(&mut data, 144 + 8, 208, 2);
    data[212..216].copy_from_slice(&[3, 2, 1, 0]);
    // (the tag table: from key 0 the tag 0, from key 2 (the second primitive) the tag 1, the end's)
    view(&mut data, 96, 256, 3);
    for (k, (key, t)) in [(0u32, 0u16), (2, 1), (510, u16::MAX)].iter().enumerate() {
        data[256 + 8 * k..260 + 8 * k].copy_from_slice(&key.to_le_bytes());
        data[260 + 8 * k..262 + 8 * k].copy_from_slice(&t.to_le_bytes());
    }
    f.extend(&data);
    // (the sizes of the DATA and of the TAG0 holding it, grown by as much)
    let grow = (data.len() - (one.len() - d)) as u32;
    for at in [d - 8, tag] {
        let v = u32::from_be_bytes(f[at..at + 4].try_into().unwrap());
        f[at..at + 4].copy_from_slice(&(v + grow).to_be_bytes());
    }
    let end = f.len();
    let props: Vec<u8> = [(14u32, 0u32, 4u64), (27, 0, 0)]
        .iter()
        .flat_map(|(m, s, t)| [m.to_le_bytes().to_vec(), s.to_le_bytes().to_vec(), t.to_le_bytes().to_vec()].concat())
        .collect();
    let hits: Vec<u8> = [(0x399fffu64, u64::MAX), (0x208010, 0x80)]
        .iter()
        .flat_map(|(l, s)| [l.to_le_bytes(), s.to_le_bytes()].concat())
        .collect();
    f.extend(&props);
    f.extend(&hits);
    f[8..12].copy_from_slice(&[0xff, 0xfe, 0, 3]);
    for (i, (o, n)) in [(tag, end - tag), (end, 32), (end + 32, 32)].iter().enumerate() {
        f[12 + 4 * i..16 + 4 * i].copy_from_slice(&(*o as u32).to_le_bytes());
        f[24 + 4 * i..28 + 4 * i].copy_from_slice(&(*n as u32).to_le_bytes());
    }
    f
}

#[test]
fn a_mesh_s_primitives_have_its_properties_by_its_tag_table() {
    let f = mesh_file_of_two_squares();
    let q = shapes::mesh_file(&f).unwrap();
    assert_eq!(q.iter().map(|(p, _)| *p).collect::<Vec<_>>(), [0, 1]);
    let s = shapes::mesh_surfaces(&f).unwrap();
    // (each hitting at most what a static entity of the default mask hits, as Kakariko's compound has its trees')
    assert_eq!((s[0].material, s[0].tags, s[0].layers, s[0].sublayers), (14, 4, 0x39_9fff, 0x07ff_ffff_eeff_ffff));
    assert_eq!((s[1].material, s[1].layers, s[1].sublayers), (27, 0x20_8010, 0x80));
    assert!(s[0].hits_player() && !s[1].hits_player(), "a trunk Link bumps into, a canopy he goes through");
    assert!(shapes::mesh_surfaces(&mesh_file_of_a_square()).unwrap().is_empty(), "a file of no properties");
}

/// The game's physics settings as far as a tree's presets go (the game's materials' places, its masks' values).
fn config() -> shapes::Config {
    let s = Node::string;
    let mut materials: Vec<String> = (0..28).map(|k| format!("M{k}")).collect();
    materials[14] = "Wood".to_owned();
    materials[27] = "AirWall".to_owned();
    let named_list = |n: &[String]| Node::Array(n.iter().map(|m| dict(&[("ComponentName", s(m))])).collect());
    let mask = |n: &str, v: u64| dict(&[("ComponentName", s(n)), ("MaskValue", Node::UInt64(v))]);
    let preset = |n: &str, material: &str, layers: &str| {
        dict(&[
            ("ComponentName", s(n)),
            ("Material", s(material)),
            ("SubMaterial", s(if material.is_empty() { "" } else { "Undefined" })),
            ("LayerHitMaskEntity", s(layers)),
            ("SubLayerHitMaskEntity", s("")),
            ("UserShapeTagMask", Node::Array(Vec::new())),
        ])
    };
    shapes::Config::new(dict(&[
        ("MaterialCollection", named_list(&materials)),
        ("SubMaterialCollection", Node::Array(vec![s("Undefined")])),
        ("LayerEntityCollection", Node::Array(["Object", "SmallObject", "GroundObject"].map(s).to_vec())),
        (
            "LayerHitMaskEntityCollection",
            Node::Array(vec![
                mask("FilterCameraSight", 0x39_afff),
                mask("FilterCameraBody", 0x39_9fff),
                mask("HitOnlyCameraBodyAndSight", 0x20_b000),
            ]),
        ),
        (
            "MaterialPresetCollection",
            Node::Array(vec![
                preset("Material_Wood", "Wood", ""),
                preset("Filter_CameraSight", "", "FilterCameraSight"),
                preset("Filter_CameraBody", "", "FilterCameraBody"),
                preset("Material_AirWall_ForCamera", "AirWall", "HitOnlyCameraBodyAndSight"),
            ]),
        ),
    ]))
}

#[test]
fn a_primitive_s_presets_make_its_surface_as_the_game_s_compounds_have_it() {
    let c = config();
    // (Hyrule Castle's Obj_Tree_A_01 in its compound: its trunk wood hitting all but the camera's sight, its canopy an
    // air wall only the camera's fade hits)
    let trunk = c.surface(&["Material_Wood", "Filter_CameraSight"]).unwrap();
    assert_eq!((trunk.material, trunk.layers, trunk.sublayers), (14, 0x39_afff, 0x07ff_ffff_eeff_ffff));
    let canopy = c.surface(&["Material_AirWall_ForCamera", "Filter_CameraBody", "Filter_CameraSight"]).unwrap();
    assert_eq!((canopy.material, canopy.layers), (27, 0x20_8000));
    assert!(trunk.hits_player() && !canopy.hits_player());
    assert!(c.surface(&["Material_Nothing"]).unwrap_err().contains("Material_Nothing"));
}

#[test]
fn an_object_s_bodies_are_on_its_entity_s_layer_one_a_surface() {
    let s = Node::string;
    let v = |x: f32, y: f32, z: f32| dict(&[("X", Node::Float(x)), ("Y", Node::Float(y)), ("Z", Node::Float(z))]);
    let presets = |p: &[&str]| Node::Array(p.iter().map(|n| s(n)).collect());
    let crown: Vec<Node> = (0..8)
        .map(|i| {
            v(
                if i & 1 == 1 { 3.0 } else { -3.0 },
                if i & 2 == 2 { 11.0 } else { 7.0 },
                if i & 4 == 4 { 3.0 } else { -3.0 },
            )
        })
        .collect();
    let shape = dict(&[
        (
            "Cylinder",
            Node::Array(vec![dict(&[
                ("CenterA", v(0.0, 0.0, 0.0)),
                ("CenterB", v(0.0, 8.0, 0.0)),
                ("Radius", Node::Float(0.37)),
                ("MaterialPresets", presets(&["Material_Wood", "Filter_CameraSight"])),
            ])]),
        ),
        (
            "Polytope",
            Node::Array(vec![dict(&[
                ("Vertices", Node::Array(crown)),
                (
                    "MaterialPresets",
                    presets(&["Material_AirWall_ForCamera", "Filter_CameraBody", "Filter_CameraSight"]),
                ),
            ])]),
        ),
    ]);
    let entity = named("StaticBody", dict(&[("ShapeName", s("StaticBody")), ("LayerEntity", s("GroundObject"))]));
    let mut p = physics(Some(vec![entity]), vec![("StaticBody", shape)], vec![]);
    // (a tree's: its actor's controller drives its body, as Obj_Tree_Base's `StaticCutting`)
    if let Node::Dict(d) = &mut p
        && let Some(Node::Dict(set)) = d.get_mut("ControllerSetPath")
    {
        set.insert("ControllerEntityNamePathAry", Node::Array(vec![named("StaticCutting", s("Work/x.gyml"))]));
    }
    let b = shapes::bodies(&p, &config(), &|_| None).unwrap();
    assert_eq!(b.len(), 2, "one body a surface");
    assert!(b.iter().all(|b| b.layer == 2 && b.persistence == 2), "GroundObject, driven");
    let trunk: Vec<_> = b.iter().filter(|b| b.surface.hits_player()).collect();
    assert_eq!(trunk.len(), 1);
    assert!(trunk[0].quads.iter().flatten().all(|p| p[1] <= 8.0 + 1e-6), "Link bumps into the trunk, not the crown");
}

#[test]
fn a_solid_of_other_presets_is_a_body_of_its_own_property_the_ground_s_first() {
    // (a pool of the game's lava beside the ground: the ground's mesh, then the lava's, each its property; one actor,
    //  the map's, one group, the ground's layer)
    let lava = shapes::Surface { material: 9, sub: 0, tags: 0x4, ..shapes::Surface::GROUND };
    let solids = [
        Solid { surface: lava, ..solid([5.0, 99.9, 0.0], [2.0, 0.3, 16.0], 0.0) },
        solid([0.0, 97.5, 0.0], [40.0, 1.0, 40.0], 0.0),
    ];
    let f = static_compound("Mc1_Hollow", 2, &solids, &[], &[]).unwrap();
    let off = |i: usize| u32::from_le_bytes(f[12 + 4 * i..16 + 4 * i].try_into().unwrap()) as usize;
    let u32_at = |at: usize| u32::from_le_bytes(f[at..at + 4].try_into().unwrap());
    let counts: Vec<u32> = (0..8).map(|k| u32_at(off(0) + 49152 + 4 * k)).collect();
    assert_eq!(counts, [2, 0, 1, 0, 1, 2, 2, 2]);
    assert_eq!((u32_at(off(4) + 12), u32_at(off(4) + 20 + 12)), (0, 1), "the ground's mesh first, the lava's second");
    assert_eq!((u32_at(off(5)), u32_at(off(5) + 16)), (7, 9), "the ground's stone, the lava's material");
    let g = static_compound("Mc1_Hollow", 2, &solids[1..], &[], &[]).unwrap();
    let g_off = u32::from_le_bytes(g[12..16].try_into().unwrap()) as usize;
    assert_eq!(u32::from_le_bytes(g[g_off + 49176..g_off + 49180].try_into().unwrap()), 1, "the ground's alone: one");
}

/// HumanBean's reviews of #3893 (8598) and #3939 (8593): an actor's body with a face wider than a mesh spans (128 m)
/// failed the whole compound ("a mesh spans more than 128 m"), and the mod lost all its content. Its faces are now cut
/// into pieces of 50 m at most, like a solid's, each facing as the face did.
#[test]
fn a_placed_actor_s_face_wider_than_a_mesh_spans_is_cut_into_pieces() {
    let wide: shapes::Quad =
        [[-150.0, 100.0, -150.0], [150.0, 100.0, -150.0], [150.0, 100.0, 150.0], [-150.0, 100.0, 150.0]];
    let tri: shapes::Quad = [[-150.0, 90.0, 0.0], [150.0, 90.0, 0.0], [0.0, 90.0, 200.0], [0.0, 90.0, 200.0]];
    let ms = mesh::quad_meshes(&[wide, tri]).unwrap();
    for m in &ms {
        assert!((0..3).all(|k| m.hi[k] - m.lo[k] < 128.0), "{:?} {:?}", m.lo, m.hi);
    }
    // (the pieces together are the faces: their areas, and each piece facing as its face, up)
    let area = |q: &shapes::Quad| {
        let tri = |a: [f64; 3], b: [f64; 3], c: [f64; 3]| {
            let (u, v) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
            [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
        };
        let (n1, n2) = (tri(q[0], q[1], q[2]), tri(q[0], q[2], q[3]));
        [0, 1, 2].map(|k| (n1[k] + n2[k]) / 2.0)
    };
    for q in [wide, tri] {
        let ps = mesh::quad_pieces(&q);
        assert!(ps.len() > 1);
        let whole = area(&q);
        let sum = ps.iter().map(area).fold([0.0; 3], |a, n| [0, 1, 2].map(|k| a[k] + n[k]));
        assert!((0..3).all(|k| (sum[k] - whole[k]).abs() < 1e-6), "{sum:?} {whole:?}");
        let edge = |a: [f64; 3], b: [f64; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt();
        assert!(ps.iter().all(|p| (0..4).all(|c| edge(p[c], p[(c + 1) % 4]) <= 50.0 + 1e-9)), "pieces of 50 m at most");
    }
    let small: shapes::Quad = [[0.0, 0.0, 0.0], [40.0, 0.0, 0.0], [40.0, 0.0, 40.0], [0.0, 0.0, 40.0]];
    assert_eq!(mesh::quad_pieces(&small), [small], "a face within 50 m is itself");
    // (and a compound holds such an actor beside the map's floor)
    let floor = [solid([0.0, 97.5, 0.0], [40.0, 1.0, 40.0], 0.0)];
    let body = shapes::Body { quads: vec![wide], surface: shapes::Surface::GROUND, layer: 2, persistence: 1 };
    static_compound("Mc1_Hollow", 2, &floor, &[Placed { hash: 0x77, bodies: vec![body] }], &[]).unwrap();
}

#[test]
fn a_placed_actor_is_an_actor_of_the_compound_holding_its_bodies() {
    let floor = [solid([0.0, 97.5, 0.0], [40.0, 1.0, 40.0], 0.0)];
    let wood = shapes::Surface { material: 14, sub: 0, tags: 0, layers: 0x39_afff, sublayers: 0x07ff_ffff_eeff_ffff };
    let quads = shapes::placed(&shapes::hull(&cube(0.5)), [3.0, 110.0, 3.0], [0.0; 3], [1.0; 3]);
    let tree =
        Placed { hash: 0x1_0000_0077, bodies: vec![shapes::Body { quads, surface: wood, layer: 2, persistence: 2 }] };
    let f = static_compound("Mc1_Hollow", 2, &floor, &[tree], &[]).unwrap();
    let off = |i: usize| u32::from_le_bytes(f[12 + 4 * i..16 + 4 * i].try_into().unwrap()) as usize;
    let u32_at = |at: usize| u32::from_le_bytes(f[at..at + 4].try_into().unwrap());
    // (counts: two bodies, two groups (the ground's layer 6, the tree's 2), two actors, two properties)
    let counts: Vec<u32> = (0..8).map(|k| u32_at(off(0) + 49152 + 4 * k)).collect();
    assert_eq!(counts, [2, 0, 2, 0, 2, 2, 2, 2]);
    assert_eq!(&f[off(0)..off(0) + 12], &[0, 0, 0, 6, 0, 0, 0, 0, 0, 2, 0, 0]);
    // (the tree's actor: its body 1, its hash, its SRT hash the hash's low word)
    let a = off(1) + 32;
    assert_eq!((u32_at(a), u32_at(a + 4)), (1, 1));
    assert_eq!(&f[a + 8..a + 16], &0x1_0000_0077u64.to_le_bytes());
    assert_eq!(u32_at(a + 16), 0x77);
    assert_eq!(u32_at(off(1) + 16), 0, "the map's own SRT hash 0");
    // (its body: on layer 2, driven, of actor 1, its property the second: wood)
    let b = off(4) + 20;
    assert_eq!(&f[b + 4..b + 10], &[0, 2, 0, 2, 1, 0]);
    assert_eq!(u32_at(b + 12), 1);
    assert_eq!(u32_at(off(5) + 16), 14);
    assert_eq!(u32_at(off(6) + 16), 0x39_afff);
    let twice = Placed { hash: 2, bodies: Vec::new() };
    assert!(static_compound("Mc1_Hollow", 2, &floor, &[twice], &[]).is_err(), "the map's hash twice");
}

#[test]
fn a_compound_has_a_tagfile_a_group_and_its_water_after_them_all() {
    // (the game reads as many tagfiles as the head has groups, entity then sensor, and its water from the section
    //  after them; BigOctoStage: groups 6 and 2, tagfiles 11 and 12, water 13. Its second group's instances are tagged
    //  with their bodies' indices (34..39) while each body's instance is its place in its group's: 0..5)
    let floor = [solid([0.0, 97.5, 0.0], [40.0, 1.0, 40.0], 0.0)];
    let wood = shapes::Surface { material: 14, sub: 0, tags: 0, layers: 0x39_afff, sublayers: 0x07ff_ffff_eeff_ffff };
    let quads = shapes::placed(&shapes::hull(&cube(0.5)), [3.0, 110.0, 3.0], [0.0; 3], [1.0; 3]);
    let tree =
        Placed { hash: 0x1_0000_0077, bodies: vec![shapes::Body { quads, surface: wood, layer: 2, persistence: 2 }] };
    let pool = [Water { at: [2.0, 99.0, -3.0], size: [3.0, 2.0, 4.0], turn: 0.0, actor: 0xabcd }];
    let f = static_compound("Mc1_Hollow", 2, &floor, &[tree], &pool).unwrap();
    let off = |i: usize| u32::from_le_bytes(f[12 + 4 * i..16 + 4 * i].try_into().unwrap()) as usize;
    let size = |i: usize| u32::from_le_bytes(f[12 + 640 + 4 * i..16 + 640 + 4 * i].try_into().unwrap()) as usize;
    let tag0 = |i: usize| size(i) > 8 && &f[off(i) + 4..off(i) + 8] == b"TAG0";
    assert!(tag0(11) && tag0(12), "a tagfile for the ground's group and one for the tree's");
    assert_eq!(size(13), 72 + 8, "the water box after both tagfiles");
    assert_eq!(&f[off(13) + 56..off(13) + 64], &0xabcdu64.to_le_bytes());
    // (the bodies: the floor's instance 0 of group 0, the tree's instance 0 of group 1)
    let inst = |k: usize| u16::from_le_bytes(f[off(4) + 20 * k + 10..off(4) + 20 * k + 12].try_into().unwrap());
    assert_eq!((inst(0), inst(1)), (0, 0));
    // (the tree's tagfile's one instance tagged as body 1: its tag at +44, 0xffff after it)
    let t = &f[off(12)..off(12) + size(12)];
    let tagged = (0..t.len() - 48)
        .step_by(4)
        .any(|p| t[p + 44..p + 48] == [1, 0, 0xff, 0xff] && t[p + 28..p + 32] == 0x162u32.to_le_bytes());
    assert!(tagged, "the tree's instance tagged with its body's index");
}

#[test]
fn a_mesh_shape_s_own_file_is_read_back_as_its_quads_and_properties() {
    // (a floor of 2 m squares over 240 m by 40 m, far from the origin: several sections; a wall of another property)
    let mut quads = Vec::new();
    for i in 0..120 {
        for j in 0..20 {
            let (x, z) = (400.0 + 2.0 * f64::from(i), -300.0 + 2.0 * f64::from(j));
            quads.push((0, [[x, 100.0, z], [x, 100.0, z + 2.0], [x + 2.0, 100.0, z + 2.0], [x + 2.0, 100.0, z]]));
        }
    }
    quads.push((1, [[400.0, 100.0, -300.0], [400.0, 104.0, -300.0], [400.0, 104.0, -296.0], [400.0, 100.0, -296.0]]));
    let surfaces = [
        shapes::Surface { material: 7, sub: 5, tags: 0x200, layers: 0, sublayers: 0 },
        shapes::Surface { material: 7, sub: 0, tags: 0x8000, layers: 0, sublayers: 0 },
    ];
    let file = super::mesh_shape_file(&quads, &surfaces).unwrap();
    assert!(file.starts_with(b"Phive\0\x01\0\xff\xfe\0\x04"));
    let mut back = shapes::mesh_file(&file).unwrap();
    assert!(back.len() == quads.len());
    let key = |q: &(usize, shapes::Quad)| (q.0, q.1.map(|p| p.map(|v| (v * 512.0).round() as i64)));
    let mut want: Vec<_> = quads.iter().map(key).collect();
    let mut got: Vec<_> = back.iter_mut().map(|q| key(q)).collect();
    want.sort();
    got.sort();
    assert_eq!(got, want, "every quad where it was, with its property");
    let read = shapes::mesh_surfaces(&file).unwrap();
    assert_eq!(read, surfaces.to_vec(), "its properties, hitting nothing");
    assert!(super::mesh_shape_file(&[], &surfaces).is_err());
    assert!(super::mesh_shape_file(&quads, &surfaces[..1]).is_err(), "a quad of a property it has not");
}

/// BeanBot's review 9119 (#4531): the writer makes no mesh shape the reader refuses. Each quad here has another property
/// than the one before it, so the tag table has an entry a quad and the last: as many as the reader takes, then one more.
#[test]
fn a_mesh_shape_of_more_property_changes_than_are_read_back_is_not_written() {
    let surfaces = vec![shapes::Surface { material: 7, sub: 0, tags: 0, layers: 0, sublayers: 0 }; 4096];
    let quads: Vec<(usize, shapes::Quad)> = (0..shapes::MOST_TAGS)
        .map(|i| {
            let (x, z) = ((i % 256) as f64 / 2.0, (i / 256) as f64 / 2.0);
            (i % 4096, [[x, 0.0, z], [x, 0.0, z + 0.5], [x + 0.5, 0.0, z + 0.5], [x + 0.5, 0.0, z]])
        })
        .collect();
    let file = super::mesh_shape_file(&quads[1..], &surfaces).unwrap();
    let back = shapes::mesh_file(&file).unwrap();
    assert_eq!(back.len(), quads.len() - 1, "the most it holds is read back");
    let why = super::mesh_shape_file(&quads, &surfaces).unwrap_err();
    assert!(why.contains("65537 changes of property"), "{why}");
}

/// A mesh file whose sections all name the same bytes is refused, never read as many times as it has sections.
#[test]
fn sections_that_name_the_same_bytes_are_refused() {
    let quads: Vec<(usize, shapes::Quad)> = (0..4000)
        .map(|i| {
            let (x, z) = (f64::from(i % 80) * 2.0, f64::from(i / 80) * 2.0);
            (0, [[x, 0.0, z], [x, 0.0, z + 2.0], [x + 2.0, 0.0, z + 2.0], [x + 2.0, 0.0, z]])
        })
        .collect();
    let surface = [shapes::Surface { material: 7, sub: 0, tags: 0, layers: 0, sublayers: 0 }];
    let mut file = super::mesh_shape_file(&quads, &surface).unwrap();
    let data = file.windows(4).position(|w| w == b"DATA").unwrap() + 4;
    let i32_at = |f: &[u8], at: usize| i32::from_le_bytes(f[at..at + 4].try_into().unwrap());
    let sections = (data as i32 + 136 + i32_at(&file, data + 136)) as usize;
    let count = i32_at(&file, data + 140) as usize;
    assert!(count > 4 && shapes::mesh_file(&file).is_ok());
    // (every section's vertices: the whole of the first ones' to the file's end)
    let verts = sections as i32 + 16 + i32_at(&file, sections + 16);
    for s in 0..count {
        let field = sections + 64 * s + 16;
        file[field..field + 4].copy_from_slice(&(verts - field as i32).to_le_bytes());
        let size = file.len() as i32 - verts;
        file[field + 4..field + 8].copy_from_slice(&size.to_le_bytes());
    }
    assert_eq!(shapes::mesh_file(&file).unwrap_err(), "sections over each other");
}

#[test]
fn a_bodys_box_is_its_smallest_about_the_up_axis() {
    let b = Solid::ground([10.0, 101.0, -4.0], [6.0, 2.0, 1.0], 30f64.to_radians());
    let p = super::mesh::corners(b.centre, b.size, b.turn);
    let quads: Vec<super::shapes::Quad> = super::mesh::FACES.iter().map(|f| f.map(|i| p[i as usize])).collect();
    let got = super::body_box(&quads);
    assert!((got.turn - b.turn).abs() < 1e-9, "{got:?}");
    for k in 0..3 {
        assert!((got.size[k] - b.size[k]).abs() < 1e-6, "{got:?}");
        assert!((got.centre[k] - b.centre[k]).abs() < 1e-6, "{got:?}");
    }
}

#[test]
fn a_navmesh_source_is_each_solids_faces_each_bump_bodys_box_and_the_areas() {
    let floor = (Solid::ground([0.0, 99.5, 0.0], [10.0, 1.0, 10.0], 0.0), true);
    let counter = (Solid::ground([2.0, 100.5, 0.0], [1.0, 1.0, 3.0], 0.0), false);
    let mut bump = shapes::Surface::GROUND;
    bump.layers |= 1 << 3;
    let mut through = shapes::Surface::GROUND;
    through.layers &= !(1 << 3);
    let body = |surface| shapes::Body { quads: shapes::hull(&cube(0.5)), surface, layer: 2, persistence: 1 };
    let placed = [Placed { hash: 7, bodies: vec![body(bump), body(through)] }];
    let area = [[0.0, 100.0, 0.0], [1.0, 100.0, 0.0], [0.0, 100.0, 1.0]];
    let src = super::navmesh_source(&[floor, counter], &placed, &[area]);
    assert_eq!(src.len(), 6 + 6 + 6 + 1, "two solids' faces, the bumped body's box, the area");
    assert!(src[..6].iter().all(|q| q.0 == super::NAV_WALK), "the walked solid");
    assert!(src[6..12].iter().all(|q| q.0 == super::NAV_OUT), "the solid left out");
    assert!(src[12..].iter().all(|q| q.0 == super::NAV_WALK), "the body's box and the area");
    assert_eq!(src[18].1, [area[0], area[1], area[2], area[2]], "a triangle as a quad of its last corner twice");
}

#[test]
fn a_navmesh_carrier_stands_under_the_middle_of_its_quads_on_whole_metres_and_holds_them_in_its_space() {
    let q = |y: f64| [[-3.2, y, 4.0], [5.1, y, 4.0], [5.1, y, 9.6], [-3.2, y, 9.6]];
    let quads = [(0, q(100.25)), (1, q(102.0))];
    let (at, moved) = super::navmesh_carried(&quads, 20.0);
    assert_eq!(at, [1.0, 80.0, 7.0]);
    assert_eq!(moved.len(), 2);
    assert_eq!(moved[1].0, 1);
    for (m, o) in moved.iter().zip(&quads) {
        for (p, w) in m.1.iter().zip(&o.1) {
            assert!((0..3).all(|k| (p[k] + at[k] - w[k]).abs() < 1e-12), "{m:?}");
        }
    }
}
