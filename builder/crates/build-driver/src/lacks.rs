//! What a game uses that Longshot does not have ([`re_index::missing`]): the list `longshot-builder dev missing` prints,
//! and, for a game with no package, what its build says of it in plain words and keeps in the game folder
//! ([`FILE`]). It names the console's functions, never the game's code or files.

use build_core::report::Reporter;
use lift::whole::host::Host;
use re_index::index::Index;
use re_index::missing::Missing;
use std::collections::BTreeSet;
use std::io::BufRead;
use std::path::{Path, PathBuf};

/// The list in the game folder.
pub const FILE: &str = "compatibility.txt";
/// What the last play ran into of it, in the folder's diagnostics ([`after_play`]).
pub const PLAYED_FILE: &str = "compatibility-last-play.txt";

/// The parts of a game a player knows, and the services each is of: a namespace of the SDK and those in it.
const PARTS: [(&str, &[&str]); 5] = [
    ("the picture", &["nvn", "nn::gfx", "nn::vi", "nn::font", "nn::pl"]),
    ("sound and movies", &["nn::audio", "nn::atk", "nn::codec", "nn::movie", "nn::mmnv"]),
    ("controllers", &["nn::hid", "nn::nfp", "nn::nfc", "nn::irsensor"]),
    ("saves and files", &["nn::fs", "nn::save", "nn::aoc", "nn::account"]),
    (
        "online play, chat and the shop",
        &[
            "nn::chat",
            "nn::camera",
            "nn::ec",
            "nn::friends",
            "nn::gs",
            "nn::ldn",
            "nn::nex",
            "nn::nifm",
            "nn::socket",
            "nn::ssl",
        ],
    ),
];
/// What is of none of them.
const OTHER: &str = "other parts of the console";

fn part_of(service: &str) -> &'static str {
    let in_it = |s: &str| service.strip_prefix(s).is_some_and(|rest| rest.is_empty() || rest.starts_with("::"));
    PARTS.iter().find(|(_, services)| services.iter().any(|s| in_it(s))).map_or(OTHER, |(name, _)| name)
}

/// The list in a player's words: how many functions, then how many of each part, the most first. None lacking: one line.
pub fn summary(all: &[Missing]) -> Vec<String> {
    if all.is_empty() {
        return vec!["Longshot has every function of the console this game's code was seen to use.".into()];
    }
    let mut parts: Vec<(&str, usize)> = Vec::new();
    for m in all {
        let part = part_of(&m.service);
        match parts.iter_mut().find(|(name, _)| *name == part) {
            Some((_, n)) => *n += 1,
            None => parts.push((part, 1)),
        }
    }
    parts.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
    let mut out = vec![format!(
        "This game uses {} functions of the console that Longshot does not have yet. Many may never matter in play:",
        all.len()
    )];
    out.extend(parts.iter().map(|(name, n)| format!("  {name}: {n}")));
    out
}

/// After the lift of a game with no package: the summary in the build's log, and it and the whole list in [`FILE`] beside
/// its image, which the game folder gets. A list that can't be made is said and stops nothing.
pub fn note(game: &games::Game, image: &Path, root: &Path, r: &Reporter) -> build_base::Result<()> {
    let file = image.join(FILE);
    // (an earlier build's, before the game had its package)
    let _ = std::fs::remove_file(&file);
    if game.supported() {
        return Ok(());
    }
    let (all, mouse) = match of_image(image, &root.join("host")) {
        Ok(found) => found,
        Err(e) => {
            r.log(format!("what this game uses that Longshot lacks could not be listed: {e}"));
            return Ok(());
        }
    };
    let said: Vec<String> =
        summary(&all).into_iter().chain(own_fibers(image)).chain(mouse.then(|| MOUSE.into())).collect();
    for line in &said {
        r.log(line.clone());
    }
    let text = [said, vec![String::new()], lines(&all)].concat().join("\n") + "\n";
    build_base::fsx::write_atomic(&file, text.as_bytes())?;
    r.log(format!("the whole list: {FILE}, in the game folder"));
    Ok(())
}

/// The warning of a game that changes stacks in a way of its own the host does not do.
fn own_fibers(image: &Path) -> Option<String> {
    let image = image::Image::load(image).ok()?;
    let modules = image.modules().iter().filter_map(|m| {
        let text = m.text()?;
        Some((m.name.as_str(), text.start, image.read(text.start, (text.end - text.start) as usize)?))
    });
    image::own_fibers::warning(&image::own_fibers::find(modules))
}

