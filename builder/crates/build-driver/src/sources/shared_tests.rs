//! What a pack takes from its program: written, read back, and refused with another program or a damaged one.

use super::*;
use crate::scratch;
use std::path::Path;

/// `n` bytes that no other `seed`'s hold.
fn noise(seed: u32, n: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9) | 1;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x as u8
    };
    (0..n).map(|_| next()).collect()
}

/// A program (the smallest ELF whose image is all of it) that holds each of `parts`, `gap` bytes before each.
fn program(gap: usize, parts: &[&[u8]]) -> Vec<u8> {
    let mut f = vec![0u8; 120];
    for p in parts {
        f.extend(noise(99, gap));
        f.extend(*p);
    }
    let len = f.len() as u64;
    f[..6].copy_from_slice(b"\x7fELF\x02\x01");
    f[0x20..0x28].copy_from_slice(&64u64.to_le_bytes());
    f[0x36..0x38].copy_from_slice(&56u16.to_le_bytes());
    f[0x38..0x3A].copy_from_slice(&1u16.to_le_bytes());
    f[96..104].copy_from_slice(&len.to_le_bytes());
    f
}

const RUNTIME: &str = "prebuilt_runtime/linux-x64/longshot-game";

struct Case {
    model: Vec<u8>,
    font: Vec<u8>,
    runtime: Vec<u8>,
    tree: Vec<Entry>,
}

fn case() -> Case {
    let (model, font) = (noise(1, LEAST), noise(2, LEAST + 7));
    // (the font twice, the second ending the file; a model cut short is no block)
    let runtime = [&noise(3, 500)[..], &model, &font, b"between", &model[..LEAST - 1], &font].concat();
    let e = |path: &str, mode, b: &[u8]| Entry { path: path.into(), mode, body: Body::Bytes(b.to_vec()) };
    let tree = vec![
        e("VERSION", 0, b"nightly-9\n"),
        e("big-top-level", 0, &font),
        e("game/mods/a/small.glb", 0, &model[..LEAST - 1]),
        e("game/mods/a/tree.glb", 0, &model),
        e("games/racer/mods/b/textures/pine.png", 0, &model),
        e("host/other.bin", 0, &noise(4, LEAST)),
        e(RUNTIME, 1, &runtime),
        e("third_party/font/font.ttf", 0, &font),
    ];
    Case { model, font, runtime, tree }
}

fn zstd(_: &str, raw: &[u8]) -> std::result::Result<Vec<u8>, String> {
    Ok(ruzstd::encoding::compress_to_vec(raw, ruzstd::encoding::CompressionLevel::Fastest))
}

fn packed(d: &Path, tree: &[Entry], program: Option<&[u8]>) -> (Vec<u8>, super::super::Written) {
    let out = d.join("sources.pack");
    let p = super::super::Packing { zstd: &zstd, settings: Some("s".into()), reuse: &[], jobs: 2, program };
    let w = super::super::write_with(&out, tree, &[], &p).unwrap();
    (std::fs::read(&out).unwrap(), w)
}

