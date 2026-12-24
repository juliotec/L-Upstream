//! `mod allow [id] [--grant PERMISSION]... [--mod DIR]`: a mod of the profile trusted, as the game's Mods tab asks
//! it: the builder's own confirmation window shows the mod (its code hash, its files, its permissions) and the
//! player's Accept alone writes anything (the `request_trust` op, `handle::trust`). Its code is accepted and the
//! unsafe tier it requires granted; each `--grant` is one more permission its `mod.toml` declares, granted on Accept
//! too. A coding agent cannot answer the window: the player does.
//!
//! A launcher that asked in its own prompt adds `--yes --sha256 HASH` and names what it showed (`--permissions a,b`):
//! no window, and an unsafe permission it did not name is not granted.
//!
//! `--output json`'s result is the op's (`{"accepted": true|false}`, and with `--yes` the unsafe permissions it requires
//! that were not named, in `"missing"`).

use std::ffi::OsString;
use std::path::Path;

use crate::args::Args;
use crate::cx::BuilderCx;
use crate::error::{Error, Result};
use crate::moddir::ModDir;
use crate::modhook::{self, Request};
use crate::ops::{Caller, Op, TrustArgs};
use crate::out::Out;

/// Runs `mod allow`.
pub(crate) fn run(args: &[OsString], cx: &BuilderCx<'_>, out: &mut Out) -> Result<()> {
    let a = Args::parse("allow", args, &["--yes"], &["--grant", "--permissions", "--mod", "--sha256"])?;
    let id = match a.at_most("allow", 1)?.first() {
        Some(id) => id.clone(),
        None => {
            let dir = Path::new(a.value("--mod").unwrap_or("."));
            ModDir::open(dir)
                .map_err(|_| Error::Usage("mod allow <id>: a mod's id, or run it in the mod's folder".into()))?
                .manifest()?
                .id
                .clone()
        }
    };
    // (--permissions a,b and --grant a --grant b alike)
    let permissions: Vec<String> = a
        .values("--grant")
        .chain(a.values("--permissions").flat_map(|v| v.split(',')))
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .collect();
    let confirmed = a.has("--yes");
    let sha256 = a.value("--sha256").map(str::to_owned);
    if confirmed && sha256.is_none() {
        return Err(Error::Usage("mod allow <id> --yes --sha256 HASH: the content hash the player was shown".into()));
    }
    let args = TrustArgs { id: id.clone(), permissions, confirmed, sha256 };
    let req = Request::new(0, "request_trust", serde_json::to_value(&args).unwrap_or_default());
    let r = modhook::perform(Caller::Cli, &req, Op::RequestTrust(args), cx, &|_| {})?;
    let missing: Vec<&str> = r["missing"].as_array().into_iter().flatten().filter_map(|p| p.as_str()).collect();
    out.line(if r["accepted"] != true {
        format!("{id}: not trusted (the player declined): nothing was written")
    } else if missing.is_empty() {
        format!("{id}: trusted (the player accepted)")
    } else {
        format!("{id}: trusted (the player accepted), but for what was not named: {}", missing.join(", "))
    });
    let accepted = r["accepted"] == true;
    out.result(r);
    if accepted { Ok(()) } else { Err(Error::Failed(format!("{id}: declined"))) }
}

#[cfg(test)]
mod tests {
    use crate::testing::{FakeBuilder, Scratch};

    fn profile(name: &str) -> Scratch {
        let s = Scratch::new(name);
        s.write(
            "mods/code/mod.toml",
            crate::testing::toml_of(
                r#"{"id": "me/code", "name": "Code", "version": "1.0.0", "permissions": ["memory.read"],
                "optionalPermissions": ["storage"]}"#,
            ),
        );
        s.write("mods/code/sites.toml", "[site]\n");
        s.write("profile.json", r#"{"v": 1, "mods": [{"id": "me/code", "path": "mods/code", "on": true}]}"#);
        s
    }

    /// `mod allow <id> --yes` with the permissions named, its result (`{"accepted", "missing"}`).
    fn yes(b: &FakeBuilder, id: &str, hash: &str, names: &str) -> serde_json::Value {
        let (r, text) = b.run(&["allow", id, "--yes", "--sha256", hash, "--permissions", names]);
        assert!(r.is_ok(), "{r:?} {text}");
        let v: serde_json::Value = serde_json::from_str(text.lines().last().expect("a line")).expect("JSON");
        v["result"].clone()
    }

