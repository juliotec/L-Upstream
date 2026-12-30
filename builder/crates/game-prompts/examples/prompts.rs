//! Make a game's button prompts alone, to check them against another build's or to draw one of their pictures by hand:
//!
//! ```text
//! cargo run --release -p game-prompts --example prompts -- <games/id> <romfs> <out folder> [work folder]
//! ```
//!
//! `PROMPTS_DUMP=<folder>`: every face's pictures as PNG too. The work folder (the cache) defaults to `<out folder>/.work`.

use build_assets::prompts::{Options, Sources, make};
use build_core::report::{Format, Reporter, Stage};
use std::path::PathBuf;

fn main() {
    let usage = "prompts <games/id> <romfs> <out> [work]";
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let mut next = || args.next().expect(usage);
    let (package, romfs, out) = (next(), next(), next());
    let work = args.next().unwrap_or_else(|| out.join(".work"));
    let id = package.file_name().expect(usage).to_string_lossy();
    let prompts = game_prompts::of(&id).unwrap_or_else(|| panic!("{id}: no prompts/ in its package"));
    let romfs = build_assets::romfs::Folder::new(&romfs).expect("a romfs folder");
    let cache = build_assets::cache::Cache::open(&work);
    let options = Options {
        jobs: build_core::jobs::chosen(None, std::env::var("LONGSHOT_JOBS").ok().as_deref()).unwrap_or(1),
        dump: std::env::var_os("PROMPTS_DUMP").map(PathBuf::from),
    };
    let report = Reporter::stdout(Format::Text);
    report.stage(Stage::Finish, "prompts");
    let sources = Sources::in_checkout(&package.join("../.."), &id);
    match make(prompts, &romfs, &sources, &out.join("prompts"), &cache, &options, &report) {
        Ok(m) => report.log(format!("made {:?}, kept {:?}", m.made, m.kept)),
        Err(e) => {
            report.error(&e);
            std::process::exit(1);
        }
    }
}
