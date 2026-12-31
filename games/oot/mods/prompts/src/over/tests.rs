//! A mod's own copy of the prompts' files: what in it is still the game's is found wherever the mod has it, and nothing
//! the mod drew or laid out is written.

use std::sync::Arc;

use host_sys::fake;

use super::*;
use crate::live::{Pool, Textures};
use prompt_files::base::Run;
use prompt_files::region::Put;

const POOL: u64 = 0x20_0000;
/// Each texture's bytes, the middle half of them where the prompts write.
const SIZE: usize = 0x100;
const DRAWN: core::ops::Range<usize> = 0x40..0xC0;

/// A texture: its name, format and bytes.
type Texture = (String, u32, Vec<u8>);

/// The game's textures: the prompts', with one of its own before, between and after them.
fn textures() -> Vec<Texture> {
    let mut names: Vec<&str> = PICTURES.iter().map(|p| p.0).collect();
    names.insert(9, "MapIcon_00");
    names.insert(0, "ItemIcon_00");
    names.push("Logo_00");
    let bytes = |i: usize| (0..SIZE).map(|b| (b * 5 + i * 11 + 1) as u8).collect();
    names.iter().enumerate().map(|(i, n)| ((*n).to_owned(), 0x1c, bytes(i))).collect()
}

/// A texture file of these, `gap` bytes between its table and its data's header and before each texture.
fn bntx(textures: &[Texture], gap: usize) -> Vec<u8> {
    fn put(f: &mut [u8], at: usize, v: &[u8]) {
        f[at..at + v.len()].copy_from_slice(v);
    }
    let n = textures.len();
    let table = 0x40;
    let each = 0x78 + 8 + 2 + 32;
    let block = (table + n * (8 + each)).next_multiple_of(16) + gap.next_multiple_of(16);
    let data = block + 16;
    let total = data + n * (SIZE + gap);
    let mut f = vec![0u8; total];
    put(&mut f, 0, b"BNTX");
    put(&mut f, 0x24, &(n as u32).to_le_bytes());
    put(&mut f, 0x28, &(table as u64).to_le_bytes());
    put(&mut f, 0x30, &(block as u64).to_le_bytes());
    put(&mut f, block, b"BRTD");
    put(&mut f, block + 8, &((total - block) as u64).to_le_bytes());
    for (i, (name, format, bytes)) in textures.iter().enumerate() {
        let p = table + n * 8 + i * each;
        let at = data + i * (SIZE + gap) + gap;
        put(&mut f, table + i * 8, &(p as u64).to_le_bytes());
        put(&mut f, p, b"BRTI");
        put(&mut f, p + 0x16, &1u16.to_le_bytes());
        put(&mut f, p + 0x1C, &format.to_le_bytes());
        put(&mut f, p + 0x24, &16u32.to_le_bytes());
        put(&mut f, p + 0x28, &16u32.to_le_bytes());
        put(&mut f, p + 0x50, &(bytes.len() as u32).to_le_bytes());
        f[p + 0x5C] = 1;
        put(&mut f, p + 0x60, &((p + 0x80) as u64).to_le_bytes());
        put(&mut f, p + 0x70, &((p + 0x78) as u64).to_le_bytes());
        put(&mut f, p + 0x78, &(at as u64).to_le_bytes());
        put(&mut f, p + 0x80, &(name.len() as u16).to_le_bytes());
        put(&mut f, p + 0x82, name.as_bytes());
        put(&mut f, at, bytes);
    }
    f
}

/// Where a texture's bytes are in a file.
fn at(file: &[u8], name: &str) -> usize {
    let all = brtis(file, file.len() as u64).expect("the whole file");
    all.iter().find(|t| t.name == name).unwrap_or_else(|| panic!("{name}")).data as usize
}

