//! Texture packs and recipes at the start, game-free (ported from tests/test_texture_packs_host.py): BNTX files made
//! here, a RomFS and a decoder stood in for, the mods' folders in memory. Checked: the index made at the first start
//! with a pack from each file's header alone, and again only when the RomFS's texture files changed; the short and the
//! long form; a name two files have, one the game has not and an array refused, each said; a later pack winning; a mod
//! without a textures folder no pack; the numbers given being the data's; images decoded, a broken one refused; a
//! second start taking the numbers from the cache, reading no game file; with no pack nothing read. An upscale recipe:
//! its job written with the textures its patterns name and each one's picture, those of an earlier start kept, a
//! changed file's made again, a format the decoder does not take left out, no job without a decoder; nothing used until
//! `done.json` says the job's key, then its images serving the mod, under the mod's own.

use std::cell::RefCell;
use std::collections::HashMap;

use super::*;
use crate::disk::MemDisk;
use content::assets::bntx;

/// The game's files and the renderer's decoder, stood in for; what was read, counted.
#[derive(Default)]
struct FakeGame {
    own: HashMap<String, Vec<u8>>,
    layer: HashMap<String, (String, Vec<u8>, u64)>,
    decoder: Option<bool>,
    heads: RefCell<Vec<(String, usize)>>,
    reads: RefCell<Vec<String>>,
    decodes: RefCell<usize>,
    build: String,
}

/// A game's title logo: `Logo_<language>_00`, and what it draws of the logo's shape, `Logo_<which>_<language>_00`.
fn logo_part<'a>(file: &str, name: &'a str) -> Option<(game_api::title_menu::LogoPart, &'a str)> {
    use game_api::title_menu::LogoPart;
    file.strip_prefix("UI/Layout2Archive/")?;
    let name = name.strip_prefix("Logo_")?.strip_suffix("_00")?;
    Some(name.rsplit_once('_').map_or((LogoPart::Logo, name), |(_, language)| (LogoPart::Mask, language)))
}

impl Game for FakeGame {
    fn title_logo(&self) -> Option<game_api::title_menu::LogoMatcher> {
        Some(logo_part)
    }

    fn texture_files(&self) -> Vec<(String, u64)> {
        let mut v: Vec<(String, u64)> = self.own.iter().map(|(k, b)| (k.clone(), b.len() as u64)).collect();
        v.sort();
        v
    }
    fn build(&self) -> String {
        self.build.clone()
    }
    fn head(&self, rel: &str, want: usize) -> Option<(Vec<u8>, u64)> {
        self.heads.borrow_mut().push((rel.to_owned(), want));
        let b = self.own.get(rel)?;
        Some((b[..want.min(b.len())].to_vec(), b.len() as u64))
    }
    fn served(&self, rel: &str) -> Option<Served> {
        if let Some((src, b, mtime)) = self.layer.get(rel) {
            return Some(Served { source: src.clone(), size: b.len() as u64, mtime: *mtime });
        }
        self.own.get(rel).map(|b| Served { source: format!("romfs:{rel}"), size: b.len() as u64, mtime: 0 })
    }
    fn read_served(&self, rel: &str) -> Option<Vec<u8>> {
        self.reads.borrow_mut().push(rel.to_owned());
        self.layer.get(rel).map(|l| l.1.clone()).or_else(|| self.own.get(rel).cloned())
    }
    fn decode(&self, format: u32, width: u32, height: u32, _gobs: u32, data: &[u8]) -> Decoded {
        *self.decodes.borrow_mut() += 1;
        match self.decoder {
            None => Decoded::NoDecoder,
            Some(_) if format == 0x0B02 => Decoded::NotTaken,
            Some(_) => Decoded::Done((0..width * height * 4).map(|i| data[i as usize % data.len()]).collect()),
        }
    }
}

