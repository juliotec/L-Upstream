//! The mods' ExeFS patches switched at a start without a build (the Modding API spec's 8.4, "switching does not need
//! a build"): which mods' patches the build takes behind a switch, and the table the game sets them from
//! (`exefs_switch.txt` in the game folder, read by `api::loader::switch` at the game's start).
//!
//! A patch file is written into main before the lift. A mod behind a switch is taken whether it is on or off: the
//! image holds its bytes as with every switch on, and the table lists for every byte a switch writes first the game's
//! own byte and then each switched mod's, in the list's order. The game, before any of its code runs, writes the bytes
//! of the mods that are on at that start and the game's own for the others, and sets each switch's byte
//! (`hos_patch_on[n]`).
//!
//! - A mod whose patches write only main's **data** can change a function through the entries of its jump table.
//! - A mod whose patches write **code**: the lift translates each function such a switch changes once for every
//!   state of its switches, and the function tests their bytes at its entry and tail calls the version for theirs
//!   (the lift's `switch` and `whole::switches`). So a switch flipped needs only a restart. Each costs the build the
//!   functions it changes once more (twice for a function two switches change, and so on), so at most
//!   [`CODE_SWITCH_MAX`] mods with code are switches, the first in the list.
//!
//! What is not a switch, and built in as before (on: applied; off: left out until a build): a mod with code past
//! [`CODE_SWITCH_MAX`]; a mod with a code module (`exefs/subsdk*`: the module is taken only while its mod is on, and
//! its patches call into it); a mod that writes one of main's import stubs (the lift sees a call of a stub as a call
//! of its target, found with the image as every switch has it); and a mod whose bytes another mod that is no switch
//! writes too (its byte's place in the order would be the build's). Mods whose patch files write different values
//! at a shared byte also take a build to switch. At most [`SWITCH_MAX`] switches.
//!
//! **A mod with an `[exefs.choice]`** (`code_mods::Choice`: a setting that chooses which folder of its `exefs/` is
//! applied) is a switch for the patches directly in its `exefs/` and one more for each option's, each counted among the
//! [`CODE_SWITCH_MAX`]. At most one option is on at a start, so they may write the same bytes, and the image, which can't
//! hold them all, has the last one's: the others are left [aside](PatchFile::aside), in the table alone, and the lift
//! makes no version with two of them on. Such a mod is all switches or none: where it can't be, the option its setting
//! names at the build is built in ([`PatchFile::chosen`]) and the mods' stamp holds which (`mods_stamp::Entry::option`),
//! so changing it takes a build.

use crate::nso::Nso;
use crate::patches::{Kind, PatchFile};
use std::collections::{BTreeMap, BTreeSet};

/// The table's name, in the game folder.
pub const FILE: &str = "exefs_switch.txt";
/// The most switches (`api::loader::switch::SWITCH_MAX`).
pub const SWITCH_MAX: usize = 254;
/// The most bytes the table lists (a data mod writes a few: past this, no mod is a switch).
pub const WRITES_MAX: usize = 1 << 20;

/// The most mods with code that are switches (each one's functions are translated once more for each of its states).
pub const CODE_SWITCH_MAX: usize = 8;

/// The files of mod `m`.
fn of<'a>(files: &'a [PatchFile], m: &'a str) -> impl Iterator<Item = &'a PatchFile> + 'a {
    files.iter().filter(move |f| f.mod_name == m)
}

/// The switches mod `m`'s files need: one for its own, and one for each of its options with something to apply.
fn keys<'a>(files: &'a [PatchFile], m: &'a str) -> Vec<Option<&'a str>> {
    let mut out: Vec<Option<&str>> = Vec::new();
    for f in of(files, m).filter(|f| f.kind.applies()) {
        if !out.contains(&f.option()) {
            out.push(f.option());
        }
    }
    out
}

/// The patch mods in profile order, each once.
fn mod_names(files: &[PatchFile]) -> impl Iterator<Item = &str> {
    let mut seen = BTreeSet::new();
    files.iter().map(|f| f.mod_name.as_str()).filter(move |&m| seen.insert(m))
}