/// The game's file, and the build's base of it: what the prompts draw on, and the file's head.
fn game() -> (Vec<u8>, Arc<Base>) {
    let file = bntx(&textures(), 0);
    let mut ranges: Vec<(usize, usize)> =
        PICTURES.iter().map(|p| (at(&file, p.0) + DRAWN.start, DRAWN.len())).collect();
    ranges.push((0, 0x40));
    let block = u64::from_le_bytes(file[0x30..0x38].try_into().unwrap()) as usize;
    ranges.push((block, 16));
    let mut base = Base::over(&file, ranges, Vec::new()).expect("a base");
    base.moves = None;
    (file, Arc::new(base))
}

/// The prompts' run over each of their pictures, by the game's file.
const INK: [u8; 0x80] = [0xEE; 0x80];
fn runs(game: &[u8]) -> Vec<Run<'static>> {
    let run =
        |(i, p): (usize, &(&str, u32))| Run { off: (at(game, p.0) + DRAWN.start) as u32, idx: i as u32, data: &INK };
    PICTURES.iter().enumerate().map(run).collect()
}

/// `file` in the game's memory, its texture data at `pool`: the block's header stands before it.
fn put(pool: u64, file: &[u8], data: usize) {
    fake::map(pool - 0x1000, 0x1000 + file.len().next_multiple_of(0x1000));
    fake::write(pool - 16, &file[data - 16..]);
}

/// A mod's file opened and loaded by the game: the textures known, what its pool was, and how much of the file's start
/// is not in the pool.
fn load(base: &Arc<Base>, game: &[u8], file: &[u8]) -> (Textures, Pool, usize) {
    fake::reset();
    let p = Pictures::find(base, game, file).expect("a texture file");
    let data = p.data_off as usize;
    let mut t = Textures::over(base.clone(), p);
    put(POOL, file, data);
    let seen = t.pool(POOL, (file.len() - data) as u64);
    (t, seen, data)
}

/// The mod's file as loaded.
fn loaded(file: &[u8], data: usize) -> Vec<u8> {
    fake::read(POOL, file.len() - data)
}

/// `file` with our ink over each of the prompts' pictures but those `but`.
fn inked(file: &[u8], but: &[&str]) -> Vec<u8> {
    let mut f = file.to_vec();
    for (name, _) in PICTURES.iter().filter(|p| !but.contains(&p.0)) {
        let a = at(file, name);
        f[a + DRAWN.start..a + DRAWN.end].fill(0xEE);
    }
    f
}

/// Loads `file`, draws, and checks that ours are on every picture but `theirs`, everything else the mod's, and that
/// taking ours off leaves the mod's file.
fn check(file: &[u8], theirs: &[&str]) {
    let (game, base) = game();
    let (mut t, seen, data) = load(&base, &game, file);
    assert_eq!(seen, Pool::Found);
    t.region.put_runs(&runs(&game));
    assert!(loaded(file, data) == inked(file, theirs)[data..], "ours on the game's pictures alone (not {theirs:?})");
    t.region.put_runs(&[]);
    assert!(loaded(file, data) == file[data..], "the mod's file again");
}

fn change(name: &str, how: impl Fn(&mut Texture)) -> Vec<Texture> {
    let mut of = textures();
    how(of.iter_mut().find(|t| t.0 == name).expect("one of the textures"));
    of
}

#[test]
fn ours_are_drawn_in_a_mod_s_copy_and_its_own_pictures_stay() {
    // (the game's file as it is, then with a picture of its own redrawn; then as a tool makes it anew, all elsewhere)
    check(&bntx(&textures(), 0), &[]);
    let icons = change("ItemIcon_00", |t| t.2.fill(0x11));
    check(&bntx(&icons, 0), &[]);
    check(&bntx(&icons, 0x20), &[]);
    // (more textures than the game's, before them)
    let mut more = icons;
    more.insert(0, ("ModIcon_00".into(), 0x1c, vec![9; SIZE]));
    check(&bntx(&more, 0), &[]);
}