fn tex(name: &str, w: u32, h: u32, seed: u8) -> Vec<u8> {
    let px: Vec<u8> = (0..w * h * 4).map(|i| (i as u8).wrapping_mul(seed)).collect();
    bntx::from_rgba(name, bntx::format::RGBA8_UNORM, [2, 3, 4, 5], &px, w, h).unwrap()
}

fn game() -> FakeGame {
    let mut g = FakeGame { decoder: Some(true), ..FakeGame::default() };
    g.own.insert("Tex/Grass_A_Alb/Grass_A_Alb.bntx.zs".into(), tex("Grass_A_Alb", 16, 16, 3));
    g.own.insert("Tex/Rock_B_Nrm/Rock_B_Nrm.bntx.zs".into(), tex("Rock_B_Nrm", 8, 8, 5));
    g.own.insert("UI/A.bntx.zs".into(), tex("Shared", 4, 4, 7));
    g.own.insert("UI/B.bntx.zs".into(), tex("Shared", 4, 4, 11));
    g
}

const CACHE: &str = "/g/modcache";

fn png_file() -> Vec<u8> {
    encode_rgba(2, 1, &[1, 2, 3, 4, 5, 6, 7, 8]).unwrap()
}

fn pack(disk: &MemDisk, id: &str, files: &[&str]) -> Pack {
    let root = PathBuf::from(format!("/m/{}", id.replace('/', "_")));
    disk.put(root.join("mod.toml"), "");
    for f in files {
        disk.put(root.join("textures").join(f), png_file());
    }
    Pack { id: id.into(), root }
}

