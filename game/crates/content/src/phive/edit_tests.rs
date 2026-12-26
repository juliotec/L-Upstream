//! A compound written by [`super::super::static_compound`], edited, and read back: the moved actor's bodies where its
//! new placement puts them and its tree holding them there, the removed one's gone from its place, nothing else
//! changed.

use super::super::{Placed, Solid, shapes, static_compound};
use super::{AWAY, Change, Compound, Edit, Srt, Xf, edit};

const TORCH: u64 = 0x39456d57b9e75cc7;

fn cube(h: f64, at: [f64; 3]) -> Vec<shapes::Quad> {
    let c: Vec<[f64; 3]> = (0..8).map(|i| [0, 1, 2].map(|k| at[k] + if i >> k & 1 == 1 { h } else { -h })).collect();
    shapes::hull(&c)
}

fn wood() -> shapes::Surface {
    shapes::Surface { material: 14, sub: 0, tags: 0, layers: 0x39_afff, sublayers: 0x07ff_ffff_eeff_ffff }
}

/// The torch's bodies in its own space: its post and its bowl (each `(quads, centred)`).
fn torch_parts(centred: bool) -> Vec<Vec<shapes::Quad>> {
    if centred { vec![cube(0.4, [0.0; 3])] } else { vec![cube(0.2, [0.0, 0.6, 0.0]), cube(0.45, [0.0, 1.4, 0.1])] }
}

/// A village: a floor, nine crates (a tree of more than one node) and the torch where `srt` puts it, all on layer 2.
fn village(srt: Srt, centred: bool) -> Vec<u8> {
    let floor = [Solid::ground([0.0, 97.5, 0.0], [60.0, 1.0, 60.0], 0.0)];
    let mut placed: Vec<Placed> = (0u32..9)
        .map(|k: u32| {
            let at = [-20.0 + 5.0 * f64::from(k), 98.5, if k.is_multiple_of(2) { 12.0 } else { -12.0 }];
            let body = shapes::Body { quads: cube(0.5, at), surface: wood(), layer: 2, persistence: 1 };
            Placed { hash: 0x100 + u64::from(k), bodies: vec![body] }
        })
        .collect();
    let bodies = torch_parts(centred)
        .into_iter()
        .map(|q| shapes::Body {
            quads: shapes::placed(&q, srt.at, srt.rotate, srt.scale),
            surface: wood(),
            layer: 2,
            persistence: 1,
        })
        .collect();
    placed.push(Placed { hash: TORCH, bodies });
    static_compound("Mc1_Village", 2, &floor, &placed, &[]).unwrap()
}

const A: Srt = Srt { at: [3.0, 98.0, 3.0], rotate: [0.0, 0.4, 0.0], scale: [1.0; 3] };
const B: Srt = Srt { at: [-12.0, 99.0, 8.0], rotate: [0.1, 1.3, -0.05], scale: [1.0; 3] };

fn near(a: [f64; 3], b: [f64; 3], eps: f64) -> bool {
    (0..3).all(|k| (a[k] - b[k]).abs() < eps)
}

/// Each of the torch's bodies: its points at `from` taken through its old instance and its new one land where `to`
/// puts them; its new box is held by every box of its tree above it.
fn follows(before: &[u8], after: &[u8], from: Srt, to: Srt, centred: bool) {
    let (c0, c1) = (Compound::read(before).unwrap(), Compound::read(after).unwrap());
    let at = c1.instances_of(after, TORCH).unwrap();
    assert_eq!(at, c0.instances_of(before, TORCH).unwrap(), "the same instances");
    assert_eq!(at.len(), torch_parts(centred).len(), "an instance a body");
    for ((g, k), part) in at.into_iter().zip(torch_parts(centred)) {
        let (old, new) = (Xf::of(&c0.instance(before, g, k).unwrap()), Xf::of(&c1.instance(after, g, k).unwrap()));
        let was = shapes::placed(&part, from.at, from.rotate, from.scale);
        let now = shapes::placed(&part, to.at, to.rotate, to.scale);
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for (q0, q1) in was.iter().zip(&now) {
            for (p0, p1) in q0.iter().zip(q1) {
                let p = new.put(old.back(*p0));
                assert!(near(p, *p1, 1e-3), "a point of body {k}: {p:?}, not {p1:?}");
                for a in 0..3 {
                    lo[a] = lo[a].min(p1[a] as f32);
                    hi[a] = hi[a].max(p1[a] as f32);
                }
            }
        }
        let mine = super::Aabb { lo, hi };
        let path = c1.path_boxes(after, g, k).unwrap();
        assert!(path.len() >= 3, "a leaf, an inner node and the compound's box: {}", path.len());
        for bx in path {
            assert!(bx.holds(&mine, 1e-3), "{bx:?} does not hold body {k} at its new place {mine:?}");
        }
    }
}