#[test]
fn a_button_the_mod_drew_is_the_mod_s_the_others_ours() {
    for name in ["OcarinaButtonY_00", "KeyTexFontB_00"] {
        let one = change(name, |t| t.2[0x50] ^= 1);
        check(&bntx(&one, 0), &[name]);
        check(&bntx(&one, 0x20), &[name]);
    }
    // (of another format or missing: not a picture ours fits)
    let y = "OcarinaButtonY_00";
    check(&bntx(&change(y, |t| t.1 = 0x1a), 0), &[y]);
    let mut without = textures();
    without.iter_mut().find(|t| t.0 == y).unwrap().0 = "Renamed_00".into();
    let (game, base) = game();
    let (t, seen, _) = load(&base, &game, &bntx(&without, 0));
    assert_eq!((seen, t.theirs), (Pool::Found, 1 << 3));
    // (twice the same name: which one is shown is not known)
    let mut twice = textures();
    twice.push(twice.iter().find(|t| t.0 == y).unwrap().clone());
    let (t, seen, _) = load(&base, &game, &bntx(&twice, 0));
    assert_eq!((seen, t.theirs), (Pool::Found, 1 << 3));
}

#[test]
fn the_controls_page_is_one_picture() {
    let page: Vec<&str> = PICTURES.iter().filter(|p| p.1 == PAGE).map(|p| p.0).collect();
    assert_eq!(page.len(), 8);
    check(&bntx(&change("ControllerGuide_Pro_02", |t| t.2[0x41] ^= 1), 0), &page);
}

#[test]
fn a_mod_that_drew_every_button_is_left_alone() {
    let mut all = textures();
    all.iter_mut().for_each(|t| t.2.iter_mut().for_each(|b| *b ^= 0x55));
    let file = bntx(&all, 0);
    let (game, base) = game();
    let (mut t, seen, data) = load(&base, &game, &file);
    assert_eq!(seen, Pool::Theirs);
    assert_eq!(t.theirs & NOTES, 0b1100_1111);
    assert_eq!(t.region.put_runs(&runs(&game)), Put::default());
    assert!(loaded(&file, data) == file[data..]);
}

/// A pool over the whole file, its table with it; and one that ends within a picture, which is then not ours to draw.
#[test]
fn a_pool_over_the_whole_file_and_one_that_cuts_a_picture() {
    let (game, base) = game();
    let file = bntx(&textures(), 0x20);
    let open = || {
        fake::reset();
        fake::map(POOL, file.len().next_multiple_of(0x1000));
        fake::write(POOL, &file);
        Textures::over(base.clone(), Pictures::find(&base, &game, &file).expect("a texture file"))
    };
    let mut t = open();
    assert_eq!(t.pool(POOL, file.len() as u64), Pool::Found);
    assert_eq!(t.theirs, 0);
    t.region.put_runs(&runs(&game));
    assert!(fake::read(POOL, file.len()) == inked(&file, &[]));
    // (the last picture past the pool's end, though the bytes there are the game's)
    let (last, place) = PICTURES.iter().map(|p| (p.0, at(&file, p.0))).max_by_key(|p| p.1).unwrap();
    let mut t = open();
    assert_eq!(t.pool(POOL, place as u64 + 1), Pool::Found);
    t.region.put_runs(&runs(&game));
    let now = fake::read(POOL, file.len());
    assert!(now[place..] == file[place..], "{last}: nothing past the pool's end");
    assert_ne!(t.theirs, 0);
}

