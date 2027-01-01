//! The builder's files read and shown (`build_assets::prompts::pictures` makes them, from a synthetic icon sheet and Kenney's
//! fonts), in the stand-in host's guest memory.

use std::path::Path;

use build_assets::prompts::controllers::{Parts, Places};
use build_assets::prompts::guide::{Controller, End, Guide, Label, Look};
use build_assets::prompts::lines::LEFT;
use build_assets::prompts::pictures as made;
use build_assets::prompts::{Making, Options, Prompts, Sources, faces, make};
use build_assets::raster::Image;
use build_assets::texture::Texture;
use build_core::report::{Format, Reporter};
use host_sys::fake;

use super::*;

const SIDE: usize = 128;
const DATA: usize = 0x210;
const LEN: usize = DATA + SIDE * SIDE * 4;
const WIDTHS: usize = LEN;
const POOL: u64 = 0x20_1000;
const FILE: &str = "Font/Icons.zs";
/// Another file, of the same name in another folder and the same but for its end.
const TWIN: &str = "Twin/Icons.zs";
const STYLE: made::Style = made::Style {
    unit: made::Unit::Pixel,
    cell: (48, 48),
    icon: (46, 40),
    line: 2,
    line_grey: 0,
    line_alpha: 77,
    body: 247,
    mark: 120,
    font: true,
};
/// The places: A, the D-pad's left, the left stick, and the D-pad's up and down together.
const PLACES: [((usize, usize), &[u32]); 4] =
    [((0, 0), &[0]), ((60, 4), &[12]), ((4, 70), &made::STICK), ((70, 72), &[13, 15])];

/// The game's file: a texture archive of one sheet, kept bottom up, and its cells' widths after it.
fn sheet() -> Vec<u8> {
    let mut b: Vec<u8> = (0..LEN as u32 + 12).map(|i| (i.wrapping_mul(2_654_435_761) >> 11) as u8).collect();
    b[..4].copy_from_slice(b"BNTX");
    b[0x30..0x38].copy_from_slice(&0x200u64.to_le_bytes());
    b[0x200..0x204].copy_from_slice(b"BRTD");
    b[0x208..0x210].copy_from_slice(&((LEN - 0x200) as u64).to_le_bytes());
    b
}

/// [`TWIN`]'s: other bytes in the last eighth of its texture.
fn twin() -> Vec<u8> {
    let mut b = sheet();
    b[LEN - SIDE * SIDE / 2..LEN].iter_mut().for_each(|b| *b ^= 0x5A);
    b
}

fn file_of(path: &str, bytes: Vec<u8>) -> made::File {
    let texture = Texture { format: 0, width: SIDE, height: SIDE, gobs: 2, data: DATA };
    let cells = PLACES.iter().enumerate().map(|(i, &(at, controls))| made::Cell {
        texture: texture.clone(),
        at,
        up: true,
        widths: Some(WIDTHS + 3 * i),
        controls: controls.to_vec(),
    });
    made::File { path: path.into(), archive: Some(0), style: 0, cells: cells.collect(), bytes }
}

fn all(m: &mut Making<'_>) -> build_base::Result<()> {
    m.pictures("test", &[FILE, TWIN], |m| {
        let files = vec![file_of(FILE, m.read(FILE)?), file_of(TWIN, m.read(TWIN)?)];
        let own = vec![made::own_icons(&files[0], &STYLE)];
        Ok(Ok(made::Pictures { files, styles: vec![STYLE], own, label: None, guides: Vec::new() }))
    })
}