    #[test]
    fn the_players_window_decides() {
        let s = profile("allow");
        let mut b = FakeBuilder::new("allow");
        b.profile_dir = Some(s.path().to_path_buf());
        let (r, text) = b.run(&["allow", "me/code", "--grant", "storage"]);
        assert!(matches!(r, Err(crate::Error::Failed(_))), "{text}");
        assert!(text.contains("declined"), "{text}");
        assert_eq!(b.asked.borrow().len(), 1);
        assert!(!s.path().join(crate::profile::TRUST_FILE).exists());
        b.accept = true;
        let (r, text) = b.run(&["allow", "me/code", "--grant", "storage"]);
        assert!(r.is_ok(), "{text}");
        let t = crate::profile::Trust::read(s.path()).expect("trust");
        assert_eq!(t.granted("me/code", &crate::profile::from_in(s.path(), "me/code")), ["memory.read"]);
        let p = crate::profile::Profile::read(s.path()).expect("profile");
        assert_eq!(p.entry("me/code").expect("entry").granted(), ["storage"]);
        let (r, _) = b.run(&["allow", "me/nope"]);
        assert!(matches!(&r, Err(crate::Error::Op(e)) if e.code == "not_found"));
    }

    #[test]
    fn yes_trusts_without_the_window_only_for_the_files_shown() {
        let s = profile("allow-yes");
        let mut b = FakeBuilder::new("allow-yes");
        b.profile_dir = Some(s.path().to_path_buf());
        // (the window would decline: --yes never asks it)
        let (r, _) = b.run(&["allow", "me/code", "--yes"]);
        assert!(matches!(r, Err(crate::Error::Usage(_))), "--yes needs --sha256");
        let (r, _) = b.run(&["allow", "me/code", "--yes", "--sha256", &"0".repeat(64)]);
        assert!(matches!(&r, Err(crate::Error::Op(e)) if e.code == "content_changed"));
        let hash = crate::hash::of_dir(&s.path().join("mods/code")).expect("hash");
        let (r, _) = b.run(&["allow", "me/code", "--yes", "--sha256", &hash, "--permissions", "nope.nothing"]);
        assert!(matches!(&r, Err(crate::Error::Op(e)) if e.code == "bad_args"), "only permissions the schema has");
        let named = "storage,memory.read";
        let (r, text) = b.run(&["allow", "me/code", "--yes", "--sha256", &hash, "--permissions", named]);
        assert!(r.is_ok(), "{text}");
        assert!(b.asked.borrow().is_empty(), "no window");
        let t = crate::profile::Trust::read(s.path()).expect("trust");
        assert!(t.accepted("me/code", &crate::profile::from_in(s.path(), "me/code")).is_some());
        assert_eq!(t.granted("me/code", &crate::profile::from_in(s.path(), "me/code")), ["memory.read"]);
        let p = crate::profile::Profile::read(s.path()).expect("profile");
        assert_eq!(p.entry("me/code").expect("entry").granted(), ["storage"]);
    }

    const ORIGIN: &str = "net:https://a.example.org";
    const MORE: &str = "net:https://b.example.org";