fn lines(s: &State) -> String {
    s.log.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_pack_s_images_replace_the_textures_they_name() {
    let disk = MemDisk::new();
    let g = game();
    let a = pack(&disk, "a/one", &["Grass_A_Alb.png", "Shared.png", "Nothing.png", "notes.txt"]);
    let b =
        pack(&disk, "b/two", &["Tex/Grass_A_Alb/Grass_A_Alb/Grass_A_Alb.png", "ui/b/shared.png", "Rock_B_Nrm.ktx2"]);
    let s = start(&disk, &g, Path::new(CACHE), &[a, b], false);
    let log = lines(&s);
    assert!(log.contains("a texture pack is on for the first time: making the texture index"), "{log}");
    assert!(g.heads.borrow().iter().all(|(_, want)| *want == 16 << 10), "each file's header only");
    let index = disk.text(format!("{CACHE}/texture_index.txt")).unwrap();
    assert!(index.contains("UI/B.bntx.zs\tShared\tb01\t4\t4\t"), "{index}");
    assert!(log.contains("a/one: textures/Shared.png is not used: 2 of the game's files have a texture named Shared"));
    assert!(log.contains("a/one: textures/Nothing.png is not used: the game has no such texture"));
    assert!(log.contains("b/two's Tex/Grass_A_Alb/Grass_A_Alb.bntx.zs:Grass_A_Alb takes the place of a/one's"));
    assert!(log.contains("texture packs: a/one: 3 images, 1 name a texture of the game (the others are not used"));
    assert!(log.contains("texture packs: 3 textures replaced (0 known from the last start)"), "{log}");
    let by: HashMap<&str, &Replacement> = s.replacements.iter().map(|r| (r.label.as_str(), r)).collect();
    let grass = by["Tex/Grass_A_Alb/Grass_A_Alb.bntx.zs:Grass_A_Alb"];
    assert_eq!(grass.mod_id, "b/two", "the later pack wins");
    let file = &g.own["Tex/Grass_A_Alb/Grass_A_Alb.bntx.zs"];
    let data = rules::find(file, "Grass_A_Alb").unwrap();
    let data = data.bytes(file).unwrap();
    assert_eq!(
        (grass.hash, grass.signature, grass.size),
        (rules::full_hash(data), rules::signature(data), data.len() as u64)
    );
    assert!(by.contains_key("UI/B.bntx.zs:Shared"), "the long form, any case");
    // (the images: the PNG decoded, a broken KTX2 refused with its reason)
    let img = image(&disk, grass, 0).unwrap();
    assert_eq!((img.width, img.height, img.rgba), (2, 1, vec![1, 2, 3, 4, 5, 6, 7, 8]));
    let rock = by["Tex/Rock_B_Nrm/Rock_B_Nrm.bntx.zs:Rock_B_Nrm"];
    assert_eq!(image(&disk, rock, 0).unwrap_err(), "not a KTX2 file");

    // (a second start: the numbers from the cache, no game file read; the index as it was)
    let g2 = game();
    let again = start(&disk, &g2, Path::new(CACHE), &[pack(&disk, "a/one", &[]), pack(&disk, "b/two", &[])], false);
    assert!(lines(&again).contains("3 textures replaced (3 known from the last start)"), "{}", lines(&again));
    assert!(g2.reads.borrow().is_empty() && g2.heads.borrow().is_empty(), "nothing of the game read");
    assert_eq!(again.replacements, s.replacements);

    // (a mod's file in the game's place: read again, and only it)
    let mut g3 = game();
    g3.layer.insert("UI/B.bntx.zs".into(), ("/m/c/romfs/UI/B.bntx.zs".into(), tex("Shared", 4, 4, 13), 99));
    let third = start(&disk, &g3, Path::new(CACHE), &[pack(&disk, "a/one", &[]), pack(&disk, "b/two", &[])], false);
    assert_eq!(*g3.reads.borrow(), ["UI/B.bntx.zs"]);
    assert!(lines(&third).contains("(2 known from the last start)"));
    // (the RomFS's texture files changed: the index is made again)
    let mut g4 = game();
    g4.own.insert("Tex/New/New.bntx.zs".into(), tex("New", 4, 4, 1));
    let fourth = start(&disk, &g4, Path::new(CACHE), &[pack(&disk, "a/one", &[]), pack(&disk, "b/two", &[])], false);
    assert!(lines(&fourth).contains("the game's files changed: making the texture index"));
}

#[test]
fn a_game_update_that_keeps_the_files_sizes_makes_the_index_and_the_numbers_again() {
    let disk = MemDisk::new();
    let packs = || [pack(&disk, "a/one", &["Grass_A_Alb.png"])];
    start(&disk, &FakeGame { build: "0100aaaa".into(), ..game() }, Path::new(CACHE), &packs(), false);
    // (the update: the same files, each of the same size, of another build)
    let after = start(&disk, &FakeGame { build: "0100bbbb".into(), ..game() }, Path::new(CACHE), &packs(), false);
    let log = lines(&after);
    assert!(log.contains("the game's files changed: making the texture index"), "{log}");
    assert!(log.contains("1 textures replaced (0 known from the last start)"), "{log}");
}

#[test]
fn no_pack_reads_nothing_and_a_mod_without_textures_is_said() {
    let disk = MemDisk::new();
    let g = game();
    let s = start(&disk, &g, Path::new(CACHE), &[], false);
    assert!(s.replacements.is_empty() && s.log.is_empty(), "nothing done or said");
    assert!(g.heads.borrow().is_empty() && disk.get(format!("{CACHE}/texture_index.txt")).is_none(), "no index made");
    disk.put("/m/plain/mod.toml", "");
    let s = start(&disk, &g, Path::new(CACHE), &[Pack { id: "a/plain".into(), root: "/m/plain".into() }], false);
    assert!(lines(&s).contains("a/plain asks for gfx.textures but has no textures folder"));
    assert!(g.heads.borrow().is_empty());
    // (a recipe alone sizes a render target, and is no pack)
    disk.put("/m/recipe/recipe.json", r#"{ "renderTargets": { "sunShadow": 2 } }"#);
    let s = start(&disk, &g, Path::new(CACHE), &[Pack { id: "a/recipe".into(), root: "/m/recipe".into() }], false);
    assert_eq!(s.recipes.targets[recipe::SUN_SHADOW].as_ref().map(|t| t.level), Some(2));
    assert!(!lines(&s).contains("no textures folder"), "{}", lines(&s));
}

const UP: &str = r#"{ "upscale": { "model": { "url": "https://models.example.org/4x.onnx",
    "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", "format": "onnx" },
    "scale": 2, "textures": ["*_Alb", "*_Nrm", "Odd"] } }"#;