#[test]
fn a_pool_made_again_over_the_same_memory_is_ours_still() {
    let (game, base) = game();
    let file = bntx(&change("OcarinaButtonY_00", |t| t.2[0x50] ^= 1), 0x20);
    let (mut t, _, data) = load(&base, &game, &file);
    let size = (file.len() - data) as u64;
    t.region.put_runs(&runs(&game));
    // (another pool's end is nothing to it; its own takes ours off, and nothing is written after)
    assert!(!t.pool_gone(POOL + 0x1000));
    assert!(t.pool_gone(POOL));
    assert!(loaded(&file, data) == file[data..], "the mod's own bytes at the pool's end");
    assert_eq!(t.region.put_runs(&runs(&game)), Put::default());
    // (a pool of another size is not it)
    assert_eq!(t.pool(POOL, size - 1), Pool::No);
    assert_eq!(t.pool(POOL, size), Pool::Found);
    assert_eq!(t.theirs, 1 << 3, "the note the mod drew alone");
    t.region.put_runs(&runs(&game));
    assert!(loaded(&file, data) == inked(&file, &["OcarinaButtonY_00"])[data..]);
}

#[test]
fn a_file_that_is_no_texture_file_is_not_looked_for() {
    let (game, base) = game();
    let file = bntx(&textures(), 0);
    let total = file.len() as u64;
    let find = |f: &[u8]| Pictures::find(&base, &game, f);
    assert!(find(&file).is_some());
    for n in [0, 3, 0x2F, 0x37, 0x60, 0x400] {
        assert!(find(&file[..n]).is_none(), "cut short at {n:#x}");
    }
    let mut wild = file.clone();
    wild[0x30..0x38].fill(0xFF);
    assert!(find(&wild).is_none(), "its data's block nowhere");
    // (every field of the table wild, one at a time: no panic, and nothing taken for ours that is outside the data)
    let data = data_block(&file).unwrap();
    for i in (0x20..data.0 as usize).step_by(4) {
        let mut wild = file.clone();
        wild[i..i + 4].fill(0xFF);
        for (m, _) in find(&wild).map(|p| p.places).unwrap_or_default() {
            assert!(u64::from(m.to) >= data.0 && u64::from(m.to) + u64::from(m.len) <= total);
        }
    }
}

/// The mod's file opened, looked for and told of, as the host does it.
#[test]
fn a_mod_s_file_opened_is_drawn_on_in_its_pool() {
    let (game, base) = game();
    let y = "OcarinaButtonY_00";
    let one = bntx(&change(y, |t| t.2[0x50] ^= 1), 0x20);
    let data = data_block(&one).unwrap().0 as usize;
    fake::reset();
    fake::put_romfs(TEXTURES, &game);
    put(POOL, &one, data);
    let size = (one.len() - data) as u64;
    assert_eq!(crate::notes_theirs(), 0);
    assert!(crate::textures_over(base.clone(), &one));
    // (first another pool as large, of something else: not the file's, which is still looked for)
    let unlike = POOL + 0x40_0000;
    fake::map(unlike - 0x1000, 0x1000 + one.len().next_multiple_of(0x1000));
    crate::pool(unlike, size);
    assert_eq!((crate::textures_found(), crate::notes_theirs()), ((false, 0), 0));
    crate::pool(POOL, size);
    assert_eq!(crate::textures_found(), (true, 1));
    assert_eq!(crate::notes_theirs(), 1 << 3);
    let mut log = fake::log_lines().into_iter().map(|l| l.1);
    assert!(log.any(|l| l.contains("a mod's own textures: left as the mod has them: OcarinaButtonY_00")));
    let _ = crate::textures_write(&runs(&game));
    assert!(loaded(&one, data) == inked(&one, &[y])[data..]);
    // (the same file opened again: ours stay, known where they are)
    assert!(crate::textures_over(base.clone(), &one));
    crate::pool(POOL + 0x10_0000, 0x40);
    assert_eq!(crate::textures_found(), (true, 1));
    let _ = crate::textures_write(&[]);
    assert!(loaded(&one, data) == one[data..]);
    // (its pool gone, and one as large of something else: no picture is taken for the mod's)
    crate::pool_gone(POOL);
    crate::pool(unlike, size);
    assert_eq!((crate::textures_found(), crate::notes_theirs()), ((false, 1), 1 << 3));
    crate::pool(POOL, size);
    assert_eq!(crate::textures_found(), (true, 2));
    // (another mod's file opened: known by its own pool)
    let other = bntx(&textures(), 0x40);
    let (data, next) = (data_block(&other).unwrap().0 as usize, POOL + 0x20_0000);
    assert!(crate::textures_over(base, &other));
    assert_eq!(crate::textures_found(), (true, 2), "the one the game shows still");
    put(next, &other, data);
    crate::pool(next, (other.len() - data) as u64);
    assert_eq!((crate::textures_found(), crate::notes_theirs()), ((true, 3), 0));
}

