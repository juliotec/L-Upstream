//! The mods' ExeFS patches against the game's hook sites: a patch file that would stop one resolving is refused,
//! naming the site (docs/dev/reference/hooks.md). Here, over game-files' patches and the sites' tables, so neither of
//! those crates depends on the other.

use build_core::report::Reporter;
use build_core::{Error, GoneSite, Result};
use game_files::nso::Nso;
use game_files::patches::{Kind, PatchFile};
use std::collections::BTreeMap;

/// A site placed in main's shipped code: the site, its code site, its signature's word index (none for a site in
/// another's function), its function's entry (word index), and the words it needs ([`needs`]).
type Placed<'a> = (&'a sites::Site, &'a sites::CodeSite, Option<usize>, i64, BTreeMap<i64, Need>);

/// How a word a site needs may change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Need {
    /// Not at all.
    Exact,
    /// Only in the bits its signature word ignores.
    Masked(sites::MaskedWord),
}

/// Any call (`bl`), as a signature word reads it.
const ANY_CALL: sites::MaskedWord = sites::MaskedWord { value: 0x9400_0000, mask: 0xfc00_0000 };

/// The words a site needs, by word index: its signature's and its guards' as their words read them (a change to a
/// bit a signature word ignores leaves the site found), the word it is hooked at, and a jump's target. The word it is
/// hooked at is needed as it is, but for one case: a call its signature takes with any target, where the site either
/// lets it run (`before`) or skips that call alone (a `jump` to the next instruction). Whichever function the call
/// reaches, the site then runs or skips it whole, so a mod may point it at its own. Any other instruction a site is
/// placed at stays: a site that replaces it, narrows its branch or runs after its call reads it, and a jump site's
/// branch pointed elsewhere would be passed by the site's jump to its own place. `entry`: its function's entry, a word
/// index; `at`: its signature's first word, when found by one.
fn needs(c: &sites::CodeSite, at: Option<usize>, entry: i64) -> BTreeMap<i64, Need> {
    let mut out = BTreeMap::new();
    let mut masked = |start: i64, sig: &sites::Signature| {
        for (j, m) in sig.words().iter().enumerate() {
            out.insert(start + j as i64, Need::Masked(*m));
        }
    };
    if let (Some(at), Some(sig)) = (at, &c.signature) {
        masked(at as i64, sig);
    }
    for g in &c.guards {
        masked(entry + (g.offset / 4) as i64, &g.signature);
    }
    if let Some(off) = c.offset {
        let k = entry + if c.form.at_offset() { (off / 4) as i64 } else { 0 };
        let runs_or_skips_it = match c.form {
            sites::Form::Before => true,
            sites::Form::Jump => c.to == Some(off + 4),
            _ => false,
        };
        if !(runs_or_skips_it && out.get(&k) == Some(&Need::Masked(ANY_CALL))) {
            out.insert(k, Need::Exact);
        }
    }
    if c.form == sites::Form::Jump
        && let Some(to) = c.to
    {
        out.insert(entry + (to / 4) as i64, Need::Exact);
    }
    out
}

/// The words of `need` that `new` (the changed words, by word index) changes as the site cannot have them, each with
/// the bits of it the site reads.
fn stopped(need: &BTreeMap<i64, Need>, new: &BTreeMap<i64, u32>) -> impl Iterator<Item = (i64, u32)> {
    need.iter().filter_map(|(&k, n)| {
        let &w = new.get(&k)?;
        match n {
            Need::Exact => Some((k, u32::MAX)),
            Need::Masked(m) => (!m.matches(w)).then_some((k, m.mask)),
        }
    })
}

/// What one record does to the sites it stops: the first place it changes in a site's function (its address, the offset
/// in it), or none where it makes the site's signature match a second place; and the sites, by that.
type Stops<'a> = BTreeMap<Option<(u64, i64)>, Vec<&'a str>>;

/// The most clashing records a refused file's note names (the Mods tab shows it): it counts the others, and the build
/// log names every one.
const NOTE_RECORDS: usize = 3;

/// A refused file's note and its build log lines, a line a record. `clashes`: by record, its offset in main and size.
fn told(clashes: &BTreeMap<(u64, u64), Stops>) -> (String, Vec<String>) {
    // (the sites one place is of share it, as actors.update's: the note names the first)
    let first = |sites: &[&str]| match sites {
        [one] => (*one).to_owned(),
        [one, more @ ..] => format!("{one} and {} more", more.len()),
        [] => String::new(),
    };
    let every = |sites: &[&str]| sites.join(", ");
    let line = |(&(at, size), stops): (&(u64, u64), &Stops), sites: &dyn Fn(&[&str]) -> String| {
        let does: Vec<String> = stops
            .iter()
            .map(|(place, names)| match place {
                Some((function, off)) => format!("changes f_{function:x}+{off:#x} ({})", sites(names)),
                None => format!("matches a site's signature a second time ({})", sites(names)),
            })
            .collect();
        format!("main+{at:#x} ({size} byte{}) {}", if size == 1 { "" } else { "s" }, does.join(", "))
    };
    let mut named: Vec<String> = clashes.iter().take(NOTE_RECORDS).map(|c| line(c, &first)).collect();
    if clashes.len() > NOTE_RECORDS {
        named.push(format!("{} more in the build log", clashes.len() - NOTE_RECORDS));
    }
    let note = format!("it would stop the game's hook sites: {} (docs/dev/reference/hooks.md)", named.join("; "));
    (note, clashes.iter().map(|c| line(c, &every)).collect())
}

