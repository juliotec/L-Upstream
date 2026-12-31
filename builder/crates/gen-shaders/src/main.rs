//! `gen-shaders`: Longshot's own shaders compiled, or checked (the `gen_shaders` library; `mise run shaders`).

use gen_shaders::Set;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: gen-shaders [all|fsr3|host|builtin|mods|games] [--check] [--pinned] [--glslang <exe>]
                   [--spirv-val <exe>] [--root <tree>]

  all (the default)  every set, then gen/shaders/STAMP; nothing is written when STAMP says the outputs are current
  --check            compile twice and compare, writing nothing
  --glslang          glslang's program (default: the PATH's glslangValidator, then glslang)
  --pinned           without --glslang: only the version tools.lock pins (LONGSHOT_GLSLANG, the tree's
                     toolchain/glslang, the PATH's); none: exit status 3
  --spirv-val        with --check: validate each FSR 3.1 module with it
  --root             the tree (default: the current folder)";

/// `--pinned`'s exit status when there is none.
const NO_PINNED: u8 = 3;

fn main() -> ExitCode {
    let (mut sets, mut check, mut only_pinned) = (Set::ALL.to_vec(), false, false);
    let (mut glslang, mut spirv_val, mut root) = (None, None, PathBuf::from("."));
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().unwrap_or_else(|| usage(&format!("{arg} needs a value")));
        match arg.as_str() {
            "all" => sets = Set::ALL.to_vec(),
            "--check" => check = true,
            "--pinned" => only_pinned = true,
            "--glslang" => glslang = Some(value()),
            "--spirv-val" => spirv_val = Some(value()),
            "--root" => root = value().into(),
            "--help" | "-h" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            name => match Set::ALL.into_iter().find(|s| s.name() == name) {
                Some(set) => sets = vec![set],
                None => usage(&format!("{name}: no such set or option")),
            },
        }
    }
    let program = |name: &str| gen_shaders::on_path(name).unwrap_or_else(|| usage(&format!("no program {name}")));
    let glslang = match (glslang, only_pinned) {
        (Some(name), _) => program(&name),
        (None, true) => match gen_shaders::pinned(&root) {
            Some(g) => g,
            None => {
                let version = gen_shaders::pinned_version(&root).unwrap_or_else(|| "in tools.lock".into());
                eprintln!("gen-shaders: no glslang {version} (mise run tools)");
                return ExitCode::from(NO_PINNED);
            }
        },
        (None, false) => gen_shaders::any_glslang()
            .unwrap_or_else(|| usage("glslang not found; pass --glslang with its executable path")),
    };
    match run(&root, &glslang, &sets, check, spirv_val.map(|v| program(&v)).as_deref()) {
        Ok(said) => {
            println!("{said}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{}", notice(&e));
            ExitCode::FAILURE
        }
    }
}

/// What a shader answer that failed is worth to whoever ran this: a refused write names the place and gives both ways
/// to fix it, and every other answer is said as it always was.
fn notice(e: &gen_shaders::Error) -> String {
    match e.refused() {
        Some(_) => format!(
            "gen-shaders: this checkout will not hold its shaders: {e}. Its shaders are missing or out of date, and \
             this tree cannot hold them: run `mise run shaders` while the tree is writable, or run it in a writable \
             copy of the tree."
        ),
        None => format!("gen-shaders: {e}"),
    }
}

fn run(
    root: &Path,
    glslang: &Path,
    sets: &[Set],
    check: bool,
    spirv_val: Option<&Path>,
) -> Result<String, gen_shaders::Error> {
    if check {
        let n = gen_shaders::check(root, glslang, sets, spirv_val)?;
        return Ok(format!("{n} shaders compile, the same bytes twice"));
    }
    Ok(match gen_shaders::make(root, glslang, sets)? {
        0 => "gen/shaders: current (STAMP)".into(),
        n => format!("wrote {n} shaders"),
    })
}

fn usage(why: &str) -> ! {
    eprintln!("gen-shaders: {why}\n{USAGE}");
    std::process::exit(2)
}

#[cfg(test)]
mod tests {
    use super::notice;
    use std::path::PathBuf;

    /// A refused write is the tree's news, and the program's reader is a developer: the path, the PC's answer, and both
    /// ways to fix it.
    #[test]
    fn a_refusal_names_the_place_and_gives_both_remedies() {
        let e = gen_shaders::Error::Refused {
            path: PathBuf::from("/tree/gen"),
            why: "Read-only file system (os error 30)".into(),
        };
        let said = notice(&e);
        assert!(said.contains("/tree/gen: Read-only file system (os error 30)"), "the place is named: {said}");
        assert!(said.contains("mise run shaders") && said.contains("writable copy"), "both remedies: {said}");
    }

    /// Anything else keeps the one line this program has always said, with no advice about the tree.
    #[test]
    fn any_other_answer_is_said_as_it_always_was() {
        let other = gen_shaders::Error::Other("gen/shaders.lock: Permission denied (os error 13)".into());
        let said = notice(&other);
        assert_eq!(said, "gen-shaders: gen/shaders.lock: Permission denied (os error 13)");
        assert!(!said.contains("writable") && !said.contains("mise run shaders"), "no advice: {said}");
    }
}