/// The pool is the file's by the header before its data: that of a file with less or more data is another file's.
#[test]
fn a_pool_of_another_file_is_not_the_mod_s() {
    let (game, base) = game();
    let file = bntx(&textures(), 0);
    let (mut t, _, data) = load(&base, &game, &file);
    let size = (file.len() - data) as u64;
    for at in [0, 8, 9] {
        assert!(t.pool_gone(POOL));
        fake::write(POOL - 16 + at, &[file[data - 16 + at as usize] ^ 1]);
        assert_eq!(t.pool(POOL, size), Pool::No, "byte {at} of the header another");
        fake::write(POOL - 16 + at, &[file[data - 16 + at as usize]]);
        assert_eq!(t.pool(POOL, size), Pool::Found);
    }
    // (nothing before the pool that can be read)
    let (at, bare) = (POOL + 0x40_0000, &file[data..]);
    assert!(t.pool_gone(POOL));
    fake::map(at, bare.len().next_multiple_of(0x1000));
    fake::write(at, bare);
    assert_eq!(t.pool(at, size), Pool::No);
}

// ---- the layouts ----

/// The members of the game's archive: ours in two copies of each layout, with one of the game's beside them.
fn archive(members: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let of: Vec<(&str, &[u8])> = members.iter().map(|(n, d)| (*n, d.as_slice())).collect();
    content::sarc::build(&of).expect("an archive")
}

fn layout_members() -> Vec<(&'static str, Vec<u8>)> {
    let bytes = |s: usize, n: usize| (0..n).map(|b| (b * 3 + s) as u8).collect::<Vec<u8>>();
    vec![("Ring.bflyt", bytes(1, 0x140)), ("Hint.bflyt", bytes(2, 0x100)), ("Item.bflyt", bytes(3, 0x180))]
}

fn member(file: &[u8], name: &str) -> usize {
    members(file).unwrap()[name.as_bytes()][0].0
}

/// The game's archive and its base: 16 bytes at 0x20 of the ring and the hint, the head and the tail.
fn layouts_game() -> (Vec<u8>, Base) {
    let file = archive(&layout_members());
    let (ring, hint) = (member(&file, "Ring.bflyt"), member(&file, "Hint.bflyt"));
    let ranges = vec![(0, 32), (ring + 0x20, 16), (hint + 0x20, 16), (file.len() - 64, 64)];
    let mut base = Base::over(&file, ranges, Vec::new()).unwrap();
    base.moves = None;
    (file, base)
}

/// `layouts` as the host has it: the start of the game's archive alone, its members' bytes not in it.
fn over(file: &[u8]) -> Option<(Base, Vec<String>)> {
    let (game, base) = layouts_game();
    let head = u32::from_le_bytes(game[12..16].try_into().unwrap()) as usize;
    layouts(&base, &game[..head], file)
}