/// A code or data file that changes the code a hook site is found by or hooked at, or makes its signature match a
/// second place, is refused, its note naming its records that do and a site each stops, `log` all of them: the site is the
/// engine's, and without this the lift would stop. Each file is checked on its own against main as it ships. Returns the
/// refused files' indexes.
pub fn refuse(
    main: &Nso,
    tables: &sites::Tables,
    files: &mut [PatchFile],
    log: &mut dyn FnMut(String),
) -> Result<Vec<usize>> {
    let host = tables.host().map_err(|e| Error::format("hooks", e.to_string()))?;
    let Some(loaded) =
        sites::load(tables, &main.build_id, host.as_ref()).map_err(|e| Error::format("hooks", e.to_string()))?
    else {
        return Ok(Vec::new());
    };
    let sites = loaded.sites;
    let text_end = (main.segments[0].offset + main.segments[0].size) as usize;
    let words: Vec<u32> = main.image[..text_end.min(main.image.len())]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect();
    let n = words.len();
    let code: Vec<(&sites::Site, &sites::CodeSite)> = sites.iter().filter_map(|s| s.code().map(|c| (s, c))).collect();
    // (site, signature at (word index), entry, the words it needs as they are)
    let mut placed: Vec<Placed> = Vec::new();
    let mut entries = BTreeMap::new();
    for &(s, c) in &code {
        let Some(sig) = &c.signature else { continue };
        let hits = sig.find(&words, 0, 2);
        if hits.len() == 1 {
            let at = (hits[0] / 4) as usize;
            let entry = at as i64 - c.signature_offset / 4;
            entries.insert(s.name.clone(), entry);
            placed.push((s, c, Some(at), entry, needs(c, Some(at), entry)));
        }
    }
    for &(s, c) in &code {
        if let Some(inside) = &c.inside
            && let Some(&e) = entries.get(inside)
        {
            placed.push((s, c, None, e, needs(c, None, e)));
        }
    }
    let mut refused = std::collections::BTreeSet::new();
    for (i, f) in files.iter_mut().enumerate() {
        if !f.kind.applies() {
            continue;
        }
        let mut new: BTreeMap<i64, u32> = BTreeMap::new();
        for &(off, byte) in &f.writes {
            let k = off as usize;
            if k < 4 * n {
                let w = new.get(&((k / 4) as i64)).copied().unwrap_or(words[k / 4]);
                let shift = 8 * (k % 4);
                new.insert((k / 4) as i64, (w & !(0xff << shift)) | (u32::from(byte) << shift));
            }
        }
        new.retain(|&k, w| *w != words[k as usize]);
        if new.is_empty() {
            continue;
        }
        let word_at = |t: usize| new.get(&(t as i64)).copied().unwrap_or(words[t]);
        // (the record each byte of a changed word is from: the last that writes it)
        let mut from: BTreeMap<u64, (u64, u64)> = BTreeMap::new();
        for &(at, size) in &f.records {
            for (&k, _) in new.range((at / 4) as i64..(at + size).div_ceil(4) as i64) {
                let word = 4 * k as u64;
                from.extend((word.max(at)..(word + 4).min(at + size)).map(|byte| (byte, (at, size))));
            }
        }
        // (the records that change the bits `mask` of a changed word; the word itself for a write of no record)
        let records = |k: i64, mask: u32| {
            let changed = (new[&k] ^ words[k as usize]) & mask;
            let bytes = (0..4u64).filter(move |b| changed >> (8 * b) & 0xff != 0);
            let from = &from;
            bytes.map(move |b| from.get(&(4 * k as u64 + b)).copied().unwrap_or((4 * k as u64, 4)))
        };
        let mut clashes: BTreeMap<(u64, u64), Stops> = BTreeMap::new();
        for (s, c, at, e, need) in &placed {
            // (each record that changes this site's code, with the first place it does; those that write its signature
            // elsewhere, looked for whether its own code is changed or not: a file is refused for either)
            let mut stops: BTreeMap<(u64, u64), (u64, i64)> = BTreeMap::new();
            let mut again = std::collections::BTreeSet::new();
            for (hit, mask) in stopped(need, &new) {
                // (a guard the game's own code does not match: any change there is the file's)
                let mask = if (new[&hit] ^ words[hit as usize]) & mask == 0 { u32::MAX } else { mask };
                for record in records(hit, mask) {
                    stops.entry(record).or_insert((c.function, 4 * (hit - e)));
                }
            }
            if let (Some(at), Some(sig)) = (at, &c.signature) {
                let len = sig.len() as i64;
                let starts: std::collections::BTreeSet<i64> =
                    new.keys().flat_map(|&k| (0..len).map(move |j| k - j)).collect();
                let second = starts.into_iter().filter(|&t| {
                    t >= 0
                        && t as usize != *at
                        && t as usize + sig.len() <= n
                        && sig.words().iter().enumerate().all(|(j, m)| m.matches(word_at(t as usize + j)))
                });
                // (what a record changes of the bits the signature reads is what makes it match there)
                for (t, (j, m)) in second.flat_map(|t| sig.words().iter().enumerate().map(move |w| (t, w))) {
                    let k = t + j as i64;
                    if new.contains_key(&k) {
                        again.extend(records(k, m.mask));
                    }
                }
            }
            let stops = stops.into_iter().map(|(record, place)| (record, Some(place)));
            for (record, place) in stops.chain(again.into_iter().map(|record| (record, None))) {
                clashes.entry(record).or_default().entry(place).or_default().push(&s.name);
            }
        }
        if !clashes.is_empty() {
            let (note, lines) = told(&clashes);
            for line in lines {
                log(format!("exefs: {}/exefs/{}: {line}", f.mod_name, f.file));
            }
            f.kind = Kind::Refused;
            f.note = note;
            refused.insert(i);
        }
    }
    Ok(refused.into_iter().collect())
}