    /// me/net: a script mod that requires `permissions`, the network when that names it with the LAN optional.
    fn script_profile(name: &str, permissions: &[&str]) -> (Scratch, FakeBuilder, String) {
        let s = Scratch::new(name);
        // (raw memory and the network are never one mod's: mod.toml refuses them together)
        let optional: &[&str] = if permissions.contains(&ORIGIN) { &["net.lan"] } else { &[] };
        let manifest = serde_json::json!({"id": "me/net", "name": "Net", "version": "1.0.0", "api": "0.3",
            "runtime": "js", "entry": "main.js", "permissions": permissions, "optionalPermissions": optional});
        s.write("mods/net/mod.toml", crate::testing::toml_of(&manifest.to_string()));
        s.write("mods/net/main.js", "");
        s.write("profile.json", r#"{"v": 1, "mods": [{"id": "me/net", "path": "mods/net", "on": true}]}"#);
        let mut b = FakeBuilder::new(name);
        b.profile_dir = Some(s.path().to_path_buf());
        b.output = crate::OutputMode::Json;
        let hash = crate::hash::of_dir(&s.path().join("mods/net")).expect("hash");
        (s, b, hash)
    }

    /// What the profile grants me/net, and the trust file grants and confirms its copy.
    fn kept(s: &Scratch) -> [Vec<String>; 3] {
        let from = crate::profile::from_in(s.path(), "me/net");
        let text = std::fs::read(s.path().join(crate::profile::TRUST_FILE)).ok();
        [
            crate::profile::Profile::read(s.path()).expect("profile").entry("me/net").expect("entry").granted(),
            crate::profile::Trust::read(s.path()).expect("trust").granted("me/net", &from),
            api::loader::trust::net_confirmed(text.as_deref(), "me/net", &from),
        ]
    }

    /// A launcher's yes grants what it showed and named, never an unsafe permission it left out, which the reply names.
    #[test]
    fn yes_grants_only_the_unsafe_permissions_named() {
        let (s, mut b, hash) = script_profile("allow-named", &["memory.read", "input.write"]);
        let left = serde_json::json!({"accepted": true, "missing": ["memory.read"]});
        assert_eq!(yes(&b, "me/net", &hash, "input.write"), left);
        assert_eq!(kept(&s), [vec!["input.write".to_owned()], vec![], vec![]]);
        assert_eq!(yes(&b, "me/net", &hash, "input.write"), left, "said again, with nothing more to grant");
        b.output = crate::OutputMode::Text;
        let (_, text) = b.run(&["allow", "me/net", "--yes", "--sha256", &hash]);
        assert!(text.contains("not named: memory.read"), "{text}");
        b.output = crate::OutputMode::Json;
        assert_eq!(yes(&b, "me/net", &hash, "memory.read"), serde_json::json!({"accepted": true}));
        assert_eq!(kept(&s), [vec!["input.write".to_owned()], vec!["memory.read".to_owned()], vec![]]);
        // (the builder's own window lists every one it grants: it still grants them all)
        let (s, mut b, _) = script_profile("allow-window", &["memory.read", "input.write"]);
        b.accept = true;
        let (r, text) = b.run(&["allow", "me/net"]);
        assert!(r.is_ok(), "{r:?} {text}");
        assert_eq!(kept(&s)[1], ["memory.read"]);
    }

    /// The yes to a mod's code carries its `exefs`, named or not: the warning is about that code.
    #[test]
    fn a_yes_to_the_code_carries_its_exefs() {
        let s = profile("allow-exefs");
        let manifest = serde_json::json!({"id": "me/code", "name": "Code", "version": "1.0.0",
            "permissions": ["exefs", "memory.read"]});
        s.write("mods/code/mod.toml", crate::testing::toml_of(&manifest.to_string()));
        s.write("mods/code/exefs/a.ips", "PATCHEOF");
        let mut b = FakeBuilder::new("allow-exefs");
        b.profile_dir = Some(s.path().to_path_buf());
        b.output = crate::OutputMode::Json;
        let hash = crate::hash::of_dir(&s.path().join("mods/code")).expect("hash");
        let left = serde_json::json!({"accepted": true, "missing": ["memory.read"]});
        assert_eq!(yes(&b, "me/code", &hash, ""), left);
        let t = crate::profile::Trust::read(s.path()).expect("trust");
        let from = crate::profile::from_in(s.path(), "me/code");
        assert!(t.accepted("me/code", &from).is_some());
        assert_eq!(t.granted("me/code", &from), ["exefs"]);
    }

    /// The yes to a mod's network is kept where the builder reads it (the trust file's `"net"`, which a game cannot
    /// write), for this copy, so a confined game's builder does not ask it again; the profile's grant beside it.
    #[test]
    fn a_yes_to_the_network_is_the_builders_too() {
        let (s, b, hash) = script_profile("allow-net", &[ORIGIN, MORE]);
        // (the profile grants it already, from the game's prompt: the builder's yes is still to give)
        crate::profile::edit(s.path(), |p| {
            p.entry_mut("me/net").expect("entry").set_granted(&[ORIGIN.to_owned()]);
            Ok(())
        })
        .expect("the profile written");
        // (named with its port, as a mod.toml may: one origin, kept as the manifest writes it)
        yes(&b, "me/net", &hash, &format!("{ORIGIN}:443"));
        assert_eq!(kept(&s), [vec![ORIGIN.to_owned()], vec![], vec![ORIGIN.to_owned()]]);
        // (an optional one is granted; the builder asks about it when the mod does)
        yes(&b, "me/net", &hash, "net.lan");
        assert_eq!(kept(&s), [vec![ORIGIN.to_owned(), "net.lan".to_owned()], vec![], vec![ORIGIN.to_owned()]]);
        // (another, added to the first)
        yes(&b, "me/net", &hash, MORE);
        assert_eq!(kept(&s)[2], [ORIGIN, MORE]);
        assert!(b.asked.borrow().is_empty(), "no window");
        // (another copy: nothing is confirmed for it, and the hash shown before says so)
        s.write("mods/net/main.js", "// changed\n");
        assert_eq!(kept(&s)[2], Vec::<String>::new());
        let (r, _) = b.run(&["allow", "me/net", "--yes", "--sha256", &hash, "--permissions", ORIGIN]);
        assert!(matches!(&r, Err(crate::Error::Op(e)) if e.code == "content_changed"));
        assert_eq!(kept(&s)[2], Vec::<String>::new());
    }

    /// The builder's own window says the network it confirms, one the profile grants already too, and a decline keeps
    /// nothing.
    #[test]
    fn the_window_says_the_network_it_confirms() {
        let (s, mut b, _) = script_profile("allow-net-window", &[ORIGIN]);
        let (r, _) = b.run(&["allow", "me/net", "--grant", ORIGIN]);
        assert!(r.is_err(), "declined");
        assert_eq!(kept(&s), [vec![], vec![], vec![]] as [Vec<String>; 3]);
        assert!(b.asked.borrow()[0].body.contains("network"), "{}", b.asked.borrow()[0].body);
        b.accept = true;
        crate::profile::edit(s.path(), |p| {
            p.entry_mut("me/net").expect("entry").set_granted(&[ORIGIN.to_owned()]);
            Ok(())
        })
        .expect("the profile written");
        let (r, text) = b.run(&["allow", "me/net", "--grant", ORIGIN]);
        assert!(r.is_ok(), "{r:?} {text}");
        assert_eq!(kept(&s)[2], [ORIGIN]);
        assert!(b.asked.borrow()[1].body.contains("network"), "{}", b.asked.borrow()[1].body);
    }

    /// `installed` says which network permissions the builder would still ask about.
    #[test]
    fn installed_says_what_network_is_confirmed() {
        let (_s, b, hash) = script_profile("allow-net-installed", &[ORIGIN]);
        let net = |b: &FakeBuilder| {
            let (r, text) = b.run(&["installed"]);
            assert!(r.is_ok(), "{r:?} {text}");
            let v: serde_json::Value = serde_json::from_str(text.lines().last().expect("a line")).expect("JSON");
            let mods = v["result"]["mods"].as_array().expect("its mods").clone();
            mods.into_iter().find(|m| m["id"] == "me/net").expect("its row")["trust"]["net"].clone()
        };
        assert_eq!(net(&b), serde_json::json!({"required": [ORIGIN], "confirmed": [], "missing": [ORIGIN]}));
        let (r, text) = b.run(&["allow", "me/net", "--yes", "--sha256", &hash, "--permissions", ORIGIN]);
        assert!(r.is_ok(), "{r:?} {text}");
        assert_eq!(net(&b), serde_json::json!({"required": [ORIGIN], "confirmed": [ORIGIN], "missing": []}));
    }

    /// A mod of the emulators' layout with code is trusted by its folder, with no mod.toml and no entry: the hash a
    /// launcher names is its code's, in bare hex.
    #[test]
    fn an_emulator_mods_code_is_trusted_as_it_is() {
        let s = Scratch::new("allow-plain");
        s.write("mods/My Mod/exefs/a.ips", "PATCHEOF");
        let mut b = FakeBuilder::new("allow-plain");
        b.profile_dir = Some(s.path().to_path_buf());
        let hash = api::loader::code_hash(&[("exefs/a.ips".into(), b"PATCHEOF".to_vec())]);
        let (r, _) = b.run(&["allow", "local/My Mod", "--yes", "--sha256", "sha256:0"]);
        assert!(matches!(&r, Err(crate::Error::Op(e)) if e.code == "content_changed"));
        let shown = hash.trim_start_matches("sha256:");
        let (r, text) = b.run(&["allow", "local/My Mod", "--yes", "--sha256", shown]);
        assert!(r.is_ok(), "{text}");
        let found = code_mods::find(s.path(), None);
        let t = crate::profile::Trust::read(s.path()).expect("trust");
        assert_eq!(t.accepted("local/My Mod", &found[0].from), Some(hash));
    }
}