#[test]
fn an_upscale_recipe_writes_its_job_then_serves_its_runner_s_images() {
    let disk = MemDisk::new();
    let mut g = game();
    // (a texture whose format the decoder does not take)
    let mut odd = bntx::from_rgba("Odd", bntx::format::RGBA8_UNORM, [2, 3, 4, 5], &[0; 16], 2, 2).unwrap();
    let t = rules::find(&odd, "Odd").unwrap();
    let brti = odd.windows(4).position(|w| w == b"BRTI").unwrap();
    odd[brti + 0x1C..brti + 0x20].copy_from_slice(&0x0B02u32.to_le_bytes());
    assert_eq!(rules::find(&odd, "Odd").unwrap().size, t.size);
    g.own.insert("Tex/Odd/Odd.bntx.zs".into(), odd);
    let root = PathBuf::from("/m/up");
    disk.put(root.join("recipe.json"), UP);
    disk.put(root.join("textures/Rock_B_Nrm.png"), png_file());
    let mods = [Pack { id: "a/up".into(), root: root.clone() }];
    let s = start(&disk, &g, Path::new(CACHE), &mods, false);
    let log = lines(&s);
    assert!(log.contains("a/up's upscale is not made on this PC yet"), "{log}");
    assert_eq!(s.replacements.len(), 1, "the mod's own image alone, until the runner made its job");
    let job = s.jobs[0].clone();
    let key = job.recipe.key;
    let dir = format!("{CACHE}/upscale/a__up/{key:016x}");
    let out = write_job(&disk, &g, Path::new(CACHE), job.clone());
    let out: String = out.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>().join("\n");
    assert!(out.contains("its job is written for the launcher's runner"), "{out}");
    assert!(out.contains("1 textures are left out: a format the decoder does not take"), "{out}");
    let j = content::json::parse(&disk.get(format!("{dir}/job.json")).unwrap()).unwrap();
    let names: Vec<&str> = j
        .get("textures")
        .and_then(content::json::Json::as_array)
        .unwrap()
        .iter()
        .filter_map(|t| t.get("name").and_then(content::json::Json::as_str))
        .collect();
    assert_eq!(names, ["Grass_A_Alb", "Rock_B_Nrm"]);
    let pic = disk.get(format!("{dir}/in/Tex/Grass_A_Alb/Grass_A_Alb/Grass_A_Alb.png")).unwrap();
    let pic = png::decode_rgba(&pic, 0).unwrap();
    assert_eq!((pic.width, pic.height), (16, 16), "level 0 as the decoder made it, a PNG");
    let decodes = *g.decodes.borrow();
    assert_eq!(decodes, 3);
    // (the next start: the pictures kept, the untaken one not read again)
    write_job(&disk, &g, Path::new(CACHE), job.clone());
    assert_eq!(*g.decodes.borrow(), decodes, "nothing decoded again");
    // (a picture taken away is made again; with no decoder, no job)
    let gone = format!("{dir}/in/Tex/Grass_A_Alb/Grass_A_Alb/Grass_A_Alb.png");
    disk.remove_file(Path::new(&gone));
    let no = FakeGame { decoder: None, ..game() };
    let said = write_job(&disk, &no, Path::new(CACHE), job.clone());
    assert!(said.iter().any(|(_, l)| l.contains("the renderer's texture decoder is not there")));
    write_job(&disk, &g, Path::new(CACHE), job);
    assert!(disk.get(&gone).is_some(), "made again");

    // (another job's done.json: not used; this job's: its images serve the mod, under its own)
    disk.put(format!("{dir}/textures/Tex/Rock_B_Nrm/Rock_B_Nrm/Rock_B_Nrm.png"), png_file());
    disk.put(format!("{dir}/textures/Tex/Grass_A_Alb/Grass_A_Alb/Grass_A_Alb.png"), png_file());
    disk.put(format!("{dir}/done.json"), "{ \"key\": \"0000000000000001\" }");
    assert_eq!(start(&disk, &g, Path::new(CACHE), &mods, false).replacements.len(), 1);
    disk.put(format!("{dir}/done.json"), format!("{{ \"key\": \"{key:016x}\" }}"));
    let s = start(&disk, &g, Path::new(CACHE), &mods, false);
    assert!(
        lines(&s).contains(&format!("a/up's upscale (job {key:016x}): 2 images, 2 name a texture")),
        "{}",
        lines(&s)
    );
    assert!(s.jobs.is_empty(), "a done job is not written again");
    let rock = s.replacements.iter().find(|r| r.label.ends_with(":Rock_B_Nrm")).unwrap();
    assert_eq!(rock.image, root.join("textures/Rock_B_Nrm.png"), "the mod's own image over the runner's");
    let grass = s.replacements.iter().find(|r| r.label.ends_with(":Grass_A_Alb")).unwrap();
    assert!(grass.image.starts_with(&dir), "the runner's image");
}