/// The builder's files for the sheet, made once for every test, and the game with it: a folder of the test's own for what is
/// served, and the files read.
fn built(name: &str) -> (PathBuf, Pictures) {
    static MADE: OnceLock<PathBuf> = OnceLock::new();
    let of = |name: &str| std::env::temp_dir().join(format!("prompt-files-{name}-{}", std::process::id()));
    let made = MADE.get_or_init(|| {
        let dir = of("made");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("romfs/Font")).unwrap();
        std::fs::create_dir_all(dir.join("romfs/Twin")).unwrap();
        std::fs::write(dir.join("romfs").join(FILE), sheet()).unwrap();
        std::fs::write(dir.join("romfs").join(TWIN), twin()).unwrap();
        let romfs = build_assets::romfs::Folder::new(&dir.join("romfs")).unwrap();
        let sources = Sources::in_checkout(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."), "test");
        let cache = build_assets::cache::Cache::open(&dir.join("work"));
        let report = Reporter::to(Format::Text, Box::new(Vec::new()));
        let options = Options { dump: None, jobs: 6 };
        let prompts = Prompts::Pictures(all);
        let once = || make(&prompts, &romfs, &sources, &dir.join("prompts"), &cache, &options, &report).unwrap();
        assert_eq!(once().made, ["prompts.pictures"]);
        assert_eq!(once().kept, ["prompts.pictures"], "kept while what it is made from stays");
        dir.join("prompts")
    });
    let dir = of(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("cache")).unwrap();
    fake::reset();
    fake::put_romfs(FILE, &sheet());
    fake::put_romfs(TWIN, &twin());
    (dir, Pictures::read(made).expect("the builder's files are read"))
}

/// The host's list with every button on its default input of `face`, the movement keys W S A D.
fn binds(face: usize) -> Vec<i32> {
    let mut b: Vec<i32> = faces::DEFAULT.iter().map(|d| faces::pad(d) as i32).collect();
    b.extend((0..16).map(|k| 0x61 + k)); // (a numpad key each)
    b.extend([0x57, 0x53, 0x41, 0x44]);
    assert_eq!(Shown::of(face, &b).inputs.len(), CONTROLS);
    b
}

/// A place's pixels in `file`, top down.
fn place(file: &[u8], i: usize) -> Vec<[u8; 4]> {
    let (x0, y0) = PLACES[i].0;
    let at = |x: usize, y: usize| DATA + gob_offset(((x0 + x) * 4) as u32, (y0 + 47 - y) as u32, 2, 8) as usize;
    (0..48 * 48).map(|k| file[at(k % 48, k / 48)..][..4].try_into().unwrap()).collect()
}

/// How much of a rectangle of a place is lit (any alpha).
fn lit(cell: &[[u8; 4]], (x0, y0, x1, y1): (usize, usize, usize, usize)) -> usize {
    (y0..y1).flat_map(|y| (x0..x1).map(move |x| y * 48 + x)).filter(|&k| cell[k][3] > 0).count()
}

fn unpacked(path: &Path) -> Vec<u8> {
    build_assets::zs::Decoder::plain().decompress(&std::fs::read(path).unwrap(), "made").unwrap()
}

