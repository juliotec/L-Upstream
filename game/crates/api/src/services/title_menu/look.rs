//! `game.titleMenu`'s look (permission `ui.titlemenu`): the title screen's logo, video and music, a mod's own in place
//! of the game's. The logo is a live texture replacement (`crate::textures`'
//! [`set_title_logo`](crate::textures::set_title_logo)): the renderer draws the image the holder set in place of the
//! game's logo textures. The video and music are files served at the title's own when it opens them
//! ([`crate::title_media`]).
//!
//! One mod holds the look: the first to set a logo, a video or music, until it has removed them all or stops. The
//! campaign played has it for the whole run when its manifest gives one (`[campaign.titleScreen]`), from before any mod
//! starts: files the player chose with the story, as its `romfs/` files are, so they need no permission.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::call::ModId;
use crate::error::{ApiError, ApiResult, ErrorClass};
use crate::manifest::CampaignTitleScreen;
use crate::services::Services;

/// The longest side of a logo, in pixels.
const LOGO_SIDE: u32 = 4096;

/// How many times one mod may change the logo while the game runs: the renderer's lists of replacements are kept for
/// the run, and each change adds to them.
const LOGO_CHANGES: u32 = 100;

/// Who holds the title screen's look, and what it set.
#[derive(Debug, Default)]
pub(crate) struct TitleLookService {
    /// The mod that holds it.
    pub(super) holder: Option<ModId>,
    /// It set a logo.
    pub(super) logo: bool,
    /// It set a video.
    pub(super) video: bool,
    /// It set music.
    pub(super) music: bool,
    /// What shows is what the campaign's manifest gives, no call of the holder's: it is not `ui.titlemenu`'s to take
    /// back.
    pub(super) given: bool,
    /// The look of the campaign played, as its manifest gives it, with the folder its files are in.
    campaign: Option<(ModId, PathBuf, CampaignTitleScreen)>,
    /// How many times each mod changed the logo in this run, kept when it stops ([`LOGO_CHANGES`]).
    logo_changes: HashMap<ModId, u32>,
}

impl Services {
    /// The look `id` set given back now (it lost `ui.titlemenu`): the game's logo, video and music again, or its
    /// manifest's for the campaign played. What the manifest gives is left alone.
    pub(crate) fn title_look_let_go(&mut self, id: &ModId) {
        let t = self.title_look.get_mut();
        if t.holder.as_ref() != Some(id) || t.given {
            return;
        }
        host_sys::log::info(&format!("title screen: {id} no longer holds ui.titlemenu: the look it set is taken down"));
        self.title_look_gone(id);
    }

    /// The campaign played is `id`, its files in `root`, and its manifest gives `look`: shown now, and again whenever a
    /// look its code set is gone. A file the title cannot show is said in the log, and the game's own shows.
    pub fn title_look_of_campaign(&mut self, id: &ModId, root: &Path, look: &CampaignTitleScreen) {
        self.title_look.get_mut().campaign = Some((id.clone(), root.to_path_buf(), look.clone()));
        self.title_look_given();
    }

    /// What the played campaign's manifest gives shown: the look is the campaign's from now on, whichever of the files
    /// can show.
    fn title_look_given(&self) {
        let Some((id, root, look)) = self.title_look.borrow().campaign.clone() else { return };
        self.title_look.borrow_mut().hold(&id);
        for (field, file) in look.files() {
            let shown = match field {
                "logo" if !crate::textures::title_logo_swappable() => {
                    Err(ApiError::new(ErrorClass::NotAvailable, "this start did not find the game's logo"))
                }
                // (not counted in LOGO_CHANGES: what its code set comes before each time but the first)
                "logo" => self.files_read_in(&root, file).and_then(|png| {
                    logo_ok(file, &png)?;
                    self.title_logo_show(&id, file, png);
                    Ok(true)
                }),
                "video" => self.files_host_in(&root, file).and_then(|f| self.title_video_show(&id, file, f)),
                _ => self.files_host_in(&root, file).and_then(|f| self.title_music_show(&id, file, f)),
            };
            if let Err(e) = shown {
                host_sys::log::warn(&format!("title screen: {id}'s {field} is not shown: {}", e.message));
            }
        }
        self.title_look.borrow_mut().given = true;
    }