/// Where the instruction `w` at `pc` leads: the branch it may take, whether the next instruction may run after it, and
/// whether it jumps through a register. A call comes back, so it leads on as any plain instruction does.
fn leads(w: u32, pc: u64) -> (Option<u64>, bool, bool) {
    let k = a64::Kind::of(w, pc);
    let on = !matches!(k, a64::Kind::B(_) | a64::Kind::Br(_) | a64::Kind::Ret | a64::Kind::Trap);
    (k.target(), on, matches!(k, a64::Kind::Br(_)))
}

/// How far past a site the walk to it goes ([`Changed::reaches`]): a loop's body may come back to it from there.
const PAST: u64 = 0x1_0000;

/// The most instructions a walk reads: a hook's tail jumps can lead it through a whole module.
const WALK: usize = 0x1_0000;

/// Main with some patch files' writes, as a walk reads it, at offsets in main.
struct Changed<'a> {
    main: &'a [u8],
    /// The instruction at an offset outside main: the mods' code modules.
    rest: &'a dyn Fn(u64) -> Option<u32>,
    /// The instructions the files change, by offset.
    words: BTreeMap<u64, u32>,
}

impl<'a> Changed<'a> {
    /// The files' writes are only the bytes that differ from the game's, so the rest of an instruction is read from
    /// main. Where two files write a byte, the later one's is taken, as the image takes it.
    fn new(main: &'a [u8], rest: &'a dyn Fn(u64) -> Option<u32>, files: &[&PatchFile]) -> Changed<'a> {
        let mut words: BTreeMap<u64, u32> = BTreeMap::new();
        for &(at, byte) in files.iter().flat_map(|f| &f.writes) {
            let word = words.entry(at & !3).or_insert_with_key(|&w| game(main, w).unwrap_or_default());
            let shift = 8 * (at % 4);
            *word = (*word & !(0xff << shift)) | (u32::from(byte) << shift);
        }
        Changed { main, rest, words }
    }

    /// Whether an instruction in `code` leads elsewhere than the game's own.
    fn turns(&self, code: &std::ops::Range<u64>) -> bool {
        self.words.range(code.clone()).any(|(&at, &w)| game(self.main, at).is_none_or(|g| leads(w, at) != leads(g, at)))
    }

    /// Whether the last instruction of `code` is reached from its first, as the lift follows a function: both ways of
    /// a branch, over calls, into a mod's code and back. Not through a register: the cases of a jump table are not seen.
    fn reaches(&self, code: &std::ops::Range<u64>) -> bool {
        let near = code.start..code.end + PAST;
        let mut seen = std::collections::BTreeSet::new();
        let mut next = vec![code.start];
        while let Some(at) = next.pop() {
            if at.wrapping_add(4) == code.end {
                return true;
            }
            if seen.len() >= WALK || !seen.insert(at) {
                continue;
            }
            let word = match self.words.get(&at) {
                Some(&w) => Some(w),
                None if at < self.main.len() as u64 => near.contains(&at).then(|| game(self.main, at)).flatten(),
                None => (self.rest)(at),
            };
            let Some(word) = word else { continue };
            let (to, on, _) = leads(word, at);
            next.extend(to);
            next.extend(on.then(|| at.wrapping_add(4)));
        }
        false
    }
}

/// The game's own instruction at an offset in `main`.
fn game(main: &[u8], at: u64) -> Option<u32> {
    main.get(usize::try_from(at).ok()?..)?.first_chunk().map(|b| u32::from_le_bytes(*b))
}