#[test]
fn a_moved_actor_s_bodies_follow_its_placement_and_its_tree_holds_them_there() {
    let f = village(A, false);
    let e = edit(&f, &[Edit { hash: TORCH, change: Change::Move { from: A, to: B } }]).unwrap().unwrap();
    assert_eq!(e.file.len(), f.len(), "the file keeps its size");
    assert_eq!((e.actors.as_slice(), e.instances), (&[TORCH][..], 2));
    follows(&f, &e.file, A, B, false);
    // (each crate's instance as it was)
    let (c0, c1) = (Compound::read(&f).unwrap(), Compound::read(&e.file).unwrap());
    for h in 0x100..0x109 {
        for (g, k) in c0.instances_of(&f, h).unwrap() {
            assert_eq!(c0.instance(&f, g, k).unwrap(), c1.instance(&e.file, g, k).unwrap(), "crate {h:#x}");
        }
    }
    // (its flags: a rotation now, a translation still, no scale)
    let (g, k) = c1.instances_of(&e.file, TORCH).unwrap()[0];
    assert_eq!(c1.instance(&e.file, g, k).unwrap().flags & 0xe, 0x6);
    // (moved back, where it was)
    let back = edit(&e.file, &[Edit { hash: TORCH, change: Change::Move { from: B, to: A } }]).unwrap().unwrap();
    follows(&f, &back.file, A, A, false);
}

#[test]
fn a_removed_actor_s_bodies_go_away_below_and_nothing_else_changes() {
    let f = village(A, false);
    let e = edit(&f, &[Edit { hash: TORCH, change: Change::Remove }]).unwrap().unwrap();
    let (c0, c1) = (Compound::read(&f).unwrap(), Compound::read(&e.file).unwrap());
    let at = c0.instances_of(&f, TORCH).unwrap();
    let mut changed: Vec<usize> = (0..f.len()).filter(|&i| f[i] != e.file[i]).collect();
    for &(g, k) in &at {
        let (i0, i1) = (c0.instance(&f, g, k).unwrap(), c1.instance(&e.file, g, k).unwrap());
        assert!((f64::from(i0.translation[1]) - AWAY - f64::from(i1.translation[1])).abs() < 0.01);
        assert_eq!(
            (i0.rotation, i0.scale, i0.translation[0], i0.translation[2]),
            (i1.rotation, i1.scale, i1.translation[0], i1.translation[2])
        );
        // (only its translation's y: 4 bytes of its instance)
        let y = c0.groups[g].insts + 64 * k + 20;
        changed.retain(|i| !(y..y + 4).contains(i));
    }
    assert!(changed.is_empty(), "bytes changed besides the instances' height: {changed:?}");
}

#[test]
fn an_actor_the_compound_does_not_hold_leaves_it_alone() {
    let f = village(A, false);
    assert!(edit(&f, &[Edit { hash: 0xdead, change: Change::Remove }]).unwrap().is_none());
    assert!(edit(&f, &[]).unwrap().is_none());
    assert!(edit(b"Phive", &[]).is_err(), "a file too short");
    assert!(edit(&f[..20_000], &[]).is_err(), "a file cut short");
}