/// Whether the four words at `at` in main's image are an import stub (adrp x16 / ldr x17, [x16, #off] / add x16, x16,
/// #off / br x17: cfg's PLT stub).
fn stub_at(main: &Nso, at: u64) -> bool {
    let word = |k: u64| -> Option<u32> {
        let o = usize::try_from(at.checked_add(4 * k)?).ok()?;
        Some(u32::from_le_bytes(main.image.get(o..o.checked_add(4)?)?.try_into().ok()?))
    };
    let (Some(w0), Some(w1), Some(w2), Some(w3)) = (word(0), word(1), word(2), word(3)) else { return false };
    w0 & 0x9f00_001f == 0x9000_0010
        && w1 & 0xffc0_03ff == 0xf940_0211
        && w2 & 0xffc0_03ff == 0x9100_0210
        && w3 == 0xd61f_0220
}

/// Whether mod `m`'s files write a word of one of main's import stubs (as the game ships it).
fn writes_stub(main: &Nso, files: &[PatchFile], m: &str) -> bool {
    of(files, m).filter(|f| f.kind.applies()).flat_map(|f| &f.writes).any(|&(off, _)| {
        let word = off & !3;
        (0..4u64).any(|k| word.checked_sub(4 * k).is_some_and(|at| stub_at(main, at)))
    })
}

/// Each mod with patches made a switch or not: a switch's files get its number ([`PatchFile::switch`]) and are applied
/// whether it is on or off; a mod that is off and is no switch has its files left out as before (kind `off`). `files`
/// are [`crate::patches::collect`]'s, every file classified, its mod on or off; `with_modules`, the mods with a code
/// module ([`crate::modules::mods_with_modules`]); `overlapping`, those that write a disputed byte. How many switches
/// there are.
pub fn plan(
    main: &Nso,
    files: &mut [PatchFile],
    with_modules: &BTreeSet<String>,
    overlapping: &BTreeSet<String>,
) -> usize {
    let mut code_switches = 0usize;
    let mut candidate: BTreeSet<String> = BTreeSet::new();
    for m in mod_names(files) {
        let code: usize =
            keys(files, m).iter().filter(|k| of(files, m).any(|f| f.option() == **k && f.kind == Kind::Code)).count();
        if overlapping.contains(m) || !of(files, m).any(|f| f.kind.applies()) {
            continue;
        }
        if code > 0
            && (code_switches + code > CODE_SWITCH_MAX || with_modules.contains(m) || writes_stub(main, files, m))
        {
            continue;
        }
        code_switches += code;
        candidate.insert(m.to_owned());
    }
    number(files, candidate)
}

/// Fix the named mods at their profile state after the lift found an unsafe version. Keep the remaining switches in
/// list order, excluding any that now share a byte with a fixed patch that is on.
pub fn fix(files: &mut [PatchFile], fixed: &BTreeSet<String>) {
    let candidates = files
        .iter()
        .filter(|f| f.switch.is_some() && !fixed.contains(&f.mod_name))
        .map(|f| f.mod_name.clone())
        .collect();
    number(files, candidates);
}

fn number(files: &mut [PatchFile], mut candidate: BTreeSet<String>) -> usize {
    let mods: Vec<&str> = mod_names(files).collect();
    // (the bytes the mods that are no switch write: a switch must not share one; a mod left out for that is one more
    // such mod, so until none is)
    let mut numbers: BTreeMap<(String, Option<String>), u8>;
    loop {
        let fixed: BTreeSet<u64> = files
            .iter()
            .filter(|f| f.on && f.kind.applies() && f.chosen && !candidate.contains(&f.mod_name))
            .flat_map(|f| f.writes.iter().map(|w| w.0))
            .collect();
        numbers = BTreeMap::new();
        let mut listed = 0usize;
        let mut dropped = Vec::new();
        for m in mods.iter().filter(|m| candidate.contains(**m)) {
            let bytes: usize = of(files, m).filter(|f| f.kind.applies()).map(|f| f.writes.len()).sum();
            let shares =
                of(files, m).filter(|f| f.kind.applies()).any(|f| f.writes.iter().any(|w| fixed.contains(&w.0)));
            let own = keys(files, m);
            if shares || numbers.len() + own.len() > SWITCH_MAX || listed + bytes > WRITES_MAX {
                dropped.push((*m).to_string());
                continue;
            }
            listed += bytes;
            for k in own {
                numbers.insert(((*m).to_string(), k.map(str::to_owned)), numbers.len() as u8);
            }
        }
        if dropped.is_empty() {
            break;
        }
        for m in dropped {
            candidate.remove(&m);
        }
    }
    // (the option of each mod the image holds: its last)
    let mut last: BTreeMap<&str, u8> = BTreeMap::new();
    for ((m, _), &n) in numbers.iter().filter(|((_, option), _)| option.is_some()) {
        last.entry(m).and_modify(|l| *l = n.max(*l)).or_insert(n);
    }
    for f in files.iter_mut() {
        f.switch = None;
        f.aside = false;
        match numbers.get(&(f.mod_name.clone(), f.option().map(str::to_owned))) {
            Some(&n) if f.kind.applies() => {
                f.switch = Some(n);
                f.aside = f.option().is_some() && last.get(f.mod_name.as_str()) != Some(&n);
            }
            Some(_) => {}
            // (one of a switched mod's options with nothing to apply keeps what is said of it)
            None if candidate.contains(&f.mod_name) => {}
            None if !f.on || !f.chosen => {
                f.kind = Kind::Off;
                f.note.clear();
                f.writes.clear();
            }
            None => {}
        }
    }
    numbers.len()
}