/// What a run of the game ran into that Longshot does not have, by its log: each thing once, in the order it came.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Met {
    /// The console's functions it called: their service and name.
    pub functions: Vec<(String, String)>,
    /// Its shader programs that could not be translated, as the log says each.
    pub programs: Vec<String>,
    /// That it showed no picture, and what its threads waited in (host/no_picture.c).
    pub no_picture: Option<String>,
}

impl Met {
    /// Reads `log`, the game's (host/hos_hostcall.c, host/nvn_native.c and gpu/vk/vk_shader.cpp write its lines). Only
    /// names are taken, never an address or anything else of the line.
    pub fn read(log: impl BufRead) -> Met {
        let mut met = Met::default();
        for line in log.split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line);
            if let Some((_, rest)) = line.split_once("[a64] unimplemented import ") {
                let name = re_index::missing::cpp_name(rest.split_whitespace().next().unwrap_or(""));
                met.function(name.rsplit_once("::").map_or("", |(service, _)| service), &name);
            } else if let Some((name, _)) = ["nvn: ", "FATAL: native NVN: NVN "]
                .iter()
                .find_map(|said| line.split_once(said)?.1.split_once(" is not implemented"))
            {
                met.function("nvn", name);
            } else if let Some((_, rest)) = line.split_once("] no picture after ") {
                met.no_picture = Some(format!("It showed no picture after {}", rest.trim()));
            } else if let Some((_, rest)) = line.split_once("program ")
                && let Some((key, why)) = rest.split_once(" not translated: ")
                && key.len() == 16
            {
                let said = format!("{key}: {}", why.trim());
                if !met.programs.contains(&said) {
                    met.programs.push(said);
                }
            }
        }
        met
    }

    fn function(&mut self, service: &str, name: &str) {
        if !name.is_empty() && !self.functions.iter().any(|(_, n)| n == name) {
            self.functions.push((service.into(), name.into()));
        }
    }

    /// The report: what a player reads first, then every name.
    pub fn report(&self, status: i32) -> Vec<String> {
        let mut out = vec![if status == 0 {
            "The game was closed normally.".to_owned()
        } else {
            format!("The game stopped by itself or was ended (status {status}).")
        }];
        out.extend(self.no_picture.clone());
        if self.functions.is_empty() && self.programs.is_empty() {
            out.push("It ran into nothing that Longshot is known to lack.".into());
            return out;
        }
        out.push(format!(
            "It called {} functions of the console that Longshot does not have yet, and {} of its shader programs could not be drawn.",
            self.functions.len(),
            self.programs.len()
        ));
        let mut parts: Vec<&str> = PARTS.iter().map(|(name, _)| *name).collect();
        parts.push(OTHER);
        for part in parts {
            let mut names = self.functions.iter().filter(|(s, _)| part_of(s) == part).map(|(_, n)| n).peekable();
            if names.peek().is_some() {
                out.extend([String::new(), format!("{part}:")]);
                out.extend(names.map(|n| format!("  {n}")));
            }
        }
        if !self.programs.is_empty() {
            out.extend([String::new(), "shader programs:".into()]);
            out.extend(self.programs.iter().map(|p| format!("  {p}")));
        }
        out
    }
}

/// After a play of the game in `folder` that ended with `status`, for one with no package (its folder has [`FILE`]):
/// the report of its `log`, in the folder's diagnostics. Where it is, or `None` with nothing written.
pub fn after_play(folder: &Path, log: &Path, status: i32) -> Option<PathBuf> {
    if !folder.join(FILE).is_file() {
        return None;
    }
    let met = Met::read(std::io::BufReader::new(std::fs::File::open(log).ok()?));
    let file = build_core::game_layout::diagnostics(folder).join(PLAYED_FILE);
    let text = met.report(status).join("\n") + "\n";
    build_base::fsx::write_atomic(&file, text.as_bytes()).ok()?;
    Some(file)
}

/// What the game in the folder `image` uses that the host's sources in `host` do not have.
pub fn missing(image: &Path, host: &Path) -> Result<Vec<Missing>, String> {
    of_image(image, host).map(|(all, _)| all)
}