#[test]
fn a_mod_s_layouts_take_ours_where_its_archive_has_them() {
    let (game, _) = layouts_game();
    let same = over(&game).expect("the game's own");
    assert!(same.1.is_empty());
    // (the item's layout grown and one of the mod's added: ours moved)
    let mut of = layout_members();
    of[2].1.resize(0x400, 7);
    of.push(("ModPage.bflyt", vec![5; 0x90]));
    of[0].1[0x100] ^= 1; // (and the ring changed where the prompts do not write)
    let file = archive(&of);
    let (base, left) = over(&file).expect("ours in it");
    assert!(left.is_empty());
    assert_eq!(base.size, file.len() as u64);
    let moves = base.moves.as_ref().unwrap();
    for name in ["Ring.bflyt", "Hint.bflyt"] {
        let (from, to) = (member(&game, name) + 0x20, member(&file, name) + 0x20);
        assert_eq!(prompt_files::base::moved(moves, from as u32, 16), Some(to as u32));
        let mut bytes = [0; 16];
        assert!(base.at(to as u64, &mut bytes));
        assert_eq!(bytes, file[to..to + 16]);
    }
    let item = member(&game, "Item.bflyt") as u32;
    assert_eq!(prompt_files::base::moved(moves, item, 16), None, "none of ours");
    let mut ends = [0; 96];
    assert!(base.at(0, &mut ends[..32]) && base.at(file.len() as u64 - 64, &mut ends[32..]));
    assert_eq!((&ends[..32], &ends[32..]), (&file[..32], &file[file.len() - 64..]));
}

#[test]
fn a_layout_the_mod_made_is_the_mod_s() {
    let (game, _) = layouts_game();
    // (its bytes ours are written over; its length; it is gone)
    let mut bytes = layout_members();
    bytes[0].1[0x28] ^= 1;
    let mut longer = layout_members();
    longer[0].1.push(0);
    let mut gone = layout_members();
    gone.remove(0);
    for of in [bytes, longer, gone] {
        let file = archive(&of);
        let (base, left) = over(&file).expect("the hint's is ours");
        assert_eq!(left, ["Ring.bflyt"]);
        let moves = base.moves.as_ref().unwrap();
        assert_eq!(prompt_files::base::moved(moves, member(&game, "Ring.bflyt") as u32 + 0x20, 16), None);
        assert!(prompt_files::base::moved(moves, member(&game, "Hint.bflyt") as u32 + 0x20, 16).is_some());
    }
}

/// `file` with its member `twin`'s name made `name`: another copy of it, as the game's archive has four of each.
fn copy_of(mut file: Vec<u8>, name: &str, twin: &str) -> Vec<u8> {
    let u32_at = |f: &[u8], at: usize| u32::from_le_bytes(f[at..at + 4].try_into().unwrap());
    let data = u32_at(&file, 12) as usize;
    let node = |f: &[u8], of: &str| {
        let lo = (member(f, of) - data) as u32;
        (0x20..).step_by(16).find(|&n| u32_at(f, n + 8) == lo).expect("its node")
    };
    let (from, to) = (node(&file, name), node(&file, twin));
    file.copy_within(from..from + 8, to);
    file
}