    /// A mod stopped: the look it held given back (to its manifest's, for the campaign played).
    pub(crate) fn title_look_gone(&self, id: &ModId) {
        let mut t = self.title_look.borrow_mut();
        // (what the manifest gives is no call's: it stays)
        if t.holder.as_ref() == Some(id) && !t.given {
            if t.logo {
                crate::textures::set_title_logo(None);
            }
            if t.video {
                crate::title_media::set_video(None);
            }
            if t.music {
                crate::title_media::set_music(None);
            }
            *t = TitleLookService {
                logo_changes: std::mem::take(&mut t.logo_changes),
                campaign: t.campaign.take(),
                ..TitleLookService::default()
            };
            let again = t.campaign.as_ref().is_some_and(|(c, ..)| c == id);
            drop(t);
            if again {
                self.title_look_given();
            }
        }
    }
}

impl TitleLookService {
    /// Whether `id` may change the look (it holds it, or no one does).
    pub(super) fn may(&self, id: &ModId) -> bool {
        self.holder.as_ref().is_none_or(|h| h == id)
    }

    /// `id` holds the look now, by a call of its own (or [`Services::title_look_given`], which says so after).
    fn hold(&mut self, id: &ModId) {
        self.holder = Some(id.clone());
        self.given = false;
    }

    /// The holder let go once it has none of a logo, a video and music, but for the campaign whose manifest gives the
    /// look: its files come back when its code stops or loses the permission.
    pub(super) fn settle(&mut self) {
        self.given = false;
        let campaigns = self.campaign.as_ref().is_some_and(|(id, ..)| self.holder.as_ref() == Some(id));
        if !self.logo && !self.video && !self.music && !campaigns {
            self.holder = None;
        }
    }
}

/// `png` (named `what` in errors) is a logo the game takes.
fn logo_ok(what: &str, png: &[u8]) -> ApiResult<()> {
    // (the header alone here: a whole decode is ~20 ms of a frame's CPU for a logo, past a script's budget; the
    // renderer's decode thread decodes it, and a file whose data then fails leaves the game's logo, with a warning)
    content::assets::png::header(png, LOGO_SIDE)
        .map(|_| ())
        .map_err(|e| ApiError::argument(format!("{what}: not a PNG the game takes ({e})")))
}

impl Services {
    /// `png` (named `what` in the log and errors) checked, counted as a change of `id`'s ([`LOGO_CHANGES`]) and shown in
    /// place of the game's logo, the look held by the caller.
    pub(super) fn title_logo_set(&self, id: &ModId, what: &str, png: Vec<u8>) -> ApiResult<bool> {
        logo_ok(what, &png)?;
        let mut t = self.title_look.borrow_mut();
        if crate::textures::title_logo_png().as_deref() != Some(&png[..]) {
            let changes = t.logo_changes.entry(id.clone()).or_default();
            if *changes >= LOGO_CHANGES {
                // (said once: a mod may ask every frame)
                if *changes == LOGO_CHANGES {
                    *changes += 1;
                    host_sys::log::warn(&format!(
                        "title screen: {id} changed the logo {LOGO_CHANGES} times: no more until the game starts again"
                    ));
                }
                return Err(ApiError::limit(format!(
                    "the logo was changed {LOGO_CHANGES} times: no more until the game starts again"
                )));
            }
            *changes += 1;
        }
        drop(t);
        self.title_logo_show(id, what, png);
        Ok(true)
    }

    /// `png` ([`logo_ok`]) shown in place of the game's logo, the look held by the caller.
    fn title_logo_show(&self, id: &ModId, what: &str, png: Vec<u8>) {
        let mut t = self.title_look.borrow_mut();
        t.hold(id);
        t.logo = true;
        if crate::textures::set_title_logo(Some(png)) {
            host_sys::log::info(&format!("title screen: {id}'s logo ({what}) in place of the game's"));
        }
    }