/// Said of a game that reads a Joy-Con 2 used as a mouse: whether it is played with one is not known from that.
const MOUSE: &str = "This game reads the mouse sensor of a Joy-Con 2, which Longshot leaves off. HOS_JOYCON_MOUSE=1 in longshot_env.txt gives it the PC's mouse there.";
/// The calls that read it (host/joycon_mouse.c).
const MOUSE_READS: [&str; 2] = [
    "_ZN2nn3hid12GetJcmsStateEPNS0_9JcmsStateERKNS0_10JcmsHandleE",
    "_ZN2nn3hid13GetJcmsStatesEPNS0_9JcmsStateEiRKNS0_10JcmsHandleE",
];

/// [`missing`], and whether the game reads a Joy-Con 2's mouse sensor.
fn of_image(image: &Path, host: &Path) -> Result<(Vec<Missing>, bool), String> {
    let mut sdk = Host::read(host).map_err(|e| e.to_string())?.implemented;
    sdk.insert(image::build::c_ident(image::own_fibers::SYMBOL)); // (no import: the host has it whatever its sources say)
    let table = host.join("nvn_native.c");
    let nvn = std::fs::read_to_string(&table)
        .map_err(|e| format!("{}: {e}: --host names a checkout's host/", table.display()))?;
    let facts = Facts::of(image)?;
    let (index, hooks) = (Index::open(&facts.dir)?, facts.image.hooks());
    let mut mouse = false;
    for symbol in MOUSE_READS {
        mouse |= index.calls_import(hooks, symbol)?;
    }
    Ok((index.missing(hooks, &sdk, &nvn_functions(&nvn))?, mouse))
}

/// The game's facts, in a folder beside its image while they are read.
struct Facts {
    image: image::Image,
    dir: PathBuf,
}

impl Facts {
    fn of(image: &Path) -> Result<Facts, String> {
        let dir = image.with_file_name(format!("facts-{}", std::process::id()));
        let (image, plan) = re_index::facts::discovered(image)?;
        let facts = Facts { image, dir };
        re_index::facts::write(&facts.image, &plan, &facts.dir).map_err(|e| format!("{}: {e}", facts.dir.display()))?;
        Ok(facts)
    }
}