#[test]
fn what_is_served_shows_each_control_s_input_and_leaves_the_rest_the_game_s() {
    let (dir, mut p) = built("serve");
    let game = sheet();
    let file = p.find("font/icons.zs").expect("found by the path the game opens");
    assert_eq!(p.find("font/other.zs"), None);
    // (the Switch's own face on its own buttons: nothing to change, the game's file is served)
    assert_eq!(p.serve(file, &Shown::of(0, &binds(0)), &dir.join("cache")), None);

    // Xbox: A shows the right button's icon; the D-pad and the stick are right as they are
    let xbox = unpacked(&p.serve(file, &Shown::of(1, &binds(1)), &dir.join("cache")).expect("made"));
    let (was, now) = (place(&game, 0), place(&xbox, 0));
    assert_ne!(was, now);
    let width = usize::from(xbox[WIDTHS + 1]);
    assert!((36..=46).contains(&width), "{width} wide");
    assert_eq!(lit(&now, (width, 0, 48, 48)), 0, "an icon starts at the cell's left and is as wide as it says");
    assert_eq!(now[24 * 48 + 4][..3], [247; 3], "the button light, its line dark round it");
    assert!(now[24 * 48][0] < 100 && now[24 * 48][3] > 0);
    let mut back = xbox.clone();
    let under = p.runs(file, &Shown::of(1, &binds(1)));
    let widths = |i: usize| under.iter().find(|r| r.0 as usize == WIDTHS + 3 * i);
    assert_eq!(widths(0).map(|r| &r.1[..]), Some(&xbox[WIDTHS..WIDTHS + 3]));
    assert_eq!((widths(1), widths(2)), (None, None), "the D-pad's left and the stick are left alone");
    for (off, data) in &under {
        let at = *off as usize..*off as usize + data.len();
        back[at.clone()].copy_from_slice(&game[at]);
    }
    assert_eq!(back, game, "nothing else changed");

    // A on the bottom button, the D-pad's left on A's: each shows the other input
    let mut other = binds(1);
    (other[0], other[12]) = (faces::pad("south") as i32, faces::pad("east") as i32);
    let swapped = unpacked(&p.serve(file, &Shown::of(1, &other), &dir.join("cache")).unwrap());
    assert_ne!(place(&swapped, 0), place(&xbox, 0));
    assert_eq!(place(&swapped, 1), place(&xbox, 0), "one input, one icon, wherever it is shown");
    // the Switch's face moves the game's own icons
    other[0] = faces::pad("left") as i32;
    let own = unpacked(&p.serve(file, &Shown::of(0, &other), &dir.join("cache")).unwrap());
    assert_eq!((place(&own, 0), place(&own, 1)), (place(&game, 1), place(&game, 0)));
    // no input at all: the game's own
    other[0] = -1;
    let none = p.runs(file, &Shown::of(1, &other));
    assert!(none.iter().all(|(off, _)| *off != WIDTHS as u32), "a button on nothing keeps the game's picture");

    // the keyboard: the four movement keys as they lie, in the stick's place
    let keys = unpacked(&p.serve(file, &Shown::of(5, &binds(5)), &dir.join("cache")).unwrap());
    let stick = place(&keys, 2);
    assert_eq!(lit(&stick, (0, 8, 16, 24)) + lit(&stick, (32, 8, 48, 24)), 0, "nothing beside the key over the others");
    for key in [(16, 8, 32, 24), (0, 24, 16, 40), (16, 24, 32, 40), (32, 24, 48, 40)] {
        assert!(lit(&stick, key) > 100, "{key:?}");
    }
    // ... two keys side by side, as large as the cell has room for
    let pair = place(&keys, 3);
    assert!(lit(&pair, (0, 12, 24, 36)) > 300 && lit(&pair, (24, 12, 48, 36)) > 300);
    assert_eq!(lit(&pair, (0, 0, 48, 12)) + lit(&pair, (0, 36, 48, 48)), 0);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_change_is_written_where_the_game_keeps_the_file() {
    let (dir, mut p) = built("live");
    let (one, mut other) = (Shown::of(1, &binds(1)), binds(5));
    let served = unpacked(&p.serve(0, &one, &dir.join("cache")).unwrap());
    fake::map(POOL - 0x1000, 0x20000);
    // (memory of the same size that is not the file's, and the file's own data)
    p.pool(POOL, (LEN - DATA) as u64);
    assert_eq!(p.files[0].region.base, 0);
    fake::write(POOL - DATA as u64, &served);
    p.pool(POOL, (LEN - DATA) as u64);
    assert_eq!(p.files[0].region.base, POOL - DATA as u64);
    let now = |n| fake::read(POOL - DATA as u64, n);
    p.show(&one);
    assert!(fake::marks().is_empty(), "nothing changed: nothing written");
    let keyboard = Shown::of(5, &other);
    p.show(&keyboard);
    let want = unpacked(&p.serve(0, &keyboard, &dir.join("cache")).unwrap());
    assert!(now(want.len()) == want, "as it would be served, the widths after the texture too");
    other[16] = 0x46;
    p.show(&Shown::of(5, &other));
    assert_ne!(place(&now(want.len()), 0), place(&want, 0), "the new key");
    // back to the game's own
    p.show(&Shown::of(0, &binds(0)));
    assert!(now(want.len()) == sheet(), "the game's bytes are back");
    // (its memory let go: nothing is written there)
    p.pool_gone(POOL);
    p.show(&one);
    assert!(now(want.len()) == sheet());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn files_that_are_nearly_the_same_are_told_apart() {
    let (dir, mut p) = built("twins");
    let shown = Shown::of(1, &binds(1));
    let paths: Vec<_> = (0..2).map(|i| p.serve(i, &shown, &dir.join("cache")).unwrap()).collect();
    // (each its own once both are open, though the same is written in both)
    let served: Vec<_> = paths.iter().map(|p| unpacked(p)).collect();
    for (served, game) in served.iter().zip([sheet(), twin()]) {
        assert!(served[LEN - 64..LEN] == game[LEN - 64..LEN], "the rest of each is the game's");
    }
    assert_eq!(p.serve(0, &shown, &dir.join("cache")).as_ref(), Some(&paths[0]), "and stays where it is");
    fake::map(POOL - 0x1000, 0x40000);
    // (the second is loaded first)
    for (i, mem) in [(1, POOL), (0, POOL + 0x20000)] {
        fake::write(mem - DATA as u64, &served[i]);
        p.pool(mem, (LEN - DATA) as u64);
        assert_eq!(p.files[i].region.base, mem - DATA as u64, "file {i}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_file_kept_from_another_version_of_the_game_is_made_again() {
    let (dir, mut p) = built("newer");
    let shown = Shown::of(1, &binds(1));
    let before = unpacked(&p.serve(0, &shown, &dir.join("cache")).unwrap());
    // (the same size, and the same where the buttons are)
    let mut newer = sheet();
    newer[LEN - 16..LEN].fill(0x5A);
    fake::put_romfs(FILE, &newer);
    p.files[0].from ^= 1;
    let after = unpacked(&p.serve(0, &shown, &dir.join("cache")).unwrap());
    assert!(before[LEN - 16..LEN] == sheet()[LEN - 16..LEN] && after[LEN - 16..LEN] == newer[LEN - 16..LEN]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn another_version_of_the_file_is_served_as_it_is() {
    let (dir, mut p) = built("other");
    let mut other = sheet();
    let at = p.runs(0, &Shown::of(1, &binds(1)))[0].0 as usize;
    other[at] ^= 1;
    fake::put_romfs(FILE, &other);
    assert_eq!(p.serve(0, &Shown::of(1, &binds(1)), &dir.join("cache")), None);
    std::fs::write(dir.join("pictures.bin"), b"HPPC\x01\0\0\0").unwrap();
    assert!(Pictures::read(&dir).is_none(), "another version's files are not read");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A picture of a controller (`guide`'s) and one button's icon in it, A's.
const DRAWN: &str = "Layout/Controller.zs";
const PIXELS: (usize, usize) = (880, 480);

fn drawing() -> Vec<u8> {
    let blocks = PIXELS.0 / 4 * (PIXELS.1 / 4) * 16;
    let mut b = vec![0u8; DATA + blocks * 2];
    let len = (b.len() - 0x200) as u64;
    b[..4].copy_from_slice(b"BNTX");
    b[0x30..0x38].copy_from_slice(&0x200u64.to_le_bytes());
    b[0x200..0x204].copy_from_slice(b"BRTD");
    b[0x208..0x210].copy_from_slice(&len.to_le_bytes());
    let clear = build_assets::texture::astc::encode_block(&[[0; 4]; 16], true);
    b[DATA..].as_chunks_mut::<16>().0.fill(clear);
    // (blocks at its left side, beside all that is drawn: something to know it by)
    for (i, b) in b[DATA..DATA + 4096].iter_mut().enumerate() {
        *b = (i as u32).wrapping_mul(2_654_435_761).to_le_bytes()[3];
    }
    b
}

fn drawn(m: &mut Making<'_>) -> build_base::Result<()> {
    m.pictures("drawn", &[DRAWN], |m| {
        let style = made::Style { unit: made::Unit::Block, icon: (44, 40), font: false, ..STYLE };
        let texture = Texture { format: 0, width: PIXELS.0, height: PIXELS.1, gobs: 8, data: DATA };
        let cell = made::Cell { texture, at: (828, 176), up: false, widths: None, controls: vec![0] };
        let bytes = m.read(DRAWN)?;
        let files = vec![made::File { path: DRAWN.into(), archive: Some(0), style: 0, cells: vec![cell], bytes }];
        let own = vec![made::own_icons(&files[0], &style)];
        let look = Look { body: (140, 80), button: (70, 60), mark: 180, lit: [250, 180, 30], lit_mark: 30, line: 3 };
        let none = Image::rgba(PIXELS.0, PIXELS.1);
        let mask = Image::grey(PIXELS.0, PIXELS.1);
        let guides = vec![Guide {
            file: 0,
            game: none.clone(),
            background: none.clone(),
            own: Controller::of_game(none, &mask, Parts::new(Places::default()), &look),
            area: (56, 8, 823, 471),
            walls: Vec::new(),
            labels: vec![Label { end: End::Button(0), at: (820, 200), toward: LEFT, stub: 3 }],
            look,
            place: ((440.0, 250.0), 0.55),
        }];
        Ok(Ok(made::Pictures { files, styles: vec![style], own, label: None, guides }))
    })
}

#[test]
fn the_controller_is_the_face_s_and_its_line_follows_the_binding() {
    let dir = std::env::temp_dir().join(format!("prompt-files-drawn-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("romfs/Layout")).unwrap();
    std::fs::write(dir.join("romfs").join(DRAWN), drawing()).unwrap();
    let romfs = build_assets::romfs::Folder::new(&dir.join("romfs")).unwrap();
    let sources = Sources::in_checkout(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."), "test");
    let cache = build_assets::cache::Cache::open(&dir.join("work"));
    let report = Reporter::to(Format::Text, Box::new(Vec::new()));
    let options = Options { dump: None, jobs: 6 };
    let made = make(&Prompts::Pictures(drawn), &romfs, &sources, &dir.join("prompts"), &cache, &options, &report);
    assert_eq!(made.unwrap().made, ["prompts.pictures"]);
    let mut p = Pictures::read(&dir.join("prompts")).unwrap();
    let mut on = |face: usize, a: i32| {
        let mut b = binds(face);
        b[0] = a;
        p.runs(0, &Shown::of(face, &b))
    };
    let pad = |p: &str| faces::pad(p) as i32;
    // (the first block of the label's line)
    let start = (DATA + gob_offset(820 / 4 * 16, 200 / 4, 8, (PIXELS.0 as u32 / 4 * 16).div_ceil(64)) as usize) as u32;
    let at = |runs: &[Written]| runs.iter().any(|(o, d)| (*o..*o + d.len() as u32).contains(&start));
    let (east, south) = (on(1, pad("east")), on(1, pad("south")));
    assert!(at(&east) && at(&south) && east != south);
    assert_ne!(east, on(3, pad("east")), "another controller");
    let paddle = on(1, pad("lpaddle1"));
    assert!(!at(&paddle) && paddle.len() > 50, "the controller, and no line");
    assert!(!at(&on(1, -1)), "nor from a button on nothing");
    assert_eq!(on(0, pad("east")), [], "the game's own picture on the Switch's buttons");
    assert!(on(5, 0x46).iter().map(|r| r.1.len()).sum::<usize>() <= 48 * 48, "a key: its icon alone");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The picture's labels are asked for their buttons, not the file's icons alone: L's label has no icon beside it here.
#[test]
fn a_label_with_no_icon_follows_its_button_and_another_controller_is_always_drawn() {
    let (l, other) = (faces::pad("lshoulder") as u32, faces::pad("north") as u32);
    let layer = |when: Vec<(u32, u32)>, at: u32| Layer { when, blocks: vec![(at, [7; 16])] };
    let guides = vec![(0, vec![layer(Vec::new(), 0x100), layer(vec![(6, l)], 0x200), layer(vec![(6, other)], 0x300)])];
    let mut inputs = [NONE; CONTROLS];
    (inputs[0], inputs[6]) = (faces::pad("east") as u32, l);
    let face = Face { own: std::array::from_fn(|b| inputs[b]), looks: Vec::new(), guides };
    let a = Cell { data: 0, gobs: 1, row: 1, x: 0, y: 0, up: false, widths: 0, controls: vec![0] };
    let at = |face_no: usize, cells: &[Cell], button: usize, input: u32| {
        let mut shown = Shown { face: face_no, inputs };
        shown.inputs[button] = input;
        let mut out = Vec::new();
        face.guide(0, cells, &shown, &mut out);
        out.iter().map(|w| w.0).collect::<Vec<_>>()
    };
    let cells = [a];
    assert!(at(0, &cells, 6, l).is_empty(), "all as the console has them: the game's own picture");
    assert_eq!(at(0, &cells, 6, other), [0x100, 0x300], "L moved, A where it was");
    assert_eq!(at(0, &[], 6, other), [0x100, 0x300], "and with no icon in the file at all");
    assert_eq!(at(0, &cells, 0, other), [0x100, 0x200]);
    assert_eq!(at(1, &cells, 6, l), [0x100, 0x200], "another controller, its buttons the same");
}

/// A texture of BC7 blocks alone, which the game reads out of a file of its own, with A in it.
const ALONE: &str = "a texture alone";

fn alone_bytes() -> Vec<u8> {
    (0..256 * 256u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 11) as u8).collect()
}

fn alone(m: &mut Making<'_>) -> build_base::Result<()> {
    m.pictures("alone", &[], |_| {
        let style = made::Style { unit: made::Unit::Bc7, line_grey: 51, font: false, ..STYLE };
        let texture = Texture { format: 0, width: 256, height: 256, gobs: 8, data: 0 };
        let cell = made::Cell { texture, at: (40, 80), up: false, widths: None, controls: vec![0] };
        let files =
            vec![made::File { path: ALONE.into(), archive: None, style: 0, cells: vec![cell], bytes: alone_bytes() }];
        Ok(Ok(made::Pictures {
            files,
            styles: vec![style],
            own: vec![vec![None; 16]],
            label: None,
            guides: Vec::new(),
        }))
    })
}

#[test]
fn a_texture_alone_is_written_where_the_game_says_it_read_it() {
    let dir = std::env::temp_dir().join(format!("prompt-files-alone-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let romfs = build_assets::romfs::Folder::empty();
    let sources = Sources::in_checkout(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."), "test");
    let cache = build_assets::cache::Cache::open(&dir.join("work"));
    let report = Reporter::to(Format::Text, Box::new(Vec::new()));
    let options = Options { dump: None, jobs: 6 };
    make(&Prompts::Pictures(alone), &romfs, &sources, &dir.join("prompts"), &cache, &options, &report).unwrap();
    let mut p = Pictures::read(&dir.join("prompts")).unwrap();
    let (game, xbox) = (alone_bytes(), Shown::of(1, &binds(1)));
    let size = game.len() as u64;
    fake::reset();
    fake::map(POOL, 0x20000);
    assert!(!p.loaded(POOL, size), "another texture of its size");
    fake::write(POOL, &game);
    assert!(!p.loaded(POOL, size - 16) && p.loaded(POOL, size));
    p.show(&xbox);
    let now = || fake::read(POOL, game.len());
    // (the cell's blocks and no others, each one that is read)
    let changed: Vec<usize> = (0..game.len() / 16).filter(|b| now()[b * 16..][..16] != game[b * 16..][..16]).collect();
    let cell = |x: u32, y: u32| gob_offset((40 / 4 + x) * 16, 80 / 4 + y, 8, 16) as usize / 16;
    let mut want: Vec<usize> = (0..12 * 12).map(|i| cell(i % 12, i / 12)).collect();
    want.sort_unstable();
    assert_eq!(changed, want);
    let middle = cell(6, 6) * 16;
    assert!(content::assets::bc7::decode(now()[middle..middle + 16].try_into().unwrap()).is_some());
    p.show(&Shown::of(0, &binds(0)));
    assert!(now() == game, "the game's own again");
    // (other bytes there since: nothing is written)
    let mut other = game.clone();
    let sample = p.files[0].base.sample(0) as usize;
    other[sample] ^= 1;
    fake::write(POOL, &other);
    p.show(&xbox);
    assert!(now() == other && p.files[0].region.base == 0);
    std::fs::remove_dir_all(&dir).unwrap();
}