    /// `file` (named `what` in the log and errors, a host path) checked to be a movie the game plays and served as the
    /// title's video from its next start, the look held by the caller.
    pub(super) fn title_video_show(&self, id: &ModId, what: &str, file: PathBuf) -> ApiResult<bool> {
        crate::movies::check(&file).map_err(|e| ApiError::argument(format!("{what}: {e}")))?;
        let mut t = self.title_look.borrow_mut();
        t.hold(id);
        t.video = true;
        if crate::title_media::set_video(Some(file)) {
            host_sys::log::info(&format!("title screen: {id}'s video ({what}) is the title's from its next start"));
        }
        Ok(true)
    }

    /// `file` (named `what` in the log and errors, a host path) made the game's title music on its own thread, the look
    /// held by the caller: true (the making says in the log how it went), or false where the title's music cannot be
    /// replaced (the log says why).
    pub(super) fn title_music_show(&self, id: &ModId, what: &str, file: PathBuf) -> ApiResult<bool> {
        let lower = what.to_ascii_lowercase();
        if !lower.ends_with(".ogg") && !lower.ends_with(".wav") {
            return Err(ApiError::argument(format!(
                "{what}: the title's music is an Ogg Vorbis (.ogg) or WAV (.wav) file"
            )));
        }
        let Some(title) = self.game.title_menu.music() else {
            host_sys::log::warn(&format!("title screen: {id}'s music ({what}) is not played: none is known here"));
            return Ok(false);
        };
        if let Err(e) = crate::title_media::music_replaceable(title) {
            host_sys::log::warn(&format!("title screen: {id}'s music ({what}) is not played: {e}"));
            return Ok(false);
        }
        let mut t = self.title_look.borrow_mut();
        t.hold(id);
        t.music = true;
        crate::title_media::set_music(Some((title, format!("{id}'s {what}"), file)));
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use game_sites::MainThread;

    use super::*;
    use crate::bindings::GameTitleMenuApi as Api;
    use crate::call::{CallCx, TestHost};
    use crate::disk::MemDisk;

    /// A mod that loses `ui.titlemenu` (the player switched it off) gives the look back at once; another mod's look is
    /// left alone.
    #[test]
    fn a_look_whose_holder_loses_the_permission_is_given_back() {
        let _alone = crate::textures::title_look_alone();
        host_sys::fake::reset();
        let mut s = Services::for_tests(std::sync::Arc::new(MemDisk::new()));
        let me = ModId::new("local/story");
        s.perms.borrow_mut().started(me.as_str(), crate::perms::Grants::from_names(["ui.titlemenu"]));
        let hold = |s: &mut Services| {
            let t = s.title_look.get_mut();
            (t.holder, t.video, t.music) = (Some(me.clone()), true, true);
        };
        hold(&mut s);
        s.title_menu_revoked("local/other", "ui.titlemenu");
        assert_eq!(s.title_look.get_mut().holder.as_ref(), Some(&me), "another mod's switch");
        s.title_menu_revoked(me.as_str(), "ui.titlemenu");
        let t = s.title_look.get_mut();
        assert!(t.holder.is_none() && !t.video && !t.music, "{t:?}");
        // (the frame's check gives it back too, once the permission is gone)
        hold(&mut s);
        s.perms.borrow_mut().started(me.as_str(), crate::perms::Grants::from_names(["state.read"]));
        s.title_menu_check();
        assert!(s.title_look.get_mut().holder.is_none());
    }

    /// The look is the first mod's to set any of it, whichever of the two that is, until it has put all of it back or
    /// stops: meanwhile the other's calls answer false and change nothing of it.
    #[test]
    fn the_look_is_the_first_mods_until_it_puts_all_of_it_back_or_stops() {
        let _alone = crate::textures::title_look_alone();
        let main = MainThread::for_tests();
        let (a, b) = (ModId::new("a/x"), ModId::new("b/y"));
        for (first, second) in [(&a, &b), (&b, &a)] {
            host_sys::fake::reset();
            let s = Services::for_tests(std::sync::Arc::new(MemDisk::new()));
            let (mut h1, mut h2) = (TestHost::default(), TestHost::default());
            let mut one = CallCx::on_main(&main, first, &mut h1);
            let mut two = CallCx::on_main(&main, second, &mut h2);
            let holder = || s.title_look.borrow().holder.clone();
            {
                let mut t = s.title_look.borrow_mut();
                (t.holder, t.logo, t.video, t.music) = (Some(first.clone()), true, true, true);
            }
            assert!(!Api::set_video(&s, &mut two, "t.webm").unwrap(), "taken");
            assert!(!Api::set_music(&s, &mut two, "t.wav").unwrap(), "taken");
            assert!(!Api::set_logo(&s, &mut two, "t.png").unwrap(), "taken");
            Api::reset_logo(&s, &mut two).unwrap();
            Api::reset_video(&s, &mut two).unwrap();
            Api::reset_music(&s, &mut two).unwrap();
            s.title_look_gone(second);
            assert_eq!(holder().as_ref(), Some(first), "the other's resets and stop change nothing");
            {
                let t = s.title_look.borrow();
                assert!(t.logo && t.video && t.music, "{t:?}");
            }
            Api::reset_video(&s, &mut one).unwrap();
            assert_eq!(holder().as_ref(), Some(first), "its logo and music still set");
            Api::reset_logo(&s, &mut one).unwrap();
            assert_eq!(holder().as_ref(), Some(first), "its music still set");
            Api::reset_music(&s, &mut one).unwrap();
            assert_eq!(holder(), None, "all of it put back");
            s.title_look.borrow_mut().holder = Some(second.clone());
            s.title_look_gone(second);
            assert_eq!(holder(), None, "its mod stopped");
        }
    }

    /// A mod's changes of the logo are counted for the run, whatever stops and starts in between: past the most, the
    /// logo set last stays, the call says why, and another mod has its own count.
    #[test]
    fn a_mod_changes_the_logo_so_many_times_a_run_and_no_more() {
        use crate::error::ErrorClass;
        use crate::textures::{title_logo_png, title_logo_stamp};

        let _alone = crate::textures::title_look_alone();
        host_sys::fake::reset();
        let s = Services::for_tests(std::sync::Arc::new(MemDisk::new()));
        let (a, b) = (ModId::new("a/x"), ModId::new("b/y"));
        let png = |v: u32| content::assets::png::encode_rgba(1, 1, &v.to_le_bytes()).expect("a PNG");
        for n in 0..LOGO_CHANGES {
            assert!(s.title_logo_set(&a, "logo.png", png(n % 2)).unwrap(), "change {n}");
            assert!(s.title_logo_set(&a, "logo.png", png(n % 2)).unwrap(), "the same again is no change");
            if n == LOGO_CHANGES / 2 {
                s.title_look_gone(&a);
            }
        }
        let (last, stamp) = (title_logo_png(), title_logo_stamp());
        for _ in 0..3 {
            let refused = s.title_logo_set(&a, "logo.png", png(7)).unwrap_err();
            assert_eq!(refused.class, ErrorClass::Limit, "{refused:?}");
        }
        assert_eq!((title_logo_png(), title_logo_stamp()), (last, stamp), "the last one stays, nothing is added");
        s.title_look_gone(&a);
        assert!(s.title_logo_set(&a, "logo.png", png(7)).is_err(), "nor once it started again");
        assert_eq!((s.title_look.borrow().holder.clone(), title_logo_png()), (None, None), "and it holds nothing");
        assert!(s.title_logo_set(&b, "logo.png", png(7)).unwrap(), "another mod's count is its own");
    }

    /// The played campaign's manifest gives the look: it shows with no permission and no call, another mod's calls are
    /// refused, and a look its own code sets in its place goes back to it with the permission or the code. A file that
    /// is not there is the game's own.
    #[test]
    fn the_played_campaigns_manifest_gives_the_look() {
        use crate::disk::OsDisk;
        use crate::textures::{stand_in_logo_swappable, title_logo_png};
        use crate::title_media::{music_asked, served};

        let _alone = crate::textures::title_look_alone();
        host_sys::fake::reset();
        stand_in_logo_swappable(true);
        let dir = std::env::temp_dir().join(format!("title-look-campaign-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("title")).unwrap();
        let png = |v: u8| content::assets::png::encode_rgba(1, 1, &[v; 4]).expect("a PNG");
        std::fs::write(dir.join("title/logo.png"), png(1)).unwrap();
        std::fs::write(dir.join("title/other.png"), png(2)).unwrap();
        std::fs::write(
            dir.join("title/title.webm"),
            crate::movies::tests::webm("webm", "a title", "V_AV1", 0x0C, (1920, 1080)),
        )
        .unwrap();
        let mut s = Services::for_tests(std::sync::Arc::new(OsDisk));
        let (main, tale, other) = (MainThread::for_tests(), ModId::new("a/tale"), ModId::new("b/y"));
        s.set_mod_root(&tale, Some(dir.clone()));
        let look = CampaignTitleScreen {
            logo: Some("title/logo.png".into()),
            video: Some("title/title.webm".into()),
            music: Some("title/none.ogg".into()),
        };
        let shows = |s: &Services, logo: u8| {
            let t = s.title_look.borrow();
            assert_eq!((t.holder.as_ref(), t.logo, t.video, t.music), (Some(&tale), true, true, false), "{t:?}");
            assert_eq!(title_logo_png().as_deref(), Some(&png(logo)[..]));
        };
        s.title_look_of_campaign(&tale, &dir, &look);
        shows(&s, 1);
        assert_eq!(served("Movie/T.webm", "Movie/T.webm", "song"), Some(dir.join("title/title.webm")));
        assert_eq!(music_asked(), None, "a file that is not there");
        s.title_menu_check();
        s.title_menu_revoked(tale.as_str(), "ui.titlemenu");
        shows(&s, 1);

        let (mut h1, mut h2) = (TestHost::default(), TestHost::default());
        let mut two = CallCx::on_main(&main, &other, &mut h2);
        assert!(!Api::set_logo(&s, &mut two, "logo.png").unwrap(), "another mod's");
        s.title_look_gone(&other);
        shows(&s, 1);

        let set = |s: &Services, h: &mut TestHost| {
            let mut one = CallCx::on_main(&main, &tale, h);
            assert!(Api::set_logo(s, &mut one, "title/other.png").unwrap());
        };
        set(&s, &mut h1);
        shows(&s, 2);
        s.title_menu_check();
        shows(&s, 1);
        set(&s, &mut h1);
        s.title_look_gone(&tale);
        shows(&s, 1);

        {
            let mut one = CallCx::on_main(&main, &tale, &mut h1);
            Api::reset_logo(&s, &mut one).unwrap();
            Api::reset_video(&s, &mut one).unwrap();
        }
        assert_eq!(title_logo_png(), None, "its code put them back");
        assert!(!Api::set_logo(&s, &mut two, "logo.png").unwrap(), "the look is still the campaign's");
        s.title_menu_check();
        shows(&s, 1);
        {
            let mut one = CallCx::on_main(&main, &tale, &mut h1);
            Api::reset_logo(&s, &mut one).unwrap();
            Api::reset_video(&s, &mut one).unwrap();
        }
        s.title_look_gone(&tale);
        shows(&s, 1);

        // (its code's changes are counted, its manifest's logo is not: it comes back past the last of them)
        let wide = |n: u32| content::assets::png::encode_rgba(1, 1, &(n + 1000).to_le_bytes()).expect("a PNG");
        let set = (0..=LOGO_CHANGES).filter(|&n| s.title_logo_set(&tale, "n.png", wide(n)).is_ok()).count();
        assert!(set < LOGO_CHANGES as usize, "the two above are counted too: {set}");
        s.title_look_gone(&tale);
        shows(&s, 1);
        let stamp = crate::textures::title_logo_stamp();
        s.title_look_gone(&tale);
        assert_eq!(crate::textures::title_logo_stamp(), stamp, "nothing of its code's: left as it is");
        crate::textures::set_title_logo(None);
        crate::title_media::set_video(None);
        stand_in_logo_swappable(false);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A mod from the store (its files are blobs with no name of their own) shows its logo, video and music: the title
    /// is served the store's file. What is no such file is refused and holds nothing, and a mod that stops gives all
    /// three back.
    #[test]
    fn a_store_mods_logo_video_and_music_are_shown_and_given_back_when_it_stops() {
        use std::sync::Arc;

        use mod_store::{Data, Input, Meta, Source, Store};

        use crate::disk::{Disk, OsDisk};
        use crate::error::ErrorClass;
        use crate::textures::{stand_in_logo_swappable, title_logo_png};
        use crate::title_media::{music_asked, served};

        const VIDEO: &str = "Movie/Title.webm";

        let _alone = crate::textures::title_look_alone();
        host_sys::fake::reset();
        let dir = std::env::temp_dir().join(format!("title-look-store-{}", std::process::id()));
        let png = content::assets::png::encode_rgba(2, 1, &[255; 8]).expect("a PNG");
        let webm = crate::movies::tests::webm("webm", "a title", "V_AV1", 0x0C, (1920, 1080));
        let files: [(&str, &[u8]); 5] = [
            ("mod.toml", b"id = \"a/x\"\nname = \"X\"\nversion = \"1.0.0\"\napi = \"0.3\"\n"),
            ("logo.png", &png),
            ("title.webm", &webm),
            ("title.wav", b"RIFF"),
            ("notes.txt", b"no picture"),
        ];
        let meta = Meta {
            id: "a/x".into(),
            version: "1.0.0".into(),
            source: Source { url: "https://example.invalid/longshot-repo.json".into(), ..Source::default() },
            expected: None,
        };
        let inputs = files.iter().map(|(p, d)| Input { path: (*p).into(), data: Data::Bytes(d.to_vec()) }).collect();
        let hash = Store::at(&dir).put(&meta, inputs, std::time::SystemTime::now()).expect("put").hash;
        let disk = crate::store_disk::StoreDisk::new(Arc::new(OsDisk), &dir);
        let mut s = Services::for_tests(Arc::new(disk) as Arc<dyn Disk>);
        let song = s.game.title_menu.music().expect("the title's music").stream;
        let (main, me) = (MainThread::for_tests(), ModId::new("a/x"));
        s.set_mod_root(&me, Some(crate::store_disk::pin_dir(&dir, "a/x", "1.0.0", &hash)));
        let mut h = TestHost::default();
        let mut cx = CallCx::on_main(&main, &me, &mut h);

        assert!(!Api::set_logo(&s, &mut cx, "logo.png").unwrap(), "a start that did not make the logo swappable");
        stand_in_logo_swappable(true);
        let class = |r: ApiResult<bool>| r.err().map(|e| e.class);
        assert_eq!(class(Api::set_logo(&s, &mut cx, "notes.txt")), Some(ErrorClass::Argument));
        assert_eq!(class(Api::set_video(&s, &mut cx, "logo.png")), Some(ErrorClass::Argument));
        assert_eq!(class(Api::set_music(&s, &mut cx, "title.webm")), Some(ErrorClass::Argument));
        assert_eq!(class(Api::set_logo(&s, &mut cx, "none.png")), Some(ErrorClass::NotFound));
        assert_eq!(class(Api::set_video(&s, &mut cx, "none.webm")), Some(ErrorClass::NotFound));
        assert_eq!(class(Api::set_music(&s, &mut cx, "none.wav")), Some(ErrorClass::NotFound));
        assert_eq!(s.title_look.borrow().holder, None, "nothing shown: another mod may still have the look");

        assert!(Api::set_logo(&s, &mut cx, "logo.png").unwrap());
        assert!(Api::set_video(&s, &mut cx, "title.webm").unwrap());
        assert!(Api::set_music(&s, &mut cx, "title.wav").unwrap());
        assert_eq!(title_logo_png().as_deref(), Some(&png[..]));
        let file = served(VIDEO, VIDEO, song).expect("the mod's video");
        assert!(file.starts_with(dir.join("blobs")), "{}", file.display());
        assert_eq!(std::fs::read(&file).unwrap(), webm);
        assert_eq!(music_asked().as_deref(), Some("a/x's title.wav"));

        s.mod_stopped(&main, &me);
        assert_eq!(s.title_look.borrow().holder, None);
        assert_eq!((title_logo_png(), served(VIDEO, VIDEO, song), served(song, VIDEO, song)), (None, None, None));
        assert_eq!(music_asked(), None);
        stand_in_logo_swappable(false);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