#[test]
fn a_logo_is_padded_to_the_textures_shape_never_stretched() {
    let _alone = title_look_alone();
    let png = content::assets::png::encode_rgba(4, 2, &[255; 4 * 2 * 4]).expect("a PNG");
    let r = Replacement {
        hash: 1,
        signature: 1,
        size: 1,
        image: PathBuf::new(),
        label: "Title:Logo_USEU_00".into(),
        mod_id: "the title screen".into(),
        stamp: (0, 0),
        live: Some(Live::Logo),
        width: 4,
        height: 4,
    };
    assert!(live_image(&r, 0).is_none(), "none set: the game's own");
    assert_eq!(title_logo_stamp(), 0, "none set: no stamp, the live ones left out");
    assert!(set_title_logo(Some(png.clone())));
    let stamp = title_logo_stamp();
    assert!(!set_title_logo(Some(png)), "the same again: no change");
    assert!(stamp != 0 && title_logo_stamp() == stamp);
    let img = live_image(&r, 0).unwrap().unwrap();
    assert_eq!((img.width, img.height), (4, 4), "the texture's square shape, at the image's own width");
    assert_eq!(img.rgba[3], 0, "the top row: padding");
    assert_eq!(img.rgba[4 * 4 + 3], 255, "the image in the middle rows");
    let mask = Replacement { live: Some(Live::Mask), ..r.clone() };
    assert_eq!(
        live_image(&mask, 0).unwrap().unwrap().rgba,
        vec![0; 4],
        "what the game draws of its logo's shape is blank while a logo shows"
    );
    assert!(live_image(&Replacement { live: None, ..r.clone() }, 0).is_none(), "a pack's is not live");
    // (a PNG whose header is good and its data cut off: the game's logo is drawn, so what goes with it is too)
    let cut = content::assets::png::encode_rgba(64, 64, &[7; 64 * 64 * 4]).expect("a PNG");
    let cut = cut[..cut.len() - 24].to_vec();
    assert!(content::assets::png::header(&cut, 4096).is_ok());
    assert!(set_title_logo(Some(cut)));
    assert!(live_image(&r, 0).unwrap().is_err(), "said once, for the logo");
    assert!(live_image(&mask, 0).is_none(), "the game's glow");
    set_title_logo(None);
    assert_eq!(title_logo_stamp(), 0);
}

