//! `longshot-builder dev missing --image <dir> [--host <dir>]`: the functions of the console's SDK and of NVN that a game
//! uses and the host (`host/`, the current folder's unless given) does not have, by service, the most used first
//! (`build_driver::lacks`). With `--log`, what a run of it ran into of those, by the log. For a new game (docs/dev/porting-a-game.md).

use build_driver::lacks::{lines, missing};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: longshot-builder dev missing --image <dir> [--host <dir>] | --log <a run's log>";

/// The report of a run by its log, its end not known: from the second line on.
fn of_run(log: &Path) -> ExitCode {
    match std::fs::File::open(log) {
        Ok(f) => {
            for line in build_driver::lacks::Met::read(std::io::BufReader::new(f)).report(0).iter().skip(1) {
                crate::output::stdout(format_args!("{line}"));
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            crate::output::error(format_args!("longshot-builder dev missing: {}: {e}", log.display()));
            ExitCode::FAILURE
        }
    }
}

/// Runs the command on its arguments (after `missing`).
pub fn run(args: &[String]) -> ExitCode {
    let (image, host) = match args {
        [flag, log] if flag == "--log" => return of_run(Path::new(log)),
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
