//! The menu's Restart now is the builder's: the game asks the builder that started it, over its channel
//! ([`crate::builder_link`]), to start it again (`restart`), then exits normally (`game_restart_via_builder`, asked by
//! `host/hos_close.c`). The game never starts itself. `args.build` asks for a build first: the Mods tab's changes
//! include a mod whose code waits for one (a code mod turned on, its code accepted or changed:
//! `api::loader::Loader::rebuild_needed`), or a code mod installed, removed or trusted on the Get mods page. Switching
//! a mod of patches built in behind a switch, a mod's own sites, files or scripts needs no build.

use core::ffi::c_int;

use serde_json::{Value, json};

/// The `restart` request's arguments: a build first when anything waits for one (`rebuild`, its reasons).
#[must_use]
pub fn restart_args(rebuild: &[String]) -> Value {
    json!({ "build": !rebuild.is_empty() })
}

/// Whether the builder that took a `restart` (`answer`, to the request's `asked` arguments) builds the game first:
/// its answer's `build`, else what was asked. The answer also names the builder's PID for a Windows foreground
/// handoff, with 0 used when no handoff is available. The error's text when the builder did not take the restart.
fn restart_taken(asked: &Value, answer: Result<Value, String>) -> Result<(bool, u32), String> {
    let r = answer?;
    let wanted = asked["build"].as_bool().unwrap_or(false);
    let pid = r
        .get("builder_pid")
        .and_then(Value::as_u64)
        .and_then(|pid| u32::try_from(pid).ok())
        .filter(|&pid| pid != u32::MAX) // ASFW_ANY is never a valid handoff.
        .unwrap_or(0);
    Ok((r.get("build").and_then(Value::as_bool).unwrap_or(wanted), pid))
}

/// `restart` over the run's channel ([`crate::builder_link`]).
fn ask_builder(args: &Value) -> Result<(bool, u32), String> {
    let Some(l) = crate::builder_link::link() else {
        return Err("the game has no channel to its builder".into());
    };
    if !crate::mods_store::set_mods_settled(l) {
        return Err("the builder did not answer the Mods tab's last switch".into());
    }
    restart_taken(args, l.call("restart", args.clone()).map_err(|e| e.to_string()))
}

/// 1 when the builder starts the game again (the host then exits with 0), else 0 (the host only exits). The host's
/// close of the window for a restart (`host/hos_close.c`), any thread.
#[unsafe(no_mangle)]
pub extern "C" fn game_restart_via_builder() -> c_int {
    c_int::from(restart(false).is_some())
}

/// Windows window close: -1 when refused, 0 when accepted without a foreground handoff, else the builder's PID.
#[cfg(windows)]
#[unsafe(no_mangle)]
pub extern "C" fn game_restart_window(foreground: c_int) -> i64 {
    restart(foreground != 0).map_or(-1, i64::from)
}