/// The patch files the image takes that keep the code of `sites` from being reached: those of each mod that does so
/// with no other mod's files, so usually all of them have to go. Where none does alone (two do together,
/// or the lift can't follow a hook that [`Changed::reaches`] can), those that make an instruction before the site lead
/// elsewhere than the game's own in `main` (its image). `rest`: the instruction at an offset outside main,
/// where the mods' code modules are.
pub fn over_sites<'f>(
    main: &[u8],
    rest: &dyn Fn(u64) -> Option<u32>,
    files: &'f [PatchFile],
    sites: &[GoneSite],
) -> Vec<&'f PatchFile> {
    let mut mods: BTreeMap<&str, Vec<&PatchFile>> = BTreeMap::new();
    for f in files.iter().filter(|f| f.takes()) {
        mods.entry(&f.mod_name).or_default().push(f);
    }
    let game_own = Changed::new(main, rest, &[]);
    let with: BTreeMap<&str, Changed> = mods.iter().map(|(m, files)| (*m, Changed::new(main, rest, files))).collect();
    let mut over = std::collections::BTreeSet::new();
    for GoneSite { code, .. } in sites {
        let mut who: Vec<&str> = Vec::new();
        if game_own.reaches(code) {
            who.extend(with.iter().filter(|(_, c)| !c.reaches(code)).map(|(m, _)| m));
        }
        let code = if who.is_empty() {
            who.extend(with.keys());
            code.clone()
        } else {
            code.start..code.end + PAST
        };
        let turns = |f: &PatchFile| Changed::new(main, rest, &[f]).turns(&code);
        over.extend(
            (0..files.len())
                .filter(|&i| files[i].takes() && who.contains(&files[i].mod_name.as_str()) && turns(&files[i])),
        );
    }
    over.into_iter().map(|i| &files[i]).collect()
}