#[test]
fn a_scale_follows_a_body_laid_as_its_placement_and_is_left_alone_on_another() {
    let big = Srt { at: [-12.0, 99.0, 8.0], rotate: [0.0, 0.7, 0.0], scale: [2.0, 1.0, 0.5] };
    // (the writer lays each body at its mesh's centre, unturned: the post and bowl off the placement's origin. Its
    //  bodies cannot follow a scale: the torch stays as it was and is named, and a crate removed in the same file
    //  still goes: HumanBean's review of #3893, one such body cost the whole tile its edits)
    let f = village(A, false);
    let crate_ = 0x100;
    let e = edit(
        &f,
        &[
            Edit { hash: TORCH, change: Change::Move { from: A, to: big } },
            Edit { hash: crate_, change: Change::Remove },
        ],
    )
    .unwrap()
    .unwrap();
    assert_eq!(e.actors, [crate_], "the crate follows");
    assert_eq!(e.left.len(), 1, "{:?}", e.left);
    assert!(e.left[0].0 == TORCH && e.left[0].1.contains("scale"), "{:?}", e.left);
    let (c0, c1) = (Compound::read(&f).unwrap(), Compound::read(&e.file).unwrap());
    for (g, k) in c0.instances_of(&f, TORCH).unwrap() {
        assert_eq!(
            c0.instance(&f, g, k).unwrap(),
            c1.instance(&e.file, g, k).unwrap(),
            "the torch's bodies where they were"
        );
    }
    let (g, k) = c1.instances_of(&e.file, crate_).unwrap()[0];
    let before = c0.instance(&f, g, k).unwrap();
    let after = c1.instance(&e.file, g, k).unwrap();
    assert!(
        (f64::from(before.translation[1]) - f64::from(after.translation[1]) - AWAY).abs() < 1.0,
        "the crate gone: {before:?} {after:?}"
    );
    // (the torch's move alone: nothing follows, the file as it was, and the torch said)
    let e = edit(&f, &[Edit { hash: TORCH, change: Change::Move { from: A, to: big } }]).unwrap().unwrap();
    assert!(e.actors.is_empty() && e.instances == 0 && e.file == f && e.left.len() == 1, "{:?}", e.left);
    // (a body centred on its placement, unturned, is laid as the game lays its: at the placement, as it)
    let from = Srt { rotate: [0.0; 3], ..A };
    let f = village(from, true);
    let e = edit(&f, &[Edit { hash: TORCH, change: Change::Move { from, to: big } }]).unwrap().unwrap();
    follows(&f, &e.file, from, big, true);
    let c = Compound::read(&e.file).unwrap();
    let (g, k) = c.instances_of(&e.file, TORCH).unwrap()[0];
    assert_eq!(c.instance(&e.file, g, k).unwrap().flags & 0xe, 0xe, "a translation, a rotation and a scale");
}

/// A tree whose parents loop (a node its own parent, a lane of it holding itself: a mod's compound may say so) is
/// left where it is by the edit, and refused by the walk up a body's boxes, not followed forever.
#[test]
fn a_tree_whose_parents_loop_is_refused() {
    let mut f = village(A, false);
    let c = Compound::read(&f).unwrap();
    let (g, k) = c.instances_of(&f, TORCH).unwrap()[0];
    let (leaf, _, _) = c.leaf_box(&f, g, k).unwrap().expect("its leaf");
    let nodes = c.groups[g].nodes;
    let parent = super::u32_at(&f, nodes + 128 * leaf + 120).unwrap() as usize;
    assert!(parent != 0, "a tree of more than one node");
    let at = nodes + 128 * parent;
    let held = (0..4).find(|&l| super::u32_at(&f, at + 96 + 4 * l).unwrap() as usize == leaf).expect("its lane");
    let other = (held + 1) % 4;
    let me = u32::try_from(parent).unwrap().to_le_bytes();
    f[at + 120..at + 124].copy_from_slice(&me);
    f[at + 96 + 4 * other..at + 100 + 4 * other].copy_from_slice(&me);
    let e = edit(&f, &[Edit { hash: TORCH, change: Change::Move { from: A, to: B } }]).unwrap().unwrap();
    assert!(e.actors.is_empty() && e.file == f, "nothing of it written");
    assert!(e.left[0].1.contains("loops"), "{:?}", e.left);
    let c = Compound::read(&f).unwrap();
    assert!(c.path_boxes(&f, g, k).unwrap_err().contains("loops"));
}

/// A tree that names a parent it has not (a mod's compound may say so) is no root's: taken for one, the boxes above
/// the body would not hold it at its new place, and nothing would say so.
#[test]
fn a_parent_outside_the_tree_is_refused() {
    let mut f = village(A, false);
    let c = Compound::read(&f).unwrap();
    let (g, k) = c.instances_of(&f, TORCH).unwrap()[0];
    let (leaf, _, _) = c.leaf_box(&f, g, k).unwrap().expect("its leaf");
    let at = c.groups[g].nodes + 128 * leaf + 120;
    f[at..at + 4].copy_from_slice(&9999u32.to_le_bytes());
    let e = edit(&f, &[Edit { hash: TORCH, change: Change::Move { from: A, to: B } }]).unwrap().unwrap();
    assert!(e.actors.is_empty() && e.file == f, "nothing of it written");
    assert!(e.left[0].1.contains("names a node it has not (9999 of "), "{:?}", e.left);
}

