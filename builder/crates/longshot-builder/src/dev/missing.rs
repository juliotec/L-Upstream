//! `longshot-builder dev missing --image <dir> [--host <dir>]`: the functions of the console's SDK and of NVN that a game
//! uses and the host (`host/`, the current folder's unless given) does not have, by service, the most used first
//! (`re_index::missing`). For a new game (docs/dev/porting-a-game.md).

use lift::whole::host::Host;
use re_index::index::Index;
use re_index::missing::Missing;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: longshot-builder dev missing --image <dir> [--host <dir>]";

/// Runs the command on its arguments (after `missing`).
pub fn run(args: &[String]) -> ExitCode {
    let (image, host) = match args {
        [flag, image] if flag == "--image" => (image, "host"),
        [flag, image, other, host] if flag == "--image" && other == "--host" => (image, host.as_str()),
        _ => {
            crate::output::error(format_args!("{USAGE}"));
            return ExitCode::from(2);
        }
    };
    match missing(Path::new(image), Path::new(host)) {
        Ok(all) => {
            for line in lines(&all) {
                crate::output::stdout(format_args!("{line}"));
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            crate::output::error(format_args!("longshot-builder dev missing: {e}"));
            ExitCode::FAILURE
        }
    }
}

/// What the game in the folder `image` uses that the host's sources in `host` do not have.
fn missing(image: &Path, host: &Path) -> Result<Vec<Missing>, String> {
    let sdk = Host::read(host).map_err(|e| e.to_string())?.implemented;
    let table = host.join("nvn_native.c");
    let nvn = std::fs::read_to_string(&table)
        .map_err(|e| format!("{}: {e}: --host names a checkout's host/", table.display()))?;
    let facts = Facts::of(image)?;
    Index::open(&facts.dir)?.missing(facts.image.hooks(), &sdk, &nvn_functions(&nvn))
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
fn lines(all: &[Missing]) -> Vec<String> {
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