#[test]
fn the_files_a_program_holds_are_taken_from_it_and_read_back_whole() {
    let d = scratch("shared");
    let c = case();
    let program = program(50, &[&c.model, &c.font]);
    let (plain, w) = packed(&d, &c.tree, None);
    assert_eq!(w.shared, (0, 0));
    let (pack, w) = packed(&d, &c.tree, Some(&program));
    assert_eq!(w.shared, (2, (c.model.len() + c.font.len()) as u64));
    // (the model is in two members, a mod of every game's and a game's own, and is named in both)
    // (what is left of them: the top-level font, the cut models; the runtime's second font is
    // no loss to the plain pack either, whose zstd names the first)
    assert!(pack.len() + 3 * c.model.len() + 2 * c.font.len() < plain.len() + 2000, "{} {}", pack.len(), plain.len());

    let file = super::super::attach(&program, &pack).unwrap();
    let carried = super::super::verify(&file).unwrap();
    assert_eq!(super::super::carried_release(carried).unwrap().0, "nightly-9");
    let into = d.join("into");
    assert_eq!(super::super::unpack_into(carried, &file, &into).unwrap(), c.tree.len() as u64);
    for e in &c.tree {
        assert!(std::fs::read(into.join(&e.path)).unwrap() == *e.body.read().unwrap(), "{}", e.path);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &str| std::fs::metadata(into.join(p)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(RUNTIME), 0o755);
        for model in ["game/mods/a/tree.glb", "games/racer/mods/b/textures/pine.png"] {
            assert_eq!(mode(model) & 0o100, 0, "the modes too: {model}");
        }
    }
    // (the check of an unpacked tree reads the same records, the table no file of the tree)
    assert_eq!(super::super::damaged(carried, &into).unwrap(), []);
    std::fs::write(into.join(RUNTIME), &c.runtime[1..]).unwrap();
    assert_eq!(super::super::damaged(carried, &into).unwrap().len(), 1);
    let one = d.join("one");
    assert_eq!(super::super::unpack_member(carried, &file, "tree/prebuilt_runtime", &one).unwrap(), 1);
    assert!(std::fs::read(one.join(RUNTIME)).unwrap() == c.runtime);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_program_whose_bytes_moved_changes_the_table_alone() {
    let d = scratch("shared-moved");
    let c = case();
    let members = |gap| {
        let pack = packed(&d, &c.tree, Some(&program(gap, &[&c.model, &c.font]))).0;
        super::super::reusable(&pack).unwrap()
    };
    let (a, b) = (members(50), members(70));
    let changed: Vec<&str> = a.iter().zip(&b).filter(|(x, y)| x != y).map(|(x, _)| x.0.as_str()).collect();
    assert_eq!(changed, [TABLE]);
    // (a program that holds none of them, and none at all: the pack as it was before this)
    let without = packed(&d, &c.tree, Some(&program(50, &[]))).0;
    assert!(without == packed(&d, &c.tree, None).0);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn another_program_or_a_damaged_one_is_refused() {
    let d = scratch("shared-refused");
    let c = case();
    let mine = program(50, &[&c.model, &c.font]);
    let (pack, _) = packed(&d, &c.tree, Some(&mine));
    let e = super::super::attach(&program(51, &[&c.model, &c.font]), &pack).unwrap_err();
    assert!(e.contains("made for another program"), "{e}");
    assert!(super::super::attach(&program(50, &[]), &pack).is_err(), "a table naming bytes past the program");
    let refused =
        |program: &[u8], name: &str| super::super::unpack_into(&pack, program, &d.join(name)).unwrap_err().to_string();
    assert!(refused(&[], "none").contains("the program has not"));
    let mut damaged = mine.clone();
    *damaged.last_mut().unwrap() ^= 1;
    assert!(refused(&damaged, "damaged").contains("download is damaged"));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn pieces_that_do_not_make_their_file_are_refused() {
    let n = |v: u64| v.to_le_bytes().to_vec();
    assert_eq!(own_length(&mut &n(5)[..], 5).unwrap(), 5);
    assert!(own_length(&mut &n(6)[..], 5).is_err());
    let named = |len: u64| [n(len), vec![7; 32]].concat();
    assert_eq!(block_named(&mut &named(5)[..], 5).unwrap(), (5, vec![7; 32]));
    assert!(block_named(&mut &named(0)[..], 5).is_err(), "an empty one would never end");
    assert!(block_named(&mut &named(6)[..], 5).is_err());
    assert!(block_bytes(&Shared::default(), &(5, vec![7; 32])).is_err(), "in no table");
    let block = [1u8; 9];
    let held = Shared { at: BTreeMap::from([(sha(&block), &block[..])]) };
    assert_eq!(block_bytes(&held, &(9, sha(&block).to_vec())).unwrap(), block);
    assert!(block_bytes(&held, &(8, sha(&block).to_vec())).is_err(), "another length");
}