/// The switch table (`exefs_switch.txt`): a line a switch (`switch`, its number, its mod, and for an option of the mod's
/// `[exefs.choice]` its folder), then a line a byte
/// (`write`, its offset from main's start in hex, the byte in hex, and `game` for the game's own or the switch's
/// number): for every byte a switch writes, the game's own first, then each switch's in the list's order. `None` when
/// no mod is a switch.
pub fn table_text(main: &Nso, files: &[PatchFile]) -> Option<String> {
    let switched: Vec<&PatchFile> = files.iter().filter(|f| f.switch.is_some()).collect();
    if switched.is_empty() {
        return None;
    }
    let mut rows = String::new();
    let mut said = BTreeSet::new();
    for f in &switched {
        let n = f.switch.unwrap_or_default();
        if said.insert(n) {
            let option = f.option().map(|o| format!("\t{o}")).unwrap_or_default();
            rows.push_str(&format!("switch\t{n}\t{}{option}\n", f.mod_name.replace(['\t', '\r', '\n'], " ")));
        }
    }
    let mut places: BTreeMap<u64, Vec<(u8, u8)>> = BTreeMap::new();
    for f in &switched {
        for &(off, b) in &f.writes {
            places.entry(off).or_default().push((b, f.switch.unwrap_or_default()));
        }
    }
    let writes = places.len() + places.values().map(Vec::len).sum::<usize>();
    let mut out = format!("# exefs_switch.txt 2 {} {writes}\n", said.len());
    out.push_str(&rows);
    for (off, writers) in places {
        let game = main.image.get(off as usize).copied().unwrap_or_default();
        out.push_str(&format!("write\t{off:x}\t{game:02x}\tgame\n"));
        for (b, n) in writers {
            out.push_str(&format!("write\t{off:x}\t{b:02x}\t{n}\n"));
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(m: &str, kind: Kind, on: bool, writes: &[(u64, u8)]) -> PatchFile {
        PatchFile {
            mod_name: m.into(),
            file: format!("{m}.ips"),
            hash: "0".into(),
            kind,
            note: String::new(),
            on,
            writes: writes.to_vec(),
            records: Vec::new(),
            switch: None,
            aside: false,
            chosen: true,
        }
    }

    #[test]
    fn fixing_a_switch_keeps_the_profile_bytes_and_updates_both_lists() {
        for on in [true, false] {
            let mut main = Nso::parse("main".into(), &crate::nso::tests::synthetic(0xe0, false)).unwrap();
            let plain = main.image.clone();
            let mut files = vec![
                file("guard", Kind::Code, on, &[(0x40, 7), (0x330, 4)]),
                file("overlap", Kind::Data, true, &[(0x330, 9)]),
                file("safe", Kind::Data, false, &[(0x331, 2)]),
            ];
            assert_eq!(plan(&main, &mut files, &BTreeSet::new(), &BTreeSet::new()), 3);
            fix(&mut files, &BTreeSet::from(["guard".into()]));
            assert_eq!(files[0].switch, None, "the whole mod is fixed");
            let table = table_text(&main, &files).unwrap();
            let switches = table.lines().filter(|l| l.starts_with("switch\t")).count();
            let writes = table.lines().filter(|l| l.starts_with("write\t")).count();
            assert_eq!(table.lines().next().unwrap(), format!("# exefs_switch.txt 2 {switches} {writes}"));
            assert!(!table.contains("guard") && table.contains("safe"));
            assert_eq!(table.contains("overlap"), !on, "a fixed writer shares no byte with a switch");
            let list = crate::patches::list_text(&files);
            assert_eq!(list.contains("guard\t"), on);
            assert!(!list.lines().any(|l| l.starts_with("guard\t") && l.contains("switch ")));
            crate::patches::apply(&mut main, &files).unwrap();
            assert_eq!(main.image[0x40], if on { 7 } else { plain[0x40] });
            assert_eq!(main.image[0x330], 9, "the later writer wins");
            if !on {
                assert!(table.contains(&format!("write\t330\t{:02x}\tgame", plain[0x330])));
            }
        }
    }

    /// A file of an option's folder, the option chosen or not.
    fn option(m: &str, folder: &str, chosen: bool, kind: Kind, writes: &[(u64, u8)]) -> PatchFile {
        PatchFile { file: format!("{folder}/a.ips"), chosen, ..file(m, kind, true, writes) }
    }

    #[test]
    fn each_option_is_a_switch_and_the_image_holds_the_last() {
        let main = Nso::parse("main".into(), &crate::nso::tests::synthetic(0xe0, false)).unwrap();
        let mut files = vec![
            file("fly", Kind::Data, true, &[(0x330, 1), (0x331, 1)]),
            option("fly", "bird", true, Kind::Code, &[(0x40, 2), (0x330, 2)]),
            option("fly", "z", false, Kind::Code, &[(0x40, 3)]),
            file("next", Kind::Code, true, &[(0x44, 4)]),
        ];
        assert_eq!(plan(&main, &mut files, &BTreeSet::new(), &BTreeSet::new()), 4);
        let got: Vec<(Option<u8>, bool)> = files.iter().map(|f| (f.switch, f.aside)).collect();
        assert_eq!(got, [(Some(0), false), (Some(1), true), (Some(2), false), (Some(3), false)]);
        let table = table_text(&main, &files).unwrap();
        let rows: Vec<&str> = table.lines().filter(|l| l.starts_with("switch\t")).collect();
        assert_eq!(rows, ["switch\t0\tfly", "switch\t1\tfly\tbird", "switch\t2\tfly\tz", "switch\t3\tnext"]);
        let mut image = main.clone();
        crate::patches::apply(&mut image, &files).unwrap();
        assert_eq!((image.image[0x40], image.image[0x330]), (3, 1), "z alone, not bird beside it");
        // (a version the lift refuses: the chosen option is built in, with the mod's own files under it)
        fix(&mut files, &BTreeSet::from(["fly".into()]));
        assert_eq!(files.iter().map(|f| f.switch).collect::<Vec<_>>(), [None, None, None, Some(0)]);
        assert_eq!(files[2].kind, Kind::Off);
        let mut image = main.clone();
        crate::patches::apply(&mut image, &files).unwrap();
        assert_eq!((image.image[0x40], image.image[0x330], image.image[0x331]), (2, 2, 1), "the option's byte wins");
    }

    #[test]
    fn options_that_do_not_all_fit_have_the_chosen_one_built_in() {
        let main = Nso::parse("main".into(), &crate::nso::tests::synthetic(0xe0, false)).unwrap();
        let mods = |n: usize, kind: Kind| -> Vec<PatchFile> {
            let at = if kind == Kind::Code { 0x40 } else { 0x330 };
            (0..n).map(|i| option("many", &format!("o{i}"), i == 1, kind, &[(at, i as u8 + 1)])).collect()
        };
        let none = BTreeSet::new();
        let mut files = mods(CODE_SWITCH_MAX + 1, Kind::Code);
        files.push(file("one", Kind::Code, true, &[(0x44, 4)]));
        assert_eq!(plan(&main, &mut files, &none, &none), 1, "the eight are left to the mods after it");
        let built: Vec<&str> = files.iter().filter(|f| f.takes()).map(|f| f.file.as_str()).collect();
        assert_eq!(built, ["o1/a.ips", "one.ips"]);
        let mut files = mods(CODE_SWITCH_MAX + 1, Kind::Data);
        assert_eq!(plan(&main, &mut files, &none, &none), CODE_SWITCH_MAX + 1, "options of data are free of the eight");
        // (a byte a mod that is no switch writes, a code module: the same)
        let mut files = mods(2, Kind::Code);
        assert_eq!(plan(&main, &mut files, &BTreeSet::from(["many".into()]), &none), 0);
        assert_eq!(files.iter().map(|f| f.kind).collect::<Vec<_>>(), [Kind::Off, Kind::Code]);
    }

    #[test]
    fn mods_of_data_or_code_are_switches_but_those_the_build_must_fix() {
        let mut n = Nso::parse("main".into(), &crate::nso::tests::synthetic(0xe0, false)).unwrap();
        // (an import stub at 0x60: adrp x16 / ldr x17, [x16] / add x16, x16 / br x17)
        for (k, w) in [0x9000_0010u32, 0xf940_0211, 0x9100_0210, 0xd61f_0220].into_iter().enumerate() {
            n.image[0x60 + 4 * k..0x64 + 4 * k].copy_from_slice(&w.to_le_bytes());
        }
        let mut files = vec![
            file("data", Kind::Data, false, &[(0x330, 7)]),
            file("code", Kind::Code, false, &[(0x48, 0)]),
            file("both", Kind::Data, true, &[(0x331, 1)]),
            file("both", Kind::Code, true, &[(0x44, 1)]),
            file("shares", Kind::Data, true, &[(0x332, 2)]),
            file("module", Kind::Code, true, &[(0x40, 1), (0x332, 3)]),
            file("stub", Kind::Code, false, &[(0x6c, 0)]),
            file("later", Kind::Data, true, &[(0x330, 9)]),
        ];
        for i in 0..CODE_SWITCH_MAX {
            files.push(file(&format!("c{i}"), Kind::Code, false, &[(0x100 + 4 * i as u64, 0)]));
        }
        let with_modules = BTreeSet::from(["module".to_string()]);
        let count = plan(&n, &mut files, &with_modules, &BTreeSet::new());
        assert_eq!(count, 2 + CODE_SWITCH_MAX, "data, later and eight with code");
        let got: Vec<(&str, Kind, Option<u8>)> =
            files.iter().take(8).map(|f| (f.mod_name.as_str(), f.kind, f.switch)).collect();
        assert_eq!(
            got,
            [
                ("data", Kind::Data, Some(0)),
                ("code", Kind::Code, Some(1)),
                ("both", Kind::Data, Some(2)),
                ("both", Kind::Code, Some(2)),
                ("shares", Kind::Data, None),
                ("module", Kind::Code, None),
                ("stub", Kind::Off, None),
                ("later", Kind::Data, Some(3)),
            ],
            "a mod with a code module, or one writing an import stub, is built as before; a mod sharing a byte with \
             one that is no switch too"
        );
        let past: Vec<(Kind, Option<u8>)> = files[8..].iter().map(|f| (f.kind, f.switch)).collect();
        assert!(past[..CODE_SWITCH_MAX - 2].iter().all(|&(k, s)| k == Kind::Code && s.is_some()));
        assert_eq!(past[CODE_SWITCH_MAX - 2..], [(Kind::Off, None), (Kind::Off, None)], "past the code switches' most");
        let t = table_text(&n, &files).unwrap();
        let lines: Vec<&str> = t.lines().skip(1).collect();
        assert_eq!(&lines[..4], ["switch\t0\tdata", "switch\t1\tcode", "switch\t2\tboth", "switch\t3\tlater"]);
        let game = n.image[0x330];
        let at330: Vec<&str> = lines.iter().copied().filter(|l| l.starts_with("write\t330\t")).collect();
        assert_eq!(
            at330,
            [format!("write\t330\t{game:02x}\tgame"), "write\t330\t07\t0".into(), "write\t330\t09\t3".into()]
        );
        assert_eq!(table_text(&n, &files[4..7]), None);
    }
}
