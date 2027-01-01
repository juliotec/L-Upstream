use std::borrow::Cow;
use std::sync::{Arc, LazyLock, Mutex};

use super::*;
use crate::disk::{EditLock, Entry, FaultDisk, Locking, MemDisk, Taker};
use crate::mods::{Manifest, ModCx, ModError};
use crate::script::StartError;
use crate::value::Value;

/// The `"from"` of the mod folder `dir` on `disk`, as the loader reads it (B6: what a trust file's entry must name).
fn disk_from(disk: &dyn Disk, dir: &str) -> String {
    code_mods::from_content(&code_mods::InTree { tree: &exefs::DiskTree(disk), dir: Path::new(dir) })
}

/// The `"from"` of the mod folder `dir` on the real disk.
fn fs_from(dir: &Path) -> String {
    code_mods::from_content(&code_mods::InTree { tree: &code_mods::Fs, dir })
}

#[derive(Default)]
struct Scripts {
    observe_travel: Option<game_core::travel::Ticket>,
    at_permission: Vec<game_core::travel::TicketState>,
    started: Vec<String>,
    stopped: Vec<String>,
    fired: Vec<(u16, Option<String>)>,
    on_permission: Option<fn()>,
    reap: Vec<(ModId, crate::script::Stop)>,
    fail: Option<String>,
    /// What the entry of `fail` threw, when not "its entry threw".
    fail_why: Option<String>,
    /// What a reload's `check` gives (`None`: the new code compiles).
    check_fails: Option<String>,
    /// What the loader asked, in order: `fire <path> <to>`, `take <id>`, `stop <id>`, `start <id>`.
    calls: Vec<String>,
    /// What `take_kept` gives.
    kept: Vec<(String, Result<crate::value::Json, String>)>,
    /// A mod whose `dev.reloading` listener faults it out.
    faults_on_reloading: Option<String>,
    /// Mods stopped by their faults, waiting for the reap.
    faulted: Vec<String>,
}

impl ScriptHost for Scripts {
    fn start(&mut self, _: &MainThread, _: &mut Services, m: &ScriptMod) -> Result<(), StartError> {
        if self.fail.as_deref() == Some(m.id.as_str()) {
            return Err(StartError(self.fail_why.clone().unwrap_or_else(|| "its entry threw".into())));
        }
        self.started.push(m.id.to_string());
        self.calls.push(format!("start {}", m.id));
        self.faulted.retain(|f| f != m.id.as_str());
        Ok(())
    }
    fn check(&mut self, m: &ScriptMod) -> Result<(), String> {
        self.calls.push(format!("check {}", m.id));
        self.check_fails.clone().map_or(Ok(()), Err)
    }
    fn frame_begin(&mut self, _: &MainThread, _: u64) {}
    fn fire(&mut self, _: &MainThread, _: &mut Services, event: u16, _: &Value, to: Option<&ModId>) {
        self.fired.push((event, to.map(ToString::to_string)));
        let path = crate::bindings::EVENTS[usize::from(event)].path;
        if path == "permissions.changed" {
            if let Some(check) = self.on_permission {
                check();
            }
            if let Some(ticket) = self.observe_travel {
                self.at_permission.push(game_core::travel::ticket_state(ticket));
            }
        }
        if matches!(path, "dev.reloading" | "stopping") {
            let to = to.map_or("all", ModId::as_str);
            self.calls.push(format!("fire {path} {to}"));
            if path == "dev.reloading" && self.faults_on_reloading.as_deref() == Some(to) {
                self.faulted.push(to.to_owned());
                self.reap.push((ModId::new(to), crate::script::Stop::plain("its listener threw 3 times")));
            }
        }
    }
    fn settle(&mut self, _: &MainThread, _: &mut Services) {}
    fn frame_end(&mut self, _: &MainThread) {}
    fn stop(&mut self, _: &MainThread, id: &ModId, why: &str) {
        self.stopped.push(id.to_string());
        self.calls.push(format!("stop {id}"));
        self.reap.push((id.clone(), crate::script::Stop::plain(why)));
    }
    fn reap(&mut self, _: &MainThread) -> Vec<(ModId, crate::script::Stop)> {
        std::mem::take(&mut self.reap)
    }
    fn take_kept(&mut self, id: &ModId) -> Vec<(String, Result<crate::value::Json, String>)> {
        self.calls.push(format!("take {id}"));
        std::mem::take(&mut self.kept)
    }
    fn stopped(&self, id: &ModId) -> bool {
        self.faulted.iter().any(|f| f == id.as_str())
    }
}

fn no_switch(_: &str) -> Option<String> {
    None
}

fn confined() -> bool {
    true
}

fn not_sandboxed() -> bool {
    false
}

pub(super) fn config(disk: &Arc<MemDisk>, native: &'static [NativeMod]) -> LoaderConfig {
    LoaderConfig {
        disk: Arc::clone(disk) as Arc<dyn Disk>,
        packages: Arc::new(NoPackages),
        game_dir: "/g".into(),
        profile: Some("/p".into()),
        dev_mods: Vec::new(),
        pack_uses: Vec::new(),
        cache_dir: "/g/modcache".into(),
        longshot: Some(Version::new(0, 9, 0)),
        nightly: None,
        api: (0, 3),
        game: None,
        game_build: None,
        features: Vec::new(),
        system_table: SystemTable::default(),
        native,
        safe_start: false,
        switch: no_switch,
        confined,
        held_why: String::new,
        sandboxed: not_sandboxed,
        trust_request: None,
        systems_off: Vec::new(),
    }
}

fn script_mod(id: &str, perms: &str) -> String {
    format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"0.3\"\nruntime = \"js\"\nentry = \"main.js\"\n\
         permissions = [{perms}]\n"
    )
}

/// The services as they are with the Mods tab drawing the permission prompt.
fn prompting(services: &Services) {
    use crate::services::host::{Drawn, Hosts};
    services.set_hosts(Hosts { drawn: Drawn { prompts: true, ..Drawn::default() }, ..Hosts::default() });
}

/// A player's script in a game the sandbox could not confine is held with the sandbox's own reason (what was not
/// confined and what lets it), not a general line.
#[test]
fn a_script_held_by_the_sandbox_says_the_sandboxs_reason() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/lib/mod.toml", script_mod("a/lib", ""));
    disk.put("/p/mods/a/lib/main.js", "");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/lib\",\"on\":true}]}");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(LoaderConfig {
        confined: || false,
        held_why: || "user namespaces are blocked (sysctl user.max_user_namespaces=0)".to_owned(),
        ..config(&disk, &[])
    });
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    let row = &l.rows()[l.row("a/lib").unwrap()];
    assert_eq!(row.state, State::Cannot);
    assert!(row.why.contains("user.max_user_namespaces=0"), "{}", row.why);
}

/// A service of a package's own that notes who lost `state.write`, each frame it is told of the switches.
struct Withdrawals;

thread_local! {
    static WITHDRAWN: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl crate::services::GameService for Withdrawals {
    fn permissions(&self, services: &Services, _main: &MainThread) {
        let perms = services.perms.borrow();
        let lost = perms.changes_to(crate::bindings::Permission::StateWrite).filter(|(_, granted)| !granted);
        WITHDRAWN.with_borrow_mut(|w| w.extend(lost.map(|(owner, _)| owner.to_owned())));
    }
}

#[test]
fn a_packages_service_hears_a_withdrawal_before_the_loaders_permission_callbacks_even_on_regrant() {
    let disk = Arc::new(MemDisk::new());
    profile(&disk, &[("a/both", true)]);
    disk.put(
        "/p/mods/a/both/mod.toml",
        script_mod("a/both", "") + "multiplayer = \"all\"\noptionalPermissions = [\"state.write\"]\n",
    );
    disk.put("/p/mods/a/both/main.js", "");
    let main = MainThread::for_tests();
    let mut services = Services::new(crate::services::ServicesConfig {
        own: || crate::bindings::GameServices {
            all: std::rc::Rc::new([std::rc::Rc::new(Withdrawals)]),
            ..Default::default()
        },
        ..Services::config_for_tests(Arc::clone(&disk) as Arc<dyn Disk>)
    });
    let mut loader = Loader::new(config(&disk, &[]));
    loader.start(&main, &mut services);
    let mut scripts = Scripts::default();
    frames(&mut loader, &mut services, &mut scripts);
    let switch = |on| Edit::Permission { id: "a/both".into(), name: "state.write".into(), on };
    for regrant in [false, true] {
        loader.tab().edit(switch(true));
        loader.frame(&main, &mut services, &mut scripts);
        assert!(services.perms.borrow().has("a/both", "state.write"));
        WITHDRAWN.with_borrow_mut(Vec::clear);
        scripts.on_permission =
            Some(|| assert_eq!(WITHDRAWN.with_borrow(Vec::clone), ["a/both"], "before the loader delivers the change"));
        scripts.fired.clear();
        loader.tab().edit(switch(false));
        if regrant {
            loader.tab().edit(switch(true));
        }
        loader.frame(&main, &mut services, &mut scripts);
        let changes = scripts
            .fired
            .iter()
            .filter(|(n, _)| crate::bindings::EVENTS[usize::from(*n)].path == "permissions.changed");
        assert_eq!(changes.count(), 1 + usize::from(regrant));
        scripts.on_permission = None;
        assert_eq!(services.perms.borrow().has("a/both", "state.write"), regrant);
    }
}

#[test]
fn rows_follow_the_list_and_scripts_start_one_a_frame() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/hud/mod.toml", script_mod("a/hud", "\"storage\""));
    disk.put("/p/mods/a/lib/mod.toml", script_mod("a/lib", ""));
    disk.put("/p/mods/grass/romfs/x.bin", "x");
    disk.put("/p/mods/elsewhere/mod.toml", script_mod("b/other", "")); // (directly in mods/: any id)
    disk.put("/p/mods/c/wrong/mod.toml", script_mod("c/right", "")); // (misplaced)
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"a/hud\",\"on\":true,\"granted\":[\"storage\"]},{\"id\":\"a/lib\",\"on\":true}],\"later\":1}",
    );
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let ids: Vec<&str> = l.rows().iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["a/hud", "a/lib", "b/other", "local/c/wrong", "local/grass"]);
    let state = |l: &Loader, id: &str| l.rows()[l.row(id).unwrap()].state;
    assert_eq!(state(&l, "a/hud"), State::Pending);
    assert_eq!(state(&l, "b/other"), State::Off, "a manifest mod the list does not name is off");
    assert_eq!(state(&l, "local/c/wrong"), State::Broken);
    assert!(l.loads("local/grass"));
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    assert_eq!(s.started, ["a/hud", "a/lib"], "in load order, one a frame");
    assert_eq!(state(&l, "a/hud"), State::Running);
    let snap = l.tab().snapshot(false);
    assert_eq!(snap.rows.len(), 5);
    assert_eq!(snap.rows[0].note, "Running.");
}

/// The start's count ([`TabSnapshot::startup_failed`]): the mods on that did not load or start, given once every mod
/// has had its start. A switch is not a failure, made while others are still starting or later.
#[test]
fn the_starts_failures_are_counted_once_every_mod_has_had_its_start() {
    let disk = Arc::new(MemDisk::new());
    for id in ["a/lib", "a/user", "a/base", "a/after", "a/bad", "a/off"] {
        disk.put(format!("/p/mods/{id}/main.js"), "");
    }
    for id in ["a/lib", "a/base", "a/bad", "a/off"] {
        disk.put(format!("/p/mods/{id}/mod.toml"), script_mod(id, ""));
    }
    disk.put("/p/mods/a/user/mod.toml", script_mod("a/user", "") + "dependencies = [\"a/lib\"]\n");
    disk.put("/p/mods/a/after/mod.toml", script_mod("a/after", "") + "dependencies = [\"a/base\"]\n");
    disk.put("/p/mods/a/needs/mod.toml", script_mod("a/needs", "") + "dependencies = [\"a/missing\"]\n");
    disk.put("/p/mods/a/needs/main.js", "");
    disk.put("/p/mods/a/waits/mod.toml", script_mod("a/waits", "\"input.write\""));
    disk.put("/p/mods/a/waits/main.js", "");
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"a/lib\",\"on\":true},{\"id\":\"a/user\",\"on\":true},{\"id\":\"a/base\",\"on\":true},\
         {\"id\":\"a/after\",\"on\":true},{\"id\":\"a/bad\",\"on\":true},{\"id\":\"a/needs\",\"on\":true},\
         {\"id\":\"a/waits\",\"on\":true},{\"id\":\"a/off\",\"on\":false}]}",
    );
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    prompting(&services);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    assert_eq!(l.tab().snapshot(false).startup_failed, None, "none has had its start");
    let mut s = Scripts { fail: Some("a/bad".into()), ..Scripts::default() };
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    assert_eq!(s.started, ["a/lib", "a/user"]);
    // (while others still start: a/lib off stops a/user, which had started, and a/base off before a/after's turn)
    l.tab().edit(Edit::Switch { id: "a/lib".into(), on: false });
    l.tab().edit(Edit::Switch { id: "a/base".into(), on: false });
    assert_eq!(l.tab().snapshot(false).startup_failed, None, "others still to start");
    for _ in 0..6 {
        l.frame(&main, &mut services, &mut s);
    }
    let state = |l: &Loader, id: &str| l.rows()[l.row(id).unwrap()].state;
    assert_eq!(state(&l, "a/user"), State::NotLoaded);
    assert_eq!(state(&l, "a/after"), State::NotLoaded);
    // (a/bad's entry threw and a/needs lacks a mod; a/waits waits for the player and a/off is off)
    assert_eq!(l.tab().snapshot(false).startup_failed, Some(2));
    // (nor does a switch afterwards move it)
    l.tab().edit(Edit::Switch { id: "a/bad".into(), on: false });
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.tab().snapshot(false).startup_failed, Some(2));
}

/// A mod that failed and is switched off while others still start is off, not a failure to tell of: one the start ruled
/// out, and one whose own start failed.
#[test]
fn a_failed_mod_switched_off_before_the_count_is_given_is_left_out() {
    let disk = Arc::new(MemDisk::new());
    for id in ["a/bad", "a/one", "a/two", "a/needs", "a/kept"] {
        disk.put(format!("/p/mods/{id}/main.js"), "");
    }
    for id in ["a/bad", "a/one", "a/two"] {
        disk.put(format!("/p/mods/{id}/mod.toml"), script_mod(id, ""));
    }
    for id in ["a/needs", "a/kept"] {
        disk.put(format!("/p/mods/{id}/mod.toml"), script_mod(id, "") + "dependencies = [\"a/missing\"]\n");
    }
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"a/bad\",\"on\":true},{\"id\":\"a/one\",\"on\":true},{\"id\":\"a/two\",\"on\":true},\
         {\"id\":\"a/needs\",\"on\":true},{\"id\":\"a/kept\",\"on\":true}]}",
    );
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts { fail: Some("a/bad".into()), ..Scripts::default() };
    l.frame(&main, &mut services, &mut s);
    assert_eq!(l.rows()[l.row("a/bad").unwrap()].state, State::Failed);
    l.tab().edit(Edit::Switch { id: "a/bad".into(), on: false });
    l.tab().edit(Edit::Switch { id: "a/needs".into(), on: false });
    assert_eq!(l.tab().snapshot(false).startup_failed, None, "others still to start");
    for _ in 0..4 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(s.started, ["a/one", "a/two"]);
    assert_eq!(l.tab().snapshot(false).startup_failed, Some(1), "a/kept alone");
}

#[test]
fn a_mod_without_its_grant_waits_and_the_prompt_asks() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/hud/mod.toml", script_mod("a/hud", "\"storage\", \"input.write\""));
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/hud\",\"on\":true}]}");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    prompting(&services);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let r = &l.rows()[0];
    assert_eq!(r.state, State::Waits);
    // (a medium one: the low one beside it is asked too, as the mod is not quiet)
    assert!(r.why.starts_with("it waits for the player to grant: storage, input.write."), "{}", r.why);
    let prompt = l.tab().snapshot(false).prompt.clone().expect("the game asks");
    assert_eq!(prompt.mod_id, "a/hud");
    services.perms.borrow().answer(prompt.serial, true);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    assert_eq!(s.started, ["a/hud"]);
    assert_eq!(granted_in_file(&disk, "a/hud"), ["input.write", "storage"]);
}

/// A script mod with a file of its own that the game would be served.
fn script_and_files(disk: &MemDisk, id: &str, perms: &str, more: &str) {
    disk.put(format!("/p/mods/{id}/mod.toml"), script_mod(id, perms) + more);
    disk.put(format!("/p/mods/{id}/main.js"), "");
    disk.put(format!("/p/mods/{id}/romfs/{id}.bin"), id);
}

/// Which of the mods `ids` ([`script_and_files`]) have their file served.
fn files_served(l: &mut Loader, disk: &MemDisk, ids: &[&str]) -> Vec<String> {
    let layers = content::layers::Layers::new();
    l.publish_layers(&layers, None, None);
    ids.iter().filter(|id| served(&layers, disk, &format!("{id}.bin")).is_some()).map(|id| (*id).to_owned()).collect()
}

/// A mod that waits for a permission is held whole: none of its files are served while its script waits, and neither
/// it nor a mod that needs it loads. The prompt asks; the others load; the count of failed starts leaves both out.
#[test]
fn a_mod_that_waits_for_a_permission_has_no_part_of_it_in_the_game() {
    let disk = Arc::new(MemDisk::new());
    script_and_files(&disk, "a/waits", "\"input.write\"", "");
    script_and_files(&disk, "a/needs", "", "dependencies = [\"a/waits\"]\n");
    script_and_files(&disk, "a/further", "", "dependencies = [\"a/needs\"]\n");
    script_and_files(&disk, "a/other", "", "");
    let ids = ["a/waits", "a/needs", "a/further", "a/other"];
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"a/waits\",\"on\":true},{\"id\":\"a/needs\",\"on\":true},\
         {\"id\":\"a/further\",\"on\":true},{\"id\":\"a/other\",\"on\":true}]}",
    );
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    prompting(&services);
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(ids.map(|id| l.loads(id)), [false, false, false, true]);
    assert_eq!(ids.map(|id| l.switch_on(id)), [false, false, false, true], "nor is its code's switch on");
    assert_eq!(files_served(&mut l, &disk, &ids), ["a/other"]);
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    for _ in 0..5 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(s.started, ["a/other"]);
    let row = |id: &str| &l.rows()[l.row(id).unwrap()];
    assert_eq!(row("a/waits").state, State::Waits, "{}", row("a/waits").why);
    for id in ["a/needs", "a/further"] {
        assert_eq!(row(id).state, State::NotLoaded, "{id}: {}", row(id).why);
        assert_eq!(row(id).why, "it needs a/waits, which waits for your permission", "{id}");
    }
    let snap = l.tab().snapshot(false);
    assert_eq!(snap.prompt.as_ref().map(|p| p.mod_id.as_str()), Some("a/waits"));
    assert_eq!(snap.startup_failed, Some(0), "the player has something to answer, nothing failed");
    assert_eq!(ids.map(|id| l.loads(id)), [false, false, false, true], "while it waits, as at the start");
    assert_eq!(files_served(&mut l, &disk, &ids), ["a/other"]);
}

/// Allow for a held mod whose files the start serves: nothing of it joins the running game, the restart is offered, and
/// the next start has it whole, with the mod that needs it.
#[test]
fn a_held_mod_with_files_that_is_allowed_loads_whole_at_the_next_start() {
    let disk = Arc::new(MemDisk::new());
    script_and_files(&disk, "a/waits", "\"input.write\"", "");
    script_and_files(&disk, "a/needs", "", "dependencies = [\"a/waits\"]\n");
    let ids = ["a/waits", "a/needs"];
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/waits\",\"on\":true},{\"id\":\"a/needs\",\"on\":true}]}");
    let main = MainThread::for_tests();
    let start = |disk: &Arc<MemDisk>| {
        let mut services = Services::for_tests(Arc::clone(disk) as Arc<dyn Disk>);
        prompting(&services);
        let mut l = Loader::new(config(disk, &[]));
        l.scan();
        let files = files_served(&mut l, disk, &ids);
        l.start(&main, &mut services);
        (l, services, files)
    };
    let (mut l, mut services, files) = start(&disk);
    assert!(files.is_empty(), "{files:?}");
    assert_eq!(l.changed(), 0, "nothing to restart for before the answer");
    let prompt = l.tab().snapshot(false).prompt.clone().expect("the game asks");
    services.perms.borrow().answer(prompt.serial, true);
    let mut s = Scripts::default();
    for _ in 0..5 {
        l.frame(&main, &mut services, &mut s);
    }
    assert!(s.started.is_empty(), "its script never runs without its files: {:?}", s.started);
    assert_ne!(l.changed(), 0, "the restart is offered");
    let i = l.row("a/waits").unwrap();
    assert!(l.rows()[i].why.contains("next start"), "{}", l.rows()[i].why);
    assert!(!l.loads("a/waits"));
    let (mut l, mut services, files) = start(&disk);
    assert_eq!(files, ids);
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(s.started, ids);
    assert_eq!(l.changed(), 0);
}

/// Allow for a held mod of scripts alone: it starts in this run, and after it the mods that need it.
#[test]
fn a_held_script_that_is_allowed_starts_now_and_what_needs_it_after_it() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/needs/mod.toml", script_mod("a/needs", "") + "dependencies = [\"a/waits\"]\n");
    disk.put("/p/mods/a/needs/main.js", "");
    disk.put("/p/mods/a/waits/mod.toml", script_mod("a/waits", "\"input.write\""));
    disk.put("/p/mods/a/waits/main.js", "");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/needs\",\"on\":true},{\"id\":\"a/waits\",\"on\":true}]}");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    prompting(&services);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert!(s.started.is_empty(), "{:?}", s.started);
    let prompt = l.tab().snapshot(false).prompt.clone().expect("the game asks");
    services.perms.borrow().answer(prompt.serial, true);
    for _ in 0..5 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(s.started, ["a/waits", "a/needs"]);
    assert_eq!(l.changed(), 0, "no restart is needed");
}

/// Not now: nothing of the mod joins for the session, whatever else is switched, and it is not asked again by itself.
/// Switched off and on, it asks again.
#[test]
fn a_held_mod_that_is_refused_stays_out_until_it_is_switched_on_again() {
    let disk = Arc::new(MemDisk::new());
    for (id, perms) in [("a/waits", "\"input.write\""), ("a/other", "")] {
        disk.put(format!("/p/mods/{id}/mod.toml"), script_mod(id, perms));
        disk.put(format!("/p/mods/{id}/main.js"), "");
    }
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/waits\",\"on\":true},{\"id\":\"a/other\",\"on\":true}]}");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    prompting(&services);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    let prompt = l.tab().snapshot(false).prompt.clone().expect("the game asks");
    services.perms.borrow().answer(prompt.serial, false);
    let mut frames = |l: &mut Loader, services: &mut Services, edit: Option<(&str, bool)>| {
        if let Some((id, on)) = edit {
            l.tab().edit(Edit::Switch { id: id.into(), on });
        }
        let _ = l.tab().snapshot(true);
        for _ in 0..4 {
            l.frame(&main, services, &mut s);
        }
        // (the tab open: its rows and prompt are made again each frame)
        (s.started.clone(), l.tab().snapshot(true).prompt.is_some())
    };
    assert_eq!(frames(&mut l, &mut services, None), (vec!["a/other".to_owned()], false));
    assert_eq!(frames(&mut l, &mut services, Some(("a/other", false))), (vec!["a/other".to_owned()], false));
    assert_eq!(l.rows()[l.row("a/waits").unwrap()].state, State::Waits);
    assert_eq!(frames(&mut l, &mut services, Some(("a/waits", false))), (vec!["a/other".to_owned()], false));
    assert_eq!(frames(&mut l, &mut services, Some(("a/waits", true))), (vec!["a/other".to_owned()], true));
}

/// A held mod with saves of its own: this run plays the player's own saves, and its question and its row say so.
#[test]
fn a_held_mod_with_its_own_saves_says_whose_saves_this_run_uses() {
    let disk = Arc::new(MemDisk::new());
    script_and_files(&disk, "a/waits", "\"input.write\"", "saves = \"separate\"\n");
    script_and_files(&disk, "a/plain", "\"input.write\"", "");
    // (one that keeps what it changes in the save plays in a folder of its own too: it never joins the player's)
    disk.put("/p/mods/a/flags/mod.toml", script_mod("a/flags", "\"save.flags\""));
    disk.put("/p/mods/a/flags/main.js", "");
    profile(&disk, &[("a/waits", true), ("a/plain", true), ("a/flags", true)]);
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    prompting(&services);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let mut says = Vec::new();
    for _ in 0..3 {
        let snap = l.tab().snapshot(false);
        let p = snap.prompt.clone().expect("the game asks");
        let row = snap.rows.iter().find(|r| r.id == p.mod_id).expect("its row");
        says.push((p.mod_id.clone(), p.next_start, p.own_saves, row.note.contains("your own saves")));
        services.perms.borrow().answer(p.serial, true);
        l.frame(&main, &mut services, &mut Scripts::default());
    }
    let said = |id: &str, own: bool| (id.to_owned(), true, own, own);
    assert_eq!(says, [said("a/waits", true), said("a/plain", false), said("a/flags", true)]);
}

/// A confined game cannot keep a yes to an unsafe permission past the run: a mod that would only load at the next start
/// is not asked about here, nor when it is switched off and on, and says where it is allowed. One of scripts alone is
/// asked about, and runs for this run.
#[test]
fn a_confined_game_asks_for_an_unsafe_permission_only_where_the_yes_is_of_use() {
    let at = |files: bool| {
        let disk = Arc::new(MemDisk::new());
        disk.put("/p/mods/a/peek/mod.toml", script_mod("a/peek", "\"memory.read\""));
        disk.put("/p/mods/a/peek/main.js", "");
        if files {
            disk.put("/p/mods/a/peek/romfs/x.bin", "x");
        }
        disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/peek\",\"on\":true}]}");
        let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        prompting(&services);
        let mut l = Loader::new(LoaderConfig { sandboxed: confined, ..config(&disk, &[]) });
        l.start(&MainThread::for_tests(), &mut services);
        (l, services)
    };
    let main = MainThread::for_tests();
    let mut s = Scripts::default();
    let (mut l, mut services) = at(true);
    for on in [false, true] {
        assert!(l.tab().snapshot(false).prompt.is_none());
        assert_eq!(l.changed(), 0, "a restart would only ask again");
        l.tab().edit(Edit::Switch { id: "a/peek".into(), on });
        l.frame(&main, &mut services, &mut s);
    }
    assert!(l.tab().snapshot(false).prompt.is_none());
    assert_eq!(l.rows()[0].state, State::Waits);
    assert!(l.rows()[0].why.contains("allow it in the launcher"), "{}", l.rows()[0].why);
    let (mut l, mut services) = at(false);
    let p = l.tab().snapshot(false).prompt.clone().expect("the game asks");
    services.perms.borrow().answer(p.serial, true);
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(s.started, ["a/peek"]);
    // (off at the start and turned on: the same, where the run cannot take it in)
    let (mut l, mut services, _) = off_at_the_start(confined);
    l.tab().edit(Edit::Switch { id: "a/peek".into(), on: true });
    l.frame(&main, &mut services, &mut s);
    let snap = l.tab().snapshot(true);
    assert!(snap.prompt.is_none(), "the next start would only ask again");
    assert!(snap.rows[0].note.contains("allow it in the launcher"), "{}", snap.rows[0].note);
    assert_eq!(l.changed(), 0, "a restart would leave it out again");
}

/// A script that needs a mod only a start loads is itself only loaded by one: its question says so, and a confined game
/// does not ask it for an unsafe permission, whose yes would be gone by then.
#[test]
fn a_script_is_asked_about_as_the_mods_it_needs_can_be_loaded() {
    for sandboxed in [not_sandboxed as fn() -> bool, confined] {
        let disk = Arc::new(MemDisk::new());
        script_and_files(&disk, "a/files", "\"input.write\"", "");
        disk.put("/p/mods/a/peek/mod.toml", script_mod("a/peek", "\"memory.read\"") + "dependencies = [\"a/files\"]\n");
        disk.put("/p/mods/a/peek/main.js", "");
        profile(&disk, &[("a/files", true), ("a/peek", true)]);
        let (mut l, mut services) = started_with(&disk, sandboxed);
        let mut s = Scripts::default();
        assert_eq!(answered(&mut l, &mut services, &mut s, true), "a/files");
        let prompt = l.tab().snapshot(true).prompt.clone();
        if sandboxed() {
            assert!(prompt.is_none(), "the next start would only ask again");
            let why = &l.rows()[l.row("a/peek").unwrap()].why;
            assert!(why.contains("allow it in the launcher"), "{why}");
        } else {
            let prompt = prompt.expect("the game asks");
            assert_eq!((prompt.mod_id.as_str(), prompt.next_start), ("a/peek", true));
        }
    }
}

/// A mod turned on that needs one still waiting for the player says so, and offers no restart: the next start would
/// leave both out again.
#[test]
fn a_mod_turned_on_that_needs_a_waiting_one_offers_no_restart() {
    for sandboxed in [not_sandboxed as fn() -> bool, confined] {
        let disk = Arc::new(MemDisk::new());
        script_and_files(&disk, "a/peek", "\"memory.read\"", "");
        script_and_files(&disk, "a/needs", "", "dependencies = [\"a/peek\"]\n");
        profile(&disk, &[("a/peek", true), ("a/needs", false)]);
        let (mut l, mut services) = started_with(&disk, sandboxed);
        let mut s = Scripts::default();
        switched(&mut l, &mut services, &mut s, "a/needs", true);
        let note = l.tab().snapshot(true).rows[l.row("a/needs").unwrap()].note.clone();
        assert!(note.contains("a/peek, which waits for your permission"), "{note}");
        assert_eq!(l.changed(), 0, "a restart would leave it out again");
        if !sandboxed() {
            // (allowed: the next start loads both)
            answered(&mut l, &mut services, &mut s, true);
            let note = l.tab().snapshot(true).rows[l.row("a/needs").unwrap()].note.clone();
            assert!(!note.contains("a/peek"), "{note}");
            assert_ne!(l.changed(), 0, "the restart is offered");
        }
    }
    // (one that needs a mod no answer brings: no restart either)
    let disk = Arc::new(MemDisk::new());
    script_and_files(&disk, "a/refused", "\"mods.host\"", "");
    script_and_files(&disk, "a/needs", "", "dependencies = [\"a/refused\"]\n");
    profile(&disk, &[("a/refused", true), ("a/needs", false)]);
    let (mut l, mut services, mut s) = held_run(&disk);
    frames(&mut l, &mut services, &mut s);
    switched(&mut l, &mut services, &mut s, "a/needs", true);
    assert_eq!(l.changed(), 0, "a restart would leave it out again");
}

/// A mod on at the start and left out for a reason of its own offers no restart, whatever a mod it needs waits for.
#[test]
fn a_mod_left_out_at_the_start_offers_no_restart_for_one_it_needs() {
    for sandboxed in [not_sandboxed as fn() -> bool, confined] {
        let disk = Arc::new(MemDisk::new());
        script_and_files(&disk, "a/waits", "\"input.write\"", "");
        script_and_files(&disk, "a/newer", "", "dependencies = [\"a/waits >= 2\"]\n");
        profile(&disk, &[("a/waits", true), ("a/newer", true)]);
        let (l, _) = started_with(&disk, sandboxed);
        assert!(l.tab().snapshot(false).prompt.is_some());
        assert_eq!(l.changed(), 0, "nothing changed since the start");
    }
}

/// In a confined game a mod that comes free by a switch, but lacks an unsafe permission of its own or needs one that
/// does, offers no restart: the next start would hold it.
#[test]
fn a_mod_the_next_start_would_hold_offers_no_restart_as_it_comes_free() {
    let mut s = Scripts::default();
    // (one it needs, off at the start, is turned on; also beside a held one)
    for held in [false, true] {
        let disk = Arc::new(MemDisk::new());
        script_and_files(&disk, "a/peek", "\"memory.read\"", "");
        script_and_files(&disk, "a/needs", "", "dependencies = [\"a/peek\"]\n");
        script_and_files(&disk, "a/waits", "\"input.write\"", "");
        profile(&disk, &[("a/peek", false), ("a/needs", true), ("a/waits", held)]);
        let (mut l, mut services) = started_with(&disk, confined);
        switched(&mut l, &mut services, &mut s, "a/peek", true);
        assert_eq!(l.changed(), 0, "a restart would leave both out again");
    }
    // (the one it conflicts with is turned off)
    let disk = Arc::new(MemDisk::new());
    script_and_files(&disk, "a/waits", "\"input.write\"", "");
    script_and_files(&disk, "a/rival", "\"memory.read\"", "dependencies = [\"! a/waits\"]\n");
    profile(&disk, &[("a/rival", true), ("a/waits", true)]);
    let (mut l, mut services) = started_with(&disk, confined);
    switched(&mut l, &mut services, &mut s, "a/waits", false);
    let note = l.tab().snapshot(true).rows[l.row("a/rival").unwrap()].note.clone();
    assert!(note.contains("allow it in the launcher"), "{note}");
    assert_eq!(l.changed(), 0, "a restart would hold it");
}

/// A mod off at the start that the player allows and turns on in the launcher while the confined game runs: the restart
/// that loads it is offered, and its line no longer sends the player there.
#[test]
fn a_mod_allowed_in_the_launcher_while_the_game_runs_offers_the_restart() {
    // (told by the builder, or found in the watched profile, which switches it as the tab does)
    for told in [true, false] {
        let (mut l, mut services, disk) = off_at_the_start(confined);
        let from = disk_from(&*disk, "/p/mods/a/peek");
        disk.put(
            "/p/trust.json",
            format!("{{\"mods\":[{{\"id\":\"a/peek\",\"from\":\"{from}\",\"granted\":[\"memory.read\"]}}]}}"),
        );
        profile(&disk, &[("a/peek", true)]);
        let mut s = Scripts::default();
        if told {
            l.tab().edit(Edit::ProfileChanged);
            frames(&mut l, &mut services, &mut s);
        } else {
            switched(&mut l, &mut services, &mut s, "a/peek", true);
        }
        let snap = l.tab().snapshot(true);
        assert!(snap.prompt.is_none(), "not asked again");
        assert!(!snap.rows[0].note.contains("launcher"), "{}", snap.rows[0].note);
        assert_ne!(l.changed(), 0, "the restart is offered");
    }
}

/// The mods of `disk` started with the prompt drawn.
fn started_with(disk: &Arc<MemDisk>, sandboxed: fn() -> bool) -> (Loader, Services) {
    let mut services = Services::for_tests(Arc::clone(disk) as Arc<dyn Disk>);
    prompting(&services);
    let mut l = Loader::new(LoaderConfig { sandboxed, ..config(disk, &[]) });
    l.start(&MainThread::for_tests(), &mut services);
    (l, services)
}

/// a/peek, off at the start: a mod with files of its own that requires an unsafe permission.
fn off_at_the_start(sandboxed: fn() -> bool) -> (Loader, Services, Arc<MemDisk>) {
    let disk = Arc::new(MemDisk::new());
    script_and_files(&disk, "a/peek", "\"memory.read\"", "");
    profile(&disk, &[("a/peek", false)]);
    let (l, services) = started_with(&disk, sandboxed);
    (l, services, disk)
}

/// A mod turned on while the game runs that only a start can load is asked about with that said, as one held is.
#[test]
fn a_mod_turned_on_that_only_a_start_loads_says_so_as_it_is_asked_about() {
    let (mut l, mut services, _) = off_at_the_start(not_sandboxed);
    l.tab().edit(Edit::Switch { id: "a/peek".into(), on: true });
    l.frame(&MainThread::for_tests(), &mut services, &mut Scripts::default());
    assert!(l.tab().snapshot(true).prompt.as_ref().expect("the game asks").next_start);
}

/// The mods of `disk` started with the prompt drawn, and a frame of the game with the tab open.
fn held_run(disk: &Arc<MemDisk>) -> (Loader, Services, Scripts) {
    let mut services = Services::for_tests(Arc::clone(disk) as Arc<dyn Disk>);
    prompting(&services);
    let mut l = Loader::new(config(disk, &[]));
    l.start(&MainThread::for_tests(), &mut services);
    (l, services, Scripts::default())
}

fn frames(l: &mut Loader, services: &mut Services, s: &mut Scripts) {
    let _ = l.tab().snapshot(true);
    for _ in 0..4 {
        l.frame(&MainThread::for_tests(), services, s);
    }
}

/// The question shown answered: the mod it was about.
fn answered(l: &mut Loader, services: &mut Services, s: &mut Scripts, allow: bool) -> String {
    let p = l.tab().snapshot(true).prompt.clone().expect("the game asks");
    services.perms.borrow().answer(p.serial, allow);
    frames(l, services, s);
    p.mod_id
}

/// The launcher switches a held mod while the game runs (the builder says the profile changed): off, its question goes;
/// on again, it is asked about, refused before or not, as with the Mods tab's own switch.
#[test]
fn a_held_mod_switched_by_the_launcher_is_as_if_by_the_mods_tab() {
    let disk = Arc::new(MemDisk::new());
    script_and_files(&disk, "a/waits", "\"input.write\"", "");
    profile(&disk, &[("a/waits", true)]);
    let (mut l, mut services, mut s) = held_run(&disk);
    let mut switched = |l: &mut Loader, services: &mut Services, on: bool| {
        profile(&disk, &[("a/waits", on)]);
        let _ = l.tab().snapshot(true);
        changed_now(l, &MainThread::for_tests(), services, &mut s);
        (l.rows()[0].state, l.tab().snapshot(true).prompt.is_some())
    };
    assert_eq!(switched(&mut l, &mut services, false), (State::Off, false));
    assert_eq!(switched(&mut l, &mut services, true), (State::Waits, true));
    answered(&mut l, &mut services, &mut Scripts::default(), false);
    assert_eq!(switched(&mut l, &mut services, false), (State::Off, false));
    assert_eq!(switched(&mut l, &mut services, true), (State::Waits, true), "asked again");
}

/// An allowed mod whose needed one is still refused does not load at the next start: no restart is offered, and its
/// line names that one, whichever of several it is.
#[test]
fn an_allowed_mod_waits_for_every_mod_it_needs() {
    let disk = Arc::new(MemDisk::new());
    for id in ["a/one", "a/two"] {
        script_and_files(&disk, id, "\"input.write\"", "");
    }
    script_and_files(&disk, "a/mod", "\"input.write\"", "dependencies = [\"a/one\", \"a/two\"]\n");
    script_and_files(&disk, "a/plain", "", "dependencies = [\"a/one\", \"a/two\"]\n");
    profile(&disk, &[("a/one", true), ("a/two", true), ("a/mod", true), ("a/plain", true)]);
    let (mut l, mut services, mut s) = held_run(&disk);
    assert_eq!(answered(&mut l, &mut services, &mut s, true), "a/one");
    let changed = l.changed();
    assert_eq!(answered(&mut l, &mut services, &mut s, false), "a/two");
    assert_eq!(answered(&mut l, &mut services, &mut s, true), "a/mod");
    assert_eq!(l.changed(), changed, "nothing more would load");
    for id in ["a/mod", "a/plain"] {
        let row = &l.rows()[l.row(id).unwrap()];
        assert_eq!(row.why, "it needs a/two, which waits for your permission", "{id}");
    }
    for on in [false, true] {
        l.tab().edit(Edit::Switch { id: "a/two".into(), on });
        frames(&mut l, &mut services, &mut s);
    }
    assert_eq!(answered(&mut l, &mut services, &mut s, true), "a/two");
    assert_ne!(l.changed(), changed, "all of them would");
    for id in ["a/mod", "a/plain"] {
        let why = &l.rows()[l.row(id).unwrap()].why;
        assert!(why.contains("next start"), "{id}: {why}");
    }
}

/// A mod that a held one keeps out stays out while that one waits, whatever is switched: the player's answer starts the
/// mods the next start would load.
#[test]
fn a_mod_that_a_held_one_keeps_out_does_not_take_its_place() {
    let disk = Arc::new(MemDisk::new());
    add_script(&disk, "a/rival", "dependencies = [\"! a/waits\"]\n");
    disk.put("/p/mods/a/waits/mod.toml", script_mod("a/waits", "\"input.write\""));
    disk.put("/p/mods/a/waits/main.js", "");
    add_script(&disk, "a/other", "");
    profile(&disk, &[("a/rival", true), ("a/waits", true), ("a/other", true)]);
    let (mut l, mut services, mut s) = held_run(&disk);
    frames(&mut l, &mut services, &mut s);
    l.tab().edit(Edit::Switch { id: "a/other".into(), on: false });
    frames(&mut l, &mut services, &mut s);
    assert_eq!(s.started, ["a/other"], "nor by a switch");
    assert_eq!(answered(&mut l, &mut services, &mut s, true), "a/waits");
    assert_eq!(s.started, ["a/other", "a/waits"]);
}

/// One held for the mod it needs keeps its rival out too, before the answer and as both join after it.
#[test]
fn a_mod_held_for_another_keeps_its_place_too() {
    let disk = Arc::new(MemDisk::new());
    add_script(&disk, "a/rival", "dependencies = [\"! a/needs\"]\n");
    disk.put("/p/mods/a/waits/mod.toml", script_mod("a/waits", "\"input.write\""));
    disk.put("/p/mods/a/waits/main.js", "");
    add_script(&disk, "a/needs", "dependencies = [\"a/waits\"]\n");
    add_script(&disk, "a/other", "");
    profile(&disk, &[("a/rival", true), ("a/needs", true), ("a/waits", true), ("a/other", true)]);
    let (mut l, mut services, mut s) = held_run(&disk);
    frames(&mut l, &mut services, &mut s);
    switched(&mut l, &mut services, &mut s, "a/other", false);
    assert_eq!(s.started, ["a/other"]);
    answered(&mut l, &mut services, &mut s, true);
    assert_eq!(s.started, ["a/other", "a/waits", "a/needs"]);
}

fn switched(l: &mut Loader, services: &mut Services, s: &mut Scripts, id: &str, on: bool) {
    l.tab().edit(Edit::Switch { id: id.into(), on });
    frames(l, services, s);
}

/// A mod that a refused one keeps out says so when it is switched off and on (off at the start too), and has its place
/// once that one is switched off: at once when a run takes it in, else at the next start, which is offered.
#[test]
fn a_mod_kept_out_by_a_refused_one_says_so_and_comes_once_that_one_is_off() {
    for (files, on) in [(false, true), (false, false), (true, true)] {
        let disk = Arc::new(MemDisk::new());
        script_and_files(&disk, "a/waits", "\"input.write\"", "");
        add_script(&disk, "a/rival", "dependencies = [\"! a/waits\"]\n");
        if files {
            disk.put("/p/mods/a/rival/romfs/x.bin", "x");
        }
        profile(&disk, &[("a/rival", on), ("a/waits", true)]);
        let (mut l, mut services, mut s) = held_run(&disk);
        answered(&mut l, &mut services, &mut s, false);
        let note = |l: &Loader| l.tab().snapshot(true).rows.iter().find(|r| r.id == "a/rival").unwrap().note.clone();
        if !files {
            switched(&mut l, &mut services, &mut s, "a/rival", false);
            switched(&mut l, &mut services, &mut s, "a/rival", true);
        }
        assert!(note(&l).starts_with("Not loaded: ") && note(&l).contains("a/waits"), "{}", note(&l));
        assert!(s.started.is_empty());
        assert_eq!(l.changed(), 0);
        switched(&mut l, &mut services, &mut s, "a/waits", false);
        assert_eq!(s.started.len(), usize::from(!files));
        assert_eq!(l.changed() != 0, files, "the restart that loads it is offered");
    }
}

/// An allowed mod of scripts alone that needs one with files says what that one waits for, and never that it is off.
#[test]
fn an_allowed_script_says_what_the_mod_it_needs_waits_for() {
    for allow in [true, false] {
        let disk = Arc::new(MemDisk::new());
        script_and_files(&disk, "a/files", "\"input.write\"", "");
        disk.put(
            "/p/mods/a/script/mod.toml",
            script_mod("a/script", "\"input.write\"") + "dependencies = [\"a/files\"]\n",
        );
        disk.put("/p/mods/a/script/main.js", "");
        profile(&disk, &[("a/files", true), ("a/script", true)]);
        let (mut l, mut services, mut s) = held_run(&disk);
        assert_eq!(answered(&mut l, &mut services, &mut s, allow), "a/files");
        assert_eq!(answered(&mut l, &mut services, &mut s, true), "a/script");
        assert!(s.started.is_empty());
        let why = l.rows()[l.row("a/script").unwrap()].why.clone();
        let says =
            if allow { "it loads at the next start" } else { "it needs a/files, which waits for your permission" };
        assert_eq!(why, says);
        // (the one it needs switched off after all)
        switched(&mut l, &mut services, &mut s, "a/files", false);
        let why = l.rows()[l.row("a/script").unwrap()].why.clone();
        assert!(why.contains("a/files") && !why.contains("next start") && !why.contains("permission"), "{why}");
    }
}

/// An allowed mod says so no more once a mod it needs, one that never waited, is switched off.
#[test]
fn an_allowed_mod_follows_the_switch_of_one_it_needs() {
    let disk = Arc::new(MemDisk::new());
    script_and_files(&disk, "a/lib", "", "");
    script_and_files(&disk, "a/waits", "\"input.write\"", "dependencies = [\"a/lib\"]\n");
    profile(&disk, &[("a/lib", true), ("a/waits", true)]);
    let (mut l, mut services, mut s) = held_run(&disk);
    answered(&mut l, &mut services, &mut s, true);
    let why = |l: &Loader| l.rows()[l.row("a/waits").unwrap()].why.clone();
    assert!(why(&l).contains("next start"), "{}", why(&l));
    switched(&mut l, &mut services, &mut s, "a/lib", false);
    assert!(why(&l).contains("a/lib") && !why(&l).contains("next start"), "{}", why(&l));
}

/// A held mod whose folder is deleted holds nothing any more: the one it kept out joins, or the restart that loads it is
/// offered.
#[test]
fn a_held_mod_that_is_removed_gives_its_place() {
    for files in [false, true] {
        let disk = Arc::new(MemDisk::new());
        script_and_files(&disk, "a/waits", "\"input.write\"", "");
        add_script(&disk, "a/rival", "dependencies = [\"! a/waits\"]\n");
        if files {
            disk.put("/p/mods/a/rival/romfs/x.bin", "x");
        }
        profile(&disk, &[("a/rival", true), ("a/waits", true)]);
        let (mut l, mut services, mut s) = held_run(&disk);
        frames(&mut l, &mut services, &mut s);
        assert!(s.started.is_empty());
        remove_tree(&disk, Path::new("/p/mods/a/waits"));
        changed_now(&mut l, &MainThread::for_tests(), &mut services, &mut s);
        frames(&mut l, &mut services, &mut s);
        assert_eq!(s.started.len(), usize::from(!files));
        assert_eq!(l.changed() != 0, files);
    }
}

/// An allowed mod that one turned on meanwhile keeps out at the next start too says so, and offers no restart.
#[test]
fn an_allowed_mod_that_the_next_start_leaves_out_offers_no_restart() {
    for off_first in [false, true] {
        let disk = Arc::new(MemDisk::new());
        script_and_files(&disk, "a/waits", "\"input.write\"", "dependencies = [\"! a/rival\"]\n");
        add_script(&disk, "a/rival", "");
        profile(&disk, &[("a/rival", false), ("a/waits", true)]);
        let (mut l, mut services, mut s) = held_run(&disk);
        frames(&mut l, &mut services, &mut s);
        if off_first {
            switched(&mut l, &mut services, &mut s, "a/waits", false);
        }
        switched(&mut l, &mut services, &mut s, "a/rival", true);
        assert_eq!(s.started, ["a/rival"]);
        if off_first {
            switched(&mut l, &mut services, &mut s, "a/waits", true);
        }
        answered(&mut l, &mut services, &mut s, true);
        let why = |l: &Loader| l.rows()[l.row("a/waits").unwrap()].why.clone();
        assert!(why(&l).contains("a/rival"), "{}", why(&l));
        assert_eq!(l.changed(), 0);
        // (the one in its way off again: the next start loads it)
        switched(&mut l, &mut services, &mut s, "a/rival", false);
        assert!(why(&l).contains("next start"), "{}", why(&l));
        assert_ne!(l.changed(), 0);
    }
}

/// A mod held for its code is in no start until its code is accepted: what the next start loads is told without it.
#[test]
fn a_mod_held_for_its_code_counts_for_nothing_at_the_next_start() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/code/mod.toml", script_mod("a/code", "\"exefs\""));
    disk.put("/p/mods/a/code/main.js", "");
    disk.put("/p/mods/a/code/exefs/patch.ips", "x");
    script_and_files(&disk, "a/files", "", "dependencies = [\"a/code\"]\n");
    script_and_files(&disk, "a/waits", "\"input.write\"", "dependencies = [\"! a/code\"]\n");
    profile(&disk, &[("a/code", true), ("a/files", true), ("a/waits", true)]);
    let (mut l, mut services, mut s) = held_run(&disk);
    frames(&mut l, &mut services, &mut s);
    assert_eq!(l.rows()[l.row("a/code").unwrap()].state, State::Held);
    assert_eq!(l.changed(), 0, "the next start is as this one");
    answered(&mut l, &mut services, &mut s, true);
    let why = l.rows()[l.row("a/waits").unwrap()].why.clone();
    assert!(why.contains("next start"), "{why}");
    assert_ne!(l.changed(), 0);
}

/// A mod that needs one no answer brings (it asks for a permission of Longshot's own) does not wait for the player.
#[test]
fn a_mod_that_needs_a_refused_one_waits_for_no_answer() {
    let disk = Arc::new(MemDisk::new());
    script_and_files(&disk, "a/refused", "\"mods.host\"", "");
    add_script(&disk, "a/needs", "dependencies = [\"a/refused\"]\n");
    profile(&disk, &[("a/refused", true), ("a/needs", true)]);
    let (mut l, mut services, mut s) = held_run(&disk);
    frames(&mut l, &mut services, &mut s);
    let row = |id: &str| &l.rows()[l.row(id).unwrap()];
    assert_eq!(row("a/refused").state, State::Cannot);
    assert!(row("a/needs").why.contains("does not load"), "{}", row("a/needs").why);
}

/// A switch while a held mod waits does not take it for loaded and start a script that needs it.
#[test]
fn a_switch_never_starts_a_script_that_needs_a_waiting_mod() {
    let disk = Arc::new(MemDisk::new());
    script_and_files(&disk, "a/waits", "\"input.write\"", "");
    add_script(&disk, "a/needs", "dependencies = [\"a/waits\"]\n");
    add_script(&disk, "a/other", "");
    profile(&disk, &[("a/waits", true), ("a/needs", true), ("a/other", true)]);
    let (mut l, mut services, mut s) = held_run(&disk);
    frames(&mut l, &mut services, &mut s);
    l.tab().edit(Edit::Switch { id: "a/other".into(), on: false });
    frames(&mut l, &mut services, &mut s);
    assert_eq!(s.started, ["a/other"]);
}

/// Switched off while its question is open, a held mod is asked about no more, and nothing is left for a restart.
#[test]
fn a_held_mod_switched_off_takes_its_question_with_it() {
    let disk = Arc::new(MemDisk::new());
    script_and_files(&disk, "a/waits", "\"input.write\"", "");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/waits\",\"on\":true}]}");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    prompting(&services);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    assert!(l.tab().snapshot(false).prompt.is_some());
    l.tab().edit(Edit::Switch { id: "a/waits".into(), on: false });
    l.frame(&main, &mut services, &mut Scripts::default());
    assert!(l.tab().snapshot(false).prompt.is_none());
    assert_eq!(l.rows()[0].state, State::Off);
    assert_eq!(l.changed(), 0, "nothing of it was in the run");
}

/// The names `profile.json` grants the mod `id` (its `"granted"`).
fn granted_in_file(disk: &MemDisk, id: &str) -> Vec<String> {
    let text = disk.text("/p/profile.json").expect("profile.json");
    let list = list::ModsList::parse(text.as_bytes()).expect("a list");
    list.entry(id).and_then(|m| m.raw("granted")).map(trust::names).unwrap_or_default()
}

/// The names of the profile.json entry of `id`'s `"unasked"`: what was given it without asking (#4048).
fn unasked_in_file(disk: &MemDisk, id: &str) -> Vec<String> {
    let text = disk.text("/p/profile.json").expect("profile.json");
    let list = list::ModsList::parse(text.as_bytes()).expect("a list");
    list.entry(id).and_then(|m| m.raw("unasked")).map(trust::names).unwrap_or_default()
}

/// A mod whose permissions are all of the low risk, with no way off the PC (#4048): neither its start nor its switch in
/// the Mods tab asks; what it is given is kept in profile.json's "unasked", never in "granted", which an older Longshot
/// reads as the player's yes.
#[test]
fn a_quiet_mod_starts_and_is_switched_on_with_no_prompt_its_grants_kept() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/map/mod.toml", script_mod("a/map", "\"state.read\", \"map.draw\", \"ui.hud\""));
    disk.put("/p/mods/a/map/main.js", "");
    disk.put("/p/mods/a/later/mod.toml", script_mod("a/later", "\"storage\""));
    disk.put("/p/mods/a/later/main.js", "");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/map\",\"on\":true},{\"id\":\"a/later\",\"on\":false}]}");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    prompting(&services);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    assert_eq!(l.rows()[l.row("a/map").unwrap()].state, State::Pending, "{}", l.rows()[0].why);
    assert!(l.tab().snapshot(false).prompt.is_none(), "nothing asked");
    assert_eq!(unasked_in_file(&disk, "a/map"), ["map.draw", "state.read", "ui.hud"], "kept apart");
    assert!(granted_in_file(&disk, "a/map").is_empty(), "never as the player's yes");
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    assert_eq!(s.started, ["a/map"]);
    // (turned on in the Mods tab: on at once, granted, no prompt)
    l.tab().edit(Edit::Switch { id: "a/later".into(), on: true });
    l.frame(&main, &mut services, &mut s);
    assert!(l.tab().snapshot(false).prompt.is_none(), "nothing asked");
    assert!(l.rows()[l.row("a/later").unwrap()].enabled);
    assert_eq!(unasked_in_file(&disk, "a/later"), ["storage"]);
}

/// A permission the player took back that a mod now requires is asked for, never given without asking again (#4048):
/// at the start, and at the switch in the Mods tab.
#[test]
fn a_quiet_mod_is_asked_for_a_taken_back_one_it_now_requires() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/map/mod.toml", script_mod("a/map", "\"state.read\", \"ui.hud\""));
    disk.put("/p/mods/a/map/main.js", "");
    disk.put("/p/mods/a/later/mod.toml", script_mod("a/later", "\"storage\""));
    disk.put("/p/mods/a/later/main.js", "");
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"a/map\",\"on\":true,\"takenBack\":[\"ui.hud\"]},\
         {\"id\":\"a/later\",\"on\":false,\"takenBack\":[\"storage\"]}]}",
    );
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    prompting(&services);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let r = &l.rows()[l.row("a/map").unwrap()];
    assert_eq!(r.state, State::Waits, "{}", r.why);
    assert!(r.why.starts_with("it waits for the player to grant: ui.hud."), "{}", r.why);
    let prompt = l.tab().snapshot(false).prompt.clone().expect("the game asks at the start");
    assert_eq!(prompt.asked.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["ui.hud"]);
    assert_eq!(unasked_in_file(&disk, "a/map"), ["state.read"], "the other one given without asking");
    services.perms.borrow().answer(prompt.serial, false);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    // (turned on in the Mods tab: asked, not switched on before the answer)
    l.tab().edit(Edit::Switch { id: "a/later".into(), on: true });
    l.frame(&main, &mut services, &mut s);
    let prompt = l.tab().snapshot(false).prompt.clone().expect("the game asks at the switch");
    assert_eq!(prompt.mod_id, "a/later");
    assert!(!l.rows()[l.row("a/later").unwrap()].enabled);
}

/// A quiet mod's grants are kept apart as given unasked (#4048): its next version, which may reach a server, is asked
/// for everything it requires, the reads granted unasked before included, and a yes makes them the player's.
#[test]
fn a_quiet_mods_update_that_may_reach_a_server_is_asked_for_what_it_had_unasked() {
    let disk = Arc::new(MemDisk::new());
    let reads = "\"state.read\", \"map.draw\"";
    disk.put("/p/mods/a/map/mod.toml", script_mod("a/map", reads));
    disk.put("/p/mods/a/map/main.js", "");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/map\",\"on\":true}]}");
    let main = MainThread::for_tests();
    {
        let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        prompting(&services);
        let mut l = Loader::new(config(&disk, &[]));
        l.start(&main, &mut services);
        assert_eq!(l.rows()[0].state, State::Pending, "{}", l.rows()[0].why);
    }
    let text = disk.text("/p/profile.json").unwrap();
    let list = list::ModsList::parse(text.as_bytes()).unwrap();
    let unasked = list.entry("a/map").and_then(|m| m.raw("unasked")).map(trust::names).unwrap_or_default();
    assert_eq!(unasked, ["map.draw", "state.read"], "kept apart as given unasked: {text}");
    // (version 2: the same reads, and a server it may reach)
    let v2 = script_mod("a/map", reads).replace("1.0.0", "2.0.0") + "optionalPermissions = [\"net:https://x.org\"]\n";
    disk.put("/p/mods/a/map/mod.toml", v2);
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    prompting(&services);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let r = &l.rows()[0];
    assert_eq!(r.state, State::Waits, "not started on grants the player never gave");
    assert!(r.why.starts_with("it waits for the player to grant: state.read, map.draw."), "{}", r.why);
    let prompt = l.tab().snapshot(false).prompt.clone().expect("the game asks");
    let mut asked: Vec<&str> = prompt.asked.iter().map(|a| a.name.as_str()).collect();
    asked.sort_unstable();
    assert_eq!(asked, ["map.draw", "state.read"], "the reads it had unasked are listed");
    services.perms.borrow().answer(prompt.serial, true);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    assert_eq!(s.started, ["a/map"]);
    assert_eq!(granted_in_file(&disk, "a/map"), ["map.draw", "state.read"]);
    let text = disk.text("/p/profile.json").unwrap();
    let list = list::ModsList::parse(text.as_bytes()).unwrap();
    assert!(list.entry("a/map").unwrap().raw("unasked").is_none(), "the player's yes now: {text}");
}

/// A development mod (`LONGSHOT_DEV_MODS`) is granted its manifest's permissions by the developer's launch, as its
/// network grants are: it starts at once, every start (its content module too: a grant asked in the game came after
/// the start, and was never kept). The unsafe tier is still the trust file's alone; nothing is written to the profile.
#[test]
fn a_development_mod_is_granted_its_safe_permissions_by_the_launch() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/dev/hud/mod.toml", script_mod("a/hud", "\"storage\",\"ui.hud\""));
    disk.put("/dev/sites/mod.toml", script_mod("a/sites", "\"storage\",\"hooks.unsafe\""));
    disk.put("/p/profile.json", "{\"v\": 1, \"mods\": []}");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    prompting(&services);
    let mut cfg = config(&disk, &[]);
    cfg.dev_mods = vec![PathBuf::from("/dev/hud"), PathBuf::from("/dev/sites")];
    let mut l = Loader::new(cfg);
    l.start(&main, &mut services);
    let hud = &l.rows()[l.row("a/hud").unwrap()];
    assert_ne!(hud.state, State::Waits, "{}", hud.why);
    let sites = &l.rows()[l.row("a/sites").unwrap()];
    assert_eq!(sites.state, State::Waits, "the unsafe tier is the trust file's");
    assert!(sites.why.starts_with("it waits for the player to grant: hooks.unsafe."), "{}", sites.why);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    assert_eq!(s.started, ["a/hud"]);
    assert_eq!(disk.text("/p/profile.json").unwrap(), "{\"v\": 1, \"mods\": []}", "the profile is not written");
}

/// A host whose renderer draws no permission prompt (`Drawn::prompts` false): a mod that lacks a grant waits, saying
/// where to grant it, and no prompt waits for an answer that cannot come.
#[test]
fn with_no_prompt_drawn_a_mod_without_its_grant_says_where_to_grant_it() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/hud/mod.toml", script_mod("a/hud", "\"input.write\""));
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/hud\",\"on\":true}]}");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let r = &l.rows()[0];
    assert_eq!(r.state, State::Waits);
    assert!(r.why.contains("cannot ask"), "{}", r.why);
    assert!(r.why.contains("\"granted\": [\"input.write\"]"), "{}", r.why);
    assert!(l.tab().snapshot(false).prompt.is_none(), "no prompt waits for an answer that cannot come");
}

#[test]
fn a_switch_in_the_tab_keeps_what_the_file_holds() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/grass/romfs/x.bin", "x");
    disk.put("/p/mods/trees/romfs/y.bin", "y");
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"gone/away\",\"x\":[1]},{\"id\":\"local/trees\",\"on\":true}],\"keep\":true}",
    );
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    l.tab().edit(Edit::Switch { id: "local/trees".into(), on: false });
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    let text = disk.text("/p/profile.json").unwrap();
    assert_eq!(
        text,
        "{\n  \"mods\": [\n    { \"id\": \"gone/away\", \"on\": true, \"x\": [1] },\n    { \"id\": \"local/trees\", \
         \"on\": false },\n    { \"id\": \"local/grass\", \"on\": true, \"path\": \"mods/grass\" }\n  ],\n  \"keep\": true\n}\n"
    );
    assert_eq!(l.tab().snapshot(false).edits, 1);
}

/// A profile's list (`LONGSHOT_PROFILE`'s `profile.json`): the tab's switch is written under `"on"`, every other key
/// of the profile kept in its place, a manual mod new to it with its `"path"`; its trust file is `trust.json` beside it.
#[test]
fn the_mods_tab_writes_a_profiles_mods() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/grass/romfs/x.bin", "x");
    disk.put("/p/mods/trees/romfs/y.bin", "y");
    disk.put(
        "/p/profile.json",
        "{\"v\": 1, \"name\": \"Ana\", \"mods\": [{\"id\": \"local/trees\", \"on\": true, \"x\": 7}], \"game\": \
         \"/games/game.nup\", \"upscalers\": [\"dlss\"]}",
    );
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    assert!(l.rows().iter().all(|r| r.enabled), "{:?}", l.rows().iter().map(|r| &r.id).collect::<Vec<_>>());
    l.tab().edit(Edit::Switch { id: "local/trees".into(), on: false });
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    let text = disk.text("/p/profile.json").unwrap();
    assert_eq!(
        text,
        "{\n  \"v\": 1,\n  \"name\": \"Ana\",\n  \"mods\": [\n    { \"id\": \"local/trees\", \"on\": false, \"x\": 7 },\n    \
         { \"id\": \"local/grass\", \"on\": true, \"path\": \"mods/grass\" }\n  ],\n  \"game\": \"/games/game.nup\",\n  \"upscalers\": [\"dlss\"]\n}\n"
    );
    use profile_mods::ProfileMods as _;
    let p = profile_mods::parse(&text).unwrap();
    assert_eq!(
        p.mods().iter().map(|m| (m.id.as_str(), m.on)).collect::<Vec<_>>(),
        [("local/trees", false), ("local/grass", true)]
    );
    assert_eq!(l.cfg.trust_path().as_deref(), Some(Path::new("/p/trust.json")));
    assert_eq!(l.cfg.mods_dir().as_deref(), Some(Path::new("/p/mods")));
}

/// With a channel to the builder, the tab's switches and order go to it (`set_mods`): the entries the profile has, in
/// the tab's order, and the loader writes nothing.
#[test]
fn with_a_list_sink_the_tab_sends_its_switches_and_writes_nothing() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/grass/romfs/x.bin", "x");
    disk.put("/p/mods/trees/romfs/y.bin", "y");
    let profile =
        "{\"v\": 1, \"mods\": [{\"id\": \"local/trees\", \"on\": true}, {\"id\": \"local/grass\", \"on\": true}]}";
    disk.put("/p/profile.json", profile);
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let cfg = config(&disk, &[]);
    let mut l = Loader::new(cfg);
    type Sent = Vec<Vec<super::SinkEntry>>;
    let sent: Arc<std::sync::Mutex<Sent>> = Arc::default();
    let s = Arc::clone(&sent);
    l.set_list_sink(Box::new(move |m| {
        s.lock().unwrap().push(m.to_vec());
        true
    }));
    l.start(&main, &mut services);
    l.tab().edit(Edit::Switch { id: "local/trees".into(), on: false });
    let mut scripts = Scripts::default();
    l.frame(&main, &mut services, &mut scripts);
    assert_eq!(
        sent.lock().unwrap().last().cloned(),
        Some(vec![
            ("local/trees".to_owned(), false, None, crate::perms::GrantExtras::default(), None),
            ("local/grass".to_owned(), true, None, crate::perms::GrantExtras::default(), None)
        ])
    );
    assert_eq!(disk.text("/p/profile.json").unwrap(), profile, "the builder writes the profile");
    assert!(!l.tab().snapshot(false).unsaved);
}

/// A profile's file that is not a list is never put aside: it is the launcher's, and more than the list.
#[test]
fn a_profiles_file_that_is_no_list_is_left_as_it_is() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/grass/romfs/x.bin", "x");
    let bad = "{\"v\": 1, \"name\": \"Ana\", \"mods\": 3}";
    disk.put("/p/profile.json", bad);
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    l.tab().edit(Edit::Switch { id: "local/grass".into(), on: false });
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    assert_eq!(disk.text("/p/profile.json").as_deref(), Some(bad));
    assert!(disk.text("/p/profile.json.bad").is_none());
}

/// A row tells the tab its note already says the list is bad (no text matched), and names its folder (no id cut).
#[test]
fn a_rows_note_says_the_bad_list_and_it_names_its_folder() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/grass/romfs/x.bin", "x");
    disk.put("/p/mods/My Hook/mod.toml", script_mod("a/hook", ""));
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let snap = l.tab().snapshot(false);
    let mut folders: Vec<(&str, &str, bool)> =
        snap.rows.iter().map(|r| (r.id.as_str(), r.folder.as_str(), r.list_noted)).collect();
    folders.sort_unstable();
    assert_eq!(folders, [("a/hook", "My Hook", false), ("local/grass", "grass", false)]);
    disk.put("/p/profile.json", "{\"v\": 1, \"mods\": 3}");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let snap = l.tab().snapshot(false);
    assert!(snap.list_bad);
    for r in &snap.rows {
        assert!(r.list_noted && r.note.starts_with("The profile's profile.json is not a list"), "{}", r.note);
    }
}

struct Clock;

impl Mod for Clock {
    fn start(&mut self, _cx: &mut ModCx<'_>) -> Result<(), ModError> {
        Ok(())
    }
}

static CLOCK_MANIFEST: LazyLock<Manifest> = LazyLock::new(|| Manifest {
    id: Cow::Borrowed("system/clock"),
    name: Cow::Borrowed("Clock"),
    version: Cow::Borrowed("1.0.0"),
    permissions: Cow::Borrowed(&["state.read"]),
    sites: Cow::Borrowed(&[]),
    settings: Cow::Borrowed(&[]),
    enabled: Enabled::Always,
    required: false,
});

static CLOCK: [NativeMod; 1] =
    [NativeMod { name: "clock", json: "", parsed: &CLOCK_MANIFEST, ctor: || Box::new(Clock) }];

#[test]
fn native_system_mods_come_first_on_as_their_manifest_says() {
    let disk = Arc::new(MemDisk::new());
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    disk.make_dirs(Path::new("/p"));
    let mut l = Loader::new(config(&disk, &CLOCK));
    l.start(&main, &mut services);
    assert_eq!(l.rows()[0].id, "system/clock");
    assert!(l.rows()[0].enabled, "no entry in profile.json: on, as its manifest says");
}

#[test]
fn a_native_system_mod_starts_at_the_first_frame() {
    let disk = Arc::new(MemDisk::new());
    disk.make_dirs(Path::new("/u"));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &CLOCK));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    assert_eq!(l.rows()[0].state, State::Running);
    assert!(s.started.is_empty(), "never through the script host");
    l.tab().edit(Edit::Switch { id: "system/clock".into(), on: false });
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    assert_eq!(l.rows()[0].state, State::Off, "a system mod's switch takes effect at once");
}

/// `system/<name>`, native, with one setting the menu shows (`required`: the player cannot switch it off).
fn lamp_manifest(id: &'static str, required: bool) -> Manifest {
    use crate::settings::{Format, NativeUse, Section, SettingDecl, SettingKind, SettingValue, Store};
    let section = Section { tab: "graphics".into(), heading: "".into(), order: 0, after: None, before: None };
    let decl = SettingDecl {
        key: "glow".into(),
        kind: SettingKind::Toggle,
        default: SettingValue::Bool(true),
        label: "Glow".into(),
        help: "".into(),
        section,
        restart: false,
        preset_exempt: false,
        store: Store::Options,
        legacy_id: None,
        renamed_from: Vec::new(),
        shown_if: None,
        locked_by: None,
        preset_values: None,
        format: Format::PLAIN,
        native: NativeUse::default(),
    };
    Manifest {
        id: Cow::Borrowed(id),
        name: Cow::Borrowed("Lamp"),
        version: Cow::Borrowed("1.0.0"),
        permissions: Cow::Borrowed(&[]),
        sites: Cow::Borrowed(&[]),
        settings: Cow::Owned(vec![decl]),
        enabled: Enabled::Always,
        required,
    }
}

static LAMP_MANIFEST: LazyLock<Manifest> = LazyLock::new(|| lamp_manifest("system/lamp", false));
static LAMP: [NativeMod; 1] = [NativeMod { name: "lamp", json: "", parsed: &LAMP_MANIFEST, ctor: || Box::new(Clock) }];
static PILLAR_MANIFEST: LazyLock<Manifest> = LazyLock::new(|| lamp_manifest("system/pillar", true));
static PILLAR: [NativeMod; 1] =
    [NativeMod { name: "pillar", json: "", parsed: &PILLAR_MANIFEST, ctor: || Box::new(Clock) }];

/// The menu's rows of `id` now.
fn menu_rows_of(services: &Services, id: &str) -> usize {
    let settings = services.settings.borrow();
    settings.publish_menu(&services.storage.borrow());
    settings.menu().rows().iter().filter(|r| r.mod_id == id).count()
}

/// The menu's `glow` row of `id`, its value, when it has one.
fn glow_of(services: &Services, id: &str) -> Option<crate::settings::SettingValue> {
    let settings = services.settings.borrow();
    settings.publish_menu(&services.storage.borrow());
    settings.menu().rows().iter().find(|r| r.mod_id == id && r.key == "glow").map(|r| r.value.clone())
}

/// A script mod's `mod.toml` with one toggle `glow` (on by default) the menu shows, kept in the options file.
fn glow_mod(id: &str) -> String {
    format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"0.3\"\nruntime = \"js\"\nentry = \"main.js\"\n\n\
         [[settings]]\nid = \"glow\"\ntype = \"toggle\"\nlabel = \"Glow\"\ndefault = true\nstore = \"options\"\n\
         place = {{ tab = \"graphics\" }}\n"
    )
}

/// Mod `id` (switched off in `profile.json`, or failing its start while `s.fail` names it): no menu row, and never
/// running, from the first frame. Switched on it starts and its row shows; the player's value set then is kept while
/// it is off again (or fails its start), and is the row's once it runs again.
fn rows_follow_the_switch(disk: &Arc<MemDisk>, cfg: LoaderConfig, id: &str, fails: bool) {
    use crate::settings::SettingValue;
    disk.put("/p/profile.json", format!("{{\"v\":1,\"mods\":[{{\"id\":\"{id}\",\"on\":{}}}]}}", fails));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(disk) as Arc<dyn Disk>);
    let mut l = Loader::new(cfg);
    let mut s = Scripts { fail: fails.then(|| id.to_owned()), ..Scripts::default() };
    l.start(&main, &mut services);
    assert_eq!(glow_of(&services, id), None, "{id}: no row before the first frame");
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    let i = l.row(id).expect("its row");
    assert_ne!(l.rows()[i].state, State::Running);
    assert_eq!(glow_of(&services, id), None, "{id}: an off (or failed) mod's rows are not the menu's");
    let switch = |l: &mut Loader, services: &mut Services, s: &mut Scripts, on: bool| {
        l.tab().edit(Edit::Switch { id: id.into(), on });
        l.frame(&main, services, s);
        l.frame(&main, services, s);
    };
    if fails {
        switch(&mut l, &mut services, &mut s, false);
        s.fail = None;
    }
    switch(&mut l, &mut services, &mut s, true);
    assert_eq!(l.rows()[i].state, State::Running, "{id}: {}", l.rows()[i].why);
    assert_eq!(glow_of(&services, id), Some(SettingValue::Bool(true)));
    // (the player sets it, then it goes off: its row goes, its value stays)
    services.settings.borrow().menu().set(id, "glow", SettingValue::Bool(false));
    services.settings.get_mut().fire(&main, services.storage.get_mut(), &[]);
    assert_eq!(glow_of(&services, id), Some(SettingValue::Bool(false)));
    switch(&mut l, &mut services, &mut s, false);
    assert_eq!(glow_of(&services, id), None, "{id}: switched off");
    if fails {
        // (on again, its start failing: still no row)
        s.fail = Some(id.to_owned());
        switch(&mut l, &mut services, &mut s, true);
        assert_ne!(l.rows()[i].state, State::Running);
        assert_eq!(glow_of(&services, id), None, "{id}: a failed start shows no row");
        switch(&mut l, &mut services, &mut s, false);
        s.fail = None;
    }
    switch(&mut l, &mut services, &mut s, true);
    assert_eq!(l.rows()[i].state, State::Running, "{id}: {}", l.rows()[i].why);
    assert_eq!(glow_of(&services, id), Some(SettingValue::Bool(false)), "{id}: the value kept while it was off");
}

/// Two player's mods `profile.json` lists on, running; one switched off while the game runs: that one stops, and the
/// other runs on. (Their rows are made off and the list turns them on: the live switch they start
/// with is the list's, or the first switch's pass would stop every mod the start turned on.)
#[test]
fn a_mod_switched_off_while_the_game_runs_stops_alone() {
    let disk = Arc::new(MemDisk::new());
    for id in ["a/one", "a/two"] {
        disk.put(format!("/p/mods/{id}/mod.toml"), script_mod(id, ""));
        disk.put(format!("/p/mods/{id}/main.js"), "");
    }
    disk.put("/p/profile.json", r#"{"v":1,"mods":[{"id":"a/one","on":true},{"id":"a/two","on":true}]}"#);
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    let (one, two) = (l.row("a/one").expect("its row"), l.row("a/two").expect("its row"));
    assert_eq!(l.rows()[one].state, State::Running, "{}", l.rows()[one].why);
    assert_eq!(l.rows()[two].state, State::Running, "{}", l.rows()[two].why);
    l.tab().edit(Edit::Switch { id: "a/two".into(), on: false });
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    assert_ne!(l.rows()[two].state, State::Running, "a/two: switched off");
    assert_eq!(l.rows()[one].state, State::Running, "a/one runs on: {}", l.rows()[one].why);
}

/// A switch's pass while the game runs starts nothing the start held back: a mod the list turns on whose permission
/// is not granted still waits, unstarted, when another mod is switched off (its live switch is on now, and the pass
/// starts a switched-on mod only through `can_start`'s grants and the confinement's check).
#[test]
fn a_switch_while_the_game_runs_never_starts_a_mod_that_waits_for_its_permissions() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/one/mod.toml", script_mod("a/one", "\"input.write\""));
    disk.put("/p/mods/a/one/main.js", "");
    disk.put("/p/mods/a/two/mod.toml", script_mod("a/two", ""));
    disk.put("/p/mods/a/two/main.js", "");
    disk.put("/p/profile.json", r#"{"v":1,"mods":[{"id":"a/one","on":true},{"id":"a/two","on":true}]}"#);
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    let (one, two) = (l.row("a/one").expect("its row"), l.row("a/two").expect("its row"));
    assert_eq!(l.rows()[one].state, State::Waits, "a/one waits for input.write: {}", l.rows()[one].why);
    assert_eq!(l.rows()[two].state, State::Running, "{}", l.rows()[two].why);
    l.tab().edit(Edit::Switch { id: "a/two".into(), on: false });
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    assert_ne!(l.rows()[two].state, State::Running, "a/two: switched off");
    assert_eq!(l.rows()[one].state, State::Waits, "a/one still waits, unstarted: {}", l.rows()[one].why);
    assert!(
        !s.calls.iter().any(|c| c.contains("a/one") && c.starts_with("start")),
        "a/one never started: {:?}",
        s.calls
    );
}

/// A mod held for its code (its warning not accepted) is not in the run: a switch made while the game runs does not take
/// it for loaded and start a mod that needs it.
#[test]
fn a_switch_while_the_game_runs_never_starts_a_mod_that_needs_a_held_one() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/code/mod.toml", script_mod("a/code", "\"exefs\""));
    disk.put("/p/mods/a/code/main.js", "");
    disk.put("/p/mods/a/code/exefs/patch.ips", "x");
    disk.put("/p/mods/a/needs/mod.toml", script_mod("a/needs", "") + "dependencies = [\"a/code\"]\n");
    disk.put("/p/mods/a/needs/main.js", "");
    disk.put("/p/mods/a/other/mod.toml", script_mod("a/other", ""));
    disk.put("/p/mods/a/other/main.js", "");
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"a/code\",\"on\":true},{\"id\":\"a/needs\",\"on\":true},{\"id\":\"a/other\",\"on\":true}]}",
    );
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    let state = |l: &Loader, id: &str| l.rows()[l.row(id).unwrap()].state;
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!((state(&l, "a/code"), state(&l, "a/needs")), (State::Held, State::NotLoaded));
    l.tab().edit(Edit::Switch { id: "a/other".into(), on: false });
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(state(&l, "a/needs"), State::NotLoaded, "what it needs is held still");
    assert_eq!(s.started, ["a/other"]);
}

/// In a game the sandbox did not confine, a switch's pass starts no player's script: two listed mods held by the
/// sandbox (`Cannot`), one switched off while the game runs; the other stays held, never started.
#[test]
fn a_switch_in_a_game_not_confined_never_starts_a_held_script() {
    let disk = Arc::new(MemDisk::new());
    for id in ["a/one", "a/two"] {
        disk.put(format!("/p/mods/{id}/mod.toml"), script_mod(id, ""));
        disk.put(format!("/p/mods/{id}/main.js"), "");
    }
    disk.put("/p/profile.json", r#"{"v":1,"mods":[{"id":"a/one","on":true},{"id":"a/two","on":true}]}"#);
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(LoaderConfig { confined: || false, ..config(&disk, &[]) });
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    let one = l.row("a/one").expect("its row");
    assert_eq!(l.rows()[one].state, State::Cannot, "held by the sandbox: {}", l.rows()[one].why);
    l.tab().edit(Edit::Switch { id: "a/two".into(), on: false });
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    assert_eq!(l.rows()[one].state, State::Cannot, "a/one still held: {}", l.rows()[one].why);
    assert!(s.started.is_empty() && !s.calls.iter().any(|c| c.starts_with("start")), "nothing started: {:?}", s.calls);
}

#[test]
fn a_native_built_in_mod_switched_off_hides_its_rows_and_keeps_their_values() {
    let disk = Arc::new(MemDisk::new());
    rows_follow_the_switch(&disk, config(&disk, &LAMP), "system/lamp", false);
}

/// A built-in script mod `system/<name>` with [`glow_mod`]'s setting, at the folder the program's embedded copies are read at.
fn system_glow(disk: &Arc<MemDisk>, name: &str) -> LoaderConfig {
    let dir = format!("/g/system_mods/{name}");
    disk.put(format!("{dir}/mod.toml"), glow_mod(&format!("system/{name}")));
    disk.put(format!("{dir}/main.js"), "");
    disk.make_dirs(Path::new("/p"));
    let sha = "0".repeat(64);
    let mut cfg = config(disk, &[]);
    cfg.system_table = SystemTable {
        mods: vec![crate::system::SystemEntry {
            name: name.to_owned().into(),
            sha256: sha.into(),
            on: true,
            always: true,
            required: false,
        }]
        .into(),
        ipc: Vec::new().into(),
    };
    cfg
}

/// A built-in mod the profile has no entry for yet (the player never switched it), switched with a channel to the
/// builder: its switch is sent too, before the player's own mods (where the builder writes the system mods' entries),
/// so that the builder keeps it; before, only the entries the profile had were sent and the switch was lost at the next
/// start.
#[test]
fn with_a_list_sink_a_built_in_mods_first_switch_is_sent() {
    let disk = Arc::new(MemDisk::new());
    let cfg = system_glow(&disk, "glow");
    disk.put("/p/mods/grass/romfs/x.bin", "x");
    let profile = "{\"v\": 1, \"mods\": [{\"id\": \"local/grass\", \"on\": true}]}";
    disk.put("/p/profile.json", profile);
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(cfg);
    type Sent = Vec<Vec<super::SinkEntry>>;
    let sent: Arc<std::sync::Mutex<Sent>> = Arc::default();
    let s = Arc::clone(&sent);
    l.set_list_sink(Box::new(move |m| {
        s.lock().unwrap().push(m.to_vec());
        true
    }));
    let mut scripts = Scripts::default();
    l.start(&main, &mut services);
    l.frame(&main, &mut services, &mut scripts);
    l.tab().edit(Edit::Switch { id: "system/glow".into(), on: false });
    l.frame(&main, &mut services, &mut scripts);
    assert_eq!(
        sent.lock().unwrap().last().cloned(),
        Some(vec![
            ("system/glow".to_owned(), false, None, crate::perms::GrantExtras::default(), None),
            ("local/grass".to_owned(), true, None, crate::perms::GrantExtras::default(), None)
        ])
    );
    assert_eq!(disk.text("/p/profile.json").unwrap(), profile, "the builder writes the profile");
}

/// Without a channel to the builder the loader writes the profile itself: a built-in mod's first switch gets its entry
/// with the built-in mods' at the top of the list, as the builder places it.
#[test]
fn a_built_in_mods_first_switch_is_written_with_the_built_in_ones() {
    let disk = Arc::new(MemDisk::new());
    let cfg = system_glow(&disk, "glow");
    disk.put("/p/mods/grass/romfs/x.bin", "x");
    disk.put("/p/profile.json", "{\"v\": 1, \"mods\": [{\"id\": \"local/grass\", \"on\": true}]}");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(cfg);
    let mut scripts = Scripts::default();
    l.start(&main, &mut services);
    l.frame(&main, &mut services, &mut scripts);
    l.tab().edit(Edit::Switch { id: "system/glow".into(), on: false });
    l.frame(&main, &mut services, &mut scripts);
    let written = list::ModsList::parse(disk.text("/p/profile.json").unwrap().as_bytes()).unwrap();
    let mods: Vec<(&str, bool)> = written.mods.iter().map(|m| (m.id.as_str(), m.enabled)).collect();
    assert_eq!(mods, [("system/glow", false), ("local/grass", true)]);
}

/// #3939 review 8593: a built-in mod anchored in a campaign (a toolbox mod) runs with no campaign at every start: the
/// loader says nothing of its anchored folder then; a player's mod in the same case is still said.
#[test]
fn a_built_in_anchored_mod_with_no_campaign_is_silent() {
    host_sys::fake::reset();
    let disk = Arc::new(MemDisk::new());
    let cfg = system_glow(&disk, "lib");
    disk.put(
        "/g/system_mods/lib/mod.toml",
        glow_mod("system/lib").replacen("entry = ", "anchor = \"data\"\nentry = ", 1),
    );
    disk.put(
        "/p/mods/a/lib/mod.toml",
        "id = \"a/lib\"\nname = \"Lib\"\nversion = \"1.0.0\"\napi = \"0.3\"\nruntime = \"js\"\nanchor = \"data\"\n\
         entry = \"main.js\"\n",
    );
    disk.put("/p/mods/a/lib/main.js", "");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/lib\"}]}");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(cfg);
    let mut scripts = Scripts::default();
    l.start(&main, &mut services);
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut scripts);
    }
    let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
    let said = |id: &str| lines.iter().any(|t| t.contains(&format!("{id}: no campaign for its anchored folder")));
    assert!(!said("system/lib"), "a built-in mod: silent ({lines:?})");
    assert!(said("a/lib"), "a player's mod: said ({lines:?})");
}

#[test]
fn a_script_built_in_mod_switched_off_hides_its_rows_and_keeps_their_values() {
    let disk = Arc::new(MemDisk::new());
    let cfg = system_glow(&disk, "glow");
    rows_follow_the_switch(&disk, cfg, "system/glow", false);
}

#[test]
fn a_built_in_mod_an_old_option_turned_off_stays_off_until_the_mods_tab_says_otherwise() {
    for (listed, on) in [(None, false), (Some(true), true)] {
        let disk = Arc::new(MemDisk::new());
        let mut cfg = system_glow(&disk, "glow");
        cfg.systems_off = vec!["system/glow".to_owned()];
        if let Some(e) = listed {
            disk.put("/p/profile.json", format!("{{\"v\":1,\"mods\":[{{\"id\":\"system/glow\",\"on\":{e}}}]}}"));
        }
        let main = MainThread::for_tests();
        let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut l = Loader::new(cfg);
        let mut s = Scripts::default();
        l.start(&main, &mut services);
        l.frame(&main, &mut services, &mut s);
        l.frame(&main, &mut services, &mut s);
        let i = l.row("system/glow").expect("its row");
        assert_eq!(l.rows()[i].enabled, on, "listed {listed:?}");
    }
}

#[test]
fn a_players_mod_switched_off_hides_its_rows_and_keeps_their_values() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/glow/mod.toml", glow_mod("a/glow"));
    disk.put("/p/mods/a/glow/main.js", "");
    rows_follow_the_switch(&disk, config(&disk, &[]), "a/glow", false);
}

#[test]
fn a_players_mod_whose_start_fails_hides_its_rows_and_keeps_their_values() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/glow/mod.toml", glow_mod("a/glow"));
    disk.put("/p/mods/a/glow/main.js", "");
    rows_follow_the_switch(&disk, config(&disk, &[]), "a/glow", true);
}

#[test]
fn a_reload_that_does_not_compile_keeps_the_old_instances_rows() {
    host_sys::fake::reset();
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/glow/mod.toml", glow_mod("a/glow"));
    disk.put("/p/mods/a/glow/main.js", "");
    // (switched on: a mod the profile does not list yet is off, as every other running-mod test's profile says)
    disk.put("/p/profile.json", r#"{"v":1,"mods":[{"id":"a/glow","on":true}]}"#);
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    let i = l.row("a/glow").expect("its row");
    assert_eq!(l.rows()[i].state, State::Running, "{}", l.rows()[i].why);
    assert!(glow_of(&services, "a/glow").is_some(), "its rows show while it runs");
    s.check_fails = Some("src/main.ts:3:7: Expected `;`".into());
    l.watch().request("a/glow").unwrap();
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    assert_eq!(l.rows()[l.row("a/glow").unwrap()].state, State::Running, "the old instance runs on");
    assert!(glow_of(&services, "a/glow").is_some(), "and its rows stay");
}

#[test]
fn a_required_built_in_mod_refuses_to_be_switched_off() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/profile.json", r#"{"v":1,"mods":[{"id":"system/pillar","on":false}]}"#);
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &PILLAR));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    assert!(l.rows()[0].enabled, "profile.json's off is not taken for a required mod");
    assert_eq!(l.rows()[0].state, State::Running, "{}", l.rows()[0].why);
    l.tab().edit(Edit::Switch { id: "system/pillar".into(), on: false });
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    assert!(l.rows()[0].enabled);
    assert_eq!(l.rows()[0].state, State::Running, "the Mods tab's switch is refused");
    assert_eq!(menu_rows_of(&services, "system/pillar"), 1);
}

static LOST_MANIFEST: LazyLock<Manifest> = LazyLock::new(|| Manifest {
    id: Cow::Borrowed("system/lost"),
    name: Cow::Borrowed("Lost"),
    version: Cow::Borrowed("1.0.0"),
    permissions: Cow::Borrowed(&["hooks.unsafe"]),
    sites: Cow::Borrowed(&["camera.lens", "lost.step"]),
    settings: Cow::Borrowed(&[]),
    enabled: Enabled::Always,
    required: false,
});

static LOST: [NativeMod; 1] = [NativeMod { name: "lost", json: "", parsed: &LOST_MANIFEST, ctor: || Box::new(Clock) }];

#[test]
fn a_built_in_mod_whose_site_this_build_does_not_place_is_held_with_why() {
    // (a supported build whose tables have no place for one of the mod's sites: the build left the mod out, and the
    // game holds it back saying which; a build the tables do not name holds nothing back: nothing is placed there)
    let disk = Arc::new(MemDisk::new());
    disk.make_dirs(Path::new("/u"));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    host_sys::fake::set_build("1.0.0", "e0f3ccfaf50065ae4ea01eb5aeb13b1a45da3348");
    let mut l = Loader::new(config(&disk, &LOST));
    l.start(&main, &mut services);
    l.frame(&main, &mut services, &mut Scripts::default());
    let row = &l.rows()[0];
    assert_eq!(row.state, State::Held, "{row:?}");
    let why = row.held.clone().unwrap_or_default();
    assert!(why.contains("not available for your game version") && why.contains("lost.step"), "{why}");
    assert!(!why.contains("camera.lens"), "the core's site is placed: {why}");
    host_sys::fake::set_build("1.0.0", "0000000000000000000000000000000000000000");
    let mut l = Loader::new(config(&disk, &LOST));
    l.start(&main, &mut services);
    assert!(l.rows()[0].held.is_none(), "a build the tables do not name");
    host_sys::fake::set_build("", "");
}

#[test]
fn folders_and_their_ids() {
    assert!(folder_matches("hd-grass", "mooki/hd-grass"));
    assert!(folder_matches("mooki/hd-grass", "mooki/hd-grass"));
    assert!(folder_matches("contents/x/mooki/hd-grass", "mooki/hd-grass"));
    assert!(!folder_matches("other/hd-grass", "mooki/hd-grass"));
    assert!(!folder_matches("xmooki/hd-grass", "mooki/hd-grass"));
}

/// An emulators' layout mod a start has to make something of.
fn cheats_mod(disk: &MemDisk, name: &str) {
    files_mod(disk, name);
    disk.put(format!("/p/mods/{name}/cheats/a.txt"), "x");
}

fn files_mod(disk: &MemDisk, name: &str) {
    disk.put(format!("/p/mods/{name}/romfs/x.bin"), "x");
}

#[test]
fn the_scan_needs_no_services_and_the_start_prepares_what_it_chose() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/hud/mod.toml", script_mod("a/hud", "\"storage\""));
    files_mod(&disk, "grass");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/hud\",\"on\":true,\"granted\":[\"storage\"]}]}");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let snap = l.tab().snapshot(false);
    assert_eq!(snap.rows.len(), 2, "the tab has rows before the first frame");
    assert_eq!(snap.rows[0].id, "a/hud");
    assert_eq!(snap.changed, 0);
    assert!(snap.rows[0].page.as_ref().is_some_and(|p| p.permissions.is_empty()), "no service yet: no permission rows");
    assert_eq!(l.rows()[0].state, State::Pending);
    assert!(l.loads("local/grass"));
    l.scan(); // (once: a second call does nothing)
    assert_eq!(l.rows().len(), 2);
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.start(&main, &mut services);
    assert_eq!(l.rows()[0].state, State::Pending, "granted: it starts at the next frames");
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    assert_eq!(s.started, ["a/hud"]);
}

#[test]
fn the_old_list_is_never_read() {
    // (the profile's list is the only one: the game folder's mods.json and longshot_mods.txt, the lists before it, are
    // read by neither the game nor the build, and left as they are)
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "a");
    disk.put("/g/longshot_mods.txt", "off a\n");
    disk.put("/g/mods.json", "{\"mods\":[{\"id\":\"local/a\",\"enabled\":false}]}");
    disk.put("/g/mods-trust.json", "{\"mods\":[]}");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert!(l.rows()[0].enabled);
    assert!(disk.get("/p/profile.json").is_none());
    assert!(disk.get("/g/longshot_mods.txt").is_some() && disk.get("/g/mods.json").is_some());
    assert_eq!(l.trust_path.as_deref(), Some(Path::new("/p/trust.json")), "never the game folder's trust file");
}

#[test]
fn a_change_of_the_order_or_a_switch_asks_for_a_restart_until_it_is_undone() {
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "a");
    files_mod(&disk, "b");
    disk.make_dirs(Path::new("/u"));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    // (not watched: a files mod's switch waits for a start)
    let mut cfg = config(&disk, &[]);
    cfg.switch = |name| (name == "HOS_MODS_WATCH").then(|| "0".to_owned());
    let mut l = Loader::new(cfg);
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    assert_eq!(l.changed(), 0);
    l.tab().edit(Edit::Switch { id: "local/a".into(), on: false });
    l.frame(&main, &mut services, &mut s);
    assert_ne!(l.tab().snapshot(false).changed, 0);
    l.tab().edit(Edit::Switch { id: "local/a".into(), on: true });
    l.frame(&main, &mut services, &mut s);
    assert_eq!(l.tab().snapshot(false).changed, 0);
    l.tab().edit(Edit::Move { id: "local/b".into(), up: true });
    l.frame(&main, &mut services, &mut s);
    assert_ne!(l.changed(), 0);
}

#[test]
fn a_move_takes_another_mods_place_and_no_system_mods() {
    let disk = Arc::new(MemDisk::new());
    for name in ["a", "b", "c"] {
        files_mod(&disk, name);
    }
    disk.make_dirs(Path::new("/u"));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    // (the layers published, as the game does after the start: they serve these mods' files already)
    let layers = content::layers::Layers::new();
    l.publish_layers(&layers, None, None);
    let mut s = Scripts::default();
    let order = |l: &Loader| l.tab().snapshot(false).rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>();
    let mut go = |l: &mut Loader, id: &str, to: &str| {
        l.tab().edit(Edit::MoveTo { id: id.into(), to: to.into() });
        l.frame(&main, &mut services, &mut s);
        order(l)
    };
    assert_eq!(go(&mut l, "local/a", "local/c"), ["local/b", "local/c", "local/a"]);
    assert_ne!(l.changed(), 0, "the order applies at the next start");
    assert_eq!(go(&mut l, "local/a", "local/b"), ["local/a", "local/b", "local/c"], "and back up");
    assert_eq!(l.changed(), 0);
    // (a row made a system mod's: it is not moved, and nothing moves to or past it)
    l.rows[0].system = true;
    assert_eq!(go(&mut l, "local/c", "local/a"), ["local/a", "local/b", "local/c"]);
    assert_eq!(go(&mut l, "local/a", "local/c"), ["local/a", "local/b", "local/c"]);
    assert_eq!(go(&mut l, "local/c", "local/b"), ["local/a", "local/c", "local/b"]);
}

#[test]
fn a_mod_that_asks_to_load_last_stays_below_the_others() {
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "b");
    files_mod(&disk, "c");
    for id in ["r/a", "r/d"] {
        let name = id.rsplit('/').next().unwrap();
        disk.put(
            format!("/p/mods/{name}/mod.toml"),
            format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\norder = \"last\"\n"),
        );
        disk.put(format!("/p/mods/{name}/romfs/x.bin"), "x");
    }
    disk.make_dirs(Path::new("/u"));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    let order = |l: &Loader| l.tab().snapshot(false).rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>();
    // (by name r/a would be first: it asks to load last)
    assert_eq!(order(&l), ["local/b", "local/c", "r/a", "r/d"]);
    assert_eq!(
        l.tab().snapshot(false).rows.iter().map(|r| r.loads_last).collect::<Vec<_>>(),
        [false, false, true, true]
    );
    let mut go = |l: &mut Loader, e: Edit| {
        l.tab().edit(e);
        l.frame(&main, &mut services, &mut s);
        order(l)
    };
    let to = |id: &str, to: &str| Edit::MoveTo { id: id.into(), to: to.into() };
    // (nothing passes between the two groups; each is put in order within itself)
    assert_eq!(go(&mut l, to("r/a", "local/b")), ["local/b", "local/c", "r/a", "r/d"]);
    assert_eq!(go(&mut l, to("local/b", "r/d")), ["local/b", "local/c", "r/a", "r/d"]);
    assert_eq!(go(&mut l, Edit::Move { id: "local/c".into(), up: false }), ["local/b", "local/c", "r/a", "r/d"]);
    assert_eq!(go(&mut l, Edit::Move { id: "r/a".into(), up: true }), ["local/b", "local/c", "r/a", "r/d"]);
    assert_eq!(go(&mut l, to("r/d", "r/a")), ["local/b", "local/c", "r/d", "r/a"]);
}

#[test]
fn no_mods_folder_publishes_an_empty_tab() {
    let disk = Arc::new(MemDisk::new());
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let snap = l.tab().snapshot(false);
    assert!(snap.rows.is_empty());
    assert_eq!(snap.changed, 0);
    assert!(disk.get("/g/modcache/mods_json.txt").is_none(), "nothing written into the game folder");
}

/// A switch of the build's table names a mod by its id: no `local/` guessed in front of a folder's name, and a mod of
/// the emulators' layout is on only once its code is accepted.
#[test]
fn a_switch_names_a_mod_by_its_id() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/fps/exefs/a.ips", "AAAA");
    disk.put("/p/mods/a/plain/mod.toml", script_mod("a/plain", ""));
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/plain\",\"on\":true},{\"id\":\"local/fps\",\"on\":true}]}");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert!(l.switch_on("a/plain"), "a manifest mod that is on");
    assert!(!l.switch_on("fps"), "a folder's name is no id");
    assert!(!l.switch_on("local/fps"), "its code not accepted: off");
    assert!(!l.switch_on("a/gone"), "a mod no longer in the mods folder is off");
}

#[test]
fn a_mods_own_sites_wait_for_the_players_yes_then_for_a_build() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/hook/mod.toml", script_mod("a/hook", ""));
    disk.put("/p/mods/a/hook/sites.toml", "[sites.one]\n");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/hook\",\"on\":true}]}");
    let hash = format!("sha256:{}", crate::system::hex(&crate::system::sha256(b"[sites.one]\n")));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    assert_eq!(l.rows()[0].state, State::Held);
    assert!(!l.rows()[0].live, "its code is the start's");
    let row = l.tab().snapshot(false).rows[0].clone();
    assert!(row.asks && !row.build);
    assert!(row.warning.contains("a/hook brings code of its own"), "{}", row.warning);
    l.tab().edit(Edit::Accept { id: "a/hook".into() });
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    let trust = disk.text("/p/trust.json").expect("the yes is kept");
    assert!(trust.contains(&hash), "{trust}");
    assert!(trust.contains(&disk_from(&*disk, "/p/mods/a/hook")), "bound to its copy: {trust}");
    let row = l.tab().snapshot(false).rows[0].clone();
    assert!(!row.asks && row.build && row.warning.is_empty());
    assert!(s.started.is_empty(), "held until the game is built with its sites");
    // (the next start, after a build that took its sites as they are)
    disk.put(
        "/g/mod_sites.txt",
        format!("# mod_sites.txt 2: test\na/hook\t{hash}\tone\t3\tworker\tevent\tafter\t0\t-\t-\t-\t\n"),
    );
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    assert_eq!(l.rows()[0].state, State::Pending);
    let row = l.tab().snapshot(false).rows[0].clone();
    assert!(!row.asks && !row.build);
}

/// A mod folder `dir` as `mod import` writes an ExeFS mod (`permissions = ["exefs"]`, a patch, a RomFS file), on in the
/// profile's list.
fn exefs_mod(disk: &MemDisk, dir: &str, id: &str, patch: &str) {
    disk.put(
        format!("{dir}/mod.toml"),
        format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\npermissions = [\"exefs\"]\n"),
    );
    disk.put(format!("{dir}/exefs/0123456789abcdef.ips"), patch);
    disk.put(format!("{dir}/romfs/a.bin"), "a");
}

/// A mod's row as the Mods tab reads it: whether its code asks, and its permissions granted, by name.
fn granted_row(l: &Loader, id: &str) -> (bool, Vec<String>) {
    let snap = l.tab().snapshot(false);
    let row = snap.rows.iter().find(|r| r.id == id).expect("its row");
    let page = row.page.as_ref().expect("its page");
    let mut g: Vec<String> = page.permissions.iter().filter(|p| p.granted).map(|p| p.name.clone()).collect();
    g.sort();
    (row.asks, g)
}

/// A loader started on `cfg`, its first frame done.
fn started_on(disk: &Arc<MemDisk>, cfg: LoaderConfig) -> (Loader, Services) {
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(disk) as Arc<dyn Disk>);
    let mut l = Loader::new(cfg);
    l.start(&main, &mut services);
    l.frame(&main, &mut services, &mut Scripts::default());
    (l, services)
}

/// The trust file's entry of `id`'s copy in `dir`: its `"accepted"` and `"granted"`.
fn trust_entry(disk: &MemDisk, id: &str, dir: &str) -> (Option<String>, Option<String>) {
    let list = list::ModsList::parse(disk.text("/p/trust.json").expect("a trust file").as_bytes()).unwrap();
    let e = trust::entry(&list, id, &disk_from(disk, dir));
    (e.and_then(|e| e.string("accepted")).flatten(), e.and_then(|e| e.raw("granted")).map(str::to_owned))
}

/// #3316: a mod with ExeFS code and no script (as `mod import` writes one) accepted in the Mods tab is granted `exefs`
/// with that yes, kept in the trust file beside the hash, so its page and the launcher do not say `exefs` is still to
/// grant, where nothing can grant it (a required permission has no switch, and the code is not asked for again). The
/// change is made from the file as it is then: a grant another program kept since the start stays, and `profile.json`
/// is not written.
#[test]
fn accepting_a_mods_exefs_code_grants_it_exefs() {
    let disk = Arc::new(MemDisk::new());
    let dir = "/p/mods/local~freecam";
    exefs_mod(&disk, dir, "local/freecam", "PATCHEOF");
    let list = "{\"mods\":[{\"id\":\"local/freecam\",\"on\":true}]}";
    disk.put("/p/profile.json", list);
    let main = MainThread::for_tests();
    let (mut l, mut services) = started_on(&disk, config(&disk, &[]));
    assert_eq!(granted_row(&l, "local/freecam"), (true, vec![]), "its code waits for the player's yes");
    // (the launcher keeps a grant of the copy's while the game runs)
    let from = disk_from(&*disk, dir);
    disk.put(
        "/p/trust.json",
        format!("{{\"mods\":[{{\"id\":\"local/freecam\",\"from\":\"{from}\",\"granted\":[\"memory.read\"]}}]}}"),
    );
    l.tab().edit(Edit::Accept { id: "local/freecam".into() });
    l.frame(&main, &mut services, &mut Scripts::default());
    assert_eq!(granted_row(&l, "local/freecam"), (false, vec!["exefs".to_owned()]), "granted with the yes");
    let (accepted, granted) = trust_entry(&disk, "local/freecam", dir);
    assert!(accepted.is_some_and(|h| h.starts_with("sha256:")));
    assert_eq!(granted.as_deref(), Some("[\"memory.read\",\"exefs\"]"), "added to what the file holds now");
    assert_eq!(disk.text("/p/profile.json").as_deref(), Some(list), "profile.json not written");
    // (the next start, as after the build: still granted, nothing to ask)
    let (l, _) = started_on(&disk, config(&disk, &[]));
    assert_eq!(granted_row(&l, "local/freecam"), (false, vec!["exefs".to_owned()]));
}

/// #3316: a mod whose ExeFS code a player accepted in the Mods tab before the Accept granted `exefs` (its trust file
/// entry has the hash alone) is granted it at the next start, kept in the trust file: the yes to its code was that
/// grant, and nothing would ask for it again. Code changed since (another hash) is not accepted and gets nothing. A
/// confined start and the test mode's write nothing, and the change is made only while the file still holds the yes.
#[test]
fn code_accepted_without_its_grant_is_granted_it_at_the_next_start() {
    let disk = Arc::new(MemDisk::new());
    let mods = [
        ("local~freecam", "local/freecam", "PATCHEOF"),
        ("local~other", "local/other", "PATCHEOF"),
        ("local~changed", "local/changed", "NEWBYTES"),
    ];
    let hash = code_hash(&[("exefs/0123456789abcdef.ips".into(), b"PATCHEOF".to_vec())]);
    let mut entries = Vec::new();
    let mut list = Vec::new();
    for (folder, id, patch) in mods {
        let dir = format!("/p/mods/{folder}");
        exefs_mod(&disk, &dir, id, patch);
        // (the hash of the patch the player said yes to: the second mod's patch has changed since)
        entries.push(format!("{{\"id\":\"{id}\",\"from\":\"{}\",\"accepted\":\"{hash}\"}}", disk_from(&*disk, &dir)));
        list.push(format!("{{\"id\":\"{id}\",\"on\":true}}"));
    }
    let alone = format!("{{\"mods\":[{}]}}", entries.join(","));
    disk.put("/p/trust.json", alone.clone());
    disk.put("/p/profile.json", format!("{{\"mods\":[{}]}}", list.join(",")));
    // (a confined start: nothing granted, nothing written)
    let mut cfg = config(&disk, &[]);
    cfg.sandboxed = confined;
    let (l, _) = started_on(&disk, cfg);
    assert_eq!(granted_row(&l, "local/freecam"), (false, vec![]));
    assert_eq!(disk.text("/p/trust.json").as_deref(), Some(alone.as_str()), "a confined start writes nothing");
    // (the test mode, the same mod as the development mod it tests: nothing written)
    exefs_mod(&disk, "/t/freecam", "local/freecam", "PATCHEOF");
    let mut cfg = config(&disk, &[]);
    cfg.switch = |name| (name == "HOS_MOD_TESTS").then(|| "/t/freecam".into());
    cfg.dev_mods = vec!["/t/freecam".into()];
    let (l, _) = started_on(&disk, cfg);
    assert!(l.tests_on());
    assert_eq!(disk.text("/p/trust.json").as_deref(), Some(alone.as_str()), "the test mode writes nothing");
    // (a start of the player's game: the yes grants it now, both mods in one change of the file, one lock)
    let locks = Arc::new(Locks::new(&disk, false));
    let mut cfg = config(&disk, &[]);
    cfg.disk = Arc::clone(&locks) as Arc<dyn Disk>;
    let (mut l, _) = started_on(&disk, cfg);
    assert_eq!(locks.taken.load(std::sync::atomic::Ordering::Relaxed), 1, "the lock taken once for both");
    assert_eq!(granted_row(&l, "local/freecam"), (false, vec!["exefs".to_owned()]), "accepted before: granted now");
    assert_eq!(granted_row(&l, "local/other"), (false, vec!["exefs".to_owned()]));
    assert_eq!(granted_row(&l, "local/changed"), (true, vec![]), "its code changed: asked again, nothing granted");
    let (_, granted) = trust_entry(&disk, "local/freecam", "/p/mods/local~freecam");
    assert_eq!(granted.as_deref(), Some("[\"exefs\"]"), "kept");
    assert_eq!(trust_entry(&disk, "local/changed", "/p/mods/local~changed").1, None);
    // (the change is made from the file as it is: a yes taken back since leaves nothing to grant)
    disk.put("/p/trust.json", "{\"mods\":[]}");
    let change = TrustChange { id: "local/freecam".into(), hash, accept: false, grants: vec!["exefs".into()] };
    assert_eq!(l.trust_grant(&[change]), [Kept::No]);
    assert_eq!(disk.text("/p/trust.json").as_deref(), Some("{\"mods\":[]}"), "nothing written");
}

/// The start's grants never take the trust file to the size its readers refuse ([`list::LIST_MAX`]): of two mods due,
/// with room in the file for one grant, one is written and the other waits, and the file stays one every reader reads.
#[test]
fn the_starts_grants_keep_the_trust_file_readable() {
    let disk = Arc::new(MemDisk::new());
    let hash = code_hash(&[("exefs/0123456789abcdef.ips".into(), b"PATCHEOF".to_vec())]);
    let mut text: Option<String> = None;
    for (folder, id) in [("local~freecam", "local/freecam"), ("local~other", "local/other")] {
        let dir = format!("/p/mods/{folder}");
        exefs_mod(&disk, &dir, id, "PATCHEOF");
        let from = disk_from(&*disk, &dir);
        text = Some(trust::edit(text.as_deref().map(str::as_bytes), id, &from, "accepted", &hash).unwrap());
    }
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"local/freecam\",\"on\":true},{\"id\":\"local/other\",\"on\":true}]}",
    );
    // (what one grant adds to the file compact, as an edit writes one near the limit, and a padding entry that leaves
    // room for one and a half)
    let one = text.clone().unwrap();
    let from = disk_from(&*disk, "/p/mods/local~freecam");
    let with = trust::edit(Some(one.as_bytes()), "local/freecam", &from, "granted", "[\"exefs\"]").unwrap();
    let grant = trust::compact(&with).len() - trust::compact(&one).len();
    let pad = format!("content:sha256:{}", "2".repeat(64));
    let padded = |n: usize| {
        let t = trust::edit(
            Some(one.as_bytes()),
            "pad/x",
            &pad,
            "net",
            &format!("[\"net:https://{}.example\"]", "a".repeat(n)),
        );
        trust::compact(&t.unwrap())
    };
    let base = padded(0).len();
    let full = padded(list::LIST_MAX - 1 - grant - grant / 2 - base);
    assert!(full.len() + grant < list::LIST_MAX && full.len() + 2 * grant >= list::LIST_MAX);
    disk.put("/p/trust.json", full.clone());
    let (l, _) = started_on(&disk, config(&disk, &[]));
    let rows = [granted_row(&l, "local/freecam"), granted_row(&l, "local/other")];
    let exefs = (false, vec!["exefs".to_owned()]);
    assert_eq!(rows.iter().filter(|r| **r == exefs).count(), 1, "one granted, the other waits: {rows:?}");
    let now = disk.text("/p/trust.json").unwrap();
    assert!(now.len() < list::LIST_MAX, "still a file its readers read");
    assert_eq!(now.len(), full.len() + grant);
    let list = list::ModsList::parse(now.as_bytes()).expect("a list");
    assert!(list.entry("local/freecam").is_some() && list.entry("local/other").is_some(), "both yeses kept");
}

/// A disk whose profile's edit lock another program holds for the whole wait (`held`), else free, counting the times
/// it is taken.
struct Locks {
    mem: Arc<MemDisk>,
    held: std::sync::atomic::AtomicBool,
    taken: std::sync::atomic::AtomicUsize,
    /// Each write in place of the trust file takes this long (ms) once it has begun, `writes` counting those begun.
    stall_ms: std::sync::atomic::AtomicU64,
    writes: std::sync::atomic::AtomicUsize,
    /// Each read of the trust file takes this long (ms).
    read_stall_ms: std::sync::atomic::AtomicU64,
    /// The trust writer's reads of the trust file wait while this is set, `reads_held` counting those that waited.
    read_hold: std::sync::atomic::AtomicBool,
    reads_held: std::sync::atomic::AtomicUsize,
    /// The trust file's write of this number (1 the first) leaves the file part new, part old (its new bytes over the
    /// old, uncut), and waits there while `tear_hold` is set (`torn` set while it waits), then finishes; 0 none.
    tear_at: std::sync::atomic::AtomicUsize,
    tear_hold: std::sync::atomic::AtomicBool,
    torn: std::sync::atomic::AtomicBool,
    /// The trust file's write of this number (1 the first) is refused, the file as it was; 0 none.
    refuse_at: std::sync::atomic::AtomicUsize,
    /// Every write of the trust file refused.
    refuse_all: std::sync::atomic::AtomicBool,
    /// The trust file's writes refused by number: bit `n` the write `n` (1 the first).
    refuse_mask: std::sync::atomic::AtomicU64,
    /// The trust writer's reads of the trust file: one a change, confined (before its request to the builder) or not.
    worker_reads: std::sync::atomic::AtomicUsize,
}

/// Waits (ten seconds at most) until `done`.
fn wait_until(done: impl Fn() -> bool) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !done() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

impl Locks {
    fn new(mem: &Arc<MemDisk>, held: bool) -> Self {
        Locks {
            mem: Arc::clone(mem),
            held: std::sync::atomic::AtomicBool::new(held),
            taken: std::sync::atomic::AtomicUsize::new(0),
            stall_ms: std::sync::atomic::AtomicU64::new(0),
            writes: std::sync::atomic::AtomicUsize::new(0),
            read_stall_ms: std::sync::atomic::AtomicU64::new(0),
            read_hold: std::sync::atomic::AtomicBool::new(false),
            reads_held: std::sync::atomic::AtomicUsize::new(0),
            tear_at: std::sync::atomic::AtomicUsize::new(0),
            tear_hold: std::sync::atomic::AtomicBool::new(false),
            torn: std::sync::atomic::AtomicBool::new(false),
            refuse_at: std::sync::atomic::AtomicUsize::new(0),
            refuse_all: std::sync::atomic::AtomicBool::new(false),
            refuse_mask: std::sync::atomic::AtomicU64::new(0),
            worker_reads: std::sync::atomic::AtomicUsize::new(0),
        }
    }
}

impl Disk for Locks {
    fn read(&self, path: &Path, limit: usize) -> Result<Vec<u8>, crate::disk::DiskError> {
        // (the trust file's reads alone: a job that reaches its write late)
        if path.ends_with("trust.json") {
            let ms = self.read_stall_ms.load(std::sync::atomic::Ordering::Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(ms));
            if std::thread::current().name() == Some("mods-trust") {
                self.worker_reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            if std::thread::current().name() == Some("mods-trust")
                && self.read_hold.load(std::sync::atomic::Ordering::Relaxed)
            {
                self.reads_held.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                wait_until(|| !self.read_hold.load(std::sync::atomic::Ordering::Relaxed));
            }
        }
        self.mem.read(path, limit)
    }
    fn read_inside(&self, root: &Path, rel: &str, limit: usize) -> Result<Vec<u8>, crate::disk::DiskError> {
        self.mem.read_inside(root, rel, limit)
    }
    fn list(&self, dir: &Path) -> Option<Vec<crate::disk::Entry>> {
        self.mem.list(dir)
    }
    fn kind(&self, path: &Path) -> Option<EntryKind> {
        self.mem.kind(path)
    }
    fn write_atomic(&self, path: &Path, data: &[u8]) -> bool {
        self.mem.write_atomic(path, data)
    }
    fn write_in_place(&self, path: &Path, data: &[u8]) -> bool {
        // (the trust file's writes alone: the profile's own are the frame's)
        if path.ends_with("trust.json") {
            let n = self.writes.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            let ms = self.stall_ms.load(std::sync::atomic::Ordering::Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(ms));
            if n == self.refuse_at.load(std::sync::atomic::Ordering::Relaxed)
                || self.refuse_all.load(std::sync::atomic::Ordering::Relaxed)
                || (n < 64 && self.refuse_mask.load(std::sync::atomic::Ordering::Relaxed) & (1 << n) != 0)
            {
                return false;
            }
            if n == self.tear_at.load(std::sync::atomic::Ordering::Relaxed) {
                // (the new bytes over the old, not yet cut: what a reader without the lock sees part way)
                let mut torn = data.to_vec();
                let old = self.mem.get(path).unwrap_or_default();
                torn.extend_from_slice(old.get(data.len()..).unwrap_or_default());
                torn.extend_from_slice(b"}]");
                self.mem.put(path, torn);
                self.torn.store(true, std::sync::atomic::Ordering::Relaxed);
                wait_until(|| !self.tear_hold.load(std::sync::atomic::Ordering::Relaxed));
            }
        }
        self.mem.write_in_place(path, data)
    }
    fn rename(&self, from: &Path, to: &Path) -> bool {
        self.mem.rename(from, to)
    }
    fn link(&self, from: &Path, to: &Path) -> bool {
        self.mem.link(from, to)
    }
    fn remove_file(&self, path: &Path) -> bool {
        self.mem.remove_file(path)
    }
    fn remove_dir(&self, path: &Path) -> bool {
        self.mem.remove_dir(path)
    }
    fn sync_dir(&self, path: &Path) {
        self.mem.sync_dir(path);
    }
    fn make_dirs(&self, path: &Path) -> bool {
        self.mem.make_dirs(path)
    }
    fn edit_lock(&self, _profile: &Path) -> Option<EditLock> {
        self.taken.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        (!self.held.load(std::sync::atomic::Ordering::Relaxed)).then(EditLock::none)
    }
    fn file_lock(&self, path: &Path, alone: bool) -> Locking {
        self.mem.file_lock(path, alone)
    }
}

/// The trust file is changed only under the profile's edit lock, through the game's disk as the game makes it: while
/// another program holds it, neither the start's grant nor the Accept writes it (the Accept's yes and grant last the
/// run).
#[test]
fn the_trust_file_waits_for_the_profiles_edit_lock() {
    let mem = Arc::new(MemDisk::new());
    let dir = "/p/mods/local~freecam";
    exefs_mod(&mem, dir, "local/freecam", "PATCHEOF");
    mem.put("/p/profile.json", "{\"mods\":[{\"id\":\"local/freecam\",\"on\":true}]}");
    let hash = code_hash(&[("exefs/0123456789abcdef.ips".into(), b"PATCHEOF".to_vec())]);
    let alone = format!(
        "{{\"mods\":[{{\"id\":\"local/freecam\",\"from\":\"{}\",\"accepted\":\"{hash}\"}}]}}",
        disk_from(&*mem, dir)
    );
    mem.put("/p/trust.json", alone.clone());
    let main = MainThread::for_tests();
    // (the game's disk: the system's under the mod store's and the system mods', each passing the lock on)
    let disk: Arc<dyn Disk> = Arc::new(crate::system_disk::SystemDisk::new(
        Arc::new(crate::store_disk::StoreDisk::new(Arc::new(Locks::new(&mem, true)), Path::new("/s"))),
        Path::new("/g/system_mods"),
        Vec::new(),
    ));
    assert!(disk.edit_lock(Path::new("/p")).is_none(), "the system disk's answer, passed on");
    let mut cfg = config(&mem, &[]);
    cfg.disk = Arc::clone(&disk);
    let (l, _) = started_on(&mem, cfg);
    assert_eq!(granted_row(&l, "local/freecam"), (false, vec![]), "not granted: the file was not changed");
    assert_eq!(mem.text("/p/trust.json").as_deref(), Some(alone.as_str()), "the start's grant waits");
    // (a mod not accepted yet: the Accept keeps nothing, its yes and grant last the run)
    mem.put("/p/trust.json", "{\"mods\":[]}");
    let mut cfg = config(&mem, &[]);
    cfg.disk = disk;
    let mut services = Services::for_tests(Arc::clone(&mem) as Arc<dyn Disk>);
    let mut l = Loader::new(cfg);
    l.start(&main, &mut services);
    l.tab().edit(Edit::Accept { id: "local/freecam".into() });
    l.frame(&main, &mut services, &mut Scripts::default());
    assert_eq!(granted_row(&l, "local/freecam"), (false, vec!["exefs".to_owned()]), "for this run");
    assert_eq!(mem.text("/p/trust.json").as_deref(), Some("{\"mods\":[]}"), "the Accept waits too");
}

/// An unsafe permission granted in the game (a switch on the mod's page, the prompt's yes) is kept in the trust file
/// only under the profile's edit lock, as the Accept's is: while another program holds it, the file is not written
/// (another program's change in between would be undone); once it is free, the grant is kept.
#[test]
fn an_unsafe_grant_in_the_game_waits_for_the_profiles_edit_lock() {
    let mem = Arc::new(MemDisk::new());
    let dir = "/p/mods/a/peek";
    mem.put(format!("{dir}/mod.toml"), script_mod("a/peek", "\"memory.read\""));
    mem.put(format!("{dir}/main.js"), "");
    mem.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/peek\",\"on\":true}]}");
    let main = MainThread::for_tests();
    for held in [true, false] {
        mem.put("/p/trust.json", "{\"mods\":[]}");
        let locks = Arc::new(Locks::new(&mem, held));
        let mut cfg = config(&mem, &[]);
        cfg.disk = Arc::clone(&locks) as Arc<dyn Disk>;
        let (mut l, mut services) = started_on(&mem, cfg);
        let before = locks.taken.load(std::sync::atomic::Ordering::Relaxed);
        l.tab().edit(Edit::Permission { id: "a/peek".into(), name: "memory.read".into(), on: true });
        l.frame(&main, &mut services, &mut Scripts::default());
        if held {
            assert_eq!(mem.text("/p/trust.json").as_deref(), Some("{\"mods\":[]}"), "held: the file not written");
        } else {
            frames_until(&mut l, &main, &mut services, || {
                trust_entry(&mem, "a/peek", dir).1.as_deref() == Some("[\"memory.read\"]")
            });
            assert_eq!(trust_entry(&mem, "a/peek", dir).1.as_deref(), Some("[\"memory.read\"]"), "free: kept");
        }
        // (the change is made off the frame: its lock asked for at a later one)
        frames_until(&mut l, &main, &mut services, || locks.taken.load(std::sync::atomic::Ordering::Relaxed) > before);
        assert!(locks.taken.load(std::sync::atomic::Ordering::Relaxed) > before, "held {held}: the lock asked for");
    }
}

/// Frames until `done` says so, ten seconds at most: a change the loader keeps off the frame (the trust file's) lands
/// in the frames after the one that made it.
fn frames_until(l: &mut Loader, main: &MainThread, services: &mut Services, mut done: impl FnMut() -> bool) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !done() && std::time::Instant::now() < until {
        l.frame(main, services, &mut Scripts::default());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// An unsafe permission taken back in the game while another program holds the profile's edit lock is not lost (else
/// the mod has it again at the next start): the change waits, off the frame, and is made in the mod's entry of the file
/// as it is once the lock is free. One that cannot be saved while the lock stays held is said in the Mods tab.
#[test]
fn an_unsafe_revocation_waits_for_the_edit_lock_and_is_kept() {
    let mem = Arc::new(MemDisk::new());
    let dir = "/p/mods/a/peek";
    mem.put(format!("{dir}/mod.toml"), script_mod("a/peek", "\"memory.read\""));
    mem.put(format!("{dir}/main.js"), "");
    mem.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/peek\",\"on\":true}]}");
    let granted = format!(
        "{{\"mods\":[{{\"id\":\"a/peek\",\"from\":\"{}\",\"granted\":[\"memory.read\"]}}]}}",
        disk_from(&*mem, dir)
    );
    let has_it = |mem: &MemDisk| trust_entry(mem, "a/peek", dir).1.is_some_and(|g| g.contains("memory.read"));
    let main = MainThread::for_tests();
    for frees in [true, false] {
        mem.put("/p/trust.json", granted.clone());
        let locks = Arc::new(Locks::new(&mem, true));
        let mut cfg = config(&mem, &[]);
        cfg.disk = Arc::clone(&locks) as Arc<dyn Disk>;
        let (mut l, mut services) = started_on(&mem, cfg);
        assert!(has_it(&mem));
        l.tab().edit(Edit::Permission { id: "a/peek".into(), name: "memory.read".into(), on: false });
        l.frame(&main, &mut services, &mut Scripts::default());
        assert!(has_it(&mem), "held: not written yet");
        if frees {
            locks.held.store(false, std::sync::atomic::Ordering::Relaxed);
            frames_until(&mut l, &main, &mut services, || !has_it(&mem));
            assert!(!has_it(&mem), "taken back in the file once the lock is free: {:?}", mem.text("/p/trust.json"));
            assert!(!l.list_note().contains("trust.json"), "saved: nothing said");
        } else {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !l.list_note().contains("trust.json") && std::time::Instant::now() < until {
                l.frame(&main, &mut services, &mut Scripts::default());
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(l.list_note().contains("trust.json"), "not saved: said in the Mods tab ({})", l.list_note());
            assert!(has_it(&mem), "the file as it was");
        }
    }
}

/// A change of a mod's unsafe grants is made in its entry as the file holds it when written, not as it was when asked:
/// a grant another change made since (the Accept's `exefs`) stays, and only what the change took back goes.
#[test]
fn a_queued_change_of_grants_keeps_what_another_change_added_since() {
    let from = "content:sha256:1";
    let text =
        format!("{{\"mods\":[{{\"id\":\"a/peek\",\"from\":\"{from}\",\"granted\":[\"exefs\",\"memory.read\"]}}]}}");
    let job = |before: &str, value: &str| super::TrustJob {
        path: PathBuf::from("/p/trust.json"),
        id: "a/peek".into(),
        from: from.into(),
        key: "granted".into(),
        value: value.into(),
        before: before.into(),
        file_from: None,
        confined: false,
        seq: 0,
        follow_up: false,
    };
    // (memory.read taken back while the Accept added exefs)
    assert_eq!(super::granted_now(Some(text.as_bytes()), &job("[\"memory.read\"]", "[]")), "[\"exefs\"]");
    // (hooks.unsafe granted: the rest kept, it after them)
    assert_eq!(
        super::granted_now(Some(text.as_bytes()), &job("[\"memory.read\"]", "[\"memory.read\",\"hooks.unsafe\"]")),
        "[\"exefs\",\"memory.read\",\"hooks.unsafe\"]"
    );
    // (no entry yet: the change alone)
    assert_eq!(super::granted_now(None, &job("[]", "[\"memory.read\"]")), "[\"memory.read\"]");
}

/// The Mods tab says a mod's change of its unsafe grants was not saved until a later change of that mod is: another
/// mod's change saved since does not hide it, and the failed value is not taken as asked (the next change of it is
/// made, compared with the file).
#[test]
fn a_failed_change_of_grants_is_said_until_that_mod_is_saved() {
    let mem = Arc::new(MemDisk::new());
    let mut entries = Vec::new();
    for id in ["a/peek", "b/peek"] {
        let dir = format!("/p/mods/{id}");
        mem.put(format!("{dir}/mod.toml"), script_mod(id, "\"memory.read\""));
        mem.put(format!("{dir}/main.js"), "");
        entries
            .push(format!("{{\"id\":\"{id}\",\"from\":\"{}\",\"granted\":[\"memory.read\"]}}", disk_from(&*mem, &dir)));
    }
    mem.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/peek\",\"on\":true},{\"id\":\"b/peek\",\"on\":true}]}");
    mem.put("/p/trust.json", format!("{{\"mods\":[{}]}}", entries.join(",")));
    let has = |id: &str| trust_entry(&mem, id, &format!("/p/mods/{id}")).1.is_some_and(|g| g.contains("memory.read"));
    let main = MainThread::for_tests();
    let locks = Arc::new(Locks::new(&mem, true));
    let mut cfg = config(&mem, &[]);
    cfg.disk = Arc::clone(&locks) as Arc<dyn Disk>;
    let (mut l, mut services) = started_on(&mem, cfg);
    let permission = |id: &str, on| Edit::Permission { id: id.into(), name: "memory.read".into(), on };
    let said = |l: &Loader| l.list_note().contains("trust.json");
    // (a/peek's revocation fails while the lock stays held)
    l.tab().edit(permission("a/peek", false));
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !said(&l) && std::time::Instant::now() < until {
        l.frame(&main, &mut services, &mut Scripts::default());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(said(&l) && has("a/peek"), "not saved, and said");
    // (b/peek's saved once the lock is free: a/peek's failure still said)
    locks.held.store(false, std::sync::atomic::Ordering::Relaxed);
    l.tab().edit(permission("b/peek", false));
    frames_until(&mut l, &main, &mut services, || !has("b/peek"));
    for _ in 0..5 {
        l.frame(&main, &mut services, &mut Scripts::default());
    }
    assert!(!has("b/peek") && said(&l), "another mod's save does not hide a/peek's failure");
    // (a/peek taken back again: made, not skipped as asked already, and the note goes)
    l.tab().edit(permission("a/peek", true));
    l.frame(&main, &mut services, &mut Scripts::default());
    l.tab().edit(permission("a/peek", false));
    frames_until(&mut l, &main, &mut services, || !has("a/peek"));
    for _ in 0..5 {
        l.frame(&main, &mut services, &mut Scripts::default());
    }
    assert!(!has("a/peek"), "a/peek's revocation made: {:?}", mem.text("/p/trust.json"));
    assert!(!said(&l), "saved: nothing said");
}

/// A trust file the writer cannot read (one too large for its readers) is left as it is by a change of a mod's grants:
/// never taken as no file and written over with that one entry. The change is said not saved.
#[test]
fn a_trust_file_too_large_to_read_is_left_as_it_is() {
    let mem = Arc::new(MemDisk::new());
    let dir = "/p/mods/a/peek";
    mem.put(format!("{dir}/mod.toml"), script_mod("a/peek", "\"memory.read\""));
    mem.put(format!("{dir}/main.js"), "");
    mem.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/peek\",\"on\":true}]}");
    let big = format!("{{\"mods\":[],\"pad\":\"{}\"}}", "x".repeat(list::LIST_MAX));
    mem.put("/p/trust.json", big.clone());
    let main = MainThread::for_tests();
    let (mut l, mut services) = started_on(&mem, config(&mem, &[]));
    l.tab().edit(Edit::Permission { id: "a/peek".into(), name: "memory.read".into(), on: true });
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !l.list_note().contains("trust.json") && std::time::Instant::now() < until {
        l.frame(&main, &mut services, &mut Scripts::default());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(mem.text("/p/trust.json").as_deref() == Some(big.as_str()), "left as it is");
    assert!(l.list_note().contains("trust.json"), "said not saved: {}", l.list_note());
}

/// A change asked for a mod's copy whose entry in the trust file is another copy's by the time it is written (the mod
/// was replaced and the new copy accepted meanwhile) leaves that entry as it is: the replacement's acceptance and
/// grants are not taken.
#[test]
fn a_queued_change_for_a_replaced_copy_leaves_the_new_copys_entry() {
    let mem = Arc::new(MemDisk::new());
    let dir = "/p/mods/a/peek";
    mem.put(format!("{dir}/mod.toml"), script_mod("a/peek", "\"memory.read\""));
    mem.put(format!("{dir}/main.js"), "");
    mem.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/peek\",\"on\":true}]}");
    mem.put(
        "/p/trust.json",
        format!(
            "{{\"mods\":[{{\"id\":\"a/peek\",\"from\":\"{}\",\"granted\":[\"memory.read\"]}}]}}",
            disk_from(&*mem, dir)
        ),
    );
    let main = MainThread::for_tests();
    let locks = Arc::new(Locks::new(&mem, true));
    let mut cfg = config(&mem, &[]);
    cfg.disk = Arc::clone(&locks) as Arc<dyn Disk>;
    let (mut l, mut services) = started_on(&mem, cfg);
    // (the revocation waits for the lock; meanwhile the mod is replaced and its new copy accepted and granted)
    l.tab().edit(Edit::Permission { id: "a/peek".into(), name: "memory.read".into(), on: false });
    l.frame(&main, &mut services, &mut Scripts::default());
    let replaced = format!(
        "{{\"mods\":[{{\"id\":\"a/peek\",\"from\":\"content:sha256:{}\",\"accepted\":\"sha256:{}\",\"granted\":[\"memory.read\"]}}]}}",
        "2".repeat(64),
        "b".repeat(64)
    );
    mem.put("/p/trust.json", replaced.clone());
    locks.held.store(false, std::sync::atomic::Ordering::Relaxed);
    // (the writer finished: the change made, or left)
    assert_eq!(l.trust_close(std::time::Duration::from_secs(5)), 0);
    assert_eq!(mem.text("/p/trust.json").as_deref(), Some(replaced.as_str()), "the new copy's entry as it was");
}

/// The first unsafe grant made in the game after a mod was updated is kept: the file's entry still names the old copy,
/// and is the new copy's to take over (never taken as a replacement's left as it is).
#[test]
fn a_grant_after_an_update_takes_over_the_old_copys_entry() {
    let mem = Arc::new(MemDisk::new());
    let dir = "/p/mods/a/peek";
    mem.put(format!("{dir}/mod.toml"), script_mod("a/peek", "\"memory.read\""));
    mem.put(format!("{dir}/main.js"), "");
    mem.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/peek\",\"on\":true}]}");
    let old = format!("content:sha256:{}", "3".repeat(64));
    mem.put("/p/trust.json", format!("{{\"mods\":[{{\"id\":\"a/peek\",\"from\":\"{old}\",\"granted\":[]}}]}}"));
    let main = MainThread::for_tests();
    let (mut l, mut services) = started_on(&mem, config(&mem, &[]));
    l.tab().edit(Edit::Permission { id: "a/peek".into(), name: "memory.read".into(), on: true });
    l.frame(&main, &mut services, &mut Scripts::default());
    assert_eq!(l.trust_close(std::time::Duration::from_secs(5)), 0);
    assert_eq!(trust_entry(&mem, "a/peek", dir).1.as_deref(), Some("[\"memory.read\"]"), "the new copy's, granted");
}

/// A replacement's entry the loader has read already (the mod replaced and its new copy accepted while the old copy
/// stays loaded until a restart) is not the old copy's to take over: a grant made for the old copy then leaves it.
#[test]
fn a_grant_for_a_loaded_old_copy_leaves_the_replacements_entry_seen_since() {
    let mem = Arc::new(MemDisk::new());
    let dir = "/p/mods/a/peek";
    mem.put(format!("{dir}/mod.toml"), script_mod("a/peek", "\"memory.read\""));
    mem.put(format!("{dir}/main.js"), "");
    mem.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/peek\",\"on\":true}]}");
    let old = disk_from(&*mem, dir);
    mem.put("/p/trust.json", format!("{{\"mods\":[{{\"id\":\"a/peek\",\"from\":\"{old}\",\"granted\":[]}}]}}"));
    let main = MainThread::for_tests();
    let (mut l, mut services) = started_on(&mem, config(&mem, &[]));
    let replaced = format!(
        "{{\"mods\":[{{\"id\":\"a/peek\",\"from\":\"content:sha256:{}\",\"accepted\":\"sha256:{}\",\"granted\":[\"memory.read\"]}}]}}",
        "4".repeat(64),
        "c".repeat(64)
    );
    mem.put("/p/trust.json", replaced.clone());
    // (the loader reads the file again, as a rescan or another kept change has it: the replacement's entry seen)
    l.read_trust();
    l.tab().edit(Edit::Permission { id: "a/peek".into(), name: "memory.read".into(), on: true });
    l.frame(&main, &mut services, &mut Scripts::default());
    assert_eq!(l.trust_close(std::time::Duration::from_secs(5)), 0);
    assert_eq!(mem.text("/p/trust.json").as_deref(), Some(replaced.as_str()), "the replacement's entry as it was");
}

/// A write under way when the game's close stops waiting is finished before the close returns, however long it takes:
/// the file is never left part written at exit. Only changes not started by then are given up.
#[test]
fn the_close_waits_for_a_write_under_way_past_its_deadline() {
    let mem = Arc::new(MemDisk::new());
    let dir = "/p/mods/a/peek";
    mem.put(format!("{dir}/mod.toml"), script_mod("a/peek", "\"memory.read\""));
    mem.put(format!("{dir}/main.js"), "");
    mem.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/peek\",\"on\":true}]}");
    mem.put("/p/trust.json", "{\"mods\":[]}");
    let main = MainThread::for_tests();
    let locks = Arc::new(Locks::new(&mem, false));
    locks.stall_ms.store(1500, std::sync::atomic::Ordering::Relaxed);
    let mut cfg = config(&mem, &[]);
    cfg.disk = Arc::clone(&locks) as Arc<dyn Disk>;
    let (mut l, mut services) = started_on(&mem, cfg);
    l.tab().edit(Edit::Permission { id: "a/peek".into(), name: "memory.read".into(), on: true });
    l.frame(&main, &mut services, &mut Scripts::default());
    frames_until(&mut l, &main, &mut services, || locks.writes.load(std::sync::atomic::Ordering::Relaxed) > 0);
    // (the write under way: a deadline far shorter than it)
    let t = std::time::Instant::now();
    assert_eq!(l.trust_close(std::time::Duration::from_millis(100)), 0, "the write under way finished");
    assert!(t.elapsed() >= std::time::Duration::from_millis(1000), "waited past the deadline: {:?}", t.elapsed());
    assert_eq!(trust_entry(&mem, "a/peek", dir).1.as_deref(), Some("[\"memory.read\"]"), "the file whole, written");
}

/// A write under way when the game's close stops waiting is waited for until it returns, however long: past the grace
/// too (only said in the log), never left part written at exit.
#[test]
fn the_close_waits_for_a_write_under_way_past_its_grace() {
    let mem = Arc::new(MemDisk::new());
    let dir = "/p/mods/a/peek";
    mem.put(format!("{dir}/mod.toml"), script_mod("a/peek", "\"memory.read\""));
    mem.put(format!("{dir}/main.js"), "");
    mem.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/peek\",\"on\":true}]}");
    mem.put("/p/trust.json", "{\"mods\":[]}");
    let main = MainThread::for_tests();
    let locks = Arc::new(Locks::new(&mem, false));
    locks.stall_ms.store(1500, std::sync::atomic::Ordering::Relaxed);
    let mut cfg = config(&mem, &[]);
    cfg.disk = Arc::clone(&locks) as Arc<dyn Disk>;
    let (mut l, mut services) = started_on(&mem, cfg);
    l.tab().edit(Edit::Permission { id: "a/peek".into(), name: "memory.read".into(), on: true });
    l.frame(&main, &mut services, &mut Scripts::default());
    frames_until(&mut l, &main, &mut services, || locks.writes.load(std::sync::atomic::Ordering::Relaxed) > 0);
    // (a deadline and a grace both far shorter than the write)
    l.trust_grace(std::time::Duration::from_millis(100));
    let t = std::time::Instant::now();
    assert_eq!(l.trust_close(std::time::Duration::from_millis(100)), 0, "the write under way finished");
    assert!(t.elapsed() >= std::time::Duration::from_millis(1000), "waited past the grace: {:?}", t.elapsed());
    assert_eq!(trust_entry(&mem, "a/peek", dir).1.as_deref(), Some("[\"memory.read\"]"), "the file whole, written");
}

/// The close's deadline admits no write from it on, even before the close has woken to stop them: the rule a write's
/// admission checks under the writer's lock.
#[test]
fn no_trust_write_is_admitted_past_the_closes_deadline() {
    let now = std::time::Instant::now();
    let mut st = super::TrustState::default();
    assert!(st.admits(now), "no close: admitted");
    st.deadline = Some(now + std::time::Duration::from_millis(10));
    assert!(st.admits(now), "before the deadline");
    assert!(!st.admits(now + std::time::Duration::from_millis(20)), "past it, the close not woken yet: refused");
    st.deadline = None;
    st.stopped = true;
    assert!(!st.admits(now), "stopped");
}

/// A change that reaches its write only after the close's deadline (its read of the file slow) starts none: the file is
/// as it was, and no write is begun after the close returned.
#[test]
fn a_change_reaching_its_write_past_the_closes_deadline_writes_nothing() {
    let mem = Arc::new(MemDisk::new());
    let dir = "/p/mods/a/peek";
    mem.put(format!("{dir}/mod.toml"), script_mod("a/peek", "\"memory.read\""));
    mem.put(format!("{dir}/main.js"), "");
    mem.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/peek\",\"on\":true}]}");
    mem.put("/p/trust.json", "{\"mods\":[]}");
    let main = MainThread::for_tests();
    let locks = Arc::new(Locks::new(&mem, false));
    let mut cfg = config(&mem, &[]);
    cfg.disk = Arc::clone(&locks) as Arc<dyn Disk>;
    let (mut l, mut services) = started_on(&mem, cfg);
    // (the writer's read of the file held until the close's deadline has passed)
    locks.read_hold.store(true, std::sync::atomic::Ordering::Relaxed);
    l.tab().edit(Edit::Permission { id: "a/peek".into(), name: "memory.read".into(), on: true });
    l.frame(&main, &mut services, &mut Scripts::default());
    wait_until(|| locks.reads_held.load(std::sync::atomic::Ordering::Relaxed) > 0);
    assert_eq!(l.trust_close(std::time::Duration::from_millis(1)), 1, "given up at the deadline");
    locks.read_hold.store(false, std::sync::atomic::Ordering::Relaxed);
    // (the change answered once its read returns: closed already, it waits no more)
    assert_eq!(l.trust_close(std::time::Duration::from_secs(5)), 0);
    assert_eq!(locks.writes.load(std::sync::atomic::Ordering::Relaxed), 0, "no write begun after the deadline");
    assert_eq!(mem.text("/p/trust.json").as_deref(), Some("{\"mods\":[]}"), "the file as it was");
}

/// A revocation made while another mod's change is part way through its write is kept: the loader takes its view of
/// the file from what the writer wrote under the lock, never from a reading without it, which could find the file part
/// written, take the saved grant as none, and skip the revocation.
#[test]
fn a_revocation_made_while_another_write_is_part_way_is_kept() {
    let mem = Arc::new(MemDisk::new());
    for id in ["a/one", "b/two"] {
        mem.put(format!("/p/mods/{id}/mod.toml"), script_mod(id, "\"memory.read\""));
        mem.put(format!("/p/mods/{id}/main.js"), "");
    }
    mem.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/one\",\"on\":true},{\"id\":\"b/two\",\"on\":true}]}");
    mem.put(
        "/p/trust.json",
        format!(
            "{{\"mods\":[{{\"id\":\"b/two\",\"from\":\"{}\",\"granted\":[\"memory.read\"]}}]}}",
            disk_from(&*mem, "/p/mods/b/two")
        ),
    );
    let has = |id: &str| trust_entry(&mem, id, &format!("/p/mods/{id}")).1.is_some_and(|g| g.contains("memory.read"));
    let main = MainThread::for_tests();
    let locks = Arc::new(Locks::new(&mem, false));
    let mut cfg = config(&mem, &[]);
    cfg.disk = Arc::clone(&locks) as Arc<dyn Disk>;
    let (mut l, mut services) = started_on(&mem, cfg);
    // (a/one granted, then b/two's grant taken back: b/two's write, the second, held part way)
    locks.tear_at.store(2, std::sync::atomic::Ordering::Relaxed);
    locks.tear_hold.store(true, std::sync::atomic::Ordering::Relaxed);
    l.tab().edit(Edit::Permission { id: "a/one".into(), name: "memory.read".into(), on: true });
    l.tab().edit(Edit::Permission { id: "b/two".into(), name: "memory.read".into(), on: false });
    l.frame(&main, &mut services, &mut Scripts::default());
    wait_until(|| locks.torn.load(std::sync::atomic::Ordering::Relaxed));
    // (a/one's answer taken while the file is part written, and its grant taken back)
    l.frame(&main, &mut services, &mut Scripts::default());
    l.tab().edit(Edit::Permission { id: "a/one".into(), name: "memory.read".into(), on: false });
    l.frame(&main, &mut services, &mut Scripts::default());
    locks.tear_hold.store(false, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(l.trust_close(std::time::Duration::from_secs(5)), 0);
    assert!(!has("b/two"), "b/two's revocation kept: {:?}", mem.text("/p/trust.json"));
    assert!(!has("a/one"), "a/one's revocation kept: {:?}", mem.text("/p/trust.json"));
}

/// The loader's view of the trust file is not lost to a reading without the lock that finds another program's write
/// part way (a change that never got the lock is read again after it): a file that is not a list then leaves the view
/// as it was, and a revocation made after it is kept.
#[test]
fn a_reading_part_way_through_another_programs_write_keeps_the_view() {
    let mem = Arc::new(MemDisk::new());
    for id in ["a/one", "b/two"] {
        mem.put(format!("/p/mods/{id}/mod.toml"), script_mod(id, "\"memory.read\""));
        mem.put(format!("/p/mods/{id}/main.js"), "");
    }
    mem.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/one\",\"on\":true},{\"id\":\"b/two\",\"on\":true}]}");
    let whole = format!(
        "{{\"mods\":[{{\"id\":\"b/two\",\"from\":\"{}\",\"granted\":[\"memory.read\"]}}]}}",
        disk_from(&*mem, "/p/mods/b/two")
    );
    mem.put("/p/trust.json", whole.clone());
    let has = |id: &str| trust_entry(&mem, id, &format!("/p/mods/{id}")).1.is_some_and(|g| g.contains("memory.read"));
    let main = MainThread::for_tests();
    let locks = Arc::new(Locks::new(&mem, false));
    let mut cfg = config(&mem, &[]);
    cfg.disk = Arc::clone(&locks) as Arc<dyn Disk>;
    let (mut l, mut services) = started_on(&mem, cfg);
    // (another program holds the lock and is part way through its write: a/one's grant never gets the lock)
    locks.held.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut torn = whole.clone().into_bytes();
    torn.truncate(whole.len() / 2);
    mem.put("/p/trust.json", torn);
    l.tab().edit(Edit::Permission { id: "a/one".into(), name: "memory.read".into(), on: true });
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    l.frame(&main, &mut services, &mut Scripts::default());
    while !l.trust_queued.is_empty() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(10));
        l.frame(&main, &mut services, &mut Scripts::default());
    }
    assert!(l.trust_queued.is_empty(), "a/one's change answered");
    // (the other program's write done, the lock let go: b/two's grant taken back)
    mem.put("/p/trust.json", whole);
    locks.held.store(false, std::sync::atomic::Ordering::Relaxed);
    l.tab().edit(Edit::Permission { id: "b/two".into(), name: "memory.read".into(), on: false });
    l.frame(&main, &mut services, &mut Scripts::default());
    assert_eq!(l.trust_close(std::time::Duration::from_secs(5)), 0);
    assert!(!has("b/two"), "b/two's revocation kept: {:?}", mem.text("/p/trust.json"));
}

/// The game's close finishes the trust writer: a change waiting for the profile's edit lock waits no more (said not
/// kept, the file as it was), and one that can be written is written before the close returns, never cut short.
#[test]
fn closing_the_game_finishes_the_trust_writer() {
    let mem = Arc::new(MemDisk::new());
    let dir = "/p/mods/a/peek";
    mem.put(format!("{dir}/mod.toml"), script_mod("a/peek", "\"memory.read\""));
    mem.put(format!("{dir}/main.js"), "");
    mem.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/peek\",\"on\":true}]}");
    let has = |mem: &MemDisk| trust_entry(mem, "a/peek", dir).1.is_some_and(|g| g.contains("memory.read"));
    let main = MainThread::for_tests();
    for held in [true, false] {
        mem.put("/p/trust.json", "{\"mods\":[]}");
        let locks = Arc::new(Locks::new(&mem, held));
        let mut cfg = config(&mem, &[]);
        cfg.disk = Arc::clone(&locks) as Arc<dyn Disk>;
        let (mut l, mut services) = started_on(&mem, cfg);
        l.tab().edit(Edit::Permission { id: "a/peek".into(), name: "memory.read".into(), on: true });
        l.frame(&main, &mut services, &mut Scripts::default());
        let t = std::time::Instant::now();
        let left = l.trust_close(std::time::Duration::from_secs(5));
        assert_eq!(left, 0, "held {held}: every change finished or given up");
        if held {
            assert!(t.elapsed() < std::time::Duration::from_secs(2), "no more waits for the lock: {:?}", t.elapsed());
            assert!(!has(&mem), "held: the file as it was");
        } else {
            assert!(has(&mem), "free: written before the close returned");
        }
    }
}

/// A confined game cannot write the trust file: its in-game grant is the builder's to keep, asked at once, with no wait
/// for the profile's edit lock on the frame thread first (another program holding it would hold the frame too).
#[test]
fn a_confined_games_unsafe_grant_takes_no_edit_lock() {
    let mem = Arc::new(MemDisk::new());
    let dir = "/p/mods/a/peek";
    mem.put(format!("{dir}/mod.toml"), script_mod("a/peek", "\"memory.read\""));
    mem.put(format!("{dir}/main.js"), "");
    mem.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/peek\",\"on\":true}]}");
    mem.put("/p/trust.json", "{\"mods\":[]}");
    let main = MainThread::for_tests();
    let locks = Arc::new(Locks::new(&mem, false));
    let mut cfg = config(&mem, &[]);
    cfg.disk = Arc::clone(&locks) as Arc<dyn Disk>;
    cfg.sandboxed = confined;
    let (mut l, mut services) = started_on(&mem, cfg);
    let before = locks.taken.load(std::sync::atomic::Ordering::Relaxed);
    l.tab().edit(Edit::Permission { id: "a/peek".into(), name: "memory.read".into(), on: true });
    l.frame(&main, &mut services, &mut Scripts::default());
    // (the change made off the frame: finished before the lock is counted)
    assert_eq!(l.trust_close(std::time::Duration::from_secs(5)), 0);
    assert_eq!(locks.taken.load(std::sync::atomic::Ordering::Relaxed), before, "no edit lock waited for");
    assert_eq!(mem.text("/p/trust.json").as_deref(), Some("{\"mods\":[]}"), "not the game's to write");
}

/// A yes to a mod's code grants `exefs`, and nothing more: not `hooks.unsafe` for its `sites.toml` (a table may name
/// only the game's own sites), nor `memory.write`, which the code warning does not name. Those stay the permission
/// prompt's, after the Accept and at a start from the hash alone.
#[test]
fn a_yes_to_a_mods_code_grants_exefs_alone() {
    let disk = Arc::new(MemDisk::new());
    let dir = "/p/mods/a/hook";
    disk.put(
        format!("{dir}/mod.toml"),
        script_mod("a/hook", "\"hooks.change\", \"hooks.unsafe\", \"memory.write\", \"exefs\""),
    );
    disk.put(format!("{dir}/sites.toml"), "[sites.pouch]\nsite = \"items.pouchAdd\"\n");
    disk.put(format!("{dir}/exefs/0123456789abcdef.ips"), "PATCHEOF");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/hook\",\"on\":true}]}");
    let main = MainThread::for_tests();
    let (mut l, mut services) = started_on(&disk, config(&disk, &[]));
    assert!(granted_row(&l, "a/hook").0, "its code waits for the player's yes");
    l.tab().edit(Edit::Accept { id: "a/hook".into() });
    l.frame(&main, &mut services, &mut Scripts::default());
    assert_eq!(granted_row(&l, "a/hook"), (false, vec!["exefs".to_owned()]), "exefs, not hooks.unsafe or memory.write");
    let (accepted, granted) = trust_entry(&disk, "a/hook", dir);
    assert_eq!(granted.as_deref(), Some("[\"exefs\"]"));
    // (its entry the hash alone, as before the Accept granted anything: the start grants exefs, and nothing else)
    let hash = accepted.expect("the yes is kept");
    disk.put(
        "/p/trust.json",
        format!("{{\"mods\":[{{\"id\":\"a/hook\",\"from\":\"{}\",\"accepted\":\"{hash}\"}}]}}", disk_from(&*disk, dir)),
    );
    let (l, _) = started_on(&disk, config(&disk, &[]));
    assert_eq!(granted_row(&l, "a/hook"), (false, vec!["exefs".to_owned()]));
    assert_eq!(trust_entry(&disk, "a/hook", dir).1.as_deref(), Some("[\"exefs\"]"));
}

#[test]
fn an_observe_only_mods_sites_ask_for_no_acceptance_and_show_no_warning() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/watch/mod.toml", script_mod("a/watch", "\"hooks.observe\""));
    disk.put("/p/mods/a/watch/sites.toml", "format = 1\n[[site]]\nsite = \"player.lifeHit\"\n");
    disk.put("/p/mods/a/change/mod.toml", script_mod("a/change", "\"hooks.change\""));
    disk.put("/p/mods/a/change/sites.toml", "format = 1\n[[site]]\nsite = \"player.lifeHit\"\n");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/watch\",\"on\":true},{\"id\":\"a/change\",\"on\":true}]}");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let rows = l.tab().snapshot(false).rows.clone();
    let row = |id: &str| rows.iter().find(|r| r.id == id).unwrap().clone();
    let (watch, change) = (row("a/watch"), row("a/change"));
    assert!(!watch.asks && watch.warning.is_empty(), "observe-only: no acceptance, no warning");
    assert!(watch.build, "its sites still wait for a build that has them");
    assert!(l.rows()[l.row("a/watch").unwrap()].observe_only);
    assert!(change.asks && change.warning.contains("changes the game's code"), "hooks.change: the warning first");
    assert!(!l.rows()[l.row("a/change").unwrap()].observe_only);
    // (the stamp takes its sites with no acceptance, and the trust file is never written for it)
    let stamp = l.mods_stamp();
    assert_eq!(stamp.mods.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["a/watch"]);
    assert!(disk.text("/p/trust.json").is_none());
    // (its sites changed: nothing is asked again; only a build that has them as they are now lets it start)
    disk.put("/p/mods/a/watch/sites.toml", "format = 1\n[[site]]\nsite = \"player.lifeWrite\"\n");
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let watch = l.tab().snapshot(false).rows.iter().find(|r| r.id == "a/watch").unwrap().clone();
    assert!(!watch.asks && watch.warning.is_empty() && watch.build);
}

#[test]
fn the_prompts_answer_is_an_edit_made_at_the_next_frame() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/hud/mod.toml", script_mod("a/hud", "\"input.write\""));
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/hud\",\"on\":true}]}");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    prompting(&services);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let serial = l.tab().snapshot(false).prompt.clone().expect("the game asks").serial;
    l.tab().edit(Edit::Answer { serial: serial + 1, allow: true }); // (not the one waiting: ignored)
    l.tab().edit(Edit::Answer { serial, allow: true });
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    assert_eq!(s.started, ["a/hud"]);
}

#[test]
fn the_starts_layers_follow_the_list_and_leave_out_links() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/romfs/UI/x.bin", "a's");
    disk.put("/p/mods/a/romfs/UI/only_a.bin", "a");
    disk.put("/p/mods/b/romfs/UI/x.bin", "b's");
    disk.put_link("/p/mods/b/romfs/up");
    disk.put("/p/mods/off/romfs/UI/x.bin", "off");
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"local/b\"},{\"id\":\"local/a\"},{\"id\":\"local/off\",\"on\":false}]}",
    );
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let layers = content::layers::Layers::new();
    assert_eq!(l.publish_layers(&layers, None, None), 3, "a's two and b's one; not the link, not the mod that is off");
    let table = layers.live();
    let x = table.find(&content::layers::key("UI/x.bin")).unwrap();
    assert_eq!(x.served(), Some(Path::new("/p/mods/a/romfs/UI/x.bin")), "the mod lower in the list wins");
    assert_eq!(x.copies().len(), 2);
    assert_eq!(x.top().unwrap().size, 3);
    assert!(table.find("up").is_none());
    assert!(table.find("ui").unwrap().is_dir());
}

#[test]
fn the_mods_tab_says_an_archive_is_served_as_one() {
    let disk = Arc::new(MemDisk::new());
    let pack = "Pack/Actor/A.pack.zs";
    // (a is only the higher mod's change, so an archive is made; c is the file the lower mod takes)
    disk.put(format!("/p/mods/a/romfs/{pack}"), content::sarc::build(&[("a", b"A1"), ("c", b"C1")]).unwrap());
    disk.put(format!("/p/mods/b/romfs/{pack}"), content::sarc::build(&[("a", b"A"), ("c", b"C2")]).unwrap());
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"local/a\"},{\"id\":\"local/b\"}]}");
    let mut game = std::collections::BTreeMap::new();
    game.insert(pack.to_owned(), content::sarc::build(&[("a", b"A"), ("c", b"C")]).unwrap());
    let rom = DiskRom { disk: Arc::clone(&disk), game, ..Default::default() };
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let layers = content::layers::Layers::new();
    l.publish_layers(&layers, Some(&rom), None);
    let note = |id: &str| {
        let i = l.rows().iter().position(|r| r.id == id).expect(id);
        l.texts(i, None).1
    };
    let a = note("local/a");
    let b = note("local/b");
    assert!(a.contains("1 of its archives is served as one with other mods' copies."), "{a}");
    assert!(a.contains("1 file inside them is taken by a mod lower in the list."), "{a}");
    assert!(b.contains("1 of its archives is served as one with other mods' copies."), "{b}");
    assert!(!b.contains("taken by a mod lower"), "{b}");
}

/// Two mods that set one key of a file: both have the conflict on their line of the Mods tab, in the log's words. A
/// change while the game runs that ends it takes it off, and one that makes more says how many.
#[test]
fn the_mods_tab_says_a_conflict_of_two_mods() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    let pack = "Pack/Actor/A.pack.zs";
    // (d is a's change alone, so that an archive is made of both copies)
    let copy = |a: &str, b: &str, c: &str, d: &str| {
        content::sarc::build(&[("a", a), ("b", b), ("c", c), ("d", d)].map(|(n, t)| (n, t.as_bytes()))).unwrap()
    };
    disk.put(format!("/p/mods/a/romfs/{pack}"), copy("A1", "B1", "C1", "D1"));
    disk.put(format!("/p/mods/b/romfs/{pack}"), copy("A2", "B", "C", "D"));
    disk.put("/p/mods/c/romfs/UI/c.bin", "c");
    profile(&disk, &[("local/a", true), ("local/b", true), ("local/c", true)]);
    let game = std::collections::BTreeMap::from([(pack.to_owned(), copy("A", "B", "C", "D"))]);
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let rom = DiskRom { disk: Arc::clone(&disk), game, ..Default::default() };
    l.publish_layers(&LAYERS, Some(&rom), None);
    l.set_layers_host(Box::new(TestLayers { layers: &LAYERS, rom }));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.start(&main, &mut services);
    let words = format!("{pack}: a is changed by both local/a and local/b: local/b's is used (lower in the list).");
    for id in ["local/a", "local/b"] {
        let said = note(&l, id);
        assert!(said.contains(&words) && !said.contains("It is in"), "{id}: {said}");
    }
    assert!(!note(&l, "local/c").contains("changed by both"));
    for (copy, more) in [
        (copy("A2", "B2", "C", "D"), " It is in 1 more conflict."),
        (copy("A2", "B2", "C2", "D"), " It is in 2 more conflicts."),
    ] {
        disk.put(format!("/p/mods/b/romfs/{pack}"), copy);
        l.hot_layers(&mut services, &[PathBuf::from("/p/mods/b")]);
        let said = note(&l, "local/a");
        assert!(said.contains(&format!("{words}{more}")), "{said}");
    }
    disk.put(format!("/p/mods/b/romfs/{pack}"), copy("A", "B", "C", "D"));
    l.hot_layers(&mut services, &[PathBuf::from("/p/mods/b")]);
    for id in ["local/a", "local/b"] {
        assert!(!note(&l, id).contains("changed by both"), "{id}");
    }
}

#[test]
fn no_romfs_publishes_nothing() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/fps/exefs/a.ips", "AAAA");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let layers = content::layers::Layers::new();
    assert_eq!(l.publish_layers(&layers, None, None), 0);
    assert!(layers.live().is_empty());
}

#[test]
fn safe_start_finds_no_players_mod_and_writes_nothing() {
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "grass");
    disk.make_dirs(Path::new("/u"));
    let mut cfg = config(&disk, &CLOCK);
    cfg.safe_start = true;
    let mut l = Loader::new(cfg);
    l.scan();
    let ids: Vec<&str> = l.rows().iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["system/clock"], "an always system mod alone");
    assert!(disk.get("/p/profile.json").is_none(), "read again at the next start, never written");
}

fn one_mod_tested(name: &str) -> Option<String> {
    (name == "HOS_MOD_TESTS").then(|| "/t/hud".into())
}

/// The test mode's mods are the development mods it was given (`LONGSHOT_DEV_MODS`): each on and granted, the
/// profile's own mods not looked at, its list neither read nor written.
#[test]
fn a_test_run_tests_its_development_mods_alone_on_and_granted() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/t/hud/mod.toml", script_mod("a/hud", "\"storage\""));
    disk.put("/p/mods/other/mod.toml", script_mod("b/other", ""));
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"b/other\",\"path\":\"mods/other\",\"on\":true}]}");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut cfg = config(&disk, &[]);
    cfg.switch = one_mod_tested;
    cfg.dev_mods = vec!["/t/hud".into()];
    let mut l = Loader::new(cfg);
    assert!(l.tests_on());
    assert_eq!(l.cfg.list_path(), None, "the profile's list is not the test run's");
    l.start(&main, &mut services);
    let ids: Vec<&str> = l.rows().iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["a/hud"], "only the folder tested is looked at");
    assert_eq!(l.test_row(0), TestRow::Starting, "on, though the list does not name it, and granted storage");
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    assert_eq!(l.test_row(0), TestRow::Started { id: "a/hud".into(), root: "/t/hud".into() });
    assert_eq!(l.test_row(1), TestRow::End);
}

// ---- the profile's mods

/// No profile (`LONGSHOT_PROFILE` unset): the system mods alone, nothing read or written.
#[test]
fn no_profile_has_no_players_mods() {
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "grass");
    let mut cfg = config(&disk, &CLOCK);
    cfg.profile = None;
    let mut l = Loader::new(cfg);
    l.scan();
    let ids: Vec<&str> = l.rows().iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["system/clock"]);
    assert_eq!((l.cfg.list_path(), l.cfg.trust_path(), l.cfg.mods_dir()), (None, None, None));
}

/// A development mod (`LONGSHOT_DEV_MODS`, `mod run`'s) loads beside the profile's mods, on, and a switch of it is
/// never written into the profile's list.
#[test]
fn a_development_mod_loads_and_is_never_the_profiles() {
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "grass");
    disk.put("/dev/hud/mod.toml", script_mod("a/hud", ""));
    disk.put(
        "/p/profile.json",
        "{\"v\": 1, \"mods\": [{\"id\": \"local/grass\", \"path\": \"mods/grass\", \"on\": true}]}",
    );
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut cfg = config(&disk, &[]);
    let joined = std::env::join_paths(["/dev/hud", ""]).unwrap();
    cfg.dev_mods = dev_mods(joined.to_str());
    assert_eq!(cfg.dev_mods, [PathBuf::from("/dev/hud")], "an empty part left out");
    let mut l = Loader::new(cfg);
    l.start(&main, &mut services);
    let hud = l.row("a/hud").expect("the development mod's row");
    assert!(l.rows()[hud].dev && l.rows()[hud].enabled);
    l.tab().edit(Edit::Switch { id: "local/grass".into(), on: false });
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    let text = disk.text("/p/profile.json").unwrap();
    assert!(text.contains("\"on\": false") && !text.contains("a/hud"), "{text}");
}

/// A start with the development mod in `dir` beside the profile's, its prompt drawn, its first frame done.
fn mod_run(disk: &Arc<MemDisk>, dir: &str) -> (Loader, Services, Scripts) {
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(disk) as Arc<dyn Disk>);
    prompting(&services);
    let mut l = Loader::new(LoaderConfig { dev_mods: vec![dir.into()], ..config(disk, &[]) });
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    (l, services, s)
}

/// #4482: `mod run <folder>` plays the folder, whatever the profile has of its id: a mod installed from a source, on or
/// off, pinned to another version, and still when the launcher switches, updates or removes that one meanwhile. The
/// profile's list stays as its writers left it.
#[test]
fn a_development_mod_stands_in_for_the_installed_mod_of_its_id() {
    let (store, v12, v13) = pin_store();
    for on in [true, false] {
        let list = |version: &str, hash: &str, on: bool| {
            pinned_profile(version, hash).replacen("\"on\": true", &format!("\"on\": {on}"), 1)
        };
        let mem = Arc::new(MemDisk::new());
        mem.put("/p/mods/a/dev/mod.toml", script_mod("a/dev", ""));
        mem.put("/p/mods/a/dev/main.js", "");
        mem.put("/dev/copy/mod.toml", script_mod("owner/pinned", "").replace("1.0.0", "1.4.0"));
        mem.put("/dev/copy/main.js", "");
        mem.put("/p/profile.json", list("1.2.0", v12, on));
        let disk: Arc<dyn Disk> = Arc::new(crate::store_disk::StoreDisk::new(Arc::clone(&mem) as Arc<dyn Disk>, store));
        let main = MainThread::for_tests();
        let mut services = Services::for_tests(Arc::clone(&disk));
        let mut l = Loader::new(LoaderConfig {
            disk,
            switch: pin_switch,
            dev_mods: vec!["/dev/copy".into()],
            ..config(&mem, &[])
        });
        l.start(&main, &mut services);
        let mut s = Scripts::default();
        l.frame(&main, &mut services, &mut s);
        l.frame(&main, &mut services, &mut s);
        let plays = |l: &Loader, when: &str| {
            let rows: Vec<&Row> = l.rows().iter().filter(|r| r.id == "owner/pinned").collect();
            assert_eq!(rows.len(), 1, "installed on: {on}, {when}: one row of the id");
            let r = rows[0];
            assert_eq!(r.path, Path::new("/dev/copy"), "installed on: {on}, {when}: the folder given");
            assert!(
                r.dev && r.enabled && r.state == State::Running,
                "installed on: {on}, {when}: {:?} {}",
                r.state,
                r.why
            );
            assert_eq!(l.manifest("owner/pinned").unwrap().version, Version::new(1, 4, 0));
        };
        plays(&l, "at the start");
        assert_eq!(mem.text("/p/profile.json").unwrap(), list("1.2.0", v12, on), "the list as it was");

        // (the launcher, while the game runs)
        let removed = "{\"v\": 1, \"mods\": [{\"id\": \"a/dev\", \"path\": \"mods/a/dev\", \"on\": true}]}";
        for (when, now) in [
            ("switched", list("1.2.0", v12, !on)),
            ("updated", list("1.3.0", v13, on)),
            ("removed", removed.to_owned()),
        ] {
            mem.put("/p/profile.json", now.as_str());
            l.tab().edit(Edit::ProfileChanged);
            l.frame(&main, &mut services, &mut s);
            l.frame(&main, &mut services, &mut s);
            plays(&l, when);
            assert!(l.profile_moved.is_empty(), "{when}: no restart offered for it: {:?}", l.profile_moved);
            assert_eq!(mem.text("/p/profile.json").unwrap(), now, "{when}: the list as the launcher left it");
        }
        assert!(s.stopped.is_empty(), "{:?}", s.stopped);
    }
}

/// #4482: the profile's entry of the mod a development mod stands in for keeps its place, switch and grants when the
/// player switches the development mod, moves another mod, or is given a grant for the run.
#[test]
fn a_development_mod_leaves_the_profiles_entry_of_its_id_alone() {
    let disk = Arc::new(MemDisk::new());
    for id in ["a/one", "a/hud", "a/two"] {
        disk.put(format!("/p/mods/{id}/mod.toml"), script_mod(id, ""));
        disk.put(format!("/p/mods/{id}/main.js"), "");
    }
    // (state.read, which the profile did not grant, is of the low risk: given with no prompt)
    disk.put("/dev/hud/mod.toml", script_mod("a/hud", "\"state.read\", \"storage\""));
    disk.put("/dev/hud/main.js", "");
    let hud = "{\"id\":\"a/hud\",\"path\":\"mods/a/hud\",\"on\":false,\"granted\":[\"storage\"],\"x\":1}";
    let text = format!("{{\"mods\":[{{\"id\":\"a/one\",\"on\":true}},{hud},{{\"id\":\"a/two\",\"on\":true}}]}}");
    disk.put("/p/profile.json", text.as_str());
    let (mut l, mut services, mut s) = mod_run(&disk, "/dev/hud");
    let i = l.row("a/hud").unwrap();
    assert!(l.rows()[i].dev && l.rows()[i].state != State::Waits, "{}", l.rows()[i].why);
    assert_eq!(disk.text("/p/profile.json").as_deref(), Some(text.as_str()), "a run alone writes nothing");
    let main = MainThread::for_tests();
    let entry = |l: &str| {
        let list = list::ModsList::parse(l.as_bytes()).unwrap();
        let ids: Vec<String> = list.mods.iter().map(|m| m.id.clone()).collect();
        let e = list.entry("a/hud").expect("the entry stays");
        let raw = |k: &str| e.raw(k).map(str::to_owned);
        (ids, e.enabled, raw("path"), raw("granted"), raw("unasked"), raw("x"))
    };
    let was = entry(&text);
    let mut edit = |l: &mut Loader, e: Edit| {
        l.tab().edit(e);
        l.frame(&main, &mut services, &mut s);
        entry(&disk.text("/p/profile.json").unwrap())
    };
    let switch = |on| Edit::Switch { id: "a/hud".into(), on };
    assert_eq!(edit(&mut l, switch(false)), was);
    assert_eq!(edit(&mut l, switch(true)), was);
    let take = Edit::Permission { id: "a/hud".into(), name: "storage".into(), on: false };
    assert_eq!(edit(&mut l, take), was, "a grant taken back lasts the run");
    let now = edit(&mut l, Edit::MoveTo { id: "a/two".into(), to: "a/one".into() });
    assert_eq!(now.0, ["a/two", "a/hud", "a/one"], "the player's move is kept, the entry in its place");
    assert_eq!((now.1, &now.2, &now.3, &now.4, &now.5), (was.1, &was.2, &was.3, &was.4, &was.5));
}

/// #4482: a development mod in place of the profile's has the grants the profile keeps by id, as an update has: what
/// more it requires is asked, and the unsafe tier, bound to a copy by the trust file, is asked for a changed one. The
/// yes lasts the run: neither file changes.
#[test]
fn a_development_mod_is_granted_as_an_update_and_its_yes_lasts_the_run() {
    let disk = Arc::new(MemDisk::new());
    let perms = "\"input.write\", \"memory.write\"";
    disk.put("/p/mods/a/hud/mod.toml", script_mod("a/hud", perms));
    disk.put("/p/mods/a/hud/main.js", "1");
    disk.put("/dev/hud/mod.toml", script_mod("a/hud", perms));
    disk.put("/dev/hud/main.js", "2");
    let list = "{\"mods\":[{\"id\":\"a/hud\",\"on\":true,\"granted\":[\"input.write\"]}]}";
    let from = disk_from(&*disk, "/p/mods/a/hud");
    let trust = format!("{{\"mods\":[{{\"id\":\"a/hud\",\"from\":\"{from}\",\"granted\":[\"memory.write\"]}}]}}");
    disk.put("/p/profile.json", list);
    disk.put("/p/trust.json", trust.as_str());
    let (mut l, mut services, mut s) = mod_run(&disk, "/dev/hud");
    assert!(l.rows()[0].dev && s.started.is_empty(), "{:?}", s.started);
    let prompt = l.tab().snapshot(false).prompt.clone().expect("the game asks");
    assert_eq!(prompt.asked.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["memory.write"]);
    services.perms.borrow().answer(prompt.serial, true);
    let main = MainThread::for_tests();
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(s.started, ["a/hud"]);
    l.trust_close(std::time::Duration::from_secs(5));
    assert_eq!(disk.text("/p/profile.json").as_deref(), Some(list));
    assert_eq!(disk.text("/p/trust.json").as_deref(), Some(trust.as_str()), "the installed copy's yes stays");
}

/// #4482: the profile's copy lacks a grant it requires, so an ordinary start holds it whole, and the mod that needs it
/// too. The development mod in its place asks for nothing: both load, and nothing is asked for the copy left out.
#[test]
fn a_development_mod_is_not_held_for_the_installed_copys_missing_grant() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/hud/mod.toml", script_mod("a/hud", "\"memory.write\""));
    disk.put("/p/mods/a/hud/main.js", "1");
    disk.put("/p/mods/a/needs/mod.toml", script_mod("a/needs", "") + "dependencies = [\"a/hud\"]\n");
    disk.put("/p/mods/a/needs/main.js", "");
    disk.put("/dev/hud/mod.toml", script_mod("a/hud", ""));
    disk.put("/dev/hud/main.js", "2");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/hud\",\"on\":true},{\"id\":\"a/needs\",\"on\":true}]}");
    let (mut l, mut services, mut s) = mod_run(&disk, "/dev/hud");
    // (a mod starts a frame after the one it needs)
    l.frame(&MainThread::for_tests(), &mut services, &mut s);
    for r in l.rows() {
        assert!(r.kept_out.is_none() && l.row_loads(r), "{}: {:?} {}", r.id, r.state, r.why);
    }
    assert_eq!(s.started, ["a/hud", "a/needs"]);
    assert!(l.tab().snapshot(false).prompt.is_none(), "nothing is asked for the copy left out");
}

/// #4482: a development mod with code of its own (`sites.toml`) in place of the profile's: held, as no build takes a
/// development folder's code, and the row says what to do; an Accept leaves the installed copy's acceptance. One with no
/// code runs, and the installed copy's patches, in the build behind its switch, are off with it.
#[test]
fn a_development_mods_own_code_is_held_and_says_what_to_do() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/hook/mod.toml", script_mod("a/hook", ""));
    disk.put("/p/mods/a/hook/main.js", "1");
    disk.put("/p/mods/a/hook/sites.toml", "[sites.one]\n");
    disk.put("/dev/hook/mod.toml", script_mod("a/hook", ""));
    disk.put("/dev/hook/main.js", "2");
    disk.put("/dev/hook/sites.toml", "[sites.two]\n");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/hook\",\"on\":true}]}");
    let hash = format!("sha256:{}", crate::system::hex(&crate::system::sha256(b"[sites.one]\n")));
    let from = disk_from(&*disk, "/p/mods/a/hook");
    let trust = format!("{{\"mods\":[{{\"id\":\"a/hook\",\"from\":\"{from}\",\"accepted\":\"{hash}\"}}]}}");
    disk.put("/p/trust.json", trust.as_str());
    disk.put(
        "/g/mod_sites.txt",
        format!("# mod_sites.txt 2: test\na/hook\t{hash}\tone\t3\tworker\tevent\tafter\t0\t-\t-\t-\t\n"),
    );
    let (mut l, mut services, mut s) = mod_run(&disk, "/dev/hook");
    let held = |l: &Loader| {
        let r = &l.rows()[0];
        assert!(r.dev && r.state == State::Held, "{:?} {}", r.state, r.why);
        assert!(r.why.contains("never a development folder's") && r.why.contains("the profile's mods/"), "{}", r.why);
        assert!(!l.switch_on("a/hook"), "the installed copy's code is not switched on for it");
        assert!(l.rebuild_needed().is_empty(), "no restart builds it in");
    };
    held(&l);
    l.tab().edit(Edit::Accept { id: "a/hook".into() });
    l.frame(&MainThread::for_tests(), &mut services, &mut s);
    held(&l);
    assert_eq!(disk.text("/p/trust.json").as_deref(), Some(trust.as_str()), "the installed copy's acceptance stays");

    disk.put("/dev/plain/mod.toml", script_mod("a/hook", ""));
    disk.put("/dev/plain/main.js", "3");
    let (l, _, s) = mod_run(&disk, "/dev/plain");
    assert_eq!(s.started, ["a/hook"], "{}", l.rows()[0].why);
    assert!(!l.switch_on("a/hook"), "the installed copy's code is off with it");

    // (an observe-only one, its sites the build's: it needs no yes and no build)
    disk.put("/dev/watch/mod.toml", script_mod("a/hook", "\"hooks.observe\""));
    disk.put("/dev/watch/main.js", "4");
    disk.put("/dev/watch/sites.toml", "[sites.one]\n");
    let (l, _, _) = mod_run(&disk, "/dev/watch");
    assert!(l.rows()[0].dev && l.rows()[0].state != State::Held, "{}", l.rows()[0].why);
}

/// #4482: the mods that need the one replaced get the development mod: at its version, in either direction.
#[test]
fn a_mod_that_needs_the_one_replaced_gets_the_development_mod() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/lib/mod.toml", script_mod("a/lib", ""));
    disk.put("/p/mods/a/lib/main.js", "");
    for (id, need) in [("a/new", ">= 1.1.0"), ("a/old", "< 1.1.0")] {
        disk.put(
            format!("/p/mods/{id}/mod.toml"),
            script_mod(id, "") + &format!("dependencies = [\"a/lib {need}\"]\n"),
        );
        disk.put(format!("/p/mods/{id}/main.js"), "");
    }
    disk.put("/dev/lib/mod.toml", script_mod("a/lib", "").replace("1.0.0", "1.1.0"));
    disk.put("/dev/lib/main.js", "");
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"a/lib\",\"on\":false},{\"id\":\"a/new\",\"on\":true},{\"id\":\"a/old\",\"on\":true}]}",
    );
    let (l, _, _) = mod_run(&disk, "/dev/lib");
    let state = |id: &str| l.rows()[l.row(id).unwrap()].state;
    assert!(l.loads("a/lib") && l.loads("a/new"), "{:?} {:?}", state("a/lib"), state("a/new"));
    assert_eq!(state("a/old"), State::NotLoaded, "the development mod's version is the one judged");
}

/// #4482: a folder of the emulators' layout too: one row of its id, the development one.
#[test]
fn a_development_mod_stands_in_for_an_emulators_layout_mod() {
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "grass");
    disk.put("/dev/grass/romfs/x.bin", "x");
    let (l, _, _) = mod_run(&disk, "/dev/grass");
    let rows: Vec<(&str, &Path, bool)> = l.rows().iter().map(|r| (r.id.as_str(), r.path.as_path(), r.dev)).collect();
    assert_eq!(rows, [("local/grass", Path::new("/dev/grass"), true)]);
}

/// #4482: two development folders of one id: neither loads, and the row names both, with an installed copy too (it is no
/// way to choose between them).
#[test]
fn two_development_mods_of_one_id_are_refused() {
    let disk = Arc::new(MemDisk::new());
    for dir in ["/p/mods/a/hud", "/dev/first", "/dev/second"] {
        disk.put(format!("{dir}/mod.toml"), script_mod("a/hud", ""));
        disk.put(format!("{dir}/main.js"), "");
    }
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/hud\",\"on\":true}]}");
    let dev_mods = vec!["/dev/first".into(), "/dev/second".into()];
    let mut l = Loader::new(LoaderConfig { dev_mods, ..config(&disk, &[]) });
    l.scan();
    assert_eq!(l.rows().len(), 1);
    let r = &l.rows()[0];
    assert_eq!(r.state, State::Broken, "{}", r.why);
    assert!(r.why.contains("first") && r.why.contains("second"), "{}", r.why);
}

/// A development mod stays on through the Mods tab's re-resolutions (another mod switched, a system mod started again):
/// the profile's list does not name it, and its switch is the run's, not the list's. (It was off for the tab's switch
/// frame: a campaign of `LONGSHOT_DEV_MODS` stopped as "turned off in the Mods tab" at the first switch of any mod.)
#[test]
fn a_development_mod_stays_on_when_the_tab_switches_another() {
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "grass");
    disk.put("/dev/hud/mod.toml", script_mod("a/hud", ""));
    disk.put(
        "/p/profile.json",
        "{\"v\": 1, \"mods\": [{\"id\": \"local/grass\", \"path\": \"mods/grass\", \"on\": true}]}",
    );
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut cfg = config(&disk, &[]);
    cfg.dev_mods = vec![PathBuf::from("/dev/hud")];
    let mut l = Loader::new(cfg);
    l.start(&main, &mut services);
    let hud = l.row("a/hud").expect("the development mod's row");
    assert!(l.rows()[hud].switch_on, "on for its run, though the profile's list does not name it");
    l.tab().edit(Edit::Switch { id: "local/grass".into(), on: false });
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    let hud = l.row("a/hud").expect("the development mod's row");
    assert!(l.rows()[hud].switch_on && !l.rows()[hud].turning_off, "still on after another mod's switch");
    assert!(!s.stopped.iter().any(|id| id == "a/hud"), "not stopped: {:?}", s.stopped);
}

/// Without the builder's mod store (`LONGSHOT_MOD_STORE`) there are no source mods: one is left out, its entry kept,
/// and nothing is unpacked or read for it.
#[test]
fn without_the_store_a_source_mod_is_left_out() {
    let list = "{\"mods\": [{\"id\": \"a/hud\", \"version\": \"1.0.0\", \"hash\": \"sha256:aa\", \"on\": true}]}";
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/profile.json", list);
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert!(l.rows().is_empty(), "no store: left out");
    assert_eq!(disk.text("/p/profile.json").as_deref(), Some(list), "its entry kept");
    assert!(disk.get("/g/modcache/sources/sha256aa/main.js").is_none(), "nothing unpacked");
}

/// A mod's `reshade/` folder is its presets only with `gfx.shader`.
#[test]
fn a_mods_reshade_folder_needs_gfx_shader() {
    let disk = Arc::new(MemDisk::new());
    for (id, perms) in [("a/looks", "\"gfx.shader\""), ("a/none", "")] {
        let manifest =
            format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"0.3\"\npermissions = [{perms}]\n");
        disk.put(format!("/p/mods/{id}/mod.toml"), manifest);
        disk.put(format!("/p/mods/{id}/reshade/presets/warm.ini"), "Techniques=A@a.fx\n");
        disk.put(format!("/p/mods/{id}/reshade/shaders/a.fx"), "x");
    }
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/looks\",\"on\":true},{\"id\":\"a/none\",\"on\":true}]}");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let packs = l.reshade_packs(&[]);
    assert_eq!(packs.len(), 1);
    assert_eq!(packs[0].mod_id, "a/looks");
    let files: Vec<&str> = packs[0].files.iter().map(|(f, _)| f.as_str()).collect();
    assert_eq!(files, ["presets/warm.ini", "shaders/a.fx"]);
}

/// A mod folder of ReShade presets alone.
fn looks_mod(disk: &MemDisk, id: &str) {
    let manifest =
        format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"0.3\"\npermissions = [\"gfx.shader\"]\n");
    disk.put(format!("/p/mods/{id}/mod.toml"), manifest);
    disk.put(format!("/p/mods/{id}/reshade/presets/warm.ini"), "Techniques=A@a.fx\n");
    disk.put(format!("/p/mods/{id}/reshade/shaders/a.fx"), "x");
}

fn pack_mod(disk: &MemDisk, id: &str) {
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"0.3\"\npermissions = [\"gfx.textures\"]\n"
    );
    disk.put(format!("/p/mods/{id}/mod.toml"), manifest);
    disk.put(format!("/p/mods/{id}/textures/Grass.png"), "x");
}

fn packs(l: &mut Loader) -> Vec<String> {
    l.texture_packs().into_iter().map(|p| p.id).collect()
}

fn gives(l: &mut Loader) -> Vec<String> {
    l.reshade_packs(&[]).into_iter().map(|p| p.mod_id).collect()
}

/// A loader run for two frames over `disk`, its presets read as the game's start does.
fn running_looks(disk: &Arc<MemDisk>) -> (MainThread, Services, Loader, Scripts) {
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(disk, &[]));
    l.scan();
    let _ = l.reshade_packs(&[]);
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    for _ in 0..2 {
        l.frame(&main, &mut services, &mut s);
    }
    (main, services, l, s)
}

/// The Mods tab's switch, and the frame it takes effect in.
fn switch(l: &mut Loader, main: &MainThread, services: &mut Services, s: &mut Scripts, id: &str, on: bool) {
    l.tab().edit(Edit::Switch { id: id.into(), on });
    for _ in 0..2 {
        l.frame(main, services, s);
    }
}

#[test]
fn a_mod_of_presets_alone_is_switched_while_the_game_runs() {
    let disk = Arc::new(MemDisk::new());
    looks_mod(&disk, "a/looks");
    looks_mod(&disk, "a/later");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/looks\",\"on\":true},{\"id\":\"a/later\",\"on\":false}]}");
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    assert!(l.rows().iter().all(|r| r.live));
    assert!(!l.take_reshade_changed(), "the start changed nothing since they were read");
    switch(&mut l, &main, &mut services, &mut s, "a/looks", false);
    assert!(l.take_reshade_changed());
    assert!(gives(&mut l).is_empty());
    assert_eq!(l.changed(), 0, "no restart offered");
    // (and one that was off at the start)
    switch(&mut l, &main, &mut services, &mut s, "a/later", true);
    assert!(l.take_reshade_changed());
    assert_eq!(gives(&mut l), ["a/later"]);
    assert!(!l.take_reshade_changed(), "asked once a change");
    assert_eq!(l.changed(), 0);
}

#[test]
fn a_script_mods_presets_follow_its_switch() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/hud/mod.toml", script_mod("a/hud", "\"gfx.shader\""));
    disk.put("/p/mods/a/hud/main.js", "");
    disk.put("/p/mods/a/hud/reshade/presets/warm.ini", "Techniques=A@a.fx\n");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/hud\",\"on\":true,\"granted\":[\"gfx.shader\"]}]}");
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    assert_eq!(gives(&mut l), ["a/hud"]);
    switch(&mut l, &main, &mut services, &mut s, "a/hud", false);
    assert!(l.take_reshade_changed());
    assert!(gives(&mut l).is_empty());
}

/// A script mod's shaders run only with the player's grant: not while it waits for it, and not once taken back.
#[test]
fn a_script_mods_presets_need_the_players_grant() {
    let disk = Arc::new(MemDisk::new());
    for id in ["a/hud", "a/waits"] {
        disk.put(format!("/p/mods/{id}/mod.toml"), script_mod(id, "\"gfx.shader\""));
        disk.put(format!("/p/mods/{id}/main.js"), "");
        disk.put(format!("/p/mods/{id}/reshade/presets/warm.ini"), "Techniques=A@a.fx\n");
    }
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"a/hud\",\"on\":true,\"granted\":[\"gfx.shader\"]},{\"id\":\"a/waits\",\"on\":true}]}",
    );
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    assert_eq!(l.rows()[l.row("a/waits").unwrap()].state, State::Waits);
    assert_eq!(gives(&mut l), ["a/hud"], "not granted: nothing of it runs on the GPU");
    let permission = |on| Edit::Permission { id: "a/hud".into(), name: "gfx.shader".into(), on };
    for (on, given) in [(false, Vec::new()), (true, vec!["a/hud".to_owned()])] {
        l.tab().edit(permission(on));
        for _ in 0..3 {
            l.frame(&main, &mut services, &mut s);
        }
        assert!(l.take_reshade_changed(), "granted {on}");
        assert_eq!(gives(&mut l), given, "granted {on}");
    }
}

/// A file that cannot be read, or one too large, leaves the mod's presets as they were rather than taking them away.
#[test]
fn a_reshade_folder_that_cannot_be_read_keeps_its_presets() {
    let disk = Arc::new(MemDisk::new());
    looks_mod(&disk, "a/looks");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/looks\",\"on\":true}]}");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let before = l.reshade_packs(&[]);
    assert_eq!(before.len(), 1);
    disk.put("/p/mods/a/looks/reshade/shaders/big.fx", "x".repeat(crate::reshade::FILE_BYTES_MAX + 1));
    assert_eq!(l.reshade_packs(&before), before);
    assert!(l.reshade_packs(&[]).is_empty(), "never read: not used");
}

#[test]
fn a_mod_whose_switch_waits_for_a_restart_keeps_its_presets() {
    let disk = Arc::new(MemDisk::new());
    looks_mod(&disk, "a/files");
    // (a save folder of its own: made at a start)
    let manifest = disk.text("/p/mods/a/files/mod.toml").unwrap();
    disk.put("/p/mods/a/files/mod.toml", format!("{manifest}saves = \"separate\"\n"));
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/files\",\"on\":true}]}");
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    assert!(!l.rows()[0].live);
    switch(&mut l, &main, &mut services, &mut s, "a/files", false);
    assert!(!l.take_reshade_changed());
    assert_eq!(gives(&mut l), ["a/files"], "as the start made it");
    assert_ne!(l.changed(), 0, "the restart is offered");
}

#[test]
fn an_edit_under_a_mods_reshade_folder_asks_for_the_presets_again() {
    let disk = Arc::new(MemDisk::new());
    looks_mod(&disk, "a/looks");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/looks\",\"on\":true}]}");
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    let before = l.reshade_packs(&[]);
    l.watch().start_for_tests("/p/mods", "/p/profile.json", &[]);
    disk.put("/p/mods/a/looks/reshade/shaders/a.fx", "y");
    l.watch().notice_for_tests(0, "a/looks/reshade/shaders/a.fx");
    let _ = l.watch().settle_for_tests(crate::watch::QUIET_NS);
    l.frame(&main, &mut services, &mut s);
    assert!(l.take_reshade_changed());
    assert_ne!(l.reshade_packs(&[]), before);
}

/// The profile's list changed while the game runs (the launcher's, the builder's `set_mods`): a switch it changed is
/// applied, a mod it adds or takes away waits for the next start.
#[test]
fn a_changed_profile_list_switches_its_mods() {
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "grass");
    files_mod(&disk, "trees");
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"local/grass\",\"on\":true},{\"id\":\"local/trees\",\"on\":true}]}",
    );
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let now = ModsList::parse(
        b"{\"mods\":[{\"id\":\"local/grass\",\"on\":false},{\"id\":\"new/one\",\"version\":\"1.0.0\",\"hash\":\"h\"}]}",
    )
    .unwrap();
    let grass = l.row("local/grass").unwrap();
    let (switches, later) = l.list_switches(&now);
    assert_eq!(switches, [(grass, false)]);
    assert_eq!(later, ["local/trees", "new/one"]);
}

// ---- hot reload

/// A folder script mod `a/hud` running after two frames, with the services and the script host.
fn running_hud(disk: &Arc<MemDisk>) -> (MainThread, Services, Loader, Scripts) {
    disk.put("/p/mods/a/hud/mod.toml", script_mod("a/hud", ""));
    disk.put("/p/mods/grass/romfs/x.bin", "x");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/hud\",\"on\":true},{\"id\":\"local/grass\",\"on\":true}]}");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    assert_eq!(l.rows()[l.row("a/hud").unwrap()].state, State::Running);
    s.calls.clear();
    (main, services, l, s)
}

#[test]
fn a_reload_tells_the_mod_takes_its_values_stops_it_and_starts_it_next_frame() {
    host_sys::fake::reset();
    let disk = Arc::new(MemDisk::new());
    let (main, mut services, mut l, mut s) = running_hud(&disk);
    s.kept = vec![
        ("count".into(), Ok(crate::value::Json::parse("{\"n\":3}").unwrap())),
        ("socket".into(), Err("the value.s is a function".into())),
    ];
    assert_eq!(l.watch().request("a/hud"), Ok(()));
    l.frame(&main, &mut services, &mut s);
    assert_eq!(
        s.calls,
        ["check a/hud", "fire dev.reloading a/hud", "take a/hud", "stop a/hud"],
        "no stopping at a reload"
    );
    let i = l.row("a/hud").unwrap();
    assert_eq!(l.rows()[i].state, State::Pending, "the reap of the old instance is not a stop");
    l.frame(&main, &mut services, &mut s);
    assert_eq!(s.calls.last().map(String::as_str), Some("start a/hud"), "a new instance at the next frame");
    assert_eq!(l.rows()[i].state, State::Running);
    assert_eq!(s.started, ["a/hud", "a/hud"]);
    let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
    assert!(lines.iter().any(|t| t == "script runtime: a/hud: reloading (asked for)"), "{lines:?}");
    assert!(lines.iter().any(|t| t.contains("dev.keep(\"socket\") is not kept across the reload")), "{lines:?}");
}

#[test]
fn a_reload_whose_code_does_not_compile_keeps_the_old_instance_and_shows_why_until_a_fix_reloads() {
    host_sys::fake::reset();
    let disk = Arc::new(MemDisk::new());
    let (main, mut services, mut l, mut s) = running_hud(&disk);
    s.check_fails = Some("src/main.ts:3:7: Expected `;`".into());
    l.watch().request("a/hud").unwrap();
    l.frame(&main, &mut services, &mut s);
    assert_eq!(s.calls, ["check a/hud"], "not told, not stopped");
    let i = l.row("a/hud").unwrap();
    assert_eq!(l.rows()[i].state, State::Running, "the old instance runs on");
    assert!(l.rows()[i].why.contains("src/main.ts:3:7: Expected `;`"), "{}", l.rows()[i].why);
    let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
    assert!(
        lines.iter().any(|t| t.contains("a/hud: not reloaded") && t.contains("the old instance keeps running")),
        "{lines:?}"
    );
    // (fixed: the next reload replaces it, and the error is gone)
    s.check_fails = None;
    s.calls.clear();
    l.watch().request("a/hud").unwrap();
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    assert_eq!(s.calls, ["check a/hud", "fire dev.reloading a/hud", "take a/hud", "stop a/hud", "start a/hud"]);
    assert_eq!(l.rows()[i].state, State::Running);
    assert!(l.rows()[i].why.is_empty());
    assert_eq!(s.started, ["a/hud", "a/hud"]);
}

#[test]
fn a_mod_that_faults_in_its_reloading_listener_stays_stopped_until_asked_again() {
    let disk = Arc::new(MemDisk::new());
    let (main, mut services, mut l, mut s) = running_hud(&disk);
    s.faults_on_reloading = Some("a/hud".into());
    l.watch().request("a/hud").unwrap();
    l.frame(&main, &mut services, &mut s);
    assert_eq!(s.calls, ["check a/hud", "fire dev.reloading a/hud"], "neither its values taken nor stopped again");
    let i = l.row("a/hud").unwrap();
    assert_eq!(l.rows()[i].state, State::Stopped);
    // (its folder is still watched: the next reload starts it again)
    s.faults_on_reloading = None;
    l.watch().request("a/hud").unwrap();
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    assert_eq!(l.rows()[i].state, State::Running);
    assert_eq!(s.started, ["a/hud", "a/hud"]);
}

#[test]
fn only_a_folder_script_mod_can_be_reloaded() {
    let disk = Arc::new(MemDisk::new());
    let (_main, _services, l, _s) = running_hud(&disk);
    let w = l.watch();
    assert!(w.has("a/hud"));
    assert_eq!(w.request("local/grass"), Err(crate::watch::RequestError::NotWatched("local/grass".into())));
    assert!(w.request("no/such").is_err());
}

#[test]
fn a_mod_turned_off_is_watched_no_more() {
    let disk = Arc::new(MemDisk::new());
    let (main, mut services, mut l, mut s) = running_hud(&disk);
    l.tab().edit(Edit::Switch { id: "a/hud".into(), on: false });
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    assert_eq!(l.rows()[l.row("a/hud").unwrap()].state, State::Off);
    assert!(!l.watch().has("a/hud"));
}

#[test]
fn shift_f8_reloads_every_watched_folder_mod_once_a_press() {
    host_sys::fake::reset();
    let disk = Arc::new(MemDisk::new());
    let (main, mut services, mut l, mut s) = running_hud(&disk);
    host_sys::fake::set_key("F8", true);
    host_sys::fake::set_key("Shift", true);
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    assert_eq!(s.calls.iter().filter(|c| *c == "stop a/hud").count(), 1, "held down: one press");
    assert_eq!(s.started, ["a/hud", "a/hud"]);
}

// ---- the content stage and the merged files

/// The game's files in memory, the host's on the test's disk (a `.zs` kept decoded).
#[derive(Default, Clone)]
struct DiskRom {
    disk: Arc<MemDisk>,
    game: std::collections::BTreeMap<String, Vec<u8>>,
    /// The paths written as a zstd frame (`write`'s `zs`), every clone's.
    zs: Arc<std::sync::Mutex<Vec<PathBuf>>>,
    /// A path whose write fails, as on a full disk.
    refuse: Arc<std::sync::Mutex<Option<String>>>,
    /// The game's build ([`content::merge::Rom::game_build`]).
    build: String,
    /// The game's files that are there and cannot be read now.
    unread: std::collections::BTreeSet<String>,
    /// Files of the game that the next read of each cannot read, and those after it can.
    unread_once: Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>,
    /// The game's files read ([`content::merge::Rom::game_original`]), every clone's, in their order.
    originals: Arc<std::sync::Mutex<Vec<String>>>,
    /// The host files read, every clone's, in their order.
    host_reads: Arc<std::sync::Mutex<Vec<PathBuf>>>,
    /// Files the build made for the PC in place of the game's (a reworded text archive): what
    /// [`content::merge::Rom::game`] serves, not [`content::merge::Rom::game_original`].
    reworded: std::collections::BTreeMap<String, Vec<u8>>,
    /// The game's files read ([`content::merge::Rom::game`]), every clone's, in their order.
    game_reads: Arc<std::sync::Mutex<Vec<String>>>,
}

impl DiskRom {
    /// The game as one start's stage reads it (a copy: the test may change the game between starts).
    fn stage(&self) -> Arc<dyn content::merge::Rom> {
        Arc::new(self.clone())
    }
}

impl content::merge::Rom for DiskRom {
    fn game(&self, rel: &str) -> Option<Vec<u8>> {
        self.game_reads.lock().unwrap().push(rel.to_owned());
        let find = |m: &std::collections::BTreeMap<String, Vec<u8>>| {
            m.iter().find(|(k, _)| k.eq_ignore_ascii_case(rel)).map(|(_, v)| v.clone())
        };
        find(&self.reworded).or_else(|| find(&self.game))
    }
    fn game_original(&self, rel: &str) -> Option<Vec<u8>> {
        self.originals.lock().unwrap().push(rel.to_owned());
        if self.unread.contains(rel) || self.unread_once.lock().unwrap().remove(rel) {
            return None;
        }
        self.game.iter().find(|(k, _)| k.eq_ignore_ascii_case(rel)).map(|(_, v)| v.clone())
    }
    fn game_list(&self, rel: &str) -> Option<Vec<(String, bool)>> {
        let prefix = format!("{rel}/");
        let mut out: Vec<(String, bool)> = Vec::new();
        for k in self.game.keys() {
            let Some(rest) = k.strip_prefix(&prefix) else { continue };
            let (name, is_dir) = rest.split_once('/').map_or((rest, false), |(d, _)| (d, true));
            if !out.iter().any(|(n, _)| n == name) {
                out.push((name.to_owned(), is_dir));
            }
        }
        (!out.is_empty()).then_some(out)
    }
    fn game_size(&self, rel: &str) -> Option<u64> {
        self.game(rel).map(|d| d.len() as u64)
    }
    fn game_case(&self, rel: &str) -> Option<String> {
        self.game.keys().find(|k| k.eq_ignore_ascii_case(rel)).cloned()
    }
    fn game_build(&self) -> String {
        self.build.clone()
    }
    fn host(&self, path: &Path, _zs: bool) -> Option<Vec<u8>> {
        self.host_reads.lock().unwrap().push(path.to_path_buf());
        self.disk.get(path)
    }
    fn exists(&self, path: &Path) -> bool {
        self.disk.get(path).is_some()
    }
    fn write(&self, path: &Path, data: &[u8], zs: bool) -> bool {
        if self.refuse.lock().unwrap().as_deref().is_some_and(|r| path.to_string_lossy().ends_with(r)) {
            return false;
        }
        if zs {
            self.zs.lock().unwrap().push(path.to_path_buf());
        }
        path.parent().is_some_and(|p| self.disk.make_dirs(p)) && self.disk.write_atomic(path, data)
    }
}

/// A call host for the stand-in content module's calls.
struct StageHost;

impl crate::call::CallHost for StageHost {
    fn promise(&mut self) -> crate::call::Promise {
        Arc::new(crate::call::Settlements::default()).promise(1)
    }
    fn call_now(&mut self, _cb: crate::value::CallbackId) -> crate::error::ApiResult<Value> {
        Err(crate::error::ApiError::host("none"))
    }
    fn keep(&mut self, _cb: crate::value::CallbackId) {}
    fn release(&mut self, _cb: crate::value::CallbackId) {}
    fn charge(&mut self, _bytes: usize) -> Option<crate::call::HeapCharge> {
        None
    }
    fn fault(&mut self, _at: &str, _what: &str) {}
}

/// A stand-in engine: a content module is lines of `<kind> <declaration's JSON>`, each declared as the module's call
/// would (`throw <why>` fails it; `if <feature> <line>` is the line where `has()` says the feature is there, `on
/// <setting> <line>` the line where the mod's setting is true).
struct Declares {
    disk: Arc<MemDisk>,
    ran: Vec<String>,
}

impl crate::script::ContentRunner for Declares {
    fn run(&mut self, services: &Services, m: &crate::script::ContentModule<'_>) -> Result<(), String> {
        use crate::bindings::ContentApi;
        self.ran.push(m.id.to_string());
        let text = self.disk.text(m.root.join(m.module)).ok_or("no module")?;
        for line in text.lines() {
            let mut host = StageHost;
            let mut cx = crate::call::CallCx::elsewhere(crate::call::Context::Content, m.id, &mut host);
            let line = match line.strip_prefix("if ").and_then(|l| l.split_once(' ')) {
                Some((feature, line)) => {
                    let feature = crate::bindings::Feature::by_name(feature);
                    if !crate::bindings::LongshotApi::has(services, &mut cx, feature).map_err(|e| e.message)? {
                        continue;
                    }
                    line
                }
                None => line,
            };
            let line = match line.strip_prefix("on ").and_then(|l| l.split_once(' ')) {
                Some((setting, line)) => {
                    let v = crate::bindings::SettingsApi::get(services, &mut cx, setting).map_err(|e| e.message)?;
                    if v.as_str() != "true" {
                        continue;
                    }
                    line
                }
                None => line,
            };
            let (kind, def) = line.split_once(' ').unwrap_or((line, ""));
            if kind == "throw" {
                return Err(def.to_owned());
            }
            let def = if kind == "item_from" {
                // (`item_from <path>`: the item's declaration read from a file of the mod's, as a library reads data)
                use crate::bindings::FilesApi;
                let text = FilesApi::text_sync(services, &mut cx, def.trim()).map_err(|e| e.message)?;
                crate::value::Json::parse(&text).map_err(|e| e.message)?
            } else {
                crate::value::Json::parse(def).map_err(|e| e.message)?
            };
            let r = match kind {
                "item" | "item_from" => ContentApi::item(services, &mut cx, &def).map(drop),
                "actor" => ContentApi::actor(services, &mut cx, &def).map(drop),
                "patch" => ContentApi::patch(services, &mut cx, &def),
                "sound" => ContentApi::sound(services, &mut cx, &def).map(drop),
                "alias" => ContentApi::alias(services, &mut cx, &def).map(drop),
                "serve" => ContentApi::serve(services, &mut cx, &def).map(drop),
                "animationFile" => ContentApi::animation_file(services, &mut cx, &def).map(drop),
                "model" => ContentApi::model(services, &mut cx, &def).map(drop),
                "has_mod" => {
                    // (`hasMod(<def>)`, its answer said in `ran`)
                    let id: String = serde_json::from_str(def.as_str()).map_err(|e| e.to_string())?;
                    let v = crate::bindings::LongshotApi::has_mod(services, &mut cx, &id).map_err(|e| e.message)?;
                    self.ran.push(format!("has {id} {v}"));
                    Ok(())
                }
                "setting" => {
                    // (`settings.get(<def>)`, its answer said in `ran`)
                    let id: String = serde_json::from_str(def.as_str()).map_err(|e| e.to_string())?;
                    let v = crate::bindings::SettingsApi::get(services, &mut cx, &id).map_err(|e| e.message)?;
                    self.ran.push(format!("setting {}", v.as_str()));
                    Ok(())
                }
                "copy" => {
                    // (`{"from": <row>, "to": <row>}`: the actor table's row `from` read at the call (`read.rowSync`),
                    // its Size said in `ran` and set into the row `to` by a patch)
                    let at = |k: &str| {
                        serde_json::from_str::<serde_json::Value>(def.as_str()).ok()?[k].as_str().map(str::to_owned)
                    };
                    let (from, to) = (at("from").unwrap_or_default(), at("to").unwrap_or_default());
                    let row = crate::bindings::ContentReadApi::row_sync(services, &mut cx, "ActorInfo", &from)
                        .map_err(|e| e.message)?;
                    let size = serde_json::from_str::<serde_json::Value>(row.as_str()).ok().map(|r| r["Size"].clone());
                    let size = size.unwrap_or(serde_json::Value::Null);
                    self.ran.push(format!("read {size}"));
                    let patch = serde_json::json!({ "target": ACTOR_INFO,
                        "rows": [{ "op": "set", "key": to, "path": "Size", "value": size }] });
                    let patch = crate::value::Json::parse(&patch.to_string()).map_err(|e| e.message)?;
                    ContentApi::patch(services, &mut cx, &patch)
                }
                "named" => {
                    // (`{"from": <row>}`: the actor table's row `from` read at the call, an item `size<Size>` declared)
                    let from = serde_json::from_str::<serde_json::Value>(def.as_str())
                        .ok()
                        .and_then(|d| d["from"].as_str().map(str::to_owned));
                    let row = crate::bindings::ContentReadApi::row_sync(
                        services,
                        &mut cx,
                        "ActorInfo",
                        &from.unwrap_or_default(),
                    )
                    .map_err(|e| e.message)?;
                    let size = serde_json::from_str::<serde_json::Value>(row.as_str()).ok().map(|r| r["Size"].clone());
                    let size = size.unwrap_or(serde_json::Value::Null);
                    self.ran.push(format!("read {size}"));
                    let item = serde_json::json!({ "id": format!("size{size}"), "from": "Item_Boots_Iron" });
                    let item = crate::value::Json::parse(&item.to_string()).map_err(|e| e.message)?;
                    ContentApi::item(services, &mut cx, &item).map(drop)
                }
                "map" => ContentApi::map(services, &mut cx, &def).map(drop),
                "entrance" => ContentApi::entrance(services, &mut cx, &def).map(drop),
                "exit" => ContentApi::exit(services, &mut cx, &def).map(drop),
                "place" => ContentApi::place(services, &mut cx, &def).map(drop),
                "plants" => ContentApi::plants(services, &mut cx, &def).map(drop),
                _ => return Err(format!("no kind {kind}")),
            };
            r.map_err(|e| e.message)?;
        }
        Ok(())
    }
}

fn content_mod(disk: &MemDisk, id: &str, module: &str, perms: &str) {
    let dir = format!("/p/mods/{id}");
    disk.put(
        format!("{dir}/mod.toml"),
        format!(
            "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"0.3\"\nruntime = \"js\"\nmultiplayer = \"all\"\n\
             content = \"content.js\"\npermissions = [{perms}]\n"
        ),
    );
    disk.put(format!("{dir}/content.js"), module);
}

fn table(rows: &[&str]) -> Vec<u8> {
    use content::byml::{Dict, Document, Node};
    let rows = rows
        .iter()
        .map(|r| {
            let mut d = Dict::new();
            d.insert("__RowId", Node::string(r));
            d.insert("Size", Node::Int(1));
            Node::Dict(d)
        })
        .collect();
    Document { big_endian: false, version: 7, root: Some(Node::Array(rows)) }.write().unwrap()
}

fn actor_pack(actor: &str) -> Vec<u8> {
    use content::byml::{Dict, Document, Node};
    let mut comps = Dict::new();
    comps.insert("ModelInfoRef", Node::string("?Component/ModelInfo/X.game__component__ModelInfo.bgyml"));
    let mut root = Dict::new();
    root.insert("Components", Node::Dict(comps));
    let param = Document { big_endian: false, version: 7, root: Some(Node::Dict(root)) }.write().unwrap();
    content::sarc::build(&[(&format!("Actor/{actor}.engine__actor__ActorParam.bgyml"), &param)]).unwrap()
}

const ACTOR_INFO: &str = "RSDB/ActorInfo.Product.100.rstbl.byml.zs";

fn boots_game(disk: &Arc<MemDisk>) -> DiskRom {
    let mut game = std::collections::BTreeMap::new();
    game.insert(ACTOR_INFO.to_owned(), table(&["Enemy_Octorok", "Item_Boots_Iron"]));
    game.insert("Pack/Actor/Item_Boots_Iron.pack.zs".to_owned(), actor_pack("Item_Boots_Iron"));
    DiskRom { disk: Arc::clone(disk), game, ..Default::default() }
}

/// The bytes the layers serve at a path, `None` the game's own.
fn served(layers: &content::layers::Layers, disk: &MemDisk, rel: &str) -> Option<Vec<u8>> {
    layers.live().find(&content::layers::key(rel))?.served().and_then(|p| disk.get(p))
}

#[test]
fn a_content_mod_s_item_is_declared_its_outputs_served_and_its_name_resolves() {
    let disk = Arc::new(MemDisk::new());
    content_mod(&disk, "mooki/boots", "item {\"id\": \"boots\", \"from\": \"Item_Boots_Iron\"}", "\"content.add\"");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/boots\",\"granted\":[\"content.add\"]}]}");
    let rom = boots_game(&disk);
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert!(l.has_content_modules());
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
    assert_eq!(run.ran, ["mooki/boots"]);
    let id = ModId::new("mooki/boots");
    let name = stage.content_resolve(&id, ":boots").expect("the stage's name");
    assert!(name.starts_with("Item_M") && name.ends_with("_boots"), "{name}");
    // (its outputs served: the new actor's pack, its row in the actor table)
    let layers = content::layers::Layers::new();
    l.publish_layers(&layers, Some(&rom), None);
    let pack = served(&layers, &disk, &format!("Pack/Actor/{name}.pack.zs")).expect("its pack is served");
    let param = format!("Actor/{name}.engine__actor__ActorParam.bgyml");
    assert!(!content::sarc::find(&pack, param.as_bytes()).unwrap().is_empty(), "its own ActorParam");
    let rows = served(&layers, &disk, ACTOR_INFO).expect("the table is served patched");
    let doc = content::byml::Document::read(&rows).unwrap();
    let keys: Vec<&str> = (0..3).filter_map(|i| doc.root.as_ref()?.child(i)?.get("__RowId")?.text()).collect();
    assert_eq!(keys.len(), 3, "{keys:?}");
    assert!(keys.contains(&name.as_str()));
    // (the runtime's services are given the declarations at the start: the name resolves there too)
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.start(&main, &mut services);
    assert_eq!(services.content_resolve(&ModId::new("other/mod"), "mooki/boots:boots"), Some(name));
    assert_eq!(l.rows()[l.row("mooki/boots").unwrap()].state, State::Content);
    // (loaded with no code: it never runs, and the services count it loaded in this run, its save flags reached)
    assert!(!services.runs(&id), "no code runs");
    assert!(services.loaded_in_run(&id), "the loader told the services it is loaded");
}

/// A mod with no code that declares save flags (a campaign's data-only root) never starts: at the game's start the
/// loader counts it loaded with its storage opened at its manifest's version, before any mod reaches its flags, so a
/// slot a newer version of it wrote is refused as a running mod's is. One with no flags has no store.
#[test]
fn a_mod_with_no_code_that_declares_save_flags_has_its_storage_opened_at_its_version() {
    let disk = Arc::new(MemDisk::new());
    let toml = |id: &str, more: &str| {
        format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.2.0\"\napi = \"0.3\"\nmultiplayer = \"all\"\n{more}")
    };
    let flags = "permissions = [\"storage\"]\n\n[[saveFlags]]\nid = \"doorOpen\"\nkind = \"switch\"\nshared = true\n";
    disk.put("/p/mods/c/root/mod.toml", toml("c/root", flags));
    disk.put("/p/mods/c/plain/mod.toml", toml("c/plain", ""));
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"c/root\",\"granted\":[\"storage\"]},{\"id\":\"c/plain\",\"granted\":[]}]}",
    );
    let mut l = Loader::new(config(&disk, &[]));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.start(&main, &mut services);
    for id in ["c/root", "c/plain"] {
        assert_eq!(l.rows()[l.row(id).unwrap()].state, State::Content, "{id}");
        assert!(services.loaded_in_run(&ModId::new(id)), "{id}");
    }
    assert_eq!(services.storage.borrow().attached_at("c/root"), Some(Version::new(1, 2, 0)));
    assert_eq!(services.storage.borrow().attached_at("c/plain"), None, "no flags: no store");
}

#[test]
fn an_item_whose_mesh_is_not_made_has_no_name_in_the_session() {
    let disk = Arc::new(MemDisk::new());
    // (the copied item's pack says no model, so the mesh has none to go into)
    content_mod(
        &disk,
        "mooki/boots",
        "item {\"id\": \"boots\", \"from\": \"Item_Boots_Iron\"}\n\
         item {\"id\": \"lamp\", \"from\": \"Item_Boots_Iron\", \"mesh\": {\"file\": \"lamp.lsmesh\", \"shape\": \"Body\"}}",
        "\"content.add\"",
    );
    disk.put("/p/mods/mooki/boots/lamp.lsmesh", "LSMESH1");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/boots\",\"granted\":[\"content.add\"]}]}");
    let rom = boots_game(&disk);
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
    let id = ModId::new("mooki/boots");
    let lamp = stage.content_resolve(&id, ":lamp").expect("declared");
    let layers = content::layers::Layers::new();
    l.publish_layers(&layers, Some(&rom), None);
    assert_eq!(served(&layers, &disk, &format!("Pack/Actor/{lamp}.pack.zs")), None, "no pack of it");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.start(&main, &mut services);
    assert_eq!(services.content_resolve(&id, ":lamp"), None, "nor a name a script can spawn or grant");
    assert!(services.content_resolve(&id, ":boots").is_some(), "the mod's other item is there");
    // (the game name content.item() gave the module, used as it is: a reward or a grant of it is not a mod item's)
    assert!(!services.content_item(&lamp), "not an item of the mods' by its game name");
    assert!(!services.content_declares(&lamp), "nor declared content");
    let boots = services.content_resolve(&id, ":boots").unwrap();
    assert!(services.content_item(&boots) && services.content_declares(&boots), "the other item is");
    // (a later build of the layers that makes it: its name is back)
    services.content_not_added(std::collections::BTreeSet::new());
    assert_eq!(services.content_resolve(&id, ":lamp"), Some(lamp.clone()));
    assert!(services.content_item(&lamp) && services.content_declares(&lamp));
}

/// A new item gets the flags the pouch knows an item by, and the save keeps, only when the mod holds save.flags and the run
/// plays in its own save folder: by the module's run and by the plan kept of it.
#[test]
fn a_content_mods_items_get_flags_only_in_its_own_save_folder() {
    use crate::profiles::{Profile, Run};
    let disk = Arc::new(MemDisk::new());
    let item = "item {\"id\": \"boots\", \"from\": \"Item_Boots_Iron\"}";
    content_mod(&disk, "mooki/boots", item, "\"content.add\", \"save.flags\"");
    let granted = "{\"mods\":[{\"id\":\"mooki/boots\",\"granted\":[\"content.add\",\"save.flags\"]}]}";
    disk.put("/p/profile.json", granted);
    let mut rom = boots_game(&disk);
    rom.game.insert("GameData/GameDataList.Product.1.byml.zs".to_owned(), Vec::new());
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut saved = |own: bool| {
        let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        if own {
            let owners = [("mooki/boots".to_owned(), None)].into();
            let profile = Profile { folder: Some("mooki~boots".into()), owners, ..Profile::default() };
            stage.set_saves(Run { base: Some("/u".into()), profile });
        }
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
        let made = l.rows[0].content_out.clone().expect("its outputs").join("patches/flags.json");
        content::patch::saved_flags(&disk.get(&made).expect("the flags patch"))
    };
    for _ in 0..2 {
        assert_eq!(saved(false), 0, "the player's own saves");
        assert_eq!(saved(true), 1);
    }
    assert_eq!(run.ran.len(), 2, "the second time each from the plan kept");
}

/// A new item with no icon of its own: the game's icon of the item it is made from, served under its name and named for it.
#[test]
fn a_content_item_with_no_icon_is_served_its_game_items() {
    use content::assets::bntx;
    let disk = Arc::new(MemDisk::new());
    content_mod(&disk, "mooki/boots", "item {\"id\": \"boots\", \"from\": \"Item_Boots_Iron\"}", "\"content.add\"");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/boots\",\"granted\":[\"content.add\"]}]}");
    let mut rom = boots_game(&disk);
    let icon = |name| bntx::from_rgba(name, bntx::format::RGBA8_SRGB, [2, 3, 4, 5], &[7; 8 * 8 * 4], 8, 8).unwrap();
    rom.game.insert("UI/Tex/Icon/Item_Boots_Iron.bntx.zs".to_owned(), icon("Item_Boots_Iron"));
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
    let name = stage.content_resolve(&ModId::new("mooki/boots"), ":boots").expect("the stage's name");
    let layers = content::layers::Layers::new();
    l.publish_layers(&layers, Some(&rom), None);
    let made = served(&layers, &disk, &format!("UI/Tex/Icon/{name}.bntx.zs")).expect("its icon is served");
    assert!(made == icon(&name), "the game's picture, its texture named for the item");
    assert_eq!(
        served(&layers, &disk, &format!("UI/Tex/IconSh/{name}_Sh.bntx.zs")),
        None,
        "no shadow: the game has none"
    );
}

#[test]
fn a_content_mod_s_made_zs_files_are_written_as_zstd_frames() {
    // (the merge reads a served .zs as a zstd frame: a made file written as plain bytes is one it cannot read, and
    // every patch onto it is dropped, as a mod's own map's entrances were in the game)
    let disk = Arc::new(MemDisk::new());
    content_mod(&disk, "mooki/cave", "map {\"id\": \"Cave\", \"like\": \"Market_Child\"}", "\"content.add\"");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/cave\",\"granted\":[\"content.add\"]}]}");
    let mut rom = boots_game(&disk);
    rom.game.insert("RSDB/GameBancInfo.Product.100.rstbl.byml.zs".to_owned(), table(&["Market_Child"]));
    let params = {
        use content::byml::{Dict, Document, Node};
        let mut root = Dict::new();
        root.insert("AreaIndex", Node::Int(5));
        Document { big_endian: false, version: 7, root: Some(Node::Dict(root)) }.write().unwrap()
    };
    rom.game.insert("Banc/GameBancParam/Market_Child.game__banc__GameBancParam.bgyml".to_owned(), params);
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
    let zs = rom.zs.lock().unwrap();
    let framed = |end: &str| zs.iter().any(|p| p.to_string_lossy().replace('\\', "/").ends_with(end));
    for layer in ["Static", "Dynamic"] {
        let file = format!("_Cave_{layer}.bcett.byml.zs");
        assert!(framed(&file), "a made .zs is written as a zstd frame: {file} not in {zs:?}");
    }
    assert!(!framed(".bgyml") && !framed("plan.json"), "a file not .zs is written as it is: {zs:?}");
}

/// A WAV file of 16-bit mono PCM at `rate`: `frames` samples of a ramp.
fn wav(rate: u32, frames: usize) -> Vec<u8> {
    let data: Vec<u8> = (0..frames).flat_map(|i| ((i as i16).wrapping_mul(64)).to_le_bytes()).collect();
    let mut w = Vec::new();
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w.extend_from_slice(&1u16.to_le_bytes()); // mono
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(data.len() as u32).to_le_bytes());
    w.extend_from_slice(&data);
    w
}

/// content.sound: the mod's WAV made the game's stream (its stereo and its loop), a BWAV served in the stream's place.
#[test]
fn a_content_sound_is_made_the_games_stream_and_served() {
    const STREAM: &str = "Sound/Resource/Stream/BGM_Field.bwav";
    let disk = Arc::new(MemDisk::new());
    content_mod(&disk, "mooki/tune", "sound {\"replace\": \"BGM_Field\", \"file\": \"tune.wav\"}", "\"content.add\"");
    disk.put("/p/mods/mooki/tune/tune.wav", wav(24_000, 2400));
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/tune\",\"granted\":[\"content.add\"]}]}");
    let mut rom = boots_game(&disk);
    // (the game's stream: stereo, looping from its start)
    let game_pcm = vec![0i16; 2 * 4800];
    rom.game.insert(STREAM.to_owned(), content::assets::bwav::write(&game_pcm, 2, Some(0)).unwrap());
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
    let layers = content::layers::Layers::new();
    l.publish_layers(&layers, Some(&rom), None);
    let made = served(&layers, &disk, STREAM).expect("the stream is served the mod's");
    let s = content::assets::bwav::stream(STREAM, &made).expect("a stream's BWAV");
    assert_eq!(s, content::assets::bwav::Stream { channels: 2, loops: true }, "the game's channels and loop");
}

/// A mod whose content module declares `aliases` (each `(from, to)`), granted `content.add`.
fn alias_mod(disk: &MemDisk, aliases: &[(&str, &str)]) {
    let lines: Vec<String> =
        aliases.iter().map(|(f, t)| format!("alias {{\"from\": \"{f}\", \"to\": \"{t}\"}}")).collect();
    content_mod(disk, "mooki/alias", &lines.join("\n"), "\"content.add\"");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/alias\",\"granted\":[\"content.add\"]}]}");
}

/// One start's content stage and layers: what is served at `rel` (and at `also`), and the stage's folder.
fn alias_start(disk: &Arc<MemDisk>, rom: &DiskRom, run: &mut Declares, rel: &str) -> (Option<Vec<u8>>, PathBuf) {
    let (made, _, out) = alias_start_two(disk, rom, run, rel, rel);
    (made, out)
}

fn alias_start_two(
    disk: &Arc<MemDisk>,
    rom: &DiskRom,
    run: &mut Declares,
    rel: &str,
    also: &str,
) -> (Option<Vec<u8>>, Option<Vec<u8>>, PathBuf) {
    let mut stage = Services::for_tests(Arc::clone(disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(disk, &[]));
    l.scan();
    let made = l.content_stage(&mut stage, run, rom.stage());
    assert_eq!(made, 1, "{:?}", host_sys::fake::log_lines());
    let layers = content::layers::Layers::new();
    l.publish_layers(&layers, Some(rom), None);
    let out = l.rows()[l.row("mooki/alias").unwrap()].content_out.clone().unwrap();
    (served(&layers, disk, rel), served(&layers, disk, also), out)
}

#[test]
fn a_content_alias_serves_the_players_game_file_at_its_path_and_a_missing_one_nowhere() {
    const FROM: &str = "Model/Hero_Demo.Skeleton.bfres.zs";
    const TO: &str = "Model/Hero_Ride.Skeleton.bfres.zs";
    let disk = Arc::new(MemDisk::new());
    alias_mod(&disk, &[(FROM, TO), ("Model/None.bin.zs", "Model/Gone.bin.zs"), ("Made/Upper.ZS", "Made/Lower.zs")]);
    let mut rom = boots_game(&disk);
    rom.game.insert(FROM.to_owned(), b"the game's skeleton".to_vec());
    rom.game.insert("Made/Upper.ZS".to_owned(), b"upper".to_vec());
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let (made, gone, out) = alias_start_two(&disk, &rom, &mut run, TO, "Model/Gone.bin.zs");
    assert_eq!(made.as_deref(), Some(&b"the game's skeleton"[..]), "the player's own game file, at the alias's path");
    assert_eq!(gone, None, "a game file the game lacks is not served");
    let zs = rom.zs.lock().unwrap();
    assert!(zs.contains(&out.join("romfs").join(TO)), "a .zs is written as a zstd frame");
    assert!(zs.contains(&out.join("romfs/Made/Lower.zs")), "in any case: .ZS is one too");
    assert!(disk.get(out.join("romfs/Model/Gone.bin.zs")).is_none(), "a game file the game lacks is not made");
}

#[test]
fn an_asset_patch_of_an_alias_path_applies_onto_the_players_game_file_it_copies() {
    alias_patch_applies("Made/Copy.bin");
    // (the patch's path spelled in another case is the same RomFS path: the same copy, patched)
    alias_patch_applies("made/COPY.bin");
}

/// An alias to `Made/Copy.bin` and its asset patch at `patch_at` (that path in some case), over two starts.
fn alias_patch_applies(patch_at: &str) {
    use crate::services::served::Served as _;
    const FROM: &str = "Made/Source.bin";
    const TO: &str = "Made/Copy.bin";
    let disk = Arc::new(MemDisk::new());
    alias_mod(&disk, &[(FROM, TO)]);
    let mut rom = boots_game(&disk);
    let game: Vec<u8> = (0..4000u32).flat_map(u32::to_le_bytes).collect();
    rom.game.insert(FROM.to_owned(), game.clone());
    let mut edited = game.clone();
    edited[300..304].copy_from_slice(b"NEW!");
    // (the mod ships only its change of the copy, made against the game's file the alias copies)
    disk.put(
        format!("/p/mods/mooki/alias/romfs/{patch_at}{}", content::binpatch::EXTENSION),
        content::binpatch::make(&game, &edited).unwrap(),
    );
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    // (one start: what the merge serves at TO, and what a content module of a mod below reads there)
    let start = |rom: &DiskRom, run: &mut Declares| {
        let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        assert_eq!(l.content_stage(&mut stage, run, rom.stage()), 1);
        let layers = content::layers::Layers::new();
        l.publish_layers(&layers, Some(rom), None);
        let view = super::view::StageView::new(rom.stage(), Arc::clone(&disk) as Arc<dyn Disk>, &l.layer_sources());
        (served(&layers, &disk, TO), view.file(TO).map(|f| f.to_vec()))
    };
    let (made, seen) = start(&rom, &mut run);
    assert_eq!(made.as_deref(), Some(&edited[..]), "the alias's copy, patched");
    assert_eq!(seen, made, "a reader below sees the file the merge serves");
    // (a game update that changes the file: the patch names the old one, so the copy is served as the game has it)
    let mut updated = game.clone();
    updated[0] ^= 1;
    rom.game.insert(FROM.to_owned(), updated.clone());
    let (made, seen) = start(&rom, &mut run);
    assert_eq!(made.as_deref(), Some(&updated[..]), "not applied onto another version");
    assert_eq!(seen, made, "and the reader sees the copy as it is, as the merge serves it");
}

/// A mod whose content module serves `variants/red/<name>` at `to` while its setting `red` (marked `restart`) is on,
/// granted `content.patch` alone.
fn serve_mod(disk: &MemDisk, file: &str, to: &str) {
    disk.put(
        "/p/mods/mooki/serve/mod.toml",
        "id = \"mooki/serve\"\nname = \"s\"\nversion = \"1.0.0\"\napi = \"0.3\"\nruntime = \"js\"\nmultiplayer = \
         \"local\"\ncontent = \"content.js\"\npermissions = [\"content.patch\"]\n[[settings]]\nid = \"red\"\ntype = \
         \"toggle\"\nlabel = \"Red\"\ndefault = false\nrestart = true\n",
    );
    disk.put("/p/mods/mooki/serve/content.js", format!("on red serve {{\"file\": \"{file}\", \"to\": \"{to}\"}}"));
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/serve\",\"granted\":[\"content.patch\"]}]}");
}

/// One start of [`serve_mod`]'s with its setting `red` so: the layers published, and the loader.
fn serve_start(
    disk: &Arc<MemDisk>,
    rom: &DiskRom,
    red: bool,
    sizes: Option<(&dyn content::restbl::SizeHost, &Path)>,
) -> (content::layers::Layers, Loader) {
    let mut stage = Services::new(crate::services::ServicesConfig {
        setting_switch: Box::new(move |id, key| {
            (id == "mooki/serve" && key == "red").then(|| if red { "1" } else { "0" }.to_owned())
        }),
        ..Services::config_for_tests(Arc::clone(disk) as Arc<dyn Disk>)
    });
    let mut run = Declares { disk: Arc::clone(disk), ran: Vec::new() };
    let mut l = Loader::new(config(disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1, "{:?}", host_sys::fake::log_lines());
    let layers = content::layers::Layers::new();
    l.publish_layers(&layers, Some(rom), sizes);
    (layers, l)
}

/// The log's lines that say a `serve` has no effect.
fn serves_without_effect() -> Vec<String> {
    let said = host_sys::fake::log_lines();
    said.into_iter().map(|(_, t)| t).filter(|t| t.contains("serve() at") && t.contains("has no effect")).collect()
}

#[test]
fn a_content_serve_serves_the_mods_own_file_while_its_setting_is_on() {
    const TO: &str = "UI/Tex/Icon/Made_Sword.bntx.zs";
    const FILE: &str = "/p/mods/mooki/serve/variants/red/Sword.bntx.zs";
    let disk = Arc::new(MemDisk::new());
    serve_mod(&disk, "variants/red/Sword.bntx.zs", TO);
    disk.put(FILE, "the red icon");
    let rom = boots_game(&disk);
    let at = |red: bool| served(&serve_start(&disk, &rom, red, None).0, &disk, TO);
    assert_eq!(at(false), None, "off: the game's own file, and nothing of variants/ is served by itself");
    assert_eq!(at(true).as_deref(), Some(&b"the red icon"[..]), "on: the mod's file, byte for byte");
    assert!(!rom.zs.lock().unwrap().iter().any(|p| p.ends_with(TO)), "a .zs is not packed a second time");
    assert_eq!(at(false), None, "off again: the game's own");
    disk.put(FILE, "a redder, larger icon");
    assert_eq!(at(true).as_deref(), Some(&b"a redder, larger icon"[..]), "the file changed is served as it is now");
    assert_eq!(serves_without_effect(), [""; 0]);
}

#[test]
fn a_content_serve_of_a_file_not_there_serves_nothing_until_it_is() {
    const TO: &str = "Made/Copy.bin";
    let disk = Arc::new(MemDisk::new());
    serve_mod(&disk, "variants/red/a.bin", TO);
    let rom = boots_game(&disk);
    assert_eq!(served(&serve_start(&disk, &rom, true, None).0, &disk, TO), None);
    let said = host_sys::fake::log_lines();
    assert!(said.iter().any(|(_, t)| t.contains("variants/red/a.bin cannot be read")), "{said:?}");
    disk.put("/p/mods/mooki/serve/variants/red/a.bin", "red");
    assert_eq!(served(&serve_start(&disk, &rom, true, None).0, &disk, TO).as_deref(), Some(&b"red"[..]));
}

/// The mod's own `romfs/` is over what its content module serves, in any case of the path: said in the log, and only
/// while the setting asks for the file.
#[test]
fn a_file_of_the_mods_romfs_is_served_over_a_content_serve_and_the_log_says_so() {
    for (own, says) in
        [("romfs/made/COPY.bin", true), ("romfslite/Made/Copy.bin", true), ("romfs/Made/Other.bin", false)]
    {
        let disk = Arc::new(MemDisk::new());
        serve_mod(&disk, "variants/red/a.bin", "Made/Copy.bin");
        disk.put("/p/mods/mooki/serve/variants/red/a.bin", "red");
        disk.put(format!("/p/mods/mooki/serve/{own}"), "always");
        let rom = boots_game(&disk);
        let before = serves_without_effect().len();
        serve_start(&disk, &rom, false, None);
        assert_eq!(serves_without_effect().len(), before, "{own}: not served, nothing to say");
        let (layers, _) = serve_start(&disk, &rom, true, None);
        let want = if says { "always" } else { "red" };
        assert_eq!(served(&layers, &disk, "Made/Copy.bin").as_deref(), Some(want.as_bytes()), "{own}");
        let said = serves_without_effect();
        assert_eq!(said.len() - before, usize::from(says), "{own}: {said:?}");
        assert!(!says || said.last().is_some_and(|t| t.contains(own)), "{own}: named as it is on the disk: {said:?}");
    }
}

/// A disk that keeps which folders are listed.
struct Lists {
    mem: Arc<MemDisk>,
    seen: Mutex<Vec<PathBuf>>,
}

impl Disk for Lists {
    fn read(&self, path: &Path, limit: usize) -> Result<Vec<u8>, DiskError> {
        self.mem.read(path, limit)
    }
    fn read_inside(&self, root: &Path, rel: &str, limit: usize) -> Result<Vec<u8>, DiskError> {
        self.mem.read_inside(root, rel, limit)
    }
    fn list(&self, dir: &Path) -> Option<Vec<Entry>> {
        self.seen.lock().unwrap().push(dir.to_path_buf());
        self.mem.list(dir)
    }
    fn kind(&self, path: &Path) -> Option<EntryKind> {
        self.mem.kind(path)
    }
    fn meta(&self, path: &Path) -> Option<(u64, u64)> {
        self.mem.meta(path)
    }
    fn write_atomic(&self, path: &Path, data: &[u8]) -> bool {
        self.mem.write_atomic(path, data)
    }
    fn write_in_place(&self, path: &Path, data: &[u8]) -> bool {
        self.mem.write_in_place(path, data)
    }
    fn rename(&self, from: &Path, to: &Path) -> bool {
        self.mem.rename(from, to)
    }
    fn link(&self, from: &Path, to: &Path) -> bool {
        self.mem.link(from, to)
    }
    fn remove_file(&self, path: &Path) -> bool {
        self.mem.remove_file(path)
    }
    fn remove_dir(&self, path: &Path) -> bool {
        self.mem.remove_dir(path)
    }
    fn sync_dir(&self, path: &Path) {
        self.mem.sync_dir(path);
    }
    fn make_dirs(&self, path: &Path) -> bool {
        self.mem.make_dirs(path)
    }
    fn edit_lock(&self, profile: &Path) -> Option<EditLock> {
        self.mem.edit_lock(profile)
    }
    fn file_lock(&self, path: &Path, alone: bool) -> Locking {
        self.mem.file_lock(path, alone)
    }
}

/// Looking for the mod's own files under what it serves lists a folder of its `romfs/` once a start, however many files
/// it serves there, on a start that runs the module and on one that keeps its plan.
#[test]
fn many_content_serves_list_a_folder_of_the_mods_romfs_once() {
    const ICONS: &str = "/p/mods/mooki/serve/romfs/UI/Tex/Icon";
    let starts = |serves: usize| {
        let mem = Arc::new(MemDisk::new());
        serve_mod(&mem, "variants/red/0.bin", "UI/Tex/Icon/Red0.bin");
        let lines = (0..serves).map(|n| {
            mem.put(format!("/p/mods/mooki/serve/variants/red/{n}.bin"), "red");
            mem.put(format!("{ICONS}/Always{n}.bin"), "always");
            format!("serve {{\"file\": \"variants/red/{n}.bin\", \"to\": \"UI/Tex/Icon/Red{n}.bin\"}}\n")
        });
        let lines: String = lines.collect();
        mem.put("/p/mods/mooki/serve/content.js", lines);
        let rom = boots_game(&mem);
        [(); 2].map(|()| {
            let disk = Arc::new(Lists { mem: Arc::clone(&mem), seen: Mutex::default() });
            let mut run = Declares { disk: Arc::clone(&mem), ran: Vec::new() };
            let mut l = Loader::new(config(&mem, &[]));
            l.cfg.disk = Arc::clone(&disk) as Arc<dyn Disk>;
            l.scan();
            assert_eq!(
                l.content_stage(&mut Services::for_tests(Arc::clone(&mem) as Arc<dyn Disk>), &mut run, rom.stage()),
                1
            );
            let seen = disk.seen.lock().unwrap();
            seen.iter().filter(|d| d.as_path() == Path::new(ICONS)).count()
        })
    };
    let one = starts(1);
    assert!(one.iter().all(|&n| n > 0), "the folder is looked in: {one:?}");
    assert_eq!(starts(30), one, "30 files served there: no more than for one");
}

/// A served file larger than the game's gets its room in the resource size table, as one of `romfs/` does (without, the
/// game never loads it).
#[test]
fn the_size_table_has_room_for_a_content_serve() {
    let disk = Arc::new(MemDisk::new());
    serve_mod(&disk, "variants/red/big.ainb", HOLD_GRAPH);
    disk.put("/p/mods/mooki/serve/variants/red/big.ainb", vec![7u8; 100_000]);
    assert!(disk.make_dirs(Path::new("/g/modcache")));
    let sizes = HoldSizes { rom: hold_game(&disk), full: false };
    let raised = |red: bool| {
        let host = Some((&sizes as &dyn content::restbl::SizeHost, Path::new("/g/modcache")));
        serve_start(&disk, &sizes.rom, red, host).1.start_sizes.flatten()
    };
    assert_eq!(raised(false), None, "the game's own table");
    let table = raised(true).expect("a table with the file's size");
    let entry = u32::from_le_bytes(table[table.len() - 4..].try_into().unwrap());
    assert!(entry > 100_000, "the entry holds the file: {entry}");
}

/// An alias of a file the build rewords for the PC (a text archive) copies the reworded file the player's game serves,
/// so its asset patch is made against that copy: one made against the game's original (what `mod asset extract` gives)
/// is refused by its hash, and the copy served as it is.
#[test]
fn an_alias_of_a_reworded_file_is_patched_against_the_copy_it_makes() {
    use crate::services::served::Served as _;
    const FROM: &str = "Mals/Text.Product.sarc.zs";
    const TO: &str = "Mals/Mine.Product.sarc.zs";
    let original: Vec<u8> = (0..4000u32).flat_map(u32::to_le_bytes).collect();
    let mut reworded = original.clone();
    reworded[8..12].copy_from_slice(b"PC!!");
    let edit = |base: &[u8]| {
        let mut e = base.to_vec();
        e[300..304].copy_from_slice(b"NEW!");
        e
    };
    for (base, applies) in [(&original, false), (&reworded, true)] {
        let disk = Arc::new(MemDisk::new());
        alias_mod(&disk, &[(FROM, TO)]);
        let mut rom = boots_game(&disk);
        rom.game.insert(FROM.to_owned(), original.clone());
        rom.reworded.insert(FROM.to_owned(), reworded.clone());
        let patch = content::binpatch::make(base, &edit(base)).unwrap();
        disk.put(format!("/p/mods/mooki/alias/romfs/{TO}{}", content::binpatch::EXTENSION), patch);
        let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
        let layers = content::layers::Layers::new();
        l.publish_layers(&layers, Some(&rom), None);
        let view = super::view::StageView::new(rom.stage(), Arc::clone(&disk) as Arc<dyn Disk>, &l.layer_sources());
        let want = if applies { edit(&reworded) } else { reworded.clone() };
        assert_eq!(served(&layers, &disk, TO), Some(want.clone()), "made against the copy: {applies}");
        assert_eq!(view.file(TO).map(|f| f.to_vec()), Some(want), "the reader sees what the merge serves");
    }
}

/// One mod's asset patches, whole files and typed patches over a game, by path in its folder: what the merge serves at
/// each of `paths`, which must be what a content module below reads there, finds there and sees listed.
fn assets_served(game: &[(&str, &[u8])], files: &[(&str, Vec<u8>)], paths: &[&str]) -> Vec<Option<Vec<u8>>> {
    use crate::services::served::Served as _;
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "maps");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"local/maps\",\"on\":true}]}");
    for (path, data) in files {
        disk.put(format!("/p/mods/maps/{path}"), data.clone());
    }
    let mut rom = boots_game(&disk);
    rom.game.extend(game.iter().map(|(k, v)| ((*k).to_owned(), v.to_vec())));
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let layers = content::layers::Layers::new();
    l.publish_layers(&layers, Some(&rom), None);
    let sources = l.layer_sources();
    assert_eq!(sources.len(), 1);
    let merged: Vec<Option<Vec<u8>>> =
        paths.iter().map(|p| served(&layers, &disk, p).or_else(|| content::merge::Rom::game(&rom, p))).collect();
    // (each looked at by a view of its own, in the order given and from the last: what was asked before tells nothing;
    // and by views that keep the last file made alone, so that the others are made again)
    let forward: Vec<usize> = (0..paths.len()).collect();
    let back: Vec<usize> = forward.iter().rev().copied().collect();
    for (order, keep) in [(&forward, usize::MAX), (&back, usize::MAX), (&forward, 0), (&back, 0)] {
        let view =
            || super::view::StageView::new(rom.stage(), Arc::clone(&disk) as Arc<dyn Disk>, &sources).keeping(keep);
        let one = view();
        for &i in order {
            let (p, want) = (paths[i], &merged[i]);
            let (dir, name) = p.rsplit_once('/').unwrap();
            assert_eq!(view().exists(p), want.is_some(), "{p}: whether it is there");
            assert_eq!(one.exists(p), want.is_some(), "{p}: whether it is there, after others");
            assert_eq!(&one.file(p).map(|f| f.to_vec()), want, "{p}");
            let listed = view().folder(dir).unwrap_or_default();
            assert_eq!(listed.iter().any(|(n, _)| n == name), want.is_some(), "{p} in {listed:?}");
            assert!(!listed.iter().any(|(n, _)| n.ends_with(".lspatch")), "{listed:?}");
        }
    }
    merged
}

#[test]
fn a_reader_below_sees_the_files_asset_patches_of_several_sources_make() {
    use content::binpatch::{Given, Kind, make, make_from};
    let game = |path, data| Given { kind: Kind::Game, path, data };
    let mine = |path, data| Given { kind: Kind::Mine, path, data };
    let a: Vec<u8> = (0..3000u32).flat_map(u32::to_le_bytes).collect();
    let b: Vec<u8> = (7000..9000u32).flat_map(u32::to_le_bytes).collect();
    let both = [&a[..5000], b"its own", &b[1000..]].concat();
    let next = [b"more".as_slice(), &both].concat();
    let edited = [b"edit".as_slice(), &a].concat();
    let files: &[(&str, &[u8])] = &[("Made/A.bin.zs", &a), ("Made/B.bin", &b)];
    let first = make_from(&[game("made/a.BIN.zs", &a), game("Made/B.bin", &b)], &both).unwrap();
    let second = make_from(&[mine("made/BOTH.bin", &both)], &next).unwrap();
    let paths = ["Made/Next.bin.zs", "Made/Both.bin", "Made/A.bin.zs"];

    let all = [
        ("romfs/Made/Both.bin.lspatch", first.clone()),
        ("romfs/Made/Next.bin.zs.lspatch", second.clone()),
        ("romfs/Made/A.bin.zs.lspatch", make(&a, &edited).unwrap()),
    ];
    assert_eq!(assets_served(files, &all, &paths), [Some(next.clone()), Some(both.clone()), Some(edited)]);
    // (the source not there, another file, a whole file, and one made of itself: neither is made, for either)
    assert_eq!(assets_served(files, &all[1..2], &paths), [None, None, Some(a.clone())]);
    let changed: Vec<u8> = b.iter().map(|x| x ^ 1).collect();
    let updated: &[(&str, &[u8])] = &[("Made/A.bin.zs", &a), ("Made/B.bin", &changed)];
    assert_eq!(assets_served(updated, &all[..2], &paths), [None, None, Some(a.clone())]);
    let whole = [all[0].clone(), all[1].clone(), ("romfs/Made/Both.bin", both.clone())];
    assert_eq!(assets_served(files, &whole, &paths), [None, Some(both.clone()), Some(a.clone())]);
    let round = [("romfs/Made/Both.bin.lspatch", make_from(&[mine("Made/Next.bin.zs", &next)], &both).unwrap())];
    let round = [round[0].clone(), all[1].clone()];
    assert_eq!(assets_served(files, &round, &paths), [None, None, Some(a.clone())]);
    // (one made of two files the same mod makes, the one of them made of the other: where only the last file made is
    // kept, each is made again)
    let last = [&next[..], &both[..2000]].concat();
    let third = make_from(&[mine("Made/Both.bin", &both), mine("Made/Next.bin.zs", &next)], &last).unwrap();
    let chain = [all[0].clone(), all[1].clone(), ("romfs/Made/Last.bin.lspatch", third)];
    let served = assets_served(files, &chain, &["Made/Last.bin", "Made/Both.bin", "Made/Next.bin.zs"]);
    assert_eq!(served, [Some(last), Some(both.clone()), Some(next.clone())]);
    // (in a folder named as an archive, whose files are the archive's members: no patch, and no source)
    let member = [
        ("romfs/Made/X.zs/Both.bin.lspatch", first),
        ("romfs/Made/Next.bin.zs.lspatch", make_from(&[mine("Made/X.zs/Both.bin", &both)], &next).unwrap()),
    ];
    assert_eq!(assets_served(files, &member, &["Made/X.zs/Both.bin", "Made/Next.bin.zs"]), [None, None]);
    // (a patch of the game's file where the game has none, as before: no file)
    let bare = [("romfs/Made/Both.bin.lspatch", make(&a, &both).unwrap())];
    assert_eq!(assets_served(files, &bare, &paths), [None, None, Some(a)]);
}

#[test]
fn typed_patches_and_asset_patches_of_several_sources_make_files_of_each_other_as_merged() {
    use content::binpatch::{Given, Kind, make_from};
    let doc = |life: i32| {
        let mut d = content::byml::Dict::default();
        d.insert("Life", content::byml::Node::Int(life));
        content::byml::Document { big_endian: false, version: 7, root: Some(content::byml::Node::Dict(d)) }
            .write()
            .unwrap()
    };
    let (a, b) = (doc(1), vec![9u8; 64]);
    let new = doc(5);
    let from = [
        Given { kind: Kind::Game, path: "Data/A.byml", data: &a },
        Given { kind: Kind::Game, path: "Data/B.bin", data: &b },
    ];
    let made = make_from(&from, &new).unwrap();
    let patch = |target: &str, from: &str, life: i32| {
        let ops = format!(r#"[{{"op": "set", "path": "Life", "value": {life}}}]"#);
        format!(r#"{{"target": "{target}", "from": "{from}", "ops": {ops}}}"#).into_bytes()
    };
    let game: &[(&str, &[u8])] = &[("Data/A.byml", &a), ("Data/B.bin", &b)];
    let paths = ["Data/New.byml", "Data/After.byml"];
    // (a typed patch changes the file made, though it names another to make it from; and makes one from it)
    let files = [
        ("romfs/Data/New.byml.lspatch", made.clone()),
        ("patches/a.json", patch("Data/New.byml", "Data/A.byml", 6)),
        ("patches/b.json", patch("Data/After.byml", "Data/New.byml", 7)),
    ];
    assert_eq!(assets_served(game, &files, &paths), [Some(doc(6)), Some(doc(7))]);
    // (the asset patch refused: the typed patch makes the file)
    let other = doc(3);
    let updated: &[(&str, &[u8])] = &[("Data/A.byml", &other), ("Data/B.bin", &b)];
    assert_eq!(assets_served(updated, &files, &paths), [Some(doc(6)), Some(doc(7))]);
}

/// A content module's kept plan is run again when a file its read was made from changes, however far down the chain.
#[test]
fn a_change_of_a_source_changes_what_a_reader_below_is_keyed_by() {
    use content::binpatch::{Given, Kind, make_from};
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "maps");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"local/maps\",\"on\":true}]}");
    let mut rom = boots_game(&disk);
    let a = vec![5u8; 300];
    rom.game.insert("Made/A.bin".into(), a.clone());
    let mut before = (Kind::Game, "Made/A.bin".to_owned(), a);
    for i in 0..3 {
        let next = [before.2.clone(), vec![i; 40]].concat();
        let p = make_from(&[Given { kind: before.0, path: &before.1, data: &before.2 }], &next).unwrap();
        disk.put(format!("/p/mods/maps/romfs/Made/{i}.bin.lspatch"), p);
        before = (Kind::Mine, format!("Made/{i}.bin"), next);
    }
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let sources = l.layer_sources();
    let key = |rom: &DiskRom| {
        super::view::StageView::new(rom.stage(), Arc::clone(&disk) as Arc<dyn Disk>, &sources).identity("Made/2.bin")
    };
    let first = key(&rom);
    assert_eq!(key(&rom), first);
    let kept = disk.get("/p/mods/maps/romfs/Made/0.bin.lspatch").unwrap();
    disk.put("/p/mods/maps/romfs/Made/0.bin.lspatch", kept[..kept.len() - 1].to_vec());
    let damaged = key(&rom);
    assert_ne!(damaged, first, "the first patch of the chain");
    disk.put("/p/mods/maps/romfs/Made/0.bin.lspatch", kept);
    assert_eq!(key(&rom), first);
    disk.put("/p/mods/maps/romfs/Made/1.bin", "whole");
    assert_ne!(key(&rom), first, "a source shipped whole");
    let mut updated = rom.clone();
    updated.game.insert("Made/A.bin".into(), vec![5u8; 301]);
    assert_ne!(key(&updated), key(&rom), "the game's file");
}

/// A new map's placement file served by an alias and changed by an asset patch is a map file to a placement read, the
/// patch applied or not: the alias's copy is served either way.
#[test]
fn a_patched_alias_of_a_placement_file_is_found_as_the_maps() {
    const FROM: &str = "Banc/F1/Old_Dynamic.bcett.byml.zs";
    const TO: &str = "Banc/F1/New_Dynamic.bcett.byml.zs";
    let disk = Arc::new(MemDisk::new());
    alias_mod(&disk, &[(FROM, TO)]);
    let mut rom = boots_game(&disk);
    rom.game.insert(FROM.to_owned(), b"x".to_vec());
    // (a patch made against other bytes: not applied)
    disk.put(format!("/p/mods/mooki/alias/romfs/{TO}{}", content::binpatch::EXTENSION), "not a patch of this file");
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
    let view = super::view::StageView::new(rom.stage(), Arc::clone(&disk) as Arc<dyn Disk>, &l.layer_sources());
    let files = crate::services::served::map_files(&view, "New").unwrap();
    assert_eq!(files, [("dynamic", TO.to_owned())]);
}

#[test]
fn a_content_alias_is_made_again_when_the_game_file_changes_or_its_write_failed() {
    const FROM: &str = "Made/Source.bin";
    const TO: &str = "Made/Copy.bin";
    let disk = Arc::new(MemDisk::new());
    alias_mod(&disk, &[(FROM, TO)]);
    let mut rom = boots_game(&disk);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    // (missing, then empty: two keys, the empty file served)
    let (none, out_missing) = alias_start(&disk, &rom, &mut run, TO);
    assert_eq!(none, None);
    rom.game.insert(FROM.to_owned(), Vec::new());
    let (empty, out_empty) = alias_start(&disk, &rom, &mut run, TO);
    assert_ne!(out_missing, out_empty, "a file the game lacks and an empty one are not one key");
    assert_eq!(empty.as_deref(), Some(&b""[..]));
    // (other bytes of the same size: made again)
    rom.game.insert(FROM.to_owned(), b"abc".to_vec());
    let (first, _) = alias_start(&disk, &rom, &mut run, TO);
    rom.game.insert(FROM.to_owned(), b"xyz".to_vec());
    let (second, _) = alias_start(&disk, &rom, &mut run, TO);
    assert_eq!((first.as_deref(), second.as_deref()), (Some(&b"abc"[..]), Some(&b"xyz"[..])));
    // (a write that failed: no plan, so the next start makes it)
    rom.game.insert(FROM.to_owned(), b"new".to_vec());
    *rom.refuse.lock().unwrap() = Some(TO.to_owned());
    let (_, out) = alias_start(&disk, &rom, &mut run, TO);
    assert!(disk.get(out.join("plan.json")).is_none(), "a folder with an alias not made keeps no plan");
    *rom.refuse.lock().unwrap() = None;
    let (again, out2) = alias_start(&disk, &rom, &mut run, TO);
    assert_eq!(out, out2);
    assert_eq!(again.as_deref(), Some(&b"new"[..]), "made at the next start");
    assert!(disk.get(out2.join("plan.json")).is_some());
    // (another run making the same folder holds the file it wrote there: this one's write is refused, the bytes the same;
    // the one kept of it is not there yet)
    disk.remove_file(&out2.join("plan.json"));
    let kept = String::from_utf8(disk.get(out2.join("made.txt")).unwrap()).unwrap();
    assert!(disk.remove_file(&out2.with_file_name("made").join(&kept)), "{kept}");
    *rom.refuse.lock().unwrap() = Some(TO.to_owned());
    assert_eq!(alias_start(&disk, &rom, &mut run, TO), (Some(b"new".to_vec()), out2.clone()));
    assert!(disk.get(out2.join("plan.json")).is_some(), "whole: the other run's file is this one's");
    // (every file of the folder has the writer two runs may share a folder with, its plan too)
    disk.remove_file(&out2.join("plan.json"));
    *rom.refuse.lock().unwrap() = Some("plan.json".to_owned());
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 0, "its plan refused, and none there");
}

#[test]
fn a_kept_plan_is_not_used_once_a_grant_its_declarations_need_is_taken_back() {
    let disk = Arc::new(MemDisk::new());
    disk.put(
        "/p/mods/mooki/alias/mod.toml",
        "id = \"mooki/alias\"\nname = \"a\"\nversion = \"1.0.0\"\napi = \"0.3\"\nruntime = \"js\"\nmultiplayer = \
         \"all\"\ncontent = \"content.js\"\npermissions = [\"content.patch\"]\noptionalPermissions = [\"content.add\"]\n",
    );
    disk.put("/p/mods/mooki/alias/content.js", "alias {\"from\": \"Made/A.bin\", \"to\": \"Made/B.bin\"}");
    let grant =
        |g: &str| disk.put("/p/profile.json", format!("{{\"mods\":[{{\"id\":\"mooki/alias\",\"granted\":[{g}]}}]}}"));
    let mut rom = boots_game(&disk);
    rom.game.insert("Made/A.bin".to_owned(), b"a".to_vec());
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let start = |run: &mut Declares| {
        let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        l.content_stage(&mut stage, run, rom.stage());
    };
    grant("\"content.patch\", \"content.add\"");
    start(&mut run);
    start(&mut run);
    assert_eq!(run.ran.len(), 1, "the kept plan is used while the grants are the same");
    grant("\"content.patch\"");
    start(&mut run);
    assert_eq!(run.ran.len(), 2, "content.add taken back: the module runs again, its alias refused");
}

#[test]
fn a_content_module_reads_the_other_mods_settings_its_reads_names_and_its_plan_follows_them() {
    let disk = Arc::new(MemDisk::new());
    disk.put(
        "/p/mods/mooki/events/mod.toml",
        "id = \"mooki/events\"\nname = \"e\"\nversion = \"1.0.0\"\napi = \"0.3\"\nruntime = \"js\"\nmultiplayer = \
         \"all\"\nentry = \"main.js\"\n[[settings]]\nid = \"live\"\ntype = \"toggle\"\nlabel = \"Live\"\ndefault = false\n",
    );
    disk.put("/p/mods/mooki/events/main.js", "");
    disk.put(
        "/p/mods/mooki/snow/mod.toml",
        "id = \"mooki/snow\"\nname = \"s\"\nversion = \"1.0.0\"\napi = \"0.3\"\nruntime = \"js\"\nmultiplayer = \
         \"all\"\ncontent = \"content.js\"\npermissions = [\"content.patch\", \"settings.read\"]\nreads = [\"mooki/events:live\"]\n",
    );
    disk.put("/p/mods/mooki/snow/content.js", "setting \"mooki/events:live\"");
    let list = |events: bool| {
        disk.put(
            "/p/profile.json",
            format!(
                "{{\"mods\":[{{\"id\":\"mooki/snow\",\"granted\":[\"content.patch\",\"settings.read\"]}},\
                 {{\"id\":\"mooki/events\",\"on\":{events}}}]}}"
            ),
        );
    };
    let rom = boots_game(&disk);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut start = |live: &'static str| {
        let mut stage = Services::new(crate::services::ServicesConfig {
            setting_switch: Box::new(move |id, key| (id == "mooki/events" && key == "live").then(|| live.to_owned())),
            ..Services::config_for_tests(Arc::clone(&disk) as Arc<dyn Disk>)
        });
        run.ran.clear();
        let mut l = Loader::new(config(&disk, &[]));
        l.content_stage(&mut stage, &mut run, rom.stage());
        run.ran.clone()
    };
    list(true);
    assert_eq!(start("0"), ["mooki/snow", "setting false"]);
    assert_eq!(start("1"), ["mooki/snow", "setting true"], "the plan made while it was off is not used");
    assert!(start("1").is_empty(), "the kept plan is used while it stays");
    list(false);
    assert_eq!(start("1"), ["mooki/snow", "setting null"], "a mod switched off has no settings to read");
}

#[test]
fn the_plan_is_kept_and_a_start_with_the_same_files_runs_no_module() {
    let disk = Arc::new(MemDisk::new());
    content_mod(&disk, "mooki/boots", "item {\"id\": \"boots\", \"from\": \"Item_Boots_Iron\"}", "\"content.add\"");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/boots\",\"granted\":[\"content.add\"]}]}");
    let rom = boots_game(&disk);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let start = |run: &mut Declares| {
        let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut l = Loader::new(config(&disk, &[]));
        assert_eq!(l.content_stage(&mut stage, run, rom.stage()), 1);
        let out = l.rows()[l.row("mooki/boots").unwrap()].content_out.clone().unwrap();
        (stage.content_resolve(&ModId::new("mooki/boots"), ":boots"), out)
    };
    let (first, out) = start(&mut run);
    let plan = disk.get(out.join("plan.json")).expect("the outputs end with the plan");
    let (again, out2) = start(&mut run);
    assert_eq!(run.ran.len(), 1, "the kept plan is used: the module is not run again");
    assert_eq!(first, again, "a kept plan's names resolve as the module's own");
    assert_eq!(out, out2);
    assert_eq!(disk.get(out2.join("plan.json")), Some(plan));
    // (a changed module runs again)
    disk.put("/p/mods/mooki/boots/content.js", "item {\"id\": \"shoes\", \"from\": \"Item_Boots_Iron\"}");
    start(&mut run);
    assert_eq!(run.ran.len(), 2);
}

/// Longshot or the game updated, the mod the same: the module may declare otherwise there (it asks `has()`, compares
/// the `version`, or a read answers more), so a plan another Longshot or game build made is not used (issue 4444), and
/// the new one takes its place. The Longshot before is one whose `content.item.lateName` is taken away.
#[test]
fn a_kept_plan_is_not_used_by_another_longshot_or_game_build() {
    const FEATURE: &str = "content.item.lateName";
    host_sys::fake::reset();
    let disk = Arc::new(MemDisk::new());
    content_mod(
        &disk,
        "mooki/boots",
        &format!("if {FEATURE} item {{\"id\": \"boots\", \"from\": \"Item_Boots_Iron\"}}"),
        "\"content.add\"",
    );
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/boots\",\"granted\":[\"content.add\"]}]}");
    let rom = boots_game(&disk);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    // (whether the module's item is declared after a start of the Longshot `longshot`, without the features `lacks`, on
    // the game build `build`)
    let start = |run: &mut Declares, longshot: &str, build: &str, lacks: &[&str]| {
        host_sys::fake::set_build(longshot, build);
        let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        stage.set_removed_features(lacks.iter().map(|f| (*f).to_owned()).collect());
        let mut l = Loader::new(config(&disk, &[]));
        assert_eq!(l.content_stage(&mut stage, run, rom.stage()), 1);
        stage.content_resolve(&ModId::new("mooki/boots"), ":boots").is_some()
    };
    let (old, new) = ("v1.0.0 (source aaaa)", "v1.1.0 (source bbbb)");
    assert!(!start(&mut run, old, "b1", &[FEATURE]), "has() is false: nothing declared");
    assert!(!start(&mut run, old, "b1", &[FEATURE]));
    assert_eq!(run.ran.len(), 1, "the same Longshot: the kept plan is used");
    assert!(start(&mut run, new, "b1", &[]), "updated, the feature there: the module runs again, its item declared");
    assert_eq!(run.ran.len(), 2);
    assert!(start(&mut run, new, "b1", &[]));
    assert_eq!(run.ran.len(), 2, "and its plan is kept from then on");
    start(&mut run, new, "b2", &[]);
    assert_eq!(run.ran.len(), 3, "another game build: the module runs again");
    start(&mut run, "v1.1.0 (source cccc)", "b2", &[]);
    assert_eq!(run.ran.len(), 4, "the release's name the same, its source another: the module runs again");
    assert!(!start(&mut run, old, "b1", &[FEATURE]), "back on the Longshot before: never the plan of the one after");
    assert_eq!(run.ran.len(), 5);
    let plans = disk.list(Path::new("/g/modcache/content/plans")).unwrap();
    assert_eq!(plans.len(), 1, "an update leaves no old plan behind");
    host_sys::fake::reset();
}

/// A module that ran on the Longshot before and fails on this one: its content is not added, its old plan is not used
/// in silence, and the player is told: in its row, and in the count of the start's notice.
#[test]
fn a_module_that_fails_on_another_longshot_is_told_to_the_player() {
    const FEATURE: &str = "content.item.lateName";
    host_sys::fake::reset();
    let main = MainThread::for_tests();
    let disk = Arc::new(MemDisk::new());
    content_mod(
        &disk,
        "mooki/boots",
        &format!("if {FEATURE} throw it broke\nitem {{\"id\": \"boots\", \"from\": \"Item_Boots_Iron\"}}"),
        "\"content.add\"",
    );
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/boots\",\"granted\":[\"content.add\"]}]}");
    let rom = boots_game(&disk);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    // (after a start of the Longshot `longshot`, the entry of the mod `fail` throwing: whether the module's item is
    // there, what its row says, whether the list says Not loaded, and the notice's count)
    let start = |run: &mut Declares, longshot: &str, lacks: &[&str], fail: Option<&str>| {
        host_sys::fake::set_build(longshot, "b1");
        let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        services.set_removed_features(lacks.iter().map(|f| (*f).to_owned()).collect());
        let mut l = Loader::new(config(&disk, &[]));
        l.content_stage(&mut services, run, rom.stage());
        let there = services.content_resolve(&ModId::new("mooki/boots"), ":boots").is_some();
        l.start(&main, &mut services);
        let mut s = Scripts { fail: fail.map(str::to_owned), ..Scripts::default() };
        for _ in 0..3 {
            l.frame(&main, &mut services, &mut s);
        }
        let snap = l.tab().snapshot(false);
        let row = snap.rows.iter().find(|r| r.id == "mooki/boots").unwrap();
        let not_loaded = row.page.as_ref().unwrap().status == tab::PageStatus::NotLoaded;
        (there, row.note.clone(), not_loaded, snap.startup_failed)
    };
    let (there, note, not_loaded, failed) = start(&mut run, "v1.0.0", &[FEATURE], None);
    assert!(there && !not_loaded && !note.contains("not added"), "{note}");
    assert_eq!(failed, Some(0));
    let (there, note, not_loaded, failed) = start(&mut run, "v1.1.0", &[], None);
    assert!(!there, "the plan of the Longshot before is not used");
    assert!(not_loaded, "the list says so where the notice sends the player");
    assert!(
        note.contains("not added") && note.contains("it broke") && note.contains("tell the mod's author"),
        "{note}"
    );
    assert_eq!(failed, Some(1), "counted in the notice as play begins");
    // (with an entry script: one that runs, then one that throws too)
    let toml = disk.text("/p/mods/mooki/boots/mod.toml").unwrap();
    disk.put("/p/mods/mooki/boots/mod.toml", format!("entry = \"main.js\"\n{toml}"));
    disk.put("/p/mods/mooki/boots/main.js", "");
    let (_, note, not_loaded, failed) = start(&mut run, "v1.1.0", &[], None);
    assert!(note.starts_with("Running.") && note.contains("it broke") && not_loaded, "{note}");
    assert_eq!(failed, Some(1));
    let (_, note, _, failed) = start(&mut run, "v1.1.0", &[], Some("mooki/boots"));
    assert!(note.contains("Did not start") && note.contains("it broke"), "both reasons: {note}");
    assert_eq!(failed, Some(1), "counted once");
    host_sys::fake::reset();
}

/// A content module's error of any length, its entry's before it too: the player still reads that it failed and whom to
/// tell, in the bytes the Mods tab's page and its help may hold (a Text over its cap throws in the tab itself).
#[test]
fn a_content_modules_long_error_is_cut_in_the_mods_tab() {
    let main = MainThread::for_tests();
    let disk = Arc::new(MemDisk::new());
    // (two bytes a character: 400 less the three of the "…" falls inside one)
    let long = "é".repeat(3000);
    content_mod(&disk, "a/fails", &format!("throw {long}"), "\"content.add\"");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/fails\",\"granted\":[\"content.add\"]}]}");
    let rom = boots_game(&disk);
    let check = |starts: &str| {
        let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
        let mut l = Loader::new(config(&disk, &[]));
        assert_eq!(l.content_stage(&mut services, &mut run, rom.stage()), 0);
        l.start(&main, &mut services);
        let mut s = Scripts { fail: Some("a/fails".into()), fail_why: Some(long.clone()), ..Scripts::default() };
        for _ in 0..3 {
            l.frame(&main, &mut services, &mut s);
        }
        let row = tab::row_of(&l, l.row("a/fails").unwrap(), Some(&services));
        for text in [&row.page.as_ref().unwrap().state, &row.note] {
            assert!(text.len() < game_ui::caps::HELP_BYTES, "{starts} {} bytes", text.len());
            assert!(text.starts_with(starts) && text.contains("module failed (éé"), "{text}");
            assert!(text.ends_with("Please tell the mod's author."), "{text}");
        }
    };
    check("On.");
    let toml = disk.text("/p/mods/a/fails/mod.toml").unwrap();
    disk.put("/p/mods/a/fails/mod.toml", format!("entry = \"main.js\"\n{toml}"));
    disk.put("/p/mods/a/fails/main.js", "");
    check("Did not start: éé");
}

/// content's notes: a copy of a character whose Animation component lists no files has no way of standing; the note
/// is written beside the outputs as they are made, and a start that finds them made keeps it.
#[test]
fn a_contents_notes_are_written_as_it_is_made_and_kept_with_it() {
    use content::byml::{Dict, Document, Node};
    const WALKER: &str = "Npc_Walker";
    let byml = |root: Node| Document { big_endian: false, version: 7, root: Some(root) }.write().unwrap();
    let anim = format!("Component/Animation/{WALKER}.engine__component__AnimationParam.bgyml");
    let schedule = format!("Component/AISchedule/{WALKER}.bgyml");
    let mut comps = Dict::new();
    comps.insert("AnimationRef", Node::string(&format!("?{anim}")));
    comps.insert("AIScheduleRef", Node::string(&format!("?{schedule}")));
    let mut param = Dict::new();
    param.insert("Components", Node::Dict(comps));
    let mut list = Dict::new();
    list.insert("AnimationResources", Node::Array(Vec::new()));
    let mut day = Dict::new();
    day.insert("ActionSchedule", Node::Array(Vec::new()));
    let mut days = Dict::new();
    days.insert("DefaultSchedule", Node::Dict(day));
    let pack = content::sarc::build(&[
        (&format!("Actor/{WALKER}.engine__actor__ActorParam.bgyml"), &byml(Node::Dict(param))),
        (&anim, &byml(Node::Dict(list))),
        (&schedule, &byml(Node::Dict(days))),
    ])
    .unwrap();
    let disk = Arc::new(MemDisk::new());
    content_mod(
        &disk,
        "mooki/walker",
        &format!("actor {{\"id\": \"Copy\", \"from\": \"{WALKER}\"}}"),
        "\"content.add\"",
    );
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/walker\",\"granted\":[\"content.add\"]}]}");
    let mut game = std::collections::BTreeMap::new();
    game.insert(ACTOR_INFO.to_owned(), table(&[WALKER]));
    game.insert(format!("Pack/Actor/{WALKER}.pack.zs"), pack);
    let rom = DiskRom { disk: Arc::clone(&disk), game, ..Default::default() };
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let start = |run: &mut Declares| {
        let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut l = Loader::new(config(&disk, &[]));
        assert_eq!(l.content_stage(&mut stage, run, rom.stage()), 1);
        l.rows()[l.row("mooki/walker").unwrap()].content_out.clone().unwrap()
    };
    let out = start(&mut run);
    let notes = disk.get(out.join("notes.txt")).expect("the notes beside the outputs");
    let notes = String::from_utf8(notes).unwrap();
    assert!(notes.contains("_Copy has no way of standing (its animations have no Def_Wait or Wait clip)"), "{notes}");
    assert!(disk.get(out.join("plan.json")).is_some());
    // (the next start finds them made: the module is not run, and the notes are kept)
    assert_eq!(start(&mut run), out);
    assert_eq!(run.ran.len(), 1);
    assert_eq!(disk.get(out.join("notes.txt")), Some(notes.into_bytes()));
}

/// A library mod (`anchor`) of a campaign: its content module reads the campaign's data, as its entry does, and a
/// change of that data runs the module again (the plan's key holds it).
#[test]
fn a_library_s_content_module_reads_the_campaign_s_data_and_follows_its_changes() {
    let disk = Arc::new(MemDisk::new());
    content_mod(&disk, "mooki/items", "item_from items.json", "\"content.add\"");
    let lib = disk.text("/p/mods/mooki/items/mod.toml").unwrap();
    disk.put("/p/mods/mooki/items/mod.toml", format!("{lib}anchor = \"data\"\n"));
    disk.put("/p/mods/mooki/items/items.json", "{\"id\": \"not-the-campaign-s\", \"from\": \"Item_Boots_Iron\"}");
    disk.put(
        "/p/mods/mooki/story/mod.toml",
        "id = \"mooki/story\"\nname = \"Story\"\nversion = \"1.0.0\"\napi = \"0.3\"\nsaves = \"separate\"\n\
         dependencies = [\"mooki/items\"]\n[campaign]\ntitle = \"Story\"\n",
    );
    disk.put("/p/mods/mooki/story/data/items.json", "{\"id\": \"lantern\", \"from\": \"Item_Boots_Iron\"}");
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"mooki/story\"},{\"id\":\"mooki/items\",\"granted\":[\"content.add\"]}]}",
    );
    let rom = boots_game(&disk);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let start = |run: &mut Declares| {
        let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut l = Loader::new(config(&disk, &[]));
        assert_eq!(l.content_stage(&mut stage, run, rom.stage()), 1, "the library's module runs");
        let id = ModId::new("mooki/items");
        (stage.content_resolve(&id, ":lantern"), stage.content_resolve(&id, ":torch"))
    };
    let (lantern, _) = start(&mut run);
    assert!(lantern.is_some(), "the item is the campaign's data/items.json, not the library's own items.json");
    start(&mut run);
    assert_eq!(run.ran.len(), 1, "the same data: the kept plan");
    disk.put("/p/mods/mooki/story/data/items.json", "{\"id\": \"torch\", \"from\": \"Item_Boots_Iron\"}");
    let (_, torch) = start(&mut run);
    assert_eq!(run.ran.len(), 2, "the campaign's data changed: the module runs again");
    assert!(torch.is_some());
    // (BeanBot 8403 F14: an anchored folder that is a link (out of the campaign) is no data root: none is read)
    assert!(disk.remove_file(Path::new("/p/mods/mooki/story/data/items.json")));
    assert!(disk.remove_dir(Path::new("/p/mods/mooki/story/data")));
    disk.put_link("/p/mods/mooki/story/data");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let i = l.row("mooki/items").unwrap();
    let m = l.manifest("mooki/items").unwrap();
    assert_eq!(l.anchored_root(i, &m), Some(None), "a link: not served");
}

/// content's notes on a map's ground are found as its collision is made, after the rest: they are kept with the others,
/// and said again at the next start.
#[test]
fn what_is_wrong_on_a_maps_ground_is_kept_and_said_again() {
    let disk = Arc::new(MemDisk::new());
    let cave = r#"{"id": "Cave", "like": "Market_Child", "collision": {"model": "cave.glb"}}"#;
    let map = content::plan::Content::new("a/cave", "").declare("map", cave.as_bytes()).unwrap();
    let here = format!("\"map\": \"{map}\", \"age\": \"none\"");
    let module = [
        format!("map {cave}"),
        format!(r#"entrance {{"id": "In", {here}, "position": [2, 0, 2]}}"#),
        format!(r#"entrance {{"id": "Off", {here}, "position": [50, 0, 2]}}"#),
        format!(r#"exit {{"id": "Out", {here}, "center": [2, 1, 2], "size": [1, 3, 1], "to": ":Off"}}"#),
    ];
    content_mod(&disk, "a/cave", &module.join("\n"), "\"content.add\"");
    disk.put("/p/mods/a/cave/cave.glb", content::collision::testkit::glb());
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/cave\",\"granted\":[\"content.add\"]}]}");
    let mut rom = boots_game(&disk);
    rom.game.insert("RSDB/GameBancInfo.Product.100.rstbl.byml.zs".to_owned(), table(&["Market_Child"]));
    let root = Some(content::byml::Node::Dict(content::byml::Dict::new()));
    let params = content::byml::Document { big_endian: false, version: 7, root }.write().unwrap();
    rom.game.insert("Banc/GameBancParam/Market_Child.game__banc__GameBancParam.bgyml".to_owned(), params);
    rom.game.insert(content::collision::TEMPLATE.to_owned(), content::collision::testkit::small().to_bytes());
    rom.game.insert(content::collision::WALK_TEMPLATE.to_owned(), content::collision::testkit::shape().to_bytes());
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut start = || {
        host_sys::fake::reset();
        let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut l = Loader::new(config(&disk, &[]));
        assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1, "{:?}", host_sys::fake::log_lines());
        let said = |what: &str| host_sys::fake::log_lines().iter().filter(|(_, l)| l.contains(what)).count();
        let found = ["the entrance In is inside its box", "no ground under the entrance Off"].map(said);
        (l.rows()[l.row("a/cave").unwrap()].content_out.clone().unwrap(), found)
    };
    let (out, found) = start();
    assert_eq!(found, [1, 1], "said as it is made");
    let notes = String::from_utf8(disk.get(out.join("notes.txt")).expect("the notes beside the outputs")).unwrap();
    assert!(notes.contains("content.exit Out: ") && notes.contains("content.map Cave: "), "{notes}");
    assert_eq!(start(), (out.clone(), [1, 1]), "and as it is found made");
    // (a game whose own compound is another: made again)
    let mut other = content::collision::testkit::small();
    other.sections[5] = vec![8; 48];
    rom.game.insert(content::collision::TEMPLATE.to_owned(), other.to_bytes());
    host_sys::fake::reset();
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
    assert_ne!(l.rows()[l.row("a/cave").unwrap()].content_out.clone().unwrap(), out);
}

/// A mod with map files and no code adds its maps: one that is wrong is said with its file and costs only its own map, and a
/// JSON that is no map's is the mod's data. The plan is kept once every file is right, and is not without the permission.
#[test]
fn a_mods_map_files_are_its_maps_with_no_code() {
    let cave = |id: &str, ground: &str| {
        format!(r#"{{"id": "{id}", "like": "Market_Child", "collision": {{"model": "maps/{ground}.glb"}}}}"#)
    };
    let disk = Arc::new(MemDisk::new());
    let mut rom = boots_game(&disk);
    rom.game.insert("RSDB/GameBancInfo.Product.100.rstbl.byml.zs".to_owned(), table(&["Market_Child"]));
    let root = Some(content::byml::Node::Dict(content::byml::Dict::new()));
    let params = content::byml::Document { big_endian: false, version: 7, root }.write().unwrap();
    rom.game.insert("Banc/GameBancParam/Market_Child.game__banc__GameBancParam.bgyml".to_owned(), params);
    rom.game.insert(content::collision::TEMPLATE.to_owned(), content::collision::testkit::small().to_bytes());
    rom.game.insert(content::collision::WALK_TEMPLATE.to_owned(), content::collision::testkit::shape().to_bytes());
    let manifest = |perms: &str| {
        let head = "id = \"a/caves\"\nname = \"Caves\"\nversion = \"1.0.0\"\napi = \"0.3\"\nmultiplayer = \"all\"\n";
        disk.put("/p/mods/a/caves/mod.toml", format!("{head}permissions = [{perms}]\n"));
    };
    manifest("\"content.add\"");
    disk.put("/p/mods/a/caves/maps/cave.glb", content::collision::testkit::glb());
    disk.put("/p/mods/a/caves/maps/cave.json", cave("Cave", "cave"));
    disk.put("/p/mods/a/caves/maps/den.json", cave("Den", "den"));
    disk.put("/p/mods/a/caves/maps/prices.json", r#"{"pot": 5}"#);
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/caves\",\"granted\":[\"content.add\"]}]}");
    // (which of the two are made, and what is said)
    let start = || {
        host_sys::fake::reset();
        let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
        let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut l = Loader::new(config(&disk, &[]));
        l.content_stage(&mut stage, &mut run, rom.stage());
        assert!(run.ran.is_empty(), "{:?}", run.ran);
        let out = l.rows()[l.row("a/caves").unwrap()].content_out.clone();
        let made = ["Cave", "Den"].map(|id| {
            let map = content::plan::Content::new("a/caves", "").declare("map", cave(id, "x").as_bytes()).unwrap();
            let ground = format!("romfs/Phive/StaticCompoundBody/{map}/{map}.Nin_Ounce_NVN2.bphsc.zs");
            out.as_ref().is_some_and(|o| disk.get(o.join(ground)).is_some())
        });
        (made, host_sys::fake::log_lines().iter().map(|(_, l)| l.clone()).collect::<Vec<_>>().join("\n"))
    };
    let (made, said) = start();
    assert_eq!(made, [true, false], "{said}");
    assert!(said.contains("maps/den.json: ") && said.contains("maps/den.glb, and the mod has no such file"), "{said}");
    assert!(said.contains("its plan is not kept until its maps are right") && !said.contains("prices"), "{said}");
    disk.put("/p/mods/a/caves/maps/den.glb", content::collision::testkit::glb());
    let (made, said) = start();
    assert!(made == [true, true] && said.contains("its maps read"), "{said}");
    let (made, said) = start();
    assert!(made == [true, true] && said.contains("the plan kept"), "{said}");
    manifest("");
    let (made, said) = start();
    assert_eq!(made, [false, false], "{said}");
}

/// The game's objects placed in a mod's map are in its ground, by the shapes of the player's game: all but one that says it is
/// not solid, which makes the ground again; one whose shape cannot be read is said, and the ground is made.
#[test]
fn the_games_objects_are_in_the_ground_of_a_mods_map() {
    let cave = r#"{"id": "Cave", "like": "Market_Child", "collision": {"model": "cave.glb"}}"#;
    let map = content::plan::Content::new("a/cave", "").declare("map", cave.as_bytes()).unwrap();
    let disk = Arc::new(MemDisk::new());
    let mut rom = boots_game(&disk);
    rom.game.insert("RSDB/GameBancInfo.Product.100.rstbl.byml.zs".to_owned(), table(&["Market_Child"]));
    let root = Some(content::byml::Node::Dict(content::byml::Dict::new()));
    let params = content::byml::Document { big_endian: false, version: 7, root }.write().unwrap();
    rom.game.insert("Banc/GameBancParam/Market_Child.game__banc__GameBancParam.bgyml".to_owned(), params);
    rom.game.insert(content::collision::TEMPLATE.to_owned(), content::collision::testkit::small().to_bytes());
    rom.game.insert(content::collision::WALK_TEMPLATE.to_owned(), content::collision::testkit::shape().to_bytes());
    rom.game.extend(content::collision::testkit::game_with(&[("Land_Shed", "Wood"), ("Land_Odd", "Cheese")]));
    let start = |more: &str| {
        let place = format!(r#"{{"id": "Shed", "map": "{map}", "age": "none", "position": [1, 0, 1]{more}}}"#);
        content_mod(&disk, "a/cave", &format!("map {cave}\nplace {place}"), "\"content.add\"");
        disk.put("/p/mods/a/cave/cave.glb", content::collision::testkit::glb());
        disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/cave\",\"granted\":[\"content.add\"]}]}");
        host_sys::fake::reset();
        let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
        let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut l = Loader::new(config(&disk, &[]));
        assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1, "{:?}", host_sys::fake::log_lines());
        let out = l.rows()[l.row("a/cave").unwrap()].content_out.clone().unwrap();
        let ground = format!("romfs/Phive/StaticCompoundBody/{map}/{map}.Nin_Ounce_NVN2.bphsc.zs");
        let said = host_sys::fake::log_lines().iter().filter(|(_, l)| l.contains("is not solid")).count();
        (disk.get(out.join(ground)).expect("the ground is made"), said)
    };
    let (walked, said) = start(r#", "actor": "Land_Shed", "solid": false"#);
    assert_eq!(said, 0);
    let (solid, said) = start(r#", "actor": "Land_Shed""#);
    assert!(solid.len() > walked.len() && said == 0, "{} then {}", walked.len(), solid.len());
    assert!(start(r#", "actor": "Land_Shed", "solid": false"#) == (walked.clone(), 0), "and out of it again");
    assert!(start(r#", "actor": "Land_Odd""#) == (walked, 1), "the ground alone, and said");
}

/// #3804 review 8558: a map whose ground cannot be made is one Link falls through, so nothing the mod declares is served:
/// a game with no compound to make it of, a model that is not there, and a file the game reads that is not there.
#[test]
fn a_map_without_its_ground_is_not_served() {
    let start = |ground: &str, template: bool, files: &[&str]| {
        let disk = Arc::new(MemDisk::new());
        let module = format!(r#"map {{"id": "Cave", "like": "Market_Child", "collision": "{ground}"}}"#);
        content_mod(&disk, "a/cave", &module, "\"content.add\"");
        for f in files {
            // (a file the game reads by itself: the compound of a game, or what `cut` makes of one)
            let small = content::collision::testkit::small().to_bytes();
            let data = match *f {
                "cut.bphsc" => small[..small.len() - 1].to_vec(),
                "shape.bphsc" => content::collision::testkit::shape().to_bytes(),
                f if f.ends_with(".glb") => content::collision::testkit::glb(),
                _ => small,
            };
            disk.put(format!("/p/mods/a/cave/{f}"), data);
        }
        disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/cave\",\"granted\":[\"content.add\"]}]}");
        let mut rom = boots_game(&disk);
        rom.game.insert("RSDB/GameBancInfo.Product.100.rstbl.byml.zs".to_owned(), table(&["Market_Child"]));
        let root = Some(content::byml::Node::Dict(content::byml::Dict::new()));
        let params = content::byml::Document { big_endian: false, version: 7, root }.write().unwrap();
        rom.game.insert("Banc/GameBancParam/Market_Child.game__banc__GameBancParam.bgyml".to_owned(), params);
        if template {
            let small = content::collision::testkit::small().to_bytes();
            rom.game.insert(content::collision::TEMPLATE.to_owned(), small);
            let shape = content::collision::testkit::shape().to_bytes();
            rom.game.insert(content::collision::WALK_TEMPLATE.to_owned(), shape);
        }
        host_sys::fake::reset();
        let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
        let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut l = Loader::new(config(&disk, &[]));
        let made = l.content_stage(&mut stage, &mut run, rom.stage());
        let said = host_sys::fake::log_lines().iter().any(|(_, l)| l.contains("nothing of its content is added"));
        (made, l.rows()[l.row("a/cave").unwrap()].content_out.is_some(), said)
    };
    assert_eq!(start("cave.glb", true, &["cave.glb"]), (1, true, false));
    assert_eq!(start("cave.glb", false, &["cave.glb"]), (0, false, true), "no compound of the game's");
    assert_eq!(start("cave.glb", true, &[]), (0, false, true), "no model");
    assert_eq!(start("cave.bphsc", true, &["cave.bphsc"]), (1, true, false));
    assert_eq!(start("cave.bphsc", true, &["Cave.bphsc"]), (0, false, true), "a file of another name");
    for wrong in ["cut.bphsc", "shape.bphsc"] {
        assert_eq!(start(wrong, true, &[wrong]), (0, false, true), "{wrong}: never given to the game");
    }
}

/// #3284 review 8551: a map's baked light is the game's files: looked at by the game's build and their sizes at a start,
/// and read only as the copy is made.
#[test]
fn a_games_file_a_copy_is_made_of_is_read_once() {
    const FROM: &str = "Made/Source.bin";
    const TO: &str = "Made/Copy.bin";
    let disk = Arc::new(MemDisk::new());
    alias_mod(&disk, &[(FROM, TO)]);
    let mut rom = boots_game(&disk);
    rom.build = "aaaa".to_owned();
    rom.game.insert(FROM.to_owned(), b"abc".to_vec());
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let (made, out) = alias_start(&disk, &rom, &mut run, TO);
    assert_eq!(made.as_deref(), Some(&b"abc"[..]));
    // (the bytes changed under one build and size, which no game does: the copy that is there is served, none read)
    rom.game.insert(FROM.to_owned(), b"xyz".to_vec());
    assert_eq!(alias_start(&disk, &rom, &mut run, TO), (Some(b"abc".to_vec()), out));
    rom.build = "bbbb".to_owned();
    assert_eq!(alias_start(&disk, &rom, &mut run, TO).0.as_deref(), Some(&b"xyz"[..]), "a game update");
}

/// A map's list of plants is up to 28 MB: made of the game's once, and served as it is at the starts after; again when the
/// plants or the game change. One that cannot be placed is said, and the others are there.
#[test]
fn a_maps_plants_are_made_once() {
    use content::byml::{Dict, Document, Node};
    use content::foliage::Foliage;
    const TURF: &str = "Foliage/Placement/Scene/Village/Village_Child.Green.Turf.flnt.zs";
    let doc = |rows: Vec<(&str, Node)>| {
        let mut d = Dict::new();
        for (k, v) in rows {
            d.insert(k, v);
        }
        Document { big_endian: false, version: 7, root: Some(Node::Dict(d)) }.write().unwrap()
    };
    let turf = |plant: u8| {
        let mut f = Foliage::default();
        f.cells.insert([127, 140, 127, 0], vec![[1, 1, 1, 1, 2, plant, 0, 255, 51, 0, 0, 4]]);
        f.write()
    };
    let disk = Arc::new(MemDisk::new());
    let plants = |x: u32| {
        let of = |id: &str, plant: u32| {
            format!(
                r#"plants {{"id": "{id}", "map": "Village", "age": "child", "kind": "turf", "plant": {plant}, "points": [[{x}, 53, 1]]}}"#
            )
        };
        content_mod(&disk, "mooki/alias", &format!("{}\n{}", of("Lawn", 0), of("Odd", 9)), "\"content.add\"");
    };
    plants(1);
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/alias\",\"granted\":[\"content.add\"]}]}");
    let mut rom = boots_game(&disk);
    rom.build = "aaaa".to_owned();
    let mut banc = Dict::new();
    banc.insert("Main", Node::string("Work/Banc/Scene/Village/Village_Child.bcett.json"));
    let scene = "Work/Foliage/ResFoliageScene/Green.game__foliage__ResFoliageScene.gyml";
    rom.game.insert(
        "Banc/GameBancParam/Village_Child.game__banc__GameBancParam.bgyml".to_owned(),
        doc(vec![("Banc", Node::Dict(banc)), ("FoliageScene", Node::string(scene))]),
    );
    rom.game.insert(
        "Foliage/ResFoliageScene/Green.game__foliage__ResFoliageScene.bgyml".to_owned(),
        doc(vec![("IsEnableTurf", Node::Bool(true))]),
    );
    rom.game.insert(TURF.to_owned(), turf(0));
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut start = |rom: &DiskRom| {
        host_sys::fake::reset();
        let (made, out) = alias_start(&disk, rom, &mut run, TURF);
        let said = host_sys::fake::log_lines().iter().any(|(_, l)| l.contains("has no turf of plant 9: it has {0}"));
        (Foliage::read(&made.unwrap()).unwrap(), out, said)
    };
    let (first, out, said) = start(&rom);
    assert_eq!((first.records_of(0).len(), said), (2, true), "the game's and the mod's");
    // (the bytes changed under one build and size, which no game does: the one that is there is served)
    rom.game.insert(TURF.to_owned(), turf(3));
    assert_eq!(start(&rom), (first.clone(), out.clone(), true), "and what is wrong is said at each start");
    plants(2);
    rom.game.insert(TURF.to_owned(), turf(0));
    let (moved, other, _) = start(&rom);
    assert_eq!(moved.records_of(0).len(), 2);
    assert!(moved != first && other != out, "a point moved");
    rom.build = "bbbb".to_owned();
    assert_ne!(start(&rom).1, other, "a game update");
}

#[test]
fn a_content_module_that_fails_or_lacks_its_grant_adds_nothing() {
    let disk = Arc::new(MemDisk::new());
    content_mod(&disk, "a/fails", "throw it broke", "\"content.add\"");
    content_mod(&disk, "a/ungranted", "item {\"id\": \"x\", \"from\": \"Item_Boots_Iron\"}", "\"content.add\"");
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"a/fails\",\"granted\":[\"content.add\"]},{\"id\":\"a/ungranted\"}]}",
    );
    let rom = boots_game(&disk);
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut l = Loader::new(config(&disk, &[]));
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 0);
    assert_eq!(run.ran, ["a/fails"], "a module whose permissions are not granted is not run");
    assert!(!stage.content_staged(), "nothing of a failed module is kept");
    assert!(l.rows().iter().all(|r| r.content_out.is_none()));
    assert!(l.rows()[l.row("a/fails").unwrap()].content_note.contains("it broke"), "the Mods tab says why");
}

#[test]
fn a_mods_patches_folder_rebalances_a_served_file() {
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "tougher");
    disk.put(
        "/p/mods/tougher/patches/octorok.json",
        "{\"target\": \"RSDB/ActorInfo.Product.100.rstbl.byml.zs\", \"rows\": [{\"op\": \"set\", \"key\": \"Enemy_Octorok\", \"path\": \"Size\", \"value\": 3}]}",
    );
    let rom = boots_game(&disk);
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let layers = content::layers::Layers::new();
    l.publish_layers(&layers, Some(&rom), None);
    let rows = served(&layers, &disk, ACTOR_INFO).expect("the table is served patched");
    let doc = content::byml::Document::read(&rows).unwrap();
    let octorok = doc.root.as_ref().unwrap().child(0).unwrap();
    assert_eq!(octorok.get("Size"), Some(&content::byml::Node::Int(3)));
    // (without the game's files, nothing is applied)
    let layers = content::layers::Layers::new();
    l.publish_layers(&layers, None, None);
    assert_eq!(served(&layers, &disk, ACTOR_INFO), None);
}

// ---- the content module's ordered reads (super::view)

/// A typed patch of the actor table: `row`'s Size set to `size`.
fn size_patch(row: &str, size: i64) -> String {
    format!(
        "{{\"target\": \"{ACTOR_INFO}\", \"rows\": [{{\"op\": \"set\", \"key\": \"{row}\", \"path\": \"Size\", \"value\": {size}}}]}}"
    )
}

/// A row's Size in a served actor table.
fn size_in(table: &[u8], row: &str) -> Option<i64> {
    let doc = content::byml::Document::read(table).unwrap();
    let root = doc.root.as_ref()?;
    let r = (0..)
        .map_while(|i| root.child(i))
        .find(|r| r.get("__RowId").and_then(content::byml::Node::text) == Some(row))?;
    match r.get("Size")? {
        content::byml::Node::Int(n) => Some(i64::from(*n)),
        _ => None,
    }
}

/// Three mods in the list: `local/above` (a patch of the Octorok's Size, 5), `me/reader` (a content module that reads
/// the Octorok's row at the call, sets the Boots' Size to it, and sets the Octorok's to 7 itself) and `local/below`
/// (the Octorok's Size, 9).
fn ordered_mods(disk: &MemDisk) {
    files_mod(disk, "above");
    disk.put("/p/mods/above/patches/size.json", size_patch("Enemy_Octorok", 5));
    content_mod(
        disk,
        "me/reader",
        &format!(
            "copy {{\"from\": \"Enemy_Octorok\", \"to\": \"Item_Boots_Iron\"}}\npatch {}",
            size_patch("Enemy_Octorok", 7)
        ),
        "\"content.read\", \"content.patch\"",
    );
    files_mod(disk, "below");
    disk.put("/p/mods/below/patches/size.json", size_patch("Enemy_Octorok", 9));
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"local/above\",\"on\":true},{\"id\":\"me/reader\",\"granted\":[\"content.read\",\
         \"content.patch\"]},{\"id\":\"local/below\",\"on\":true}]}",
    );
}

/// One start: the stage run, the layers published; the served actor table.
fn ordered_start(disk: &Arc<MemDisk>, rom: &DiskRom, run: &mut Declares) -> Vec<u8> {
    let mut stage = Services::for_tests(Arc::clone(disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, run, rom.stage()), 1);
    let layers = content::layers::Layers::new();
    l.publish_layers(&layers, Some(rom), None);
    served(&layers, disk, ACTOR_INFO).expect("the table is served patched")
}

/// The reads of `run` so far (`copy`'s `read <size>`).
fn reads_of(run: &Declares) -> Vec<&str> {
    run.ran.iter().filter_map(|r| r.strip_prefix("read ")).collect()
}

/// A content module's sync read sees the game with the changes of the mods above it in the list, never its own nor
/// a later mod's; what it declares from the read is then merged as any patch is (the mod below still wins).
#[test]
fn a_content_modules_sync_read_sees_the_mods_above_it_only() {
    let disk = Arc::new(MemDisk::new());
    ordered_mods(&disk);
    let rom = boots_game(&disk);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let table = ordered_start(&disk, &rom, &mut run);
    assert_eq!(reads_of(&run), ["5"], "the mod above's 5: not its own 7, not the 9 of the mod below");
    assert_eq!(size_in(&table, "Item_Boots_Iron"), Some(5), "its patch made of the read");
    assert_eq!(size_in(&table, "Enemy_Octorok"), Some(9), "the merge: the mod below wins");
    // (its module run again, its own outputs now in its layer: still not read)
    disk.put("/p/mods/above/patches/size.json", size_patch("Enemy_Octorok", 6));
    ordered_start(&disk, &rom, &mut run);
    assert_eq!(reads_of(&run), ["5", "6"], "its own earlier 7 is not in what it reads");
}

/// A patch above that starts with a UTF-8 byte order mark is one the merge applies, so a reader below sees it too
/// (indexed by its target as the patch itself is read), and a change of it runs the reader again.
#[test]
fn a_patch_above_with_a_byte_order_mark_is_in_what_a_reader_sees() {
    let disk = Arc::new(MemDisk::new());
    ordered_mods(&disk);
    let bom = |n: i64| format!("\u{feff}{}", size_patch("Enemy_Octorok", n));
    disk.put("/p/mods/above/patches/size.json", bom(5));
    let rom = boots_game(&disk);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let table = ordered_start(&disk, &rom, &mut run);
    assert_eq!(reads_of(&run), ["5"], "the mod above's patch, after its byte order mark");
    assert_eq!(size_in(&table, "Item_Boots_Iron"), Some(5));
    disk.put("/p/mods/above/patches/size.json", bom(6));
    ordered_start(&disk, &rom, &mut run);
    assert_eq!(reads_of(&run), ["5", "6"], "a change of it runs the reader again");
}

/// The plan of a module that read keeps what it read: a start where nothing it read changed runs no module, nor one
/// where a mod above or below changed a file it did not read; a mod above that changed a file it read runs it again,
/// and so does a change of the game's file. A mod below never does.
#[test]
fn a_plan_that_read_is_kept_until_a_file_it_read_reads_otherwise() {
    let disk = Arc::new(MemDisk::new());
    ordered_mods(&disk);
    let mut rom = boots_game(&disk);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let runs = |run: &Declares| run.ran.iter().filter(|r| *r == "me/reader").count();
    ordered_start(&disk, &rom, &mut run);
    assert_eq!(runs(&run), 1);
    let plan = disk
        .list(Path::new("/g/modcache/content/plans"))
        .unwrap()
        .into_iter()
        .find_map(|e| e.name)
        .and_then(|n| disk.text(Path::new("/g/modcache/content/plans").join(n)))
        .expect("the plan");
    assert!(plan.contains("\"reads\"") && plan.contains(ACTOR_INFO), "the plan names what it read: {plan}");
    ordered_start(&disk, &rom, &mut run);
    assert_eq!(runs(&run), 1, "nothing changed: the plan is taken");
    // (a patch above of another file, a patch below of this one: nothing it read reads otherwise)
    disk.put("/p/mods/above/patches/other.json", "{\"target\": \"Other/File.byml\", \"ops\": []}");
    disk.put("/p/mods/below/patches/size.json", size_patch("Enemy_Octorok", 10));
    let made = ordered_start(&disk, &rom, &mut run);
    assert_eq!(runs(&run), 1, "an unrelated file above, and the mod below: the plan is taken");
    assert_eq!(size_in(&made, "Item_Boots_Iron"), Some(5));
    // (the mod above changes the file it read: run again, its patch made of the new value)
    disk.put("/p/mods/above/patches/size.json", size_patch("Enemy_Octorok", 3));
    let made = ordered_start(&disk, &rom, &mut run);
    assert_eq!(runs(&run), 2);
    assert_eq!(size_in(&made, "Item_Boots_Iron"), Some(3));
    // (a whole copy above of the file, then the game's own file of another size: each runs it again)
    disk.put(format!("/p/mods/above/romfs/{ACTOR_INFO}"), table(&["Enemy_Octorok", "Item_Boots_Iron", "Extra"]));
    ordered_start(&disk, &rom, &mut run);
    assert_eq!(runs(&run), 3);
    disk.remove_file(Path::new(&format!("/p/mods/above/romfs/{ACTOR_INFO}")));
    ordered_start(&disk, &rom, &mut run);
    assert_eq!(runs(&run), 4, "the copy gone");
    rom.game.insert(ACTOR_INFO.to_owned(), table(&["Enemy_Octorok", "Item_Boots_Iron", "Enemy_Keese"]));
    ordered_start(&disk, &rom, &mut run);
    assert_eq!(runs(&run), 5, "the game's file changed");
    ordered_start(&disk, &rom, &mut run);
    assert_eq!(runs(&run), 5);
}

/// The view of a file with every layer over it is the file the merge serves for the same layers: a whole copy lower
/// in the list over the patches above it, then its own and later patches in their order.
#[test]
fn the_view_of_every_layer_is_the_merged_file() {
    use crate::services::served::Served as _;
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "c");
    disk.put("/p/mods/c/patches/size.json", size_patch("Enemy_Octorok", 2));
    files_mod(&disk, "a");
    disk.put(format!("/p/mods/a/romfs/{ACTOR_INFO}"), table(&["Enemy_Octorok", "Enemy_Keese", "Item_Boots_Iron"]));
    disk.put("/p/mods/a/patches/size.json", size_patch("Enemy_Octorok", 4));
    files_mod(&disk, "b");
    disk.put("/p/mods/b/patches/a.json", size_patch("Enemy_Keese", 6));
    disk.put("/p/mods/b/patches/b.json", size_patch("Enemy_Octorok", 8));
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"local/c\",\"on\":true},{\"id\":\"local/a\",\"on\":true},{\"id\":\"local/b\",\"on\":true}]}",
    );
    let rom = boots_game(&disk);
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let layers = content::layers::Layers::new();
    l.publish_layers(&layers, Some(&rom), None);
    let merged = served(&layers, &disk, ACTOR_INFO).expect("the merged table");
    let sources = l.layer_sources();
    let view = super::view::StageView::new(rom.stage(), Arc::clone(&disk) as Arc<dyn Disk>, &sources);
    let seen = view.file(ACTOR_INFO).expect("the view's table");
    assert_eq!(*seen, merged, "the view is the merged file");
    assert_eq!((size_in(&seen, "Enemy_Octorok"), size_in(&seen, "Enemy_Keese")), (Some(8), Some(6)));
    // (the view over the first two layers: a's copy and patch, c's patch taken by a's copy)
    let view = super::view::StageView::new(rom.stage(), Arc::clone(&disk) as Arc<dyn Disk>, &sources[..2]);
    let seen = view.file(ACTOR_INFO).unwrap();
    assert_eq!((size_in(&seen, "Enemy_Octorok"), size_in(&seen, "Enemy_Keese")), (Some(4), Some(1)));
}

/// The plan's key holds the `content.read` grant: an optional one granted after a start runs the module again (the plan
/// it made without reads is not kept), and taking it back never takes the plan made with it.
#[test]
fn a_kept_plan_is_not_used_once_content_read_is_granted_or_taken_back() {
    let disk = Arc::new(MemDisk::new());
    disk.put(
        "/p/mods/me/reader/mod.toml",
        "id = \"me/reader\"\nname = \"r\"\nversion = \"1.0.0\"\napi = \"0.3\"\nruntime = \"js\"\nmultiplayer = \
         \"all\"\ncontent = \"content.js\"\npermissions = [\"content.patch\"]\noptionalPermissions = [\"content.read\"]\n",
    );
    disk.put("/p/mods/me/reader/content.js", format!("patch {}", size_patch("Enemy_Octorok", 3)));
    let grant =
        |g: &str| disk.put("/p/profile.json", format!("{{\"mods\":[{{\"id\":\"me/reader\",\"granted\":[{g}]}}]}}"));
    let rom = boots_game(&disk);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let start = |run: &mut Declares| {
        let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        assert_eq!(l.content_stage(&mut stage, run, rom.stage()), 1);
    };
    grant("\"content.patch\"");
    start(&mut run);
    start(&mut run);
    assert_eq!(run.ran.len(), 1, "the kept plan is used while the grants are the same");
    grant("\"content.patch\", \"content.read\"");
    start(&mut run);
    assert_eq!(run.ran.len(), 2, "content.read granted: the module runs again, with its reads");
    start(&mut run);
    assert_eq!(run.ran.len(), 2);
    // (taken back: the key is the first plan's again, made without reads, never the one made with them)
    grant("\"content.patch\"");
    start(&mut run);
    assert_eq!(run.ran.len(), 2, "content.read taken back: the plan made without it is taken");
    disk.put("/p/mods/me/reader/content.js", format!("patch {}", size_patch("Enemy_Octorok", 4)));
    start(&mut run);
    grant("\"content.patch\", \"content.read\"");
    start(&mut run);
    assert_eq!(run.ran.len(), 4, "a plan made without content.read is not taken once it is granted");
}

/// A map looked for in every `Banc/` folder notes each folder's listing once, not each file it looked for: a module
/// that reads many maps keeps a read set far under `content::plan::READS`. A map file put in a folder later still
/// reads otherwise.
#[test]
fn a_read_through_many_maps_notes_each_folder_once() {
    let disk = Arc::new(MemDisk::new());
    let mut rom = DiskRom { disk: Arc::clone(&disk), ..Default::default() };
    for f in 0..120 {
        rom.game.insert(format!("Banc/F{f}/F{f}.bin"), b"x".to_vec());
    }
    let view = |rom: &DiskRom| super::view::StageView::new(rom.stage(), Arc::clone(&disk) as Arc<dyn Disk>, &[]);
    let first = view(&rom);
    // (100 maps with no placement file: each looked for in all 120 folders, twice, 24000 files)
    for m in 0..100 {
        let read = crate::services::served::placements(&first, &format!("M{m}"), None, None, false);
        assert!(read.unwrap().is_none());
    }
    let reads = first.take_reads();
    assert_eq!(reads.len(), 121, "each folder's listing and Banc/'s");
    assert_eq!(view(&rom).changed(&reads), None, "nothing changed");
    rom.game.insert("Banc/F7/M3_Static.bcett.byml.zs".to_owned(), b"x".to_vec());
    assert_eq!(view(&rom).changed(&reads), Some("Banc/F7/"), "a map file put in later: its folder reads otherwise");
}

/// The view's tables are the game's and those the layers above add: a newer version of a table a mod above ships is
/// the one read, as the game's reader reads it, and the listing is noted.
#[test]
fn the_view_reads_a_newer_table_a_mod_above_ships() {
    use crate::services::host::{ReadJob, StageReader as _};
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "a");
    disk.put("/p/mods/a/romfs/RSDB/ActorInfo.Product.110.rstbl.byml.zs", table(&["Enemy_Octorok", "Enemy_Keese"]));
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"local/a\",\"on\":true}]}");
    let rom = boots_game(&disk);
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let sources = l.layer_sources();
    let keese = ReadJob::Row { table: "ActorInfo".to_owned(), key: "Enemy_Keese".to_owned() };
    let game = super::view::StageView::new(rom.stage(), Arc::clone(&disk) as Arc<dyn Disk>, &[]);
    assert_eq!(game.read(&keese).unwrap(), None, "the game's own version has no such row");
    let above = super::view::StageView::new(rom.stage(), Arc::clone(&disk) as Arc<dyn Disk>, &sources);
    assert!(above.read(&keese).unwrap().is_some(), "the mod above's version 110 is read");
    let reads = above.take_reads();
    assert!(reads.iter().any(|r| r.target == "RSDB/"), "the tables' listing is noted");
    assert!(reads.iter().any(|r| r.target.ends_with("Product.110.rstbl.byml.zs")));
}

/// A game with one character that has an animation list (empty), and one animation file.
fn walker_game(disk: &Arc<MemDisk>) -> DiskRom {
    use content::byml::{Dict, Document, Node};
    let byml = |key: &str, node: Node| {
        let mut root = Dict::new();
        root.insert(key, node);
        Document { big_endian: false, version: 7, root: Some(Node::Dict(root)) }.write().unwrap()
    };
    let anim = "Component/Animation/Npc_Walker.engine__component__AnimationParam.bgyml";
    let mut comps = Dict::new();
    comps.insert("AnimationRef", Node::string(&format!("?{anim}")));
    let pack = content::sarc::build(&[
        ("Actor/Npc_Walker.engine__actor__ActorParam.bgyml", &byml("Components", Node::Dict(comps))),
        (anim, &byml("AnimationResources", Node::Array(Vec::new()))),
    ]);
    let mut game = std::collections::BTreeMap::new();
    game.insert(ACTOR_INFO.to_owned(), table(&["Npc_Walker"]));
    game.insert("Pack/Actor/Npc_Walker.pack.zs".to_owned(), pack.unwrap());
    game.insert("Model/Own.anim.bfres.zs".to_owned(), b"the game's animation file".to_vec());
    DiskRom { disk: Arc::clone(disk), game, ..Default::default() }
}

/// content.animationFile: the clips of the player's own game files, with their events, in a file of the mod's that its
/// actor plays; made once, with no game file read at the next start, and what the game has not is told.
#[test]
fn an_animation_file_is_made_of_the_games_clips_with_their_events_once() {
    use content::assets::{anim_check, clips::testkit};
    const THIEF: &str = "Model/Enemy_Thief_Animation.anim.bfres.zs";
    let disk = Arc::new(MemDisk::new());
    let word = content::plan::word("mooki/boots");
    let def = |more: &str| {
        let clips = r#"{"id": "Go", "game": "Enemy_Thief_Animation", "clip": "Run"}"#;
        let file = format!(r#"animationFile {{"id": "Moves", "clips": [{clips}{more}]}}"#);
        let actor = r#"actor {"id": "N", "from": "Npc_Walker", "animations": [{"made": "WORD_Moves"}]}"#;
        content_mod(&disk, "mooki/boots", &format!("{file}\n{}", actor.replace("WORD", &word)), "\"content.add\"");
    };
    def("");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/boots\",\"granted\":[\"content.add\"]}]}");
    let mut rom = walker_game(&disk);
    rom.game.insert(THIEF.to_owned(), testkit::animation("Enemy_Thief_Animation", &["Wait", "Run"]));
    rom.game
        .insert("AnimationEvent/Animation/Enemy_Thief_Animation.anim.baev.zs".to_owned(), testkit::events(&["Run"]));
    let start = |rom: &DiskRom| {
        let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
        let layers = content::layers::Layers::new();
        l.publish_layers(&layers, Some(rom), None);
        let out = l.rows()[l.row("mooki/boots").unwrap()].content_out.clone().unwrap();
        let events = format!("AnimationEvent/Animation/{word}_Moves.anim.baev.zs");
        let clips = served(&layers, &disk, &format!("Model/{word}_Moves.anim.bfres.zs"));
        (clips, served(&layers, &disk, &events), out, animations_named(&layers, &disk, &format!("Npc_{word}_N")))
    };
    let (clips, events, out, named) = start(&rom);
    let clips = clips.expect("the file is served");
    assert_eq!(anim_check(&clips, None).unwrap().names, [format!("{word}_Moves_Go")]);
    let events = events.expect("and its events'");
    let room = content::room::Room::new(content::assets::animevents::ROOM);
    let events = content::assets::animevents::EventFile::open(&events, &room).unwrap();
    assert!(events.clip(&format!("{word}_Moves_Go")).unwrap().is_some());
    assert_eq!(named, [true; 2], "the actor's component and its row name it");
    let model = out.join(format!("romfs/Model/{word}_Moves.anim.bfres.zs"));
    assert!(rom.zs.lock().unwrap().contains(&model), "written as a zstd frame");
    // the next start, and one after another part of the mod was changed: the files made before, no game file read for
    // them
    let read = |rom: &DiskRom| {
        let read = std::mem::take(&mut *rom.originals.lock().unwrap());
        read.iter().filter(|f| f.contains("Enemy_Thief_Animation")).count()
    };
    assert_eq!(read(&rom), 2, "the clips' file and its events'");
    let (again, _, same, _) = start(&rom);
    assert_eq!((again.as_ref(), &same, read(&rom)), (Some(&clips), &out, 0));
    let module = String::from_utf8(disk.get("/p/mods/mooki/boots/content.js").unwrap()).unwrap();
    let two = r#"actor {"id": "Two", "from": "Npc_Walker"}"#;
    disk.put("/p/mods/mooki/boots/content.js", format!("{module}\n{two}"));
    let (again, also, edited, _) = start(&rom);
    assert_ne!(edited, out);
    assert_eq!((again.as_ref(), read(&rom)), (Some(&clips), 0), "another folder, the same files");
    assert!(also.is_some(), "with their events");
    disk.put("/p/mods/mooki/boots/content.js", module);
    // a game update (its build is another): made again
    rom.build = "another build".to_owned();
    let (updated, _, other, _) = start(&rom);
    assert_eq!((updated.as_ref(), read(&rom)), (Some(&clips), 2));
    assert_ne!(other, out);
    // a clip and a file the game has not: the rest is made, and the reason is kept for the Mods tab
    def(r#", {"id": "No", "game": "Enemy_Thief_Animation", "clip": "Fly"}, {"game": "Enemy_Gone", "clip": "Run"}"#);
    let (rest, _, out, named) = start(&rom);
    assert_eq!(anim_check(&rest.unwrap(), None).unwrap().count, 1);
    assert_eq!(named, [true; 2]);
    let notes = String::from_utf8(disk.get(out.join("notes.txt")).unwrap()).unwrap();
    assert!(
        notes.contains(&format!(
            "Moves: Enemy_Thief_Animation's Fly is not a clip it has (it has Run, Wait); {word}_Moves_No is left out"
        )),
        "{notes}"
    );
    assert!(notes.contains("the game has no Model/Enemy_Gone.anim.bfres.zs; Run is left out"), "{notes}");
    // a file that is there and cannot be read now, then one that cannot be written: the rest is made, and the next
    // start makes it
    def("");
    rom.build = "a third".to_owned();
    for file in [THIEF, "AnimationEvent/Animation/Enemy_Thief_Animation.anim.baev.zs"] {
        rom.unread.insert(file.to_owned());
        let (none, _, out, named) = start(&rom);
        assert_eq!((none, named), (None, [false; 2]), "{file}: nothing is made in part");
        assert!(disk.get(out.join("plan.json")).is_none(), "not taken as made");
        rom.unread.clear();
    }
    *rom.refuse.lock().unwrap() = Some(format!("{word}_Moves.anim.bfres.zs"));
    let (none, _, _, named) = start(&rom);
    assert_eq!((none, named), (None, [false; 2]), "the actor is there, without the file");
    *rom.refuse.lock().unwrap() = None;
    let (whole, events, out, named) = start(&rom);
    assert!(whole.is_some() && events.is_some());
    assert_eq!(named, [true; 2]);
    assert!(disk.get(out.join("plan.json")).is_some());
    // none of them: no file, and the actor does without it
    rom.game.remove(THIEF);
    let (none, events, _, named) = start(&rom);
    assert_eq!((none, events, named), (None, None, [false; 2]));
}

/// Clips of more of the game's files than are unpacked at once: each from its own file, in the order they are asked for,
/// around one the game has not. One that cannot be read the first time (the memory may be short with several held) is read
/// once more, and with one that never can nothing is made in part.
#[test]
fn an_animation_file_of_many_game_files_has_each_ones_clip() {
    use content::assets::{anim_check, clips::testkit};
    let disk = Arc::new(MemDisk::new());
    let clips: Vec<String> =
        (0..16).rev().map(|n| format!(r#"{{"id": "C{n}", "game": "Enemy_{n}", "clip": "Run_{n}"}}"#)).collect();
    let file = format!(r#"animationFile {{"id": "Moves", "clips": [{}]}}"#, clips.join(", "));
    content_mod(&disk, "mooki/boots", &file, "\"content.add\"");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/boots\",\"granted\":[\"content.add\"]}]}");
    let mut rom = walker_game(&disk);
    for n in (0..16).filter(|n| *n != 12) {
        let game = format!("Enemy_{n}");
        rom.game.insert(format!("Model/{game}.anim.bfres.zs"), testkit::animation(&game, &[&format!("Run_{n}")]));
    }
    let word = content::plan::word("mooki/boots");
    let start = |rom: &DiskRom| {
        let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
        let out = l.rows()[l.row("mooki/boots").unwrap()].content_out.clone().unwrap();
        (disk.get(out.join(format!("romfs/Model/{word}_Moves.anim.bfres.zs"))), out)
    };
    rom.unread.insert("Model/Enemy_9.anim.bfres.zs".to_owned());
    assert_eq!(start(&rom).0, None);
    rom.unread.clear();
    rom.unread_once.lock().unwrap().insert("Model/Enemy_9.anim.bfres.zs".to_owned());
    rom.originals.lock().unwrap().clear();
    let (made, out) = start(&rom);
    // (it is the seventh: seven more at most are read ahead of it, then it again and those after it in order)
    let mut read = rom.originals.lock().unwrap().clone();
    read.retain(|f| f.ends_with(".anim.bfres.zs"));
    let again = read.iter().rposition(|f| f == "Model/Enemy_9.anim.bfres.zs").unwrap();
    assert!((7..=14).contains(&again), "{read:?}");
    let rest: Vec<String> = (0..10).rev().map(|n| format!("Model/Enemy_{n}.anim.bfres.zs")).collect();
    assert_eq!(read[again..], rest);
    let made = made.unwrap();
    let named: Vec<String> = (0..16).rev().filter(|n| *n != 12).map(|n| format!("{word}_Moves_C{n}")).collect();
    let check = anim_check(&made, None).unwrap();
    assert_eq!((check.count, &check.names[..]), (15, &named[..]));
    let notes = String::from_utf8(disk.get(out.join("notes.txt")).unwrap()).unwrap();
    assert_eq!(notes.matches("is left out").count(), 1, "{notes}");
    assert!(notes.contains("the game has no Model/Enemy_12.anim.bfres.zs"), "{notes}");
}

/// The mod `mooki/boots`, whose character `N` names the animation file `Boss` a mod makes.
fn names_boss(disk: &MemDisk) {
    let def = r#"actor {"id": "N", "from": "Npc_Walker", "animations": [{"made": "Boss"}]}"#;
    content_mod(disk, "mooki/boots", def, "\"content.add\"");
}

/// Whether the character `name`'s pack and its row, as the layers serve them, name an animation file (not without them).
fn animations_named(layers: &content::layers::Layers, disk: &MemDisk, name: &str) -> [bool; 2] {
    use content::byml::{Document, Node};
    let (Some(pack), Some(table)) =
        (served(layers, disk, &format!("Pack/Actor/{name}.pack.zs")), served(layers, disk, ACTOR_INFO))
    else {
        return [false; 2];
    };
    let (component, _) = content::pack::component(&pack, name, "Animation").unwrap();
    let list = |n: Option<&Node>| {
        n.and_then(|n| n.get("AnimationResources")).and_then(Node::as_array).is_some_and(|l| !l.is_empty())
    };
    let table = Document::read(&table).unwrap();
    let rows = table.root.as_ref().and_then(Node::as_array).unwrap();
    let row = rows.iter().find(|r| r.get("__RowId").and_then(Node::text) == Some(name));
    [list(component.root.as_ref()), list(Some(row.expect("its row")))]
}

/// Whether the row of `name` (of `Boss`'s mod, above) names the file as the view reads it, which the merge's component
/// and row must both say too; and what the view read.
fn view_names_boss(l: &mut Loader, rom: &DiskRom, name: &str) -> (bool, Vec<content::plan::Read>) {
    use crate::services::host::{ReadJob, StageReader as _};
    let job = ReadJob::Row { table: "ActorInfo".to_owned(), key: name.to_owned() };
    let sources = l.layer_sources();
    let view = || super::view::StageView::new(rom.stage(), Arc::clone(&rom.disk) as Arc<dyn Disk>, &sources);
    let first = view();
    let row = first.read(&job).unwrap().expect("the actor's row");
    let reads = first.take_reads();
    assert_eq!(view().changed(&reads), None);
    let layers = content::layers::Layers::new();
    l.publish_layers(&layers, Some(rom), None);
    let named = row.contains("\"Boss\"");
    assert_eq!(animations_named(&layers, &rom.disk, name), [named; 2], "{row}");
    (named, reads)
}

/// The row of an actor above with an animation file its mod makes names that file in the view only while a layer has
/// it, as the merge serves the row, whole or made by an asset patch; what was read is otherwise once that changes. A
/// file a typed patch makes at the path, of the very table that is read, is none.
#[test]
fn the_view_leaves_out_an_animation_file_that_is_not_there_as_the_merge_does() {
    use content::binpatch::{Given, Kind, make_from};
    const OWN: &str = "Model/Own.anim.bfres.zs";
    const AT: &str = "/p/mods/mooki/boots/romfs/Model/Boss.anim.bfres.zs";
    let disk = Arc::new(MemDisk::new());
    names_boss(&disk);
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/boots\",\"granted\":[\"content.add\"]}]}");
    disk.put(
        "/p/mods/mooki/boots/patches/boss.json",
        format!(
            r#"{{"target": "Model/Boss.anim.bfres.zs", "from": "{ACTOR_INFO}",
                "rows": [{{"op": "set", "key": "Npc_Walker", "path": "Size", "value": 2}}]}}"#
        ),
    );
    let rom = walker_game(&disk);
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1, "{}", l.rows()[0].content_note);
    let name = stage.content_resolve(&ModId::new("mooki/boots"), ":N").expect("the stage's name");
    let mut named = || view_names_boss(&mut l, &rom, &name);
    let patch =
        |of: &[u8]| make_from(&[Given { kind: Kind::Game, path: OWN, data: of }], b"the mod's animation file").unwrap();

    let (there, absent) = named();
    assert!(!there, "a typed patch's file is not counted");
    disk.put(AT, "x");
    let (there, whole) = named();
    assert!(there && whole != absent, "the file put in later: read otherwise");
    assert!(disk.remove_file(Path::new(AT)));
    let other = AT.replace("Boss", "BOSS");
    disk.put(&other, "x");
    assert!(!named().0, "a file whose name has other capital letters is not it");
    assert!(disk.remove_file(Path::new(&other)));
    let other = format!("{other}.lspatch");
    disk.put(&other, patch(&rom.game[OWN]));
    assert!(!named().0, "nor is one a patch makes");
    assert!(disk.remove_file(Path::new(&other)));
    disk.put(format!("{AT}.lspatch"), patch(&rom.game[OWN]));
    let (there, patched) = named();
    assert!(there && patched != absent && patched != whole, "a patch that makes it");
    disk.put(format!("{AT}.lspatch"), patch(b"the file of another game version"));
    let (there, refused) = named();
    assert!(!there && refused != patched, "the patch refused");
    assert!(disk.remove_file(Path::new(&format!("{AT}.lspatch"))));
    disk.put(format!("{AT}.LSPATCH"), patch(&rom.game[OWN]));
    assert!(named().0, "a patch's own ending is in any case");
}

/// An alias's copy keeps the alias's spelling under a patch of it that is spelled otherwise, applied or refused: that
/// is the file's name, to the view and to the merge.
#[test]
fn a_patch_of_an_aliass_copy_leaves_the_copys_spelling() {
    const OWN: &str = "Model/Own.anim.bfres.zs";
    for (alias, patch, there) in [("Boss", "BOSS", true), ("BOSS", "Boss", false)] {
        for of in [&b"the game's animation file"[..], b"the file of another game version"] {
            let disk = Arc::new(MemDisk::new());
            let def = format!(
                "alias {{\"from\": \"{OWN}\", \"to\": \"Model/{alias}.anim.bfres.zs\"}}\n\
                 actor {{\"id\": \"N\", \"from\": \"Npc_Walker\", \"animations\": [{{\"made\": \"Boss\"}}]}}"
            );
            content_mod(&disk, "mooki/boots", &def, "\"content.add\"");
            disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/boots\",\"granted\":[\"content.add\"]}]}");
            disk.put(
                format!("/p/mods/mooki/boots/romfs/Model/{patch}.anim.bfres.zs.lspatch"),
                content::binpatch::make(of, b"the mod's animation file").unwrap(),
            );
            let rom = walker_game(&disk);
            let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
            let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
            let mut l = Loader::new(config(&disk, &[]));
            l.scan();
            assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1, "{}", l.rows()[0].content_note);
            let name = stage.content_resolve(&ModId::new("mooki/boots"), ":N").expect("the stage's name");
            assert_eq!(view_names_boss(&mut l, &rom, &name).0, there, "alias {alias}, patch {patch}");
        }
    }
}

/// A table only a mod above adds is read by name, as the game's reader reads it (`longshot-game::reader`'s
/// `a_table_a_mods_layer_adds_is_read`, the same table): both find the tables by `served::table_files`.
#[test]
fn a_table_a_mod_above_adds_is_read_by_both_readers() {
    use crate::services::host::{ReadJob, StageReader as _};
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "a");
    disk.put("/p/mods/a/romfs/RSDB/ModTable.Product.100.rstbl.byml.zs", table(&["Mod_Row"]));
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"local/a\",\"on\":true}]}");
    let rom = boots_game(&disk);
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let sources = l.layer_sources();
    let job = ReadJob::Row { table: "ModTable".to_owned(), key: "Mod_Row".to_owned() };
    let game = super::view::StageView::new(rom.stage(), Arc::clone(&disk) as Arc<dyn Disk>, &[]);
    assert_eq!(game.read(&job).unwrap_err().0, crate::error::ErrorClass::UnknownName, "the game has no such table");
    let above = super::view::StageView::new(rom.stage(), Arc::clone(&disk) as Arc<dyn Disk>, &sources);
    assert!(above.read(&job).unwrap().is_some(), "the mod above's new table is read");
}

/// A file a mod above makes from another (a patch's `from`) is read, found and listed by the view as the merge serves
/// it, in either order of the mods that patch the two; and what it is made from is in what was read (#4528 review 8819).
#[test]
fn a_file_a_mod_above_makes_from_another_is_read_and_listed() {
    use crate::services::host::{ReadJob, StageReader as _};
    use crate::services::served::Served as _;
    const NEW: &str = "RSDB/ActorInfo.Product.990.rstbl.byml.zs";
    const COPY: &str = "RSDB/New/Copy.rstbl.byml.zs";
    let new = |target: &str, from: &str, size: i64| {
        let target = format!("\"target\": \"{target}\", \"from\": \"{from}\"");
        size_patch("Enemy_Octorok", size).replace(&format!("\"target\": \"{ACTOR_INFO}\""), &target)
    };
    for (makes, patches) in [("a", "b"), ("b", "a")] {
        let disk = Arc::new(MemDisk::new());
        for m in ["a", "b"] {
            files_mod(&disk, m);
        }
        disk.put(format!("/p/mods/{makes}/patches/new.json"), new(NEW, ACTOR_INFO, 7));
        disk.put(format!("/p/mods/{makes}/patches/copy.json"), new(COPY, NEW, 8));
        // (none of its ops applies; one made from itself: neither is a file)
        disk.put(
            format!("/p/mods/{makes}/patches/no.json"),
            new("RSDB/No.byml.zs", ACTOR_INFO, 1).replace("Octorok", "No"),
        );
        disk.put(format!("/p/mods/{makes}/patches/loop.json"), new("RSDB/L1.byml.zs", "RSDB/L2.byml.zs", 1));
        disk.put(format!("/p/mods/{makes}/patches/loop2.json"), new("RSDB/L2.byml.zs", "RSDB/L1.byml.zs", 1));
        let source = format!("/p/mods/{patches}/patches/source.json");
        disk.put(&source, size_patch("Item_Boots_Iron", 6));
        disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"local/a\",\"on\":true},{\"id\":\"local/b\",\"on\":true}]}");
        let rom = boots_game(&disk);
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        let layers = content::layers::Layers::new();
        l.publish_layers(&layers, Some(&rom), None);
        let sources = l.layer_sources();
        let view = || super::view::StageView::new(rom.stage(), Arc::clone(&disk) as Arc<dyn Disk>, &sources);
        let first = view();
        for (path, octorok) in [(NEW, 7), (COPY, 8)] {
            assert!(first.exists(path), "{path} is there");
            let seen = first.file(path).unwrap_or_else(|| panic!("{path} is read"));
            assert_eq!(
                *seen,
                served(&layers, &disk, path).expect("the merge makes it"),
                "{path}: as the merge serves it"
            );
            assert_eq!((size_in(&seen, "Enemy_Octorok"), size_in(&seen, "Item_Boots_Iron")), (Some(octorok), Some(6)));
        }
        let mut added: Vec<(String, bool)> = first.folder("RSDB").unwrap();
        added.retain(|(n, _)| !rom.game.contains_key(&format!("RSDB/{n}")));
        added.sort();
        let mut merged: Vec<_> = layers.dir_extras("RSDB", None).into_iter().map(|e| (e.name, e.is_dir)).collect();
        merged.sort();
        assert_eq!(added, [("ActorInfo.Product.990.rstbl.byml.zs".to_owned(), false), ("New".to_owned(), true)]);
        assert_eq!(added, merged, "the folder's listing agrees with the merge's");
        assert!(!first.exists("RSDB/No.byml.zs") && !first.exists("RSDB/L1.byml.zs"));
        // (the newest table is the one read by name)
        let boots = ReadJob::Row { table: "ActorInfo".to_owned(), key: "Item_Boots_Iron".to_owned() };
        assert!(first.read(&boots).unwrap().is_some());
        let reads = first.take_reads();
        assert_eq!(view().changed(&reads), None);
        disk.put(&source, size_patch("Item_Boots_Iron", 5));
        assert!(view().changed(&reads).is_some(), "a patch of what it is made from: read otherwise");
    }
}

/// Files made one from another, up to the most the merge follows and one past it: the view makes those the merge makes,
/// in whatever order they are read or listed. (The view kept the files made last, and made the one past the end from the
/// one before it once that had been read.)
#[test]
fn a_chain_of_new_files_ends_where_the_merges_does_whatever_was_read_before() {
    use crate::services::served::Served as _;
    let most = content::patch::FROM_MAX;
    let link = |n: usize| if n == 0 { ACTOR_INFO.to_owned() } else { format!("RSDB/New/Link{n:02}.rstbl.byml.zs") };
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "a");
    for n in 1..=most + 1 {
        let target = format!("\"target\": \"{}\", \"from\": \"{}\"", link(n), link(n - 1));
        let size = i64::try_from(n).unwrap();
        let text = size_patch("Enemy_Octorok", size).replace(&format!("\"target\": \"{ACTOR_INFO}\""), &target);
        disk.put(format!("/p/mods/a/patches/{n:02}.json"), text);
    }
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"local/a\",\"on\":true}]}");
    let rom = boots_game(&disk);
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let layers = content::layers::Layers::new();
    l.publish_layers(&layers, Some(&rom), None);
    let sources = l.layer_sources();
    let (last, past) = (link(most), link(most + 1));
    let merged = served(&layers, &disk, &last).expect("the merge makes the last");
    assert!(served(&layers, &disk, &past).is_none(), "and not the one past it");
    for order in [[&last, &past], [&past, &last]] {
        for listed_first in [false, true] {
            let view = super::view::StageView::new(rom.stage(), Arc::clone(&disk) as Arc<dyn Disk>, &sources);
            let list = || view.folder("RSDB/New").map_or(0, |l| l.len());
            if listed_first {
                assert_eq!(list(), most);
            }
            for rel in order {
                let want = (*rel == last).then_some(&merged);
                assert_eq!(view.file(rel).as_deref(), want, "{rel}, read in the order {order:?}");
                assert_eq!(view.exists(rel), want.is_some(), "{rel}");
            }
            assert_eq!(list(), most, "the folder lists what the merge makes");
        }
    }
}

/// A kept plan is not taken on another game build, though every file it read keeps its size: a game update reads
/// otherwise with no game file read.
#[test]
fn a_game_update_that_keeps_the_files_sizes_runs_the_reader_again() {
    let disk = Arc::new(MemDisk::new());
    ordered_mods(&disk);
    let mut rom = boots_game(&disk);
    rom.build = "0123abcd".to_owned();
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let runs = |run: &Declares| run.ran.iter().filter(|r| *r == "me/reader").count();
    ordered_start(&disk, &rom, &mut run);
    ordered_start(&disk, &rom, &mut run);
    assert_eq!(runs(&run), 1, "the same game: the plan is taken");
    rom.build = "4567cdef".to_owned();
    ordered_start(&disk, &rom, &mut run);
    assert_eq!(runs(&run), 2, "another build of the game: its module runs again");
    ordered_start(&disk, &rom, &mut run);
    assert_eq!(runs(&run), 2);
}

/// A map is found where the merge serves it: an asset patch of it in an earlier `Banc/` folder whose game file is not
/// there serves nothing (the merge passes over it), so the map's file in a later folder is the one read. The patch is
/// in what was read: changed, it reads otherwise.
#[test]
fn an_asset_patch_that_serves_nothing_does_not_hide_a_map() {
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "a");
    let patch = "/p/mods/a/romfs/Banc/F1/M_Dynamic.bcett.byml.zs.lspatch";
    disk.put(patch, "not a patch of this game");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"local/a\",\"on\":true}]}");
    let mut rom = DiskRom { disk: Arc::clone(&disk), ..Default::default() };
    rom.game.insert("Banc/F1/Other.bin".to_owned(), b"x".to_vec());
    rom.game.insert("Banc/F2/M_Dynamic.bcett.byml.zs".to_owned(), b"x".to_vec());
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let sources = l.layer_sources();
    let view = |rom: &DiskRom| super::view::StageView::new(rom.stage(), Arc::clone(&disk) as Arc<dyn Disk>, &sources);
    let first = view(&rom);
    let files = crate::services::served::map_files(&first, "M").unwrap();
    assert_eq!(files, [("dynamic", "Banc/F2/M_Dynamic.bcett.byml.zs".to_owned())], "the later folder's, as merged");
    let reads = first.take_reads();
    assert!(reads.iter().any(|r| r.target == "Banc/F1/M_Dynamic.bcett.byml.zs"), "the patch's path is read");
    assert_eq!(view(&rom).changed(&reads), None);
    disk.put(patch, "another patch, of another size");
    assert_eq!(view(&rom).changed(&reads), Some("Banc/F1/M_Dynamic.bcett.byml.zs"), "the patch changed");
}

/// The modules of one staging pass share the patch folders read: two readers below a mod read its patch once.
#[test]
fn a_staging_pass_reads_each_patch_file_once() {
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "above");
    disk.put("/p/mods/above/patches/size.json", size_patch("Enemy_Octorok", 5));
    let perms = "\"content.read\", \"content.patch\"";
    content_mod(&disk, "me/b", "copy {\"from\": \"Enemy_Octorok\", \"to\": \"Item_Boots_Iron\"}", perms);
    content_mod(&disk, "me/c", "copy {\"from\": \"Enemy_Octorok\", \"to\": \"Item_Boots_Iron\"}", perms);
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"local/above\",\"on\":true},{\"id\":\"me/b\",\"granted\":[\"content.read\",\
         \"content.patch\"]},{\"id\":\"me/c\",\"granted\":[\"content.read\",\"content.patch\"]}]}",
    );
    let rom = boots_game(&disk);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 2);
    assert_eq!(reads_of(&run), ["5", "5"]);
    let above = Path::new("/p/mods/above/patches/size.json");
    let n = rom.host_reads.lock().unwrap().iter().filter(|p| p.as_path() == above).count();
    assert_eq!(n, 1, "read once for both modules");
}

/// A pass indexes each patch folder by its patches' targets, read alone: a module's read parses only the patches of
/// the file it reads, and a kept plan's check (which hashes their texts) parses none.
#[test]
fn a_staging_pass_parses_only_the_patches_a_read_needs() {
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "above");
    disk.put("/p/mods/above/patches/size.json", size_patch("Enemy_Octorok", 5));
    for n in 0..3 {
        disk.put(
            format!("/p/mods/above/patches/other{n}.json"),
            format!(
                "{{\"target\": \"UI/other{n}.bgyml\", \"ops\": [{{\"op\": \"set\", \"path\": \"A\", \"value\": 1}}]}}"
            ),
        );
    }
    let perms = "\"content.read\", \"content.patch\"";
    content_mod(&disk, "me/b", "copy {\"from\": \"Enemy_Octorok\", \"to\": \"Item_Boots_Iron\"}", perms);
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"local/above\",\"on\":true},{\"id\":\"me/b\",\"granted\":[\"content.read\",\
         \"content.patch\"]}]}",
    );
    let rom = boots_game(&disk);
    let parsed = || super::view::PARSED.with(std::cell::Cell::get);
    let stage = |run: &mut Declares| {
        let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        let before = parsed();
        assert_eq!(l.content_stage(&mut services, run, rom.stage()), 1);
        parsed() - before
    };
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    assert_eq!(stage(&mut run), 1, "the actor table's patch alone");
    assert_eq!(reads_of(&run), ["5"]);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    assert_eq!(stage(&mut run), 0, "the kept plan's check parses no patch");
    assert!(run.ran.is_empty(), "its plan was kept");
}

// ---- hot reload's rebuild of the layers

/// The game's parts a rebuild needs, over the test's disk and layers.
struct TestLayers {
    layers: &'static content::layers::Layers,
    rom: DiskRom,
}

impl super::LayersHost for TestLayers {
    fn layers(&self) -> &content::layers::Layers {
        self.layers
    }
    fn rom(&self) -> &dyn content::merge::Rom {
        &self.rom
    }
    fn stage_rom(&self) -> Arc<dyn content::merge::Rom> {
        self.rom.stage()
    }
    fn sizes(&self) -> Option<&dyn content::restbl::SizeHost> {
        None
    }
    fn stage(&self, loader: &mut Loader, id: &str) -> bool {
        let mut stage = Services::for_tests(Arc::clone(&self.rom.disk) as Arc<dyn Disk>);
        let mut run = Declares { disk: Arc::clone(&self.rom.disk), ran: Vec::new() };
        loader.content_stage_one(&mut stage, &mut run, self.rom.stage(), id)
    }
}

#[test]
fn a_changed_folder_rebuilds_the_layers_while_the_game_runs() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/romfs/UI/x.bin", "one");
    disk.put("/p/mods/a/romfs/UI/kept.bin", "same");
    disk.put("/p/mods/b/romfs/UI/other.bin", "b");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let rom = DiskRom { disk: Arc::clone(&disk), ..Default::default() };
    l.publish_layers(&LAYERS, Some(&rom), None);
    l.set_layers_host(Box::new(TestLayers { layers: &LAYERS, rom }));
    assert_eq!(served(&LAYERS, &disk, "UI/x.bin").as_deref(), Some(&b"one"[..]));
    // (the game opened it: a change of it is noted)
    let _ = LAYERS.resolve("UI/x.bin");
    disk.put("/p/mods/a/romfs/UI/x.bin", "three");
    disk.put("/p/mods/a/romfs/UI/new.bin", "added");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.start(&main, &mut services);
    assert_eq!(l.hot_layers(&mut services, &[PathBuf::from("/p/mods/a")]), Some(2), "the changed file and the new one");
    assert_eq!(served(&LAYERS, &disk, "UI/x.bin").as_deref(), Some(&b"three"[..]), "served anew from its next load");
    assert_eq!(served(&LAYERS, &disk, "UI/new.bin").as_deref(), Some(&b"added"[..]));
    assert!(crate::services::restart_note::RESTART_NOTE.due(), "said");
    // (the Mods tab moved a mod since the start: the change waits for the next start)
    l.tab().edit(Edit::Move { id: "local/b".into(), up: true });
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    disk.put("/p/mods/a/romfs/UI/gone.bin", "x");
    assert_eq!(l.hot_layers(&mut services, &[PathBuf::from("/p/mods/a")]), None);
    assert!(served(&LAYERS, &disk, "UI/gone.bin").is_none(), "the start's layers stay as they were");
    assert!(served(&LAYERS, &disk, "UI/x.bin").is_some());
}

// The control bridge and the services share one process-wide waiting trip.
static TRAVEL: Mutex<()> = Mutex::new(());

/// One reply, not just a promise dropped and its outstanding count decremented.
fn travel_reply(main: &MainThread, to: &crate::call::Settlements) -> serde_json::Value {
    let answers = to.take(main);
    let [(1, crate::call::Settled::Whole(Ok(Value::Json(result))))] = answers.as_slice() else {
        panic!("expected exactly one settlement, got {answers:?}");
    };
    serde_json::from_str(result.as_str()).unwrap()
}

#[test]
fn guarded_travel_is_withdrawn_before_the_loaders_permission_callbacks() {
    use crate::call::Settlements;
    use game_core::travel::{TicketState, cancel, ticket_state};
    let _guard = TRAVEL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let disk = Arc::new(MemDisk::new());
    for id in ["a/on", "b/on"] {
        add_script(&disk, id, "multiplayer = \"all\"\noptionalPermissions = [\"state.write\"]\n");
    }
    disk.put(
        "/p/profile.json",
        r#"{"v":1,"mods":[{"id":"a/on","on":true,"granted":["state.write"]},
                          {"id":"b/on","on":true,"granted":["state.write"]}]}"#,
    );
    let main = MainThread::for_tests();
    let (mut l, mut services) = started_on(&disk, config(&disk, &[]));
    let refused = |to: &Settlements| {
        let reply = travel_reply(&main, to);
        assert_eq!(reply["done"], false);
        assert!(reply["map"].is_null());
        assert!(reply["why"].is_string());
    };
    let runner = "tests:a/on";
    services.perms.get_mut().runner_of(runner, "a/on", crate::perms::Grants::default());
    for (owner, expected) in [
        (Some("a/on"), TicketState::Gone),
        (Some(runner), TicketState::Gone),
        (Some("b/on"), TicketState::Waiting),
        (None, TicketState::Waiting),
    ] {
        let (t, replies) = services.waiting_travel(owner, false);
        let mut scripts = Scripts { observe_travel: Some(t), ..Scripts::default() };
        for on in [false, true] {
            l.tab().edit(Edit::Permission { id: "a/on".into(), name: "state.write".into(), on });
        }
        l.frame(&main, &mut services, &mut scripts);
        assert!(services.holds(&ModId::new("a/on"), "state.write"));
        assert_eq!(scripts.at_permission, [expected.clone(), expected], "{owner:?}");
        cancel(t);
        services.world_step(&main);
        refused(&replies);
    }
    let (replaced_runner, former) = services.waiting_travel(Some(runner), false);
    services.perms.get_mut().runner_of(runner, "a/on", crate::perms::Grants::default());
    services.world_step(&main);
    assert_eq!(ticket_state(replaced_runner), TicketState::Gone);
    refused(&former);
    let (expiring, timeout) = services.waiting_travel(Some("a/on"), true);
    services.world_step(&main);
    assert_eq!(ticket_state(expiring), TicketState::Gone);
    refused(&timeout);
    let (old, replaced) = services.waiting_travel(Some("a/on"), true);
    let (new, live) = services.waiting_travel(Some(runner), false);
    services.world_step(&main);
    assert_eq!(ticket_state(old), TicketState::Gone);
    refused(&replaced);
    assert_eq!(ticket_state(new), TicketState::Waiting);
    services.mod_stopped(&main, &ModId::new("b/on"));
    assert_eq!(ticket_state(new), TicketState::Waiting);
    assert_eq!(live.outstanding(), 1);
    let run = services.perms.borrow().runner_run(runner).expect("live runner");
    services.mod_stopped(&main, &ModId::new("a/on"));
    assert_eq!(services.perms.borrow().runner_run(runner), Some(run));
    assert_eq!(ticket_state(new), TicketState::Gone);
    services.world_step(&main);
    refused(&live);
    services.world_step(&main);
    assert!(live.take(&main).is_empty());
}

#[test]
fn guarded_travel_already_taken_still_answers_the_runner_after_its_parent_stops() {
    use crate::perms::Grants;
    use game_core::travel::{Outcome, TicketState, cancel, fake_answer, ticket_state};
    let _guard = TRAVEL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let disk = Arc::new(MemDisk::new());
    add_script(&disk, "a/on", "");
    add_script(&disk, "b/on", "");
    disk.put("/p/profile.json", r#"{"v":1,"mods":[{"id":"a/on","on":true},{"id":"b/on","on":true}]}"#);
    let main = MainThread::for_tests();
    let (_, mut s) = started_on(&disk, config(&disk, &[]));
    let runner = "tests:a/on";
    s.perms.get_mut().runner_of(runner, "a/on", Grants::from_names(["state.write"]));
    let run = s.perms.borrow().runner_run(runner).expect("live runner");
    s.perms.get_mut().runner_setup(runner, true);
    let (sent, live) = s.waiting_travel(Some(runner), false);
    s.perms.get_mut().runner_setup(runner, false);
    let taken = fake_answer(Outcome::Sent { map: "field".into(), accepted: true });
    assert_eq!(taken, Some((sent, game_core::travel::Ask::Age { adult: true })));
    let (other, pending) = s.waiting_travel(None, false);
    s.mod_stopped(&main, &ModId::new("a/on"));
    assert_eq!(s.perms.borrow().runner_run(runner), Some(run));
    s.world_step(&main);
    assert_eq!(travel_reply(&main, &live), serde_json::json!({"done":true, "map":"field", "why":null}));
    assert_eq!(ticket_state(other), TicketState::Waiting);
    assert_eq!(pending.outstanding(), 1);
    cancel(other);
    s.world_step(&main);
    assert_eq!(travel_reply(&main, &pending)["done"], false);
    assert!(live.take(&main).is_empty());
}

#[test]
fn guarded_travel_keeps_only_its_own_runners_setup_grant() {
    use crate::perms::Grants;
    use game_core::travel::{TicketState, ticket_state};
    let _guard = TRAVEL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let disk = Arc::new(MemDisk::new());
    add_script(&disk, "a/on", "");
    disk.put("/p/profile.json", r#"{"v":1,"mods":[{"id":"a/on","on":true}]}"#);
    let main = MainThread::for_tests();
    let (_, mut s) = started_on(&disk, config(&disk, &[]));
    let runner = "tests:a/on";
    let setup = Grants::from_names(["state.write"]);
    s.perms.get_mut().runner_of(runner, "a/on", setup.clone());
    assert!(!s.holds(&ModId::new(runner), "state.write"));
    let (plain, denied) = s.waiting_travel(Some(runner), false);
    s.world_step(&main);
    assert_eq!(ticket_state(plain), TicketState::Gone, "no borrowed grant for ordinary test code");
    assert_eq!(travel_reply(&main, &denied)["done"], false);
    s.perms.get_mut().runner_setup(runner, true);
    let (old, former) = s.waiting_travel(Some(runner), false);
    s.perms.get_mut().runner_setup(runner, false);
    s.world_step(&main);
    assert_eq!(ticket_state(old), TicketState::Waiting, "the setup that asked still runs");
    s.perms.get_mut().runner_of(runner, "a/on", setup);
    s.world_step(&main);
    assert_eq!(ticket_state(old), TicketState::Gone);
    assert_eq!(travel_reply(&main, &former)["done"], false);
    s.perms.get_mut().runner_setup(runner, true);
    let (own, stopped) = s.waiting_travel(Some(runner), false);
    s.perms.get_mut().runner_setup(runner, false);
    s.mod_stopped(&main, &ModId::new(runner));
    assert_eq!(ticket_state(own), TicketState::Gone);
    assert_eq!(stopped.outstanding(), 0, "the recipient itself is gone");
    assert!(stopped.take(&main).is_empty());
}

/// A file the game opened before a map load, changed after it: noted as one that may need a restart, and nothing asks
/// the game for a map change to show it (dev mode's reload did, which could start a story event: Longshot #3148).
#[test]
fn a_file_changed_after_a_map_load_is_noted_and_takes_no_one_to_a_map() {
    let _guard = TRAVEL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    use crate::services::restart_note::RestartNote;
    use game_api::state::MapEvent;
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    static NOTE: RestartNote = RestartNote::new();
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/romfs/UI/kept.bin", "one");
    profile(&disk, &[("local/a", true)]);
    let (main, mut services, mut l, mut s) = running_layers(&disk, &LAYERS);
    l.restart_note = &NOTE;
    let _ = LAYERS.resolve("UI/kept.bin");
    services.map_event(&main, &mut s, MapEvent::Loading { from: "Field".into() }, 1);
    services.map_event(&main, &mut s, MapEvent::Loaded { map: "Woods".into(), from: "Field".into() }, 2);
    assert!(!NOTE.due(), "nothing changed yet");
    // (the game's map changes are asked of one queue, each ask one ticket: two of the test's own in a row mean no other)
    game_core::travel::fake::alone();
    let before = game_core::travel::ask_teleport(0).expect("a ticket");
    disk.put("/p/mods/a/romfs/UI/kept.bin", "three");
    assert_eq!(l.hot_layers(&mut services, &[PathBuf::from("/p/mods/a")]), Some(1));
    for _ in 0..4 {
        l.frame(&main, &mut services, &mut s);
    }
    assert!(NOTE.due(), "said, though opened on the map before");
    let after = game_core::travel::ask_teleport(0).expect("a ticket");
    assert_eq!(after.0, before.0 + 1, "no map change was asked in between");
    game_core::travel::cancel(after);
}

/// A game running over `disk` with its layers in `layers`.
fn running_layers(
    disk: &Arc<MemDisk>,
    layers: &'static content::layers::Layers,
) -> (MainThread, Services, Loader, Scripts) {
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(disk, &[]));
    l.scan();
    let rom = DiskRom { disk: Arc::clone(disk), ..Default::default() };
    l.publish_layers(layers, Some(&rom), None);
    l.set_layers_host(Box::new(TestLayers { layers, rom }));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    for _ in 0..2 {
        l.frame(&main, &mut services, &mut s);
    }
    (main, services, l, s)
}

#[test]
fn a_files_mod_is_added_switched_and_removed_while_the_game_runs() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    profile(&disk, &[]);
    disk.put("/p/mods/readme.txt", "x");
    let (main, mut services, mut l, mut s) = running_layers(&disk, &LAYERS);
    disk.put("/p/mods/grass/romfs/UI/x.bin", "grass");
    disk.put("/p/mods/a/data/mod.toml", "id = \"a/data\"\nname = \"d\"\nversion = \"1.0.0\"\napi = \"0.3\"\n");
    disk.put("/p/mods/a/data/romfs/UI/y.bin", "data");
    changed_now(&mut l, &main, &mut services, &mut s);
    for id in ["local/grass", "a/data"] {
        assert!(row(&l, id).live, "{id}: {}", note(&l, id));
    }
    for id in ["local/grass", "a/data"] {
        switch(&mut l, &main, &mut services, &mut s, id, true);
    }
    assert_eq!(served(&LAYERS, &disk, "UI/x.bin").as_deref(), Some(&b"grass"[..]));
    assert_eq!(served(&LAYERS, &disk, "UI/y.bin").as_deref(), Some(&b"data"[..]));
    assert!(note(&l, "local/grass").contains("served from their next load"), "{}", note(&l, "local/grass"));
    assert_eq!(l.changed(), 0, "no restart offered");
    assert!(
        l.take_served_changed(),
        "the files served changed, with no texture pack on: a recolour is worked out again"
    );
    assert!(!l.take_textures_changed(), "...but no pack is read again");
    assert!(!l.take_served_changed(), "asked once a change");
    switch(&mut l, &main, &mut services, &mut s, "local/grass", false);
    assert!(served(&LAYERS, &disk, "UI/x.bin").is_none(), "the game's own again");
    assert!(l.take_served_changed(), "switched off: served anew");
    assert_eq!(served(&LAYERS, &disk, "UI/y.bin").as_deref(), Some(&b"data"[..]));
    remove_tree(&disk, Path::new("/p/mods/a"));
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(served(&LAYERS, &disk, "UI/y.bin").is_none());
    assert_eq!(ids(&l), ["local/grass"]);
    assert_eq!(l.changed(), 0);
}

#[test]
fn a_mod_added_while_the_game_runs_goes_above_one_that_loads_last() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    profile(&disk, &[]);
    disk.put("/p/mods/r/mod.toml", "id = \"r/rando\"\nname = \"r\"\nversion = \"1.0.0\"\norder = \"last\"\n");
    disk.put("/p/mods/r/romfs/UI/x.bin", "rando");
    let (main, mut services, mut l, mut s) = running_layers(&disk, &LAYERS);
    switch(&mut l, &main, &mut services, &mut s, "r/rando", true);
    disk.put("/p/mods/grass/romfs/UI/x.bin", "grass");
    changed_now(&mut l, &main, &mut services, &mut s);
    switch(&mut l, &main, &mut services, &mut s, "local/grass", true);
    assert_eq!(ids(&l), ["local/grass", "r/rando"]);
    assert_eq!(served(&LAYERS, &disk, "UI/x.bin").as_deref(), Some(&b"rando"[..]));
    // (the place it joined at is not a reorder of the player's: nothing waits for a restart, and files still rebuild)
    assert!(!l.layers_changed(), "the join is no change of the order since the start");
    assert_eq!(l.changed(), 0, "no restart offered");
    disk.put("/p/mods/grass/romfs/UI/y.bin", "later");
    assert!(l.hot_layers(&mut services, &[PathBuf::from("/p/mods/grass")]).is_some(), "the layers rebuild");
    assert_eq!(served(&LAYERS, &disk, "UI/y.bin").as_deref(), Some(&b"later"[..]));
}

/// `order` is read from the copy that loads: the one at the id's place, not a newer one elsewhere that is left out.
#[test]
fn order_is_read_from_the_copy_that_loads() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/r/rando/mod.toml", "id = \"r/rando\"\nname = \"r\"\nversion = \"1.0.0\"\n");
    disk.put("/p/mods/copy/mod.toml", "id = \"r/rando\"\nname = \"r\"\nversion = \"2.0.0\"\norder = \"last\"\n");
    disk.put("/p/mods/grass/romfs/UI/x.bin", "grass");
    profile(&disk, &[("r/rando", true), ("local/grass", true)]);
    let (_main, _services, l, _s) = running_layers(&disk, &LAYERS);
    assert_eq!(ids(&l), ["r/rando", "local/grass"]);
}

/// All or nothing: a file the running game has no room for keeps its whole mod out until a start (here every file:
/// the start's size table cannot be checked).
#[test]
fn a_files_mod_the_game_has_no_room_for_waits_whole_for_the_next_start() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/grass/romfs/UI/x.bin", "grass");
    profile(&disk, &[("local/grass", false)]);
    let (main, mut services, mut l, mut s) = running_layers(&disk, &LAYERS);
    l.start_sizes = Some(None);
    switch(&mut l, &main, &mut services, &mut s, "local/grass", true);
    assert!(served(&LAYERS, &disk, "UI/x.bin").is_none());
    assert!(!l.loads("local/grass"));
    assert!(note(&l, "local/grass").contains("larger than what the running game made room for"));
    assert_ne!(l.changed(), 0, "the restart that applies it is offered");
    assert!(!l.layers_changed(), "and the other mods' files are still rebuilt");
    assert_eq!(switches(&disk, config(&disk, &[])), [("local/grass".to_owned(), true)], "on at the next start");
    switch(&mut l, &main, &mut services, &mut s, "local/grass", false);
    assert_eq!(l.changed(), 0, "switched off again: nothing waits");
}

/// Two emulator mods with files, both on, over `layers`.
fn two_files_mods(layers: &'static content::layers::Layers) -> (Arc<MemDisk>, MainThread, Services, Loader, Scripts) {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/romfs/UI/a.bin", "a");
    disk.put("/p/mods/a/romfs/UI/p.bin", "from a");
    disk.put("/p/mods/b/romfs/UI/p.bin", "from b");
    profile(&disk, &[("local/a", true), ("local/b", true)]);
    let (main, services, l, s) = running_layers(&disk, layers);
    (disk, main, services, l, s)
}

fn move_up(l: &mut Loader, main: &MainThread, services: &mut Services, s: &mut Scripts, id: &str) {
    l.tab().edit(Edit::Move { id: id.into(), up: true });
    for _ in 0..2 {
        l.frame(main, services, s);
    }
}

/// While something else holds the layers (here: a mod moved), a mod switched off or removed is still served: the
/// restart is offered, its row says so, and it leaves the layers once nothing holds them.
#[test]
fn a_files_mod_switched_off_while_the_layers_are_held_leaves_them_afterwards() {
    for removed in [false, true] {
        static LAYERS: [content::layers::Layers; 2] = [content::layers::Layers::new(), content::layers::Layers::new()];
        let layers = &LAYERS[usize::from(removed)];
        let (disk, main, mut services, mut l, mut s) = two_files_mods(layers);
        move_up(&mut l, &main, &mut services, &mut s, "local/b");
        if removed {
            remove_tree(&disk, Path::new("/p/mods/a"));
            changed_now(&mut l, &main, &mut services, &mut s);
        } else {
            switch(&mut l, &main, &mut services, &mut s, "local/a", false);
            assert!(note(&l, "local/a").contains("Still served until the next start"), "{}", note(&l, "local/a"));
        }
        move_up(&mut l, &main, &mut services, &mut s, "local/a");
        assert!(served(layers, &disk, "UI/a.bin").is_none(), "removed {removed}: out once nothing holds the layers");
        if !removed {
            assert_eq!(l.changed(), 0);
        }
    }
}

#[test]
fn a_files_mod_removed_while_the_layers_are_held_offers_the_restart() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let (disk, main, mut services, mut l, mut s) = two_files_mods(&LAYERS);
    move_up(&mut l, &main, &mut services, &mut s, "local/b");
    // (the move alone offers it: what is asked is that the removal still does once the move is undone and nothing
    // can be rebuilt)
    l.layers_host = None;
    move_up(&mut l, &main, &mut services, &mut s, "local/a");
    assert_eq!(l.changed(), 0);
    remove_tree(&disk, Path::new("/p/mods/a"));
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_ne!(l.changed(), 0, "its files are still served");
}

/// While the layers are held, a file of theirs that is removed (with its mod's folder, or by itself) is served as the
/// game's own at once: no open is given a path with nothing there.
#[test]
fn a_removed_file_leaves_the_held_layers_at_once() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    for id in ["a", "b", "c"] {
        disk.put(format!("/p/mods/{id}/romfs/UI/{id}.bin"), id);
    }
    profile(&disk, &[("local/a", true), ("local/b", true), ("local/c", true)]);
    let (main, mut services, mut l, mut s) = running_layers(&disk, &LAYERS);
    let at = |rel: &str| LAYERS.live().find(&content::layers::key(rel)).and_then(|e| e.served().map(Path::to_owned));
    // (two others changed places: the layers stay held once the third is gone)
    move_up(&mut l, &main, &mut services, &mut s, "local/c");
    remove_tree(&disk, Path::new("/p/mods/a"));
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(at("UI/a.bin"), None, "its mod's folder removed");
    assert!(at("UI/b.bin").is_some() && at("UI/c.bin").is_some(), "the others' stay");
    // (a file removed from a folder that stays, taken in as an edit)
    assert!(disk.remove_file(Path::new("/p/mods/b/romfs/UI/b.bin")));
    assert_eq!(l.hot_layers(&mut services, &[PathBuf::from("/p/mods/b")]), None, "still held");
    assert_eq!(at("UI/b.bin"), None, "removed by itself");
}

/// While the layers are held, a merged file made of a removed mod's files goes with them: the cache still has it.
#[test]
fn a_merged_file_of_a_removed_mod_leaves_the_held_layers() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/romfs/Pack/Made.pack.zs/one.bin", "from a");
    disk.put("/p/mods/b/romfs/Pack/Made.pack.zs/two.bin", "from b");
    disk.put("/p/mods/c/romfs/UI/c.bin", "c");
    profile(&disk, &[("local/a", true), ("local/b", true), ("local/c", true)]);
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let base = content::sarc::build(&[("one.bin", b"game"), ("two.bin", b"game")]).unwrap();
    let game = std::collections::BTreeMap::from([("Pack/Made.pack.zs".to_owned(), base)]);
    let rom = DiskRom { disk: Arc::clone(&disk), game, ..Default::default() };
    l.publish_layers(&LAYERS, Some(&rom), None);
    l.set_layers_host(Box::new(TestLayers { layers: &LAYERS, rom }));
    let (main, mut s) = (MainThread::for_tests(), Scripts::default());
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.start(&main, &mut services);
    let at = |rel: &str| LAYERS.live().find(&content::layers::key(rel)).and_then(|e| e.served().map(Path::to_owned));
    assert!(at("Pack/Made.pack.zs").is_some(), "the made pack");
    move_up(&mut l, &main, &mut services, &mut s, "local/c");
    remove_tree(&disk, Path::new("/p/mods/a"));
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(at("Pack/Made.pack.zs"), None, "it held a's member: the game's own");
    assert!(at("UI/c.bin").is_some(), "a file of no merge stays");
}

/// Switched on while the layers are held: its note says why, and it applies once they are not.
#[test]
fn a_files_mod_switched_on_while_the_layers_are_held_applies_afterwards() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let (disk, main, mut services, mut l, mut s) = two_files_mods(&LAYERS);
    switch(&mut l, &main, &mut services, &mut s, "local/a", false);
    assert!(served(&LAYERS, &disk, "UI/a.bin").is_none());
    move_up(&mut l, &main, &mut services, &mut s, "local/b");
    switch(&mut l, &main, &mut services, &mut s, "local/a", true);
    assert!(served(&LAYERS, &disk, "UI/a.bin").is_none());
    let said = note(&l, "local/a");
    assert!(said.contains("order or switches") && !said.contains("larger than"), "{said}");
    move_up(&mut l, &main, &mut services, &mut s, "local/a");
    assert!(served(&LAYERS, &disk, "UI/a.bin").is_some(), "{}", note(&l, "local/a"));
    assert_eq!(l.changed(), 0);
}

/// A mod switched off, or removed, whose file covered a larger one: neither the copy that left nor the one too large
/// is served, but the game's own, and the restart is offered.
#[test]
fn a_larger_file_uncovered_while_the_game_runs_is_the_games_own_until_the_next_start() {
    static LAYERS: [content::layers::Layers; 2] = [content::layers::Layers::new(), content::layers::Layers::new()];
    for removed in [false, true] {
        let layers = &LAYERS[usize::from(removed)];
        let (disk, main, mut services, mut l, mut s) = two_files_mods(layers);
        l.start_sizes = Some(None); // (the host has no sizes: no file fits)
        if removed {
            remove_tree(&disk, Path::new("/p/mods/b"));
            changed_now(&mut l, &main, &mut services, &mut s);
        } else {
            switch(&mut l, &main, &mut services, &mut s, "local/b", false);
        }
        assert_eq!(served(layers, &disk, "UI/p.bin"), None, "removed {removed}");
        assert_ne!(l.changed(), 0, "removed {removed}: the restart is offered");
    }
}

/// All or nothing also where the path is already held back: a mod whose own copy of it cannot be served is not added.
#[test]
fn a_files_mod_that_supplies_a_held_path_waits_whole() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let (disk, main, mut services, mut l, mut s) = two_files_mods(&LAYERS);
    l.start_sizes = Some(None);
    switch(&mut l, &main, &mut services, &mut s, "local/b", false); // (p is held)
    disk.put("/p/mods/c/romfs/UI/p.bin", "from c");
    changed_now(&mut l, &main, &mut services, &mut s);
    switch(&mut l, &main, &mut services, &mut s, "local/c", true);
    assert!(!l.loads("local/c"), "{}", note(&l, "local/c"));
}

/// A rebuild for another mod's edit does not publish a switched mod's files before they are checked whole.
#[test]
fn an_edit_elsewhere_does_not_publish_a_mod_not_checked_yet() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let (disk, _main, mut services, mut l, _s) = two_files_mods(&LAYERS);
    disk.put("/p/mods/c/romfs/UI/c.bin", "c");
    let list = l.list.clone();
    let (candidates, copies) = l.look().expect("a profile");
    l.join(&mut services, candidates, copies, &list);
    let c = l.row("local/c").expect("joined");
    l.rows[c].start_enabled = true;
    disk.put("/p/mods/a/romfs/UI/a.bin", "edited");
    assert!(l.hot_layers(&mut services, &[PathBuf::from("/p/mods/a")]).is_some());
    assert!(served(&LAYERS, &disk, "UI/c.bin").is_none());
}

#[test]
fn an_emulator_mod_that_gains_code_after_joining_is_held() {
    static LAYERS: [content::layers::Layers; 2] = [content::layers::Layers::new(), content::layers::Layers::new()];
    for (k, part) in ["exefs/a.ips", "cheats/a.txt"].into_iter().enumerate() {
        let disk = Arc::new(MemDisk::new());
        profile(&disk, &[("local/grass", true)]);
        disk.put("/p/mods/readme.txt", "x");
        let (main, mut services, mut l, mut s) = running_layers(&disk, &LAYERS[k]);
        files_mod(&disk, "grass");
        changed_now(&mut l, &main, &mut services, &mut s);
        assert!(row(&l, "local/grass").live);
        disk.put(format!("/p/mods/grass/{part}"), "x");
        changed_now(&mut l, &main, &mut services, &mut s);
        changed_now(&mut l, &main, &mut services, &mut s);
        assert!(!row(&l, "local/grass").live, "{part}: {}", note(&l, "local/grass"));
        assert_ne!(l.changed(), 0, "{part}");
    }
}

/// An edit of a late data mod's files rebuilds the layers; it does not also look at every mod again.
#[test]
fn a_late_data_mods_edit_is_not_a_rescan() {
    let disk = Arc::new(MemDisk::new());
    profile(&disk, &[("local/grass", true)]);
    disk.put("/p/mods/readme.txt", "x");
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    l.watch().start_for_tests("/p/mods", "/p/profile.json", &[]);
    files_mod(&disk, "grass");
    changed_now(&mut l, &main, &mut services, &mut s);
    disk.put("/p/mods/grass/romfs/x.bin", "edited");
    l.watch().notice_for_tests(0, "grass/romfs/x.bin");
    let _ = l.watch().settle_for_tests(crate::watch::QUIET_NS);
    let due = l.watch().frame(&main);
    assert!(!due.content.is_empty() && !due.rescan, "{due:?}");
}

/// The start read a size table, and the rebuild cannot check against it (here: the host has no sizes): every changed
/// file is held to the next start, none served anew.
#[test]
fn a_size_table_that_cannot_be_checked_holds_every_changed_file() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/romfs/UI/x.bin", "one");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let rom = DiskRom { disk: Arc::clone(&disk), ..Default::default() };
    l.publish_layers(&LAYERS, Some(&rom), None);
    l.start_sizes = Some(None);
    l.set_layers_host(Box::new(TestLayers { layers: &LAYERS, rom }));
    disk.put("/p/mods/a/romfs/UI/x.bin", "three");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.start(&main, &mut services);
    assert_eq!(l.hot_layers(&mut services, &[PathBuf::from("/p/mods/a")]), Some(0), "held, not served anew");
}

/// A rebuild that holds an archive back (here: the size table cannot be checked) keeps the file served before: the Mods
/// tab counts that one, not the archive the rebuild made of the mods' copies. Once it is served, the tab counts it.
#[test]
fn the_mods_tab_counts_the_archive_served_not_one_held_back() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    let pack = "Pack/Actor/A.pack.zs";
    let a_copy = content::sarc::build(&[("a", b"A1"), ("c", b"C1")]).unwrap();
    disk.put(format!("/p/mods/a/romfs/{pack}"), a_copy.clone());
    disk.put("/p/mods/b/romfs/UI/b.bin", "b");
    profile(&disk, &[("local/a", true), ("local/b", true)]);
    let game = std::collections::BTreeMap::from([(
        pack.to_owned(),
        content::sarc::build(&[("a", b"A"), ("c", b"C")]).unwrap(),
    )]);
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let rom = DiskRom { disk: Arc::clone(&disk), game, ..Default::default() };
    l.publish_layers(&LAYERS, Some(&rom), None);
    l.set_layers_host(Box::new(TestLayers { layers: &LAYERS, rom }));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.start(&main, &mut services);
    // (b ships its own copy of the pack while the game runs: made one with a's, and held back)
    l.start_sizes = Some(None);
    disk.put(format!("/p/mods/b/romfs/{pack}"), content::sarc::build(&[("a", b"A"), ("c", b"C2")]).unwrap());
    assert_eq!(l.hot_layers(&mut services, &[PathBuf::from("/p/mods/b")]), Some(0), "held, not served anew");
    assert_eq!(served(&LAYERS, &disk, pack), Some(a_copy), "a's whole copy, as before");
    for id in ["local/a", "local/b"] {
        let said = note(&l, id);
        assert!(!said.contains("served as one") && !said.contains("taken by a mod lower"), "{id}: {said}");
        assert!(!said.contains("changed by both"), "{id}: {said}");
    }
    // (the table is no longer checked: the archive is served, and counted)
    l.start_sizes = None;
    assert_eq!(l.hot_layers(&mut services, &[PathBuf::from("/p/mods/b")]), Some(1), "served anew");
    let a = note(&l, "local/a");
    assert!(a.contains("1 of its archives is served as one with other mods' copies."), "{a}");
    assert!(a.contains("1 file inside them is taken by a mod lower in the list."), "{a}");
    assert!(a.contains("c is changed by both local/a and local/b"), "{a}");
    let b = note(&l, "local/b");
    assert!(b.contains("1 of its archives is served as one with other mods' copies."), "{b}");
    // (b's next change, which ends the conflict, is held back: the file served still has it)
    l.start_sizes = Some(None);
    disk.put(format!("/p/mods/b/romfs/{pack}"), content::sarc::build(&[("a", b"A"), ("c", b"C")]).unwrap());
    assert_eq!(l.hot_layers(&mut services, &[PathBuf::from("/p/mods/b")]), Some(0), "held, not served anew");
    for id in ["local/a", "local/b"] {
        assert!(note(&l, id).contains("c is changed by both local/a and local/b"), "{id}: {}", note(&l, id));
    }
}

/// Windows: a mod's folder is one path whichever separators and letter case name it. The watch hands the changed
/// folders over with `/` between their names (`watch.rs`'s `slashes`); a row's path is the profile's, joined with `\`.
#[cfg(windows)]
#[test]
fn a_folder_is_the_same_path_with_either_separator_on_windows() {
    let row = Path::new(r"C:\Users\p\Longshot\profile\mods\mooki\boots");
    assert!(same_path(row, Path::new("C:/Users/p/Longshot/profile/mods/mooki/boots")), "the watch's form");
    assert!(same_path(row, Path::new(r"c:\users\p\longshot\Profile\MODS\mooki\boots")), "another case");
    assert!(same_path(Path::new("/p/mods\\mooki\\boots"), Path::new("/p/mods/mooki/boots")), "the tests' form");
    assert!(!same_path(row, Path::new("C:/Users/p/Longshot/profile/mods/mooki/boot")), "another folder");
}

#[test]
fn a_content_mods_changed_module_runs_again_and_its_outputs_are_served() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    content_mod(&disk, "mooki/boots", "item {\"id\": \"boots\", \"from\": \"Item_Boots_Iron\"}", "\"content.add\"");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/boots\",\"granted\":[\"content.add\"]}]}");
    let rom = boots_game(&disk);
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
    l.publish_layers(&LAYERS, Some(&rom), None);
    l.set_layers_host(Box::new(TestLayers { layers: &LAYERS, rom: boots_game(&disk) }));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.start(&main, &mut services);
    let first = services.content_resolve(&ModId::new("x/y"), "mooki/boots:boots").unwrap();
    // (a second item: the module runs again, and its new actor's pack is served)
    disk.put(
        "/p/mods/mooki/boots/content.js",
        "item {\"id\": \"boots\", \"from\": \"Item_Boots_Iron\"}\nitem {\"id\": \"more\", \"from\": \"Item_Boots_Iron\"}",
    );
    assert!(l.hot_layers(&mut services, &[PathBuf::from("/p/mods/mooki/boots")]).is_some_and(|n| n > 0));
    let more = services.content_resolve(&ModId::new("x/y"), "mooki/boots:more").expect("its new declaration resolves");
    assert_eq!(services.content_resolve(&ModId::new("x/y"), "mooki/boots:boots"), Some(first));
    assert!(served(&LAYERS, &disk, &format!("Pack/Actor/{more}.pack.zs")).is_some(), "its pack served anew");
}

/// Hot reload of a mod above a content module that read a file the change touches runs that module again: what it
/// declares from the new read is served.
#[test]
fn hot_reload_runs_a_reader_below_a_changed_mod_again() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    ordered_mods(&disk);
    let rom = boots_game(&disk);
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
    l.publish_layers(&LAYERS, Some(&rom), None);
    l.set_layers_host(Box::new(TestLayers { layers: &LAYERS, rom: boots_game(&disk) }));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.start(&main, &mut services);
    let table = served(&LAYERS, &disk, ACTOR_INFO).unwrap();
    assert_eq!(size_in(&table, "Item_Boots_Iron"), Some(5));
    // (the mod above, a folder of files with no module, changes the size the reader read)
    disk.put("/p/mods/above/patches/size.json", size_patch("Enemy_Octorok", 2));
    assert!(l.hot_layers(&mut services, &[PathBuf::from("/p/mods/above")]).is_some());
    let table = served(&LAYERS, &disk, ACTOR_INFO).unwrap();
    assert_eq!(size_in(&table, "Item_Boots_Iron"), Some(2), "the reader ran again and its new patch is served");
    assert_eq!(size_in(&table, "Enemy_Octorok"), Some(9), "the mod below still wins");
}

/// The content stage's declarations, each module's plan, in their order.
fn plans(l: &Loader) -> Vec<(String, String)> {
    l.content_kept.iter().map(|(m, c)| (m.as_str().to_owned(), c.plan())).collect()
}

/// Hot reload whose rebuild holds a path back (here: the size table cannot be checked, every changed file is held) with
/// content modules staged anew: none of what they staged is published. Every module's outputs and declarations are as
/// before the reload, a reader whose module fails on the new whole copy above it included, the old files stay served,
/// and the restart is offered.
#[test]
fn hot_reload_that_holds_a_path_publishes_none_of_its_content_stage() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "above");
    disk.put(format!("/p/mods/above/romfs/{ACTOR_INFO}"), table(&["Enemy_Octorok", "Item_Boots_Iron"]));
    content_mod(&disk, "me/reader", "named {\"from\": \"Enemy_Octorok\"}", "\"content.read\", \"content.add\"");
    content_mod(&disk, "mooki/boots", "item {\"id\": \"boots\", \"from\": \"Item_Boots_Iron\"}", "\"content.add\"");
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"local/above\",\"on\":true},{\"id\":\"me/reader\",\"granted\":[\"content.read\",\
         \"content.add\"]},{\"id\":\"mooki/boots\",\"granted\":[\"content.add\"]}]}",
    );
    let rom = boots_game(&disk);
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 2);
    l.publish_layers(&LAYERS, Some(&rom), None);
    l.set_layers_host(Box::new(TestLayers { layers: &LAYERS, rom: boots_game(&disk) }));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.start(&main, &mut services);
    let other = ModId::new("x/y");
    let size1 = services.content_resolve(&other, "me/reader:size1").expect("the reader's item");
    let boots = services.content_resolve(&other, "mooki/boots:boots").expect("the boots");
    let outs = [row(&l, "me/reader").content_out.clone(), row(&l, "mooki/boots").content_out.clone()];
    let kept = plans(&l);
    let table = served(&LAYERS, &disk, ACTOR_INFO);
    assert_eq!(l.changed(), 0);
    // (the whole copy above replaced by one the reader's module fails on, and a second item for the boots, while every
    // changed file is held)
    l.start_sizes = Some(None);
    disk.put(format!("/p/mods/above/romfs/{ACTOR_INFO}"), "not a table");
    disk.put(
        "/p/mods/mooki/boots/content.js",
        "item {\"id\": \"boots\", \"from\": \"Item_Boots_Iron\"}\nitem {\"id\": \"more\", \"from\": \"Item_Boots_Iron\"}",
    );
    let roots = [PathBuf::from("/p/mods/above"), PathBuf::from("/p/mods/mooki/boots")];
    assert_eq!(l.hot_layers(&mut services, &roots), None, "held: the reload waits");
    assert_eq!(served(&LAYERS, &disk, ACTOR_INFO), table, "the old copy is served");
    assert_eq!(services.content_resolve(&other, "me/reader:size1"), Some(size1), "the failed reader's declarations");
    assert_eq!(services.content_resolve(&other, "mooki/boots:boots"), Some(boots.clone()));
    assert_eq!(services.content_resolve(&other, "mooki/boots:more"), None, "nothing staged now is declared");
    assert_eq!(
        [row(&l, "me/reader").content_out.clone(), row(&l, "mooki/boots").content_out.clone()],
        outs,
        "the outputs from before"
    );
    assert_eq!(plans(&l), kept, "the stage's declarations from before");
    assert!(served(&LAYERS, &disk, &format!("Pack/Actor/{boots}.pack.zs")).is_some(), "the boots' pack still served");
    assert_ne!(l.changed(), 0, "the restart is offered");
}

/// Hot reload that holds a path while a content module is staged anew publishes no file either: a change above a reader
/// that fits (its patch on the actor table) waits with the unrelated file that does not, so the reader's declarations
/// stay those of the table served (review F20). Once nothing is held, both are published together.
#[test]
fn hot_reload_that_holds_one_path_publishes_no_file_a_reader_read() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "above");
    disk.put("/p/mods/above/patches/size.json", size_patch("Enemy_Octorok", 5));
    content_mod(&disk, "me/reader", "named {\"from\": \"Enemy_Octorok\"}", "\"content.read\", \"content.add\"");
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"local/above\",\"on\":true},{\"id\":\"me/reader\",\"granted\":[\"content.read\",\
         \"content.add\"]}]}",
    );
    let rom = boots_game(&disk);
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
    l.publish_layers(&LAYERS, Some(&rom), None);
    l.set_layers_host(Box::new(TestLayers { layers: &LAYERS, rom: boots_game(&disk) }));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.start(&main, &mut services);
    let other = ModId::new("x/y");
    let size = |services: &Services| {
        (services.content_resolve(&other, "me/reader:size5"), services.content_resolve(&other, "me/reader:size7"))
    };
    let five = size(&services).0.expect("the reader's item of the table served");
    let table = || served(&LAYERS, &disk, ACTOR_INFO).expect("the actor table");
    assert_eq!(size_in(&table(), "Enemy_Octorok"), Some(5));
    assert_eq!(l.changed(), 0);
    // (the patch above changed, which fits, and a file of its own added, which is held)
    l.hold_only = Some(vec!["UI/big.bin".to_owned()]);
    disk.put("/p/mods/above/patches/size.json", size_patch("Enemy_Octorok", 7));
    disk.put("/p/mods/above/romfs/UI/big.bin", "big");
    let above = [PathBuf::from("/p/mods/above")];
    assert_eq!(l.hot_layers(&mut services, &above), None, "nothing rebuilt: the reload waits");
    assert_eq!(size_in(&table(), "Enemy_Octorok"), Some(5), "the table the reader's declarations were made of");
    assert!(served(&LAYERS, &disk, "UI/big.bin").is_none(), "the held file is not served");
    assert_eq!(size(&services), (Some(five), None), "the reader's declarations from before");
    assert_ne!(l.changed(), 0, "the restart is offered");
    // (nothing held: the next reload publishes both, the reader staged again)
    l.hold_only = None;
    disk.put("/p/mods/above/romfs/UI/new.bin", "new");
    assert!(l.hot_layers(&mut services, &above).is_some_and(|n| n > 0));
    assert_eq!(size_in(&table(), "Enemy_Octorok"), Some(7));
    assert_eq!(served(&LAYERS, &disk, "UI/big.bin").as_deref(), Some(&b"big"[..]));
    let (gone, seven) = size(&services);
    assert!(gone.is_none() && seven.is_some(), "the reader's declarations of the table served now");
    assert_eq!(l.changed(), 0, "nothing waits");
}

/// Hot reload whose rebuild holds nothing publishes its content stage live, and stages again the modules a reload that
/// held a path left waiting: their content is published once nothing is held, and the restart is no longer offered.
#[test]
fn hot_reload_that_holds_nothing_publishes_its_content_stage_live() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "above");
    content_mod(&disk, "mooki/boots", "item {\"id\": \"boots\", \"from\": \"Item_Boots_Iron\"}", "\"content.add\"");
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"local/above\",\"on\":true},{\"id\":\"mooki/boots\",\"granted\":[\"content.add\"]}]}",
    );
    let rom = boots_game(&disk);
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
    l.publish_layers(&LAYERS, Some(&rom), None);
    l.set_layers_host(Box::new(TestLayers { layers: &LAYERS, rom: boots_game(&disk) }));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.start(&main, &mut services);
    let other = ModId::new("x/y");
    let boots = [PathBuf::from("/p/mods/mooki/boots")];
    let item = |n: &str| format!("item {{\"id\": \"{n}\", \"from\": \"Item_Boots_Iron\"}}");
    // (a second item, nothing held: declared and served at once)
    disk.put("/p/mods/mooki/boots/content.js", format!("{}\n{}", item("boots"), item("more")));
    assert!(l.hot_layers(&mut services, &boots).is_some_and(|n| n > 0));
    let more = services.content_resolve(&other, "mooki/boots:more").expect("declared at once");
    assert!(served(&LAYERS, &disk, &format!("Pack/Actor/{more}.pack.zs")).is_some(), "its pack served at once");
    assert_eq!(l.changed(), 0, "no restart offered");
    // (a third while every changed file is held: it waits, offered)
    l.start_sizes = Some(None);
    disk.put("/p/mods/mooki/boots/content.js", format!("{}\n{}\n{}", item("boots"), item("more"), item("third")));
    assert_eq!(l.hot_layers(&mut services, &boots), None, "held: the reload waits");
    assert_eq!(services.content_resolve(&other, "mooki/boots:third"), None);
    assert_ne!(l.changed(), 0, "the restart is offered");
    // (the table no longer checked: a change of the mod above, nothing held, stages the waiting module again)
    l.start_sizes = None;
    disk.put("/p/mods/above/romfs/UI/new.bin", "new");
    assert!(l.hot_layers(&mut services, &[PathBuf::from("/p/mods/above")]).is_some_and(|n| n > 0));
    let third = services.content_resolve(&other, "mooki/boots:third").expect("staged again and declared");
    assert!(served(&LAYERS, &disk, &format!("Pack/Actor/{third}.pack.zs")).is_some());
    assert_eq!(l.changed(), 0, "nothing waits");
}

/// A mod switched while the game runs that changes a file a content module below it read waits for the next start: one
/// turned on is not served, one turned off stays served; a mod that changes nothing it read is switched at once.
#[test]
fn a_switch_that_changes_what_a_reader_read_waits_for_the_next_start() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "above");
    disk.put("/p/mods/above/patches/size.json", size_patch("Enemy_Octorok", 5));
    files_mod(&disk, "late");
    disk.put("/p/mods/late/patches/size.json", size_patch("Enemy_Octorok", 3));
    files_mod(&disk, "plain");
    disk.put("/p/mods/plain/romfs/UI/plain.bin", "plain");
    content_mod(
        &disk,
        "me/reader",
        "copy {\"from\": \"Enemy_Octorok\", \"to\": \"Item_Boots_Iron\"}",
        "\"content.read\", \"content.patch\"",
    );
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"local/above\",\"on\":true},{\"id\":\"local/late\",\"on\":false},{\"id\":\"local/plain\",\
         \"on\":false},{\"id\":\"me/reader\",\"granted\":[\"content.read\",\"content.patch\"]}]}",
    );
    let rom = boots_game(&disk);
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
    l.publish_layers(&LAYERS, Some(&rom), None);
    l.set_layers_host(Box::new(TestLayers { layers: &LAYERS, rom: boots_game(&disk) }));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    for _ in 0..2 {
        l.frame(&main, &mut services, &mut s);
    }
    let table = served(&LAYERS, &disk, ACTOR_INFO).unwrap();
    assert_eq!(size_in(&table, "Item_Boots_Iron"), Some(5));
    switch(&mut l, &main, &mut services, &mut s, "local/plain", true);
    assert_eq!(served(&LAYERS, &disk, "UI/plain.bin").as_deref(), Some(&b"plain"[..]), "{}", note(&l, "local/plain"));
    switch(&mut l, &main, &mut services, &mut s, "local/late", true);
    assert!(note(&l, "local/late").contains("a content module read"), "{}", note(&l, "local/late"));
    assert_eq!(served(&LAYERS, &disk, ACTOR_INFO).as_ref(), Some(&table), "late's patch is not served");
    switch(&mut l, &main, &mut services, &mut s, "local/above", false);
    assert_eq!(served(&LAYERS, &disk, ACTOR_INFO).as_ref(), Some(&table), "above's patch stays served");
    assert_ne!(l.changed(), 0, "the restart is offered");
}

/// A content module that read more files than a plan keeps has no read set: it counts as having read every file, so
/// a switch of a mod above it waits for the next start, whatever the mod changes.
#[test]
fn a_switch_above_a_reader_past_the_read_limit_waits_for_the_next_start() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "plain");
    disk.put("/p/mods/plain/romfs/UI/plain.bin", "plain");
    content_mod(
        &disk,
        "me/reader",
        "copy {\"from\": \"Enemy_Octorok\", \"to\": \"Item_Boots_Iron\"}",
        "\"content.read\", \"content.patch\"",
    );
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"local/plain\",\"on\":false},{\"id\":\"me/reader\",\"granted\":[\"content.read\",\
         \"content.patch\"]}]}",
    );
    let rom = boots_game(&disk);
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
    // (its module read past the limit: as the stage keeps it, with no read set)
    let reader = ModId::new("me/reader");
    let kept = &mut l.content_kept.iter_mut().find(|(m, _)| *m == reader).unwrap().1;
    let many = (0..=content::plan::READS).map(|n| content::plan::Read { target: format!("UI/f{n}.bin"), view: 0 });
    assert!(!kept.set_reads(many.collect()));
    assert!(kept.reads().is_empty() && kept.reads_over());
    l.publish_layers(&LAYERS, Some(&rom), None);
    l.set_layers_host(Box::new(TestLayers { layers: &LAYERS, rom: boots_game(&disk) }));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    for _ in 0..2 {
        l.frame(&main, &mut services, &mut s);
    }
    switch(&mut l, &main, &mut services, &mut s, "local/plain", true);
    assert!(note(&l, "local/plain").contains("a content module read"), "{}", note(&l, "local/plain"));
    assert_eq!(served(&LAYERS, &disk, "UI/plain.bin"), None, "plain's file waits");
}

/// Hot reload of two changed mods with a content module between them stages in the list's order: the lower changed
/// module reads what the one between made anew, never its outputs from before.
#[test]
fn hot_reload_restages_changed_and_reading_mods_in_the_lists_order() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "above");
    disk.put("/p/mods/above/patches/size.json", size_patch("Enemy_Octorok", 5));
    let perms = "\"content.read\", \"content.patch\"";
    // (b: the Boots' Size from the Octorok's; c, changed too: the Octorok's from the Boots')
    content_mod(&disk, "me/b", "copy {\"from\": \"Enemy_Octorok\", \"to\": \"Item_Boots_Iron\"}", perms);
    content_mod(&disk, "me/c", "copy {\"from\": \"Item_Boots_Iron\", \"to\": \"Enemy_Octorok\"}", perms);
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"local/above\",\"on\":true},{\"id\":\"me/b\",\"granted\":[\"content.read\",\
         \"content.patch\"]},{\"id\":\"me/c\",\"granted\":[\"content.read\",\"content.patch\"]}]}",
    );
    let rom = boots_game(&disk);
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 2);
    l.publish_layers(&LAYERS, Some(&rom), None);
    l.set_layers_host(Box::new(TestLayers { layers: &LAYERS, rom: boots_game(&disk) }));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.start(&main, &mut services);
    let table = served(&LAYERS, &disk, ACTOR_INFO).unwrap();
    assert_eq!((size_in(&table, "Item_Boots_Iron"), size_in(&table, "Enemy_Octorok")), (Some(5), Some(5)));
    disk.put("/p/mods/above/patches/size.json", size_patch("Enemy_Octorok", 2));
    let changed = [PathBuf::from("/p/mods/above"), PathBuf::from("/p/mods/me/c")];
    assert!(l.hot_layers(&mut services, &changed).is_some());
    let table = served(&LAYERS, &disk, ACTOR_INFO).unwrap();
    assert_eq!(size_in(&table, "Item_Boots_Iron"), Some(2), "b read the new 2");
    assert_eq!(size_in(&table, "Enemy_Octorok"), Some(2), "c read b's new outputs, staged after b");
}

#[test]
fn a_mods_sites_the_build_could_not_place_hold_it_with_the_builds_reason() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/hook/mod.toml", script_mod("a/hook", ""));
    disk.put("/p/mods/a/hook/sites.toml", "format = 1\n");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/hook\",\"on\":true}]}");
    let hash = code_hash(&[("sites.toml".into(), b"format = 1\n".to_vec())]);
    assert_eq!(hash, format!("sha256:{}", crate::system::hex(&crate::system::sha256(b"format = 1\n"))));
    let from = disk_from(&*disk, "/p/mods/a/hook");
    disk.put(
        "/p/trust.json",
        format!("{{\"mods\":[{{\"id\":\"a/hook\",\"from\":\"{from}\",\"accepted\":\"{hash}\"}}]}}"),
    );
    disk.put(
        "/g/mod_sites.txt",
        format!("# mod_sites.txt 2: test\na/hook\t{hash}\tone\t-\tworker\tevent\tafter\t0\t-\t-\t-\tone: not found in this game's code\n"),
    );
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    assert_eq!(l.rows()[0].state, State::Held);
    let row = l.tab().snapshot(false).rows[0].clone();
    assert!(!row.asks && !row.build, "accepted, and built as it is: no build would change it");
    assert!(row.note.contains("not available for your game version: one: not found"), "{}", row.note);
}

#[test]
fn a_manifest_mods_exefs_is_its_code_under_the_permission_exefs() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/code/mod.toml", script_mod("a/code", "\"exefs\""));
    disk.put("/p/mods/a/code/exefs/E0.ips", "PATCHEOF");
    disk.put("/p/mods/a/bare/mod.toml", script_mod("a/bare", ""));
    disk.put("/p/mods/a/bare/exefs/E0.ips", "PATCHEOF");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/code\",\"on\":true},{\"id\":\"a/bare\",\"on\":true}]}");
    let hash = code_hash(&[("exefs/E0.ips".into(), b"PATCHEOF".to_vec())]);
    let main = MainThread::for_tests();
    let start = |disk: &Arc<MemDisk>| {
        let mut services = Services::for_tests(Arc::clone(disk) as Arc<dyn Disk>);
        let mut l = Loader::new(config(disk, &[]));
        l.start(&main, &mut services);
        l
    };
    let l = start(&disk);
    let rows = l.tab().snapshot(false).rows.clone();
    assert!(rows[0].asks, "its patches are its code: the warning first");
    assert!(!rows[1].asks && l.rows()[1].code_hash.is_none(), "without the permission its exefs/ is not its code");
    // (B6: an entry bound to no copy counts for nothing)
    disk.put("/p/trust.json", format!("{{\"mods\":[{{\"id\":\"a/code\",\"accepted\":\"{hash}\"}}]}}"));
    assert!(start(&disk).tab().snapshot(false).rows[0].asks, "an entry with no from: not accepted");
    let from = disk_from(&*disk, "/p/mods/a/code");
    disk.put(
        "/p/trust.json",
        format!("{{\"mods\":[{{\"id\":\"a/code\",\"from\":\"{from}\",\"accepted\":\"{hash}\"}}]}}"),
    );
    let l = start(&disk);
    assert!(l.tab().snapshot(false).rows[0].build, "accepted: it waits for a build that takes its patches");
    // (its mod.toml edited: another copy, asked again; back as it was, accepted again)
    disk.put("/p/mods/a/code/mod.toml", format!("{}# edited\n", script_mod("a/code", "\"exefs\"")));
    assert!(start(&disk).tab().snapshot(false).rows[0].asks, "another copy of the id: asked again");
    disk.put("/p/mods/a/code/mod.toml", script_mod("a/code", "\"exefs\""));
    disk.put("/g/exefs_patches.txt", format!("# test\na/code\tE0.ips\t{:08x}\tcode\t\n", fnv32(b"PATCHEOF")));
    let l = start(&disk);
    let row = l.tab().snapshot(false).rows[0].clone();
    assert!(!row.asks && !row.build, "built in as it is");
    assert_eq!(l.rows()[0].exefs.as_ref().map(|e| e.built), Some(1));
}

/// A manifest mod whose patch file the build refused still loads: its note says why, as a mod of the emulators' layout's
/// does, and says nothing of it once the file is built in.
#[test]
fn a_manifest_mods_refused_patch_is_in_its_note() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/code/mod.toml", script_mod("a/code", "\"exefs\""));
    disk.put("/p/mods/a/code/exefs/E0.ips", "PATCHEOF");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/code\",\"on\":true}]}");
    let hash = code_hash(&[("exefs/E0.ips".into(), b"PATCHEOF".to_vec())]);
    let from = disk_from(&*disk, "/p/mods/a/code");
    disk.put(
        "/p/trust.json",
        format!("{{\"mods\":[{{\"id\":\"a/code\",\"from\":\"{from}\",\"accepted\":\"{hash}\"}}]}}"),
    );
    let main = MainThread::for_tests();
    let built = |kind: &str, why: &str| {
        disk.put(
            "/g/exefs_patches.txt",
            format!("# test\na/code\tE0.ips\t{:08x}\t{kind}\t{why}\n", fnv32(b"PATCHEOF")),
        );
        let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut l = Loader::new(config(&disk, &[]));
        l.start(&main, &mut services);
        let row = l.tab().snapshot(false).rows[0].clone();
        assert!(!row.asks && !row.build && !row.held, "it loads: {}", row.note);
        note(&l, "a/code")
    };
    let why = "it would stop the game's hook sites: main+0x2c1d76c (4 bytes) changes f_82c3d740+0x2c (actors.update)";
    let refused = built("refused", why);
    assert!(refused.ends_with(&format!(" ExeFS: {why}.")), "{refused:?}");
    let applied = built("code", "");
    assert_eq!(refused.strip_suffix(&format!(" ExeFS: {why}.")), Some(applied.as_str()), "the rest of it unchanged");
}

/// A mod whose setting chooses its patches: its code is every option's and the table, so an option that is not the chosen
/// one edited asks the player again; the build's list names each option's files by folder.
#[test]
fn an_option_not_chosen_edited_asks_again() {
    let disk = Arc::new(MemDisk::new());
    let toml = format!(
        "{}[[settings]]\nid = \"style\"\ntype = \"choice\"\nlabel = \"Style\"\noptions = [\"Bird\", \"Z\"]\nrestart = true\n\
         [exefs.choice]\nsetting = \"style\"\nfolders = [\"bird\", \"z\"]\n",
        script_mod("a/fly", "\"exefs\"")
    );
    disk.put("/p/mods/a/fly/mod.toml", toml);
    disk.put("/p/mods/a/fly/exefs/bird/E0.ips", "BIRD");
    disk.put("/p/mods/a/fly/exefs/z/E0.ips", "ZZZZ");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/fly\",\"on\":true}]}");
    let start = |disk: &Arc<MemDisk>| {
        let mut l = Loader::new(config(disk, &[]));
        l.scan();
        l
    };
    let l = start(&disk);
    let hash = l.rows()[0].code_hash.clone().expect("its code");
    let from = disk_from(&*disk, "/p/mods/a/fly");
    let trust = format!("{{\"mods\":[{{\"id\":\"a/fly\",\"from\":\"{from}\",\"accepted\":\"{hash}\"}}]}}");
    disk.put("/p/trust.json", trust);
    let line = |f: &str, b: &[u8], n: u8| format!("a/fly\t{f}\t{:08x}\tcode\tswitch {n}\n", fnv32(b));
    let list = format!("# t\n{}{}", line("bird/E0.ips", b"BIRD", 0), line("z/E0.ips", b"ZZZZ", 1));
    disk.put("/g/exefs_patches.txt", list);
    let l = start(&disk);
    let row = l.tab().snapshot(false).rows[0].clone();
    assert!(!row.asks && !row.build, "accepted, and built in with both options");
    assert_eq!(l.rows()[0].exefs.as_ref().map(|e| (e.files, e.built, e.fixed)), Some((2, 2, 0)));
    // (its option in the stamp, by its setting: the first by its default, only while no switch has it)
    let m = l.manifest("a/fly").unwrap();
    assert_eq!(m.exefs_option(|_| Some("1".into())), Some("z"));
    assert_eq!(m.exefs_option(|_| Some("7".into())), None);
    let of = |l: &Loader| l.mods_stamp_with(&|_, key| (key == "style").then(|| "0".to_owned())).mods[0].option.clone();
    assert_eq!(of(&l).as_deref(), Some("bird"));
    disk.put("/g/exefs_switch.txt", "switch\t0\ta/fly\tbird\nswitch\t1\ta/fly\tz\n");
    assert_eq!(of(&l), None);
    // (bird is chosen; z edited)
    disk.put("/p/mods/a/fly/exefs/z/E0.ips", "YYYY");
    assert!(start(&disk).tab().snapshot(false).rows[0].asks, "an option that is not chosen edited: asked again");
}

/// A mod of the emulators' layout with patches: it asks, is not held (its RomFS files work), waits for no build
/// before the player's yes, and after it is stamped and waits for one.
#[test]
fn an_emulator_mods_patches_wait_for_the_players_yes_and_its_files_do_not() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/fps/exefs/E0.ips", "PATCHEOF");
    disk.put("/p/mods/fps/romfs/a.bin", "a");
    let start = |disk: &Arc<MemDisk>| {
        let mut l = Loader::new(config(disk, &[]));
        l.scan();
        l
    };
    let l = start(&disk);
    let row = l.tab().snapshot(false).rows[0].clone();
    assert!(row.asks && !row.build && !row.warning.is_empty());
    assert!(l.rows()[0].held.is_none() && l.rebuild_needed().is_empty() && !l.switch_on("local/fps"));
    assert!(l.mods_stamp().mods.is_empty());
    let hash = code_hash(&[("exefs/E0.ips".to_owned(), b"PATCHEOF".to_vec())]);
    let from = l.from_of("local/fps").expect("bound to a copy").to_owned();
    disk.put(
        "/p/trust.json",
        format!("{{\"mods\":[{{\"id\":\"local/fps\",\"from\":\"{from}\",\"accepted\":\"{hash}\"}}]}}"),
    );
    let l = start(&disk);
    let row = l.tab().snapshot(false).rows[0].clone();
    assert!(!row.asks && row.build, "accepted: it waits for a build");
    assert_eq!(l.mods_stamp().mods.len(), 1);
    assert!(l.switch_on("local/fps"));
}

/// `mods/fps` beside its converted copy `mods/local~fps`: both would be `local/fps`, and the copy alone is a row, so
/// the player's yes reaches it.
#[test]
fn a_converted_copy_under_its_originals_id_is_the_one_row() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/fps/exefs/E0.ips", "PATCHEOF");
    disk.put(
        "/p/mods/local~fps/mod.toml",
        "id = \"local/fps\"\nname = \"fps\"\nversion = \"1.0.0\"\npermissions = [\"exefs\"]\n",
    );
    disk.put("/p/mods/local~fps/exefs/E0.ips", "PATCHEOF");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let ids: Vec<&str> = l.rows().iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["local/fps"]);
    assert!(l.rows()[0].is_manifest() && l.rows()[0].asks && !l.rows()[0].copied);
}

/// A converted copy under another id takes its original's place only while it brings the code: not accepted or off,
/// the original is its own mod still.
#[test]
fn a_converted_copy_replaces_its_original_only_while_it_brings_the_code() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/My Mod/exefs/E0.ips", "PATCHEOF");
    disk.put(
        "/p/mods/local~my-mod/mod.toml",
        "id = \"local/my-mod\"\nname = \"m\"\nversion = \"1.0.0\"\npermissions = [\"exefs\"]\n",
    );
    disk.put("/p/mods/local~my-mod/exefs/E0.ips", "PATCHEOF");
    let start = |disk: &Arc<MemDisk>| {
        let mut l = Loader::new(config(disk, &[]));
        l.scan();
        l
    };
    let original = |l: &Loader| l.rows()[l.row("local/My Mod").unwrap()].clone();
    let l = start(&disk);
    assert!(original(&l).asks && !original(&l).copied, "not accepted");
    let hash = code_hash(&[("exefs/E0.ips".to_owned(), b"PATCHEOF".to_vec())]);
    let from = l.from_of("local/my-mod").expect("bound to a copy").to_owned();
    disk.put(
        "/p/trust.json",
        format!("{{\"mods\":[{{\"id\":\"local/my-mod\",\"from\":\"{from}\",\"accepted\":\"{hash}\"}}]}}"),
    );
    disk.put("/p/profile.json", "{\"v\":1,\"mods\":[{\"id\":\"local/my-mod\",\"on\":true}]}");
    assert!(original(&start(&disk)).copied, "the copy on and accepted");
    disk.put("/p/profile.json", "{\"v\":1,\"mods\":[{\"id\":\"local/my-mod\",\"on\":false}]}");
    assert!(!original(&start(&disk)).copied, "the copy off");
}

#[test]
fn a_mods_code_modules_are_built_in_wait_or_are_left_out_as_the_build_says() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/fps/exefs/subsdk0", "AAAA");
    disk.put("/p/mods/fps/exefs/subsdk1", "BBBB");
    disk.put("/p/mods/fps/exefs/subsdk2", "CCCC");
    disk.put(
        "/g/exefs_modules.txt",
        format!(
            "# test\nlocal/fps\tsubsdk0\t{:08x}\tbuilt\t\nlocal/fps\tsubsdk1\t{:08x}\tleft\tit writes instructions\n",
            fnv32(b"AAAA"),
            fnv32(b"BBBB")
        ),
    );
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let fps = &l.rows()[l.row("local/fps").unwrap()];
    let states: Vec<ModuleBuilt> = fps.modules.iter().map(|m| m.state).collect();
    assert_eq!(states, [ModuleBuilt::Built, ModuleBuilt::Left, ModuleBuilt::Waits]);
    let note = modules_note(&fps.modules, true);
    assert!(note.contains("subsdk0: built in") && note.contains("subsdk1: left out: it writes instructions"), "{note}");
    assert!(note.contains("subsdk2: waits for a build"), "{note}");
    // (the tab: a line of their own on its page, counted in what it has, not in its note)
    let row = tab::row_of(&l, l.row("local/fps").unwrap(), None);
    assert_eq!(row.modules, note.trim_end());
    assert!(
        row.detail.contains("3 code modules") && !row.note.contains("Code module"),
        "{} / {}",
        row.detail,
        row.note
    );
}

/// A mod the build left out whole (another mod's code module needs its place) does not run half on: neither its script
/// nor its files, with a manifest or without one, and its row says why.
#[test]
fn a_mod_left_out_of_the_build_whole_does_not_load() {
    let disk = Arc::new(MemDisk::new());
    let start = |disk: &Arc<MemDisk>| {
        let mut l = Loader::new(config(disk, &[]));
        l.scan();
        l
    };
    disk.put("/p/mods/a/code/mod.toml", script_mod("a/code", "\"exefs\""));
    disk.put("/p/mods/a/code/main.js", "");
    let module = |id: &str| format!("module of {}", id.trim_start_matches("local/"));
    for m in ["a/code", "emu", "other"] {
        disk.put(format!("/p/mods/{m}/exefs/subsdk9"), module(m));
        disk.put(format!("/p/mods/{m}/romfs/x.bin"), "x");
    }
    for m in ["emu", "original", "other"] {
        disk.put(format!("/p/mods/{m}/cheats/00ff.txt"), "x");
    }
    // (the emulators' folder `a/code` was converted from, still there and on)
    disk.put("/p/mods/original/exefs/subsdk9", module("a/code"));
    disk.put("/p/mods/original/romfs/x.bin", "x");
    let probe = start(&disk);
    let trust: Vec<String> = ["a/code", "local/emu", "local/other"]
        .iter()
        .map(|id| {
            let hash = code_hash(&[("exefs/subsdk9".to_owned(), module(id).into())]);
            format!(r#"{{"id":"{id}","from":"{}","accepted":"{hash}"}}"#, probe.from_of(id).expect("bound to a copy"))
        })
        .collect();
    disk.put("/p/trust.json", format!(r#"{{"mods":[{}]}}"#, trust.join(",")));
    disk.put(
        "/p/profile.json",
        r#"{"v":1,"mods":[{"id":"a/code","on":true},{"id":"local/original","on":true},{"id":"local/emu","on":true},
            {"id":"local/other","on":true}]}"#,
    );
    let line = |id: &str, state: &str, note: &str| {
        format!("{id}\tsubsdk9\t{:08x}\t{state}\t{note}\t\t\n", fnv32(module(id).as_bytes()))
    };
    let why = "it needs the same place as local/other";
    disk.put(
        "/g/exefs_modules.txt",
        line("a/code", "mod-left", why) + &line("local/emu", "mod-left", why) + &line("local/other", "built", ""),
    );
    let mut l = start(&disk);
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.frame(&MainThread::for_tests(), &mut services, &mut Scripts::default());
    let cheats: Vec<String> = services.cheat_files("cheats").into_iter().map(|f| f.owner).collect();
    assert_eq!(cheats, ["other"], "the cheats of a mod left out run");
    for id in ["a/code", "local/emu", "local/original"] {
        let i = l.row(id).unwrap();
        assert!(!l.loads(id), "{id}: its files and its script run without its code");
        assert_eq!(l.rows()[i].state, State::Held, "{id}");
        assert!(l.rows()[i].why.contains(why), "{id}: {}", l.rows()[i].why);
        assert!(l.texts(i, None).1.contains(why), "{id}: {}", l.texts(i, None).1);
        assert!(super::tab::row_of(&l, i, None).held, "{id}: the list's line says so");
        assert_eq!(l.start_failed(i), id != "local/original", "{id}: the start counts a mod that did not load once");
    }
    assert!(l.rebuild_needed().is_empty(), "the same build again changes nothing: {:?}", l.rebuild_needed());
    assert!(l.loads("local/other"), "the mod that stayed");
    // (off: nothing to say)
    disk.put("/p/profile.json", r#"{"v":1,"mods":[{"id":"local/emu","on":false},{"id":"a/code","on":false}]}"#);
    let l = start(&disk);
    assert!(["a/code", "local/emu"].iter().all(|id| !l.start_failed(l.row(id).unwrap())));
}

/// A scratch folder on the real disk (the builder's half of a test reads with `std::fs`).
fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("api-loader-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn the_mods_stamp_is_the_builders() {
    let d = scratch("stamp");
    let put = |rel: &str, bytes: &[u8]| {
        let p = d.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    };
    // (a launcher profile: a sites mod and a manifest mod with sites and ExeFS patches, both accepted; one not accepted;
    // two mods of the emulators' layout, one with ExeFS patches and a code module: the builder stamps and builds
    // manifest mods alone, so neither is in either stamp)
    put("mods/a/sites/mod.toml", script_mod("a/sites", "\"hooks.unsafe\"").as_bytes());
    put("mods/a/sites/sites.toml", b"format = 1\n");
    put("mods/a/code/mod.toml", script_mod("a/code", "\"hooks.unsafe\",\"exefs\"").as_bytes());
    put("mods/a/code/sites.toml", b"format = 1\n# code\n");
    put("mods/a/code/exefs/E0.ips", b"PATCHEOF");
    put("mods/b/asks/mod.toml", script_mod("b/asks", "\"hooks.unsafe\"").as_bytes());
    put("mods/b/asks/sites.toml", b"format = 1\n# asks\n");
    put("mods/files/romfs/x.bin", b"x");
    put("mods/emu/exefs/E1.ips", b"PATCHEOF");
    put("mods/emu/exefs/subsdk9", b"module");
    let hash = |files: &[(&str, &[u8])]| {
        code_hash(&files.iter().map(|(n, b)| ((*n).to_owned(), b.to_vec())).collect::<Vec<_>>())
    };
    let sites = hash(&[("sites.toml", b"format = 1\n")]);
    let code = hash(&[("exefs/E0.ips", b"PATCHEOF"), ("sites.toml", b"format = 1\n# code\n")]);
    put(
        "trust.json",
        format!(
            r#"{{"mods":[{{"id":"a/sites","from":"{}","accepted":"{sites}"}},{{"id":"a/code","from":"{}","accepted":"{code}"}}]}}"#,
            fs_from(&d.join("mods/a/sites")),
            fs_from(&d.join("mods/a/code"))
        )
        .as_bytes(),
    );
    put("profile.json", br#"{"v":1,"mods":[{"id":"a/code","on":true},{"id":"a/sites","on":false}]}"#);
    let game = || {
        let mut l = Loader::new(LoaderConfig {
            disk: Arc::new(crate::disk::OsDisk),
            game_dir: d.clone(),
            profile: Some(d.clone()),
            cache_dir: d.join("modcache"),
            ..config(&Arc::new(MemDisk::new()), &[])
        });
        l.scan();
        l.mods_stamp()
    };
    let builder = || game_files::code_mods::current_stamp(&d, Some(&d), None);
    let s = game();
    assert_eq!(s, builder(), "the game's stamp and the builder's");
    let ids: Vec<&str> = s.mods.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a/code", "a/sites"], "{s:?}");
    // (switched: the sites mod on, the code mod off: still the same on both sides)
    put("profile.json", br#"{"v":1,"mods":[{"id":"a/code","on":false},{"id":"a/sites","on":true}]}"#);
    let off = game();
    assert_eq!(off, builder());
    assert_eq!(mods_stamp::compare(&s, &off), [mods_stamp::Change::Changed("a/code".into())], "its patches left out");
    std::fs::remove_dir_all(&d).unwrap();
}

/// The scratch folder of [`the_mods_stamp_is_the_builders_for_a_package_and_a_store_pin`]: a profile and a mod store
/// (the loader's switch is a plain fn, so the store's place is a static).
fn code_store() -> &'static PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| scratch("stamp-sources"))
}

fn code_store_switch(name: &str) -> Option<String> {
    (name == crate::store_disk::SWITCH).then(|| code_store().join("store").to_string_lossy().into_owned())
}

/// B9: a packaged mod and a store pin with their own sites are the game's mods with code, so the builder must find
/// them too: both stamps hold them, and agree.
#[test]
fn the_mods_stamp_is_the_builders_for_a_package_and_a_store_pin() {
    let d = code_store().clone();
    let put = |rel: &str, bytes: &[u8]| {
        let p = d.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    };
    let packed = script_mod("a/packed", "\"hooks.unsafe\"");
    let zip = code_mods::testkit::zip_stored(&[
        ("mod.toml", packed.as_bytes()),
        ("main.js", b""),
        ("sites.toml", b"format = 1\n# packed\n"),
    ]);
    put("mods/packed.lsmod", &zip);
    let store = d.join("store");
    let stored = script_mod("a/stored", "\"hooks.unsafe\",\"exefs\"");
    let input = |p: &str, b: &[u8]| mod_store::Input { path: p.into(), data: mod_store::Data::Bytes(b.to_vec()) };
    let meta = mod_store::Meta {
        id: "a/stored".into(),
        version: "1.0.0".into(),
        source: mod_store::Source::default(),
        expected: None,
    };
    let rec = mod_store::Store::at(&store)
        .put(
            &meta,
            vec![
                input("mod.toml", stored.as_bytes()),
                input("main.js", b""),
                input("sites.toml", b"format = 1\n# stored\n"),
                input("exefs/S0.ips", b"PATCHEOF"),
            ],
            std::time::SystemTime::UNIX_EPOCH,
        )
        .unwrap();
    put(
        "profile.json",
        format!(r#"{{"v":1,"mods":[{{"id":"a/stored","version":"1.0.0","hash":"{}","on":true}}]}}"#, rec.hash)
            .as_bytes(),
    );
    let hash = |files: &[(&str, &[u8])]| {
        code_hash(&files.iter().map(|(n, b)| ((*n).to_owned(), b.to_vec())).collect::<Vec<_>>())
    };
    let p = hash(&[("sites.toml", b"format = 1\n# packed\n")]);
    let st = hash(&[("exefs/S0.ips", b"PATCHEOF"), ("sites.toml", b"format = 1\n# stored\n")]);
    put(
        "trust.json",
        format!(
            r#"{{"mods":[{{"id":"a/packed","from":"{}","accepted":"{p}"}},{{"id":"a/stored","from":"{}","accepted":"{st}"}}]}}"#,
            code_mods::from_content(&code_mods::InFiles(
                &mod_store::PackageFiles::open(&d.join("mods/packed.lsmod"), None).unwrap()
            )),
            code_mods::from_source("a/stored", &rec.source.url)
        )
        .as_bytes(),
    );
    let mut l = Loader::new(LoaderConfig {
        disk: Arc::new(crate::store_disk::StoreDisk::new(Arc::new(crate::disk::OsDisk), &store)),
        packages: Arc::new(crate::loader::ArchivePackages),
        game_dir: d.clone(),
        profile: Some(d.clone()),
        cache_dir: d.join("modcache"),
        switch: code_store_switch,
        ..config(&Arc::new(MemDisk::new()), &[])
    });
    l.scan();
    let game = l.mods_stamp();
    let builder = game_files::code_mods::current_stamp(&d, Some(&d), Some(&store));
    let ids: Vec<&str> = game.mods.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a/stored", "a/packed"], "{game:?}");
    assert_eq!(game, builder, "the game's stamp and the builder's");
    // (and the build takes both mods' sites)
    let sites: Vec<String> =
        game_files::code_mods::ordered(Some(&d), Some(&store), &game_files::code_mods::Choices::read(Some(&d)))
            .into_iter()
            .filter(|m| m.files.iter().any(|(n, _)| n == "sites.toml"))
            .map(|m| m.id)
            .collect();
    assert_eq!(sites, ["a/stored", "a/packed"]);
    std::fs::remove_dir_all(&d).unwrap();
}

/// A campaign's inline submod with a `sites.toml` of its own (a submod's own hooks, docs/modding/campaigns.md) is one
/// of the game's mods with code, so the builder finds it in the campaign's folder too: both stamps hold it, and agree.
#[test]
fn the_mods_stamp_is_the_builders_for_a_campaigns_submod_with_its_own_sites() {
    let d = scratch("stamp-campaign");
    let put = |rel: &str, bytes: &[u8]| {
        let p = d.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    };
    put(
        "mods/mooki/story/mod.toml",
        b"id = \"mooki/story\"\nname = \"Story\"\nversion = \"1.0.0\"\napi = \"0.3\"\nsaves = \"separate\"\n\
          dependencies = [\"mooki/story.npcs\"]\n[campaign]\ntitle = \"Story\"\n",
    );
    put("mods/mooki/story/mods/npcs/mod.toml", script_mod("mooki/story.npcs", "\"hooks.observe\"").as_bytes());
    put("mods/mooki/story/mods/npcs/main.js", b"");
    put(
        "mods/mooki/story/mods/npcs/sites.toml",
        b"format = 1\n[[site]]\nsite = \"items.pouchAdd\"\nname = \"talked\"\ndoc = \"d\"\n",
    );
    put("profile.json", br#"{"v":1,"mods":[{"id":"mooki/story","on":true}]}"#);
    let mut l = Loader::new(LoaderConfig {
        disk: Arc::new(crate::disk::OsDisk),
        game_dir: d.clone(),
        profile: Some(d.clone()),
        cache_dir: d.join("modcache"),
        ..config(&Arc::new(MemDisk::new()), &[])
    });
    l.scan();
    let game = l.mods_stamp();
    let builder = game_files::code_mods::current_stamp(&d, Some(&d), None);
    assert!(game.mods.iter().any(|e| e.id == "mooki/story.npcs"), "{game:?}");
    assert_eq!(game, builder, "the game's stamp and the builder's");
    let found = game_files::code_mods::ordered(Some(&d), None, &game_files::code_mods::Choices::read(Some(&d)));
    let sub = found.iter().find(|m| m.id == "mooki/story.npcs").expect("the builder finds the submod");
    assert_eq!(sub.campaign.as_deref(), Some("mooki/story"));
    std::fs::remove_dir_all(&d).unwrap();
}

/// A loader started over `disk`, with the frames that take the tab's edits run by `edits`.
fn started(disk: &Arc<MemDisk>, edits: &[Edit]) -> Loader {
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    for e in edits {
        l.tab().edit(e.clone());
        l.frame(&main, &mut services, &mut s);
    }
    l
}

#[test]
fn the_mods_tab_asks_for_a_restart_through_the_builder_only_for_code_that_waits_for_a_build() {
    let disk = Arc::new(MemDisk::new());
    // (code patches the build left out while the mod was off; a data-only mod built in behind a switch; a sites mod
    // accepted and built in; one not accepted yet)
    disk.put("/p/mods/code/exefs/C0.ips", "PATCHEOF");
    disk.put("/p/mods/data/exefs/D0.ips", "DATA");
    disk.put("/p/mods/a/hook/mod.toml", script_mod("a/hook", "\"hooks.unsafe\""));
    disk.put("/p/mods/a/hook/sites.toml", "format = 1\n");
    disk.put("/p/mods/a/ask/mod.toml", script_mod("a/ask", ""));
    disk.put("/p/mods/a/ask/sites.toml", "format = 2\n");
    let hook = code_hash(&[("sites.toml".into(), b"format = 1\n".to_vec())]);
    let from = disk_from(&*disk, "/p/mods/a/hook");
    disk.put(
        "/p/trust.json",
        format!("{{\"mods\":[{{\"id\":\"a/hook\",\"from\":\"{from}\",\"accepted\":\"{hook}\"}}]}}"),
    );
    disk.put(
        "/g/mod_sites.txt",
        format!("# mod_sites.txt 2: test\na/hook\t{hook}\tone\t3\tworker\tevent\tafter\t0\t-\t-\t-\t\n"),
    );
    // (and code patches built in behind a switch, their mod off: the build translated their functions both ways)
    disk.put("/p/mods/swcode/exefs/S0.ips", "SWCODE");
    disk.put(
        "/g/exefs_patches.txt",
        format!(
            "# test\nlocal/data\tD0.ips\t{:08x}\tdata\tswitch 0\nlocal/swcode\tS0.ips\t{:08x}\tcode\tswitch 1\n",
            fnv32(b"DATA"),
            fnv32(b"SWCODE")
        ),
    );
    // (each start from this list: the tab writes its edits into it)
    let list = "{\"mods\":[{\"id\":\"local/code\",\"on\":false},{\"id\":\"local/data\",\"on\":true},\
         {\"id\":\"a/hook\",\"on\":true},{\"id\":\"a/ask\",\"on\":true},\
         {\"id\":\"local/swcode\",\"on\":false}]}";
    let started = |edits: &[Edit]| {
        disk.put("/p/profile.json", list);
        started(&disk, edits)
    };
    let l = started(&[]);
    assert!(l.rebuild_needed().is_empty() && l.changed() == 0, "{:?}", l.rebuild_needed());
    let switch = |id: &str, on: bool| Edit::Switch { id: id.into(), on };
    // (a switch, a sites mod, a code mod behind a switch: a restart, but no build)
    let l = started(&[switch("local/data", false), switch("a/hook", false), switch("local/swcode", true)]);
    assert!(l.rebuild_needed().is_empty(), "{:?}", l.rebuild_needed());
    assert_ne!(l.changed(), 0, "the restart question");
    // (code patches turned on: they wait for the player's yes, and then for a build)
    let l = started(&[switch("local/code", true)]);
    assert!(l.rebuild_needed().is_empty(), "{:?}", l.rebuild_needed());
    let l = started(&[switch("local/code", true), Edit::Accept { id: "local/code".into() }]);
    assert_eq!(l.rebuild_needed(), ["local/code"]);
    assert_ne!(l.changed(), 0, "the restart question");
    assert_eq!(l.tab().snapshot(false).rebuild, ["local/code"]);
    // (a mod's code accepted: it waits for a build, and the restart is asked though no switch moved)
    let l = started(&[Edit::Accept { id: "a/ask".into() }]);
    let ask = &l.rows()[l.row("a/ask").unwrap()];
    assert_eq!(l.rebuild_needed(), ["a/ask"], "{} {} {}", ask.enabled, ask.asks, ask.waits_build);
    assert_ne!(l.changed(), 0);
}

/// A mod for another game brings no code into the build, so nothing of it waits: no build, no question, no restart.
#[test]
fn another_games_code_waits_for_nothing() {
    let patch = |id: &str, ids: &str, more: &str| {
        format!("id = \"{id}\"\nname = \"P\"\nversion = \"1.0.0\"\npermissions = [\"exefs\"]\n{more}{ids}")
    };
    let another = "[game]\nids = [\"another\"]\n";
    let script = "api = \"0.3\"\nruntime = \"js\"\nentry = \"main.js\"\n";
    let hash = code_hash(&[("exefs/P.ips".into(), b"PATCHEOF".to_vec())]);
    let default = games::Target::of(None, None);
    let old = games::Target::of(None, Some("00ff00ff00ff00ff"));
    // (the mod, the game; whether its code waits for a build)
    for (ids, more, game, waits) in [
        ("", "", default, true),
        (another, "", default, false),
        // (another version of the default game takes its mods of files alone)
        ("", "", old, true),
        ("", script, old, false),
    ] {
        for accepted in [true, false] {
            let disk = Arc::new(MemDisk::new());
            disk.put("/p/mods/a/p/mod.toml", patch("a/p", ids, more));
            disk.put("/p/mods/a/p/main.js", "");
            disk.put("/p/mods/a/p/exefs/P.ips", "PATCHEOF");
            disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/p\",\"on\":true}]}");
            if accepted {
                let from = disk_from(&*disk, "/p/mods/a/p");
                disk.put(
                    "/p/trust.json",
                    format!("{{\"mods\":[{{\"id\":\"a/p\",\"from\":\"{from}\",\"accepted\":\"{hash}\"}}]}}"),
                );
            }
            let mut l = Loader::new(LoaderConfig { game: Some(game), ..config(&disk, &[]) });
            l.scan();
            let r = &l.rows()[l.row("a/p").unwrap()];
            assert_eq!((r.asks, r.waits_build), (waits && !accepted, waits && accepted), "{ids}{more}{accepted}");
            assert_eq!(l.rebuild_needed().is_empty(), !(waits && accepted), "{ids}{more}{accepted}");
            assert_eq!(r.reason == Some(OffReason::Game), !waits, "{ids}{more}{accepted}: {:?}", r.why);
        }
    }
}

/// A campaign for another game is off whole: neither it nor an inline submod of it for any game loads or waits, for a
/// build, an answer or a permission, and the player's own mods load beside it. One of this game with a submod it needs
/// for another is off too.
#[test]
fn a_campaign_for_another_game_brings_nothing() {
    let another = "[game]\nids = [\"another\"]\n";
    let any = "[game]\nids = [\"*\"]\n";
    for (campaign, look, plays) in [(any, any, true), (another, any, false), (any, another, false)] {
        let disk = Arc::new(MemDisk::new());
        campaign_with_inline(&disk, "{\"mods\":[{\"id\":\"mooki/story\"},{\"id\":\"a/plain\"}]}");
        let story = "/p/mods/mooki/story";
        for (at, ids) in [(format!("{story}/mod.toml"), campaign), (format!("{story}/mods/look/mod.toml"), look)] {
            let text = String::from_utf8(disk.read(Path::new(&at), 1 << 16).unwrap()).unwrap();
            let asks = "permissions = [\"exefs\"]\n[campaign]";
            let text = text.replace("[campaign]", asks);
            let text = if at.contains("look") { format!("permissions = [\"exefs\"]\n{text}") } else { text };
            disk.put(at, format!("{text}{ids}"));
        }
        disk.put(format!("{story}/exefs/P.ips"), "PATCHEOF");
        disk.put(format!("{story}/mods/look/exefs/Q.ips"), "PATCHEOF");
        let mut l = Loader::new(LoaderConfig { game: Some(games::Target::of(None, None)), ..config(&disk, &[]) });
        l.scan();
        let asks = |id: &str| l.rows()[l.row(id).unwrap()].asks;
        assert_eq!(asks("mooki/story"), campaign == any, "{campaign}{look}");
        assert_eq!(asks("mooki/story.look"), campaign == any && look == any, "{campaign}{look}");
        assert!(l.loads("a/plain") && l.rebuild_needed().is_empty(), "{campaign}{look}");
        if !plays {
            assert_eq!(l.campaign(), None, "{campaign}{look}");
            assert!(!l.loads("mooki/story") && !l.loads("mooki/story.look"), "{campaign}{look}");
            assert!(l.campaign_waits().is_none());
        }
        let off = l.rows()[l.row("mooki/story").unwrap()].reason;
        assert_eq!(off == Some(OffReason::Game), campaign == another, "{off:?}");
    }
}

/// A folder that brings cheats names its folder in the tab (what the cheats system mod lists its cheats under), so its
/// page lists them; a folder without, and a manifest mod, name none.
#[test]
fn a_folder_with_cheats_names_its_folder_for_its_page() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/infinite/cheats/0123456789abcdef.txt", "[Rupees]\n");
    disk.put("/p/mods/grass/romfs/x.bin", "x");
    disk.put("/p/mods/a/hud/mod.toml", script_mod("a/hud", ""));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let snap = l.tab().snapshot(false);
    let folder = |id: &str| snap.rows.iter().find(|r| r.id == id).map(|r| r.cheats_folder.clone());
    assert_eq!(folder("local/infinite").as_deref(), Some("infinite"));
    assert_eq!(folder("local/grass").as_deref(), Some(""));
    assert_eq!(folder("a/hud").as_deref(), Some(""));
}

#[test]
fn a_mods_code_is_named_by_what_it_has() {
    let f = |n: &[&str]| n.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(code_parts(&f(&["exefs/E0.ips"]), false), "ExeFS patches", "no hook sites named for patches alone");
    assert_eq!(code_parts(&f(&["sites.toml"]), false), "hook sites (sites.toml)");
    assert_eq!(
        code_parts(&f(&["exefs/E0.ips", "sites.toml"]), true),
        "hook sites (sites.toml), ExeFS patches, code modules"
    );
}

/// The Mods tab's "Has" row lists what the mod has, never its name and version again (the description's).
#[test]
fn the_has_row_lists_what_the_mod_has() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/hud/mod.toml", script_mod("a/hud", ""));
    disk.put("/p/mods/a/hud/romfs/x.bin", "x");
    disk.put("/p/mods/a/hud/sites.toml", "format = 1\n");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let i = l.row("a/hud").unwrap();
    let (has, _) = l.texts(i, None);
    assert!(has.contains("Has: a script (main.js), hook sites (sites.toml), RomFS files"), "{has}");
    assert!(!has.contains("1.0.0"), "{has}");
}

/// A confined game with no builder channel cannot keep a yes to a mod's code: the warning says where to accept it,
/// and the Mods tab's Accept keeps nothing.
#[test]
fn a_confined_game_sends_the_player_elsewhere_to_accept_code() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/hook/mod.toml", script_mod("a/hook", "\"hooks.unsafe\""));
    disk.put("/p/mods/a/hook/sites.toml", "format = 1\n");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/hook\",\"on\":true}]}");
    let mut cfg = config(&disk, &[]);
    cfg.sandboxed = confined;
    let mut l = Loader::new(cfg);
    l.scan();
    assert!(!l.accepts_here());
    let row = l.tab().snapshot(false).rows.iter().find(|r| r.id == "a/hook").unwrap().clone();
    assert!(row.warning.ends_with(ACCEPT_ELSEWHERE), "{}", row.warning);
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    l.accept(&mut services, "a/hook");
    assert!(disk.get("/p/trust.json").is_none(), "nothing kept");
    assert!(l.rows()[l.row("a/hook").unwrap()].asks, "still asks");
    assert!(services.perms.borrow().granted("a/hook").iter().next().is_none(), "nor its unsafe tier granted");
}

/// The tests' mod store (a real folder: the store is files), made once for the process: `owner/pinned` at 1.2.0 and
/// 1.3.0, each with a script.
fn pin_store() -> &'static (PathBuf, String, String) {
    static STORE: std::sync::OnceLock<(PathBuf, String, String)> = std::sync::OnceLock::new();
    STORE.get_or_init(|| {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../target/tmp")
            .join(format!("api-loader-pins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let put = |v: &str| {
            let man = script_mod("owner/pinned", "").replace("1.0.0", v);
            let inputs = vec![
                mod_store::Input { path: "mod.toml".into(), data: mod_store::Data::Bytes(man.into_bytes()) },
                mod_store::Input { path: "main.js".into(), data: mod_store::Data::Bytes(v.as_bytes().to_vec()) },
            ];
            let meta = mod_store::Meta {
                id: "owner/pinned".into(),
                version: v.into(),
                source: mod_store::Source { url: "https://example.invalid/r.json".into(), ..Default::default() },
                expected: None,
            };
            mod_store::Store::at(&dir).put(&meta, inputs, std::time::SystemTime::now()).expect("put").hash
        };
        let (a, b) = (put("1.2.0"), put("1.3.0"));
        (dir, a, b)
    })
}

fn pin_switch(name: &str) -> Option<String> {
    (name == crate::store_disk::SWITCH).then(|| pin_store().0.to_string_lossy().into_owned())
}

fn pinned_profile(version: &str, hash: &str) -> String {
    format!(
        "{{\"v\": 1, \"mods\": [{{\"id\": \"owner/pinned\", \"version\": \"{version}\", \"hash\": \"{hash}\", \"on\": true}}, \
         {{\"id\": \"a/dev\", \"path\": \"mods/a/dev\", \"on\": true}}]}}"
    )
}

/// A mod from the store never changes (a new version is a new pin), so the watch leaves it out; a folder mod is
/// watched as before. The builder's `profile_changed` then brings a pin moved to another version: the restart that
/// loads it is offered.
#[test]
fn store_pins_are_not_watched_and_profile_changed_offers_the_new_pin() {
    let (store, v12, v13) = pin_store();
    let mem = Arc::new(MemDisk::new());
    mem.put("/p/mods/a/dev/mod.toml", script_mod("a/dev", ""));
    mem.put("/p/mods/a/dev/main.js", "");
    mem.put("/p/profile.json", pinned_profile("1.2.0", v12));
    let disk: Arc<dyn Disk> = Arc::new(crate::store_disk::StoreDisk::new(Arc::clone(&mem) as Arc<dyn Disk>, store));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk));
    let mut cfg = config(&mem, &[]);
    cfg.disk = disk;
    cfg.switch = pin_switch;
    let mut l = Loader::new(cfg);
    l.start(&main, &mut services);
    let mut scripts = Scripts::default();
    l.frame(&main, &mut services, &mut scripts);
    assert!(scripts.started.contains(&"owner/pinned".to_owned()), "{:?}", scripts.started);
    assert!(l.pinned(&l.rows()[l.row("owner/pinned").unwrap()].path), "its row is a pin");
    assert!(!l.watch.has("owner/pinned"), "a store pin is not");
    assert_eq!(l.tab().snapshot(false).changed, 0);

    // (the builder updated it: the profile pins 1.3.0 now)
    mem.put("/p/profile.json", pinned_profile("1.3.0", v13));
    l.tab().edit(Edit::ProfileChanged);
    l.frame(&main, &mut services, &mut scripts);
    assert_eq!(l.profile_moved, ["owner/pinned"]);
    assert_ne!(l.tab().snapshot(false).changed, 0, "the restart that loads it is offered");
    assert_eq!(mem.text("/p/profile.json").unwrap(), pinned_profile("1.3.0", v13), "nothing written back");

    // (and a switch the builder changed is the row's)
    mem.put(
        "/p/profile.json",
        pinned_profile("1.3.0", v13).replace("\"mods/a/dev\", \"on\": true", "\"mods/a/dev\", \"on\": false"),
    );
    l.tab().edit(Edit::ProfileChanged);
    l.frame(&main, &mut services, &mut scripts);
    assert!(!l.rows()[l.row("a/dev").unwrap()].enabled);
}

/// A disk as the sandbox leaves the profile's `profile.json`: written in place only (a file moved over it would lose
/// the rule that names it, so no stand-in can be made beside it).
struct InPlaceOnly(Arc<MemDisk>);

impl Disk for InPlaceOnly {
    fn read(&self, path: &Path, limit: usize) -> Result<Vec<u8>, crate::disk::DiskError> {
        self.0.read(path, limit)
    }
    fn read_inside(&self, root: &Path, rel: &str, limit: usize) -> Result<Vec<u8>, crate::disk::DiskError> {
        self.0.read_inside(root, rel, limit)
    }
    fn list(&self, dir: &Path) -> Option<Vec<crate::disk::Entry>> {
        self.0.list(dir)
    }
    fn kind(&self, path: &Path) -> Option<EntryKind> {
        self.0.kind(path)
    }
    fn write_atomic(&self, path: &Path, data: &[u8]) -> bool {
        !path.ends_with("profile.json") && self.0.write_atomic(path, data)
    }
    fn write_in_place(&self, path: &Path, data: &[u8]) -> bool {
        self.0.write_in_place(path, data)
    }
    fn rename(&self, from: &Path, to: &Path) -> bool {
        self.0.rename(from, to)
    }
    fn link(&self, from: &Path, to: &Path) -> bool {
        self.0.link(from, to)
    }
    fn remove_file(&self, path: &Path) -> bool {
        self.0.remove_file(path)
    }
    fn remove_dir(&self, path: &Path) -> bool {
        self.0.remove_dir(path)
    }
    fn sync_dir(&self, path: &Path) {
        self.0.sync_dir(path);
    }
    fn make_dirs(&self, path: &Path) -> bool {
        self.0.make_dirs(path)
    }
    fn edit_lock(&self, profile: &Path) -> Option<EditLock> {
        self.0.edit_lock(profile)
    }
    fn file_lock(&self, path: &Path, alone: bool) -> Locking {
        self.0.file_lock(path, alone)
    }
}

/// The Mods tab's switch of a mod is kept in the profile's `profile.json`, on and off, written in place (a confined
/// game's rule names the file: a stand-in moved over it was refused, and the switch never reached the file).
#[test]
fn the_tabs_switch_reaches_the_profile_written_in_place() {
    let mem = Arc::new(MemDisk::new());
    files_mod(&mem, "code-same");
    mem.put(
        "/p/profile.json",
        "{\"v\": 1, \"mods\": [{\"id\": \"local/code-same\", \"path\": \"mods/code-same\", \"on\": false}]}",
    );
    let disk: Arc<dyn Disk> = Arc::new(InPlaceOnly(Arc::clone(&mem)));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk));
    let mut l = Loader::new(LoaderConfig { disk, ..config(&mem, &[]) });
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    for on in [true, false, true] {
        l.tab().edit(Edit::Switch { id: "local/code-same".into(), on });
        l.frame(&main, &mut services, &mut s);
        let text = mem.text("/p/profile.json").unwrap();
        assert!(text.contains(&format!("\"on\": {on}")), "{on}: {text}");
    }
    // (its own write is no change from outside: nothing to apply)
    let now = ModsList::parse(mem.text("/p/profile.json").unwrap().as_bytes()).unwrap();
    assert_eq!(l.list_switches(&now), (Vec::new(), Vec::new()));
}

#[test]
fn a_folder_named_off_is_left_out_and_said() {
    let disk = Arc::new(MemDisk::new());
    files_mod(&disk, "a");
    files_mod(&disk, "-b");
    files_mod(&disk, "_c");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.rows().iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["local/a"]);
    let skipped: Vec<&str> = l.skipped().iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(skipped, ["-b", "_c"]);
    assert!(l.skipped()[0].1.contains("starts with -"));
}

/// A stop by 3 faults, the last at `at`, as the runtime's reap gives it.
fn faults_stop(at: &str, what: &str) -> crate::script::Stop {
    crate::script::Stop {
        why: format!("stopped after 3 faults in a minute; the last, in {at}: {what}"),
        faults: Some(crate::script::FaultStop { count: 3, at: at.into(), what: what.into() }),
    }
}

/// A built-in script mod (system/menu, `always`) at the folder the program's embedded copies are read at.
fn system_menu(disk: &Arc<MemDisk>) -> LoaderConfig {
    disk.put("/g/system_mods/menu/mod.toml", script_mod("system/menu", ""));
    disk.put("/g/system_mods/menu/main.js", "");
    disk.make_dirs(Path::new("/p"));
    let sha = "0".repeat(64);
    let mut cfg = config(disk, &[]);
    cfg.system_table = SystemTable {
        mods: vec![crate::system::SystemEntry {
            name: "menu".into(),
            sha256: sha.into(),
            on: true,
            always: true,
            required: false,
        }]
        .into(),
        ipc: Vec::new().into(),
    };
    cfg
}

#[test]
fn a_built_in_mod_stopped_by_its_faults_starts_again_once_after_a_pause_then_stays_stopped() {
    host_sys::fake::reset();
    let disk = Arc::new(MemDisk::new());
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(system_menu(&disk));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    let i = l.row("system/menu").expect("its row");
    assert_eq!(l.rows()[i].state, State::Running, "{}", l.rows()[i].why);
    let fault_out = |s: &mut Scripts| {
        s.faulted.push("system/menu".into());
        s.reap.push((ModId::new("system/menu"), faults_stop("longshot/ui flush", "it ran 5.7 ms of CPU")));
    };
    // (its faults stop it: stopped, and started again by itself once the pause is over, not before)
    fault_out(&mut s);
    l.frame(&main, &mut services, &mut s);
    assert_eq!(l.rows()[i].state, State::Stopped);
    host_sys::fake::advance(SYSTEM_RESTART_NS - 1_000_000_000);
    l.frame(&main, &mut services, &mut s);
    l.frame(&main, &mut services, &mut s);
    assert_eq!(l.rows()[i].state, State::Stopped, "still in its pause");
    host_sys::fake::advance(1_000_000_000);
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[i].state, State::Running, "{}", l.rows()[i].why);
    assert_eq!(s.started, ["system/menu", "system/menu"]);
    let lines: Vec<String> = host_sys::fake::log_lines().into_iter().map(|(_, t)| t).collect();
    assert!(
        lines.iter().any(|t| t.contains("system/menu: a built-in mod stopped by its faults: it starts again")),
        "{lines:?}"
    );
    // (stopped by its faults again inside cooldown: stays stopped during cooldown, then recovers once cooldown elapses)
    fault_out(&mut s);
    l.frame(&main, &mut services, &mut s);
    host_sys::fake::advance(10 * SYSTEM_RESTART_NS);
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[i].state, State::Stopped);
    assert!(l.rows()[i].why.starts_with("stopped after 3 faults"), "{}", l.rows()[i].why);
    assert_eq!(l.rows()[i].fault_stop.as_ref().map(|f| (f.count, f.at.as_str())), Some((3, "longshot/ui flush")));
    assert_eq!(s.started.len(), 2, "still inside the 60 s cooldown");
    host_sys::fake::advance(SYSTEM_RESTART_COOLDOWN_NS - 10 * SYSTEM_RESTART_NS);
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[i].state, State::Running, "recovers once cooldown elapses: {}", l.rows()[i].why);
    assert_eq!(s.started.len(), 3, "restarted after cooldown");

    // (manual restart while a retry timer is pending clears the obsolete timer)
    fault_out(&mut s);
    l.frame(&main, &mut services, &mut s);
    assert_eq!(l.rows()[i].state, State::Stopped);
    assert!(l.restart("system/menu"));
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[i].state, State::Running, "manual restart recovered it");
    assert_eq!(s.started.len(), 4);
    host_sys::fake::advance(SYSTEM_RESTART_COOLDOWN_NS);
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(s.started.len(), 4, "no spurious extra restart from cleared timer");
}

fn system_mods_dir(name: &str) -> Option<String> {
    (name == crate::system::DIR_SWITCH).then(|| "/src/mods".to_owned())
}

#[test]
fn the_system_mods_dir_switch_runs_the_sources_and_watches_them_for_reload() {
    host_sys::fake::reset();
    let disk = Arc::new(MemDisk::new());
    let mut cfg = system_menu(&disk);
    cfg.switch = system_mods_dir;
    // (the checkout's sources, edited since the build: they hash to another tree than the table's)
    disk.put("/src/mods/menu/mod.toml", script_mod("system/menu", ""));
    disk.put("/src/mods/menu/main.js", "edited");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(cfg);
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    let i = l.row("system/menu").expect("its row");
    assert_eq!(l.rows()[i].state, State::Running, "{}", l.rows()[i].why);
    assert_eq!(l.control_row("system/menu").unwrap().root, Path::new("/src/mods/menu"), "the switch's folder");
    assert!(l.watch().has("system/menu"), "watched as a folder mod");
    // (a reload as a folder mod's: stopped, and started again the next frame from the same folder)
    s.calls.clear();
    assert_eq!(l.watch().request("system/menu"), Ok(()));
    l.frame(&main, &mut services, &mut s);
    assert_eq!(
        s.calls,
        ["check system/menu", "fire dev.reloading system/menu", "take system/menu", "stop system/menu"]
    );
    l.frame(&main, &mut services, &mut s);
    assert_eq!(l.rows()[i].state, State::Running, "{}", l.rows()[i].why);
    assert_eq!(s.started, ["system/menu", "system/menu"]);
}

#[test]
fn with_no_profile_the_system_mods_dir_is_what_the_watch_covers() {
    host_sys::fake::reset();
    let disk = Arc::new(MemDisk::new());
    let mut cfg = system_menu(&disk);
    cfg.switch = system_mods_dir;
    cfg.profile = None;
    disk.put("/src/mods/menu/mod.toml", script_mod("system/menu", ""));
    disk.put("/src/mods/menu/main.js", "edited");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(cfg);
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    assert_eq!(l.rows()[l.row("system/menu").unwrap()].state, State::Running);
    assert_eq!(l.watch_root(), Some(PathBuf::from("/src/mods")), "watched with no profile");
    assert!(l.watch().has("system/menu"));
    // (with no profile and the installed copies, nothing is watched)
    let disk = Arc::new(MemDisk::new());
    let mut cfg = system_menu(&disk);
    cfg.profile = None;
    let l = Loader::new(cfg);
    assert_eq!(l.watch_root(), None);
}

#[test]
fn installed_system_mods_are_not_watched() {
    host_sys::fake::reset();
    let disk = Arc::new(MemDisk::new());
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(system_menu(&disk));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    assert_eq!(l.rows()[l.row("system/menu").unwrap()].state, State::Running);
    assert!(!l.watch().has("system/menu"));
}

#[test]
fn a_players_mod_stopped_by_its_faults_stays_stopped() {
    host_sys::fake::reset();
    let disk = Arc::new(MemDisk::new());
    let (main, mut services, mut l, mut s) = running_hud(&disk);
    s.faulted.push("a/hud".into());
    s.reap.push((ModId::new("a/hud"), faults_stop("the frame", "x")));
    l.frame(&main, &mut services, &mut s);
    host_sys::fake::advance(10 * SYSTEM_RESTART_NS);
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[l.row("a/hud").unwrap()].state, State::Stopped);
    assert_eq!(s.started, ["a/hud"]);
}

/// A mod of the unsafe tier is not labelled in its row's words (its permissions, and what each lets it do, are asked
/// about and listed on their own).
#[test]
fn an_unsafe_mods_row_has_no_label() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/mem/mod.toml", script_mod("a/mem", "\"memory.write\""));
    disk.put("/p/mods/a/mem/main.js", "");
    profile(&disk, &[("a/mem", true)]);
    let (_main, _services, l, _s) = running_looks(&disk);
    let detail = l.texts(l.row("a/mem").expect("a row"), None).0;
    assert_eq!(detail, "Has: a script (main.js). Permissions: memory.write.");
}

// ---- Menu themes

#[test]
fn the_loading_mods_themes_are_published_and_a_saved_file_is_taken_in() {
    let _g = crate::themes::TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    host_sys::fake::reset();
    let disk = Arc::new(MemDisk::new());
    disk.put(
        "/p/mods/a/night/mod.toml",
        "id = \"a/night\"\nname = \"Night\"\nversion = \"1.0.0\"\nthemes = [\"themes/midnight.theme.toml\"]\n",
    );
    disk.put("/p/mods/a/night/themes/midnight.theme.toml", "name = \"Midnight\"\n[sizes]\nrow = 40\n");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/night\",\"on\":true}]}");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    l.publish_themes();
    let row = |n| crate::themes::get(n).size(game_ui::style::SizeToken::Row);
    assert_eq!(crate::themes::added_names(), ["Midnight"]);
    assert_eq!(crate::themes::value_of("a/night:midnight"), 3);
    assert_eq!(row(3), 40.0);
    assert!(!l.themes_frame(1_000_000_000), "nothing changed");
    // (a save that is no theme: the values before stay)
    disk.put("/p/mods/a/night/themes/midnight.theme.toml", "name = \"Midnight\"\n[sizes]\nrow = 1\n");
    assert!(!l.themes_frame(2_000_000_000));
    assert_eq!(row(3), 40.0);
    disk.put("/p/mods/a/night/themes/midnight.theme.toml", "name = \"Midnight 2\"\n[sizes]\nrow = 64\n\n");
    assert!(!l.themes_frame(2_100_000_000), "not looked at again so soon");
    assert!(l.themes_frame(3_000_000_000));
    assert_eq!((row(3), crate::themes::added_names()), (64.0, vec!["Midnight 2".to_owned()]));
    crate::themes::publish(crate::themes::Themes::default());
}

/// A mod folder of Menu themes alone, with one theme, `Midnight`.
fn theme_mod(disk: &MemDisk, id: &str) {
    let manifest =
        format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\nthemes = [\"themes/midnight.theme.toml\"]\n");
    disk.put(format!("/p/mods/{id}/mod.toml"), manifest);
    disk.put(format!("/p/mods/{id}/themes/midnight.theme.toml"), "name = \"Midnight\"\n");
}

/// A loader run for two frames over `disk`, its themes published first, as the game's start does.
fn running_themes(disk: &Arc<MemDisk>) -> (MainThread, Services, Loader, Scripts) {
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(disk, &[]));
    l.scan();
    l.publish_themes();
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    for _ in 0..2 {
        l.frame(&main, &mut services, &mut s);
    }
    (main, services, l, s)
}

#[test]
fn a_themes_mod_added_while_the_game_runs_is_switched_at_once_and_leaves_with_its_folder() {
    let _g = crate::themes::TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    host_sys::fake::reset();
    crate::themes::publish(crate::themes::Themes::default());
    let disk = Arc::new(MemDisk::new());
    profile(&disk, &[]);
    disk.put("/p/mods/readme.txt", "x");
    let (main, mut services, mut l, mut s) = running_themes(&disk);
    theme_mod(&disk, "a/night");
    changed_now(&mut l, &main, &mut services, &mut s);
    let r = row(&l, "a/night");
    assert!(r.live && !r.enabled, "off, as a start would have it: {}", r.why);
    assert_ne!(r.state, State::Held);
    assert_eq!(l.changed(), 0, "no restart offered");
    assert!(crate::themes::added_names().is_empty());
    // (the player's choice of it, kept in the settings by its key: Modern dark while the mod is off)
    assert_eq!(crate::themes::value_of("a/night:midnight"), 0);
    switch(&mut l, &main, &mut services, &mut s, "a/night", true);
    assert_eq!(crate::themes::added_names(), ["Midnight"]);
    assert_eq!(crate::themes::value_of("a/night:midnight"), 3);
    assert!(note(&l, "a/night").contains("Menu theme row"), "{}", note(&l, "a/night"));
    assert_eq!(l.changed(), 0);
    switch(&mut l, &main, &mut services, &mut s, "a/night", false);
    assert!(crate::themes::added_names().is_empty());
    assert_eq!(crate::themes::value_of("a/night:midnight"), 0);
    assert_eq!(l.changed(), 0);
    switch(&mut l, &main, &mut services, &mut s, "a/night", true);
    assert_eq!(crate::themes::value_of("a/night:midnight"), 3, "chosen again");
    remove_tree(&disk, Path::new("/p/mods/a/night"));
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(l.rows().is_empty(), "{:?}", ids(&l));
    assert!(crate::themes::added_names().is_empty());
    assert_eq!(l.changed(), 0);
    // (and back again: its switch is the profile's)
    theme_mod(&disk, "a/night");
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(row(&l, "a/night").enabled);
    assert_eq!(crate::themes::added_names(), ["Midnight"]);
    assert_eq!(l.changed(), 0);
    crate::themes::publish(crate::themes::Themes::default());
}

/// A themes mod that was here at the start is switched at once too; one that also brings presets joins as well, and one
/// that brings cheats still waits for a start.
#[test]
fn a_themes_mod_of_the_start_is_switched_while_the_game_runs() {
    let _g = crate::themes::TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    host_sys::fake::reset();
    crate::themes::publish(crate::themes::Themes::default());
    let disk = Arc::new(MemDisk::new());
    theme_mod(&disk, "a/night");
    profile(&disk, &[("a/night", true)]);
    let (main, mut services, mut l, mut s) = running_themes(&disk);
    assert!(row(&l, "a/night").live);
    assert_eq!(crate::themes::added_names(), ["Midnight"]);
    switch(&mut l, &main, &mut services, &mut s, "a/night", false);
    assert!(crate::themes::added_names().is_empty());
    assert_eq!(l.changed(), 0);
    looks_mod(&disk, "a/both");
    disk.put(
        "/p/mods/a/both/mod.toml",
        "id = \"a/both\"\nname = \"Both\"\nversion = \"1.0.0\"\napi = \"0.3\"\npermissions = [\"gfx.shader\"]\n\
         themes = [\"day.theme.toml\"]\n",
    );
    disk.put("/p/mods/a/both/day.theme.toml", "name = \"Day\"\n");
    theme_mod(&disk, "a/files");
    disk.put("/p/mods/a/files/cheats/x.txt", "x");
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(row(&l, "a/both").live, "{}", row(&l, "a/both").why);
    assert_eq!(row(&l, "a/files").state, State::Held);
    assert_ne!(l.changed(), 0, "the one with cheats offers the restart");
    switch(&mut l, &main, &mut services, &mut s, "a/both", true);
    assert_eq!(crate::themes::added_names(), ["Day"], "the held one's theme is not given");
    assert_eq!(gives(&mut l), ["a/both"]);
    crate::themes::publish(crate::themes::Themes::default());
}

// ---- mods added and removed while the game runs (arrive.rs)

/// A mod added while the game runs, granted, taken away and added again as an update: the update's first unsafe grant
/// takes over the first copy's entry, which the file named when the update was bound (never taken as a replacement's
/// and dropped, to be asked again at every start).
#[test]
fn a_grant_for_a_copy_joined_while_the_game_runs_takes_over_the_entry_it_was_bound_with() {
    let disk = Arc::new(MemDisk::new());
    profile(&disk, &[("a/peek", true)]);
    disk.put("/p/trust.json", "{\"mods\":[]}");
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    let dir = "/p/mods/a/peek";
    let put = |disk: &MemDisk, body: &str| {
        disk.put(format!("{dir}/mod.toml"), script_mod("a/peek", "\"memory.read\""));
        disk.put(format!("{dir}/main.js"), body);
    };
    let granted = |disk: &MemDisk| trust_entry(disk, "a/peek", dir).1;
    let grant = |l: &mut Loader, services: &mut Services, s: &mut Scripts, disk: &MemDisk| {
        l.tab().edit(Edit::Permission { id: "a/peek".into(), name: "memory.read".into(), on: true });
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while granted(disk).as_deref() != Some("[\"memory.read\"]") && std::time::Instant::now() < until {
            l.frame(&main, services, s);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        for _ in 0..5 {
            l.frame(&main, services, s);
        }
    };
    put(&disk, "// one");
    changed_now(&mut l, &main, &mut services, &mut s);
    grant(&mut l, &mut services, &mut s, &disk);
    assert_eq!(granted(&disk).as_deref(), Some("[\"memory.read\"]"), "the first copy granted");
    remove_tree(&disk, Path::new(dir));
    changed_now(&mut l, &main, &mut services, &mut s);
    put(&disk, "// two");
    changed_now(&mut l, &main, &mut services, &mut s);
    grant(&mut l, &mut services, &mut s, &disk);
    assert_eq!(
        granted(&disk).as_deref(),
        Some("[\"memory.read\"]"),
        "the update's entry, granted: {:?}",
        disk.text("/p/trust.json")
    );
    // (and back to the first copy: the file names the update now, so its grant is made again, not taken as asked
    // already from the first time)
    remove_tree(&disk, Path::new(dir));
    changed_now(&mut l, &main, &mut services, &mut s);
    put(&disk, "// one");
    changed_now(&mut l, &main, &mut services, &mut s);
    grant(&mut l, &mut services, &mut s, &disk);
    assert_eq!(l.trust_close(std::time::Duration::from_secs(5)), 0);
    assert_eq!(
        granted(&disk).as_deref(),
        Some("[\"memory.read\"]"),
        "the first copy's entry again, granted: {:?}",
        disk.text("/p/trust.json")
    );
}

/// A mod taken away and put back while the revocation of its unsafe grant is part way through its write does not have
/// the grant again (BeanBot's L17): the loader's view of the file, kept from before the write, still names it, but the
/// change on its way is what the mod has, before the answer and after.
#[test]
fn a_mod_rejoining_while_its_revocation_is_part_way_has_no_grant() {
    let mem = Arc::new(MemDisk::new());
    profile(&mem, &[("a/peek", true)]);
    let dir = "/p/mods/a/peek";
    let put = |mem: &MemDisk| {
        mem.put(format!("{dir}/mod.toml"), script_mod("a/peek", "\"memory.read\""));
        mem.put(format!("{dir}/main.js"), "");
    };
    put(&mem);
    mem.put(
        "/p/trust.json",
        format!(
            "{{\"mods\":[{{\"id\":\"a/peek\",\"from\":\"{}\",\"granted\":[\"memory.read\"]}}]}}",
            disk_from(&*mem, dir)
        ),
    );
    let locks = Arc::new(Locks::new(&mem, false));
    let mut cfg = config(&mem, &[]);
    cfg.disk = Arc::clone(&locks) as Arc<dyn Disk>;
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&mem) as Arc<dyn Disk>);
    let mut l = Loader::new(cfg);
    l.scan();
    let _ = l.reshade_packs(&[]);
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    for _ in 0..2 {
        l.frame(&main, &mut services, &mut s);
    }
    let has = |services: &Services| services.perms.borrow().has("a/peek", "memory.read");
    assert!(has(&services), "granted at the start");
    // (the grant taken back: its write held part way, the file torn)
    locks.tear_at.store(1, std::sync::atomic::Ordering::Relaxed);
    locks.tear_hold.store(true, std::sync::atomic::Ordering::Relaxed);
    l.tab().edit(Edit::Permission { id: "a/peek".into(), name: "memory.read".into(), on: false });
    l.frame(&main, &mut services, &mut s);
    wait_until(|| locks.torn.load(std::sync::atomic::Ordering::Relaxed));
    assert!(!has(&services), "taken back");
    // (the same copy taken away and put back meanwhile)
    remove_tree(&mem, Path::new(dir));
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(l.row("a/peek").is_none(), "taken away");
    put(&mem);
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(l.row("a/peek").is_some(), "back");
    assert!(!has(&services), "not granted again while its revocation is on its way");
    // (the write done, and answered)
    locks.tear_hold.store(false, std::sync::atomic::Ordering::Relaxed);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !l.trust_queued.is_empty() && std::time::Instant::now() < until {
        l.frame(&main, &mut services, &mut s);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(l.trust_queued.is_empty(), "answered");
    assert!(!has(&services), "not granted after the answer either");
    assert_eq!(l.trust_close(std::time::Duration::from_secs(5)), 0);
    assert_eq!(trust_entry(&mem, "a/peek", dir).1.as_deref(), Some("[]"), "{:?}", mem.text("/p/trust.json"));
}

/// A mod put back after the tools cleared its trust entry, while a change of its unsafe grants is on its way, is not
/// granted from that change (BeanBot's L18): a joining copy starts from the file as read, and the change on its way
/// only takes away; and the change, once made, adds back none of the names it left as they were.
#[test]
fn a_copy_put_back_after_its_entry_was_cleared_has_no_grant_from_a_change_on_its_way() {
    let mem = Arc::new(MemDisk::new());
    profile(&mem, &[("a/peek", true)]);
    let dir = "/p/mods/a/peek";
    let put = |mem: &MemDisk| {
        // (both optional: the mod starts with what it is granted)
        mem.put(
            format!("{dir}/mod.toml"),
            format!("{}optionalPermissions = [\"memory.read\", \"memory.write\"]\n", script_mod("a/peek", "")),
        );
        mem.put(format!("{dir}/main.js"), "");
    };
    put(&mem);
    mem.put(
        "/p/trust.json",
        format!(
            "{{\"mods\":[{{\"id\":\"a/peek\",\"from\":\"{}\",\"granted\":[\"memory.read\",\"memory.write\"]}}]}}",
            disk_from(&*mem, dir)
        ),
    );
    let locks = Arc::new(Locks::new(&mem, false));
    let mut cfg = config(&mem, &[]);
    cfg.disk = Arc::clone(&locks) as Arc<dyn Disk>;
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&mem) as Arc<dyn Disk>);
    let mut l = Loader::new(cfg);
    l.scan();
    let _ = l.reshade_packs(&[]);
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    for _ in 0..2 {
        l.frame(&main, &mut services, &mut s);
    }
    let has = |services: &Services, p: &str| services.perms.borrow().has("a/peek", p);
    assert!(has(&services, "memory.read") && has(&services, "memory.write"), "granted at the start");
    // (memory.write taken back: its change on its way, the writer's read of the file held)
    locks.read_hold.store(true, std::sync::atomic::Ordering::Relaxed);
    l.tab().edit(Edit::Permission { id: "a/peek".into(), name: "memory.write".into(), on: false });
    l.frame(&main, &mut services, &mut s);
    wait_until(|| locks.reads_held.load(std::sync::atomic::Ordering::Relaxed) > 0);
    assert!(has(&services, "memory.read") && !has(&services, "memory.write"), "memory.write taken back");
    // (the mod taken away, its entry cleared by the tools, the same copy put back: the file read whole)
    remove_tree(&mem, Path::new(dir));
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(l.row("a/peek").is_none(), "taken away");
    mem.put("/p/trust.json", "{\"mods\":[]}");
    put(&mem);
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(l.row("a/peek").is_some(), "back");
    assert!(!has(&services, "memory.read"), "not granted from the change on its way");
    assert!(!has(&services, "memory.write"));
    // (the change made, and answered)
    locks.read_hold.store(false, std::sync::atomic::Ordering::Relaxed);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !l.trust_queued.is_empty() && std::time::Instant::now() < until {
        l.frame(&main, &mut services, &mut s);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(l.trust_queued.is_empty(), "answered");
    assert!(!has(&services, "memory.read") && !has(&services, "memory.write"), "nor after the answer");
    assert_eq!(l.trust_close(std::time::Duration::from_secs(5)), 0);
    let granted = trust_entry(&mem, "a/peek", dir).1;
    assert!(
        granted.as_deref().is_none_or(|g| !g.contains("memory.read")),
        "the cleared grant not written back: {:?}",
        mem.text("/p/trust.json")
    );
}

/// A grant whose write fails while a second permission is switched on and off again behind it is made all the same
/// (BeanBot's also-noticed on 5e72e7c1f): the newest change asked ends at the failed one's list, but the changes after it
/// each make only what they changed, so the failed one's own change is made again after them.
#[test]
fn a_failed_grant_is_made_again_after_changes_that_end_where_it_did() {
    let mem = Arc::new(MemDisk::new());
    profile(&mem, &[("a/peek", true)]);
    let dir = "/p/mods/a/peek";
    mem.put(
        format!("{dir}/mod.toml"),
        format!("{}optionalPermissions = [\"memory.read\", \"memory.write\"]\n", script_mod("a/peek", "")),
    );
    mem.put(format!("{dir}/main.js"), "");
    mem.put("/p/trust.json", "{\"mods\":[]}");
    let locks = Arc::new(Locks::new(&mem, false));
    let mut cfg = config(&mem, &[]);
    cfg.disk = Arc::clone(&locks) as Arc<dyn Disk>;
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&mem) as Arc<dyn Disk>);
    let mut l = Loader::new(cfg);
    l.scan();
    let _ = l.reshade_packs(&[]);
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    for _ in 0..2 {
        l.frame(&main, &mut services, &mut s);
    }
    // (memory.read granted, its write refused; memory.write switched on and off behind it, the writer's reads held
    // until all three are asked)
    locks.refuse_at.store(1, std::sync::atomic::Ordering::Relaxed);
    locks.read_hold.store(true, std::sync::atomic::Ordering::Relaxed);
    let edit = |l: &mut Loader, services: &mut Services, s: &mut Scripts, name: &str, on: bool| {
        l.tab().edit(Edit::Permission { id: "a/peek".into(), name: name.into(), on });
        l.frame(&main, services, s);
    };
    edit(&mut l, &mut services, &mut s, "memory.read", true);
    edit(&mut l, &mut services, &mut s, "memory.write", true);
    edit(&mut l, &mut services, &mut s, "memory.write", false);
    locks.read_hold.store(false, std::sync::atomic::Ordering::Relaxed);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !l.trust_queued.is_empty() && std::time::Instant::now() < until {
        l.frame(&main, &mut services, &mut s);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(l.trust_queued.is_empty(), "answered");
    assert_eq!(l.trust_close(std::time::Duration::from_secs(5)), 0);
    assert!(locks.writes.load(std::sync::atomic::Ordering::Relaxed) >= 3, "every change written");
    assert_eq!(
        trust_entry(&mem, "a/peek", dir).1.as_deref(),
        Some("[\"memory.read\"]"),
        "the failed grant made again: {:?}",
        mem.text("/p/trust.json")
    );
}

/// Changes of the grants that are never kept end: two on their way, every write refused and the builder answering no
/// (a confined game: the builder refusing a widening, by design), give at most one change more each, never a chain of
/// them for the rest of the run.
#[test]
fn changes_of_the_grants_never_kept_end() {
    for sandboxed in [false, true] {
        let mem = Arc::new(MemDisk::new());
        profile(&mem, &[("a/peek", true)]);
        let dir = "/p/mods/a/peek";
        mem.put(
            format!("{dir}/mod.toml"),
            format!("{}optionalPermissions = [\"memory.read\", \"memory.write\"]\n", script_mod("a/peek", "")),
        );
        mem.put(format!("{dir}/main.js"), "");
        mem.put("/p/trust.json", "{\"mods\":[]}");
        let locks = Arc::new(Locks::new(&mem, false));
        let mut cfg = config(&mem, &[]);
        cfg.disk = Arc::clone(&locks) as Arc<dyn Disk>;
        if sandboxed {
            cfg.sandboxed = confined;
        }
        let main = MainThread::for_tests();
        let mut services = Services::for_tests(Arc::clone(&mem) as Arc<dyn Disk>);
        let mut l = Loader::new(cfg);
        l.scan();
        let _ = l.reshade_packs(&[]);
        l.start(&main, &mut services);
        let mut s = Scripts::default();
        for _ in 0..2 {
            l.frame(&main, &mut services, &mut s);
        }
        // (two grants on their way, the writer's reads held until both are asked; nothing kept)
        locks.refuse_all.store(true, std::sync::atomic::Ordering::Relaxed);
        locks.read_hold.store(true, std::sync::atomic::Ordering::Relaxed);
        for name in ["memory.read", "memory.write"] {
            l.tab().edit(Edit::Permission { id: "a/peek".into(), name: name.into(), on: true });
            l.frame(&main, &mut services, &mut s);
        }
        locks.read_hold.store(false, std::sync::atomic::Ordering::Relaxed);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !l.trust_queued.is_empty() && std::time::Instant::now() < until {
            l.frame(&main, &mut services, &mut s);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(l.trust_queued.is_empty(), "they end (confined: {sandboxed})");
        // (each change reads the file once, a confined game's before its request to the builder: the changes made)
        let made = locks.worker_reads.load(std::sync::atomic::Ordering::Relaxed);
        let most = if sandboxed { 2 } else { 4 };
        assert!(made <= most, "at most one change more each: {made} made (confined: {sandboxed})");
        assert_eq!(l.trust_close(std::time::Duration::from_secs(5)), 0);
    }
}

/// The Mods tab says a change was not kept until the file holds what the mod was asked to have: a revocation and its
/// follow-up both not kept, a later change of another permission made behind them (from the follow-up's list) does not
/// clear the note while the revoked permission is still in the file.
#[test]
fn a_revocation_never_kept_is_said_after_a_later_change_is_kept() {
    let mem = Arc::new(MemDisk::new());
    profile(&mem, &[("a/peek", true)]);
    let dir = "/p/mods/a/peek";
    mem.put(
        format!("{dir}/mod.toml"),
        format!("{}optionalPermissions = [\"memory.read\", \"memory.write\"]\n", script_mod("a/peek", "")),
    );
    mem.put(format!("{dir}/main.js"), "");
    mem.put(
        "/p/trust.json",
        format!(
            "{{\"mods\":[{{\"id\":\"a/peek\",\"from\":\"{}\",\"granted\":[\"memory.read\",\"memory.write\"]}}]}}",
            disk_from(&*mem, dir)
        ),
    );
    let locks = Arc::new(Locks::new(&mem, false));
    let mut cfg = config(&mem, &[]);
    cfg.disk = Arc::clone(&locks) as Arc<dyn Disk>;
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&mem) as Arc<dyn Disk>);
    let mut l = Loader::new(cfg);
    l.scan();
    let _ = l.reshade_packs(&[]);
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    for _ in 0..2 {
        l.frame(&main, &mut services, &mut s);
    }
    let edit = |l: &mut Loader, services: &mut Services, s: &mut Scripts, name: &str, on: bool| {
        l.tab().edit(Edit::Permission { id: "a/peek".into(), name: name.into(), on });
        l.frame(&main, services, s);
    };
    // (memory.write taken back, then memory.read: the first's write refused, the second's kept; the first's follow-up
    // refused too, and memory.read granted again while it is on its way)
    locks.refuse_mask.store((1 << 1) | (1 << 3), std::sync::atomic::Ordering::Relaxed);
    locks.read_hold.store(true, std::sync::atomic::Ordering::Relaxed);
    edit(&mut l, &mut services, &mut s, "memory.write", false);
    edit(&mut l, &mut services, &mut s, "memory.read", false);
    locks.read_hold.store(false, std::sync::atomic::Ordering::Relaxed);
    wait_until(|| locks.writes.load(std::sync::atomic::Ordering::Relaxed) >= 2);
    let held = locks.reads_held.load(std::sync::atomic::Ordering::Relaxed);
    locks.read_hold.store(true, std::sync::atomic::Ordering::Relaxed);
    frames_until(&mut l, &main, &mut services, || locks.reads_held.load(std::sync::atomic::Ordering::Relaxed) > held);
    edit(&mut l, &mut services, &mut s, "memory.read", true);
    locks.read_hold.store(false, std::sync::atomic::Ordering::Relaxed);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !l.trust_queued.is_empty() && std::time::Instant::now() < until {
        l.frame(&main, &mut services, &mut s);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(l.trust_queued.is_empty(), "answered");
    assert_eq!(l.trust_close(std::time::Duration::from_secs(5)), 0);
    let kept_write = trust_entry(&mem, "a/peek", dir).1.is_some_and(|g| g.contains("memory.write"));
    assert!(
        !kept_write || l.trust_failed.iter().any(|f| f.0 == "a/peek"),
        "memory.write still in the file, and the tab says nothing: {:?}",
        mem.text("/p/trust.json")
    );
}

/// The Mods tab's note of a change not kept goes once a later change makes it, though another program (an Accept)
/// added a grant of its own to the entry between that change's asking and its write: only the permissions whose
/// change was not kept are compared with the file.
#[test]
fn a_change_made_again_clears_the_note_though_another_grant_was_added_meanwhile() {
    let mem = Arc::new(MemDisk::new());
    profile(&mem, &[("a/peek", true)]);
    let dir = "/p/mods/a/peek";
    mem.put(
        format!("{dir}/mod.toml"),
        format!("{}optionalPermissions = [\"memory.read\", \"memory.write\"]\n", script_mod("a/peek", "")),
    );
    mem.put(format!("{dir}/main.js"), "");
    let from = disk_from(&*mem, dir);
    let trust =
        |granted: &str| format!("{{\"mods\":[{{\"id\":\"a/peek\",\"from\":\"{from}\",\"granted\":{granted}}}]}}");
    mem.put("/p/trust.json", trust("[\"memory.read\",\"memory.write\"]"));
    let locks = Arc::new(Locks::new(&mem, false));
    let mut cfg = config(&mem, &[]);
    cfg.disk = Arc::clone(&locks) as Arc<dyn Disk>;
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&mem) as Arc<dyn Disk>);
    let mut l = Loader::new(cfg);
    l.scan();
    let _ = l.reshade_packs(&[]);
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    for _ in 0..2 {
        l.frame(&main, &mut services, &mut s);
    }
    let answered = |l: &mut Loader, services: &mut Services, s: &mut Scripts| {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !l.trust_queued.is_empty() && std::time::Instant::now() < until {
            l.frame(&main, services, s);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(l.trust_queued.is_empty(), "answered");
    };
    let said = |l: &Loader| l.trust_failed.iter().any(|f| f.0 == "a/peek");
    // (memory.write taken back, its write refused: said)
    locks.refuse_at.store(1, std::sync::atomic::Ordering::Relaxed);
    l.tab().edit(Edit::Permission { id: "a/peek".into(), name: "memory.write".into(), on: false });
    l.frame(&main, &mut services, &mut s);
    answered(&mut l, &mut services, &mut s);
    assert!(said(&l), "not kept, and said");
    // (memory.read taken back too, compared with the file: memory.write's change made with it; the Accept's exefs
    // added to the entry between its asking and its write)
    locks.read_hold.store(true, std::sync::atomic::Ordering::Relaxed);
    l.tab().edit(Edit::Permission { id: "a/peek".into(), name: "memory.read".into(), on: false });
    l.frame(&main, &mut services, &mut s);
    wait_until(|| locks.reads_held.load(std::sync::atomic::Ordering::Relaxed) > 0);
    mem.put("/p/trust.json", trust("[\"memory.read\",\"memory.write\",\"exefs\"]"));
    locks.read_hold.store(false, std::sync::atomic::Ordering::Relaxed);
    answered(&mut l, &mut services, &mut s);
    assert_eq!(l.trust_close(std::time::Duration::from_secs(5)), 0);
    assert_eq!(trust_entry(&mem, "a/peek", dir).1.as_deref(), Some("[\"exefs\"]"), "{:?}", mem.text("/p/trust.json"));
    assert!(!said(&l), "made: no longer said");
}

/// The builder's `profile_changed`, and the frames it takes effect in.
fn changed_now(l: &mut Loader, main: &MainThread, services: &mut Services, s: &mut Scripts) {
    l.tab().edit(Edit::ProfileChanged);
    for _ in 0..6 {
        l.frame(main, services, s);
    }
}

fn profile(disk: &MemDisk, entries: &[(&str, bool)]) {
    let mods: Vec<String> = entries.iter().map(|(id, on)| format!("{{\"id\":\"{id}\",\"on\":{on}}}")).collect();
    disk.put("/p/profile.json", format!("{{\"mods\":[{}]}}", mods.join(",")));
}

/// A script mod's folder, with `extra` lines of its manifest.
fn add_script(disk: &MemDisk, id: &str, extra: &str) {
    disk.put(format!("/p/mods/{id}/mod.toml"), format!("{}{extra}", script_mod(id, "")));
    disk.put(format!("/p/mods/{id}/main.js"), "");
}

/// A folder removed with everything in it.
fn remove_tree(disk: &MemDisk, dir: &Path) {
    for e in disk.list(dir).unwrap_or_default() {
        let path = dir.join(e.name.expect("a name"));
        if e.kind == EntryKind::Dir {
            remove_tree(disk, &path);
        } else {
            assert!(disk.remove_file(&path));
        }
    }
    assert!(disk.remove_dir(dir), "{}", dir.display());
}

fn row<'a>(l: &'a Loader, id: &str) -> &'a Row {
    &l.rows()[l.row(id).unwrap_or_else(|| panic!("no row {id}"))]
}

fn ids(l: &Loader) -> Vec<&str> {
    l.rows().iter().map(|r| r.id.as_str()).collect()
}

fn note(l: &Loader, id: &str) -> String {
    l.texts(l.row(id).expect("a row"), None).1
}

#[test]
fn a_presets_mod_added_while_the_game_runs_is_switched_at_once_and_leaves_with_its_folder() {
    let disk = Arc::new(MemDisk::new());
    profile(&disk, &[]);
    disk.put("/p/mods/readme.txt", "x");
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    assert!(l.rows().is_empty());
    looks_mod(&disk, "a/looks");
    changed_now(&mut l, &main, &mut services, &mut s);
    let r = row(&l, "a/looks");
    assert!(r.live && !r.enabled, "off, as a start would have it");
    assert_eq!(l.changed(), 0, "no restart offered");
    assert!(gives(&mut l).is_empty());
    switch(&mut l, &main, &mut services, &mut s, "a/looks", true);
    assert!(l.take_reshade_changed());
    assert_eq!(gives(&mut l), ["a/looks"]);
    assert_eq!(l.changed(), 0);
    assert!(disk.text("/p/profile.json").unwrap().contains("a/looks"), "its switch is kept");
    remove_tree(&disk, Path::new("/p/mods/a/looks"));
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(l.rows().is_empty());
    assert!(l.take_reshade_changed());
    assert!(gives(&mut l).is_empty());
    assert_eq!(l.changed(), 0);
    // (and back again: its switch is the profile's)
    looks_mod(&disk, "a/looks");
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(row(&l, "a/looks").enabled);
    assert_eq!(gives(&mut l), ["a/looks"]);
    assert_eq!(l.changed(), 0);
}

#[test]
fn the_title_logo_is_wanted_while_a_loaded_mod_lists_the_title_menu() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/title/mod.toml", script_mod("a/title", "\"ui.titlemenu\""));
    disk.put("/p/mods/a/title/main.js", "");
    disk.put("/p/mods/a/other/mod.toml", script_mod("a/other", "\"state.read\""));
    disk.put("/p/mods/a/other/main.js", "");
    profile(&disk, &[("a/title", false), ("a/other", true)]);
    let (_, _, l, _) = running_looks(&disk);
    assert!(!l.title_logo_wanted(), "the mod listing it is off: the texture index is not read for it");
    let list = |granted: &str| format!("{{\"mods\":[{{\"id\":\"a/title\",\"on\":true{granted}}}]}}");
    disk.put("/p/profile.json", list(",\"granted\":[\"ui.titlemenu\"]"));
    let (_, _, l, _) = running_looks(&disk);
    assert!(l.loads("a/title") && l.title_logo_wanted());
    // (held for the permission: allowed, it joins this run, where the logo can still be made its own)
    disk.put("/p/profile.json", list(""));
    let (_, _, l, _) = running_looks(&disk);
    assert!(!l.loads("a/title") && l.title_logo_wanted());
    // (one with files of its own joins none: the next start makes the logo swappable)
    disk.put("/p/mods/a/title/romfs/x.bin", "x");
    let (_, _, l, _) = running_looks(&disk);
    assert!(!l.loads("a/title") && !l.title_logo_wanted());
}

/// A campaign with no code gives its own title screen: its logo makes the logo swappable and shows as the game starts,
/// for the campaign played alone.
#[test]
fn the_played_campaigns_title_screen_shows_as_the_game_starts() {
    let _alone = crate::textures::title_look_alone();
    let disk = Arc::new(MemDisk::new());
    let tale = |id: &str, look: &str| {
        format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\n[campaign]\ntitle = \"T\"\n{look}")
    };
    let png = |v: u8| content::assets::png::encode_rgba(1, 1, &[v; 4]).expect("a PNG");
    let look = "[campaign.titleScreen]\nlogo = \"art/logo.png\"\n";
    disk.put("/p/mods/a/one/mod.toml", tale("a/one", look));
    disk.put("/p/mods/a/one/art/logo.png", png(1));
    disk.put("/p/mods/a/two/mod.toml", tale("a/two", look));
    disk.put("/p/mods/a/two/art/logo.png", png(2));
    disk.put("/p/mods/a/plain/mod.toml", tale("a/plain", ""));
    let shown = || crate::textures::title_logo_png().map(|p| p.to_vec());

    crate::textures::stand_in_logo_swappable(true);
    profile(&disk, &[("a/two", true), ("a/one", true)]);
    let (_, _, l, _) = running_looks(&disk);
    assert!(l.campaign() == Some("a/two") && l.title_logo_wanted());
    assert_eq!(shown(), Some(png(2)), "the one played, with no permission and no code");
    crate::textures::set_title_logo(None);

    profile(&disk, &[("a/plain", true), ("a/one", true)]);
    let (_, _, l, _) = running_looks(&disk);
    assert!(l.campaign() == Some("a/plain") && !l.title_logo_wanted());
    assert_eq!(shown(), None, "it gives none");
    crate::textures::stand_in_logo_swappable(false);
}

#[test]
fn a_texture_pack_is_added_switched_edited_and_removed_while_the_game_runs() {
    let disk = Arc::new(MemDisk::new());
    profile(&disk, &[]);
    disk.put("/p/mods/readme.txt", "x");
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    l.watch().start_for_tests("/p/mods", "/p/profile.json", &[]);
    assert!(packs(&mut l).is_empty());
    assert!(!l.take_textures_changed());
    pack_mod(&disk, "a/grass");
    changed_now(&mut l, &main, &mut services, &mut s);
    let r = row(&l, "a/grass");
    assert!(r.live && !r.enabled, "off, as a start would have it");
    assert_eq!(l.changed(), 0, "no restart offered");
    assert!(packs(&mut l).is_empty());
    switch(&mut l, &main, &mut services, &mut s, "a/grass", true);
    assert!(l.take_textures_changed());
    assert_eq!(packs(&mut l), ["a/grass"]);
    assert!(!l.take_textures_changed(), "asked once a change");
    assert!(note(&l, "a/grass").contains("its textures replace the game's"), "{}", note(&l, "a/grass"));
    assert_eq!(l.changed(), 0);
    // (an image edited: the packs read again)
    disk.put("/p/mods/a/grass/textures/Grass.png", "yy");
    l.watch().notice_for_tests(0, "a/grass/textures/Grass.png");
    let _ = l.watch().settle_for_tests(crate::watch::QUIET_NS);
    l.frame(&main, &mut services, &mut s);
    assert!(l.take_textures_changed());
    assert_eq!(l.changed(), 0);
    switch(&mut l, &main, &mut services, &mut s, "a/grass", false);
    assert!(l.take_textures_changed());
    assert!(packs(&mut l).is_empty());
    switch(&mut l, &main, &mut services, &mut s, "a/grass", true);
    assert!(l.take_textures_changed());
    assert_eq!(packs(&mut l), ["a/grass"]);
    remove_tree(&disk, Path::new("/p/mods/a/grass"));
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(l.rows().is_empty());
    assert!(l.take_textures_changed());
    assert!(packs(&mut l).is_empty());
    assert_eq!(l.changed(), 0);
}

/// A recipe sizes render targets, which a start makes; and with the mods folder not watched a pack waits as before.
#[test]
fn a_recipe_waits_for_the_next_start_and_so_does_a_pack_that_is_not_watched() {
    let disk = Arc::new(MemDisk::new());
    profile(&disk, &[]);
    disk.put("/p/mods/readme.txt", "x");
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    pack_mod(&disk, "a/recipe");
    disk.put("/p/mods/a/recipe/recipe.json", "{}");
    changed_now(&mut l, &main, &mut services, &mut s);
    let r = row(&l, "a/recipe");
    assert_eq!(r.state, State::Held, "{}", r.why);
    assert!(!r.live && note(&l, "a/recipe").contains("recipe"), "{}", note(&l, "a/recipe"));
    assert_ne!(l.changed(), 0);

    let disk = Arc::new(MemDisk::new());
    pack_mod(&disk, "a/grass");
    profile(&disk, &[("a/grass", true)]);
    let mut cfg = config(&disk, &[]);
    cfg.switch = |name| (name == "HOS_MODS_WATCH").then(|| "0".to_owned());
    let mut l = Loader::new(cfg);
    l.scan();
    assert!(!row(&l, "a/grass").live, "not watched: switched at the next start");
}

/// The game makes its screens' pool as it boots, with the map markers' room where a mod of the list may draw on the map
/// (#4695): one that is off counts and can be switched on, and one added while the game runs waits when the list had
/// none.
#[test]
fn a_map_mod_waits_for_the_next_start_when_the_list_had_none() {
    const MAP: &str = "optionalPermissions = [\"map.draw\"]\n";
    let disk = Arc::new(MemDisk::new());
    profile(&disk, &[]);
    disk.put("/p/mods/readme.txt", "x");
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    assert!(!l.map_mod());
    add_script(&disk, "a/map", MAP);
    changed_now(&mut l, &main, &mut services, &mut s);
    let r = row(&l, "a/map");
    assert_eq!(r.state, State::Held, "{}", r.why);
    assert!(!r.live && note(&l, "a/map").contains("draws on the map"), "{}", note(&l, "a/map"));
    assert_ne!(l.changed(), 0);

    // (the next start has it in the list, off: the room is there, and another map mod joins the running game)
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    assert!(l.map_mod() && !row(&l, "a/map").enabled);
    add_script(&disk, "a/other", MAP);
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(row(&l, "a/other").live);
}

#[test]
fn the_watchs_notice_of_a_new_folder_adds_it() {
    let disk = Arc::new(MemDisk::new());
    profile(&disk, &[]);
    disk.put("/p/mods/readme.txt", "x");
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    l.watch().start_for_tests("/p/mods", "/p/profile.json", &[]);
    add_script(&disk, "a/hud", "");
    l.watch().notice_for_tests(0, "a/hud/mod.toml");
    let _ = l.watch().settle_for_tests(crate::watch::QUIET_NS);
    l.frame(&main, &mut services, &mut s);
    assert_eq!(ids(&l), ["a/hud"]);
}

#[test]
fn a_script_mod_added_on_starts_and_one_removed_is_stopped_and_dropped() {
    let disk = Arc::new(MemDisk::new());
    add_script(&disk, "a/here", "");
    profile(&disk, &[("a/here", true)]);
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    add_script(&disk, "a/new", "");
    profile(&disk, &[("a/here", true), ("a/new", true)]);
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(row(&l, "a/new").state, State::Running);
    assert_eq!(s.started, ["a/here", "a/new"]);
    assert_eq!(l.changed(), 0);
    assert_eq!(l.tab().snapshot(false).changed, 0);
    // (one that was here at the start leaves too)
    remove_tree(&disk, Path::new("/p/mods/a/here"));
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(s.stopped, ["a/here"]);
    assert_eq!(ids(&l), ["a/new"]);
    assert_eq!(l.changed(), 0);
    remove_tree(&disk, Path::new("/p/mods/a/new"));
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(l.rows().is_empty());
    assert_eq!(l.changed(), 0);
    assert!(disk.text("/p/profile.json").unwrap().contains("a/new"), "its entry stays");
}

#[test]
fn an_added_mod_waits_for_its_permissions_as_one_at_the_start_does() {
    let disk = Arc::new(MemDisk::new());
    profile(&disk, &[]);
    disk.put("/p/mods/readme.txt", "x");
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    disk.put("/p/mods/a/store/mod.toml", script_mod("a/store", "\"input.write\""));
    disk.put("/p/mods/a/store/main.js", "");
    profile(&disk, &[("a/store", true)]);
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(row(&l, "a/store").state, State::Waits);
    assert!(s.started.is_empty());
    assert_eq!(l.changed(), 0);
    // (removed while it waits: gone, with its question)
    remove_tree(&disk, Path::new("/p/mods/a/store"));
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(l.rows().is_empty());
    // (and one whose entry grants it starts)
    disk.put("/p/mods/a/ok/mod.toml", script_mod("a/ok", "\"storage\""));
    disk.put("/p/mods/a/ok/main.js", "");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/ok\",\"on\":true,\"granted\":[\"storage\"]}]}");
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(row(&l, "a/ok").state, State::Running);
}

#[test]
fn rows_are_added_at_the_end_and_the_tabs_edits_find_theirs() {
    let disk = Arc::new(MemDisk::new());
    add_script(&disk, "a/one", "");
    add_script(&disk, "a/three", "");
    profile(&disk, &[("a/one", true), ("a/three", true)]);
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    add_script(&disk, "a/two", "");
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(ids(&l), ["a/one", "a/three", "a/two"]);
    switch(&mut l, &main, &mut services, &mut s, "a/three", false);
    assert!(!row(&l, "a/three").enabled && row(&l, "a/one").enabled);
    let text = disk.text("/p/profile.json").unwrap();
    assert!(text.find("a/one") < text.find("a/three") && text.find("a/three") < text.find("a/two"), "{text}");
}

#[test]
fn an_added_mod_that_a_start_must_make_waits_for_one_and_says_why() {
    let disk = Arc::new(MemDisk::new());
    profile(&disk, &[]);
    disk.put("/p/mods/readme.txt", "x");
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    add_script(&disk, "a/files", "");
    disk.put("/p/mods/a/files/romfs/x.bin", "x");
    add_script(&disk, "a/saves", "saves = \"separate\"\n");
    add_script(&disk, "a/code", "");
    disk.put("/p/mods/a/code/sites.toml", "");
    disk.put("/p/mods/a/paint/mod.toml", script_mod("a/paint", "\"gfx.textures\""));
    disk.put("/p/mods/a/paint/main.js", "");
    disk.put("/p/mods/a/paint/textures/x.png", "x");
    cheats_mod(&disk, "grass");
    changed_now(&mut l, &main, &mut services, &mut s);
    for (id, why) in [
        ("a/files", "it changes the game's files"),
        ("a/saves", "it changes how the game saves"),
        ("a/code", "it brings code for the game"),
        ("a/paint", "it replaces textures"),
    ] {
        let r = row(&l, id);
        assert_eq!(r.state, State::Held, "{id}: {}", r.why);
        assert!(!r.live && note(&l, id).contains(why), "{id}: {}", note(&l, id));
        assert!(!l.loads(id), "{id}");
    }
    assert!(!l.loads("local/grass"), "an emulator mod is on, and waits too");
    assert!(row(&l, "local/grass").enabled);
    assert!(note(&l, "local/grass").contains("applies at the next start"), "{}", note(&l, "local/grass"));
    assert!(s.started.is_empty());
    assert_ne!(l.changed(), 0, "the restart that applies them is offered");
    assert!(!l.layers_changed(), "and the other mods' files are still rebuilt");
    // (switched on, it still waits)
    switch(&mut l, &main, &mut services, &mut s, "a/files", true);
    assert!(s.started.is_empty() && !l.loads("a/files"));
    // (taken away again: nothing waits)
    for dir in ["a", "grass"] {
        remove_tree(&disk, &Path::new("/p/mods").join(dir));
    }
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(l.rows().is_empty());
    assert_eq!(l.changed(), 0);
}

#[test]
fn a_script_that_may_add_content_joins_a_running_game_and_a_mod_with_a_map_waits_for_a_start() {
    let disk = Arc::new(MemDisk::new());
    profile(&disk, &[]);
    disk.put("/p/mods/readme.txt", "x");
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    for id in ["a/script", "a/map", "a/deep"] {
        let toml = format!("{}multiplayer = \"all\"\n", script_mod(id, "\"content.add\""));
        disk.put(format!("/p/mods/{id}/mod.toml"), toml);
        disk.put(format!("/p/mods/{id}/main.js"), "");
    }
    disk.put("/p/mods/a/map/maps/cave.json", "{\"like\": \"Field\"}");
    // (a map's own files, which are no maps)
    disk.put("/p/mods/a/deep/maps/cave/floor.json", "{}");
    let on = |id: &str| format!("{{\"id\":\"{id}\",\"on\":true,\"granted\":[\"content.add\"]}}");
    let list = [on("a/script"), on("a/map"), on("a/deep")].join(",");
    disk.put("/p/profile.json", format!("{{\"mods\":[{list}]}}"));
    changed_now(&mut l, &main, &mut services, &mut s);
    let held = row(&l, "a/map");
    assert_eq!(held.state, State::Held, "{}", held.why);
    assert!(note(&l, "a/map").contains("it changes the game's files"), "{}", note(&l, "a/map"));
    for id in ["a/script", "a/deep"] {
        assert_eq!(row(&l, id).state, State::Running, "{id}: {}", note(&l, id));
    }
    // (seen before its map's file was there: read again, and it waits for a start)
    disk.put("/p/mods/a/script/maps/late.json", "{\"like\": \"Field\"}");
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(row(&l, "a/script").state, State::Held, "{}", note(&l, "a/script"));
}

#[test]
fn a_playing_files_mod_removed_stays_until_the_next_start() {
    let disk = Arc::new(MemDisk::new());
    cheats_mod(&disk, "grass");
    profile(&disk, &[("local/grass", true)]);
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    remove_tree(&disk, Path::new("/p/mods/grass"));
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(ids(&l), ["local/grass"]);
    assert_ne!(l.changed(), 0);
    assert!(note(&l, "local/grass").contains("Removed while the game runs"));
    cheats_mod(&disk, "grass");
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(l.changed(), 0, "back again: nothing waits");
}

#[test]
fn a_dependency_that_arrives_late_loads_what_waited_for_it_and_its_leaving_stops_it() {
    let disk = Arc::new(MemDisk::new());
    add_script(&disk, "a/app", "dependencies = [\"a/lib >= 1.0.0\"]\n");
    profile(&disk, &[("a/app", true), ("a/lib", true)]);
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    assert_eq!(row(&l, "a/app").state, State::NotLoaded);
    add_script(&disk, "a/lib", "");
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(s.started, ["a/lib", "a/app"], "the one it needs first");
    assert_eq!(l.changed(), 0);
    remove_tree(&disk, Path::new("/p/mods/a/lib"));
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(ids(&l), ["a/app"]);
    assert!(s.stopped.contains(&"a/app".to_owned()));
    assert_eq!(row(&l, "a/app").state, State::NotLoaded);
    assert_eq!(l.changed(), 0);
}

#[test]
fn a_mod_a_start_made_one_needs_is_held_with_it() {
    let disk = Arc::new(MemDisk::new());
    add_script(&disk, "a/app", "dependencies = [\"a/lib >= 1.0.0\"]\n");
    disk.put("/p/mods/a/app/romfs/x.bin", "x");
    profile(&disk, &[("a/app", true), ("a/lib", true)]);
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    add_script(&disk, "a/lib", "");
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(row(&l, "a/lib").state, State::Held);
    assert!(s.started.is_empty());
    assert_ne!(l.changed(), 0);
}

#[test]
fn a_mod_still_being_copied_is_read_again() {
    let disk = Arc::new(MemDisk::new());
    profile(&disk, &[]);
    disk.put("/p/mods/readme.txt", "x");
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    disk.put("/p/mods/a/hud/mod.toml", "id = \"a/hud\"\n");
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(l.rows().len(), 1);
    assert_eq!(l.rows()[0].state, State::Broken);
    add_script(&disk, "a/hud", "");
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(ids(&l), ["a/hud"]);
    assert!(row(&l, "a/hud").live);
    assert_eq!(l.changed(), 0);
}

/// A package whose file is its `mod.toml`, with an empty script.
struct TomlPackages(Arc<MemDisk>);

struct TomlPackage(Arc<MemDisk>, Vec<u8>);

impl Packages for TomlPackages {
    fn open(&self, path: &Path) -> Result<Box<dyn Package>, PackageError> {
        let text = self.0.get(path).ok_or(PackageError::Unsupported)?;
        Ok(Box::new(TomlPackage(Arc::clone(&self.0), text)))
    }
}

impl Package for TomlPackage {
    fn manifest(&self) -> Result<bool, PackageError> {
        Ok(true)
    }
    fn read(&self, name: &str, _limit: usize) -> Result<Vec<u8>, PackageError> {
        match name {
            "mod.toml" => Ok(self.1.clone()),
            "main.js" => Ok(Vec::new()),
            _ => Err(PackageError::Missing(name.to_owned())),
        }
    }
    fn names(&self) -> Vec<String> {
        vec!["mod.toml".into(), "main.js".into()]
    }
    fn unpack(&self, cache: &Path) -> Result<PathBuf, PackageError> {
        let dir = cache.join("unpacked");
        self.0.put(dir.join("main.js"), "");
        Ok(dir)
    }
}

#[test]
fn a_package_dropped_into_the_folder_starts_and_leaves_with_its_file() {
    let disk = Arc::new(MemDisk::new());
    profile(&disk, &[("a/packed", true)]);
    disk.put("/p/mods/readme.txt", "x");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut cfg = config(&disk, &[]);
    cfg.packages = Arc::new(TomlPackages(Arc::clone(&disk)));
    let mut l = Loader::new(cfg);
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    disk.put("/p/mods/packed.lsmod", script_mod("a/packed", ""));
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(s.started, ["a/packed"]);
    assert_eq!(l.changed(), 0);
    assert!(disk.remove_file(Path::new("/p/mods/packed.lsmod")));
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(l.rows().is_empty());
    assert_eq!(s.stopped, ["a/packed"]);
    assert_eq!(l.changed(), 0);
}

#[test]
fn a_store_pin_the_profile_adds_starts_and_one_it_drops_is_stopped() {
    let (store, v12, _) = pin_store();
    let mem = Arc::new(MemDisk::new());
    mem.put("/p/mods/readme.txt", "x");
    profile(&mem, &[]);
    let disk: Arc<dyn Disk> = Arc::new(crate::store_disk::StoreDisk::new(Arc::clone(&mem) as Arc<dyn Disk>, store));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk));
    let mut cfg = config(&mem, &[]);
    cfg.disk = disk;
    cfg.switch = pin_switch;
    let mut l = Loader::new(cfg);
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    let pinned = format!(
        "{{\"mods\": [{{\"id\": \"owner/pinned\", \"version\": \"1.2.0\", \"hash\": \"{v12}\", \"on\": true}}]}}"
    );
    mem.put("/p/profile.json", pinned);
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(s.started, ["owner/pinned"]);
    assert!(l.profile_moved.is_empty());
    assert_eq!(l.changed(), 0);
    profile(&mem, &[]);
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(l.rows().is_empty(), "{:?}", ids(&l));
    assert_eq!(s.stopped, ["owner/pinned"]);
    assert_eq!(l.changed(), 0);
}

fn story_store() -> &'static PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| scratch("leave-brought-store"))
}

fn story_store_switch(name: &str) -> Option<String> {
    (name == crate::store_disk::SWITCH).then(|| story_store().to_string_lossy().into_owned())
}

/// The mods a stored campaign holds inline and those of a reused pack are in no list of the profile played: a change of
/// that list by the launcher takes none of them out while their campaign and their pack are there, nor asks for a restart
/// for them where the mods folder is not watched.
#[test]
fn a_change_of_the_profile_leaves_the_mods_the_campaign_brings() {
    let store = story_store();
    let file = |p: &str, t: String| mod_store::Input { path: p.into(), data: mod_store::Data::Bytes(t.into_bytes()) };
    let keep = |id: &str, files: Vec<mod_store::Input>| {
        let meta = mod_store::Meta {
            id: id.into(),
            version: "1.0.0".into(),
            source: mod_store::Source { url: "https://example.invalid/r.json".into(), ..Default::default() },
            expected: None,
        };
        mod_store::Store::at(store).put(&meta, files, std::time::SystemTime::UNIX_EPOCH).unwrap().hash
    };
    let tale = keep(
        "me/tale",
        vec![
            file("mod.toml", script_mod("me/tale", "") + "[campaign]\ntitle = \"T\"\n"),
            file("main.js", String::new()),
            file("mods/look/mod.toml", script_mod("me/tale.look", "")),
            file("mods/look/main.js", String::new()),
        ],
    );
    let kit = keep("tb/kit", vec![file("mod.toml", script_mod("tb/kit", "")), file("main.js", String::new())]);
    let pin =
        |id: &str, hash: &str| format!("{{\"id\":\"{id}\",\"version\":\"1.0.0\",\"hash\":\"{hash}\",\"on\":true}}");
    let mem = Arc::new(MemDisk::new());
    add_script(&mem, "a/plain", "");
    mem.put("/t/profile.json", format!("{{\"mods\":[{}]}}", pin("tb/kit", &kit)));
    let list = |plain: bool| {
        let tale = pin("me/tale", &tale);
        mem.put("/p/profile.json", format!("{{\"mods\":[{tale},{{\"id\":\"a/plain\",\"on\":{plain}}}]}}"));
    };
    list(true);
    let disk: Arc<dyn Disk> = Arc::new(crate::store_disk::StoreDisk::new(Arc::clone(&mem) as Arc<dyn Disk>, store));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk));
    let mut l = Loader::new(LoaderConfig {
        disk,
        switch: story_store_switch,
        pack_uses: vec![PathBuf::from("/t")],
        ..config(&mem, &[])
    });
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    frames(&mut l, &mut services, &mut s);
    let story = ["me/tale", "me/tale.look", "tb/kit"];
    assert!(story.iter().all(|id| l.loads(id) && l.pinned(&l.rows()[l.row(id).unwrap()].path)), "{:?}", ids(&l));
    list(false);
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(s.stopped, ["a/plain"], "the one switched off alone");
    assert!(story.iter().all(|id| l.loads(id)), "{:?}", ids(&l));
    assert!(l.removed_later.is_empty(), "{:?}", l.removed_later);
    l.cfg.safe_start = true;
    assert!(!l.watches());
    list(true);
    l.profile_changed(&mut services);
    assert!(l.profile_moved.is_empty(), "nothing moved: {:?}", l.profile_moved);
    // (the campaign taken out of the list: it and its own are)
    mem.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/plain\",\"on\":true}]}");
    l.profile_changed(&mut services);
    assert_eq!(l.profile_moved, ["me/tale", "me/tale.look"]);
}

/// A joined mod whose files or textures arrive after it was read (a slow copy): taken out, read again and held, with
/// the restart offered.
#[test]
fn a_joined_mod_that_gains_files_later_is_held() {
    for (part, why) in [("romfs/x.bin", "it changes the game's files"), ("textures/x.png", "it replaces textures")] {
        for on in [true, false] {
            let disk = Arc::new(MemDisk::new());
            profile(&disk, &[("a/hud", on)]);
            disk.put("/p/mods/readme.txt", "x");
            let (main, mut services, mut l, mut s) = running_looks(&disk);
            l.watch().start_for_tests("/p/mods", "/p/profile.json", &[]);
            add_script(&disk, "a/hud", "");
            changed_now(&mut l, &main, &mut services, &mut s);
            assert!(row(&l, "a/hud").live);
            assert_eq!(l.changed(), 0);
            disk.put(format!("/p/mods/a/hud/{part}"), "x");
            l.watch().notice_for_tests(0, &format!("a/hud/{part}"));
            let _ = l.watch().settle_for_tests(crate::watch::QUIET_NS);
            for _ in 0..6 {
                l.frame(&main, &mut services, &mut s);
            }
            let r = row(&l, "a/hud");
            assert_eq!(r.state, State::Held, "{part} {on}: {}", r.why);
            assert!(!r.live && note(&l, "a/hud").contains(why), "{}", note(&l, "a/hud"));
            assert_eq!(s.stopped.len(), usize::from(on), "stopped when it ran");
            assert_ne!(l.changed(), 0);
        }
    }
}

/// A script mod's unsafe grant is the trust file's: a copy of it added again in the run keeps both that and the yes.
#[test]
fn an_added_copy_keeps_the_trust_files_grants_beside_the_runs_yes() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/readme.txt", "x");
    profile(&disk, &[]);
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    disk.put("/p/mods/a/mem/mod.toml", script_mod("a/mem", "\"storage\", \"memory.write\""));
    disk.put("/p/mods/a/mem/main.js", "");
    // (the yes of this run, as the prompt keeps it: the unsafe name goes to the trust file alone)
    l.granted_now.push(("a/mem".to_owned(), "[\"storage\"]".to_owned()));
    let from =
        code_mods::from_content(&code_mods::InTree { tree: &exefs::DiskTree(&*disk), dir: Path::new("/p/mods/a/mem") });
    disk.put(
        "/p/trust.json",
        format!("{{\"mods\":[{{\"id\":\"a/mem\",\"from\":\"{from}\",\"granted\":[\"memory.write\"]}}]}}"),
    );
    profile(&disk, &[("a/mem", true)]);
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(row(&l, "a/mem").state, State::Running, "{}", row(&l, "a/mem").why);
}

/// A pin the profile adds that the store does not hold: no row, and the start that fetches it is offered.
#[test]
fn a_new_pin_that_cannot_be_read_offers_the_restart() {
    let (store, _, _) = pin_store();
    let mem = Arc::new(MemDisk::new());
    mem.put("/p/mods/readme.txt", "x");
    profile(&mem, &[]);
    let disk: Arc<dyn Disk> = Arc::new(crate::store_disk::StoreDisk::new(Arc::clone(&mem) as Arc<dyn Disk>, store));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk));
    let mut cfg = config(&mem, &[]);
    cfg.disk = disk;
    cfg.switch = pin_switch;
    let mut l = Loader::new(cfg);
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    mem.put(
        "/p/profile.json",
        "{\"mods\": [{\"id\": \"owner/absent\", \"version\": \"1.0.0\", \"hash\": \"sha256:aa\", \"on\": true}]}",
    );
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(l.rows().is_empty());
    assert_ne!(l.changed(), 0);
    assert_ne!(l.tab().snapshot(false).changed, 0);
    profile(&mem, &[]);
    changed_now(&mut l, &main, &mut services, &mut s);
    assert_eq!(l.changed(), 0);
}

// ---- a mod copied in by hand starts off

/// Each row's id and switch after a start.
fn switches(disk: &Arc<MemDisk>, cfg: LoaderConfig) -> Vec<(String, bool)> {
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(disk) as Arc<dyn Disk>);
    let mut l = Loader::new(cfg);
    l.start(&main, &mut services);
    l.rows().iter().filter(|r| !r.system).map(|r| (r.id.clone(), r.enabled)).collect()
}

fn copied_in(disk: &Arc<MemDisk>) {
    disk.put("/p/mods/grass/romfs/x.bin", "x");
    disk.put("/p/mods/hearts/mod.toml", script_mod("a/hearts", ""));
    disk.put("/p/mods/hearts/main.js", "");
}

fn pair(a: bool, b: bool) -> Vec<(String, bool)> {
    vec![("a/hearts".to_owned(), a), ("local/grass".to_owned(), b)]
}

/// Once the folders' mods are written down, one the list does not name is off, whatever its layout; a listed one is
/// as the list says.
#[test]
fn a_mod_copied_in_since_the_list_recorded_starts_off() {
    let disk = Arc::new(MemDisk::new());
    copied_in(&disk);
    disk.put("/p/profile.json", "{\"mods_recorded\": 1, \"mods\": []}");
    assert_eq!(switches(&disk, config(&disk, &[])), pair(false, false));
    disk.put("/p/profile.json", "{\"mods_recorded\": 1, \"mods\": [{\"id\": \"local/grass\", \"on\": true}]}");
    let mut got = switches(&disk, config(&disk, &[]));
    got.sort();
    assert_eq!(got, pair(false, true));
}

/// Before that (no list, one not yet recorded, one that cannot be read) a mod keeps what it did: an emulator mod on,
/// a manifest mod off.
#[test]
fn before_the_list_recorded_an_emulator_mod_is_on_and_a_manifest_mod_off() {
    for list in [None, Some("{\"mods\": []}"), Some("{\"mods\": 3}")] {
        let disk = Arc::new(MemDisk::new());
        copied_in(&disk);
        if let Some(l) = list {
            disk.put("/p/profile.json", l);
        }
        assert_eq!(switches(&disk, config(&disk, &[])), pair(false, true), "{list:?}");
    }
}

/// A mod `mod run` links in stays on.
#[test]
fn a_development_mod_stays_on_in_a_recorded_profile() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/dev/grass/romfs/x.bin", "x");
    disk.put("/p/profile.json", "{\"mods_recorded\": 1, \"mods\": []}");
    let cfg = LoaderConfig { dev_mods: vec!["/dev/grass".into()], ..config(&disk, &[]) };
    assert_eq!(switches(&disk, cfg), [("local/grass".to_owned(), true)]);
}

/// A mod copied in after the builder last wrote the list, switched on in the game: sent to the builder with the rest,
/// so the switch is kept. One not switched is not sent.
#[test]
fn a_switched_copied_mod_is_sent_to_the_builder() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/grass/romfs/x.bin", "x");
    disk.put("/p/mods/trees/romfs/y.bin", "y");
    disk.put("/p/profile.json", "{\"mods_recorded\": 1, \"mods\": []}");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    type Sent = Vec<Vec<super::SinkEntry>>;
    let sent: Arc<std::sync::Mutex<Sent>> = Arc::default();
    let s = Arc::clone(&sent);
    l.set_list_sink(Box::new(move |m| {
        s.lock().unwrap().push(m.to_vec());
        true
    }));
    l.start(&main, &mut services);
    l.tab().edit(Edit::Switch { id: "local/grass".into(), on: true });
    l.frame(&main, &mut services, &mut Scripts::default());
    assert_eq!(
        sent.lock().unwrap().last().cloned(),
        Some(vec![("local/grass".to_owned(), true, None, crate::perms::GrantExtras::default(), None)])
    );
}

/// The game writing the list itself writes a mod it found off, and was not told to switch, as only written down.
#[test]
fn the_games_own_writing_marks_an_untouched_mod_it_adds_off() {
    let disk = Arc::new(MemDisk::new());
    copied_in(&disk);
    disk.put("/p/profile.json", "{\"mods_recorded\": 1, \"mods\": []}");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    l.tab().edit(Edit::Switch { id: "local/grass".into(), on: true });
    l.frame(&main, &mut services, &mut Scripts::default());
    let list = list::ModsList::parse(disk.text("/p/profile.json").unwrap().as_bytes()).unwrap();
    let marked = |id: &str| list.entry(id).map(|e| (e.enabled, e.raw(list::COPIED).is_some()));
    assert_eq!(marked("local/grass"), Some((true, false)));
    assert_eq!(marked("a/hearts"), Some((false, true)));
}

/// A mod copied in while the game runs starts as a start would have it: off once the list recorded, an emulator mod
/// too, and written down off if the game writes the list.
#[test]
fn an_emulator_mod_copied_in_while_the_game_runs_starts_as_a_start_would() {
    for (list, on) in [("{\"mods\": []}", true), ("{\"mods_recorded\": 1, \"mods\": []}", false)] {
        let disk = Arc::new(MemDisk::new());
        disk.put("/p/profile.json", list);
        disk.put("/p/mods/readme.txt", "x");
        let (main, mut services, mut l, mut s) = running_looks(&disk);
        cheats_mod(&disk, "grass");
        changed_now(&mut l, &main, &mut services, &mut s);
        assert_eq!(row(&l, "local/grass").enabled, on, "{list}");
        assert_ne!(l.changed(), 0, "it applies at the next start");
        assert_eq!(switches(&disk, config(&disk, &[])), [("local/grass".to_owned(), on)], "{list}");
    }
}

/// A `reshade/` folder, or one below it, that cannot be listed is an error, so the presets before are kept; one that is
/// not there holds nothing. (Root lists any folder, so there is nothing to see there.)
#[cfg(unix)]
#[test]
fn an_unreadable_reshade_folder_is_an_error_not_an_empty_one() {
    use std::os::unix::fs::PermissionsExt as _;
    let root = std::env::temp_dir().join(format!("longshot-reshade-unreadable-{}", std::process::id()));
    let presets = root.join("reshade/presets");
    std::fs::create_dir_all(&presets).unwrap();
    std::fs::write(presets.join("a.ini"), "x").unwrap();
    let read = || super::reshade_files(&crate::disk::OsDisk, &root);
    let mode = |path: &Path, mode| std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    for folder in [presets.clone(), root.join("reshade")] {
        mode(&folder, 0);
        if std::fs::read_dir(&folder).is_err() {
            assert!(read().is_err(), "{}", folder.display());
        }
        mode(&folder, 0o755);
    }
    assert_eq!(read().unwrap().len(), 1);
    std::fs::remove_dir_all(root.join("reshade")).unwrap();
    assert!(read().unwrap().is_empty());
    std::fs::remove_dir_all(&root).unwrap();
}

// ---- the rebuild off the game's thread

/// [`TestLayers`] rebuilding on a thread of its own, which waits at its first read of the game while the gate is shut.
struct Threaded {
    inner: TestLayers,
    gate: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
}

impl super::LayersHost for Threaded {
    fn layers(&self) -> &content::layers::Layers {
        self.inner.layers
    }
    fn rom(&self) -> &dyn content::merge::Rom {
        let (open, cv) = &*self.gate;
        let mut open = open.lock().unwrap();
        while !*open {
            open = cv.wait(open).unwrap();
        }
        &self.inner.rom
    }
    fn stage_rom(&self) -> Arc<dyn content::merge::Rom> {
        self.inner.stage_rom()
    }
    fn sizes(&self) -> Option<&dyn content::restbl::SizeHost> {
        None
    }
    fn stage(&self, loader: &mut Loader, id: &str) -> bool {
        self.inner.stage(loader, id)
    }
    fn threaded(&self) -> bool {
        true
    }
}

fn set_gate(gate: &Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>, open: bool) {
    *gate.0.lock().unwrap() = open;
    gate.1.notify_all();
}

/// Frames until no rebuild runs.
fn rebuilt(l: &mut Loader, main: &MainThread, services: &mut Services, s: &mut Scripts) {
    for _ in 0..2000 {
        l.frame(main, services, s);
        if !l.rebuild_runs() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    panic!("the rebuild did not end");
}

#[test]
fn a_rebuild_runs_off_the_games_thread_and_takes_what_came_meanwhile() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/grass/romfs/UI/x.bin", "grass");
    disk.put("/p/mods/rock/romfs/UI/y.bin", "rock");
    profile(&disk, &[("local/grass", false), ("local/rock", false)]);
    let (main, mut services, mut l, mut s) = running_layers(&disk, &LAYERS);
    let gate = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let rom = DiskRom { disk: Arc::clone(&disk), ..Default::default() };
    l.set_layers_host(Box::new(Threaded { inner: TestLayers { layers: &LAYERS, rom }, gate: Arc::clone(&gate) }));

    switch(&mut l, &main, &mut services, &mut s, "local/grass", true);
    assert!(l.rebuild_runs(), "the frame goes on while it is built");
    assert!(served(&LAYERS, &disk, "UI/x.bin").is_none(), "not yet");
    assert_eq!(l.changed(), 0, "no restart offered meanwhile");
    // (a second switch while it runs: no second rebuild beside it, and not lost)
    switch(&mut l, &main, &mut services, &mut s, "local/rock", true);
    assert!(l.rebuild_runs());
    set_gate(&gate, true);
    rebuilt(&mut l, &main, &mut services, &mut s);
    assert_eq!(served(&LAYERS, &disk, "UI/x.bin").as_deref(), Some(&b"grass"[..]));
    assert_eq!(served(&LAYERS, &disk, "UI/y.bin").as_deref(), Some(&b"rock"[..]));
    assert_eq!(l.changed(), 0);

    // (an edit while a rebuild runs waits for it, then is built)
    set_gate(&gate, false);
    switch(&mut l, &main, &mut services, &mut s, "local/rock", false);
    assert!(l.rebuild_runs());
    disk.put("/p/mods/grass/romfs/UI/x.bin", "grass, edited");
    assert_eq!(l.hot_layers(&mut services, &[PathBuf::from("/p/mods/grass")]), None);
    set_gate(&gate, true);
    rebuilt(&mut l, &main, &mut services, &mut s);
    assert!(served(&LAYERS, &disk, "UI/y.bin").is_none(), "switched off");
    assert_eq!(served(&LAYERS, &disk, "UI/x.bin").as_deref(), Some(&b"grass, edited"[..]));
    assert_eq!(l.changed(), 0);
}

/// A mod the game has no room for is found out off the thread: it waits for the next start, and is not tried over and over.
#[test]
fn a_rebuild_off_the_thread_with_no_room_leaves_the_mod_waiting() {
    static LAYERS: content::layers::Layers = content::layers::Layers::new();
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/grass/romfs/UI/x.bin", "grass");
    profile(&disk, &[("local/grass", false)]);
    let (main, mut services, mut l, mut s) = running_layers(&disk, &LAYERS);
    let gate = Arc::new((std::sync::Mutex::new(true), std::sync::Condvar::new()));
    let rom = DiskRom { disk: Arc::clone(&disk), ..Default::default() };
    l.set_layers_host(Box::new(Threaded { inner: TestLayers { layers: &LAYERS, rom }, gate }));
    l.start_sizes = Some(None);
    switch(&mut l, &main, &mut services, &mut s, "local/grass", true);
    rebuilt(&mut l, &main, &mut services, &mut s);
    for _ in 0..5 {
        l.frame(&main, &mut services, &mut s);
        assert!(!l.rebuild_runs(), "not tried again by itself");
    }
    assert!(served(&LAYERS, &disk, "UI/x.bin").is_none());
    assert!(note(&l, "local/grass").contains("larger than what the running game made room for"));
    assert_ne!(l.changed(), 0, "the restart that applies it is offered");
}

// ---- a campaign's inline submods (docs: campaigns.md, Submods)

/// A campaign `mooki/story` in the mods folder, with its inline submod `mods/look` (`mooki/story.look`, no script), and
/// a mod of the player's `a/plain`; the profile's list as given.
fn campaign_with_inline(disk: &MemDisk, list: &str) {
    disk.put(
        "/p/mods/mooki/story/mod.toml",
        "id = \"mooki/story\"\nname = \"Story\"\nversion = \"1.0.0\"\napi = \"0.3\"\nsaves = \"separate\"\n\
         dependencies = [\"mooki/story.look\"]\n[campaign]\ntitle = \"Story\"\n",
    );
    disk.put(
        "/p/mods/mooki/story/mods/look/mod.toml",
        "id = \"mooki/story.look\"\nname = \"Look\"\nversion = \"0.1.0\"\napi = \"0.3\"\n",
    );
    disk.put("/p/mods/a/plain/mod.toml", "id = \"a/plain\"\nname = \"Plain\"\nversion = \"1.0.0\"\napi = \"0.3\"\n");
    disk.put("/p/profile.json", list);
}

#[test]
fn a_campaign_s_inline_submod_loads_from_its_folder_while_the_campaign_is_played() {
    let disk = Arc::new(MemDisk::new());
    campaign_with_inline(&disk, "{\"mods\":[{\"id\":\"mooki/story\"},{\"id\":\"a/plain\"}]}");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let look = l.rows().iter().find(|r| r.id == "mooki/story.look").expect("a row of its own, found in the campaign");
    assert_eq!(look.inline_of.as_deref(), Some("mooki/story"));
    assert_eq!(look.path, Path::new("/p/mods/mooki/story/mods/look"));
    assert!(look.enabled, "on with its campaign: the player turns the story on, not each of its mods");
    assert_eq!(l.campaign(), Some("mooki/story"));
    assert!(l.loads("mooki/story") && l.loads("mooki/story.look"), "the campaign and its own submod load");
    assert!(l.loads("a/plain"), "the player's other mods load beside it: its mod pack keeps a campaign's mods apart");
}

/// A pack whose campaign reuses another (`[campaign] uses`, [`LoaderConfig::pack_uses`]): the reused pack's mods load
/// before the pack's own, in its list's order and with its switches; an id the pack has too is the pack's; the reused
/// pack's own campaign and its inline submod are left out; nothing of the reused list is written.
#[test]
fn a_reused_pack_s_mods_load_first_read_only_its_campaign_left_out() {
    let disk = Arc::new(MemDisk::new());
    let manifest =
        |id: &str, extra: &str| format!("id = \"{id}\"\nname = \"N\"\nversion = \"1.0.0\"\napi = \"0.3\"\n{extra}");
    disk.put("/p/mods/me/tale/mod.toml", manifest("me/tale", "dependencies = [\"tb/lib\"]\n[campaign]\n"));
    disk.put("/p/mods/tb/shared/mod.toml", manifest("tb/shared", ""));
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"me/tale\",\"path\":\"mods/me/tale\"},{\"id\":\"tb/shared\",\"path\":\"mods/tb/shared\"}]}",
    );
    let reused = "{\"mods\":[{\"id\":\"tb/off\",\"on\":false,\"path\":\"mods/tb/off\"},\
                  {\"id\":\"tb/lib\",\"path\":\"mods/tb/lib\"},{\"id\":\"tb/shared\",\"path\":\"mods/tb/shared\"},\
                  {\"id\":\"tb/story\",\"path\":\"mods/tb/story\"}]}";
    disk.put("/t/profile.json", reused);
    disk.put("/t/mods/tb/lib/mod.toml", manifest("tb/lib", ""));
    disk.put("/t/mods/tb/off/mod.toml", manifest("tb/off", ""));
    disk.put("/t/mods/tb/shared/mod.toml", manifest("tb/shared", ""));
    disk.put("/t/mods/tb/story/mod.toml", manifest("tb/story", "[campaign]\n"));
    disk.put("/t/mods/tb/story/mods/look/mod.toml", manifest("tb/story.look", ""));
    let mut cfg = config(&disk, &[]);
    cfg.pack_uses = vec![PathBuf::from("/t")];
    let mut l = Loader::new(cfg);
    l.scan();
    let ids: Vec<&str> = l.rows().iter().filter(|r| !r.system).map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["tb/off", "tb/lib", "me/tale", "tb/shared"], "the reused pack's first, in its order");
    let lib = &l.rows()[l.row("tb/lib").unwrap()];
    assert_eq!(lib.reused.as_deref(), Some("t"));
    assert!(l.loads("tb/lib") && l.loads("me/tale"), "the campaign's dependency met by the reused pack: {}", lib.why);
    assert!(!l.loads("tb/off"), "off in its own list");
    let shared = &l.rows()[l.row("tb/shared").unwrap()];
    assert_eq!((shared.reused.as_deref(), shared.path.as_path()), (None, Path::new("/p/mods/tb/shared")), "the pack's");
    // (and it loads: the reused pack's copy, at the same place mods/tb/shared in its own pack, is no second copy)
    assert!(l.loads("tb/shared"), "the pack's copy loads: {}", shared.why);
    assert!(l.row("tb/story").is_none() && l.row("tb/story.look").is_none(), "one campaign a run");
    assert_eq!(l.campaign(), Some("me/tale"));
    assert_eq!(disk.read(Path::new("/t/profile.json"), 1 << 20).unwrap(), reused.as_bytes(), "read alone");
}

/// #3893 review 8598 B3: a campaign in the player's own profile (no pack played) keeps every switch: no choice of
/// story there turns it off, so its rows are not the story's, and switching it or what it needs is not refused.
#[test]
fn a_campaign_in_the_players_own_profile_keeps_its_switches() {
    let disk = Arc::new(MemDisk::new());
    campaign_with_inline(&disk, "{\"mods\":[{\"id\":\"mooki/story\"},{\"id\":\"a/lib\"}]}");
    disk.put(
        "/p/mods/mooki/story/mod.toml",
        "id = \"mooki/story\"\nname = \"Story\"\nversion = \"1.0.0\"\napi = \"0.3\"\n\
         dependencies = [\"mooki/story.look\", \"a/lib\"]\n[campaign]\ntitle = \"The Story\"\n",
    );
    disk.put("/p/mods/a/lib/mod.toml", "id = \"a/lib\"\nname = \"Lib\"\nversion = \"1.0.0\"\napi = \"0.3\"\n");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    assert_eq!(l.campaign(), Some("mooki/story"), "it still runs as the campaign");
    let snap = l.tab().snapshot(false);
    for id in ["mooki/story", "a/lib"] {
        let row = snap.rows.iter().find(|r| r.id == id).unwrap_or_else(|| panic!("{id}"));
        assert!(row.part_of.is_empty(), "{id}: not the story's in the player's own profile");
        assert_eq!(l.part_refused(id), None, "{id}: its switch is not refused");
    }
    l.tab().edit(Edit::Switch { id: "mooki/story".into(), on: false });
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert!(!l.rows()[l.row("mooki/story").unwrap()].enabled, "switched off from the Mods tab");
}

/// A campaign is all on or all off (docs/modding/campaigns.md): the campaign, what it reaches through its
/// dependencies, a reused pack's mods and its inline submods have no switch and no move of their own (a switch asked
/// is refused, the list unchanged); a mod of the pack it does not reach keeps its switch.
#[test]
fn a_campaign_s_mods_are_fixed_rows_and_a_mod_it_does_not_reach_keeps_its_switch() {
    let disk = Arc::new(MemDisk::new());
    campaign_with_inline(&disk, "{\"mods\":[{\"id\":\"mooki/story\"},{\"id\":\"a/lib\"},{\"id\":\"a/plain\"}]}");
    disk.put(
        "/p/mods/mooki/story/mod.toml",
        "id = \"mooki/story\"\nname = \"Story\"\nversion = \"1.0.0\"\napi = \"0.3\"\n\
         dependencies = [\"mooki/story.look\", \"a/lib\"]\n[campaign]\ntitle = \"The Story\"\n",
    );
    disk.put("/p/mods/a/lib/mod.toml", "id = \"a/lib\"\nname = \"Lib\"\nversion = \"1.0.0\"\napi = \"0.3\"\n");
    disk.put("/t/profile.json", "{\"mods\":[{\"id\":\"tb/kit\",\"path\":\"mods/kit\"}]}");
    disk.put("/t/mods/kit/mod.toml", "id = \"tb/kit\"\nname = \"Kit\"\nversion = \"1.0.0\"\napi = \"0.3\"\n");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut cfg = config(&disk, &[]);
    cfg.pack_uses = vec![PathBuf::from("/t")];
    let mut l = Loader::new(cfg);
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    let snap = l.tab().snapshot(false);
    let row = |id: &str| snap.rows.iter().find(|r| r.id == id).unwrap_or_else(|| panic!("{id}")).clone();
    assert_eq!(row("mooki/story").part_of, "The Story");
    assert_eq!(row("a/lib").part_of, "The Story", "reached through its dependencies");
    assert_eq!(row("mooki/story.look").part_of, "The Story (one of its own mods)");
    assert_eq!(row("tb/kit").part_of, "The Story, from t");
    for id in ["mooki/story", "a/lib", "mooki/story.look", "tb/kit"] {
        assert!(row(id).required, "{id}: no switch");
    }
    assert!(row("a/plain").part_of.is_empty() && !row("a/plain").required, "not reached: its own switch");
    assert_eq!(
        l.part_refused("a/lib").as_deref(),
        Some("a/lib is part of the campaign The Story: choose the story to turn it on or off")
    );
    let list_before = disk.read(Path::new("/p/profile.json"), 1 << 20).unwrap();
    // (`longshot/mods` setEnabled, a system mod's, is refused as the Mods tab's switch is)
    assert!(!l.control_switch(&main, &mut services, "a/lib", false));
    assert!(l.rows()[l.row("a/lib").unwrap()].enabled);
    l.tab().edit(Edit::Switch { id: "a/lib".into(), on: false });
    l.tab().edit(Edit::Move { id: "mooki/story".into(), up: false });
    l.tab().edit(Edit::Switch { id: "a/plain".into(), on: false });
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert!(l.rows()[l.row("a/lib").unwrap()].enabled, "refused: still on");
    assert!(!l.rows()[l.row("a/plain").unwrap()].enabled, "its own switch works");
    let after = String::from_utf8(disk.read(Path::new("/p/profile.json"), 1 << 20).unwrap()).unwrap();
    assert_ne!(after.as_bytes(), list_before.as_slice(), "a/plain's switch written");
    assert!(
        after.find("mooki/story").unwrap() < after.find("a/lib").unwrap(),
        "nothing of the campaign moved: {after}"
    );
    assert_eq!(
        disk.read(Path::new("/t/profile.json"), 1 << 20).unwrap(),
        b"{\"mods\":[{\"id\":\"tb/kit\",\"path\":\"mods/kit\"}]}"
    );
}

/// An inline submod is its campaign's alone: a mod of the pack that needs it is off as if it were not installed
/// (`dependency-missing`), and a mod that needs that one goes off too; the campaign and its submod load.
#[test]
fn an_inline_submod_is_no_dependency_of_a_mod_outside_its_campaign() {
    let disk = Arc::new(MemDisk::new());
    campaign_with_inline(&disk, "{\"mods\":[{\"id\":\"mooki/story\"},{\"id\":\"a/plain\"},{\"id\":\"a/above\"}]}");
    disk.put(
        "/p/mods/a/plain/mod.toml",
        "id = \"a/plain\"\nname = \"Plain\"\nversion = \"1.0.0\"\napi = \"0.3\"\ndependencies = [\"mooki/story.look\"]\n",
    );
    disk.put(
        "/p/mods/a/above/mod.toml",
        "id = \"a/above\"\nname = \"Above\"\nversion = \"1.0.0\"\napi = \"0.3\"\ndependencies = [\"a/plain\"]\n",
    );
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.campaign(), Some("mooki/story"));
    assert!(l.loads("mooki/story") && l.loads("mooki/story.look"));
    let plain = &l.rows()[l.row("a/plain").unwrap()];
    assert!(!l.loads("a/plain"), "{}", plain.why);
    assert_eq!(plain.reason, Some(OffReason::DependencyMissing), "{}", plain.why);
    assert!(plain.why.contains("an inline submod is its campaign's alone"), "{}", plain.why);
    assert!(!l.loads("a/above"), "its dependent too");
}

/// #3893 review 8598: a live switch keeps the campaign's inline submods private as the start does: a mod held off for
/// needing one stays off when another mod is switched, and says why.
#[test]
fn a_live_switch_keeps_a_campaigns_inline_submods_private() {
    let disk = Arc::new(MemDisk::new());
    campaign_with_inline(&disk, "{\"mods\":[{\"id\":\"mooki/story\"},{\"id\":\"a/plain\"},{\"id\":\"a/other\"}]}");
    // (script mods: only those are switched while the game runs)
    disk.put("/p/mods/a/plain/mod.toml", script_mod("a/plain", "") + "dependencies = [\"mooki/story.look\"]\n");
    disk.put("/p/mods/a/plain/main.js", "");
    disk.put("/p/mods/a/other/mod.toml", script_mod("a/other", ""));
    disk.put("/p/mods/a/other/main.js", "");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    let row = |l: &Loader, id: &str| {
        let r = &l.rows()[l.row(id).unwrap()];
        format!("{id}: {:?} {}", r.state, r.why)
    };
    assert!(!l.loads("a/plain"), "held off at the start: {}", row(&l, "a/plain"));
    assert!(l.loads("a/other"), "{}", row(&l, "a/other"));
    l.tab().edit(Edit::Switch { id: "a/other".into(), on: false });
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert!(!l.loads("a/other"), "switched off");
    let plain = &l.rows()[l.row("a/plain").unwrap()];
    assert!(!l.loads("a/plain"), "still off after another mod's switch: {}", plain.why);
    assert!(plain.why.contains("an inline submod is its campaign's alone"), "{}", plain.why);
}

/// #3939 review 8593: a campaign played leaves out other campaigns only. A mod made for emulators is served beside it,
/// and its row says nothing of a campaign.
#[test]
fn an_emulator_mod_beside_a_campaign_loads_and_its_row_says_no_campaign() {
    let disk = Arc::new(MemDisk::new());
    campaign_with_inline(&disk, "{\"mods\":[{\"id\":\"mooki/story\"},{\"id\":\"local/grass\"}]}");
    disk.put("/p/mods/grass/romfs/Data/y.bin", "y");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.campaign(), Some("mooki/story"));
    assert!(l.loads("local/grass"), "served beside the campaign");
    let i = l.row("local/grass").expect("its row");
    let (detail, all) = l.texts(i, None);
    assert!(!all.contains("campaign") && !detail.contains("Not loaded"), "{detail} / {all}");
}

/// BeanBot 8387 F4: a campaign that needs a pack's mod which needs the campaign's private submod is not played (the
/// mod is off as privacy says), and its submod never loads alone.
#[test]
fn a_campaign_needing_a_mod_kept_off_by_privacy_is_not_played_and_its_submod_stays_off() {
    let disk = Arc::new(MemDisk::new());
    campaign_with_inline(&disk, "{\"mods\":[{\"id\":\"mooki/story\"},{\"id\":\"a/plain\"}]}");
    disk.put(
        "/p/mods/mooki/story/mod.toml",
        "id = \"mooki/story\"\nname = \"Story\"\nversion = \"1.0.0\"\napi = \"0.3\"\n\
         dependencies = [\"mooki/story.look\", \"a/plain\"]\n[campaign]\ntitle = \"Story\"\n",
    );
    disk.put(
        "/p/mods/a/plain/mod.toml",
        "id = \"a/plain\"\nname = \"Plain\"\nversion = \"1.0.0\"\napi = \"0.3\"\ndependencies = [\"mooki/story.look\"]\n",
    );
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.campaign(), None);
    for id in ["mooki/story", "a/plain", "mooki/story.look"] {
        assert!(!l.loads(id), "{id}: {}", l.rows()[l.row(id).unwrap()].why);
    }
}

/// An inline submod with the id of a pack's mod is a frozen copy: both load, the inline one keyed
/// `<campaign>~<id>`, the campaign's dependency on the id met by its own copy whatever its range says, the pack's other
/// mods by the pack's; one with code of its own can't run twice and stays one row (the campaign's copy while played).
#[test]
fn a_frozen_inline_copy_loads_beside_the_pack_s_and_one_with_code_replaces_it() {
    let disk = Arc::new(MemDisk::new());
    let m = |id: &str, v: &str, extra: &str| {
        format!("id = \"{id}\"\nname = \"N\"\nversion = \"{v}\"\napi = \"0.3\"\n{extra}")
    };
    disk.put(
        "/p/mods/mooki/story/mod.toml",
        m("mooki/story", "1.0.0", "dependencies = [\"a/lib >= 1.0.0\", \"a/hooks\"]\n[campaign]\n"),
    );
    disk.put("/p/mods/mooki/story/mods/lib/mod.toml", m("a/lib", "0.4.0", ""));
    disk.put("/p/mods/mooki/story/mods/hooks/mod.toml", m("a/hooks", "0.1.0", "permissions = [\"hooks.observe\"]\n"));
    let sites = "format = 1\n[[site]]\nsite = \"items.pouchAdd\"\nname = \"x\"\ndoc = \"d\"\n";
    disk.put("/p/mods/mooki/story/mods/hooks/sites.toml", sites);
    built_sites(&disk, "a/hooks", sites);
    disk.put("/p/mods/a/lib/mod.toml", m("a/lib", "1.2.0", ""));
    disk.put("/p/mods/a/hooks/mod.toml", m("a/hooks", "1.0.0", ""));
    disk.put("/p/mods/a/user/mod.toml", m("a/user", "1.0.0", "dependencies = [\"a/lib >= 1.0.0\"]\n"));
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"mooki/story\"},{\"id\":\"a/lib\"},{\"id\":\"a/hooks\"},{\"id\":\"a/user\"}]}",
    );
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.campaign(), Some("mooki/story"));
    let frozen = l.row("mooki/story~a/lib").expect("the frozen copy, by its instance key");
    assert_eq!(l.rows()[frozen].path, Path::new("/p/mods/mooki/story/mods/lib"));
    assert!(l.loads("mooki/story~a/lib") && l.loads("a/lib"), "both copies load");
    assert!(
        l.loads("mooki/story"),
        "its dependency met by its own 0.4.0: {}",
        l.rows()[l.row("mooki/story").unwrap()].why
    );
    assert!(l.loads("a/user"), "the pack's mod on the pack's copy");
    assert_eq!(l.rows()[l.row("a/lib").unwrap()].path, Path::new("/p/mods/a/lib"));
    assert!(l.row("mooki/story~a/hooks").is_none(), "a copy with code of its own stays one row");
}

/// Where a frozen inline copy and the pack's copy both change one thing, the campaign's is used: it comes after the
/// pack's, in the list (a file, a patch) and in the load order (a hook's answer), whatever the pack's copy asks for and
/// whatever a list saved with both says.
#[test]
fn a_frozen_inline_copy_s_change_is_used_over_the_pack_s() {
    let m = |id: &str, extra: &str| format!("id = \"{id}\"\nname = \"N\"\nversion = \"1.0.0\"\napi = \"0.3\"\n{extra}");
    let used = |pack_asks: &str, list: &[&str]| {
        let disk = Arc::new(MemDisk::new());
        disk.put("/p/mods/mooki/story/mod.toml", m("mooki/story", "dependencies = [\"a/lib\"]\n[campaign]\n"));
        disk.put("/p/mods/mooki/story/mods/lib/mod.toml", m("a/lib", ""));
        disk.put("/p/mods/mooki/story/mods/lib/romfs/Lib/x.bin", "the campaign's");
        disk.put("/p/mods/a/lib/mod.toml", m("a/lib", pack_asks));
        disk.put("/p/mods/a/lib/romfs/Lib/x.bin", "the pack's");
        let entries: Vec<(&str, bool)> = list.iter().map(|id| (*id, true)).collect();
        profile(&disk, &entries);
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        assert!(l.loads("mooki/story~a/lib") && l.loads("a/lib"), "both copies load");
        let layers = content::layers::Layers::new();
        l.publish_layers(&layers, None, None);
        let at = |id: &str| l.rows()[l.row(id).unwrap()].load_order;
        (
            String::from_utf8(served(&layers, &disk, "Lib/x.bin").expect("served")).unwrap(),
            at("mooki/story~a/lib") > at("a/lib"),
        )
    };
    let the_campaign_s = ("the campaign's".to_owned(), true);
    assert_eq!(used("", &["mooki/story", "a/lib"]), the_campaign_s);
    assert_eq!(used("order = \"last\"\n", &["mooki/story", "a/lib"]), the_campaign_s, "the pack's asks to load last");
    assert_eq!(
        used("", &["mooki/story~a/lib", "mooki/story", "a/lib"]),
        the_campaign_s,
        "a saved list with the campaign's first"
    );
}

/// A library that reads the campaign's data folder (`anchor`) can't run twice: held inline by the campaign and in the
/// pack, where another mod of the campaign's names it too, the campaign's copy alone loads, so what the data says (its
/// maps) is made once.
#[test]
fn an_anchored_mod_both_inline_and_in_the_pack_runs_once_as_the_campaign_s() {
    let disk = Arc::new(MemDisk::new());
    let put = |dir: &str, id: &str, v: &str, extra: &str| {
        let text = script_mod(id, "").replace("version = \"1.0.0\"", &format!("version = \"{v}\""));
        disk.put(format!("{dir}/mod.toml"), format!("{text}{extra}"));
        disk.put(format!("{dir}/main.js"), "");
    };
    let anchor = "anchor = \"data\"\n";
    put("/p/mods/me/tale", "me/tale", "1.0.0", "dependencies = [\"a/maps\", \"a/scenes\"]\n[campaign]\n");
    put("/p/mods/me/tale/mods/maps", "a/maps", "0.4.0", anchor);
    put("/p/mods/a/maps", "a/maps", "1.0.0", anchor);
    put("/p/mods/a/scenes", "a/scenes", "1.0.0", "dependencies = [\"? a/maps\"]\n");
    disk.put("/p/mods/me/tale/data/maps/mine.json", "{}");
    profile(&disk, &[("me/tale", true), ("a/maps", true), ("a/scenes", true)]);
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let reads: Vec<&str> = ["a/maps", "me/tale~a/maps"]
        .into_iter()
        .filter(|id| l.loads(id) && services.files_campaign(&ModId::new(*id)).as_deref() == Some("me/tale"))
        .collect();
    assert_eq!(reads, ["a/maps"], "one copy reads the campaign's data");
    assert_eq!(l.rows()[l.row("a/maps").unwrap()].path, Path::new("/p/mods/me/tale/mods/maps"), "the campaign's");
    assert!(l.loads("me/tale") && l.loads("a/scenes"));
}

/// A frozen inline copy of a reused pack's mod: the reused copy is not replaced by it, both load (the campaign's under
/// its instance key), the toolbox's lib for the rest.
#[test]
fn a_frozen_inline_copy_of_a_reused_pack_s_mod_loads_beside_it() {
    let disk = Arc::new(MemDisk::new());
    let m = |id: &str, v: &str, extra: &str| {
        format!("id = \"{id}\"\nname = \"N\"\nversion = \"{v}\"\napi = \"0.3\"\n{extra}")
    };
    disk.put("/p/mods/me/tale/mod.toml", m("me/tale", "1.0.0", "dependencies = [\"tb/lib\"]\n[campaign]\n"));
    disk.put("/p/mods/me/tale/mods/tblib/mod.toml", m("tb/lib", "0.1.0", ""));
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"me/tale\"}]}");
    disk.put(
        "/t/profile.json",
        "{\"mods\":[{\"id\":\"tb/lib\",\"path\":\"mods/lib\"},{\"id\":\"tb/look\",\"path\":\"mods/look\"}]}",
    );
    disk.put("/t/mods/lib/mod.toml", m("tb/lib", "0.2.0", ""));
    disk.put("/t/mods/look/mod.toml", m("tb/look", "0.2.0", "dependencies = [\"tb/lib >= 0.2.0\"]\n"));
    let mut cfg = config(&disk, &[]);
    cfg.pack_uses = vec![PathBuf::from("/t")];
    let mut l = Loader::new(cfg);
    l.scan();
    assert!(l.loads("me/tale~tb/lib") && l.loads("tb/lib"), "both copies load");
    assert_eq!(l.rows()[l.row("tb/lib").unwrap()].reused.as_deref(), Some("t"), "the toolbox's");
    assert_eq!(l.manifest("me/tale~tb/lib").unwrap().version.to_string(), "0.1.0");
    assert!(l.loads("me/tale") && l.loads("tb/look"), "each on its own copy");
}

/// `files.campaign`: the campaign a mod serves, by the rule its anchored folder follows (`served_campaign`): the
/// campaign's own mods, an anchored one, a reused pack's, an inline submod and a frozen copy answer the campaign's id
/// (never the copy's key); a mod the campaign does not reach, and every mod with no campaign played, answer none.
#[test]
fn files_campaign_is_the_campaign_a_mod_serves_by_its_anchor_s_rule() {
    let disk = Arc::new(MemDisk::new());
    let with = |id: &str, v: &str, extra: &str| {
        format!("{}{extra}", script_mod(id, "").replace("version = \"1.0.0\"", &format!("version = \"{v}\"")))
    };
    let put = |dir: &str, text: String| {
        disk.put(format!("{dir}/mod.toml"), text);
        disk.put(format!("{dir}/main.js"), "");
    };
    put(
        "/p/mods/me/tale",
        with("me/tale", "1.0.0", "dependencies = [\"a/maps\", \"tb/kit\", \"me/tale.look\", \"tb/lib\"]\n[campaign]\n"),
    );
    put("/p/mods/me/tale/mods/look", with("me/tale.look", "1.0.0", ""));
    put("/p/mods/me/tale/mods/lib", with("tb/lib", "0.1.0", ""));
    put("/p/mods/a/maps", with("a/maps", "1.0.0", "anchor = \"data\"\n"));
    put("/p/mods/a/free", with("a/free", "1.0.0", ""));
    put("/p/mods/tb/lib", with("tb/lib", "0.2.0", ""));
    disk.put(
        "/p/profile.json",
        "{\"mods\":[{\"id\":\"me/tale\"},{\"id\":\"a/maps\"},{\"id\":\"a/free\"},{\"id\":\"tb/lib\"}]}",
    );
    disk.put("/t/profile.json", "{\"mods\":[{\"id\":\"tb/kit\",\"path\":\"mods/kit\"}]}");
    put("/t/mods/kit", with("tb/kit", "1.0.0", ""));
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut cfg = config(&disk, &[]);
    cfg.pack_uses = vec![PathBuf::from("/t")];
    let mut l = Loader::new(cfg);
    l.start(&main, &mut services);
    let served = |id: &str| services.files_campaign(&ModId::new(id));
    for id in ["me/tale", "a/maps", "tb/kit", "me/tale.look", "me/tale~tb/lib"] {
        assert!(l.loads(id), "{id}: {}", l.rows()[l.row(id).unwrap()].why);
        assert_eq!(served(id).as_deref(), Some("me/tale"), "{id}");
    }
    assert!(l.loads("a/free") && l.loads("tb/lib"));
    assert_eq!(served("a/free"), None, "a mod the campaign does not reach");
    assert_eq!(served("tb/lib"), None, "the shared copy, the campaign's being its frozen one");
    // (the same anchored mod with no campaign: none, and its anchored folder none either)
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/maps/mod.toml", with("a/maps", "1.0.0", "anchor = \"data\"\n"));
    disk.put("/p/mods/a/maps/main.js", "");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/maps\"}]}");
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    assert_eq!(services.files_campaign(&ModId::new("a/maps")), None);
}

#[test]
fn a_campaign_s_inline_submod_never_loads_without_it() {
    let disk = Arc::new(MemDisk::new());
    campaign_with_inline(
        &disk,
        "{\"mods\":[{\"id\":\"mooki/story\",\"on\":false},{\"id\":\"mooki/story.look\"},{\"id\":\"a/plain\"}]}",
    );
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.campaign(), None);
    assert!(l.loads("a/plain"), "the game's own story: the player's mods load");
    assert!(!l.loads("mooki/story.look"), "switched on, but its campaign is not played");
    let look = l.rows().iter().find(|r| r.id == "mooki/story.look").unwrap();
    assert!(look.why.contains("only while that campaign is played"), "{}", look.why);
}

#[test]
fn a_campaign_that_cannot_load_is_said_on_what_it_lacks_and_the_players_mods_load() {
    let disk = Arc::new(MemDisk::new());
    campaign_with_inline(&disk, "{\"mods\":[{\"id\":\"mooki/story\"},{\"id\":\"a/plain\"}]}");
    // (the campaign also needs a mod that is not installed)
    disk.put(
        "/p/mods/mooki/story/mod.toml",
        "id = \"mooki/story\"\nname = \"Story\"\nversion = \"1.0.0\"\napi = \"0.3\"\nsaves = \"separate\"\n\
         dependencies = [\"mooki/story.look\", \"a/missing\"]\n[campaign]\ntitle = \"Story\"\n",
    );
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.campaign(), None, "no campaign is played");
    let story = &l.rows()[l.row("mooki/story").unwrap()];
    assert_eq!(story.reason, Some(OffReason::DependencyMissing), "{}", story.why);
    assert!(story.why.contains("a/missing"), "said on the mod it lacks, not on its own submod: {}", story.why);
    assert!(l.loads("a/plain"), "the game's own story: the player's mods load");
}

#[test]
fn an_installed_copy_of_an_inline_submod_is_left_out_for_the_campaign_s() {
    let disk = Arc::new(MemDisk::new());
    campaign_with_inline(&disk, "{\"mods\":[{\"id\":\"mooki/story\"}]}");
    disk.put(
        "/p/mods/mooki/look-copy/mod.toml",
        "id = \"mooki/story.look\"\nname = \"Look\"\nversion = \"0.1.0\"\napi = \"0.3\"\n",
    );
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let rows: Vec<_> = l.rows().iter().filter(|r| r.id == "mooki/story.look").collect();
    assert_eq!(rows.len(), 1, "one row an id");
    assert_eq!(rows[0].path, Path::new("/p/mods/mooki/story/mods/look"), "the campaign's own copy");
    assert!(l.loads("mooki/story.look"));
}

/// The Mods tab says it (HumanBean's review 6896, question 2): the row of an inline submod that can't run twice (code
/// of its own), whose id the player has a copy of, set aside for the campaign's while it plays, names that, so the
/// player knows their own copy is not the one playing.
#[test]
fn the_tab_says_the_campaign_s_copy_is_used_in_place_of_the_player_s() {
    let disk = Arc::new(MemDisk::new());
    inline_and_installed(&disk, "{\"mods\":[{\"id\":\"mooki/story\"},{\"id\":\"mooki/story.look\"}]}");
    disk.put(
        "/p/mods/mooki/story/mods/look/mod.toml",
        "id = \"mooki/story.look\"\nname = \"Look\"\nversion = \"0.1.0\"\napi = \"0.3\"\n\
         permissions = [\"hooks.observe\"]\n",
    );
    let sites = "format = 1\n[[site]]\nsite = \"items.pouchAdd\"\nname = \"x\"\ndoc = \"d\"\n";
    disk.put("/p/mods/mooki/story/mods/look/sites.toml", sites);
    built_sites(&disk, "mooki/story.look", sites);
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    // (a pack played, whose campaign reuses an empty pack: its rows are the story's)
    disk.put("/t/profile.json", "{\"mods\":[]}");
    let mut l = Loader::new(LoaderConfig { pack_uses: vec![PathBuf::from("/t")], ..config(&disk, &[]) });
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    l.frame(&main, &mut services, &mut s);
    let snap = l.tab().snapshot(false);
    assert!(l.row("mooki/story~mooki/story.look").is_none(), "a copy with code of its own stays one row");
    let i = l.row("mooki/story.look").expect("its row");
    assert_eq!(l.rows()[i].path, Path::new("/p/mods/mooki/story/mods/look"), "the campaign's copy plays");
    let look = snap.rows.iter().find(|r| r.id == "mooki/story.look").expect("its tab row");
    assert_eq!(look.part_of, "Story (one of its own mods: its copy is used, yours is set aside while the story plays)");
}

/// A campaign whose 16 submods each need every other with `~` (no order: no cycle the resolver takes off), and a
/// library with an `anchor` none of them names: finding the library's campaign follows each mod once, not every path.
#[test]
fn a_librarys_campaign_is_found_through_a_dense_web_of_dependencies_at_once() {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let disk = Arc::new(MemDisk::new());
        let n = 16;
        let ids: Vec<String> = (0..n).map(|i| format!("mooki/part{i}")).collect();
        for (i, id) in ids.iter().enumerate() {
            let deps: Vec<String> = ids.iter().filter(|d| *d != id).map(|d| format!("\"~{d}\"")).collect();
            disk.put(
                format!("/p/mods/mooki/part{i}/mod.toml"),
                format!(
                    "id = \"{id}\"\nname = \"Part\"\nversion = \"1.0.0\"\napi = \"0.3\"\ndependencies = [{}]\n",
                    deps.join(", ")
                ),
            );
        }
        disk.put(
            "/p/mods/mooki/story/mod.toml",
            "id = \"mooki/story\"\nname = \"Story\"\nversion = \"1.0.0\"\napi = \"0.3\"\nsaves = \"separate\"\n\
             dependencies = [\"~mooki/part0\"]\n[campaign]\ntitle = \"Story\"\n",
        );
        disk.put(
            "/p/mods/mooki/lib/mod.toml",
            "id = \"mooki/lib\"\nname = \"Lib\"\nversion = \"1.0.0\"\napi = \"0.3\"\nanchor = \"data\"\n",
        );
        let list: Vec<String> = ["mooki/story".to_owned(), "mooki/lib".to_owned()]
            .into_iter()
            .chain(ids)
            .map(|i| format!("{{\"id\":\"{i}\"}}"))
            .collect();
        disk.put("/p/profile.json", format!("{{\"mods\":[{}]}}", list.join(",")));
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        assert!(l.loads("mooki/part15"), "the parts load with the campaign");
        let lib = l.row("mooki/lib").unwrap();
        let part = l.row("mooki/part15").unwrap();
        let _ = tx.send((l.campaign_of(lib), l.campaign_of(part).map(|c| l.rows()[c].id.clone())));
    });
    let (lib, part) = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("found within 10 s");
    assert_eq!(lib, None, "no campaign names the library");
    assert_eq!(part.as_deref(), Some("mooki/story"));
}

#[test]
fn a_development_mod_loads_beside_the_campaign_played() {
    let disk = Arc::new(MemDisk::new());
    campaign_with_inline(&disk, "{\"mods\":[{\"id\":\"mooki/story\"},{\"id\":\"a/plain\"}]}");
    disk.put("/dev/lantern/mod.toml", "id = \"me/lantern\"\nname = \"Lantern\"\nversion = \"0.1.0\"\napi = \"0.3\"\n");
    let mut cfg = config(&disk, &[]);
    cfg.dev_mods = vec![PathBuf::from("/dev/lantern")];
    let mut l = Loader::new(cfg);
    l.scan();
    assert_eq!(l.campaign(), Some("mooki/story"));
    let lantern = &l.rows()[l.row("me/lantern").unwrap()];
    assert!(l.loads("me/lantern"), "not in the campaign's dependencies, and loads: {}", lantern.why);
    assert!(l.loads("a/plain"), "and the player's other mods, as any mod");
}

/// The start's count ([`TabSnapshot::startup_failed`], the Mods tab's notice as play begins) leaves out a campaign off
/// for the one played (one a run): it is off on purpose, its row saying so, not a failure.
#[test]
fn a_campaign_off_for_the_one_played_is_not_counted_as_a_failure() {
    let disk = Arc::new(MemDisk::new());
    campaign_with_inline(&disk, "{\"mods\":[{\"id\":\"mooki/story\"},{\"id\":\"a/plain\"},{\"id\":\"b/tale\"}]}");
    disk.put(
        "/p/mods/b/tale/mod.toml",
        "id = \"b/tale\"\nname = \"Tale\"\nversion = \"1.0.0\"\napi = \"0.3\"\n[campaign]\ntitle = \"Tale\"\n",
    );
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    for _ in 0..4 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.campaign(), Some("mooki/story"));
    let r = &l.rows()[l.row("b/tale").unwrap()];
    assert!(r.enabled, "its switch is left on");
    assert_eq!((r.state, r.reason), (State::NotLoaded, Some(OffReason::Campaign)), "{}", r.why);
    assert!(l.loads("a/plain"), "a mod of the player's that is no campaign loads beside it");
    assert_eq!(l.tab().snapshot(false).startup_failed, Some(0), "one campaign a run: nothing to tell");
}

/// A mod that really did not start is still counted while a campaign is played: the campaign's own submod whose entry
/// throws is one failure.
#[test]
fn a_campaign_s_own_mod_that_fails_its_start_is_still_counted() {
    let disk = Arc::new(MemDisk::new());
    campaign_with_inline(&disk, "{\"mods\":[{\"id\":\"mooki/story\"},{\"id\":\"a/plain\"}]}");
    disk.put("/p/mods/mooki/story/mods/look/mod.toml", script_mod("mooki/story.look", ""));
    disk.put("/p/mods/mooki/story/mods/look/main.js", "");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts { fail: Some("mooki/story.look".into()), ..Scripts::default() };
    for _ in 0..4 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.campaign(), Some("mooki/story"));
    assert_eq!(l.rows()[l.row("mooki/story.look").unwrap()].state, State::Failed);
    assert!(l.loads("a/plain"));
    assert_eq!(l.tab().snapshot(false).startup_failed, Some(1), "the submod that failed");
}

/// A campaign's inline submod is on with its campaign and loads only while that campaign is played. In another story
/// (the game's own here, the campaign installed and off) it is off with its campaign, not a failure of the start: the
/// count leaves it out, or every campaign installed would have its submods told as mods that did not load.
#[test]
fn a_submod_of_a_campaign_not_played_is_not_counted_as_a_failure() {
    let disk = Arc::new(MemDisk::new());
    campaign_with_inline(&disk, "{\"mods\":[{\"id\":\"mooki/story\",\"on\":false},{\"id\":\"a/plain\"}]}");
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    for _ in 0..4 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.campaign(), None);
    let look = &l.rows()[l.row("mooki/story.look").unwrap()];
    assert!(look.enabled, "on with its campaign");
    assert_eq!(look.state, State::NotLoaded, "{}", look.why);
    assert!(look.why.contains("only while that campaign is played"), "{}", look.why);
    assert_eq!(l.tab().snapshot(false).startup_failed, Some(0), "off with its campaign: nothing to tell");
}

/// The game built with `sites`, the `sites.toml` of the mod `id`, one hook of the game's own named `x`.
fn built_sites(disk: &MemDisk, id: &str, sites: &str) {
    let hash = code_hash(&[("sites.toml".to_owned(), sites.as_bytes().to_vec())]);
    disk.put(
        "/g/mod_sites.txt",
        format!("# mod_sites.txt 2: test\n{id}\t{hash}\tx\t3\tworker\tevent\tafter\t0\t-\t-\t-\t\n"),
    );
}

/// `campaign_with_inline`, and the player's own copy of `mooki/story.look` installed at its place
/// (`mods/mooki/story.look/`), at another version than the campaign's.
fn inline_and_installed(disk: &MemDisk, list: &str) {
    campaign_with_inline(disk, list);
    disk.put(
        "/p/mods/mooki/story.look/mod.toml",
        "id = \"mooki/story.look\"\nname = \"Look\"\nversion = \"0.2.0\"\napi = \"0.3\"\n",
    );
}

#[test]
fn while_the_campaign_is_played_its_inline_copy_loads_beside_the_players() {
    let disk = Arc::new(MemDisk::new());
    inline_and_installed(&disk, "{\"mods\":[{\"id\":\"mooki/story\"},{\"id\":\"mooki/story.look\"}]}");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.campaign(), Some("mooki/story"));
    // (a frozen copy: the campaign's under its instance key, the player's under the id)
    assert!(l.loads("mooki/story~mooki/story.look") && l.loads("mooki/story.look"));
    let own = &l.rows()[l.row("mooki/story~mooki/story.look").unwrap()];
    assert_eq!(own.path, Path::new("/p/mods/mooki/story/mods/look"), "its files are the campaign's");
    let v = l.manifest("mooki/story~mooki/story.look").unwrap().version.to_string();
    assert_eq!(v, "0.1.0", "the campaign's copy, for the campaign");
    assert_eq!(l.manifest("mooki/story.look").unwrap().version.to_string(), "0.2.0", "the player's, for the rest");
}

/// `mod run <campaign folder>`: the folder plays in place of the installed campaign, its inline mods from the folder too,
/// and none of the installed campaign's, now or when the profile is looked at again. The player's own copy of one of
/// them is no part of it: it stays, for the rest of the mods.
#[test]
fn a_development_campaign_stands_in_with_its_own_inline_mods() {
    let disk = Arc::new(MemDisk::new());
    // (pinned to its own version, which the folder is not)
    let list = "{\"mods\":[{\"id\":\"mooki/story\",\"version\":\"1.0.0\"},{\"id\":\"mooki/story.look\"}]}";
    inline_and_installed(&disk, list);
    disk.put("/p/mods/mooki/story/mods/old/mod.toml", script_mod("mooki/story.old", ""));
    disk.put("/p/mods/mooki/story/mods/old/main.js", "");
    let story = disk.text("/p/mods/mooki/story/mod.toml").unwrap().replace("1.0.0", "1.1.0");
    disk.put("/dev/story/mod.toml", story);
    disk.put("/dev/story/mods/look/mod.toml", script_mod("mooki/story.look", ""));
    disk.put("/dev/story/mods/look/main.js", "");
    let (mut l, mut services, mut s) = mod_run(&disk, "/dev/story");
    for when in ["at the start", "the profile looked at again"] {
        let path = |id: &str| l.row(id).map(|i| l.rows()[i].path.clone());
        assert_eq!(l.campaign(), Some("mooki/story"), "{when}");
        assert_eq!(path("mooki/story").as_deref(), Some(Path::new("/dev/story")), "{when}");
        let own = "mooki/story~mooki/story.look";
        assert_eq!(path(own).as_deref(), Some(Path::new("/dev/story/mods/look")), "{when}: its own, from the folder");
        assert_eq!(path("mooki/story.look").as_deref(), Some(Path::new("/p/mods/mooki/story.look")), "{when}");
        assert!(l.loads(own) && l.loads("mooki/story.look"), "{when}: both load");
        assert_eq!(path("mooki/story.old"), None, "{when}: the installed campaign's went with it");
        l.tab().edit(Edit::ProfileChanged);
        l.frame(&MainThread::for_tests(), &mut services, &mut s);
        l.frame(&MainThread::for_tests(), &mut services, &mut s);
    }
    assert_eq!(disk.text("/p/profile.json").as_deref(), Some(list), "the list as it was");
}

/// `mod run <folder>` of a mod the campaign played holds inline too: the campaign keeps its own copy, and the folder is
/// the one the other mods get. One that can't run twice is the campaign's for the whole run, as an installed copy's.
#[test]
fn a_development_mod_leaves_a_campaigns_inline_copy_its_own() {
    for once in [false, true] {
        let disk = Arc::new(MemDisk::new());
        campaign_with_inline(&disk, "{\"mods\":[{\"id\":\"mooki/story\"}]}");
        let claims = if once { "claims = [\"mooki:look\"]\n" } else { "" };
        let inline = "/p/mods/mooki/story/mods/look";
        let look = disk.text(format!("{inline}/mod.toml")).unwrap() + claims;
        disk.put(format!("{inline}/mod.toml"), look.as_str());
        disk.put("/dev/look/mod.toml", look.replace("0.1.0", "0.3.0"));
        let (l, _, _) = mod_run(&disk, "/dev/look");
        assert_eq!(l.campaign(), Some("mooki/story"), "once: {once}");
        let row = |id: &str| l.row(id).map(|i| (l.rows()[i].path.clone(), l.rows()[i].dev, l.loads(id)));
        let (own, shared) = (row("mooki/story~mooki/story.look"), row("mooki/story.look"));
        if once {
            assert_eq!((own, shared), (None, Some((inline.into(), false, true))));
        } else {
            assert_eq!(own, Some((inline.into(), false, true)));
            assert_eq!(shared, Some(("/dev/look".into(), true, true)));
        }
    }
}

/// A campaign of scripts with saves of its own that needs the pack's `a/lib`, with two inline mods, of which it names
/// only `mooki/story.look` (its other one, `mooki/story.extra`, needs nothing), beside `a/plain`, which needs none of
/// it: `waits` lacks `permission`.
fn story_that_waits(waits: &str, permission: &str) -> Arc<MemDisk> {
    let disk = Arc::new(MemDisk::new());
    let put = |at: &str, id: &str, more: &str| {
        let perms = if id == waits { format!("\"{permission}\"") } else { String::new() };
        disk.put(format!("/p/mods/{at}/mod.toml"), script_mod(id, &perms) + more);
        disk.put(format!("/p/mods/{at}/main.js"), "");
        disk.put(format!("/p/mods/{at}/romfs/{id}.bin"), id);
    };
    let story =
        "saves = \"separate\"\ndependencies = [\"mooki/story.look\", \"a/lib\"]\n[campaign]\ntitle = \"Story\"\n";
    put("mooki/story", "mooki/story", story);
    put("mooki/story/mods/look", "mooki/story.look", "");
    put("mooki/story/mods/extra", "mooki/story.extra", "");
    put("a/lib", "a/lib", "");
    put("a/plain", "a/plain", "");
    profile(&disk, &[("mooki/story", true), ("a/lib", true), ("a/plain", true)]);
    disk
}

/// A campaign is all on or all off: while it, any inline mod of its or a mod it needs waits for a permission, nothing of
/// the story is in the run, the player's own saves are played and the question says so. Allowed, nothing of it joins the
/// running game: the restart is offered and the next start plays the whole story in its folder.
#[test]
fn a_campaign_waits_for_a_permission_whole_with_its_inline_mods() {
    let story = ["mooki/story", "mooki/story.look", "mooki/story.extra"];
    for waits in ["mooki/story", "mooki/story.look", "mooki/story.extra", "a/lib"] {
        let disk = story_that_waits(waits, "input.write");
        let names = std::collections::BTreeMap::new();
        let (mut l, mut services, mut s) = held_run(&disk);
        frames(&mut l, &mut services, &mut s);
        assert_eq!(l.campaign(), None, "{waits}");
        assert_eq!(story.map(|id| l.loads(id) || l.switch_on(id)), [false; 3], "{waits}: none of the story loads");
        assert!(files_served(&mut l, &disk, &story).is_empty(), "{waits}: nor is a file of it served");
        frames(&mut l, &mut services, &mut s);
        assert!(l.loads("a/plain"), "{waits}: the player's other mods do");
        assert_eq!(crate::profiles::choose(&l.profile_mods(), &names).id(), "default", "{waits}: the player's saves");
        let snap = l.tab().snapshot(true);
        let p = snap.prompt.clone().expect("the game asks");
        assert_eq!((p.mod_id.as_str(), p.next_start, p.own_saves), (waits, true, waits != "a/lib"), "{waits}");
        assert_eq!(snap.startup_failed, Some(0), "{waits}: nothing failed");
        // (an inline mod: the question, its row and the notice name the campaign it holds)
        let inline = waits.starts_with("mooki/story.");
        assert_eq!(p.campaign, if inline { "Story" } else { "" }, "{waits}");
        let note = &snap.rows[l.row(waits).unwrap()].note;
        assert_eq!(note.contains("The campaign Story is not loaded without it."), inline, "{waits}: {note}");
        let says = CampaignWaits { campaign: "Story".into(), mod_name: waits.into(), can_allow: true, own_saves: true };
        assert_eq!(snap.campaign_waits, inline.then_some(says), "{waits}");
        for id in story.into_iter().filter(|id| *id != waits) {
            let r = &l.rows()[l.row(id).unwrap()];
            assert_eq!(r.why, format!("it needs {waits}, which waits for your permission"), "{id}");
        }
        assert_eq!(l.changed(), 0, "{waits}: nothing to restart for before the answer");
        assert_eq!(answered(&mut l, &mut services, &mut s, true), waits);
        assert!(!s.started.iter().any(|id| story.contains(&id.as_str())), "{waits}: {:?}", s.started);
        assert!(story.iter().all(|id| !l.loads(id)), "{waits}: nothing of it joins this run");
        assert_ne!(l.changed(), 0, "{waits}: the restart is offered");
        assert_eq!(l.tab().snapshot(true).campaign_waits, None, "{waits}: nothing to answer now");
        let (mut l, mut services, mut s) = held_run(&disk);
        // (one mod starts a frame, and there are five)
        for _ in 0..2 {
            frames(&mut l, &mut services, &mut s);
        }
        assert_eq!(l.campaign(), Some("mooki/story"), "{waits}");
        assert!(story.iter().all(|id| l.loads(id) && s.started.iter().any(|x| x == id)), "{waits}: {:?}", s.started);
        assert_eq!(files_served(&mut l, &disk, &story), story, "{waits}");
        assert_eq!(crate::profiles::choose(&l.profile_mods(), &names).id(), "mooki~story", "{waits}");
    }
}

/// The confined game can't write the profile: the builder does, from what the game sends. The yes to a permission of a
/// mod the list does not name, an inline one, a frozen copy or a reused pack's, is sent as any other, and the next start
/// plays the story without asking. A brought mod nothing was answered of is not sent. An update of it that asks for one
/// permission more is asked about that one.
#[test]
fn a_yes_to_a_mod_the_campaign_brings_is_sent_to_the_builder_and_read_back() {
    let frozen = "mooki/story~mooki/story.look";
    for waits in ["mooki/story.look", frozen, "a/lib"] {
        let asks = if waits == frozen { "mooki/story.look" } else { waits };
        let disk = story_that_waits(asks, "input.write");
        let mut uses = Vec::new();
        if waits == frozen {
            disk.put("/p/mods/mooki/story.look/mod.toml", script_mod("mooki/story.look", ""));
            disk.put("/p/mods/mooki/story.look/main.js", "");
        }
        if waits == "a/lib" {
            for file in ["mod.toml", "main.js"] {
                disk.put(format!("/t/mods/a/lib/{file}"), disk.text(format!("/p/mods/a/lib/{file}")).unwrap());
            }
            remove_tree(&disk, Path::new("/p/mods/a/lib"));
            disk.put("/t/profile.json", "{\"mods\":[{\"id\":\"a/lib\",\"on\":true}]}");
            uses = vec![PathBuf::from("/t")];
            profile(&disk, &[("mooki/story", true), ("a/plain", true)]);
        }
        let sent: Arc<std::sync::Mutex<Vec<super::SinkEntry>>> = Arc::default();
        let start = || {
            let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
            prompting(&services);
            let mut l = Loader::new(LoaderConfig { pack_uses: uses.clone(), ..config(&disk, &[]) });
            let s = Arc::clone(&sent);
            l.set_list_sink(Box::new(move |m| {
                *s.lock().unwrap() = m.to_vec();
                true
            }));
            l.start(&MainThread::for_tests(), &mut services);
            let mut s = Scripts::default();
            // (one mod starts a frame, and there are up to six)
            for _ in 0..2 {
                frames(&mut l, &mut services, &mut s);
            }
            (l, services, s)
        };
        let (mut l, mut services, mut s) = start();
        assert_eq!(l.campaign(), None, "{waits}");
        assert_eq!(answered(&mut l, &mut services, &mut s, true), waits);
        let got = sent.lock().unwrap().clone();
        let yes = got.iter().find(|m| m.0 == waits).unwrap_or_else(|| panic!("{waits} is sent: {got:?}"));
        assert_eq!((yes.1, yes.2.as_deref()), (true, Some("[\"input.write\"]")), "{waits}");
        let by = if waits == "a/lib" { "t" } else { "mooki/story" };
        assert_eq!(got.iter().filter_map(|m| m.4.as_deref()).collect::<Vec<_>>(), [by], "{waits}: what brings it");
        assert!(!got.iter().any(|m| m.0 == "mooki/story.extra"), "{waits}: nothing answered of it: {got:?}");
        // (what brings it removed while the game runs, its answers with it: the yes is not sent again with another change)
        let pack: Vec<(String, String)> = ["profile.json", "mods/a/lib/mod.toml", "mods/a/lib/main.js"]
            .map(|f| format!("/t/{f}"))
            .into_iter()
            .filter_map(|f| disk.text(&f).map(|text| (f, text)))
            .collect();
        if waits == "a/lib" {
            remove_tree(&disk, Path::new("/t"));
        } else {
            profile(&disk, &[("a/lib", true), ("a/plain", true)]);
        }
        l.tab().edit(Edit::Switch { id: "a/plain".into(), on: false });
        frames(&mut l, &mut services, &mut s);
        let later = sent.lock().unwrap().clone();
        assert!(later.iter().any(|m| m.0 == "a/plain" && !m.1), "{waits}: the switch is sent: {later:?}");
        assert!(later.iter().all(|m| m.4.is_none()), "{waits}: {later:?}");
        for (file, text) in pack {
            disk.put(file, text);
        }
        // (the entries as the builder writes them: build-driver's set_mods_keeps_the_answers_of_a_mod_the_story_brings)
        let list: Vec<serde_json::Value> = got
            .iter()
            .map(|(id, on, granted, _, by)| {
                let mut e = serde_json::json!({"id": id, "on": on});
                if let Some(by) = by {
                    e["brought"] = by.as_str().into();
                }
                if let Some(g) = granted {
                    e["granted"] = serde_json::from_str(g).unwrap();
                }
                e
            })
            .collect();
        disk.put("/p/profile.json", serde_json::json!({"mods": list}).to_string());
        let (l, _, s) = start();
        assert!(l.tab().snapshot(true).prompt.is_none(), "{waits}: asked once");
        assert_eq!(l.campaign(), Some("mooki/story"), "{waits}");
        assert!(l.loads(waits) && s.started.iter().any(|id| id == waits), "{waits}: {:?}", s.started);
        // (its copy updated, asking for one more: the story waits again, and the question is that one alone)
        let copy = l.rows()[l.row(waits).unwrap()].path.join("mod.toml");
        let v2 = disk.text(&copy).unwrap().replace("\"input.write\"", "\"input.write\", \"camera.write\"");
        disk.put(&copy, v2.replace("version = \"1.0.0\"", "version = \"1.0.1\""));
        let (l, _, _) = start();
        assert_eq!(l.campaign(), None, "{waits}: updated");
        let prompt = l.tab().snapshot(true).prompt.clone().unwrap_or_else(|| {
            let notes: Vec<_> = l.rows().iter().map(|r| (&r.id, r.state, &r.why, &r.listed_granted)).collect();
            panic!("{waits}: asked of the update: {notes:?}")
        });
        let asked: Vec<&str> = prompt.asked.iter().map(|a| a.name.as_str()).collect();
        assert_eq!((prompt.mod_id.as_str(), asked), (waits, vec!["camera.write"]), "what is new alone");
    }
}

/// The player's yes to a campaign's inline mod is no yes to another campaign's mod of the same id: with the first one
/// gone, the game asks again, and what is written then is of the second alone.
#[test]
fn a_yes_to_a_campaign_s_mod_is_none_to_another_campaign_s_of_that_id() {
    let disk = story_that_waits("mooki/story.look", "input.write");
    let entry = |by: &str| {
        let list = format!(
            "{{\"mods\":[{{\"id\":\"mooki/story\",\"on\":true}},{{\"id\":\"a/lib\",\"on\":true}},\
             {{\"id\":\"mooki/story.look\",\"brought\":\"{by}\",\"on\":true,\"granted\":[\"input.write\",\"state.write\"]}}]}}"
        );
        disk.put("/p/profile.json", list);
    };
    entry("mooki/story");
    let (l, _, _) = held_run(&disk);
    assert_eq!(l.campaign(), Some("mooki/story"), "its own answers");
    entry("old/story");
    let (mut l, mut services, mut s) = held_run(&disk);
    assert_eq!(l.campaign(), None, "another campaign's");
    assert_eq!(answered(&mut l, &mut services, &mut s, true), "mooki/story.look");
    let text = disk.text("/p/profile.json").unwrap();
    let list = list::ModsList::parse(text.as_bytes()).unwrap();
    let e = list.entry("mooki/story.look").unwrap();
    assert_eq!(e.string(list::BROUGHT).flatten().as_deref(), Some("mooki/story"), "{text}");
    assert_eq!(e.raw("granted"), Some("[\"input.write\"]"), "nothing of the old answers: {text}");
}

/// What the player answered of a campaign's inline mod is no answer to their own mod of that id, copied in later.
#[test]
fn the_answers_of_a_brought_mod_are_not_the_players_own_mods() {
    let disk = story_that_waits("mooki/story.look", "input.write");
    let list = "{\"mods_recorded\":1,\"mods\":[{\"id\":\"a/plain\",\"on\":true},\
                {\"id\":\"mooki/story.look\",\"brought\":\"mooki/story\",\"on\":true,\"granted\":[\"input.write\",\"ui.hud\"]}]}";
    disk.put("/p/profile.json", list);
    disk.put("/p/mods/mooki/story.look/mod.toml", script_mod("mooki/story.look", "\"input.write\""));
    disk.put("/p/mods/mooki/story.look/main.js", "");
    let (l, services, s) = held_run(&disk);
    let own = &l.rows()[l.row("mooki/story.look").unwrap()];
    assert_eq!((own.inline_of.as_deref(), own.enabled), (None, false), "copied in: off");
    assert_eq!(own.listed_granted, None);
    // (switched on: the game asks, and the confined one sends it as the player's own mod, with that answer alone)
    let sent: Arc<std::sync::Mutex<Vec<super::SinkEntry>>> = Arc::default();
    let (mut l, mut services, mut s) = (l, services, s);
    let to = Arc::clone(&sent);
    l.set_list_sink(Box::new(move |m| {
        *to.lock().unwrap() = m.to_vec();
        true
    }));
    l.tab().edit(Edit::Switch { id: "mooki/story.look".into(), on: true });
    frames(&mut l, &mut services, &mut s);
    assert!(sent.lock().unwrap().is_empty(), "not switched on before the player's answer");
    assert_eq!(answered(&mut l, &mut services, &mut s, true), "mooki/story.look", "asked as any mod");
    let got = sent.lock().unwrap().clone();
    let own = got.iter().find(|m| m.0 == "mooki/story.look").unwrap_or_else(|| panic!("sent: {got:?}"));
    assert_eq!((own.1, own.2.as_deref(), own.4.as_deref()), (true, Some("[\"input.write\"]"), None));
}

/// The player allows a campaign's inline mod, then copies their own mod of that id in during the same run: the builder
/// writes theirs down, off, and no later change of the run puts the campaign's answers on it, in the file or in what a
/// confined game sends. Neither does the campaign taken away and theirs added in its place.
#[test]
fn a_mod_copied_in_after_a_campaign_s_was_allowed_gets_none_of_its_answers() {
    let look = "mooki/story.look";
    let own = format!("{{\"id\":\"{look}\",\"path\":\"mods/look\",\"on\":false,\"copied\":true}}");
    let others = "{\"id\":\"a/lib\",\"on\":true},{\"id\":\"a/plain\",\"on\":true}";
    for confined in [true, false] {
        let disk = story_that_waits(look, "input.write");
        let (mut l, mut services, mut s) = held_run(&disk);
        let sent: Arc<std::sync::Mutex<Vec<super::SinkEntry>>> = Arc::default();
        if confined {
            let to = Arc::clone(&sent);
            l.set_list_sink(Box::new(move |m| {
                *to.lock().unwrap() = m.to_vec();
                true
            }));
        }
        assert_eq!(answered(&mut l, &mut services, &mut s, true), look);
        disk.put(
            "/p/profile.json",
            format!("{{\"mods_recorded\":1,\"mods\":[{{\"id\":\"mooki/story\",\"on\":true}},{others},{own}]}}"),
        );
        l.tab().edit(Edit::Switch { id: "a/plain".into(), on: false });
        frames(&mut l, &mut services, &mut s);
        if confined {
            let got = sent.lock().unwrap().clone();
            assert!(got.iter().any(|m| m.0 == "a/plain" && !m.1), "the switch is sent: {got:?}");
            let e = got.iter().find(|m| m.0 == look).unwrap();
            assert_eq!((e.1, e.2.as_deref(), e.4.as_deref()), (false, None, None), "theirs, as it was");
        } else {
            let text = disk.text("/p/profile.json").unwrap();
            let list = list::ModsList::parse(text.as_bytes()).unwrap();
            assert!(!list.entry("a/plain").unwrap().enabled, "{text}");
            let e = list.entry(look).unwrap();
            assert_eq!((e.enabled, e.raw("granted"), e.raw(list::BROUGHT)), (false, None, None), "{text}");
            assert_eq!(e.raw(list::COPIED), Some("true"), "{text}");
        }
    }
    let disk = story_that_waits(look, "input.write");
    let (mut l, mut services, mut s) = held_run(&disk);
    assert_eq!(answered(&mut l, &mut services, &mut s, true), look);
    remove_tree(&disk, Path::new("/p/mods/mooki/story"));
    disk.put(format!("/p/mods/{look}/mod.toml"), script_mod(look, "\"input.write\""));
    disk.put(format!("/p/mods/{look}/main.js"), "");
    let own = own.replace("mods/look", &format!("mods/{look}")).replace("false,\"copied\":true", "true");
    disk.put("/p/profile.json", format!("{{\"mods_recorded\":1,\"mods\":[{others},{own}]}}"));
    changed_now(&mut l, &MainThread::for_tests(), &mut services, &mut s);
    let row = &l.rows()[l.row(look).unwrap()];
    assert_eq!((row.inline_of.as_deref(), row.enabled), (None, true), "theirs, in the campaign's place");
    assert_eq!(row.listed_granted, None);
}

/// A copy of the player's own the list does not name yet, set aside for the campaign's that can't run twice: the yes to
/// the campaign's is sent as the campaign's, and the next start plays the story without asking. The switch the player
/// gave it holds too, in their own profile, where the parts of a campaign have one.
#[test]
fn a_yes_to_the_campaign_s_copy_is_kept_beside_an_unlisted_one_of_the_players() {
    let look = "mooki/story.look";
    let disk = story_that_waits(look, "input.write");
    let inline = "/p/mods/mooki/story/mods/look/mod.toml";
    disk.put(inline, disk.text(inline).unwrap() + "claims = [\"camera\"]\n");
    disk.put(format!("/p/mods/{look}/mod.toml"), script_mod(look, ""));
    disk.put(format!("/p/mods/{look}/main.js"), "");
    let (mut l, mut services, mut s) = held_run(&disk);
    let sent: Arc<std::sync::Mutex<Vec<super::SinkEntry>>> = Arc::default();
    let to = Arc::clone(&sent);
    l.set_list_sink(Box::new(move |m| {
        *to.lock().unwrap() = m.to_vec();
        true
    }));
    // (another change written before the answer: no entry of theirs is made up for it)
    l.tab().edit(Edit::Switch { id: "a/plain".into(), on: false });
    frames(&mut l, &mut services, &mut s);
    assert!(sent.lock().unwrap().iter().all(|m| m.0 != look), "neither switched nor answered");
    assert_eq!(answered(&mut l, &mut services, &mut s, true), look);
    let got = sent.lock().unwrap().clone();
    let e = got.iter().find(|m| m.0 == look).unwrap_or_else(|| panic!("sent: {got:?}"));
    assert_eq!((e.1, e.2.as_deref(), e.4.as_deref()), (true, Some("[\"input.write\"]"), Some("mooki/story")));
    for on in [true, false] {
        let kept =
            format!("{{\"id\":\"{look}\",\"brought\":\"mooki/story\",\"on\":{on},\"granted\":[\"input.write\"]}}");
        let story = "{\"id\":\"mooki/story\",\"on\":true},{\"id\":\"a/lib\",\"on\":true}";
        disk.put("/p/profile.json", format!("{{\"mods_recorded\":1,\"mods\":[{story},{kept}]}}"));
        let (l, _, _) = held_run(&disk);
        assert!(l.tab().snapshot(true).prompt.is_none(), "asked once");
        assert_eq!(l.rows()[l.row(look).unwrap()].enabled, on);
        assert_eq!(l.campaign(), on.then_some("mooki/story"));
    }
}

/// A yes is given to one mod from one place: the player's own mod has the permission, and the campaign that brings other
/// files under its id is asked about, whether the two run side by side or the campaign's is used alone. Its answer has
/// an entry of its own, and theirs stays as it was. The same files are the mod they already answered for, in a folder or
/// a package; an entry whose own files are gone says nothing of the campaign's.
#[test]
fn the_players_yes_to_their_own_mod_is_none_to_a_campaign_s_other_files() {
    let look = "mooki/story.look";
    let inline = "/p/mods/mooki/story/mods/look";
    let theirs = format!("{{\"id\":\"{look}\",\"on\":true,\"granted\":[\"input.write\"]}}");
    let art = format!("romfs/{look}.bin");
    let leak = |t: &str| -> &'static str { Box::leak(t.to_owned().into_boxed_str()) };
    for once in [true, false] {
        for (own, asked) in
            [("code", true), ("manifest", true), ("art", true), ("gone", true), ("same", false), ("packed", false)]
        {
            let case = format!("{own}, one copy at a time: {once}");
            let disk = story_that_waits(look, "input.write");
            let claims = if once { "claims = [\"camera\"]\n" } else { "" };
            let toml = disk.text(format!("{inline}/mod.toml")).unwrap() + claims;
            disk.put(format!("{inline}/mod.toml"), toml.as_str());
            let toml = if own == "manifest" { toml.replace("1.0.0", "1.0.1") } else { toml };
            let code = if own == "code" { "const theirs = 1;" } else { "" };
            let picture = if own == "art" { "theirs" } else { look };
            let files = [("mod.toml", leak(&toml)), ("main.js", code), (leak(&art), picture)];
            let mut packed = Vec::new();
            if own == "packed" {
                disk.put("/p/mods/look.lsmod", "(a package)");
                packed.push((PathBuf::from("/p/mods/look.lsmod"), files.to_vec()));
            } else if own != "gone" {
                for (file, text) in files {
                    disk.put(format!("/p/mods/{look}/{file}"), text);
                }
            }
            let packages = Arc::new(MemPackages { disk: Arc::clone(&disk), files: packed });
            let start = || {
                let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
                prompting(&services);
                let mut cfg = config(&disk, &[]);
                cfg.packages = Arc::clone(&packages) as Arc<dyn package::Packages>;
                let mut l = Loader::new(cfg);
                l.start(&MainThread::for_tests(), &mut services);
                (l, services)
            };
            let others = "{\"id\":\"mooki/story\",\"on\":true},{\"id\":\"a/lib\",\"on\":true}";
            disk.put("/p/profile.json", format!("{{\"mods_recorded\":1,\"mods\":[{others},{theirs}]}}"));
            let (mut l, mut services) = start();
            assert_eq!(l.tab().snapshot(true).prompt.is_some(), asked, "{case}");
            assert_eq!(l.campaign(), (!asked).then_some("mooki/story"), "{case}");
            if !asked {
                continue;
            }
            let id = answered(&mut l, &mut services, &mut Scripts::default(), true);
            let apart = format!("mooki/story~{look}");
            assert_eq!(id, if once || own == "gone" { look } else { apart.as_str() }, "{case}");
            let text = disk.text("/p/profile.json").unwrap();
            let list = list::ModsList::parse(text.as_bytes()).unwrap();
            let given = Some("[\"input.write\"]");
            let e = list.entry(look).unwrap();
            assert_eq!((e.enabled, e.raw("granted"), e.raw(list::BROUGHT)), (true, given, None), "{case}: {text}");
            let e = list.entry(&apart).unwrap_or_else(|| panic!("{case}: {text}"));
            assert_eq!((e.enabled, e.raw("granted")), (true, given), "{case}: {text}");
            assert_eq!(e.string(list::BROUGHT).flatten().as_deref(), Some("mooki/story"), "{case}: {text}");
            let (l, _) = start();
            assert!(l.tab().snapshot(true).prompt.is_none(), "{case}: asked once");
            assert_eq!(l.campaign(), Some("mooki/story"), "{case}");
        }
    }
}

/// The profile's list changed while a campaign is played: an entry of its inline mod's id that is another campaign's, or
/// of a copy the player added since, switches nothing, and one of a reused pack's mod neither, whose switch is that
/// pack's. The campaign's own entry does.
#[test]
fn a_change_of_the_list_in_play_switches_no_mod_the_entry_is_not_of() {
    let look = "mooki/story.look";
    let disk = story_that_waits("none", "input.write");
    let entries = |list: &[&str]| format!("{{\"mods\":[{}]}}", list.join(","));
    let story = "{\"id\":\"mooki/story\",\"on\":true}";
    let lib = "{\"id\":\"a/lib\",\"on\":true}";
    let start = |list: &[&str], uses: Vec<PathBuf>| {
        disk.put("/p/profile.json", entries(list));
        let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut l = Loader::new(LoaderConfig { pack_uses: uses, ..config(&disk, &[]) });
        l.start(&MainThread::for_tests(), &mut services);
        assert_eq!(l.campaign(), Some("mooki/story"));
        (l, services)
    };
    let changed = |list: &[&str]| {
        disk.put("/p/profile.json", entries(list));
        ModsList::parse(entries(list).as_bytes()).unwrap()
    };
    let of = |by: &str| format!("{{\"id\":\"{look}\",\"brought\":\"{by}\",\"on\":false}}");
    let copy = format!("{{\"id\":\"{look}\",\"path\":\"mods/look\",\"on\":false,\"copied\":true}}");
    for (entry, theirs) in [(of("old/story"), true), (copy, true), (of("mooki/story"), false)] {
        let (mut l, mut services) = start(&[story, lib], Vec::new());
        let at = l.row(look).unwrap();
        let now = changed(&[story, lib, &entry]);
        let want = if theirs { Vec::new() } else { vec![(at, false)] };
        assert_eq!(l.list_switches(&now).0, want, "{entry}");
        l.profile_changed(&mut services);
        assert_eq!(l.rows()[at].enabled, theirs, "{entry}");
    }
    // (a/lib from the reused pack t)
    for file in ["mod.toml", "main.js"] {
        disk.put(format!("/t/mods/a/lib/{file}"), disk.text(format!("/p/mods/a/lib/{file}")).unwrap());
    }
    remove_tree(&disk, Path::new("/p/mods/a/lib"));
    disk.put("/t/profile.json", entries(&[lib]));
    let (mut l, mut services) = start(&[story], vec![PathBuf::from("/t")]);
    let at = l.row("a/lib").unwrap();
    assert!(l.rows()[at].enabled && l.rows()[at].reused.is_some());
    let now = changed(&[story, "{\"id\":\"a/lib\",\"brought\":\"t\",\"on\":false}"]);
    assert!(l.list_switches(&now).0.is_empty());
    l.profile_changed(&mut services);
    assert!(l.rows()[at].enabled, "its pack's list says on");
}

/// A confined game keeps no yes to an unsafe permission, and the launcher has no entry of an inline mod to allow: the
/// campaign held for one says so, by name, and sends the player nowhere a yes cannot be given. One of the campaign
/// itself, or of a mod installed apart, is still allowed in the launcher.
#[test]
fn a_campaign_held_for_an_inline_mod_no_yes_can_reach_says_so() {
    for waits in ["mooki/story", "mooki/story.look", "a/lib"] {
        let disk = story_that_waits(waits, "memory.read");
        let (mut l, mut services) = started_with(&disk, confined);
        let mut s = Scripts::default();
        for on in [None, Some(false), Some(true)] {
            if let Some(on) = on {
                l.tab().edit(Edit::Switch { id: "mooki/story".into(), on });
            }
            frames(&mut l, &mut services, &mut s);
        }
        assert!(!l.loads("mooki/story"), "{waits}");
        let snap = l.tab().snapshot(true);
        assert!(snap.prompt.is_none(), "{waits}: no question whose yes is lost");
        let note = |id: &str| snap.rows[l.row(id).unwrap()].note.clone();
        if waits == "mooki/story.look" {
            for id in ["mooki/story", waits] {
                let said = note(id);
                assert!(said.contains("the launcher cannot allow for a mod inside a campaign"), "{id}: {said}");
                assert!(!said.contains("allow it in the launcher"), "{id}: {said}");
                assert!(said.contains("This run uses your own saves"), "{id}: {said}");
            }
            assert!(note("mooki/story").contains(waits), "the campaign's row names it: {}", note("mooki/story"));
            assert!(note(waits).contains("The campaign Story is not loaded without it."), "{}", note(waits));
            let says = snap.campaign_waits.clone().expect("the notice");
            assert_eq!((says.campaign.as_str(), says.mod_name.as_str()), ("Story", waits));
            assert_eq!((says.can_allow, says.own_saves), (false, true));
        } else {
            assert!(note(waits).contains("allow it in the launcher"), "{waits}: {}", note(waits));
            assert_eq!(snap.campaign_waits, None, "{waits}");
        }
    }
}

/// While a campaign waits, its inline mods stay its alone and the player's own copy of one does not take its place; a
/// switch of another mod in the running game brings nothing of the story in.
#[test]
fn a_campaign_that_waits_keeps_its_inline_mods_its_own() {
    let disk = story_that_waits("mooki/story", "input.write");
    let needs = |id: &str, on: &str| script_mod(id, "") + &format!("dependencies = [\"{on}\"]\n");
    disk.put("/p/mods/a/wants/mod.toml", needs("a/wants", "mooki/story.look"));
    disk.put("/p/mods/a/wants/main.js", "");
    // (one that needs the story itself waits with it)
    disk.put("/p/mods/a/after/mod.toml", needs("a/after", "mooki/story"));
    disk.put("/p/mods/a/after/main.js", "");
    let on = ["mooki/story", "a/lib", "a/plain", "a/wants", "a/after"].map(|id| (id, true));
    profile(&disk, &on);
    let (mut l, mut services, mut s) = held_run(&disk);
    frames(&mut l, &mut services, &mut s);
    for on in [false, true] {
        l.tab().edit(Edit::Switch { id: "a/after".into(), on });
        frames(&mut l, &mut services, &mut s);
    }
    let out = ["mooki/story", "mooki/story.look", "mooki/story.extra", "a/wants", "a/after"];
    assert!(out.iter().all(|id| !l.loads(id)), "{:?}", s.started);
    assert!(!s.started.iter().any(|id| out.contains(&id.as_str())), "{:?}", s.started);
    let row = |id: &str| &l.rows()[l.row(id).unwrap()];
    assert_eq!(row("a/after").why, "it needs mooki/story, which waits for your permission");
    assert_eq!(row("a/wants").reason, Some(OffReason::DependencyMissing), "{}", row("a/wants").why);
}

/// The save folder a start plays in: the campaign's id names it, whatever its inline mods ask for, and a mod installed
/// apart keeps its own part of the name. So a campaign's update that gives an inline mod `save.flags` opens the same
/// folder, the player's playthrough in it.
#[test]
fn a_campaign_s_save_folder_is_named_by_the_campaign_and_the_mods_installed_apart() {
    let flags = "permissions = [\"save.flags\"]\n";
    let list = "{\"mods\":[{\"id\":\"mooki/story\"},\
                {\"id\":\"mooki/story.look\",\"brought\":\"mooki/story\",\"granted\":[\"save.flags\"]},\
                {\"id\":\"a/plain\",\"granted\":[\"save.flags\"]}]}";
    let chosen = |inline: &str, apart: &str| {
        let disk = Arc::new(MemDisk::new());
        campaign_with_inline(&disk, list);
        let m =
            |id: &str, more: &str| format!("id = \"{id}\"\nname = \"N\"\nversion = \"1.0.0\"\napi = \"0.3\"\n{more}");
        disk.put("/p/mods/mooki/story/mods/look/mod.toml", m("mooki/story.look", inline));
        disk.put("/p/mods/a/plain/mod.toml", m("a/plain", apart));
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        assert!(l.loads("mooki/story") && l.loads("mooki/story.look") && l.loads("a/plain"));
        crate::profiles::choose(&l.profile_mods(), &std::collections::BTreeMap::new())
    };
    let before = chosen("", "");
    assert_eq!((before.id(), before.vanilla_compatible), ("mooki~story", true), "the campaign alone");
    let after = chosen(flags, "");
    assert_eq!(after.id(), before.id(), "an inline mod with save.flags: the same folder");
    assert!(!after.vanilla_compatible, "never offered to the player's own saves");
    assert!(after.owners.contains_key("mooki/story.look"), "its flags are taken there");
    assert_eq!(chosen("", flags).id(), "a~plain+mooki~story", "a mod installed apart: main's rule");
    assert_eq!(chosen(flags, flags).id(), "a~plain+mooki~story", "both");
}

/// A frozen inline copy (the player has the same mod installed) counts under its campaign too: installing the mod
/// apart moves the saves only when that copy asks for a folder.
#[test]
fn a_frozen_inline_copy_does_not_name_the_save_folder() {
    let disk = Arc::new(MemDisk::new());
    inline_and_installed(&disk, "{\"mods\":[{\"id\":\"mooki/story\"},{\"id\":\"mooki/story.look\"}]}");
    disk.put(
        "/p/mods/mooki/story/mods/look/mod.toml",
        "id = \"mooki/story.look\"\nname = \"Look\"\nversion = \"0.1.0\"\napi = \"0.3\"\nsaves = \"separate\"\n",
    );
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert!(l.loads("mooki/story~mooki/story.look") && l.loads("mooki/story.look"));
    let p = crate::profiles::choose(&l.profile_mods(), &std::collections::BTreeMap::new());
    assert_eq!(p.id(), "mooki~story");
    assert!(p.owners.contains_key("mooki/story~mooki/story.look"), "by its instance key: {:?}", p.owners);
}

#[test]
fn outside_its_campaign_an_installed_copy_of_an_inline_submod_is_the_players_mod() {
    let disk = Arc::new(MemDisk::new());
    inline_and_installed(&disk, "{\"mods\":[{\"id\":\"mooki/story\",\"on\":false},{\"id\":\"mooki/story.look\"}]}");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.campaign(), None);
    let look = &l.rows()[l.row("mooki/story.look").unwrap()];
    assert!(l.loads("mooki/story.look"), "the player's own copy loads: {}", look.why);
    assert_eq!(look.path, Path::new("/p/mods/mooki/story.look"));
    assert_eq!(l.manifest("mooki/story.look").unwrap().version.to_string(), "0.2.0");
}

#[test]
fn two_campaigns_may_each_hold_a_copy_of_one_inline_submod() {
    let disk = Arc::new(MemDisk::new());
    for (owner, title) in [("mooki/story", "Story"), ("mooki/other", "Other")] {
        disk.put(
            format!("/p/mods/{owner}/mod.toml"),
            format!(
                "id = \"{owner}\"\nname = \"{title}\"\nversion = \"1.0.0\"\napi = \"0.3\"\nsaves = \"separate\"\n\
                 dependencies = [\"shared/look\"]\n[campaign]\ntitle = \"{title}\"\n"
            ),
        );
        disk.put(
            format!("/p/mods/{owner}/mods/look/mod.toml"),
            "id = \"shared/look\"\nname = \"Look\"\nversion = \"0.1.0\"\napi = \"0.3\"\n",
        );
    }
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/other\"},{\"id\":\"mooki/story\",\"on\":false}]}");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let look = &l.rows()[l.row("shared/look").unwrap()];
    assert_eq!(l.campaign(), Some("mooki/other"), "{}", look.why);
    assert!(l.loads("shared/look"), "{}", look.why);
    assert_eq!(look.path, Path::new("/p/mods/mooki/other/mods/look"), "the copy of the campaign played");
    // (both on: the first is played, the other is off for it, not for the submod both hold, and so are the mods that
    // need the other. None of them is a failure)
    for (id, needs) in [("a/addon", "mooki/story"), ("a/above", "a/addon")] {
        disk.put(
            format!("/p/mods/{id}/mod.toml"),
            format!("id = \"{id}\"\nname = \"N\"\nversion = \"1.0.0\"\napi = \"0.3\"\ndependencies = [\"{needs}\"]\n"),
        );
    }
    let list =
        "{\"mods\":[{\"id\":\"mooki/other\"},{\"id\":\"a/above\"},{\"id\":\"a/addon\"},{\"id\":\"mooki/story\"}]}";
    disk.put("/p/profile.json", list);
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.campaign(), Some("mooki/other"));
    assert!(l.loads("shared/look"));
    let why = "another campaign is first in the list, and a run plays one campaign (campaign: mooki/other)";
    for (id, says) in [
        ("mooki/story", why.to_owned()),
        ("a/addon", format!("needs mooki/story, which is off: {why}")),
        ("a/above", format!("needs a/addon, which is off: needs mooki/story, which is off: {why}")),
    ] {
        let i = l.row(id).unwrap();
        let r = &l.rows()[i];
        assert_eq!((r.state, r.reason, &r.why), (State::NotLoaded, Some(OffReason::Campaign), &says), "{id}");
        assert!(!l.start_failed(i), "{id} is no failure");
        let (detail, all) = l.texts(i, None);
        assert!(format!("{detail} {all}").contains(why), "{id}: the Mods tab says it: {detail} / {all}");
    }
}

/// Packages held in memory: each a list of (name, text), unpacked into the test's disk.
struct MemPackages {
    disk: Arc<MemDisk>,
    files: Vec<(PathBuf, Vec<(&'static str, &'static str)>)>,
}

struct MemPackage {
    disk: Arc<MemDisk>,
    name: String,
    files: Vec<(&'static str, &'static str)>,
}

impl package::Package for MemPackage {
    fn manifest(&self) -> Result<bool, package::PackageError> {
        Ok(self.files.iter().any(|(n, _)| *n == "mod.toml"))
    }
    fn read(&self, name: &str, _limit: usize) -> Result<Vec<u8>, package::PackageError> {
        self.files
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, t)| t.as_bytes().to_vec())
            .ok_or_else(|| package::PackageError::Missing(name.to_owned()))
    }
    fn names(&self) -> Vec<String> {
        self.files.iter().map(|(n, _)| (*n).to_owned()).collect()
    }
    fn unpack(&self, cache: &Path) -> Result<PathBuf, package::PackageError> {
        let root = cache.join(&self.name);
        for (n, t) in &self.files {
            self.disk.put(root.join(n).to_str().unwrap(), *t);
        }
        Ok(root)
    }
}

impl package::Packages for MemPackages {
    fn open(&self, path: &Path) -> Result<Box<dyn package::Package>, package::PackageError> {
        let (_, files) = self.files.iter().find(|(p, _)| p == path).ok_or(package::PackageError::Unsupported)?;
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        Ok(Box::new(MemPackage { disk: Arc::clone(&self.disk), name, files: files.clone() }))
    }
}

#[test]
fn a_campaign_package_s_inline_submods_load_from_it() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/story.lsmod", "(a package)");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/story\"}]}");
    let story = "id = \"mooki/story\"\nname = \"Story\"\nversion = \"1.0.0\"\napi = \"0.3\"\nsaves = \"separate\"\n\
                 dependencies = [\"mooki/story.look\"]\n[campaign]\ntitle = \"Story\"\n";
    let look = "id = \"mooki/story.look\"\nname = \"Look\"\nversion = \"0.1.0\"\napi = \"0.3\"\n";
    let mut cfg = config(&disk, &[]);
    cfg.packages = Arc::new(MemPackages {
        disk: Arc::clone(&disk),
        files: vec![(PathBuf::from("/p/mods/story.lsmod"), vec![("mod.toml", story), ("mods/look/mod.toml", look)])],
    });
    let mut l = Loader::new(cfg);
    l.scan();
    let row = l.rows().iter().find(|r| r.id == "mooki/story.look").expect("the package's submod, a row of its own");
    assert_eq!(row.inline_of.as_deref(), Some("mooki/story"));
    assert!(row.path.starts_with("/g/modcache/packages"), "read from the unpacked package: {}", row.path.display());
    assert!(l.loads("mooki/story") && l.loads("mooki/story.look"));
}

/// A campaign's switch in the player's own profile waits for the next start: until then the campaign, its inline
/// submods and the mods anchored in it run on whole, and `files.campaign` still names it. A mod it does not need
/// switches at once, and neither one added nor one turned on while the game runs joins it.
#[test]
fn a_campaign_switched_while_the_game_runs_stays_whole_until_the_next_start() {
    let disk = Arc::new(MemDisk::new());
    add_script(&disk, "me/tale", "dependencies = [\"a/maps\", \"~ me/tale.look\"]\n[campaign]\n");
    add_script(&disk, "me/tale/mods/look", "");
    disk.put("/p/mods/me/tale/mods/look/mod.toml", script_mod("me/tale.look", ""));
    disk.put("/p/mods/me/tale/data/maps.json", "{}");
    add_script(&disk, "a/maps", "anchor = \"data\"\n");
    add_script(&disk, "a/plain", "");
    add_script(&disk, "b/tale", "[campaign]\n");
    profile(&disk, &[("me/tale", true), ("a/maps", true), ("a/plain", true), ("b/tale", false)]);
    let (main, mut services, mut l, mut s) = running_looks(&disk);
    frames(&mut l, &mut services, &mut s);
    let runs = |l: &Loader, id: &str| l.rows()[l.row(id).unwrap()].state == State::Running;
    for id in ["me/tale", "me/tale.look", "a/maps", "a/plain"] {
        assert!(runs(&l, id), "{id}: {}", l.rows()[l.row(id).unwrap()].why);
    }
    assert_eq!(l.changed(), 0);
    switch(&mut l, &main, &mut services, &mut s, "me/tale", false);
    assert!(!l.rows()[l.row("me/tale").unwrap()].enabled, "its switch is kept");
    assert_ne!(l.changed(), 0, "the restart is offered");
    for id in ["me/tale", "me/tale.look", "a/maps"] {
        assert!(runs(&l, id), "{id} runs on: {}", l.rows()[l.row(id).unwrap()].why);
        assert_eq!(services.files_campaign(&ModId::new(id)).as_deref(), Some("me/tale"), "{id}");
    }
    assert!(s.stopped.is_empty(), "{:?}", s.stopped);
    switch(&mut l, &main, &mut services, &mut s, "a/plain", false);
    assert_eq!(s.stopped, ["a/plain"], "the player's other mod switches at once");
    // (the other story turned on, or a third one copied in: the next start's too)
    switch(&mut l, &main, &mut services, &mut s, "b/tale", true);
    add_script(&disk, "c/tale", "[campaign]\n");
    let on = [("me/tale", false), ("a/maps", true), ("a/plain", false), ("b/tale", true), ("c/tale", true)];
    profile(&disk, &on);
    changed_now(&mut l, &main, &mut services, &mut s);
    assert!(runs(&l, "me/tale") && !runs(&l, "b/tale") && !runs(&l, "c/tale"));
    let c = &l.rows()[l.row("c/tale").unwrap()];
    assert_eq!(c.state, State::Held, "{}", c.why);
    assert!(c.why.contains("it is a campaign"), "{}", c.why);
    assert_eq!(l.campaign(), Some("me/tale"));
    // (the next start plays the one that is on now, with nothing of the first one's)
    let (_main, services, l, _s) = running_looks(&disk);
    assert_eq!(l.campaign(), Some("b/tale"));
    assert!(!l.loads("me/tale") && !l.loads("me/tale.look"));
    assert_eq!(services.files_campaign(&ModId::new("a/maps")), None, "no campaign that loads brings it");
}

/// A packaged campaign's data: a library mod anchored in it, inline or the pack's own, reads the folder of the
/// unpacked package, as it does the campaign's own folder.
#[test]
fn a_mod_anchored_in_a_packaged_campaign_reads_its_unpacked_data() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/story.lsmod", "(a package)");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/story\"},{\"id\":\"a/maps\"}]}");
    add_script(&disk, "a/maps", "anchor = \"data\"\n");
    let story = "id = \"mooki/story\"\nname = \"Story\"\nversion = \"1.0.0\"\napi = \"0.3\"\nsaves = \"separate\"\n\
                 dependencies = [\"mooki/story.scenes\", \"a/maps\"]\n[campaign]\ntitle = \"Story\"\n";
    let scenes = "id = \"mooki/story.scenes\"\nname = \"Scenes\"\nversion = \"0.1.0\"\napi = \"0.3\"\n\
                  runtime = \"js\"\nentry = \"main.js\"\nanchor = \"data\"\n";
    let mut cfg = config(&disk, &[]);
    cfg.packages = Arc::new(MemPackages {
        disk: Arc::clone(&disk),
        files: vec![(
            PathBuf::from("/p/mods/story.lsmod"),
            vec![
                ("mod.toml", story),
                ("data/maps.json", "{}"),
                ("mods/scenes/mod.toml", scenes),
                ("mods/scenes/main.js", ""),
            ],
        )],
    });
    let mut l = Loader::new(cfg);
    l.scan();
    for id in ["mooki/story.scenes", "a/maps"] {
        let i = l.row(id).unwrap();
        assert!(l.loads(id), "{id}: {}", l.rows()[i].why);
        let m = l.manifest(id).unwrap();
        let root = l.anchored_root(i, &m).flatten().unwrap_or_else(|| panic!("{id}: its anchored folder"));
        assert!(root.starts_with("/g/modcache/packages") && root.ends_with("data"), "{id}: {}", root.display());
        assert_eq!(disk.read(&root.join("maps.json"), 16).unwrap(), b"{}", "{id}");
    }
}

/// #3893 review 8598 B4: with two versions of a campaign's package installed, the newest loads with its own files and
/// its own inline submods: its row's root is its unpacked folder, never the older one's, and a submod only the older
/// version holds does not load.
#[test]
fn two_versions_of_a_campaign_package_load_the_chosen_ones_files_and_submods() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/story-1.0.lsmod", "(a package)");
    disk.put("/p/mods/story-1.1.lsmod", "(a package)");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/story\"}]}");
    let story = |v: &str| {
        format!(
            "id = \"mooki/story\"\nname = \"Story\"\nversion = \"{v}\"\napi = \"0.3\"\nsaves = \"separate\"\n\
             dependencies = [\"mooki/story.look\"]\n[campaign]\ntitle = \"Story\"\n"
        )
    };
    let sub = |id: &str, v: &str| format!("id = \"{id}\"\nname = \"S\"\nversion = \"{v}\"\napi = \"0.3\"\n");
    let leak = |t: String| -> &'static str { Box::leak(t.into_boxed_str()) };
    let (old, new) = (leak(story("1.0.0")), leak(story("1.1.0")));
    let (look_old, look_new) = (leak(sub("mooki/story.look", "0.1.0")), leak(sub("mooki/story.look", "0.2.0")));
    let gone = leak(sub("mooki/story.gone", "0.1.0"));
    let mut cfg = config(&disk, &[]);
    cfg.packages = Arc::new(MemPackages {
        disk: Arc::clone(&disk),
        files: vec![
            (
                PathBuf::from("/p/mods/story-1.0.lsmod"),
                vec![("mod.toml", old), ("mods/look/mod.toml", look_old), ("mods/gone/mod.toml", gone)],
            ),
            (PathBuf::from("/p/mods/story-1.1.lsmod"), vec![("mod.toml", new), ("mods/look/mod.toml", look_new)]),
        ],
    });
    let mut l = Loader::new(cfg);
    l.scan();
    assert!(l.loads("mooki/story") && l.loads("mooki/story.look"));
    let story = &l.rows()[l.row("mooki/story").unwrap()];
    let root = story.root.as_deref().expect("its unpacked folder");
    assert!(root.ends_with("story-1.1"), "the chosen copy's folder: {}", root.display());
    let look = &l.rows()[l.row("mooki/story.look").unwrap()];
    assert!(look.path.starts_with(root), "the chosen copy's submod: {}", look.path.display());
    assert!(!l.loads("mooki/story.gone"), "a submod only 1.0 holds: not 1.1's");
}

#[test]
fn an_emulator_mods_asset_patch_is_not_served_as_a_file() {
    // (a bare `romfs/` folder, the emulators' layout: its `.lspatch` is an asset patch, as in a manifest mod)
    let disk = MemDisk::new();
    disk.put("/p/mods/grass/romfs/Data/x.bin.LSPATCH", "patch");
    disk.put("/p/mods/grass/romfs/Data/y.bin", "y");
    // (romfslite/ under romfs/, as on the emulators; romfs_ext/'s files are no RomFS files)
    disk.put("/p/mods/grass/romfslite/Data/y.bin", "lite");
    disk.put("/p/mods/grass/romfslite/Data/z.bin", "z");
    disk.put("/p/mods/grass/romfs_ext/Data/w.bin.ips", "PATCHEOF");
    disk.put("/p/mods/grass/romfs_ext/Data/v.bin.stub", "");
    disk.put("/p/mods/grass/romfslite/Data/x.bin.lspatch", "lite patch");
    let sources = [LayerSource {
        id: "local/grass".into(),
        switched: false,
        content: None,
        base: Some(PathBuf::from("/p/mods/grass")),
        language: None,
        holds: false,
    }];
    let layers = content::layers::Layers::new();
    let mut b = layers.builder();
    let Built { files, layer: n, .. } = build_layers(&disk, Path::new("/p/modcache"), &sources, None, &mut b, None);
    assert_eq!((files, n), (5, 1));
    assert!(b.find(&content::layers::key("Data/x.bin.lspatch")).is_none(), "never served as a file");
    assert!(b.find(&content::layers::key("Data/x.bin")).is_none(), "no game files read: not applied");
    let y = b.find(&content::layers::key("Data/y.bin")).unwrap();
    assert!(y.copies().len() == 1 && y.top().unwrap().host.ends_with("romfs/Data/y.bin"), "romfs/ over romfslite/");
    assert!(b.find(&content::layers::key("Data/z.bin")).is_some());
    assert!(
        b.find(&content::layers::key("Data/w.bin.ips")).is_none()
            && b.find(&content::layers::key("Data/w.bin")).is_none()
    );
}

/// The map hold (`game.holdMap`'s side of the game: the after-load graph, the flag and the arrival flow) is served only
/// at a start where a loading mod may call it: a modded start without one gets the game's own graph, never read for a
/// hold, and no hold flag or arrival patch.
#[test]
fn a_modded_start_without_a_mod_that_may_hold_gets_no_map_hold() {
    let graph = "Sequence/AfterChangeBanc.module.ainb";
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/grass/romfs/Data/y.bin", "y");
    let mut game = std::collections::BTreeMap::new();
    game.insert(graph.to_owned(), b"the game's graph".to_vec());
    game.insert("Data/y.bin".to_owned(), b"game y".to_vec());
    let rom = DiskRom { disk: Arc::clone(&disk), game, ..Default::default() };
    let build = |holds: bool, files: bool| {
        rom.game_reads.lock().unwrap().clear();
        let sources = [LayerSource {
            id: "local/grass".into(),
            switched: false,
            content: None,
            base: files.then(|| PathBuf::from("/p/mods/grass")),
            language: None,
            holds,
        }];
        let layers = content::layers::Layers::new();
        let mut b = layers.builder();
        let built = build_layers(&*disk, Path::new("/p/modcache"), &sources, None, &mut b, Some(&rom));
        assert_eq!(built.layer, usize::from(files));
        let served = b.find(&content::layers::key(graph)).is_some();
        let flow = crate::map_hold::ARRIVAL_FLOW;
        let read = rom.game_reads.lock().unwrap().iter().any(|r| r.eq_ignore_ascii_case(flow));
        (served, read, built.hold)
    };
    // (no mod that may hold: the game's own files, not even read for a hold)
    assert_eq!(build(false, true), (false, false, false));
    // (one that may, with files of its own or scripts only: they are read to be changed; these are no flow and no
    // graph, so they are left as they are, and the hold is not served: `has("game.holdMap")` is false)
    assert_eq!(build(true, true), (false, true, false));
    assert_eq!(build(true, false), (false, true, false));
    let made = disk.list(Path::new("/p/modcache/files")).unwrap_or_default();
    assert!(made.is_empty(), "nothing made of a file that is not a graph: {made:?}");
}

/// The tests that publish a map hold change what the game holds for: one at a time.
static HOLD: std::sync::Mutex<()> = std::sync::Mutex::new(());
const HOLD_GRAPH: &str = "Sequence/AfterChangeBanc.module.ainb";
const HOLD_EVENTS: &str = "RSDB/EventSetting.Product.1.rstbl.byml.zs";

/// An event table whose events `ids` play the arrivals' flow.
fn arrival_events(ids: &[&str]) -> Vec<u8> {
    use content::byml::{Dict, Document, Node};
    let row = |id: &&str| {
        let mut d = Dict::new();
        d.insert("__RowId", Node::string(id));
        d.insert("FlowchartFileName", Node::string("Work/Event/EventFlow/Dm_SY_BancChangeArrive.evfc"));
        d.insert("EntryPointName", Node::string("Talk"));
        Node::Dict(d)
    };
    let root = Some(Node::Array(ids.iter().map(row).collect()));
    Document { big_endian: false, version: 7, root }.write().unwrap()
}

/// A game with made-up files of the shapes the map hold changes: its after-load graph, its flag list, the arrivals'
/// flow and the event table, with one arrival (`Arrive_A`).
fn hold_game(disk: &Arc<MemDisk>) -> DiskRom {
    use content::byml::{Dict, Document, Node};
    let dict = |v: Vec<(&str, Node)>| {
        let mut d = Dict::new();
        for (k, n) in v {
            d.insert(k, n);
        }
        Node::Dict(d)
    };
    let flag = dict(vec![("Hash", Node::UInt(1)), ("DefaultValue", Node::Bool(false))]);
    let meta = dict(vec![
        ("AllDataSaveOffset", Node::Int(100)),
        ("AllDataSaveSize", Node::Int(1000)),
        ("SaveDataSize", Node::Array(vec![Node::Int(0), Node::Int(0), Node::Int(64)])),
    ]);
    let root = dict(vec![("Data", dict(vec![("Bool", Node::Array(vec![flag]))])), ("MetaData", meta)]);
    let flags = Document { big_endian: false, version: 7, root: Some(root) };
    let game = std::collections::BTreeMap::from([
        (HOLD_GRAPH.to_owned(), content::testkit::after_load_graph()),
        (crate::map_hold::ARRIVAL_FLOW.to_owned(), content::testkit::event_flow()),
        ("GameData/GameDataList.Product.1.byml.zs".to_owned(), flags.write().unwrap()),
        (HOLD_EVENTS.to_owned(), arrival_events(&["Arrive_A"])),
    ]);
    DiskRom { disk: Arc::clone(disk), game, ..Default::default() }
}

/// A mod that may hold a map, its files (when it has any) in `/p/mods/hold`.
fn hold_source(files: bool) -> LayerSource {
    LayerSource {
        id: "a/hold".into(),
        switched: false,
        content: None,
        base: files.then(|| PathBuf::from("/p/mods/hold")),
        language: None,
        holds: true,
    }
}

/// The map hold is served whole or not at all: when the arrivals' flow, the flag list or the graph cannot be written,
/// there is none, though the others could be, and the graph served is the game's own.
#[test]
fn a_map_hold_is_served_only_when_each_of_its_files_is() {
    let build = |refused: Option<&str>| {
        let disk = Arc::new(MemDisk::new());
        let rom = hold_game(&disk);
        *rom.refuse.lock().unwrap() = refused.map(str::to_owned);
        let layers = content::layers::Layers::new();
        let mut b = layers.builder();
        let built = build_layers(&*disk, Path::new("/g/modcache"), &[hold_source(false)], None, &mut b, Some(&rom));
        assert_eq!(built.arrivals.is_some(), built.hold);
        (built.hold, b.find(&content::layers::key(HOLD_GRAPH)).is_some_and(|e| e.served().is_some()))
    };
    assert_eq!(build(None), (true, true));
    for file in ["Dm_SY_BancChangeArrive.bfevfl.zs", "GameDataList.Product.1.byml.zs", "AfterChangeBanc.module.ainb"] {
        assert_eq!(build(Some(file)), (false, false), "{file} cannot be written");
    }
}

/// A rebuild that is not published (a file of it has no room) changes nothing of the running game's hold: not the graph
/// it is served, nor the arrivals it knows. A published one does, and the arrivals are the served table's.
#[test]
fn a_rebuild_changes_the_map_hold_only_once_published() {
    let _one = HOLD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let disk = Arc::new(MemDisk::new());
    let rom = hold_game(&disk);
    let cache = Path::new("/g/modcache");
    let layers = content::layers::Layers::new();
    layers.enable_rebuilds();
    let mut b = layers.builder();
    let built = build_layers(&*disk, cache, &[hold_source(true)], None, &mut b, Some(&rom));
    assert!(built.hold);
    b.publish();
    crate::map_hold::publish(true, built.arrivals.map(crate::map_hold::Arrivals::at_start));
    let graph = served(&layers, &disk, HOLD_GRAPH).expect("the hold's");
    let known = || ["Arrive_A", "Arrive_B"].map(crate::map_hold::holds_event);
    assert_eq!(known(), [true, false]);

    // (the mod now brings its own graph, another file name in it, and its own event table)
    let mut own = content::testkit::after_load_graph();
    let at = own.windows(5).position(|w| w == b"Test\0").expect("the graph's name");
    own[at..at + 4].copy_from_slice(b"Mine");
    disk.put(format!("/p/mods/hold/romfs/{HOLD_GRAPH}"), own);
    disk.put(format!("/p/mods/hold/romfs/{HOLD_EVENTS}"), arrival_events(&["Arrive_B"]));
    let again = |b: &mut content::layers::Builder<'_>| {
        let built = build_layers(&*disk, cache, &[hold_source(true)], Some((&[], true)), b, Some(&rom));
        assert!(built.hold);
        built.arrivals.expect("the hold's")
    };
    let mut b = layers.rebuild().unwrap();
    let arrivals = again(&mut b);
    assert!(b.changes().iter().any(|c| c.rel == HOLD_GRAPH), "the graph is a change the size check sees");
    drop(b);
    assert!(served(&layers, &disk, HOLD_GRAPH).as_ref() == Some(&graph), "the running game's graph as it was");
    assert_eq!(known(), [true, false]);
    // (published with the event table held back: the events are the ones of the table still served)
    let held = content::layers::key(HOLD_EVENTS);
    let of = |a: crate::map_hold::Arrivals, kept: &str| a.published(&layers.live(), &rom, |k| k == kept);
    assert_eq!(of(arrivals, &held), ["Arrive_A".to_owned()].into());

    let mut b = layers.rebuild().unwrap();
    let arrivals = again(&mut b);
    b.publish();
    crate::map_hold::publish(true, Some(of(arrivals, "")));
    assert!(served(&layers, &disk, HOLD_GRAPH).is_some_and(|g| g != graph));
    assert_eq!(known(), [false, true]);
}

/// The size table of [`hold_game`]'s, with an entry for the graph as large as the game's own.
struct HoldSizes {
    rom: DiskRom,
    /// Nothing can be written.
    full: bool,
}

impl content::restbl::SizeHost for HoldSizes {
    fn game_table(&self) -> Option<String> {
        Some("System/Resource/ResourceSizeTable.Product.111.rsizetable.zs".to_owned())
    }
    fn game_zs(&self, _rel: &str) -> Option<Vec<u8>> {
        let mut out = b"RESTBL".to_vec();
        for v in [1, 160, 1, 0, content::restbl::crc32(HOLD_GRAPH), 4000] {
            out.extend_from_slice(&u32::to_le_bytes(v));
        }
        Some(out)
    }
    fn game_file(&self, rel: &str) -> Option<(String, u64)> {
        let (name, data) = self.rom.game.iter().find(|(k, _)| k.eq_ignore_ascii_case(rel))?;
        Some((name.clone(), data.len() as u64))
    }
    fn game_zs_size(&self, rel: &str) -> u64 {
        self.game_file(rel).map_or(0, |(_, n)| n)
    }
    fn host_zs(&self, path: &Path) -> Option<Vec<u8>> {
        self.rom.disk.get(path)
    }
    fn host_zs_size(&self, path: &Path) -> u64 {
        self.host_size(path).unwrap_or(0)
    }
    fn host_size(&self, path: &Path) -> Option<u64> {
        self.rom.disk.get(path).map(|d| d.len() as u64)
    }
    fn prompts_font_entry(&self, entry: u32) -> u32 {
        entry
    }
    fn write_zs(&self, path: &Path, data: &[u8]) -> bool {
        !self.full && self.rom.disk.write_atomic(path, data)
    }
}

/// The hold's graph is larger than the game's, so the size table must give it its room (without, the game never loads
/// it and no title starts): when the fitted table cannot be written, the start has no hold, and the mod's own files are
/// served all the same.
#[test]
fn a_start_whose_size_table_is_not_served_has_no_map_hold() {
    let _one = HOLD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let start = |full: bool| {
        let disk = Arc::new(MemDisk::new());
        // (a mod with state.write is never "local")
        script_and_files(&disk, "a/hold", "\"state.write\"", "multiplayer = \"all\"\n");
        disk.put("/p/mods/a/hold/main.js", "export function start() { game.holdMap(); }");
        disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/hold\",\"on\":true,\"granted\":[\"state.write\"]}]}");
        assert!(disk.make_dirs(Path::new("/g/modcache")));
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        let sizes = HoldSizes { rom: hold_game(&disk), full };
        let layers = content::layers::Layers::new();
        l.publish_layers(&layers, Some(&sizes.rom), Some((&sizes, Path::new("/g/modcache"))));
        // (the mod loads and may hold in both: only the table says no)
        let holders: Vec<String> = l.layer_sources().into_iter().filter(|s| s.holds).map(|s| s.id).collect();
        assert_eq!(holders, ["a/hold"], "{:?}", host_sys::fake::log_lines());
        assert!(served(&layers, &disk, "a/hold.bin").is_some(), "the mod's own file");
        (l.start_hold, served(&layers, &disk, HOLD_GRAPH).is_some())
    };
    let refused = || {
        let why = "the resource size table with its files' sizes could not be served: no hold";
        host_sys::fake::log_lines().iter().filter(|(_, t)| t.contains(why)).count()
    };
    assert_eq!((start(false), refused()), ((true, true), 0), "{:?}", host_sys::fake::log_lines());
    assert_eq!((start(true), refused()), ((false, false), 1), "{:?}", host_sys::fake::log_lines());
}

/// A mod may call `game.holdMap` when its manifest requires it, or its scripts name it: its own files, not others' code, declarations, its RomFS
/// files or hidden folders; a package's too.
#[test]
fn a_mod_that_requires_hold_map_or_names_it_in_its_scripts_may_hold() {
    let disk = MemDisk::new();
    disk.put("/m/a/mod.toml", "");
    disk.put("/m/a/src/main.js", "export function start() { game.holdMap(); }");
    assert!(names_hold_map(&disk, Path::new("/m/a")));
    disk.put("/m/b/src/main.ts", "export function start() { game.pause(); }");
    disk.put("/m/b/types/longshot.d.ts", "holdMap(): MapHold;");
    disk.put("/m/b/node_modules/x/index.js", "game.holdMap()");
    disk.put("/m/b/romfs/a.js", "holdMap");
    disk.put("/m/b/.cache/a.js", "holdMap");
    disk.put("/m/b/notes.txt", "holdMap");
    assert!(!names_hold_map(&disk, Path::new("/m/b")));
    let package = |files: &[(&str, &str)]| {
        names_hold_map_in(files.iter().map(|(n, t)| (n.to_string(), script_file(n).then(|| t.as_bytes().to_vec()))))
    };
    assert!(package(&[("mod.toml", ""), ("dist/main.mjs", "await game.holdMap()")]));
    // (required by the manifest: wherever the call is, when it asks the permission too)
    let manifest = |permission: &str, requires: &str| {
        let json = format!(
            "{{\"id\":\"a/x\",\"name\":\"X\",\"version\":\"1.0.0\",\"api\":\"0.3\",\"runtime\":\"js\",\"entry\":\"main.js\",\
             \"permissions\":[\"{permission}\"],\"requires\":[{requires}],\"multiplayer\":\"all\"}}"
        );
        crate::manifest::parse(json.as_bytes(), crate::manifest::Reader::Player).unwrap()
    };
    let may = |m: &ModManifest| folder_may_hold_map(m, &disk, Path::new("/m/b"));
    assert!(may(&manifest("state.write", "\"game.holdMap\"")));
    assert!(!may(&manifest("state.read", "\"game.holdMap\"")), "no permission to hold");
    assert!(!may(&manifest("state.write", "\"game.mapLoaded\"")));
    // (a .tsx entry is a script as the stage reads it, its call found)
    disk.put("/m/c/mod.toml", "");
    disk.put("/m/c/src/main.tsx", "export function start() { game.holdMap(); }");
    assert!(names_hold_map(&disk, Path::new("/m/c")), "a .tsx entry");
    assert!(package(&[("mod.toml", ""), ("src/main.tsx", "game.holdMap()")]), "a package's .tsx");
    assert!(!package(&[("x.d.mts", "holdMap")]), "a declaration file is no script");
    assert!(!package(&[("dist/main.mjs", "game.pause()"), ("node_modules/a/i.js", "holdMap"), ("x.d.ts", "holdMap")]));
}

#[test]
fn a_package_of_the_new_romfs_folders_alone_is_unpacked_for_its_files() {
    for n in ["romfs/a.bin", "romfslite/a.bin", "romfs_ext/a.bin.ips", "romfs_ext/a.bin.stub", "patches/a.json"] {
        assert!(package_file_served(n), "{n}");
    }
    for n in ["mod.toml", "src/main.ts", "romfsx/a.bin", "romfs_extra/a"] {
        assert!(!package_file_served(n), "{n}");
    }
}

#[test]
fn a_layers_romfs_patch_takes_the_place_of_its_romfslite_one() {
    let disk = MemDisk::new();
    disk.put("/m/romfslite/Data/x.bin.lspatch", "lite");
    disk.put("/m/romfs/Data/X.bin.LSPATCH", "romfs");
    let layers = content::layers::Layers::new();
    let mut b = layers.builder();
    let mut parts = content::merge::Parts::default();
    add_tree(&disk, &mut b, Path::new("/m/romfslite"), "", 1, 0, &mut parts);
    add_tree(&disk, &mut b, Path::new("/m/romfs"), "", 1, 0, &mut parts);
    assert_eq!(parts.assets.len(), 1);
    assert!(parts.assets[0].host.ends_with("romfs/Data/X.bin.LSPATCH"));
}

/// F1 (#3774): a package whose only files are the emulators' other RomFS folders is unpacked and served.
#[test]
fn a_package_of_romfslite_alone_is_served() {
    let d = scratch("package-romfslite");
    std::fs::create_dir_all(d.join("mods")).unwrap();
    let manifest = "id = \"a/lite\"\nname = \"a/lite\"\nversion = \"1.0.0\"\napi = \"0.3\"\n";
    let zip = code_mods::testkit::zip_stored(&[
        ("mod.toml", manifest.as_bytes()),
        ("romfslite/UI/a.bin", b"lite"),
        ("romfs_ext/UI/gone.bin.stub", b""),
    ]);
    std::fs::write(d.join("mods/lite.lsmod"), zip).unwrap();
    std::fs::write(d.join("profile.json"), br#"{"v":1,"mods":[{"id":"a/lite","on":true}]}"#).unwrap();
    let mut l = Loader::new(LoaderConfig {
        disk: Arc::new(crate::disk::OsDisk),
        packages: Arc::new(crate::loader::ArchivePackages),
        game_dir: d.clone(),
        profile: Some(d.clone()),
        cache_dir: d.join("modcache"),
        ..config(&Arc::new(MemDisk::new()), &[])
    });
    l.scan();
    let layers = content::layers::Layers::new();
    assert_eq!(l.publish_layers(&layers, None, None), 1, "its romfslite/ file");
    let a = layers.live().find(&content::layers::key("UI/a.bin")).and_then(|e| e.served().map(Path::to_owned));
    assert!(a.is_some_and(|p| p.ends_with("romfslite/UI/a.bin")));
    std::fs::remove_dir_all(&d).unwrap();
}

/// The content stage's made files: a second version of a mod takes the file the first made for the same output (its key
/// the same), and the sweep keeps the newest four old folders, every folder served since the start (one a rebuild moved
/// off too) and the made files the folders left name.
#[test]
fn a_made_file_serves_the_next_version_and_the_sweep_keeps_what_is_used() {
    const FROM: &str = "Model/Hero_Demo.Skeleton.bfres.zs";
    let disk = Arc::new(MemDisk::new());
    alias_mod(&disk, &[(FROM, "Model/A.bfres.zs")]);
    let mut rom = boots_game(&disk);
    rom.game.insert(FROM.to_owned(), b"the game's skeleton".to_vec());
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let (made, first) = alias_start(&disk, &rom, &mut run, "Model/A.bfres.zs");
    assert_eq!(made.as_deref(), Some(&b"the game's skeleton"[..]));
    let base = first.parent().unwrap().to_path_buf();
    let made_dir = base.join("made");
    let key = disk.text(first.join("made.txt")).expect("the made files it uses").trim().to_owned();
    assert_eq!(disk.get(made_dir.join(&key)).as_deref(), Some(&b"the game's skeleton"[..]));
    // (a second version: its alias of the same file to the same path is the made file, not made again)
    disk.put(made_dir.join(&key), "kept");
    alias_mod(&disk, &[(FROM, "Model/A.bfres.zs"), (FROM, "Model/B.bfres.zs")]);
    let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
    let layers = content::layers::Layers::new();
    l.publish_layers(&layers, Some(&rom), None);
    let i = l.row("mooki/alias").unwrap();
    let second = l.rows()[i].content_out.clone().unwrap();
    assert_ne!(first, second);
    assert_eq!(served(&layers, &disk, "Model/A.bfres.zs").as_deref(), Some(&b"kept"[..]), "the made file, linked");
    assert_eq!(served(&layers, &disk, "Model/B.bfres.zs").as_deref(), Some(&b"the game's skeleton"[..]));
    // the sweep: old folders (their plans' times unknown here: the newest by name), each naming a made file
    let hex = |n: u64| format!("{n:016x}");
    for n in 0..6 {
        disk.put(base.join(hex(0xa0 + n)).join("plan.json"), "{}");
        disk.put(base.join(hex(0xa0 + n)).join("made.txt"), hex(0xb0 + n));
        disk.put(made_dir.join(hex(0xb0 + n)), "old");
    }
    disk.put(made_dir.join(hex(0xcc)), "named by none");
    disk.put(made_dir.join(".lslink-1-2"), "left by a run that was stopped");
    assert_eq!(l.sweep_content(), 3, "seven old folders: the newest four kept");
    for n in 0..6 {
        let gone = n < 3;
        assert_eq!(disk.get(base.join(hex(0xa0 + n)).join("plan.json")).is_none(), gone, "folder {n}");
        assert_eq!(disk.get(made_dir.join(hex(0xb0 + n))).is_none(), gone, "made file {n}");
    }
    assert!(disk.get(made_dir.join(hex(0xcc))).is_none(), "a made file no folder names");
    assert!(disk.get(made_dir.join(".lslink-1-2")).is_none(), "a link's passing name");
    assert!(disk.get(made_dir.join(&key)).is_some(), "the one the folders left name");
    assert!(disk.get(second.join("plan.json")).is_some(), "the folder in use");
    // (a rebuild while the game runs serves another folder: the one served before is kept, though it is the oldest)
    let earlier = base.join(hex(1));
    disk.put(earlier.join("plan.json"), "{}");
    l.rows[i].content_out = Some(earlier.clone());
    assert_eq!(l.sweep_content(), 0);
    l.rows[i].content_out = Some(second.clone());
    for n in 6..10 {
        disk.put(base.join(hex(0xa0 + n)).join("plan.json"), "{}");
    }
    assert_eq!(l.sweep_content(), 4, "eight old folders that were never served: the newest four kept");
    assert!(disk.get(earlier.join("plan.json")).is_some(), "a folder served since the start is kept");
}

/// A glTF model's mesh (`model({ gltf })`) is a copy of the mod's file, no recipe's: `made/` never holds it, a changed
/// one is another folder's and the version before keeps its own, and one that is not there leaves the folder without its
/// plan, so the next start makes it.
#[test]
fn a_gltf_models_mesh_is_copied_for_each_version_and_a_missing_one_is_made_at_the_next_start() {
    const GLB: &str = "/p/mods/mooki/block/block.glb";
    let disk = Arc::new(MemDisk::new());
    let lines = "model {\"id\": \"Block\", \"gltf\": \"block.glb\", \"from\": \"Obj_A\"}\n\
                 alias {\"from\": \"Model/Obj_A.Obj_A.bfres.zs\", \"to\": \"Model/B.bfres.zs\"}";
    content_mod(&disk, "mooki/block", lines, "\"content.add\"");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/block\",\"granted\":[\"content.add\"]}]}");
    let mut rom = boots_game(&disk);
    rom.game.insert("Model/Obj_A.Obj_A.bfres.zs".to_owned(), b"the game's model".to_vec());
    // (one start: the stage's folder, the mesh there, and whether its plan says it is whole)
    let start = || {
        let mut stage = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
        let dir = l.rows()[l.row("mooki/block").unwrap()].content_out.clone().unwrap();
        let skins = disk.list(&dir.join("skins")).unwrap_or_default();
        let mesh = skins.iter().find_map(|e| disk.get(dir.join("skins").join(e.name.as_ref()?).join("mesh.glb")));
        let whole = disk.get(dir.join("plan.json")).is_some();
        (dir, mesh, whole)
    };
    disk.put(GLB, "one");
    let (first, mesh, whole) = start();
    assert_eq!((mesh.as_deref(), whole), (Some(&b"one"[..]), true));
    let made = disk.text(first.join("made.txt")).expect("the made files it uses");
    assert_eq!(made.lines().count(), 1, "the alias's alone: {made}");
    disk.put(GLB, "two");
    let (second, mesh, whole) = start();
    assert_ne!(first, second);
    assert_eq!((mesh.as_deref(), whole), (Some(&b"two"[..]), true));
    let old = disk.list(&first.join("skins")).unwrap().remove(0).name.unwrap();
    assert_eq!(disk.get(first.join("skins").join(old).join("mesh.glb")).as_deref(), Some(&b"one"[..]), "its own still");
    assert_eq!(disk.list(&first.with_file_name("made")).unwrap().len(), 1, "no mesh among the made files");
    assert!(disk.remove_file(Path::new(GLB)));
    let (gone, mesh, whole) = start();
    assert_eq!((mesh, whole), (None, false), "not taken as whole");
    assert_eq!(start().0, gone, "and tried again");
    disk.put(GLB, "two");
    let (back, mesh, whole) = start();
    assert_eq!((back, mesh.as_deref(), whole), (second, Some(&b"two"[..]), true));
}

/// The made files over the disk the game has: the system mods' over the store's over the system's. A second version of
/// a mod takes the file the first made.
#[test]
fn a_made_file_serves_the_next_version_over_the_games_own_disk() {
    const FROM: &str = "Model/Hero_Demo.Skeleton.bfres.zs";
    let mem = Arc::new(MemDisk::new());
    let store = crate::store_disk::StoreDisk::new(Arc::clone(&mem) as Arc<dyn Disk>, Path::new("/store"));
    let games = crate::system_disk::SystemDisk::new(Arc::new(store), Path::new("/g/system"), Vec::new());
    let games: Arc<dyn Disk> = Arc::new(games);
    let mut rom = boots_game(&mem);
    rom.game.insert(FROM.to_owned(), b"the game's skeleton".to_vec());
    let mut run = Declares { disk: Arc::clone(&mem), ran: Vec::new() };
    let mut start = |aliases: &[(&str, &str)]| {
        alias_mod(&mem, aliases);
        let mut stage = Services::for_tests(Arc::clone(&games));
        let mut l = Loader::new(LoaderConfig { disk: Arc::clone(&games), ..config(&mem, &[]) });
        l.scan();
        assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
        l.rows()[l.row("mooki/alias").unwrap()].content_out.clone().unwrap()
    };
    let first = start(&[(FROM, "Model/A.bfres.zs")]);
    let key = mem.text(first.join("made.txt")).expect("the made file is kept").trim().to_owned();
    mem.put(first.with_file_name("made").join(&key), "kept");
    let second = start(&[(FROM, "Model/A.bfres.zs"), (FROM, "Model/B.bfres.zs")]);
    assert_ne!(first, second);
    assert_eq!(mem.get(second.join("romfs/Model/A.bfres.zs")).as_deref(), Some(&b"kept"[..]), "the made file, linked");
}

/// A sound made for a mod is kept by the file it is made of and by the game's stream it takes its channels and loop from:
/// a game update that changes the stream makes it again, one saved while it was made is not kept for the next, and one
/// whose last write says nothing is known by its bytes.
#[test]
fn a_made_sound_is_kept_by_its_file_and_the_games_stream() {
    const STREAM: &str = "Sound/Resource/Stream/BGM_Field.bwav";
    let mem = Arc::new(MemDisk::new());
    let put = |version: &str| {
        let more = format!("sound {{\"replace\": \"BGM_Field\", \"file\": \"tune.wav\"}}\n{version}");
        content_mod(&mem, "mooki/tune", &more, "\"content.add\"");
        mem.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/tune\",\"granted\":[\"content.add\"]}]}");
    };
    let lately = std::cell::Cell::new(u64::MAX / 2);
    let start = |loops: Option<usize>, saved: Option<Vec<u8>>| {
        let mut rom = boots_game(&mem);
        rom.build = format!("{loops:?}");
        rom.game.insert(STREAM.to_owned(), content::assets::bwav::write(&vec![0i16; 2 * 4800], 2, loops).unwrap());
        rom.game.insert("Model/A.bfres.zs".to_owned(), b"a".to_vec());
        let saved = saved.map(|b| ("/p/mods/mooki/tune/tune.wav".into(), b));
        let at = lately.get();
        let fault = Arc::new(FaultDisk { mem: Arc::clone(&mem), saved, at, ..Default::default() });
        let disk = Arc::clone(&fault) as Arc<dyn Disk>;
        let mut stage = Services::for_tests(Arc::clone(&mem) as Arc<dyn Disk>);
        let mut run = Declares { disk: Arc::clone(&mem), ran: Vec::new() };
        let mut l = Loader::new(LoaderConfig { disk, ..config(&mem, &[]) });
        l.scan();
        assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
        let dir = l.rows()[l.row("mooki/tune").unwrap()].content_out.clone().unwrap();
        let sound = mem.get(dir.join("romfs").join(STREAM)).expect("the sound");
        if mem.get(dir.join("plan.json")).is_none() {
            // (another run's plan was there and is removed: gone on the disk too)
            let synced = fault.synced.lock().unwrap();
            assert!(synced.last().is_some_and(|(p, _, plan)| *p == dir && !plan), "{synced:?}");
        }
        (content::assets::bwav::stream(STREAM, &sound).unwrap().loops, sound, dir)
    };
    let alias = |to: &str| format!("alias {{\"from\": \"Model/A.bfres.zs\", \"to\": \"Model/{to}.bfres.zs\"}}");
    mem.put("/p/mods/mooki/tune/tune.wav", wav(24_000, 2400));
    put("");
    assert!(start(Some(0), None).0, "the game's stream loops");
    assert!(!start(None, None).0, "the game's stream loops no longer: made again, the mod the same");
    // (saved as it was read: what was made of the old one is not the new one's)
    mem.put("/p/mods/mooki/tune/tune.wav", wav(24_000, 1200));
    put(&alias("C"));
    let (_, old, dir) = start(None, Some(wav(24_000, 600)));
    assert!(mem.get(dir.join("made.txt")).is_some_and(|t| t.len() == 16), "the alias's alone");
    put(&alias("D"));
    let (_, new, _) = start(None, None);
    assert!(new.len() < old.len(), "made of the file as it was saved: {} and {} bytes", new.len(), old.len());
    // (unpacked by a program that gives every file the package's one time: the same size, other samples)
    lately.set(0);
    let first = start(None, None).1;
    let mut other = wav(24_000, 600);
    other.iter_mut().skip(44).for_each(|b| *b ^= 0x5a);
    mem.put("/p/mods/mooki/tune/tune.wav", other);
    let second = start(None, None).1;
    assert!(second != first, "made of the other file");
    // (saved as the folder's key was taken, and then put back: the folder is not taken as made of the first)
    let mut third = wav(24_000, 600);
    third.iter_mut().skip(44).for_each(|b| *b ^= 0x33);
    mem.put("/p/mods/mooki/tune/tune.wav", third.clone());
    let (_, saved, dir) = start(None, Some(wav(24_000, 600)));
    assert_eq!(saved, first, "made of the file as it was saved");
    assert!(mem.get(dir.join("plan.json")).is_none(), "its folder is not whole");
    mem.put("/p/mods/mooki/tune/tune.wav", third);
    let (_, again, same) = start(None, None);
    assert_eq!(same, dir, "the same folder");
    assert!(again != first && again != second, "made of the file as it is");
    assert!(mem.get(dir.join("plan.json")).is_some(), "and whole now");
}

/// A sound that could not be written (a full disk, a file held): its folder is not taken as whole, and the next start
/// makes it.
#[test]
fn a_sound_not_written_is_made_at_the_next_start() {
    const STREAM: &str = "Sound/Resource/Stream/BGM_Field.bwav";
    let mem = Arc::new(MemDisk::new());
    content_mod(&mem, "mooki/tune", "sound {\"replace\": \"BGM_Field\", \"file\": \"tune.wav\"}", "\"content.add\"");
    mem.put("/p/profile.json", "{\"mods\":[{\"id\":\"mooki/tune\",\"granted\":[\"content.add\"]}]}");
    mem.put("/p/mods/mooki/tune/tune.wav", wav(24_000, 2400));
    let mut rom = boots_game(&mem);
    rom.game.insert(STREAM.to_owned(), content::assets::bwav::write(&vec![0i16; 2 * 4800], 2, None).unwrap());
    let start = || {
        let mut stage = Services::for_tests(Arc::clone(&mem) as Arc<dyn Disk>);
        let mut run = Declares { disk: Arc::clone(&mem), ran: Vec::new() };
        let mut l = Loader::new(config(&mem, &[]));
        l.scan();
        assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
        let dir = l.rows()[l.row("mooki/tune").unwrap()].content_out.clone().unwrap();
        (mem.get(dir.join("romfs").join(STREAM)).is_some(), mem.get(dir.join("plan.json")).is_some())
    };
    *rom.refuse.lock().unwrap() = Some("BGM_Field.bwav".to_owned());
    assert_eq!(start(), (false, false), "not written: not whole");
    *rom.refuse.lock().unwrap() = None;
    assert_eq!(start(), (true, true), "made at the next start");
}

/// A folder another run is preparing (stamped as it starts, its plan not written yet) is not swept, though it sorts as
/// the oldest; one that run left half made and old is.
#[test]
fn a_folder_in_the_making_is_left_by_the_sweep() {
    let disk = Arc::new(MemDisk::new());
    let base = std::path::PathBuf::from("/g/modcache/content");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let hex = |n: u64| format!("{n:016x}");
    for n in 1..=4u64 {
        disk.put(base.join(hex(0xb0 + n)).join("plan.json"), "{}");
    }
    // (another run's, its images still being made: the stamp, some made files, no plan)
    let making = base.join(hex(0xa0));
    disk.put(making.join("used"), "");
    disk.put(making.join("romfs").join("Tex").join("a.bntx.zs"), "x");
    assert_eq!(l.sweep_content(), 0, "five old folders, one in the making: none removed");
    assert!(disk.get(making.join("romfs").join("Tex").join("a.bntx.zs")).is_some());
    // (a folder with neither: no run is making it)
    disk.put(base.join(hex(0xa1)).join("romfs").join("b"), "x");
    assert_eq!(l.sweep_content(), 1, "the one no run stamped");
    assert!(disk.get(base.join(hex(0xa1)).join("romfs").join("b")).is_none());
}

/// The content folder a start takes is stamped as in use when it is chosen: before anything else is written in it when
/// it is made, and again when it was made before (a run sweeping beside this one sees it in use, not old).
#[test]
fn a_content_folder_is_stamped_before_it_is_made_and_when_it_was_made_before() {
    const FROM: &str = "Model/Hero_Demo.Skeleton.bfres.zs";
    let mem = Arc::new(MemDisk::new());
    alias_mod(&mem, &[(FROM, "Model/A.bfres.zs")]);
    let mut rom = boots_game(&mem);
    rom.game.insert(FROM.to_owned(), b"the game's skeleton".to_vec());
    for again in [false, true] {
        let disk = Arc::new(FaultDisk { mem: Arc::clone(&mem), ..Default::default() });
        let mut stage = Services::for_tests(Arc::clone(&mem) as Arc<dyn Disk>);
        let mut run = Declares { disk: Arc::clone(&mem), ran: Vec::new() };
        let mut l = Loader::new(LoaderConfig { disk: Arc::clone(&disk) as Arc<dyn Disk>, ..config(&mem, &[]) });
        l.scan();
        assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
        let dir = l.rows()[l.row("mooki/alias").unwrap()].content_out.clone().unwrap();
        let written = disk.written.lock().unwrap();
        let mut inside = written.iter().filter(|p| p.starts_with(&dir));
        assert_eq!(inside.next(), Some(&dir.join("used")), "made before: {again}");
        if !again {
            assert_eq!(inside.next(), Some(&dir.join("made.txt")), "the made files it takes, for a sweep beside it");
        }
        assert_eq!(inside.next().is_none(), again, "made before: nothing else is written");
    }
}

/// Each folder of a stage's outputs is on the disk, with every file in it, before the plan that says they are whole.
#[test]
fn a_content_folders_names_are_on_the_disk_before_its_plan() {
    const FROM: &str = "Model/Hero_Demo.Skeleton.bfres.zs";
    let mem = Arc::new(MemDisk::new());
    alias_mod(&mem, &[(FROM, "Model/A.bfres.zs"), (FROM, "Tex/B.bfres.zs")]);
    let mut rom = boots_game(&mem);
    rom.game.insert(FROM.to_owned(), b"the game's skeleton".to_vec());
    let disk = Arc::new(FaultDisk { mem: Arc::clone(&mem), ..Default::default() });
    let mut stage = Services::for_tests(Arc::clone(&mem) as Arc<dyn Disk>);
    let mut run = Declares { disk: Arc::clone(&mem), ran: Vec::new() };
    let mut l = Loader::new(LoaderConfig { disk: Arc::clone(&disk) as Arc<dyn Disk>, ..config(&mem, &[]) });
    l.scan();
    assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
    let dir = l.rows()[l.row("mooki/alias").unwrap()].content_out.clone().unwrap();
    let synced = disk.synced.lock().unwrap();
    for (folder, file) in [("", "romfs"), ("romfs", "Tex"), ("romfs/Model", "A.bfres.zs"), ("romfs/Tex", "B.bfres.zs")]
    {
        let (_, there, plan) =
            synced.iter().find(|(p, ..)| *p == dir.join(folder)).unwrap_or_else(|| panic!("{folder}"));
        assert!(there.iter().any(|n| n == file), "{folder}: {there:?}");
        assert!(!plan, "{folder}: the plan is there already");
    }
    assert!(synced.iter().all(|(.., plan)| !plan), "none again once the plan is there");
    assert!(mem.get(dir.join("plan.json")).is_some());
}

/// A folder the sweep could not remove whole has no plan left, so a later start makes it again; one whose plan cannot be
/// removed is left as it was.
#[test]
fn a_folder_removed_in_part_is_not_taken_as_made() {
    let old = std::path::PathBuf::from("/g/modcache/content/00000000000000a0");
    // (in the order a folder is listed, before its plan, and after)
    for held in ["packs/a.txt", "romfs/b.bin", "plan.json"] {
        let mem = Arc::new(MemDisk::new());
        for f in ["packs/a.txt", "plan.json", "romfs/b.bin"] {
            mem.put(old.join(f), "x");
        }
        for n in 1..=4 {
            mem.put(old.with_file_name(format!("{:016x}", 0xb0 + n)).join("plan.json"), "{}");
        }
        let disk = Arc::new(FaultDisk { mem: Arc::clone(&mem), held: Some(old.join(held)), ..Default::default() });
        let mut l = Loader::new(LoaderConfig { disk: Arc::clone(&disk) as Arc<dyn Disk>, ..config(&mem, &[]) });
        l.scan();
        assert_eq!(l.sweep_content(), 0, "{held} is held: not removed whole");
        let left = ["packs/a.txt", "plan.json", "romfs/b.bin"].map(|f| mem.get(old.join(f)).is_some());
        if held == "plan.json" {
            assert_eq!(left, [true; 3], "its plan held: the folder is whole");
        } else {
            assert!(!left[1], "{held} held: its plan is gone");
            // (and gone on the disk before any other file goes)
            let synced = disk.synced.lock().unwrap();
            assert_eq!(*synced, [(old.clone(), vec!["packs".to_owned(), "romfs".to_owned()], false)]);
        }
    }
}

/// A folder another run chose, and stamped, while the sweep removed the ones before it was used lately: it stays.
#[test]
fn a_folder_chosen_while_the_sweep_runs_is_left() {
    let mem = Arc::new(MemDisk::new());
    let dir = |n: u64| std::path::PathBuf::from(format!("/g/modcache/content/{n:016x}"));
    for n in [0xa0, 0xa1, 0xb1, 0xb2, 0xb3, 0xb4] {
        mem.put(dir(n).join("plan.json"), "{}");
    }
    let disk = FaultDisk { mem: Arc::clone(&mem), chosen: Some(dir(0xa1)), ..Default::default() };
    let mut l = Loader::new(LoaderConfig { disk: Arc::new(disk), ..config(&mem, &[]) });
    l.scan();
    assert!(mem.get(dir(0xa1).join("used")).is_none(), "not chosen before the sweep");
    assert_eq!(l.sweep_content(), 1, "two are old, one of them chosen since");
    assert!(mem.get(dir(0xa0).join("plan.json")).is_none());
    assert!(mem.get(dir(0xa1).join("plan.json")).is_some());
}

/// A run refused the folder's lock marks it as the sweep takes its plan: the outputs it serves stay.
#[test]
fn a_folder_marked_as_the_sweep_takes_its_plan_keeps_its_outputs() {
    let mem = Arc::new(MemDisk::new());
    let dir = |n: u64| std::path::PathBuf::from(format!("/g/modcache/content/{n:016x}"));
    for n in [0xa0, 0xb1, 0xb2, 0xb3, 0xb4] {
        mem.put(dir(n).join("plan.json"), "{}");
        mem.put(dir(n).join("romfs/b.bin"), "b");
    }
    let disk = FaultDisk { mem: Arc::clone(&mem), marked: Some(dir(0xa0)), ..Default::default() };
    let mut l = Loader::new(LoaderConfig { disk: Arc::new(disk), ..config(&mem, &[]) });
    l.scan();
    assert_eq!(l.sweep_content(), 0, "the one that is old was chosen meanwhile");
    assert!(mem.get(dir(0xa0).join("romfs/b.bin")).is_some());
}

/// Another run's start that chooses a folder as the sweep looks at it has its lock, and the folder stays whole; one that
/// chooses it as the sweep removes it does not get the lock before it is gone.
#[test]
fn a_start_never_takes_a_folder_the_sweep_removes() {
    let dir = |n: u64| std::path::PathBuf::from(format!("/g/modcache/content/{n:016x}"));
    for at_removal in [false, true] {
        let mem = Arc::new(MemDisk::new());
        for n in [0xa0, 0xa1, 0xb1, 0xb2, 0xb3, 0xb4] {
            mem.put(dir(n).join("plan.json"), "{}");
        }
        let (folder, lock) = (dir(0xa1), super::stage::lock_path(&dir(0xa1)));
        let taker = Some(Taker { folder, lock, at_removal, held: std::sync::Mutex::default() });
        let disk = Arc::new(FaultDisk { mem: Arc::clone(&mem), taker, ..Default::default() });
        let mut l = Loader::new(LoaderConfig { disk: Arc::clone(&disk) as Arc<dyn Disk>, ..config(&mem, &[]) });
        l.scan();
        let swept = l.sweep_content();
        let taken = disk.taker.as_ref().unwrap().held.lock().unwrap().is_some();
        assert_eq!(taken, !at_removal, "chosen as it is removed: {at_removal}");
        assert_eq!(mem.get(dir(0xa1).join("plan.json")).is_some(), taken, "there for the one that took it alone");
        assert_eq!(swept, if taken { 1 } else { 2 });
    }
}

/// A run holds the folders it took until it ends, however old their stamps are; then a sweep may remove them.
#[test]
fn a_run_holds_the_content_folders_it_took_until_it_ends() {
    const FROM: &str = "Model/Hero_Demo.Skeleton.bfres.zs";
    let mem = Arc::new(MemDisk::new());
    alias_mod(&mem, &[(FROM, "Model/A.bfres.zs")]);
    let mut rom = boots_game(&mem);
    rom.game.insert(FROM.to_owned(), b"the game's skeleton".to_vec());
    let start = |disk: Arc<dyn Disk>| {
        let mut stage = Services::for_tests(Arc::clone(&mem) as Arc<dyn Disk>);
        let mut run = Declares { disk: Arc::clone(&mem), ran: Vec::new() };
        let mut l = Loader::new(LoaderConfig { disk, ..config(&mem, &[]) });
        l.scan();
        assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
        let dir = l.rows()[l.row("mooki/alias").unwrap()].content_out.clone().unwrap();
        (l, dir)
    };
    let (first, dir) = start(Arc::clone(&mem) as Arc<dyn Disk>);
    // (four newer ones by name: a memory disk's files have no time, so the stamp of the first is as an old one)
    for n in 0..4 {
        mem.put(dir.with_file_name(format!("{:016x}", u64::MAX - n)).join("plan.json"), "{}");
    }
    let mut other = Loader::new(config(&mem, &[]));
    other.scan();
    assert_eq!(other.sweep_content(), 0, "a run has it");
    assert!(mem.get(dir.join("plan.json")).is_some());
    drop(first);
    assert_eq!(other.sweep_content(), 1, "the run ended");
    assert!(mem.get(dir.join("plan.json")).is_none());
    // (a sweep that holds the lock as a start chooses the folder: waited for, then the folder is made and held)
    let lock = super::stage::lock_path(&dir);
    let sweeping = mem.file_lock(&lock, true);
    let (again, same) = std::thread::scope(|s| {
        s.spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            drop(sweeping);
        });
        start(Arc::clone(&mem) as Arc<dyn Disk>)
    });
    assert_eq!(same, dir);
    assert!(matches!(mem.file_lock(&lock, true), Locking::Busy), "held by the start that waited");
    drop(again);
    // (a disk with no locks: the start goes on, and a sweep removes nothing)
    mem.remove_file(&dir.join("plan.json"));
    let none = Arc::new(FaultDisk { mem: Arc::clone(&mem), no_locks: true, ..Default::default() });
    drop(start(Arc::clone(&none) as Arc<dyn Disk>));
    let mut other = Loader::new(LoaderConfig { disk: none, ..config(&mem, &[]) });
    other.scan();
    assert_eq!(other.sweep_content(), 0, "no lock to hold: none removed");
}

/// A start the disk refused the lock still uses its folder: a sweep that is given that lock later leaves it, also after
/// another run that had the lock has used the same folder.
#[test]
fn a_sweep_leaves_a_folder_whose_run_was_refused_its_lock() {
    const FROM: &str = "Model/Hero_Demo.Skeleton.bfres.zs";
    let mem = Arc::new(MemDisk::new());
    alias_mod(&mem, &[(FROM, "Model/A.bfres.zs")]);
    let mut rom = boots_game(&mem);
    rom.game.insert(FROM.to_owned(), b"the game's skeleton".to_vec());
    let start = |disk: Arc<dyn Disk>| {
        let mut stage = Services::for_tests(Arc::clone(&mem) as Arc<dyn Disk>);
        let mut run = Declares { disk: Arc::clone(&mem), ran: Vec::new() };
        let mut l = Loader::new(LoaderConfig { disk, ..config(&mem, &[]) });
        l.scan();
        assert_eq!(l.content_stage(&mut stage, &mut run, rom.stage()), 1);
        let dir = l.rows()[l.row("mooki/alias").unwrap()].content_out.clone().unwrap();
        (l, dir)
    };
    let refused = Arc::new(FaultDisk { mem: Arc::clone(&mem), no_locks: true, ..Default::default() });
    let (still_running, dir) = start(refused);
    for n in 0..4 {
        mem.put(dir.with_file_name(format!("{:016x}", u64::MAX - n)).join("plan.json"), "{}");
    }
    let sweep = || {
        let mut other = Loader::new(config(&mem, &[]));
        other.scan();
        other.sweep_content()
    };
    assert_eq!(sweep(), 0, "the sweep has the lock the run was refused");
    let (second, same) = start(Arc::clone(&mem) as Arc<dyn Disk>);
    assert_eq!(same, dir);
    drop(second);
    assert_eq!(sweep(), 0, "a run with the lock came and went: the first still serves the folder");
    assert!(mem.get(dir.join("plan.json")).is_some());
    drop(still_running);
}

/// A folder made or served in the last two days is not another run's to remove; one with no time known, or older, is.
#[test]
fn a_folder_used_lately_is_left_by_the_sweep() {
    let day = 24 * 3600 * 10_000_000u64;
    let now = 100 * day;
    assert!(super::stage::recently(now - day, now));
    assert!(super::stage::recently(now, now));
    assert!(!super::stage::recently(now - 3 * day, now));
    assert!(!super::stage::recently(0, now), "a time not known is no use to go by");
}

/// An evicted folder is removed whole: an alias may go 24 folders below `romfs`.
#[test]
fn an_evicted_folder_with_a_deep_alias_is_removed_whole() {
    let disk = Arc::new(MemDisk::new());
    let base = std::path::PathBuf::from("/g/modcache/content");
    let mut deep = base.join("00000000000000a0").join("romfs");
    for k in 0..24 {
        deep = deep.join(format!("d{k}"));
    }
    disk.put(deep.join("f.bin"), "x");
    disk.put(base.join("00000000000000a0").join("plan.json"), "{}");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    for n in 1..=4u64 {
        disk.put(base.join(format!("{:016x}", 0xb0 + n)).join("plan.json"), "{}");
    }
    assert_eq!(l.sweep_content(), 1);
    assert!(disk.get(deep.join("f.bin")).is_none());
    assert!(disk.get(base.join("00000000000000a0").join("plan.json")).is_none());
}

/// The settings page a mod mounts is told the Mods tab: under the tab's heading, or bare when its title is empty; none
/// while it has none mounted, or while the player has taken its permission back.
#[test]
fn the_mods_tab_is_told_of_a_mods_own_settings_page_while_it_may_show_one() {
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/a/on/mod.toml", script_mod("a/on", "") + "optionalPermissions = [\"ui.settings\"]\n");
    disk.put("/p/mods/a/on/main.js", "");
    disk.put("/p/profile.json", r#"{"v":1,"mods":[{"id":"a/on","on":true,"granted":["ui.settings"]}]}"#);
    let main = MainThread::for_tests();
    let (mut l, mut services) = started_on(&disk, config(&disk, &[]));
    let told = |l: &mut Loader, services: &mut Services| {
        let _ = l.tab().snapshot(true);
        // (a switch of the player's: made in one frame, the mod's in the next)
        for _ in 0..2 {
            l.frame(&main, services, &mut Scripts::default());
        }
        let snap = l.tab().snapshot(false);
        let row = snap.rows.iter().find(|r| r.id == "a/on").expect("its row");
        crate::services::mods_host::row_json(row)["page"]["settingsPage"].clone()
    };
    let id = crate::call::ModId::new("a/on");
    services.ui.borrow_mut().mods.insert(id.clone(), crate::services::ui::UiMod::default());
    let grants = game_ui::shadow::Grants { hud: false, window: false, settings: true, world: false, pause: false };
    let none = serde_json::Value::Null;
    for (batch, page) in [
        (r#"[["create",1,"Box",null]]"#, none.clone()),
        (r#"[["mount",1,"settings",null]]"#, "headed".into()),
        (r#"[["unmount",1]]"#, none.clone()),
        (r#"[["mount",1,"settings",{"title":""}]]"#, "bare".into()),
    ] {
        services.ui_commit_text(&id, grants, batch, &[], &mut |_| false).unwrap();
        assert_eq!(told(&mut l, &mut services), page, "{batch}");
    }
    for (on, page) in [(false, none), (true, "bare".into())] {
        l.tab().edit(Edit::Permission { id: "a/on".into(), name: "ui.settings".into(), on });
        assert_eq!(told(&mut l, &mut services), page, "its permission: {on}");
    }
}

/// #4048: a mod's page in the Mods tab has its own settings' label, help and choices in the menu's language, each looked
/// up in its `strings/` (a mod not started: read from its folder; one running: as its `t` reads them), else as written;
/// the game's own rows (Sound volume) as they are, worded by the Mods tab.
#[test]
fn a_pages_settings_are_in_the_menus_language_from_the_mods_strings() {
    use host_sys::settings_link::{LsRendererStatus, fake_set};
    let _one = crate::services::settings_host::FAKE_RENDERER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    host_sys::fake::reset();
    let mut st = LsRendererStatus::default();
    st.menu_lang[..2].copy_from_slice(b"fr");
    fake_set(None, Some(st));
    let disk = Arc::new(MemDisk::new());
    let settings = "\n[[settings]]\nid = \"speed\"\ntype = \"choice\"\nlabel = \"Speed\"\nhelp = \"How fast it goes.\"\n\
                    options = [\"Slow\", \"Fast\"]\n\n[[settings]]\nid = \"plain\"\ntype = \"toggle\"\nlabel = \"Plain\"\n";
    let fr = r#"{"Speed": "Vitesse", "How fast it goes.": "Sa vitesse.", "Fast": "Rapide", "Sound volume": "Non"}"#;
    for (id, perms) in [("a/on", "\"ui.settings\""), ("a/off", "\"audio\"")] {
        disk.put(format!("/p/mods/{id}/mod.toml"), format!("{}{settings}", script_mod(id, perms)));
        disk.put(format!("/p/mods/{id}/main.js"), "");
        disk.put(format!("/p/mods/{id}/strings/fr.json"), fr);
    }
    disk.put("/p/profile.json", r#"{"v":1,"mods":[{"id":"a/on","on":true},{"id":"a/off","on":false}]}"#);
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[l.row("a/on").unwrap()].state, State::Running);
    assert_eq!(l.rows()[l.row("a/off").unwrap()].state, State::Off);
    let _ = l.tab().snapshot(true);
    l.frame(&main, &mut services, &mut s);
    let snap = l.tab().snapshot(false);
    for (id, labels) in [("a/on", &["Vitesse", "Plain"][..]), ("a/off", &["Vitesse", "Plain", "Sound volume"][..])] {
        let page = snap.rows.iter().find(|r| r.id == id).and_then(|r| r.page.as_ref()).expect("its page");
        let shown: Vec<&str> = page.settings.iter().map(|r| r.spec.label.as_str()).collect();
        assert_eq!(shown, labels, "{id}: its labels in French, the game's row as it is");
        assert_eq!(page.settings[0].spec.help.as_deref(), Some("Sa vitesse."), "{id}");
        assert_eq!(page.settings[1].spec.help, None, "{id}");
        let crate::manifest::SettingType::Choice { options } = &page.settings[0].spec.kind else { panic!("{id}") };
        assert_eq!(options, &["Slow", "Rapide"], "{id}: a choice its strings lack as written");
        // (#4105 F11: no debug page mounted, so neither its line nor its key's row; a/on's key kept for play)
        assert!(!page.debug_page, "{id}: no debug page mounted");
        assert!(page.debug_key_shown().is_none(), "{id}: no Open debug page key row");
        let row = crate::services::mods_host::row_json(snap.rows.iter().find(|r| r.id == id).expect("its row"));
        assert!(row["page"]["debugKey"].is_null(), "{id}: {row}");
        assert_eq!(row["page"]["settingCount"], page.settings.len(), "{id}");
    }
    let on = snap.rows.iter().find(|r| r.id == "a/on").and_then(|r| r.page.as_ref()).expect("its page");
    assert!(on.debug_key.is_some(), "a/on asks for ui.settings: its key kept, for a page it mounts later");

    // (#4105 F10: a mod that is off updated on disk, its strings changed: the page reads them again)
    disk.put("/p/mods/a/off/strings/fr.json", r#"{"Speed": "Allure", "How fast it goes.": "Son allure."}"#);
    let _ = l.tab().snapshot(true);
    l.frame(&main, &mut services, &mut s);
    let snap = l.tab().snapshot(false);
    let page = snap.rows.iter().find(|r| r.id == "a/off").and_then(|r| r.page.as_ref()).expect("its page");
    assert_eq!(page.settings[0].spec.label, "Allure", "its new strings");
    assert_eq!(page.settings[0].spec.help.as_deref(), Some("Son allure."));
    let crate::manifest::SettingType::Choice { options } = &page.settings[0].spec.kind else { panic!("a choice") };
    assert_eq!(options, &["Slow", "Fast"], "a word its new strings lack: as written");
    fake_set(None, None);
}

/// A mod with no script (it only loads: no runtime, nothing started) declares no settings at its start, but choosing
/// a preset on its page in the Mods tab still fills in the rows it sets (`presetValues`), from its manifest: every row
/// stays editable, and Custom's own values come back. Switched off, its page fills in the same.
#[test]
fn a_mod_with_no_script_fills_in_the_rows_its_preset_sets() {
    let disk = Arc::new(MemDisk::new());
    disk.put(
        "/p/mods/a/rando/mod.toml",
        "id = \"a/rando\"\nname = \"R\"\nversion = \"1.0.0\"\n\n[[settings]]\nid = \"preset\"\ntype = \"choice\"\n\
         label = \"Preset\"\noptions = [\"Custom\", \"Beginner\"]\n\n[[settings]]\nid = \"count\"\ntype = \"choice\"\n\
         label = \"Count\"\noptions = [\"One\", \"Two\", \"Three\"]\n\
         presetValues = { setting = \"preset\", values = { Beginner = 2 } }\n",
    );
    disk.put("/p/profile.json", r#"{"v":1,"mods":[{"id":"a/rando","on":true}]}"#);
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    let frames = |l: &mut Loader, services: &mut Services, s: &mut Scripts| {
        for _ in 0..2 {
            l.frame(&main, services, s);
        }
    };
    frames(&mut l, &mut services, &mut s);
    assert_eq!(l.rows()[l.row("a/rando").unwrap()].state, State::Content, "it loads, nothing started");
    assert!(s.started.is_empty());
    let row = |l: &mut Loader, services: &mut Services, s: &mut Scripts, key: &str| {
        let _ = l.tab().snapshot(true);
        l.frame(&main, services, s);
        let snap = l.tab().snapshot(false);
        let page = snap.rows.iter().find(|r| r.id == "a/rando").and_then(|r| r.page.clone()).expect("its page");
        let row = page.settings.iter().find(|r| r.spec.id == key).cloned().expect("its row");
        (row.value, row.editable, row.preset_changed)
    };
    let set = |l: &mut Loader, services: &mut Services, s: &mut Scripts, key: &str, json: &str| {
        l.tab().edit(Edit::Setting { id: "a/rando".into(), key: key.into(), json: Some(json.into()) });
        frames(l, services, s);
    };
    // (Custom: the player's Two)
    set(&mut l, &mut services, &mut s, "count", "1");
    assert_eq!(row(&mut l, &mut services, &mut s, "count"), ("1".into(), true, false));
    // (Beginner: Three filled in, still editable; changed after, the preset's row says so)
    set(&mut l, &mut services, &mut s, "preset", "1");
    assert_eq!(row(&mut l, &mut services, &mut s, "count"), ("2".into(), true, false), "Beginner's Three");
    set(&mut l, &mut services, &mut s, "count", "0");
    assert_eq!(row(&mut l, &mut services, &mut s, "count").0, "0", "the player's change taken");
    assert!(row(&mut l, &mut services, &mut s, "preset").2, "Beginner (changed)");
    // (switched off, at the next start: Beginner again fills in, Custom brings Two back)
    l.tab().edit(Edit::Switch { id: "a/rando".into(), on: false });
    frames(&mut l, &mut services, &mut s);
    assert!(services.storage.get_mut().wait_written(5_000_000_000), "written before the next start reads it");
    drop((l, services));
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    frames(&mut l, &mut services, &mut s);
    assert_eq!(l.rows()[l.row("a/rando").unwrap()].state, State::Off, "off at the next start");
    set(&mut l, &mut services, &mut s, "preset", "1");
    assert_eq!(row(&mut l, &mut services, &mut s, "count"), ("2".into(), true, false), "off: Beginner fills in");
    set(&mut l, &mut services, &mut s, "preset", "0");
    assert_eq!(row(&mut l, &mut services, &mut s, "count"), ("1".into(), true, false), "Custom: the player's Two");
}

/// Two mods sharing `items.rewards` (their rewards took it shared) and `r/rando`, which declares it in its manifest,
/// listed off: the disk and the running loader, after the start's frames.
fn sharers_and_a_declarer(rando_on: bool) -> (Arc<MemDisk>, Services, Loader, Scripts) {
    sharers_and_a_declarer_of(rando_on, false)
}

/// The same, `r/rando` with files of its own the start serves when `files`: a script mod whose switch needs a restart
/// of the game (its row is not live).
fn sharers_and_a_declarer_of(rando_on: bool, files: bool) -> (Arc<MemDisk>, Services, Loader, Scripts) {
    let disk = Arc::new(MemDisk::new());
    if files {
        disk.put("/p/mods/r/rando/romfs/UI/x.bin", "x");
    }
    for id in ["a/chests", "b/prizes"] {
        disk.put(format!("/p/mods/{id}/mod.toml"), script_mod(id, ""));
        disk.put(format!("/p/mods/{id}/main.js"), "");
    }
    disk.put("/p/mods/r/rando/mod.toml", format!("{}claims = [\"items.rewards\"]\n", script_mod("r/rando", "")));
    disk.put("/p/mods/r/rando/main.js", "");
    disk.put(
        "/p/profile.json",
        format!(
            r#"{{"v":1,"mods":[{{"id":"a/chests","on":true}},{{"id":"b/prizes","on":true}},{{"id":"r/rando","on":{rando_on}}}]}}"#
        ),
    );
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts { fail: rando_on.then(|| "r/rando".to_owned()), ..Scripts::default() };
    for _ in 0..4 {
        l.frame(&main, &mut services, &mut s);
    }
    for id in ["a/chests", "b/prizes"] {
        let i = l.row(id).expect("its row");
        assert_eq!(l.rows()[i].state, State::Running, "{id}: {}", l.rows()[i].why);
    }
    (disk, services, l, s)
}

/// F1 of #3783: a mod that declares a shared claim (`items.rewards`, a randomizer) turned on in the Mods tab while
/// other running mods share that claim is kept off: not loaded, never started, its reason naming the claim and the
/// mods that share it, and the claim not declared for it (the sharers go on adding places). Once they stop it starts
/// by itself, the claim declared for it again (another mod's take refused naming it).
#[test]
fn a_declarer_turned_on_while_others_share_its_claim_is_kept_off_until_they_stop() {
    let main = MainThread::for_tests();
    let (_disk, mut services, mut l, mut s) = sharers_and_a_declarer(false);
    for id in ["a/chests", "b/prizes"] {
        services.claims.get_mut().take_shared(&main, id, "items.rewards").unwrap();
    }
    let r = l.row("r/rando").expect("its row");
    l.tab().edit(Edit::Switch { id: "r/rando".into(), on: true });
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[r].state, State::NotLoaded, "{}", l.rows()[r].why);
    let why = &l.rows()[r].why;
    assert!(why.contains("items.rewards") && why.contains("a/chests") && why.contains("b/prizes"), "{why}");
    assert!(!s.calls.iter().any(|c| c == "start r/rando"), "never started: {:?}", s.calls);
    assert_eq!(services.claims.borrow().declarer("items.rewards", "c/other"), None, "not declared for it");
    services.claims.get_mut().take_shared(&main, "a/chests", "items.rewards").expect("the sharers go on");
    // (the sharers stop: it starts, the claim its alone)
    for id in ["a/chests", "b/prizes"] {
        l.tab().edit(Edit::Switch { id: id.into(), on: false });
    }
    for _ in 0..4 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(services.claims.borrow().holders("items.rewards"), Vec::<&str>::new(), "given back as they stopped");
    assert_eq!(l.rows()[r].state, State::Running, "{}", l.rows()[r].why);
    let e = services.claims.get_mut().take_shared(&main, "c/other", "items.rewards").unwrap_err();
    assert_eq!(e.fields[1].as_deref(), Some("r/rando"), "declared for it again");
}

/// The same at a declarer's Start again (its start failed): kept off while other mods share the claim, and started
/// once they stop with its claim declared again (a stop undeclares it; before, a restarted declarer ran undeclared
/// and shared the claim it declares).
#[test]
fn a_declarer_started_again_while_others_share_its_claim_is_kept_off_and_declared_once_it_starts() {
    let main = MainThread::for_tests();
    let (_disk, mut services, mut l, mut s) = sharers_and_a_declarer(true);
    let r = l.row("r/rando").expect("its row");
    assert_eq!(l.rows()[r].state, State::Failed, "{}", l.rows()[r].why);
    services.claims.get_mut().take_shared(&main, "a/chests", "items.rewards").unwrap();
    s.fail = None;
    assert!(l.restart("r/rando"));
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[r].state, State::NotLoaded, "{}", l.rows()[r].why);
    assert!(l.rows()[r].why.contains("a/chests"), "{}", l.rows()[r].why);
    assert!(!s.calls.iter().any(|c| c == "start r/rando"), "never started: {:?}", s.calls);
    l.tab().edit(Edit::Switch { id: "a/chests".into(), on: false });
    for _ in 0..4 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[r].state, State::Running, "{}", l.rows()[r].why);
    let e = services.claims.get_mut().take_shared(&main, "b/prizes", "items.rewards").unwrap_err();
    assert_eq!(e.fields[1].as_deref(), Some("r/rando"), "declared for it again");
}

/// A declarer's Start again (its start failed) with no other mod holding its claim: it starts with the claim declared
/// for it again, so another mod's take is refused naming it (a stop undeclares its claims; before, it ran undeclared
/// and shared the claim it declares).
#[test]
fn a_declarer_started_again_declares_its_claim_again() {
    let main = MainThread::for_tests();
    let (_disk, mut services, mut l, mut s) = sharers_and_a_declarer(true);
    let r = l.row("r/rando").expect("its row");
    assert_eq!(l.rows()[r].state, State::Failed, "{}", l.rows()[r].why);
    s.fail = None;
    assert!(l.restart("r/rando"));
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[r].state, State::Running, "{}", l.rows()[r].why);
    let e = services.claims.get_mut().take_shared(&main, "a/chests", "items.rewards").unwrap_err();
    assert_eq!(e.fields[1].as_deref(), Some("r/rando"), "declared for it again");
}

/// F12 of #3783: a declarer whose switch needs a restart of the game (a script mod with files the start serves: no
/// switch pass starts its row), its start failed, started again while other mods share its claim: kept off as the
/// others are, and the Start again is kept for it, tried again when the claim is given back (the sharers remove
/// their last rule, or stop). Before, the Start again was used up: the row stayed not loaded for the session, and
/// its page offered no Start again.
#[test]
fn a_restart_kept_off_by_sharers_is_tried_again_for_a_mod_whose_switch_needs_a_restart() {
    let main = MainThread::for_tests();
    let (_disk, mut services, mut l, mut s) = sharers_and_a_declarer_of(true, true);
    let r = l.row("r/rando").expect("its row");
    assert!(!l.rows()[r].live, "its files are the start's: its switch needs a restart of the game");
    assert_eq!(l.rows()[r].state, State::Failed, "{}", l.rows()[r].why);
    for id in ["a/chests", "b/prizes"] {
        services.claims.get_mut().take_shared(&main, id, "items.rewards").unwrap();
    }
    s.fail = None;
    assert!(l.restart("r/rando"));
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[r].state, State::NotLoaded, "{}", l.rows()[r].why);
    let why = l.rows()[r].why.clone();
    assert!(why.contains("items.rewards") && why.contains("a/chests") && why.contains("b/prizes"), "{why}");
    assert!(!s.calls.iter().any(|c| c == "start r/rando"), "never started: {:?}", s.calls);
    // (one of the two gives it back: the other still shares it, the row waits on)
    services.claims.get_mut().release(&main, "a/chests", "items.rewards");
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[r].state, State::NotLoaded, "{}", l.rows()[r].why);
    assert!(!s.calls.iter().any(|c| c == "start r/rando"), "never started: {:?}", s.calls);
    // (the last gives it back, still running: the Start again kept for it is done now, the claim its alone)
    services.claims.get_mut().release(&main, "b/prizes", "items.rewards");
    for _ in 0..4 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[r].state, State::Running, "{}", l.rows()[r].why);
    assert_eq!(s.calls.iter().filter(|c| *c == "start r/rando").count(), 1, "started, once: {:?}", s.calls);
    let e = services.claims.get_mut().take_shared(&main, "a/chests", "items.rewards").unwrap_err();
    assert_eq!(e.fields[1].as_deref(), Some("r/rando"), "declared for it again");
}

/// The same when the sharers stop (the claim is free as the last of them goes), and a Start again the player takes
/// back by switching the mod off (off at the next start) is not done behind them.
#[test]
fn a_restart_kept_off_by_sharers_is_done_when_they_stop_and_dropped_when_the_mod_is_switched_off() {
    let main = MainThread::for_tests();
    let (_disk, mut services, mut l, mut s) = sharers_and_a_declarer_of(true, true);
    let r = l.row("r/rando").expect("its row");
    services.claims.get_mut().take_shared(&main, "a/chests", "items.rewards").unwrap();
    s.fail = None;
    assert!(l.restart("r/rando"));
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[r].state, State::NotLoaded, "{}", l.rows()[r].why);
    l.tab().edit(Edit::Switch { id: "a/chests".into(), on: false });
    for _ in 0..4 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[r].state, State::Running, "{}", l.rows()[r].why);
    let e = services.claims.get_mut().take_shared(&main, "b/prizes", "items.rewards").unwrap_err();
    assert_eq!(e.fields[1].as_deref(), Some("r/rando"), "declared for it again");

    // (switched off while it waits: the claim given back starts nothing)
    let (_disk, mut services, mut l, mut s) = sharers_and_a_declarer_of(true, true);
    let r = l.row("r/rando").expect("its row");
    services.claims.get_mut().take_shared(&main, "a/chests", "items.rewards").unwrap();
    s.fail = None;
    assert!(l.restart("r/rando"));
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[r].state, State::NotLoaded, "{}", l.rows()[r].why);
    l.tab().edit(Edit::Switch { id: "r/rando".into(), on: false });
    l.frame(&main, &mut services, &mut s);
    services.claims.get_mut().release(&main, "a/chests", "items.rewards");
    for _ in 0..4 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_ne!(l.rows()[r].state, State::Running, "{}", l.rows()[r].why);
    assert!(!s.calls.iter().any(|c| c == "start r/rando"), "never started: {:?}", s.calls);
}

/// F12 of #3783 (review 7556): a Start again asked of a mod already switched off for the next game start (its switch
/// needs a restart of the game, so it is still this session's mod, and a Start again with no sharer starts it now) and
/// kept off by the mods that share its claim is done once they give it back, as it would have been at once: it is not
/// left waiting behind a switch that only says what the next start loads. It stays off for that start.
#[test]
fn a_restart_kept_off_by_sharers_is_done_for_a_mod_already_switched_off_for_the_next_start() {
    let main = MainThread::for_tests();
    // (no sharer: a Start again of a mod switched off for the next start starts it in this session)
    let (_disk, mut services, mut l, mut s) = sharers_and_a_declarer_of(true, true);
    let r = l.row("r/rando").expect("its row");
    l.tab().edit(Edit::Switch { id: "r/rando".into(), on: false });
    l.frame(&main, &mut services, &mut s);
    assert!(!l.rows()[r].live && !l.rows()[r].enabled, "switched off for the next start");
    s.fail = None;
    assert!(l.restart("r/rando"));
    for _ in 0..4 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[r].state, State::Running, "with no sharer: {}", l.rows()[r].why);

    // (the same, kept off by a sharer: done when the claim is given back)
    let (_disk, mut services, mut l, mut s) = sharers_and_a_declarer_of(true, true);
    let r = l.row("r/rando").expect("its row");
    l.tab().edit(Edit::Switch { id: "r/rando".into(), on: false });
    l.frame(&main, &mut services, &mut s);
    services.claims.get_mut().take_shared(&main, "a/chests", "items.rewards").unwrap();
    s.fail = None;
    assert!(l.restart("r/rando"));
    for _ in 0..3 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[r].state, State::NotLoaded, "{}", l.rows()[r].why);
    assert!(l.rows()[r].why.contains("a/chests"), "{}", l.rows()[r].why);
    services.claims.get_mut().release(&main, "a/chests", "items.rewards");
    for _ in 0..4 {
        l.frame(&main, &mut services, &mut s);
    }
    assert_eq!(l.rows()[r].state, State::Running, "kept off, then given the claim back: {}", l.rows()[r].why);
    assert_eq!(s.calls.iter().filter(|c| *c == "start r/rando").count(), 1, "started, once: {:?}", s.calls);
    let e = services.claims.get_mut().take_shared(&main, "b/prizes", "items.rewards").unwrap_err();
    assert_eq!(e.fields[1].as_deref(), Some("r/rando"), "declared for it again");
    assert!(!l.rows()[r].enabled, "still off for the next start");
}

/// `hasMod`: the services are told, at the content stage, which mods load: a mod switched on that the resolver
/// chose, not one switched off, not one no folder has; and a mod's kept content plan is not the one it kept while a
/// mod it names loaded (its key takes the dependencies that load).
#[test]
fn the_services_know_which_mods_load_from_the_content_stage() {
    let disk = Arc::new(MemDisk::new());
    let plain =
        |id: &str, more: &str| format!("id = \"{id}\"\nname = \"M\"\nversion = \"1.0.0\"\napi = \"0.3\"\n{more}");
    disk.put("/p/mods/a/on/mod.toml", plain("a/on", "dependencies = [\"? a/off\", \"? a/none\"]\n"));
    disk.put("/p/mods/a/off/mod.toml", plain("a/off", ""));
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/on\"},{\"id\":\"a/off\",\"on\":false}]}");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    let services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    assert!(!services.loads_mod("a/on"), "nothing told yet");
    l.tell_loading(&services);
    assert!(services.loads_mod("a/on"), "on, and chosen");
    assert!(!services.loads_mod("a/off"), "switched off");
    assert!(!services.loads_mod("a/none"), "no mod of that id");
    // (the part of a content plan's key `hasMod` adds, [`Loader::loads_key`]: the plan's key takes it in)
    let without = l.loads_key(0);
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/on\"},{\"id\":\"a/off\"}]}");
    let mut l = Loader::new(config(&disk, &[]));
    l.scan();
    l.tell_loading(&services);
    assert!(services.loads_mod("a/off"), "switched on now");
    let with = l.loads_key(0);
    assert_ne!(without, with, "the plan kept without a/off is not the plan with it");
}

/// `hasMod` takes any id, not only a mod's dependencies (the campaign systems ask for their siblings by id): the plan
/// a content module made while a mod it does not name loaded is not the plan without that mod.
#[test]
fn a_kept_plan_follows_every_mod_hasmod_can_ask_not_only_dependencies() {
    let disk = Arc::new(MemDisk::new());
    let plain = |id: &str| format!("id = \"{id}\"\nname = \"M\"\nversion = \"1.0.0\"\napi = \"0.3\"\n");
    disk.put("/p/mods/a/on/mod.toml", plain("a/on"));
    disk.put("/p/mods/a/other/mod.toml", plain("a/other"));
    let key = |profile: &str| {
        disk.put("/p/profile.json", profile);
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        let services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        l.tell_loading(&services);
        (services.loads_mod("a/other"), l.loads_key(0))
    };
    let (off, without) = key("{\"mods\":[{\"id\":\"a/on\"},{\"id\":\"a/other\",\"on\":false}]}");
    let (on, with) = key("{\"mods\":[{\"id\":\"a/on\"},{\"id\":\"a/other\"}]}");
    assert!(!off && on, "hasMod(\"a/other\") answers false, then true");
    assert_ne!(without, with, "the plan kept while a/other was off is not the plan with it on");
}

/// A content module run again by hot reload is told the same mods as at the start (its services are new ones), so
/// the plan it keeps is the one the next start takes.
#[test]
fn a_reloaded_content_module_has_the_same_answer_of_hasmod_as_at_the_start() {
    let disk = Arc::new(MemDisk::new());
    let module = "has_mod \"a/other\"\nitem {\"id\": \"boots\", \"from\": \"Item_Boots_Iron\"}";
    content_mod(&disk, "me/b", module, "\"content.add\"");
    disk.put("/p/mods/a/other/mod.toml", "id = \"a/other\"\nname = \"M\"\nversion = \"1.0.0\"\napi = \"0.3\"\n");
    disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/other\"},{\"id\":\"me/b\",\"granted\":[\"content.add\"]}]}");
    let rom = boots_game(&disk);
    let fresh = || Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut run = Declares { disk: Arc::clone(&disk), ran: Vec::new() };
    let mut l = Loader::new(config(&disk, &[]));
    assert_eq!(l.content_stage(&mut fresh(), &mut run, rom.stage()), 1);
    assert_eq!(run.ran, ["me/b", "has a/other true"]);
    run.ran.clear();
    disk.put("/p/mods/me/b/content.js", format!("{module}\n"));
    assert!(l.content_stage_one(&mut fresh(), &mut run, rom.stage(), "me/b"));
    assert_eq!(run.ran, ["me/b", "has a/other true"], "reloaded while the game runs");
    run.ran.clear();
    let mut next = Loader::new(config(&disk, &[]));
    assert_eq!(next.content_stage(&mut fresh(), &mut run, rom.stage()), 1);
    assert!(run.ran.is_empty(), "the next start takes the reload's plan: {:?}", run.ran);
}

fn stored_campaign() -> &'static PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| scratch("stamp-stored-campaign"))
}

fn stored_campaign_switch(name: &str) -> Option<String> {
    (name == crate::store_disk::SWITCH).then(|| stored_campaign().join("store").to_string_lossy().into_owned())
}

/// #3893 review 8775 F45: a campaign from the store brings its inline submods' code as a folder's does. The game and
/// the builder name a submod's copy alike in the trust file, so the player's yes counts for both; both stamps hold it;
/// and the build gets its ExeFS patches in a folder it can read. The player's own pin of an id the campaign holds
/// inline too is theirs again while the campaign is off.
#[test]
fn a_stored_campaigns_inline_code_is_accepted_stamped_and_built() {
    let d = stored_campaign().clone();
    let store = d.join("store");
    let put = |rel: &str, bytes: &[u8]| {
        let p = d.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    };
    let input = |p: &str, b: &[u8]| mod_store::Input { path: p.into(), data: mod_store::Data::Bytes(b.to_vec()) };
    let keep = |id: &str, files: Vec<mod_store::Input>| {
        let meta = mod_store::Meta {
            id: id.into(),
            version: "1.0.0".into(),
            source: mod_store::Source { url: "https://example.invalid/r.json".into(), ..Default::default() },
            expected: None,
        };
        mod_store::Store::at(&store).put(&meta, files, std::time::SystemTime::UNIX_EPOCH).unwrap().hash
    };
    let code = |id: &str| format!("id = \"{id}\"\nname = \"N\"\nversion = \"1.0.0\"\npermissions = [\"exefs\"]\n");
    let tale = keep(
        "me/tale",
        vec![
            input("mod.toml", b"id = \"me/tale\"\nname = \"T\"\nversion = \"1.0.0\"\n[campaign]\ntitle = \"T\"\n"),
            input("mods/fps/mod.toml", code("a/fps").as_bytes()),
            input("mods/fps/exefs/S0.ips", b"PATCHtale"),
        ],
    );
    let own = keep("a/fps", vec![input("mod.toml", code("a/fps").as_bytes()), input("exefs/S0.ips", b"PATCHown")]);
    let from = code_mods::from_source("a/fps", "https://example.invalid/r.json");
    for (on, patch, campaign) in [(true, &b"PATCHtale"[..], Some("me/tale")), (false, b"PATCHown", None)] {
        put(
            "profile.json",
            format!(
                r#"{{"v":1,"mods":[{{"id":"me/tale","version":"1.0.0","hash":"{tale}","on":{on}}},
                    {{"id":"a/fps","version":"1.0.0","hash":"{own}","on":true}}]}}"#
            )
            .as_bytes(),
        );
        let hash = code_hash(&[("exefs/S0.ips".to_owned(), patch.to_vec())]);
        put("trust.json", format!(r#"{{"mods":[{{"id":"a/fps","from":"{from}","accepted":"{hash}"}}]}}"#).as_bytes());
        let mut l = Loader::new(LoaderConfig {
            disk: Arc::new(crate::store_disk::StoreDisk::new(Arc::new(crate::disk::OsDisk), &store)),
            game_dir: d.clone(),
            profile: Some(d.clone()),
            cache_dir: d.join("modcache"),
            switch: stored_campaign_switch,
            ..config(&Arc::new(MemDisk::new()), &[])
        });
        l.scan();
        assert_eq!(l.campaign(), on.then_some("me/tale"));
        assert_eq!(l.from_of("a/fps"), Some(from.as_str()), "the game's name of the copy, the campaign on: {on}");
        assert_eq!(l.rows()[l.row("a/fps").unwrap()].inline_of.as_deref(), campaign);
        let game = l.mods_stamp();
        assert_eq!(game.mods.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a/fps"], "{game:?}");
        assert_eq!(game, game_files::code_mods::current_stamp(&d, Some(&d), Some(&store)), "the campaign on: {on}");
        let mut said = Vec::new();
        let built = game_files::code_mods::exefs_mods(Some(&d), Some(&store), &mut |s| said.push(s));
        let [(id, dir, true)] = built.as_slice() else { panic!("one mod's patches taken: {built:?} {said:?}") };
        assert_eq!(id, "a/fps");
        assert_eq!(std::fs::read(dir.join("exefs/S0.ips")).unwrap(), patch, "the copy's own, the campaign on: {on}");
        assert!(code_mods::has_manifest(dir));
    }
    std::fs::remove_dir_all(&d).unwrap();
}

/// One campaign a run, the builder's choice and the game's the same: the first one on in the list. When it can't load, by
/// a mod it lacks or its code not accepted yet, its row says why and the next one stays off for it, so the game never
/// plays a campaign it was not built for.
#[test]
fn no_other_campaign_takes_the_place_of_the_first_one_on() {
    let tale = "id = \"b/tale\"\nname = \"Tale\"\nversion = \"1.0.0\"\napi = \"0.3\"\n[campaign]\ntitle = \"Tale\"\n";
    let lacks = "id = \"a/first\"\nname = \"First\"\nversion = \"1.0.0\"\napi = \"0.3\"\ndependencies = [\"a/missing\"]\n\
                 [campaign]\ntitle = \"First\"\n";
    let held = format!("{}[campaign]\ntitle = \"First\"\n", script_mod("a/first", "\"hooks.unsafe\""));
    for (first, sites) in [(lacks, false), (held.as_str(), true)] {
        let disk = Arc::new(MemDisk::new());
        disk.put("/p/mods/a/first/mod.toml", first);
        disk.put("/p/mods/a/first/main.js", "");
        if sites {
            disk.put("/p/mods/a/first/sites.toml", "format = 1\n");
        }
        disk.put("/p/mods/b/tale/mod.toml", tale);
        disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/first\"},{\"id\":\"b/tale\"}]}");
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        assert_eq!(l.campaign(), None, "none is played");
        let row = |id: &str| &l.rows()[l.row(id).unwrap()];
        assert!(!l.loads("a/first") && !row("a/first").why.is_empty(), "the first says why");
        assert_eq!(row("b/tale").reason, Some(OffReason::Campaign), "{}", row("b/tale").why);
        assert!(row("b/tale").why.contains("a/first"), "it names the first: {}", row("b/tale").why);
        disk.put("/p/profile.json", "{\"mods\":[{\"id\":\"a/first\",\"on\":false},{\"id\":\"b/tale\"}]}");
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        assert_eq!(l.campaign(), Some("b/tale"), "the first switched off: the next");
    }
}

/// #3893 review 8775: whose code an inline submod's row speaks of. With two campaigns that hold one id the row is the
/// played one's copy before its code is looked at, so the player's yes and the build are asked of that copy. With
/// neither played the submod is off with them: it asks for no build, its patches stay switched off, and the builder's
/// stamp is the game's.
#[test]
fn an_inline_submods_code_is_its_played_campaigns_copy_and_off_with_none_played() {
    let d = scratch("inline-code-played");
    let put = |rel: &str, text: &str| {
        let p = d.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    };
    for c in ["one", "two"] {
        put(
            &format!("mods/a/{c}/mod.toml"),
            &format!("id = \"a/{c}\"\nname = \"N\"\nversion = \"1.0.0\"\napi = \"0.3\"\n[campaign]\ntitle = \"T\"\n"),
        );
        put(
            &format!("mods/a/{c}/mods/x/mod.toml"),
            "id = \"a/x\"\nname = \"X\"\nversion = \"1.0.0\"\napi = \"0.3\"\npermissions = [\"exefs\"]\n",
        );
        put(&format!("mods/a/{c}/mods/x/exefs/S0.ips"), &format!("PATCH{c}"));
    }
    let scan = || {
        let mut l = Loader::new(LoaderConfig {
            disk: Arc::new(crate::disk::OsDisk),
            game_dir: d.clone(),
            profile: Some(d.clone()),
            cache_dir: d.join("modcache"),
            ..config(&Arc::new(MemDisk::new()), &[])
        });
        l.scan();
        l
    };
    for (played, copy) in [(Some("two"), "two"), (Some("one"), "one"), (None, "one")] {
        let on = |c: &str| played == Some(c);
        put(
            "profile.json",
            &format!(r#"{{"v":1,"mods":[{{"id":"a/one","on":{}}},{{"id":"a/two","on":{}}}]}}"#, on("one"), on("two")),
        );
        let _ = std::fs::remove_file(d.join("trust.json"));
        let from = scan().from_of("a/x").expect("bound to its copy").to_owned();
        let patch = format!("PATCH{copy}");
        let hash = code_hash(&[("exefs/S0.ips".to_owned(), patch.clone().into_bytes())]);
        put("trust.json", &format!(r#"{{"mods":[{{"id":"a/x","from":"{from}","accepted":"{hash}"}}]}}"#));
        for in_build in [false, true] {
            let fnv = fnv32(patch.as_bytes());
            put(
                "exefs_patches.txt",
                &if in_build { format!("a/x\tS0.ips\t{fnv:08x}\tdata\t\n") } else { String::new() },
            );
            put("exefs_switch.txt", if in_build { "switch\t0\ta/x\n" } else { "" });
            let l = scan();
            let row = &l.rows()[l.row("a/x").unwrap()];
            let case = format!("{played:?} played, in the build: {in_build}: {}", row.why);
            assert_eq!(l.campaign().map(|c| &c[2..]), played, "{case}");
            assert_eq!(row.path, d.join(format!("mods/a/{copy}/mods/x")), "{case}");
            assert_eq!((row.code_hash.as_ref(), row.asks), (Some(&hash), false), "{case}");
            let waits = played.is_some() && !in_build;
            assert_eq!(l.rebuild_needed(), if waits { vec!["a/x"] } else { vec![] }, "{case}");
            assert_eq!(row.held.is_some(), waits, "{case}");
            assert_eq!(l.switch_on("a/x"), played.is_some() && in_build, "{case}");
            assert_eq!(l.mods_stamp(), game_files::code_mods::current_stamp(&d, Some(&d), None), "{case}");
        }
    }
    std::fs::remove_dir_all(&d).unwrap();
}

/// HumanBean's review 8850: the played campaign's own copy of an id takes nothing of the list's entry of that id, which
/// is another copy's, set aside: not its switch, its pin or its `order`. In a pack it is on with its story, the entry
/// off, pinned to the other's version or not there; in the player's own profile the list switches it, on with no entry.
/// The builder takes it the same way, and the entry stays as the player left it.
#[test]
fn the_played_campaigns_own_copy_takes_nothing_of_another_copys_entry() {
    let root = scratch("own-copy-entry");
    for in_pack in [true, false] {
        let d = root.join(if in_pack { "modpacks/local.tale" } else { "own" });
        let put = |rel: &str, text: &str| {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        let mod_toml = |id: &str, version: &str, more: &str| {
            format!("id = \"{id}\"\nname = \"N\"\nversion = \"{version}\"\napi = \"0.3\"\n{more}")
        };
        if in_pack {
            put("modpack.json", "{}");
        }
        let story = "dependencies = [\"a/x\"]\n[campaign]\ntitle = \"T\"\n";
        put("mods/a/tale/mod.toml", &mod_toml("a/tale", "1.0.0", story));
        let once = "permissions = [\"exefs\"]\nclaims = [\"camera\"]\n";
        put("mods/a/tale/mods/x/mod.toml", &mod_toml("a/x", "2.0.0", once));
        put("mods/a/tale/mods/x/exefs/S0.ips", "PATCHown");
        put("mods/a/x/mod.toml", &mod_toml("a/x", "1.0.0", "order = \"last\"\npermissions = [\"exefs\"]\n"));
        put("mods/a/x/exefs/S0.ips", "PATCHtheirs");
        put("mods/a/z/mod.toml", &mod_toml("a/z", "1.0.0", ""));
        put("exefs_patches.txt", &format!("a/x\tS0.ips\t{:08x}\tdata\t\n", fnv32(b"PATCHown")));
        put("exefs_switch.txt", "switch\t0\ta/x\n");
        let own = d.join("mods/a/tale/mods/x");
        let scan = || {
            let mut l = Loader::new(LoaderConfig {
                disk: Arc::new(crate::disk::OsDisk),
                game_dir: d.clone(),
                profile: Some(d.clone()),
                cache_dir: d.join("modcache"),
                ..config(&Arc::new(MemDisk::new()), &[])
            });
            l.scan();
            l
        };
        for (entry, switch) in [
            (r#"{"id":"a/x","on":false},"#, Some(false)),
            (r#"{"id":"a/x","on":false,"version":"1.0.0"},"#, Some(false)),
            (r#"{"id":"a/x","on":true,"version":"1.0.0"},"#, Some(true)),
            // (this copy's own switch, beside theirs)
            (r#"{"id":"a/x","on":true},{"id":"a/tale~a/x","brought":"a/tale","on":false},"#, Some(true)),
            // (the switch of another campaign's mod of that id, answered while that one was played)
            (r#"{"id":"a/x","brought":"b/old","on":false},"#, None),
            ("", None),
        ] {
            put(
                "profile.json",
                &format!(r#"{{"v":1,"mods":[{{"id":"a/tale","on":true}},{entry}{{"id":"a/z","on":true}}]}}"#),
            );
            let from = scan().from_of("a/x").expect("bound to its copy").to_owned();
            let hash = code_hash(&[("exefs/S0.ips".to_owned(), b"PATCHown".to_vec())]);
            put("trust.json", &format!(r#"{{"mods":[{{"id":"a/x","from":"{from}","accepted":"{hash}"}}]}}"#));
            let mut l = scan();
            let on = in_pack || !entry.contains("a/tale~");
            let at = |id: &str| l.row(id).unwrap();
            let row = &l.rows()[at("a/x")];
            let case = format!("in a pack: {in_pack}, the entry {entry:?}: {} {}", row.why, l.rows()[at("a/tale")].why);
            assert_eq!((&row.path, row.enabled), (&own, on), "{case}");
            assert_eq!((l.loads("a/x"), l.campaign()), (on, on.then_some("a/tale")), "{case}");
            assert_eq!(l.switch_on("a/x"), on, "its patches: {case}");
            assert!(!row.loads_last && (switch.is_none() || at("a/x") < at("a/z")), "its own order: {case}");
            assert_eq!(l.mods_stamp(), game_files::code_mods::current_stamp(&d, Some(&d), None), "{case}");
            // (its switch in the stamp: with no switch table yet, a build takes only the patches of a mod that is on)
            std::fs::remove_file(d.join("exefs_switch.txt")).unwrap();
            let stamp = l.mods_stamp();
            assert_eq!(stamp, game_files::code_mods::current_stamp(&d, Some(&d), None), "no switch table: {case}");
            assert_eq!(stamp.mods.iter().any(|m| m.id == "a/x"), on, "no switch table: {case}");
            put("exefs_switch.txt", "switch\t0\ta/x\n");
            let built = game_files::code_mods::exefs_mods(Some(&d), None, &mut |_| {});
            assert_eq!(built, [("a/x".to_owned(), own.clone(), on)], "the builder: {case}");
            if !in_pack || entry.contains("brought") {
                continue;
            }
            // (written again, then read again as a launcher's change is: the other copy's switch as it was, this one on)
            assert!(l.write_state(), "{case}");
            let now = list::ModsList::parse(&std::fs::read(d.join("profile.json")).unwrap()).unwrap();
            // (theirs the list does not name yet is the builder's to write down)
            let e = now.entry("a/x").map(|e| (e.enabled, e.raw(list::COPIED).is_some()));
            assert_eq!(e, switch.map(|on| (on, false)), "{case}");
            assert_eq!(l.list_switches(&now), (Vec::new(), Vec::new()), "{case}");
            l.profile_changed(&mut Services::for_tests(Arc::new(MemDisk::new())));
            assert!(l.rows()[l.row("a/x").unwrap()].enabled, "{case}");
        }
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// With two versions of a campaign's package installed, a submod's row has the chosen version's code from the start: an
/// older one's hash would ask for a build the builder never makes.
#[test]
fn a_submods_code_is_the_chosen_package_versions() {
    let disk = Arc::new(MemDisk::new());
    let leak = |t: String| -> &'static str { Box::leak(t.into_boxed_str()) };
    let x = "id = \"a/x\"\nname = \"X\"\nversion = \"1.0.0\"\napi = \"0.3\"\npermissions = [\"hooks.observe\"]\n";
    let sites =
        |v: &str| format!("format = 1\n# {v}\n[[site]]\nsite = \"items.pouchAdd\"\nname = \"x\"\ndoc = \"d\"\n");
    let mut files = Vec::new();
    for v in ["1.0.0", "1.1.0"] {
        let path = format!("/p/mods/tale-{v}.lsmod");
        disk.put(path.as_str(), "(a package)");
        let tale =
            format!("id = \"a/tale\"\nname = \"T\"\nversion = \"{v}\"\napi = \"0.3\"\n[campaign]\ntitle = \"T\"\n");
        files.push((
            PathBuf::from(path),
            vec![("mod.toml", leak(tale)), ("mods/x/mod.toml", x), ("mods/x/sites.toml", leak(sites(v)))],
        ));
    }
    let packages = Arc::new(MemPackages { disk: Arc::clone(&disk), files });
    for (entry, v) in [("", "1.1.0"), (",\"version\":\"1.0.0\"", "1.0.0")] {
        disk.put("/p/profile.json", format!("{{\"mods\":[{{\"id\":\"a/tale\"{entry}}}]}}"));
        let mut cfg = config(&disk, &[]);
        cfg.packages = Arc::clone(&packages) as Arc<dyn package::Packages>;
        let mut l = Loader::new(cfg);
        l.scan();
        assert_eq!(l.campaign(), Some("a/tale"));
        let want = code_hash(&[("sites.toml".to_owned(), sites(v).into_bytes())]);
        assert_eq!(l.rows()[l.row("a/x").unwrap()].code_hash, Some(want), "{v}");
    }
}

/// #3893 review 8833 F48, F49: the builder and the game read one set of mods alike. Two versions of a campaign's
/// package, each one that loads first, one that asks to load last or no campaign at all, another campaign on beside it,
/// each version pinned, none, or one that is not there: the campaign played, the copy of it and of the submod both
/// campaigns hold, and their code are the same in both.
#[test]
fn the_builder_and_the_game_take_the_same_campaign_and_code_of_any_two_versions() {
    let d = scratch("versions-orders");
    let sites = |of: &str| format!("format = 1\n# {of}\n");
    let package = |name: &str, id: &str, v: &str, kind: &str| {
        let more = match kind {
            "first" => "[campaign]\ntitle = \"T\"\n",
            "last" => "order = \"last\"\n[campaign]\ntitle = \"T\"\n",
            _ => "",
        };
        let text = script_mod(id, "\"hooks.unsafe\"").replace("version = \"1.0.0\"", &format!("version = \"{v}\""));
        let (root, x) = (sites(name), sites(&format!("{name}'s x")));
        let zip = code_mods::testkit::zip_stored(&[
            ("mod.toml", format!("{text}{more}").as_bytes()),
            ("main.js", b""),
            ("sites.toml", root.as_bytes()),
            ("mods/x/mod.toml", script_mod("a/x", "\"hooks.unsafe\"").as_bytes()),
            ("mods/x/main.js", b""),
            ("mods/x/sites.toml", x.as_bytes()),
        ]);
        std::fs::write(d.join(format!("mods/{name}.lsmod")), zip).unwrap();
    };
    let version =
        |m: &code_mods::CodeMod| manifest::parse_toml(&m.manifest, Reader::Player).unwrap().version.to_string();
    std::fs::create_dir_all(d.join("mods")).unwrap();
    package("tale", "b/tale", "1.0.0", "first");
    let kinds = ["first", "last", "none"];
    let cases = kinds.iter().flat_map(|old| kinds.iter().map(move |new| (*old, *new)));
    for ((old, new), pin) in cases.flat_map(|k| ["", "1.0.0", "1.1.0", "2.0.0"].map(|pin| (k, pin))) {
        package("story-1.0", "a/story", "1.0.0", old);
        package("story-1.1", "a/story", "1.1.0", new);
        for story_first in [true, false] {
            let pinned = if pin.is_empty() { String::new() } else { format!(r#","version":"{pin}""#) };
            let story = format!(r#"{{"id":"a/story","on":true{pinned}}}"#);
            let tale = r#"{"id":"b/tale","on":true}"#;
            let (one, two) = if story_first { (story.as_str(), tale) } else { (tale, story.as_str()) };
            std::fs::write(d.join("profile.json"), format!(r#"{{"v":1,"mods":[{one},{two}]}}"#)).unwrap();
            let case = format!("1.0 {old}, 1.1 {new}, pinned {pin:?}, listed first: {story_first}");
            // (what is to play: with the pinned version not there, the story keeps its place when any version is a
            // campaign, and nothing plays)
            let kind = match pin {
                "1.0.0" => old,
                "2.0.0" if old == "none" && new == "none" => "none",
                "2.0.0" => "first",
                _ => new,
            };
            let there = pin != "2.0.0";
            let story_copy = if pin == "1.0.0" { "story-1.0" } else { "story-1.1" };
            let plays = if kind == "first" && story_first { there.then_some(story_copy) } else { Some("tale") };

            let found = code_mods::find(&d, None);
            let x = found.iter().find(|m| m.id == "a/x").unwrap();
            let file = |m: &code_mods::CodeMod| m.path.file_stem().unwrap().to_string_lossy().into_owned();
            assert_eq!((!x.unplayed).then(|| file(x)).as_deref(), plays, "the builder: {case}");
            let story = found.iter().find(|m| m.id == "a/story").unwrap();
            if there {
                assert_eq!(file(story), story_copy, "the version whose code is built: {case}");
            }

            let mut l = Loader::new(LoaderConfig {
                disk: Arc::new(crate::disk::OsDisk),
                packages: Arc::new(crate::loader::ArchivePackages),
                game_dir: d.clone(),
                profile: Some(d.clone()),
                cache_dir: d.join("modcache"),
                ..config(&Arc::new(MemDisk::new()), &[])
            });
            l.scan();
            let first = l.first_campaign().and_then(|i| l.campaign_copy(&l.rows()[i].id));
            let first = first.map(|p| p.file_stem().unwrap().to_string_lossy().into_owned());
            assert_eq!(first.as_deref(), plays, "the game: {case}");
            for m in &found {
                let row = &l.rows()[l.row(&m.id).unwrap()];
                assert_eq!(l.unplayed(row), m.unplayed, "{}: {case}", m.id);
                if !m.unplayed && (there || m.id != "a/story") {
                    assert_eq!(row.code_hash.as_ref(), Some(&code_hash(&m.files)), "{}'s code: {case}", m.id);
                    assert_eq!(l.manifest(&m.id).unwrap().version.to_string(), version(m), "{}: {case}", m.id);
                }
            }
            assert_eq!(l.mods_stamp(), game_files::code_mods::current_stamp(&d, Some(&d), None), "{case}");
        }
    }
    std::fs::remove_dir_all(&d).unwrap();
}

/// An ordinary mod's package with code: with one version installed its code and the build's stamp are that package's. A
/// newer version beside it is the one built and run, unless the list pins the first: then nothing changes.
#[test]
fn a_packages_code_is_its_one_versions_or_the_chosen_ones() {
    let d = scratch("package-versions");
    std::fs::create_dir_all(d.join("mods")).unwrap();
    let sites = |v: &str| format!("format = 1\n# {v}\n");
    let add = |v: &str| {
        let text =
            script_mod("a/hud", "\"hooks.unsafe\"").replace("version = \"1.0.0\"", &format!("version = \"{v}\""));
        let zip = code_mods::testkit::zip_stored(&[
            ("mod.toml", text.as_bytes()),
            ("main.js", b""),
            ("sites.toml", sites(v).as_bytes()),
        ]);
        std::fs::write(d.join(format!("mods/hud-{v}.lsmod")), zip).unwrap();
    };
    let read = |entry: &str, v: &str| {
        std::fs::write(d.join("profile.json"), format!(r#"{{"v":1,"mods":[{{"id":"a/hud","on":true{entry}}}]}}"#))
            .unwrap();
        let hash = code_hash(&[("sites.toml".to_owned(), sites(v).into_bytes())]);
        let path = d.join(format!("mods/hud-{v}.lsmod"));
        let from = code_mods::from_content(&code_mods::InFiles(&mod_store::PackageFiles::open(&path, None).unwrap()));
        let trust = format!(r#"{{"mods":[{{"id":"a/hud","from":"{from}","accepted":"{hash}"}}]}}"#);
        std::fs::write(d.join("trust.json"), trust).unwrap();
        let mut l = Loader::new(LoaderConfig {
            disk: Arc::new(crate::disk::OsDisk),
            packages: Arc::new(crate::loader::ArchivePackages),
            game_dir: d.clone(),
            profile: Some(d.clone()),
            cache_dir: d.join("modcache"),
            ..config(&Arc::new(MemDisk::new()), &[])
        });
        l.scan();
        let row = &l.rows()[l.row("a/hud").unwrap()];
        assert_eq!((row.code_hash.as_ref(), row.asks), (Some(&hash), false), "{v}{entry}");
        let stamp = l.mods_stamp();
        assert_eq!(stamp.mods.len(), 1, "{stamp:?}");
        assert_eq!(stamp, game_files::code_mods::current_stamp(&d, Some(&d), None), "{v}{entry}");
        stamp
    };
    add("1.0.0");
    let one = read("", "1.0.0");
    add("1.1.0");
    assert_ne!(read("", "1.1.0"), one, "the newest");
    assert_eq!(read(r#","version":"1.0.0""#, "1.0.0"), one, "the first pinned: as with it alone");
    std::fs::remove_dir_all(&d).unwrap();
}

/// A campaign first in the list whose `mod.toml` the game refuses is still the one the builder builds for: no other is
/// played in its place, and the other says for which.
#[test]
fn a_campaign_whose_manifest_is_refused_keeps_its_place() {
    let tale = "id = \"b/tale\"\nname = \"T\"\nversion = \"1.0.0\"\napi = \"0.3\"\n[campaign]\ntitle = \"T\"\n";
    for (last, played) in [("", false), ("order = \"last\"\n", true)] {
        let disk = Arc::new(MemDisk::new());
        // (no name)
        disk.put("/p/mods/a/first/mod.toml", format!("id = \"a/first\"\nversion = \"1.0.0\"\n{last}[campaign]\n"));
        disk.put("/p/mods/b/tale/mod.toml", tale);
        profile(&disk, &[("a/first", true), ("b/tale", true)]);
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        assert_eq!(l.campaign(), played.then_some("b/tale"));
        let row = &l.rows()[l.row("b/tale").unwrap()];
        assert_eq!(row.reason, (!played).then_some(OffReason::Campaign), "{}", row.why);
        assert_eq!(row.why.contains("a/first"), !played, "{}", row.why);
        profile(&disk, &[("a/first", false), ("b/tale", true)]);
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        assert_eq!(l.campaign(), Some("b/tale"), "the refused one switched off");
    }
}

/// #3893 review 8833 F50: a campaign's frozen copy starts after the shared one even when the shared one waits for a mod
/// further down the list, so where both answer one thing the campaign's answer is used. When the shared one waits for
/// the campaign itself both still load.
#[test]
fn a_frozen_copy_starts_after_a_shared_one_that_waits() {
    let order = |lib: &str, late: &str, last: &str| {
        let disk = Arc::new(MemDisk::new());
        let put = |dir: &str, id: &str, more: &str| {
            disk.put(format!("/p/mods/{dir}/mod.toml"), format!("{}{more}", script_mod(id, "")));
            disk.put(format!("/p/mods/{dir}/main.js"), "");
        };
        put("me/tale", "me/tale", "dependencies = [\"a/lib\"]\n[campaign]\n");
        put("me/tale/mods/lib", "a/lib", "");
        put("a/lib", "a/lib", &format!("dependencies = [{lib}]\n{last}"));
        put("z/late", "z/late", &format!("dependencies = [{late}]\n"));
        profile(&disk, &[("me/tale", true), ("a/lib", true), ("z/late", true)]);
        let main = MainThread::for_tests();
        let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
        let mut l = Loader::new(config(&disk, &[]));
        l.start(&main, &mut services);
        let mut s = Scripts::default();
        for _ in 0..8 {
            l.frame(&main, &mut services, &mut s);
        }
        s.started
    };
    let late = ["z/late", "a/lib", "me/tale~a/lib", "me/tale"];
    assert_eq!(order("\"z/late\"", "", ""), late);
    assert_eq!(order("\"z/late\"", "", "order = \"last\"\n"), late);
    assert_eq!(order("\"z/late\"", "\"? me/tale\"", ""), ["me/tale~a/lib", "me/tale", "z/late", "a/lib"]);
}

/// A shared mod switched off and on again while the campaign's frozen copy of it runs would start after that copy, and
/// its answers would then be used: it waits for the next start, and says so.
#[test]
fn a_shared_mod_does_not_start_after_the_frozen_copy_that_runs() {
    let disk = Arc::new(MemDisk::new());
    let put = |dir: &str, id: &str, more: &str| {
        disk.put(format!("/p/mods/{dir}/mod.toml"), format!("{}{more}", script_mod(id, "")));
        disk.put(format!("/p/mods/{dir}/main.js"), "");
    };
    put("me/tale", "me/tale", "dependencies = [\"a/lib\"]\n[campaign]\n");
    put("me/tale/mods/lib", "a/lib", "");
    put("a/lib", "a/lib", "");
    profile(&disk, &[("me/tale", true), ("a/lib", true)]);
    let main = MainThread::for_tests();
    let mut services = Services::for_tests(Arc::clone(&disk) as Arc<dyn Disk>);
    let mut l = Loader::new(config(&disk, &[]));
    l.start(&main, &mut services);
    let mut s = Scripts::default();
    for on in [None, Some(false), Some(true)] {
        if let Some(on) = on {
            l.tab().edit(Edit::Switch { id: "a/lib".into(), on });
        }
        for _ in 0..5 {
            l.frame(&main, &mut services, &mut s);
        }
    }
    assert_eq!(s.started, ["a/lib", "me/tale~a/lib", "me/tale"], "not started again behind the campaign's");
    let row = &l.rows()[l.row("a/lib").unwrap()];
    assert_eq!(row.state, State::Cannot, "{}", row.why);
    assert!(row.why.contains("me/tale~a/lib") && row.why.contains("next start"), "{}", row.why);
}

/// Two versions of a campaign's package, one whose own copy of a mod runs beside the shared one and one whose copy
/// stands for it: each version's needs name its own copy, so each loads.
#[test]
fn each_version_of_a_campaign_needs_its_own_copy_of_a_mod() {
    let disk = Arc::new(MemDisk::new());
    let leak = |t: String| -> &'static str { Box::leak(t.into_boxed_str()) };
    let m = |id: &str, v: &str, more: &str| {
        leak(format!("id = \"{id}\"\nname = \"N\"\nversion = \"{v}\"\napi = \"0.3\"\n{more}"))
    };
    let mut files = Vec::new();
    for (v, claims) in [("1.0.0", ""), ("1.1.0", "claims = [\"camera\"]\n"), ("1.2.0", "")] {
        let path = format!("/p/mods/tale-{v}.lsmod");
        disk.put(path.as_str(), "(a package)");
        let tale = m("me/tale", v, "dependencies = [\"a/lib\"]\n[campaign]\n");
        files.push((PathBuf::from(path), vec![("mod.toml", tale), ("mods/lib/mod.toml", m("a/lib", "0.1.0", claims))]));
    }
    disk.put("/p/mods/a/lib/mod.toml", m("a/lib", "2.0.0", ""));
    let packages = Arc::new(MemPackages { disk: Arc::clone(&disk), files });
    for (v, beside) in [("1.0.0", true), ("1.1.0", false), ("1.2.0", true)] {
        disk.put("/p/profile.json", format!(r#"{{"mods":[{{"id":"me/tale","version":"{v}"}},{{"id":"a/lib"}}]}}"#));
        let mut cfg = config(&disk, &[]);
        cfg.packages = Arc::clone(&packages) as Arc<dyn package::Packages>;
        let mut l = Loader::new(cfg);
        l.scan();
        let why = &l.rows()[l.row("me/tale").unwrap()].why;
        assert_eq!(l.campaign(), Some("me/tale"), "{v}: {why}");
        assert!(l.loads("a/lib"), "{v}");
        assert_eq!(l.loads("me/tale~a/lib"), beside, "{v}");
        let lib = l.manifest("a/lib").unwrap().version.to_string();
        assert_eq!(lib, if beside { "2.0.0" } else { "0.1.0" }, "{v}");
    }
}

/// Whether a campaign's inline copy has code of its own is read by its own manifest: its ExeFS patches count though the
/// shared copy asks for no `exefs`, and a package's never, as the builder reads them.
#[test]
fn an_inline_copys_patches_are_read_by_its_own_manifest() {
    let d = scratch("inline-own-exefs");
    let m = |id: &str, more: &str| format!("id = \"{id}\"\nname = \"N\"\nversion = \"1.0.0\"\napi = \"0.3\"\n{more}");
    let (tale, lib) = (m("me/tale", "[campaign]\n"), m("a/lib", "permissions = [\"exefs\"]\n"));
    for packed in [false, true] {
        let _ = std::fs::remove_dir_all(&d);
        let put = |rel: &str, bytes: &[u8]| {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        };
        put("mods/a/lib/mod.toml", m("a/lib", "").as_bytes());
        let files: [(&str, &[u8]); 3] = [
            ("mod.toml", tale.as_bytes()),
            ("mods/lib/mod.toml", lib.as_bytes()),
            ("mods/lib/exefs/S0.ips", b"PATCHEOF"),
        ];
        if packed {
            put("mods/tale.lsmod", &code_mods::testkit::zip_stored(&files));
        } else {
            for (n, b) in files {
                put(&format!("mods/me/tale/{n}"), b);
            }
        }
        put("profile.json", br#"{"v":1,"mods":[{"id":"me/tale","on":true},{"id":"a/lib","on":true}]}"#);
        let mut l = Loader::new(LoaderConfig {
            disk: Arc::new(crate::disk::OsDisk),
            packages: Arc::new(crate::loader::ArchivePackages),
            game_dir: d.clone(),
            profile: Some(d.clone()),
            cache_dir: d.join("modcache"),
            ..config(&Arc::new(MemDisk::new()), &[])
        });
        l.scan();
        let built = code_mods::find(&d, None).into_iter().find(|m| m.id == "a/lib").unwrap();
        assert_eq!(built.campaign.is_some(), !packed, "the builder's, packed: {packed}");
        assert_eq!(l.rows()[l.row("a/lib").unwrap()].inline_of.is_some(), !packed, "the game's, packed: {packed}");
        assert_eq!(l.row("me/tale~a/lib").is_some(), packed, "beside the shared one, packed: {packed}");
    }
    std::fs::remove_dir_all(&d).unwrap();
}

/// A mod kept off for needing what a campaign holds inline is judged by the version that loads: an older package that
/// needs it does not hold off a newer one that doesn't, nor the other way round.
#[test]
fn a_mod_is_held_off_by_the_needs_of_the_version_that_loads() {
    let leak = |t: String| -> &'static str { Box::leak(t.into_boxed_str()) };
    let m = |id: &str, v: &str, more: &str| {
        leak(format!("id = \"{id}\"\nname = \"N\"\nversion = \"{v}\"\napi = \"0.3\"\n{more}"))
    };
    let disk = Arc::new(MemDisk::new());
    disk.put("/p/mods/me/tale/mod.toml", m("me/tale", "1.0.0", "[campaign]\n"));
    disk.put("/p/mods/me/tale/mods/x/mod.toml", m("me/tale.x", "1.0.0", ""));
    let mut files = Vec::new();
    for (v, needs) in [("1.0.0", "dependencies = [\"me/tale.x\"]\n"), ("1.1.0", "")] {
        let path = format!("/p/mods/hud-{v}.lsmod");
        disk.put(path.as_str(), "(a package)");
        files.push((PathBuf::from(path), vec![("mod.toml", m("a/hud", v, needs))]));
    }
    let packages = Arc::new(MemPackages { disk: Arc::clone(&disk), files });
    for (v, loads) in [("1.1.0", true), ("1.0.0", false)] {
        disk.put("/p/profile.json", format!(r#"{{"mods":[{{"id":"me/tale"}},{{"id":"a/hud","version":"{v}"}}]}}"#));
        let mut cfg = config(&disk, &[]);
        cfg.packages = Arc::clone(&packages) as Arc<dyn package::Packages>;
        let mut l = Loader::new(cfg);
        l.scan();
        assert_eq!(l.loads("a/hud"), loads, "{v}: {}", l.rows()[l.row("a/hud").unwrap()].why);
    }
}

/// The build has the first campaign's own copy of an id, so when that campaign can't load the player's copy, whose code
/// is not in the game, does not load in its place, and its row says why.
#[test]
fn the_players_copy_does_not_stand_in_for_the_one_of_a_campaign_that_cannot_load() {
    let disk = Arc::new(MemDisk::new());
    let m = |id: &str, extra: &str| format!("id = \"{id}\"\nname = \"N\"\nversion = \"1.0.0\"\napi = \"0.3\"\n{extra}");
    disk.put("/p/mods/a/tale/mod.toml", m("a/tale", "dependencies = [\"a/missing\"]\n[campaign]\ntitle = \"T\"\n"));
    disk.put("/p/mods/a/tale/mods/x/mod.toml", m("a/x", "claims = [\"camera\"]\n"));
    disk.put("/p/mods/a/x/mod.toml", m("a/x", ""));
    for on in [true, false] {
        disk.put("/p/profile.json", format!("{{\"mods\":[{{\"id\":\"a/tale\",\"on\":{on}}},{{\"id\":\"a/x\"}}]}}"));
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        assert_eq!(l.campaign(), None);
        assert_eq!(l.loads("a/x"), !on, "the campaign on: {on}");
        let why = &l.rows()[l.row("a/x").unwrap()].why;
        assert_eq!(why.contains("a/tale"), on, "{why}");
    }
}

/// A campaign that needs a mod the build left out whole (another mod's code module has its place) does not play, no
/// other campaign plays in its place, and the mod's row says why. Its own copy off with it is not said to be left out.
#[test]
fn a_campaign_whose_mod_was_left_out_of_the_build_does_not_play() {
    let disk = Arc::new(MemDisk::new());
    let m = |id: &str, extra: &str| format!("id = \"{id}\"\nname = \"N\"\nversion = \"1.0.0\"\napi = \"0.3\"\n{extra}");
    for c in ["one", "two"] {
        let needs = if c == "one" { "dependencies = [\"a/x\"]\n" } else { "" };
        disk.put(
            format!("/p/mods/a/{c}/mod.toml"),
            m(&format!("a/{c}"), &format!("{needs}[campaign]\ntitle = \"T\"\n")),
        );
    }
    disk.put("/p/mods/a/one/mods/x/mod.toml", m("a/x", "permissions = [\"exefs\"]\n"));
    disk.put("/p/mods/a/one/mods/x/exefs/subsdk9", "a module");
    let from = disk_from(&*disk, "/p/mods/a/one/mods/x");
    let hash = code_hash(&[("exefs/subsdk9".to_owned(), b"a module".to_vec())]);
    disk.put("/p/trust.json", format!("{{\"mods\":[{{\"id\":\"a/x\",\"from\":\"{from}\",\"accepted\":\"{hash}\"}}]}}"));
    let line = |state: &str, why: &str| format!("a/x\tsubsdk9\t{:08x}\t{state}\t{why}\n", fnv32(b"a module"));
    let scan = |list: &str| {
        disk.put("/p/profile.json", list);
        let mut l = Loader::new(config(&disk, &[]));
        l.scan();
        l
    };
    let both = "{\"mods\":[{\"id\":\"a/one\"},{\"id\":\"a/two\"}]}";
    disk.put("/g/exefs_modules.txt", line("built", ""));
    assert_eq!(scan(both).campaign(), Some("a/one"), "its module is in the game");
    disk.put("/g/exefs_modules.txt", line("mod-left", "its code needs the same place"));
    let l = scan(both);
    assert_eq!(l.campaign(), None);
    let row = |id: &str| &l.rows()[l.row(id).unwrap()];
    assert!(!l.loads("a/one") && !l.loads("a/two") && !l.loads("a/x"));
    assert!(row("a/x").why.contains("its code needs the same place"), "{}", row("a/x").why);
    assert!(row("a/one").why.contains("a/x"), "{}", row("a/one").why);
    assert_eq!(row("a/two").reason, Some(OffReason::Campaign), "{}", row("a/two").why);
    let l = scan("{\"mods\":[{\"id\":\"a/one\",\"on\":false},{\"id\":\"a/two\"}]}");
    assert_eq!(l.campaign(), Some("a/two"));
    assert!(l.rows()[l.row("a/x").unwrap()].held.is_none(), "off with its campaign, whatever the last build left out");
}