/// BeanBot's review 9119 (#4531): a node cut off from its tree (its parent 0, though it is not the root) is not taken
/// for the root: the boxes of the lanes above it would not hold the body at its new place, and Link would go through it.
/// Nor is a leaf taken for a node's parent: its lanes hold instances, whatever their numbers.
#[test]
fn a_node_cut_off_from_its_root_is_refused() {
    let f = village(A, false);
    let c = Compound::read(&f).unwrap();
    let (g, k) = c.instances_of(&f, TORCH).unwrap()[0];
    let (leaf, _, _) = c.leaf_box(&f, g, k).unwrap().expect("its leaf");
    let nodes = c.groups[g].nodes;
    let above = super::u32_at(&f, nodes + 128 * leaf + 120).unwrap() as usize;
    assert!(leaf != super::ROOT && above != 0, "a leaf below the root");
    // (no node above has the number of the torch's instance: with that node taken for a leaf, its lane is not the torch's)
    let mut lanes = (0..4).map(|l| super::u32_at(&f, nodes + 128 * above + 96 + 4 * l).unwrap() as usize);
    assert!(lanes.all(|n| n != k), "instance {k} is no node's number");
    let refused = |bad: &[u8], why: &str| {
        let e = edit(bad, &[Edit { hash: TORCH, change: Change::Move { from: A, to: B } }]).unwrap().unwrap();
        assert!(e.actors.is_empty() && e.file == bad, "{why}: nothing of it written");
        assert!(e.left[0].1.contains(why), "{:?}", e.left);
    };
    let mut cut = f.clone();
    cut[nodes + 128 * leaf + 120..nodes + 128 * leaf + 124].fill(0);
    refused(&cut, "none above it that is not its root");
    let mut under_a_leaf = f.clone();
    under_a_leaf[nodes + 128 * above + 116] = 1;
    refused(&under_a_leaf, "its parent does not hold");
}

/// BeanBot's review 9119 (#4531): a file says how many groups, actors and bodies it has. More than its own sections hold
/// is refused before anything is made for them: four billion groups would each have taken memory.
#[test]
fn counts_past_what_the_file_holds_are_refused() {
    let f = village(A, false);
    let slots = u32::from(f[11]);
    let head = super::u32_at(&f, 12).unwrap() as usize;
    let gone = [Edit { hash: TORCH, change: Change::Remove }];
    let with = |k: usize, n: u32| {
        let mut bad = f.clone();
        bad[head + 49152 + 4 * k..head + 49156 + 4 * k].copy_from_slice(&n.to_le_bytes());
        edit(&bad, &gone)
    };
    // (each count with the least that is too many: a section a group, from the eleventh on, the two groups it has among
    //  them; then of actors and of bodies, more than their sections' bytes)
    let too_many = [
        (2, slots - 10, "groups in a file of"),
        (3, slots - 12, "groups in a file of"),
        (4, 1 << 24, "its actors past"),
        (5, 1 << 24, "its bodies past"),
    ];
    for (k, least, what) in too_many {
        for n in [least, u32::MAX] {
            let why = with(k, n).expect_err("refused");
            assert!(why.contains(what), "{n}: {why}");
        }
    }
    // (more bodies than an instance's 16 bits can name, the section as long as it says: the bodies at the file's end)
    let mut many = f.clone();
    let bodies = u32::try_from(f.len()).unwrap();
    many.resize(f.len() + 20 * 65_537, 0);
    many[12 + 4 * 4..16 + 4 * 4].copy_from_slice(&bodies.to_le_bytes());
    let size = 12 + 4 * slots as usize + 4 * 4;
    many[size..size + 4].copy_from_slice(&(20 * 65_537u32).to_le_bytes());
    many[head + 49152 + 20..head + 49176].copy_from_slice(&65_537u32.to_le_bytes());
    assert!(edit(&many, &gone).unwrap_err().contains("65537 bodies: an instance can name 65536"));
    // (as many groups as it has sections for are looked at, those that are none broken)
    assert_eq!(with(2, slots - 11).unwrap().unwrap().actors, [TORCH], "the torch's group is read all the same");
    // (fewer sections than its groups need: none is looked for past the table)
    let mut few = f.clone();
    few[11] = 12;
    assert!(edit(&few, &gone).is_err());
    few[11] = 0;
    assert_eq!(edit(&few, &gone).unwrap_err(), "section 0 of a file of 0");
}

