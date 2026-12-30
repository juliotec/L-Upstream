//! `longshot-builder dev sites --image <dir> --tables <game>`: the build's hook sites read, resolved and placed over the
//! image and its discovery (the same as the lift's: `cfg`, from the image alone), a line each. Exits 1 when a site
//! does not resolve or does not fit, naming it, as the lift would stop.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: longshot-builder dev sites --image <dir> --tables <game>";

struct Args {
    image: PathBuf,
    tables: PathBuf,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let (mut image, mut tables) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let slot = match a.as_str() {
            "--image" => &mut image,
            "--tables" => &mut tables,
            other => return Err(format!("unknown argument {other:?}")),
        };
        *slot = Some(PathBuf::from(it.next().ok_or_else(|| format!("{a} needs a value"))?));
    }
    match (image, tables) {
        (Some(image), Some(tables)) => Ok(Args { image, tables }),
        _ => Err("--image and --tables are each needed".into()),
    }
}

/// Runs the command on its arguments (after `sites`).
pub fn run(args: &[String]) -> ExitCode {
    let args = match parse(args) {
        Ok(a) => a,
        Err(e) => {
            crate::output::error(format_args!("longshot-builder dev sites: {e}\n{USAGE}"));
            return ExitCode::from(2);
        }
    };
    match placed(&args.image, &args.tables) {
        Ok(Some(placement)) => {
            for line in &placement.log {
                crate::output::stdout(format_args!("{line}"));
            }
            crate::output::stdout(format_args!("sites: {} placed", placement.sites.len()));
            ExitCode::SUCCESS
        }
        Ok(None) => {
            crate::output::stdout(format_args!("hooks: no site table for this build: nothing placed"));
            ExitCode::SUCCESS
        }
        Err(e) => {
            crate::output::error(format_args!("longshot-builder dev sites: {e}"));
            ExitCode::FAILURE
        }
    }
}

/// The sites of `tables` for the build in the folder `image`, placed as the lift places them; `None` when no table names
/// the build.
pub fn placed(image: &Path, tables: &Path) -> Result<Option<sites::Placement>, String> {
    let (image, plan) = re_index::facts::discovered(image)?;
    let applied = sites::apply(&sites::Tables::new(tables), &image, &plan).map_err(|e| e.to_string())?;
    Ok(applied.map(|(_, placement)| placement))
}