impl Drop for Facts {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The NVN functions `host/nvn_native.c`'s table has: its rows, `{"nvnFoo", ...`.
fn nvn_functions(source: &str) -> BTreeSet<String> {
    source
        .lines()
        .filter_map(|l| l.trim_start().strip_prefix("{\"")?.split_once("\", "))
        .filter(|(name, _)| name.starts_with("nvn"))
        .map(|(name, _)| name.into())
        .collect()
}

/// The report: each service, then its functions with how many places use each.
pub fn lines(all: &[Missing]) -> Vec<String> {
    let mut services: Vec<&str> = Vec::new();
    for m in all {
        if !services.contains(&m.service.as_str()) {
            services.push(&m.service);
        }
    }
    let mut out = Vec::new();
    for service in services {
        out.push(format!("{}:", if service.is_empty() { "(no namespace)" } else { service }));
        out.extend(all.iter().filter(|m| m.service == service).map(|m| {
            let symbol = m.symbol.as_ref().map(|s| format!("  {s}")).unwrap_or_default();
            format!("  {:>5} {}{symbol}", m.uses, m.name)
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_s_report_has_each_name_once_and_no_address() {
        let log = b"[hos a] [a64] unimplemented import _ZN2nn4chat10InitializeEv (lr 0x8b59073c)\n\
            [hos a] nvn: nvnFoo is not implemented: answered 0 (x0 0x1 x1 0x2 x2 0x3, lr 0x4)\n\
            [hos b] nvn: nvnFoo is not implemented: answered 0 (x0 0x1 x1 0x2 x2 0x3, lr 0x5)\n\
            \xff not text\n\
            [hos host] vk: program 00112233445566ff not translated: TXD.LC\n\
            [hos host] vk: not translated: 1 program (named above)\n\
            [hos host] no picture after 30 s. Its threads are in: MainThread: nn::os::WaitEvent\n";
        let met = Met::read(&log[..]);
        assert_eq!(
            met.functions,
            [("nn::chat", "nn::chat::Initialize"), ("nvn", "nvnFoo")].map(|(a, b)| (a.into(), b.into()))
        );
        assert_eq!(met.programs, ["00112233445566ff: TXD.LC"]);
        let text = met.report(0).join("\n");
        assert!(text.contains("called 2 functions") && text.contains("the picture:\n  nvnFoo"), "{text}");
        assert!(!text.contains("0x"), "{text}");
        assert_eq!(
            text.lines().nth(1),
            Some("It showed no picture after 30 s. Its threads are in: MainThread: nn::os::WaitEvent")
        );
        assert_eq!(Met::default().report(1).len(), 2);
    }

    /// `HOS_NVN_STRICT=1`: the first one missing ends the run, said another way (host/nvn_native.c's `unimplemented`).
    #[test]
    fn a_missing_function_that_stopped_the_game_is_in_the_report() {
        let log = b"[hos a] FATAL: native NVN: NVN nvnFoo is not implemented (x0 0x1 x1 0x2 x2 0x3) (lr 0x4 sp 0x5)\n\
            [hos a] FATAL: native NVN: guest memory 0x10 + 0x8 is outside the guest window (lr 0x4 sp 0x5)\n";
        let met = Met::read(&log[..]);
        assert_eq!(met.functions, [("nvn".to_owned(), "nvnFoo".to_owned())]);
        let text = met.report(3).join("\n");
        assert!(text.contains("(status 3)") && text.contains("the picture:\n  nvnFoo"), "{text}");
    }

    #[test]
    fn only_a_game_with_no_package_gets_a_report_after_a_play() {
        let d = crate::scratch("lacks-after-play");
        let log = d.join("log.txt");
        std::fs::write(&log, "").unwrap();
        assert_eq!(after_play(&d, &log, 0), None);
        std::fs::write(d.join(FILE), "").unwrap();
        let file = after_play(&d, &log, 0).unwrap();
        assert!(std::fs::read_to_string(file).unwrap().contains("nothing that Longshot is known to lack"));
    }

    #[test]
    fn a_player_is_told_how_much_of_each_part_is_missing() {
        let m = |service: &str| Missing { service: service.into(), name: "f".into(), symbol: None, uses: 1 };
        assert_eq!(
            summary(&["nn::camera::sdk", "nvn", "nn::chat", "nn::ro", "nn::gfxsomething"].map(m)),
            [
                "This game uses 5 functions of the console that Longshot does not have yet. Many may never matter in play:",
                "  online play, chat and the shop: 2",
                "  other parts of the console: 2",
                "  the picture: 1",
            ]
        );
        assert_eq!(summary(&[]).len(), 1);
    }

    #[test]
    fn the_calls_that_read_the_mouse_sensor_are_the_host_s() {
        let host = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../host/joycon_mouse.c"))
            .unwrap();
        for symbol in MOUSE_READS {
            assert!(host.contains(&format!("HLE({symbol})")), "{symbol}");
        }
        assert!(
            build_core::game_env::switches::find("HOS_JOYCON_MOUSE").is_some() && MOUSE.contains("HOS_JOYCON_MOUSE=1")
        );
    }

    #[test]
    fn the_host_s_nvn_functions_are_read_from_its_table() {
        let host = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../host");
        let nvn = nvn_functions(&std::fs::read_to_string(host.join("nvn_native.c")).unwrap());
        assert!(nvn.contains("nvnQueuePresentTexture") && nvn.len() > 100, "{}", nvn.len());
    }

    #[test]
    fn a_folder_that_is_not_the_host_is_said() {
        let e = missing(Path::new("no-image"), Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap_err();
        assert!(e.contains("--host names a checkout's host/"), "{e}");
    }

    #[test]
    fn the_report_is_by_service_the_most_used_first() {
        let m = |service: &str, name: &str, symbol: Option<&str>, uses| Missing {
            service: service.into(),
            name: name.into(),
            symbol: symbol.map(str::to_string),
            uses,
        };
        let all =
            [m("nvn", "nvnA", None, 17), m("nn::pl", "nn::pl::B", Some("_ZN2nn2pl1BEv"), 6), m("nvn", "nvnC", None, 2)];
        assert_eq!(
            lines(&all),
            ["nvn:", "     17 nvnA", "      2 nvnC", "nn::pl:", "      6 nn::pl::B  _ZN2nn2pl1BEv"]
        );
    }
}