/// A language is the mod's logo's whole or a pack's whole: with one of its textures replaced by a pack (its logo in
/// either layout, or a glow), none of the others is live.
#[test]
fn the_logos_textures_are_live_a_language_at_a_time_but_those_a_pack_has() {
    let _alone = title_look_alone();
    let disk = MemDisk::new();
    let mut g = game();
    let file = |layout: &str, part: &str| format!("UI/Layout2Archive/{layout}.{part}.bntx.zs");
    let mut seed = 1;
    for lang in ["USEU", "JPja", "KRko", "CNzh"] {
        for (layout, name) in [
            ("Title", format!("Logo_{lang}_00")),
            ("Common", format!("Logo_{lang}_00")),
            ("Title", format!("Logo_GlowL_{lang}_00")),
            ("Title", format!("Logo_GlowS_{lang}_00")),
            ("Title", format!("Logo_Text_{lang}_00")),
            ("Common", format!("Logo_Text_{lang}_00")),
            ("Common", format!("Logo_Text_Glow_{lang}_00")),
            ("Title", format!("Logo_Effect_{lang}_00")),
        ] {
            seed += 2;
            g.own.insert(file(layout, &name), tex(&name, 8, 4, seed));
        }
    }
    let start = |packs: &[Pack], asked: bool| start(&disk, &g, Path::new(CACHE), packs, asked);
    let live = |s: &State| {
        let mut l: Vec<(String, Live)> =
            s.replacements.iter().filter_map(|r| Some((r.label.rsplit(':').next()?.to_owned(), r.live?))).collect();
        l.sort_by(|a, b| a.0.cmp(&b.0));
        l
    };
    let whole = |lang: &str| {
        vec![
            (format!("Logo_Effect_{lang}_00"), Live::Mask),
            (format!("Logo_GlowL_{lang}_00"), Live::Mask),
            (format!("Logo_GlowS_{lang}_00"), Live::Mask),
            (format!("Logo_Text_Glow_{lang}_00"), Live::Mask),
            (format!("Logo_Text_{lang}_00"), Live::Mask),
            (format!("Logo_Text_{lang}_00"), Live::Mask),
            (format!("Logo_{lang}_00"), Live::Logo),
            (format!("Logo_{lang}_00"), Live::Logo),
        ]
    };

    let s = start(&[], false);
    assert!(s.replacements.is_empty() && !title_logo_swappable(), "not asked for");
    let s = start(&[], true);
    assert_eq!(live(&s).len(), 32, "{}", lines(&s));
    assert!(title_logo_swappable());

    // (one pack for each way to have a language; both layouts have the logo, so its image names the file)
    let image = |layout: &str, lang: &str| format!("UI/Layout2Archive/{layout}.Logo_{lang}_00/Logo_{lang}_00.png");
    let packs = [
        pack(&disk, "a/title", &[&image("Title", "JPja")]),
        pack(&disk, "a/common", &[&image("Common", "KRko")]),
        pack(&disk, "a/glow", &["Logo_GlowS_CNzh_00.png"]),
    ];
    let s = start(&packs, true);
    assert_eq!(live(&s), whole("USEU"), "{}", lines(&s));
    assert_eq!(s.replacements.iter().filter(|r| r.live.is_none()).count(), 3, "the packs' own: {}", lines(&s));
    assert!(lines(&s).contains("a texture pack has the logo of CNzh, JPja, KRko"), "{}", lines(&s));
    assert!(title_logo_swappable());

    // (a reload with every language a pack's: nothing left to swap)
    let every = ["USEU", "JPja", "KRko", "CNzh"].map(|lang| image("Title", lang));
    let all = [pack(&disk, "a/all", &every.each_ref().map(String::as_str))];
    let s = start(&all, true);
    assert!(live(&s).is_empty() && !title_logo_swappable(), "{}", lines(&s));
}