/// A place that is no number (in the file, or so far that the file cannot say it) moves nothing.
#[test]
fn a_place_that_is_no_number_is_refused() {
    let f = village(A, false);
    let refused = |bad: &[u8], to: Srt, why: &str| {
        let e = edit(bad, &[Edit { hash: TORCH, change: Change::Move { from: A, to } }]).unwrap().unwrap();
        assert!(e.actors.is_empty() && e.file == bad, "{why}: nothing of it written");
        assert!(e.left[0].1.contains(why), "{:?}", e.left);
    };
    refused(&f, Srt { at: [f64::MAX, 0.0, 0.0], ..A }, "is no number");
    let c = Compound::read(&f).unwrap();
    let (g, k) = c.instances_of(&f, TORCH).unwrap()[0];
    let (leaf, lane, _) = c.leaf_box(&f, g, k).unwrap().expect("its leaf");
    let mut bad = f.clone();
    super::put_f32(&mut bad, c.groups[g].insts + 64 * k + 16, f32::NAN);
    refused(&bad, B, "is no number");
    let mut bad = f.clone();
    super::put_f32(&mut bad, c.groups[g].nodes + 128 * leaf + 4 * lane, f32::NAN);
    refused(&bad, B, "in no leaf");
}

/// A group that cannot be read costs its own bodies, never those of the tile's other groups.
#[test]
fn a_group_that_cannot_be_read_leaves_the_others_bodies_following() {
    let f = village(A, false);
    let c = Compound::read(&f).unwrap();
    assert_eq!(c.groups.len(), 2, "the floor's, then the crates' and the torch's");
    // (the floor's INDX chunk by another name)
    let at = f[..c.groups[1].comp].windows(4).position(|w| w == b"INDX").expect("the first group's");
    let mut bad = f.clone();
    bad[at..at + 4].copy_from_slice(b"XXXX");
    let gone = |hash: u64| Edit { hash, change: Change::Remove };
    let e = edit(&bad, &[gone(2), gone(0x100)]).unwrap().unwrap();
    assert_eq!(e.actors, [0x100], "the crate's body goes with it");
    assert!(e.left[0].0 == 2 && e.left[0].1.contains("without its INDX"), "{:?}", e.left);
}

/// Review 8873 (#4531): an actor whose second body the file does not hold as it should (its instance in no group, or in
/// no leaf) stays whole where it was, and the tile's other edits are made all the same.
#[test]
fn one_actor_that_cannot_follow_never_costs_the_tile_its_other_edits() {
    let f = village(A, false);
    let c = Compound::read(&f).unwrap();
    let &(g, k) = c.instances_of(&f, TORCH).unwrap().last().unwrap();
    let gr = &c.groups[g];
    let (leaf, lane, _) = c.leaf_box(&f, g, k).unwrap().expect("its leaf");
    // (its shape tag, by which its group is found; its lane in its leaf)
    let broken =
        [(gr.insts + 64 * k + 44, 2, "no group holds"), (gr.nodes + 128 * leaf + 96 + 4 * lane, 4, "in no leaf")];
    for (at, bytes, why) in broken {
        let mut bad = f.clone();
        bad[at..at + bytes].fill(0xfe);
        let edits = [
            Edit { hash: TORCH, change: Change::Move { from: A, to: B } },
            Edit { hash: 0x100, change: Change::Remove },
        ];
        let e = edit(&bad, &edits).unwrap().unwrap();
        assert_eq!(e.actors, [0x100], "{why}: the crate's edit is made");
        assert_eq!(e.left.len(), 1);
        assert!(e.left[0].0 == TORCH && e.left[0].1.contains(why), "{:?}", e.left);
        let alone = edit(&bad, &edits[1..]).unwrap().unwrap();
        assert!(alone.file == e.file, "{why}: no body of the torch moved, not its first either");
    }
}