/// The pack the next restart switches to (`modsHost.switchPack`), taken by it.
static PACK: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The next restart into the pack whose folder is `pack` (`""`: the player's own profile). `false`, nothing noted, when
/// that is what this start plays (`played`: its pack's folder).
#[must_use]
pub fn set_pack(pack: &str, played: Option<&std::path::Path>) -> bool {
    let now = played.and_then(std::path::Path::file_name).map(|n| n.to_string_lossy()).unwrap_or_default();
    if now == pack {
        return false;
    }
    *PACK.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(pack.to_owned());
    true
}

/// The builder's `packs` (`modsHost.packs`): whether one is being asked, and the newest answer.
static PACKS: std::sync::Mutex<(bool, Option<Result<Value, String>>)> = std::sync::Mutex::new((false, None));

/// The installed packs as the builder lists them: a fresh answer asked for on a thread when `ask` and none is being
/// asked (the last one let go), the newest answer once it is in.
pub fn packs(ask: bool) -> Option<Result<Value, String>> {
    let mut st = PACKS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if ask && !st.0 {
        st.0 = true;
        st.1 = None;
        let asked = std::thread::Builder::new().name("packs".into()).spawn(|| {
            let answer = match crate::builder_link::link() {
                None => Err("the game has no channel to its builder".to_owned()),
                Some(l) if !l.serves("packs") => Err("this builder lists no packs".to_owned()),
                Some(l) => l.call("packs", json!({})).map_err(|e| e.to_string()),
            };
            *PACKS.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = (false, Some(answer));
        });
        if let Err(e) = asked {
            *st = (false, Some(Err(e.to_string())));
        }
    }
    st.1.clone()
}

fn restart(foreground: bool) -> Option<u32> {
    let mut rebuild = crate::mods_host::latest(false).rebuild.clone();
    // (a code mod installed, removed or trusted on the Get mods page: the builder builds it in)
    if crate::mods_store::wants_build() {
        rebuild.push("the Get mods page's changes".into());
    }
    let mut args = restart_args(&rebuild);
    if foreground {
        args["foreground"] = json!(true);
    }
    // (`modsHost.switchPack`: into another pack, or the player's own profile; a switch the builder refuses (the pack
    // removed since, or not fitting) said, and the game started again as it is)
    let pack = PACK.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
    let asked = match pack {
        Some(pack) => {
            let mut into = args.clone();
            into["pack"] = json!(pack);
            match ask_builder(&into) {
                Ok(taken) => {
                    host_sys::log::info(&format!("restart: into the pack {pack:?} (\"\": the player's own profile)"));
                    Ok(taken)
                }
                Err(e) => {
                    host_sys::log::warn(&format!(
                        "restart: the switch to the pack {pack:?} was refused ({e}): as it is"
                    ));
                    ask_builder(&args)
                }
            }
        }
        None => ask_builder(&args),
    };
    let (build, pid) = match asked {
        Ok(taken) => taken,
        Err(e) => {
            host_sys::log::info(&format!("restart: not taken: {e}"));
            return None;
        }
    };
    match build {
        true => host_sys::log::info(&format!(
            "restart: the builder builds the game ({}) and starts it again",
            rebuild.join(", ")
        )),
        false if !rebuild.is_empty() => host_sys::log::info(&format!(
            "restart: the builder starts the game again without the build it needs ({}): start it with play to \
             apply that",
            rebuild.join(", ")
        )),
        false => host_sys::log::info("restart: the builder starts the game again"),
    }
    Some(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restart_asks_a_build_only_when_something_waits_for_one() {
        assert_eq!(restart_args(&[]), json!({"build": false}));
        assert_eq!(restart_args(&["a/code".to_owned()]), json!({"build": true}));
    }

    /// `modsHost.switchPack` into what is played already asks for nothing; into another, the restart takes it.
    #[test]
    fn a_switch_to_the_pack_played_notes_nothing() {
        let taken = || PACK.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        let story = std::path::Path::new("/p/modpacks/local.story");
        for (pack, played) in [("local.story", Some(story)), ("", None)] {
            assert!(!set_pack(pack, played), "{pack:?} is played");
            assert_eq!(taken(), None);
        }
        for (pack, played) in [("", Some(story)), ("local.story", None), ("local.other", Some(story))] {
            assert!(set_pack(pack, played));
            assert_eq!(taken().as_deref(), Some(pack));
        }
    }

    #[test]
    fn the_builder_s_answer_says_whether_it_builds() {
        let build = json!({"build": true});
        assert_eq!(restart_taken(&build, Ok(json!({}))), Ok((true, 0)), "taken as asked");
        assert_eq!(restart_taken(&build, Ok(json!({"build": false, "builder_pid": 42}))), Ok((false, 42)));
        assert_eq!(restart_taken(&build, Ok(json!({"builder_pid": u32::MAX}))), Ok((true, 0)));
        assert_eq!(restart_taken(&json!({"build": false}), Ok(json!({}))), Ok((false, 0)));
        assert!(restart_taken(&build, Err("refused".into())).is_err(), "not taken: the game only exits");
    }
}