/// What stops the build when `sites` are gone from their functions ([`Error::SitesGone`], all of it in `detail`): for the
/// player, the mods of the files `over` them ([`over_sites`]) and what to do. With none, the builder's own failure.
pub fn sites_gone(over: &[&PatchFile], sites: Vec<GoneSite>, detail: String, r: &Reporter) -> Error {
    let mut mods: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for f in over {
        mods.entry(&f.mod_name).or_default().push(&f.file);
    }
    if mods.is_empty() {
        return Error::SitesGone { sites, detail };
    }
    r.log(format!("the hook sites: {detail}"));
    let named: Vec<String> = mods.iter().map(|(m, files)| format!("{m} (exefs/{})", files.join(", exefs/"))).collect();
    let (change, them, ask) = if mods.len() == 1 {
        ("changes", "it", "its author for a version")
    } else {
        ("change", "them", "their authors for versions")
    };
    let names: Vec<&str> = sites.iter().map(|s| s.name.as_str()).collect();
    Error::player(
        "mod_takes_hooked_code",
        format!(
            "{} {change} code of the game that Longshot uses too, in a way the builder can't follow, so the game can't \
             be built with {them}. Turn {them} off in the Mods tab and build again, or ask {ask} made for Longshot. \
             Longshot's hooks there: {}.",
            named.join(", "),
            names.join(", ")
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // (an invented site: three plain words, then any call at +0x18 or, in `BRANCH`, any branch there, then a word;
    // the function at a made-up address)
    const CALL: &str = "11111111 22222222 33333333 94000000/fc000000 44444444";
    const BRANCH: &str = "11111111 22222222 33333333 14000000/fc000000 44444444";

    fn site(form: sites::Form, signature: &str, to: Option<u64>) -> sites::CodeSite {
        sites::CodeSite {
            function: 0x8012_3400,
            form,
            offset: Some(0x18),
            point: None,
            to,
            can_return: false,
            rule: None,
            wrapper: None,
            signature: Some(sites::Signature::parse(signature).unwrap()),
            signature_offset: 0xc,
            inside: None,
            fingerprint: None,
            guards: Vec::new(),
        }
    }

    /// The first word that stops the site.
    fn stopped(need: &BTreeMap<i64, Need>, new: &BTreeMap<i64, u32>) -> Option<i64> {
        super::stopped(need, new).next().map(|(k, _)| k)
    }

    /// Hook sites a patch leads the game away from: the error names the mod that is on and writes between the function's
    /// start and the site, its file, and the sites. A mod that is off, or writes elsewhere, is not named; with none to
    /// name it stays the builder's own error.
    #[test]
    fn the_mod_that_takes_a_hooked_function_s_code_is_named() {
        // (the game's code: mov w8, #30 all over, but a cbz at 0x140)
        let mut main = 0x5280_03c8u32.to_le_bytes().repeat(0x100);
        main[0x140..0x144].copy_from_slice(&0x3400_0080u32.to_le_bytes());
        // (a jump to a mod's own code, at 0x4000 on, which never comes back)
        let b = 0x1400_1000u32;
        // (as a patch file's are kept: the bytes that differ)
        let writes = |at: u64, w: u32| -> Vec<(u64, u8)> {
            (at..).zip(w.to_le_bytes()).filter(|&(at, x)| main[at as usize] != x).collect()
        };
        let file = |mod_name: &str, file: &str, on: bool, at: u64| PatchFile {
            mod_name: mod_name.into(),
            file: file.into(),
            hash: String::new(),
            kind: Kind::Code,
            note: String::new(),
            on,
            writes: writes(at, b),
            records: Vec::new(),
            switch: None,
            aside: false,
            chosen: true,
        };
        let sites = [GoneSite { name: "player.update".into(), code: 0x100..0x250 }];
        // (a mod's hook at 0x8000, which goes back to 0x104)
        let rest = |at: u64| (at == 0x8000).then_some(0x17ff_e041);
        let r = Reporter::to(build_core::report::Format::Text, Box::new(std::io::sink()));
        let said = |files: &[PatchFile]| {
            sites_gone(&over_sites(&main, &rest, files, &sites), sites.to_vec(), "a line".into(), &r)
        };
        let word = |at: u64, w: u32| PatchFile { writes: writes(at, w), ..file("Beside", "n.ips", true, at) };
        // (another number: two bytes of it; a call; the cbz on another register, to the same place)
        for w in [word(0x120, 0x5280_0788), word(0x120, 0x9400_0010), word(0x140, 0x3400_0081)] {
            assert!(over_sites(&main, &rest, std::slice::from_ref(&w), &sites).is_empty(), "{:x?}", w.writes);
        }
        // (a ret; the cbz to another place, one byte of it; a plain instruction over it)
        for w in [word(0x120, 0xd65f_03c0), word(0x140, 0x3400_00a0), word(0x140, 0x5280_03c8)] {
            assert_eq!(over_sites(&main, &rest, std::slice::from_ref(&w), &sites).len(), 1, "{:x?}", w.writes);
        }
        let number = word(0x120, 0x5280_0788);
        let elsewhere = [file("Off", "a.ips", false, 0x100), file("Beside", "b.ips", true, 0x250), number];
        let e = said(&elsewhere);
        assert_eq!((e.code(), e.to_string().as_str()), ("bad_data", "the hook sites: a line"));
        let [off, beside, number] = elsewhere;
        let e = said(&[off, beside, number, file("Wheel", "c.ips", true, 0x100)]);
        assert_eq!(e.code(), "mod_takes_hooked_code");
        let text = e.to_string();
        assert!(text.starts_with("Wheel (exefs/c.ips) changes code"), "{text}");
        assert!(text.contains("Turn it off") && text.contains("player.update"), "{text}");
        assert!(!text.contains("Off (") && !text.contains("Beside"), "{text}");
        let two = said(&[file("Wheel", "c.ips", true, 0x100), file("Ring", "d.ips", true, 0x200)]).to_string();
        assert!(two.starts_with("Ring (exefs/d.ips), Wheel (exefs/c.ips) change code"), "{two}");
        assert!(two.contains("Turn them off"), "{two}");
        // (mods the site is reached with, beside one that ends the function: the cbz to another place, a hook that
        // comes back, a branch both ways of which go on)
        let named = |files: &[PatchFile]| -> Vec<String> {
            over_sites(&main, &rest, files, &sites).iter().map(|f| f.mod_name.clone()).collect()
        };
        let of = |mod_name: &str, at: u64, w: u32| PatchFile { mod_name: mod_name.into(), ..word(at, w) };
        let ends = || of("Ends", 0x200, 0xd65f_03c0);
        for fine in [of("Fine", 0x140, 0x3400_00a0), of("Fine", 0x100, 0x1400_1fc0), of("Fine", 0x120, 0x3400_0080)] {
            assert_eq!(named(&[fine.clone(), ends()]), ["Ends"], "{:x?}", fine.writes);
        }
        // (a mod's later file writes a nop over its earlier one's ret x16, and the other way round: every byte of both)
        let twice = |a: u32, b: u32| named(&[of("Two", 0x120, a), of("Two", 0x120, b), ends()]);
        assert_eq!(twice(0xd65f_0200, 0xd503_201f), ["Ends"]);
        assert_eq!(twice(0xd503_201f, 0xd65f_0200), ["Two", "Ends"]);
        // (two that each leave a way there, and none together: the cbz gone, and a ret on the way past it)
        let ret = of("Ret", 0x144, 0xd65f_03c0);
        assert_eq!(named(&[of("Cbz", 0x140, 0x5280_03c8), ret]), ["Cbz", "Ret"]);
    }

    /// A mod that points a call to its own code where a site runs before that call, or skips that call alone, and its
    /// signature takes any call there (Super Hero Boost's quick select at items.shortcutConfirm, a jump past one `bl`):
    /// the site is still found and still runs or skips the call whole, so the patch is not refused. Refused: a change
    /// to a bit the signature reads, to a jump's target, to a branch where a jump site is placed (its jump would pass
    /// the branch's new place), to a call a jump skips more than, and to the call a site replaces or runs after.
    #[test]
    fn a_call_retargeted_where_the_site_runs_or_skips_it_whole_is_no_clash() {
        // (the signature at word 0x40, the entry 0xc / 4 words before it, the site's word at entry + 0x18 / 4)
        let (at, entry) = (0x40_usize, 0x40_i64 - 3);
        let word = entry + 6;
        let changed = |k: i64, w: u32| BTreeMap::from([(k, w)]);
        let jump = needs(&site(sites::Form::Jump, CALL, Some(0x1c)), Some(at), entry);
        assert_eq!(stopped(&jump, &changed(word, 0x9461_2345)), None, "another call where the jump skips only it");
        assert_eq!(stopped(&jump, &changed(word, 0x1461_2345)), Some(word), "a branch where the signature has a call");
        assert_eq!(stopped(&jump, &changed(word - 1, 0x3333_3334)), Some(word - 1), "a word the signature reads");
        assert_eq!(stopped(&jump, &changed(word + 1, 0x9461_2345)), Some(word + 1), "the jump's target");
        let past_more = needs(&site(sites::Form::Jump, CALL, Some(0x20)), Some(at), entry);
        assert_eq!(stopped(&past_more, &changed(word, 0x9461_2345)), Some(word), "a jump past more than the call");
        let branch = needs(&site(sites::Form::Jump, BRANCH, Some(0x1c)), Some(at), entry);
        assert_eq!(stopped(&branch, &changed(word, 0x1461_2345)), Some(word), "a jump site's branch pointed elsewhere");
        let before = needs(&site(sites::Form::Before, CALL, None), Some(at), entry);
        assert_eq!(stopped(&before, &changed(word, 0x9461_2345)), None, "a call a site runs before");
        let before_branch = needs(&site(sites::Form::Before, BRANCH, None), Some(at), entry);
        assert_eq!(stopped(&before_branch, &changed(word, 0x1461_2345)), Some(word), "a branch a site runs before");
        for form in [sites::Form::Replace, sites::Form::After, sites::Form::Branch, sites::Form::Allow] {
            let n = needs(&site(form, CALL, None), Some(at), entry);
            assert_eq!(stopped(&n, &changed(word, 0x9461_2345)), Some(word), "{form:?}: the call itself");
        }
    }

    /// The repository's own Save slots site at a screen button wait's enter (`save.listWaitOpen`, as the supported
    /// build has it): a mod that makes the copy of the screen name's hash (`mov w1, w0`, at +0x34) a call to its own
    /// code, which makes the copy and returns (Unrestricted Items & Equipment's `bl age_title`), leaves the site found
    /// and hooked, so its patch file is not refused. The site swaps the hash where the lookup reads it, in w1 before
    /// +0x38, so it still reaches the lookup. Refused: a change to the hash's call, to the instruction the site is
    /// hooked at, or to the lookup that reads w1.
    #[test]
    fn a_call_in_place_of_the_save_list_wait_s_hash_copy_is_no_clash() {
        let tables = sites::Tables::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../game"));
        let host = tables.host().unwrap();
        let loaded = sites::load(&tables, "e0f3ccfaf50065ae4ea01eb5aeb13b1a45da3348", host.as_ref()).unwrap().unwrap();
        let s = loaded.sites.iter().find(|s| s.name == "save.listWaitOpen").expect("save.listWaitOpen");
        let c = s.code().expect("a code site");
        // (the function's entry at a made-up word index; its signature where the table says)
        let entry = 0x400_i64;
        let need = needs(c, Some((entry + c.signature_offset / 4) as usize), entry);
        let word = |off: i64| entry + off / 4;
        let changed = |k: i64, w: u32| BTreeMap::from([(k, w)]);
        assert_eq!(stopped(&need, &changed(word(0x34), 0x9461_2345)), None, "a call in place of the hash's copy");
        assert_eq!(stopped(&need, &changed(word(0x30), 0x1461_2345)), Some(word(0x30)), "the hash's call, a branch");
        assert_eq!(stopped(&need, &changed(word(0x38), 0x9461_2345)), Some(word(0x38)), "where the site is hooked");
        assert_eq!(stopped(&need, &changed(word(0x44), 0x9461_2345)), Some(word(0x44)), "the lookup's call");
    }

    /// Main of the supported build's id, none of it the game's but two hooked functions' signatures: `actors.update`'s
    /// (and the sites that share it) in a function at 0x400, `actors.materialSet`'s at 0x800's start; `nop` elsewhere.
    fn hooked_main() -> Vec<u8> {
        let mut img = 0xd503_201fu32.to_le_bytes().repeat(0x400);
        img.resize(0x1200, 0);
        let mut put = |at: usize, words: &[u32]| {
            for (i, w) in words.iter().enumerate() {
                img[at + 4 * i..][..4].copy_from_slice(&w.to_le_bytes());
            }
        };
        // (MOD0: an empty dynamic section, no bss, an empty .eh_frame_hdr)
        put(4, &[0x10]);
        put(0x10, &[u32::from_le_bytes(*b"MOD0"), 0xff0, 0x11f0, 0x11f0, 0x11f0, 0x11f0]);
        put(0x424, &ACTORS_UPDATE);
        put(0x800, &MATERIAL_SET);
        let mut raw = vec![0u8; 0x100];
        raw[..4].copy_from_slice(b"NSO0");
        for (i, (at, size)) in [(0u32, 0x1000u32), (0x1000, 0x100), (0x1100, 0x100)].into_iter().enumerate() {
            for (field, v) in [(0x10 + 0x10 * i, 0x100 + at), (0x14 + 0x10 * i, at), (0x18 + 0x10 * i, size)] {
                raw[field..field + 4].copy_from_slice(&v.to_le_bytes());
            }
            raw[0x60 + 4 * i..0x64 + 4 * i].copy_from_slice(&size.to_le_bytes());
        }
        for (i, b) in raw[0x40..0x54].iter_mut().enumerate() {
            *b = u8::from_str_radix(&BUILD[2 * i..2 * i + 2], 16).unwrap();
        }
        raw.extend_from_slice(&img);
        raw
    }

    const BUILD: &str = "e0f3ccfaf50065ae4ea01eb5aeb13b1a45da3348";
    const ACTORS_UPDATE: [u32; 5] = [0xd10f_83ff, 0xaa01_03f4, 0xaa00_03f3, 0x9400_0010, 0xb946_a668];
    const MATERIAL_SET: [u32; 4] = [0xf940_7409, 0x1305_7c2a, 0x5280_0028, 0x1200_004d];

    /// What the read stage makes of a mod's `.ips` of `records` (offset in main, bytes) over [`hooked_main`] with the
    /// repository's own site tables: the file, and the build log's lines.
    fn read(name: &str, records: &[(u32, &[u8])]) -> (PatchFile, Vec<String>) {
        #[derive(Clone, Default)]
        struct Said(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Said {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut ips = b"PATCH".to_vec();
        for (at, body) in records {
            ips.extend_from_slice(&(at + 0x100).to_be_bytes()[1..]);
            ips.extend_from_slice(&(body.len() as u16).to_be_bytes());
            ips.extend_from_slice(body);
        }
        ips.extend_from_slice(b"EOF");
        let d = crate::scratch(name);
        let (exefs, soul) = (d.join("exefs"), d.join("mods/soul"));
        std::fs::create_dir_all(&exefs).unwrap();
        std::fs::create_dir_all(soul.join("exefs")).unwrap();
        std::fs::write(exefs.join("main"), hooked_main()).unwrap();
        let file = format!("exefs/{BUILD}.ips");
        std::fs::write(soul.join("mod.toml"), "id = \"x/soul\"\npermissions = [\"exefs\"]\n").unwrap();
        std::fs::write(soul.join(&file), &ips).unwrap();
        std::fs::write(d.join("profile.json"), r#"{"v":1,"mods":[{"id":"x/soul","on":true}]}"#).unwrap();
        let from = code_mods::from_content(&code_mods::InTree { tree: &code_mods::Fs, dir: &soul });
        let accepted = game_files::code_mods::code_hash(&[(file, ips)]);
        let trust = format!(r#"{{"mods":[{{"id":"x/soul","from":"{from}","accepted":"{accepted}"}}]}}"#);
        std::fs::write(d.join("trust.json"), trust).unwrap();
        let said = Said::default();
        let r = Reporter::to(build_core::report::Format::Text, Box::new(said.clone()));
        let tables = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../game"));
        let stage = crate::read::ReadStage;
        let read =
            crate::stages::GameFiles::patches(&stage, &exefs, Some(&d), tables, &Default::default(), &r).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
        let [f] = <[PatchFile; 1]>::try_from(read.files).expect("the mod's one file");
        let log = String::from_utf8(said.0.lock().unwrap().clone()).unwrap();
        (f, log.lines().map(str::to_owned).collect())
    }

    /// An `.ips` two of whose records write hooked code: its note names both, each by its place in main and its size as
    /// the file has them (not the bytes that differ from the game's), and a site each stops; the record that stops none
    /// is not named. The build log has a line for each, with every site.
    #[test]
    fn a_refused_file_s_note_names_each_record_that_stops_a_site() {
        let nop = 0xd503_201fu32.to_le_bytes();
        // (the second starts at the word before the site's function, and writes the game's own `nop` there)
        let (f, log) = read("clash-records", &[(0x42c, &[0; 4]), (0x7fc, &nop.repeat(3)), (0x900, &[0; 4])]);
        assert_eq!(f.kind, Kind::Refused);
        println!("note: {}\n{}", f.note, log.join("\n"));
        for said in ["main+0x42c (4 bytes)", "f_82c3d740+0x2c", "actors.update"] {
            assert!(f.note.contains(said), "{said}: {}", f.note);
        }
        for said in ["main+0x7fc (12 bytes)", "f_835b61f0+0x0", "actors.materialSet"] {
            assert!(f.note.contains(said), "{said}: {}", f.note);
        }
        assert!(!f.note.contains("main+0x900"), "{}", f.note);
        assert!(f.note.len() < 300, "{} bytes: {}", f.note.len(), f.note);
        let line = |record: &str| log.iter().find(|l| l.contains(record) && !l.contains(&f.note)).expect(record);
        let first = line("main+0x42c (4 bytes)");
        assert!(first.contains("x/soul/exefs/") && first.contains("f_82c3d740+0x2c"), "{first}");
        assert!(["actors.update", "actors.write", "actors.bind"].iter().all(|s| first.contains(s)), "{first}");
        assert!(line("main+0x7fc (12 bytes)").contains("actors.materialSet"), "{log:?}");
    }

    /// More clashing records than a note names: it counts the others, and the build log has every one.
    #[test]
    fn a_refused_file_s_note_stays_short_however_many_records_clash() {
        let places = [0x424u32, 0x428, 0x42c, 0x434, 0x800];
        let (f, log) = read("clash-many", &places.map(|at| (at, [0u8; 4].as_slice())));
        assert_eq!(f.kind, Kind::Refused);
        println!("note: {}\n{}", f.note, log.join("\n"));
        assert_eq!(f.note.matches("main+").count(), 3, "{}", f.note);
        assert!(f.note.contains("2 more in the build log") && f.note.len() < 400, "{}", f.note);
        for at in places {
            let record = format!("main+{at:#x} (4 bytes)");
            assert!(log.iter().any(|l| l.contains(&record) && !l.contains(&f.note)), "{record}: {log:?}");
        }
    }

    /// A record that writes a site's signature again elsewhere is named too.
    #[test]
    fn a_record_that_makes_a_second_match_is_named() {
        let again: Vec<u8> = MATERIAL_SET.iter().flat_map(|w| w.to_le_bytes()).collect();
        let (f, log) = read("clash-second", &[(0x900, &again), (0xa00, &[0; 4])]);
        assert_eq!(f.kind, Kind::Refused);
        println!("note: {}\n{}", f.note, log.join("\n"));
        for said in ["main+0x900 (16 bytes)", "signature", "actors.materialSet"] {
            assert!(f.note.contains(said), "{said}: {}", f.note);
        }
        assert!(!f.note.contains("main+0xa00"), "{}", f.note);
    }

    /// A record is named for the bytes it leaves changed that the site reads, not for touching the same instruction: not
    /// one that writes the game's own byte beside another's change, one a later record writes over, or one that
    /// changes only bits the signature ignores.
    #[test]
    fn a_record_that_stops_no_site_is_not_named_for_the_one_beside_it() {
        // (`mov x19, x0` at 0x42c: its first byte as the game has it, then its second changed)
        let (f, log) = read("clash-beside", &[(0x42c, &[0xf3]), (0x42d, &[0xff]), (0x800, &[0; 2]), (0x800, &[0; 4])]);
        assert_eq!(f.kind, Kind::Refused);
        let said = format!("{}\n{}", f.note, log.join("\n"));
        for record in ["main+0x42d (1 byte)", "main+0x800 (4 bytes)"] {
            assert!(f.note.contains(record), "{record}: {said}");
        }
        for record in ["main+0x42c (", "main+0x800 (2 bytes)"] {
            assert!(!said.contains(record), "{record}: {said}");
        }
        // (the signature again at 0x900, then another target for its call, which it takes any of)
        let again: Vec<u8> = ACTORS_UPDATE.iter().flat_map(|w| w.to_le_bytes()).collect();
        let (f, log) = read("clash-ignored", &[(0x900, &again), (0x90c, &[0x55])]);
        assert_eq!(f.kind, Kind::Refused);
        let said = format!("{}\n{}", f.note, log.join("\n"));
        assert!(f.note.contains("main+0x900 (20 bytes)") && !said.contains("main+0x90c"), "{said}");
    }

    /// A file that changes a site's code and writes its signature again elsewhere is refused for both: each is named,
    /// in two records or in one, so mending the first is not met by another refusal.
    #[test]
    fn a_second_match_is_named_beside_a_change_to_the_site() {
        let bytes = |words: &[u32]| -> Vec<u8> { words.iter().flat_map(|w| w.to_le_bytes()).collect() };
        // (`actors.update` is hooked at its function's first instruction, before its signature)
        let (f, log) = read("clash-both", &[(0x400, &[0; 4]), (0x900, &bytes(&ACTORS_UPDATE))]);
        assert_eq!(f.kind, Kind::Refused);
        println!("note: {}\n{}", f.note, log.join("\n"));
        let line = |record: &str| log.iter().find(|l| l.contains(record) && !l.contains(&f.note)).expect(record);
        for (record, does) in [("main+0x400 (4 bytes)", "f_82c3d740+0x0"), ("main+0x900 (20 bytes)", "a second time")] {
            assert!(f.note.contains(record) && f.note.contains(does), "{record}: {}", f.note);
            assert!(line(record).contains(does) && line(record).contains("actors.update"), "{log:?}");
        }
        // (one record over `actors.materialSet`'s first instructions, its signature after them)
        let (f, _) = read("clash-both-one", &[(0x800, &[vec![0; 16], bytes(&MATERIAL_SET)].concat())]);
        for said in ["main+0x800 (32 bytes)", "f_835b61f0+0x0", "a second time"] {
            assert!(f.note.contains(said), "{said}: {}", f.note);
        }
    }
}