/// Review 8594 (#3945): a compound whose arrays lie outside their group's data (before it, past it, so far that the
/// sum wraps) is refused as it is read, never followed: nothing of that group's is written.
#[test]
fn an_array_outside_its_groups_data_is_refused() {
    let f = village(A, false);
    let c = Compound::read(&f).unwrap();
    // (the first group's actor, the floor: why it does not follow)
    let refused = |bad: &[u8]| {
        let e = edit(bad, &[Edit { hash: 2, change: Change::Remove }]).unwrap().unwrap();
        assert!(e.actors.is_empty() && e.file == bad, "nothing of it written");
        e.left[0].1.clone()
    };
    // (each array's distance from its field in the compound, its count 8 after)
    for (field, at) in [(56, c.groups[0].insts), (80, c.groups[0].nodes)] {
        let field = c.groups[0].comp + field;
        let (from, here) = (i64::try_from(field).unwrap(), i64::try_from(at - field).unwrap());
        assert_eq!(super::i64_at(&f, field).unwrap(), here, "the field this test breaks");
        for off in [i64::MIN, i64::MAX, -from - 64, -from, here + (1 << 40)] {
            let mut bad = f.clone();
            bad[field..field + 8].copy_from_slice(&off.to_le_bytes());
            assert!(refused(&bad).contains("past its data"), "{off}: {}", refused(&bad));
        }
        let mut many = f.clone();
        many[field + 8..field + 12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(refused(&many).contains("past its data"));
    }
}

/// A placement file's root of `actors`: each its hash and its translate, rotate and scale.
fn placements(actors: &[(u64, Srt)]) -> crate::byml::Node {
    use crate::byml::{Dict, Node};
    let v = |x: [f64; 3]| Node::Array(x.iter().map(|&f| Node::Float(f as f32)).collect());
    let list = actors
        .iter()
        .map(|(h, s)| {
            let mut d = Dict::new();
            d.insert("Hash", Node::UInt64(*h));
            d.insert("Translate", v(s.at));
            d.insert("Rotate", v(s.rotate));
            d.insert("Scale", v(s.scale));
            Node::Dict(d)
        })
        .collect();
    let mut root = Dict::new();
    root.insert("Actors", Node::Array(list));
    Node::Dict(root)
}

#[test]
fn a_maps_placements_changes_are_its_edits_a_removed_one_a_moved_one_and_never_an_added_one() {
    let still = Srt { at: [1.0, 2.0, 3.0], rotate: [0.0; 3], scale: [1.0; 3] };
    let base = placements(&[(0x10, still), (0x11, A), (0x12, still)]);
    let made = placements(&[(0x10, still), (0x11, B), (0x13, A)]);
    let edits = super::placements_changed(&base, &made);
    assert_eq!(edits.len(), 2, "{edits:?}");
    assert_eq!(edits[0].hash, 0x11);
    let Change::Move { from, to } = edits[0].change else { panic!("{edits:?}") };
    assert!(near(from.at, A.at, 1e-5) && near(to.at, B.at, 1e-5) && near(to.rotate, B.rotate, 1e-6), "{edits:?}");
    assert_eq!(edits[1], Edit { hash: 0x12, change: Change::Remove });
    assert!(super::placements_changed(&base, &base).is_empty(), "nothing changed: no edit");
}

/// A hash two placements of a file have (a mod's file, a copy that kept it): no edit while both are where they were,
/// whatever else changed; once one moved or went, the bodies stay and it is said, for whose they are is not known.
#[test]
fn a_hash_two_placements_have_moves_no_body_of_a_placement_that_stayed() {
    let near_by = Srt { at: [9.0, 98.0, 3.0], ..A };
    let base = placements(&[(TORCH, A), (TORCH, near_by), (0x100, A)]);
    let changed = |made: &[(u64, Srt)]| super::placements_changed(&base, &placements(made));
    let only_the_crate = changed(&[(TORCH, A), (TORCH, near_by), (0x100, B)]);
    assert_eq!(only_the_crate.iter().map(|e| e.hash).collect::<Vec<_>>(), [0x100], "{only_the_crate:?}");
    let f = village(A, false);
    for mut made in [vec![(TORCH, near_by)], vec![(TORCH, B), (TORCH, near_by)], vec![]] {
        made.push((0x100, A));
        let edits = changed(&made);
        assert_eq!(edits, [Edit { hash: TORCH, change: Change::Unclear }], "{made:?}");
        let e = edit(&f, &edits).unwrap().unwrap();
        assert!(e.actors.is_empty() && e.file == f && e.left[0].1.contains("several placements"), "{:?}", e.left);
    }
    // (one placement, and a mod's copy of it added before it in the list: it stayed)
    let one = placements(&[(TORCH, A)]);
    assert!(super::placements_changed(&one, &placements(&[(TORCH, near_by), (TORCH, A)])).is_empty());
}