#[test]
fn every_copy_of_a_layout_is_ours_or_none() {
    let copies = |change: fn(&mut Vec<(&'static str, Vec<u8>)>)| {
        let mut of = layout_members();
        of.push(("Ring2.bflyt", of[0].1.clone()));
        change(&mut of);
        copy_of(archive(&of), "Ring.bflyt", "Ring2.bflyt")
    };
    let game = copies(|_| {});
    let rings = |f: &[u8]| members(f).unwrap()[&b"Ring.bflyt"[..]].iter().map(|c| c.0).collect::<Vec<_>>();
    assert_eq!(rings(&game).len(), 2);
    let mut ranges: Vec<_> = rings(&game).iter().map(|r| (r + 0x20, 16)).collect();
    ranges.extend([(member(&game, "Hint.bflyt") + 0x20, 16), (0, 32), (game.len() - 64, 64)]);
    let mut base = Base::over(&game, ranges, Vec::new()).unwrap();
    base.moves = None;
    // (each copy moved to its own place)
    let grown = copies(|of| of[2].1.resize(0x400, 7));
    let (moved, left) = layouts(&base, &game, &grown).expect("ours");
    assert!(left.is_empty());
    for (from, to) in rings(&game).into_iter().zip(rings(&grown)) {
        let moves = moved.moves.as_ref().unwrap();
        assert_eq!(prompt_files::base::moved(moves, from as u32 + 0x20, 16), Some(to as u32 + 0x20));
    }
    // (one copy the mod's: all of them; one copy left out by the mod: the other is ours still)
    let one = copies(|of| of[3].1[0x28] ^= 1);
    assert_eq!(layouts(&base, &game, &one).expect("the hint").1, ["Ring.bflyt"]);
    let single = archive(&layout_members());
    let (moved, left) = layouts(&base, &game, &single).expect("ours");
    assert!(left.is_empty());
    assert_eq!(moved.moves.unwrap().len(), 2);
}

#[test]
fn an_archive_with_none_of_ours_or_that_is_none_is_left() {
    let mut of = layout_members();
    of[0].1[0x28] ^= 1;
    of[1].1[0x28] ^= 1;
    assert!(over(&archive(&of)).is_none());
    let (game, _) = layouts_game();
    assert!(over(&[]).is_none() && over(b"SARC").is_none() && over(&[0xFF; 0x400]).is_none());
    // (each word wild, and the file cut anywhere: no panic)
    for i in (0..0x100).step_by(4) {
        let mut wild = game.clone();
        wild[i..i + 4].fill(0xFF);
        let _ = over(&wild);
        let _ = over(&game[..i * game.len() / 0x100]);
    }
}

#[test]
fn what_was_found_in_a_mod_s_layouts_is_kept_for_the_same_file_alone() {
    let (_, game) = layouts_game();
    let mut of = layout_members();
    of[0].1[0x28] ^= 1;
    of[2].1.resize(0x400, 7);
    let (moved, left) = over(&archive(&of)).expect("the hint's");
    let b = keep(&moved, &left.join(", "), &game, 7);
    let (again, names) = kept(&b, &game, 7).expect("as kept");
    assert_eq!((again.bytes(), &again.moves, names.as_str()), (moved.bytes(), &moved.moves, "Ring.bflyt"));
    assert!(kept(&b, &game, 8).is_none(), "another file of the mod's");
    assert!(kept(&b, &moved, 7).is_none(), "another base of the game's");
    for i in 0..b.len() {
        let mut bad = b.clone();
        bad[i] ^= 1;
        assert!(kept(&bad, &game, 7).is_none(), "damaged at {i}");
        assert!(kept(&b[..i], &game, 7).is_none(), "cut short at {i}");
    }
}

/// A place kept that is not in the mod's file, under a checksum that fits: nothing is written there.
#[test]
fn places_kept_outside_the_mod_s_file_are_refused() {
    let (_, game) = layouts_game();
    let (mut moved, _) = over(&archive(&layout_members())).expect("ours");
    let size = moved.size as u32;
    let first = moved.moves.as_ref().unwrap()[0];
    let mut to = |to: u32| {
        moved.moves.as_mut().unwrap()[0].to = to;
        kept(&keep(&moved, "", &game, 7), &game, 7).is_some()
    };
    assert!(to(first.to));
    assert!(to(size - first.len), "up to the file's end");
    for out in [size - first.len + 1, size, u32::MAX - first.len + 1, u32::MAX] {
        assert!(!to(out), "{out:#x} of {size:#x}");
    }
}

#[test]
fn a_mod_s_layouts_with_none_of_ours_are_kept_as_none() {
    let (_, game) = layouts_game();
    let none = Base::over(&[], Vec::new(), Vec::new()).expect("an empty base");
    let (again, left) = kept(&keep(&none, "", &game, 7), &game, 7).expect("as kept");
    assert_eq!((again.size, again.runs().count(), left.as_str()), (0, 0, ""));
}
