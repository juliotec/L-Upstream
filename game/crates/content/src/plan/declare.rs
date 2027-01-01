//! Each kind's checks: what a declaration may hold, with the C's messages (the mod's author sees them), and the name
//! it gets. Ported from the `*_ok` functions of `host/mod_content.c`.

use super::curve::{self, Knot};
use super::raw::Src;
use super::{
    Content, Decl, DeclareError, ID, Kind, NAME, PATH_POINTS, PATH_SPACING, PATH_WAIT, SCHEDULE_ACTIONS,
    SCHEDULE_PLACES, SCHEDULE_STATES, count, cut, path_hash, place_hash, str_field,
};
use crate::asb;
use crate::assets::clips;
use crate::json::Json;

/// What a declaration that passed its checks is named.
pub(super) struct Checked {
    /// Its result.
    pub(super) name: String,
    /// The stage's own id for it (a changed actor's), "" for the others.
    pub(super) own_id: String,
}

/// A check's refusal: the message, which [`check`] makes a [`DeclareError::Invalid`].
type R<T = ()> = Result<T, String>;

macro_rules! bail {
    ($($t:tt)*) => { return Err(format!($($t)*)) };
}

/// The actor tables a declaration's rows go into.
pub(super) const TABLES: [&str; 3] = ["ActorInfo", "GameActorInfo", "PouchActorInfo"];

/// The checks of a declaration of kind `k` (its id is checked already), and its name.
pub(super) fn check(c: &Content, k: Kind, src: Src<'_>) -> Result<Checked, DeclareError> {
    let d = src.json;
    let mut own_id = String::new();
    let name = match k {
        Kind::Item => actor_ok(c, d, true),
        Kind::Actor => actor_ok(c, d, false),
        Kind::Model => model_ok(c, d),
        Kind::Place => place_ok(c, d),
        Kind::Light => super::lights::light_ok(c, d),
        Kind::Flag => return flag_ok(c, src).map(|name| Checked { name, own_id }),
        Kind::Tree => tree_ok(c, d),
        Kind::Change => change_ok(d),
        Kind::ModelOf => modelof_ok(d),
        Kind::ChangeActor => change_actor_ok(c, d, &mut own_id),
        Kind::Patch => {
            let def = src.text.as_bytes();
            crate::patch::check(def).map_err(|e| DeclareError::Invalid { why: format!("a patch: {e}") })?;
            if !c.saved_allowed && crate::patch::saved_flags(def) > 0 {
                return Err(DeclareError::NeedsSaveFlags { patch: true });
            }
            Ok(String::new())
        }
        Kind::Messages => messages_ok(c, d),
        Kind::Sound => sound_ok(c, d),
        Kind::Text => text_ok(d),
        Kind::Path => path_ok(c, d),
        Kind::Patrol => patrol_ok(c, d),
        Kind::Schedule => schedule_ok(c, d),
        Kind::Alias => alias_ok(c, d),
        Kind::Serve => serve_ok(c, d),
        Kind::Grotto => super::grotto::grotto_ok(c, d),
        Kind::AnimationFile => animation_file_ok(c, d),
        Kind::Map => super::maps::map_ok(c, d),
        Kind::Entrance => super::maps::entrance_ok(c, d),
        Kind::Exit => super::maps::exit_ok(c, d),
        Kind::Plants => super::plants::plants_ok(c, d),
        Kind::Adventure => super::adventure::adventure_ok(c, d),
    };
    name.map(|name| Checked { name, own_id }).map_err(|why| DeclareError::Invalid { why })
}

// ---- the names' rules

/// A game actor's or file's name part: letters, digits and '_', 1 to 63 bytes.
#[must_use]
pub fn game_name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() < NAME && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

/// A path inside the mod's folder: parts between '/', none empty, "." or "..", no control character, '\\', ':' or '"',
/// at most 400 bytes.
pub(super) fn file_ok(f: &str) -> bool {
    !f.is_empty()
        && f.len() <= 400
        && f.split('/').all(|p| {
            !p.is_empty() && p != "." && p != ".." && p.bytes().all(|c| c >= 0x20 && !matches!(c, b'\\' | b':' | b'"'))
        })
}

/// A path's last part.
pub(super) fn leaf(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

/// A component's name as written ("Life", "LifeRef") without its "Ref", for telling one named twice.
pub(super) fn ref_stem(k: &str) -> &str {
    if k.len() > 3 { k.strip_suffix("Ref").unwrap_or(k) } else { k }
}

fn ref_ok(k: &str) -> bool {
    game_name_ok(k) && !k.contains('_')
}

/// A scripted component's name: two parts or more between '.', each a letter then letters, digits, '_' and '-'; 3 to
/// 64 bytes ("mymod.Flee").
fn script_name_ok(s: &str) -> bool {
    (3..=64).contains(&s.len())
        && s.contains('.')
        && s.split('.').all(|p| {
            let b = p.as_bytes();
            !b.is_empty()
                && b[0].is_ascii_alphabetic()
                && b.iter().all(|&c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        })
}

/// A game texture's name: letters, digits, '_', '.' and '-', 1 to 127 bytes, not digits alone (the fake game's skin
/// is a JavaScript object, whose keys of digits alone come first).
fn texture_name_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 127
        && !s.bytes().all(|c| c.is_ascii_digit())
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
}

/// A part "M" and 8 lower-case hex digits between '_' or '.' (or at an end): a mod's word, so a name of a mod's own.
#[must_use]
pub fn names_a_word(s: &str) -> bool {
    let b = s.as_bytes();
    (0..b.len()).any(|p| {
        b[p] == b'M'
            && (p == 0 || matches!(b[p - 1], b'_' | b'.'))
            && b.len() >= p + 9
            && b[p + 1..p + 9].iter().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
            && b.get(p + 9).is_none_or(|c| matches!(c, b'_' | b'.'))
    })
}

/// A label of a message file: 1 to 255 bytes, no control character, '"' or '\\'.
fn label_ok(label: &str) -> bool {
    !label.is_empty() && label.len() <= 255 && label.bytes().all(|c| c >= 0x20 && c != 0x7F && c != b'"' && c != b'\\')
}

// ---- the shapes several kinds share

/// Every key of `obj` one of `known`.
pub(super) fn only(obj: &Json, known: &[&str], what: &str) -> R {
    for (k, _) in obj.as_object().unwrap_or_default() {
        if !known.contains(&k.as_str()) {
            bail!("{what} has the field \"{}\", which it does not take", cut(k, 40));
        }
    }
    Ok(())
}

/// [`only`] for what a map's file holds: what is refused is said with all that is taken, for who writes the file by hand.
pub(super) fn one_of(obj: &Json, known: &[&str], what: &str) -> R {
    only(obj, known, what).map_err(|e| match e.strip_suffix("which it does not take") {
        Some(said) => format!("{said}which is not one of {}", known.join(", ")),
        None => e,
    })
}

/// `d`'s `key` read by `read`: `Some(None)` when `d` has none, `None` when it has one `read` does not take (of the
/// wrong type or value).
fn opt<'j, T>(d: &'j Json, key: &str, read: impl FnOnce(&'j Json) -> Option<T>) -> Option<Option<T>> {
    match d.get(key) {
        None => Some(None),
        Some(v) => read(v).map(Some),
    }
}

/// `d`'s list `key` of at most `max` values (empty when it has none), `None` when it is no such list.
fn opt_list<'j>(d: &'j Json, key: &str, max: usize) -> Option<&'j [Json]> {
    opt(d, key, |v| v.as_array().filter(|a| a.len() <= max)).map(Option::unwrap_or_default)
}

/// `d`'s text `key`, one of `values` (`None` inside when it has none), `None` when it is another.
fn opt_enum<'j>(d: &'j Json, key: &str, values: &[&str]) -> Option<Option<&'j str>> {
    opt(d, key, |v| v.as_str().filter(|s| values.contains(s)))
}

/// `d`'s bool `key` (`None` inside when it has none), `None` when it is no bool.
fn opt_bool(d: &Json, key: &str) -> Option<Option<bool>> {
    opt(d, key, Json::as_bool)
}

/// A text with control tags (`{color:red}`, `{tag:2.1:0a00}`, `{{` and `}}`).
fn tags_ok(t: &str, what: &str) -> R {
    crate::text::tagged_check(t).map_err(|e| format!("{what}: {e}"))
}

/// A localized text: a string, or an object of language: string, each a text with control tags.
fn localized_ok(v: Option<&Json>, what: &str) -> R {
    let Some(v) = v else { return Ok(()) };
    if v.as_str().is_some_and(|s| s.len() > 16384) {
        bail!("{what} is at most 16384 bytes");
    }
    if v.as_str().is_none() && (v.as_object().is_none() || count(v) == 0) {
        bail!("{what} is a string, or an object of language: string");
    }
    let members = v.as_object().unwrap_or_default();
    for (k, m) in members {
        if m.as_str().is_none_or(|s| s.len() > 16384) {
            bail!("{what}'s \"{}\" is not a string of at most 16384 bytes", cut(k, 20));
        }
        if k.is_empty() || k.len() > 16 {
            bail!("{what} has a language \"{}\" that is no language's code", cut(k, 20));
        }
    }
    let texts: Vec<&str> = match v.as_str() {
        Some(s) => vec![s],
        None => members.iter().filter_map(|(_, m)| m.as_str()).collect(),
    };
    // (as the patch reader has it: one it refuses would lose every text of its patch)
    if texts.iter().any(|t| t.bytes().any(|c| (c < 0x20 && c != b'\n') || c == 0x7F)) {
        bail!("{what} holds a control character");
    }
    texts.iter().try_for_each(|t| tags_ok(t, what))
}

/// An object of path: value (a component's, a row's): each path a JSON pointer's parts.
fn paths_ok(v: Option<&Json>, what: &str) -> R {
    let Some(v) = v else { return Ok(()) };
    let Some(members) = v.as_object() else { bail!("{what} is an object of paths and values") };
    for (key, _) in members {
        let k = key.strip_prefix('/').unwrap_or(key);
        if k.is_empty() || k.contains("//") || k.ends_with('/') || k.len() > 256 {
            bail!("{what}'s path \"{}\" is not a path (parts between '/')", cut(key, 60));
        }
        if k.bytes().any(|c| c < 0x20 || c == b'"' || c == b'\\') {
            bail!("{what}'s path \"{}\" holds a character a path does not", cut(key, 60));
        }
    }
    Ok(())
}

/// The components an actor changes, adds and removes: each once, by its name without "Ref".
#[derive(Default)]
struct Seen(Vec<String>);

impl Seen {
    fn once(&mut self, r: &str, what: &str) -> R {
        let stem = ref_stem(r);
        if self.0.iter().any(|s| s == stem) {
            bail!("{what} names the component {stem} twice");
        }
        self.0.push(stem.to_owned());
        Ok(())
    }
}

/// An actor's components (and params), add, remove and scripts (`docs/modding/content.md#components`).
pub(super) fn kit_ok(d: &Json, what: &str) -> R {
    let mut seen = Seen::default();
    for list in ["params", "components"] {
        let Some(v) = d.get(list) else { continue };
        let Some(members) = v.as_object() else { bail!("{what}'s \"{list}\" is an object of components") };
        if members.len() > 64 {
            bail!("{what}'s \"{list}\" changes at most 64 components");
        }
        for (k, m) in members {
            if !ref_ok(k) {
                bail!("{what}'s {list}: \"{}\" is no component's reference (PouchContentRef)", cut(k, 40));
            }
            paths_ok(Some(m), &format!("{what}'s {list}.{}", cut(k, 40)))?;
            seen.once(k, what)?;
        }
    }
    let Some(add) = opt_list(d, "add", 32) else { bail!("{what}'s \"add\" is a list of at most 32 components") };
    for a in add {
        if a.as_object().is_none() {
            bail!("{what}'s \"add\" holds {{ ref, file }} or {{ ref, from }}");
        }
        only(a, &["ref", "file", "from", "set"], "a component added")?;
        let Some(r) = str_field(a, "ref").filter(|r| ref_ok(r)) else {
            bail!("{what}'s \"add\": \"ref\" is the component's reference (LiftableRef)");
        };
        if a.get("file").is_some() == a.get("from").is_some() {
            bail!(
                "{what}'s \"add\" of {r} has \"file\" (a component file of its pack) or \"from\" (an actor whose \
                 component it copies), one of them"
            );
        }
        if a.get("file").is_some() && !str_field(a, "file").is_some_and(|f| file_ok(f) && f.ends_with(".bgyml")) {
            bail!("{what}'s \"add\" of {r}: \"file\" is a .bgyml file of the pack (Component/...)");
        }
        if a.get("from").is_some() && !str_field(a, "from").is_some_and(game_name_ok) {
            bail!("{what}'s \"add\" of {r}: \"from\" is an actor's name");
        }
        if a.get("set").is_some() {
            if a.get("from").is_none() {
                bail!("{what}'s \"add\" of {r}: \"set\" changes the component of another actor (\"from\")");
            }
            paths_ok(a.get("set"), &format!("{what}'s \"add\" of {r}: \"set\""))?;
        }
        seen.once(r, what)?;
    }
    let Some(rem) = opt_list(d, "remove", 32) else { bail!("{what}'s \"remove\" is a list of at most 32 components") };
    for r in rem {
        let Some(r) = r.as_str().filter(|r| ref_ok(r)) else {
            bail!("{what}'s \"remove\" holds components' references (LiftableRef)");
        };
        seen.once(r, what)?;
    }
    let params = d.get("gameParams");
    if params.is_some_and(|p| p.as_object().is_none_or(|o| o.is_empty() || o.len() > 16)) {
        bail!("{what}'s \"gameParams\" is an object of 1 to 16 entries of its GameParameterTable");
    }
    for (k, v) in params.and_then(Json::as_object).unwrap_or_default() {
        if !game_name_ok(k) || k.len() >= 80 {
            bail!("{what}'s gameParams: \"{}\" is no entry's name (ShowItemReplaceEventParam)", cut(k, 40));
        }
        let entry = format!("{what}'s gameParams.{k}");
        if v.as_object().is_none() {
            bail!("{entry} is {{ from?, set? }}");
        }
        only(v, &["from", "set"], &entry)?;
        if v.get("from").is_some() && !str_field(v, "from").is_some_and(game_name_ok) {
            bail!("{entry}: \"from\" is the actor whose entry it copies");
        }
        if v.get("set").is_some_and(|s| s.as_object().is_none_or(|o| o.is_empty())) {
            bail!("{entry}: \"set\" is an object of paths inside the entry's file and their values");
        }
        if v.get("from").is_none() && v.get("set").is_none() {
            bail!("{entry} copies an entry (\"from\") or changes its own (\"set\"), or both");
        }
        paths_ok(v.get("set"), &format!("{entry}.set"))?;
    }
    // (an entry copied from another actor takes the place of what the actor's table names: never over a change of it)
    let table_paths = ["params", "components"]
        .into_iter()
        .filter_map(|list| d.get(list).and_then(Json::as_object))
        .flatten()
        .filter(|(r, _)| ref_stem(r) == "GameParameterTable")
        .flat_map(|(_, m)| m.as_object().unwrap_or_default())
        .map(|(path, _)| path.strip_prefix('/').unwrap_or(path));
    for path in table_paths {
        let mut parts = path.split('/');
        if let (Some("Components"), Some(name)) = (parts.next(), parts.next())
            && params.and_then(|p| p.get(name)).is_some_and(|v| v.get("from").is_some())
        {
            bail!(
                "{what} changes {path} of its GameParameterTable and has gameParams.{name} with \"from\": one of them"
            );
        }
    }
    if params.is_some() && rem.iter().any(|r| r.as_str().map(ref_stem) == Some("GameParameterTable")) {
        bail!("{what} takes its GameParameterTable away and has \"gameParams\": one of them");
    }
    let table = |a: &Json| str_field(a, "ref").map(ref_stem) == Some("GameParameterTable");
    if params.is_some() && d.get("add").and_then(Json::as_array).unwrap_or_default().iter().any(table) {
        bail!("{what} adds a GameParameterTable and has \"gameParams\": one of them (an entry's \"from\" copies it)");
    }
    let Some(scripts) = opt_list(d, "scripts", 16) else { bail!("{what}'s \"scripts\" is a list of at most 16 names") };
    for (i, s) in scripts.iter().enumerate() {
        let Some(s) = s.as_str().filter(|s| script_name_ok(s)) else {
            bail!("{what}'s \"scripts\" holds scripted components' names (\"mymod.Flee\": parts between '.')");
        };
        if scripts[..i].iter().any(|t| t.as_str() == Some(s)) {
            bail!("{what}'s \"scripts\" names {s} twice");
        }
    }
    Ok(())
}

/// A skin's image: a .png file of the mod's (its value, or its "file").
pub(super) fn skin_file(v: &Json) -> Option<&str> {
    v.as_str().or_else(|| str_field(v, "file"))
}

/// How a skin's image is encoded ("format"; "auto" when left out).
pub(super) fn skin_format(v: &Json) -> &str {
    str_field(v, "format").unwrap_or("auto")
}

/// An actor's "skin": an object of texture name: image, at most 32 (`docs/modding/assets.md`); its model's
/// project is `<word>_<id>`, which no model of the mod's may be named.
fn skin_ok(c: &Content, d: &Json, what: &str, id: &str) -> R {
    let Some(skin) = d.get("skin") else { return Ok(()) };
    let members = skin.as_object().unwrap_or_default();
    if skin.as_object().is_none() || members.is_empty() || members.len() > 32 {
        bail!("{what}'s \"skin\" is an object of 1 to 32 textures: {{ \"<texture name>\": \"<image>.png\" }}");
    }
    if d.get("model").is_some() {
        bail!("{what} has a \"model\" or a \"skin\", not both");
    }
    for (i, (k, m)) in members.iter().enumerate() {
        if !texture_name_ok(k) {
            bail!("{what}'s skin: \"{}\" is no texture's name (letters, digits, _ . and -)", cut(k, 60));
        }
        only(m, &["file", "format"], "a skin's texture")?;
        if !skin_file(m).is_some_and(|f| file_ok(f) && f.ends_with(".png")) {
            bail!("{what}'s skin of {} is a .png file in the mod's folder, or {{ file, format }}", cut(k, 60));
        }
        if opt_enum(m, "format", &["auto", "bc7", "rgba8"]).is_none() {
            bail!("{what}'s skin of {}: \"format\" is \"auto\", \"bc7\" or \"rgba8\"", cut(k, 60));
        }
        if members[..i].iter().any(|(o, _)| o == k) {
            bail!("{what}'s skin names {} twice", cut(k, 60));
        }
    }
    let project = format!("{}_{id}", c.word);
    if c.decls.iter().any(|e| e.kind == Kind::Model && e.name == project) {
        bail!("{what}'s skin would be the model {project}, a model of this mod's: another id");
    }
    Ok(())
}

/// An animation's file (its value, or its "file").
pub(super) fn anim_file(v: &Json) -> Option<&str> {
    v.as_str().or_else(|| str_field(v, "file"))
}

/// The game animation file an animation names (its "game": `Model/<name>.anim.bfres.zs`).
pub(super) fn anim_game(v: &Json) -> Option<&str> {
    v.as_object()?;
    str_field(v, "game")
}

/// The game actor whose animation files an animation names (its "from").
pub(super) fn anim_from(v: &Json) -> Option<&str> {
    v.as_object()?;
    str_field(v, "from")
}

/// The animation file the mod makes on the player's PC an animation names (its "made": `Model/<name>.anim.bfres.zs`).
pub(super) fn anim_made(v: &Json) -> Option<&str> {
    v.as_object()?;
    str_field(v, "made")
}

/// Whether an animation goes after the game's ("order": "last").
pub(super) fn anim_last(v: &Json) -> bool {
    str_field(v, "order") == Some("last")
}

/// An actor's "animations": animation files of the mod's (.anim.bfres or .anim.bfres.zs, or `{ file, order }`), each
/// served as `Model/<word>_<id>_A<n>.anim.bfres.zs`, one its animation files, patches or aliases make
/// (`{ made, order }`), or the game's (`{ game, order }` one file, `{ from, order }` another game actor's), at most 8,
/// put in its AnimationParam's AnimationResources and its ActorInfo row's, before the game's ("first", when left out)
/// or after them ("last").
fn anims_ok(c: &Content, d: &Json, what: &str) -> R {
    let Some(a) = d.get("animations") else { return Ok(()) };
    let list = a.as_array().unwrap_or_default();
    if a.as_array().is_none() || list.is_empty() || list.len() > 8 {
        bail!("{what}'s \"animations\" is a list of 1 to 8 animation files");
    }
    for l in ["params", "components"] {
        for (k, _) in d.get(l).and_then(Json::as_object).unwrap_or_default() {
            if ref_stem(k) == "Animation" {
                bail!(
                    "{what} changes its Animation component and has \"animations\": the animations go into that \
                     component, so one of them"
                );
            }
        }
    }
    // (the row's list too: "animations" adds to it, in step with the component's)
    for (k, _) in d.get("rows").and_then(|r| r.get("ActorInfo")).and_then(Json::as_object).unwrap_or_default() {
        let k = k.strip_prefix('/').unwrap_or(k);
        if k == "AnimationResources" || k.starts_with("AnimationResources/") {
            bail!(
                "{what} writes its ActorInfo row's AnimationResources and has \"animations\": the animations go into \
                 that list, so one of them"
            );
        }
    }
    for m in list {
        if m.as_object().is_some() {
            only(m, &["file", "game", "made", "from", "order"], "an animation")?;
            if ["file", "game", "made", "from"].into_iter().filter(|k| m.get(k).is_some()).count() > 1 {
                bail!("{what}'s animation has one of \"file\", \"game\", \"made\" and \"from\"");
            }
        }
        let f = if let Some(name) = anim_game(m).or_else(|| anim_from(m)) {
            if !game_name_ok(name) || names_a_word(name) {
                bail!(
                    "{what}'s animation \"{}\": \"game\" is the name of one of the game's animation files, \"from\" a \
                     game actor whose animation files it takes",
                    cut(name, 60)
                );
            }
            name
        } else if let Some(name) = anim_made(m) {
            let ours = c.decls.iter().any(|e| e.kind == Kind::AnimationFile && e.name == name);
            if !game_name_ok(name) || (names_a_word(name) && !ours) {
                bail!(
                    "{what}'s animation \"{}\": \"made\" is what animationFile() gave you, or the name of an animation \
                     file your mod makes on the player's PC (Model/<name>.anim.bfres.zs), without its folder \
                     and ending",
                    cut(name, 60)
                );
            }
            name
        } else if let Some(f) =
            anim_file(m).filter(|f| file_ok(f) && (f.ends_with(".anim.bfres") || f.ends_with(".anim.bfres.zs")))
        {
            f
        } else {
            bail!(
                "{what}'s animations are .anim.bfres (or .anim.bfres.zs) files in the mod's folder, or {{ file, order }}, \
                 {{ game, order }}, {{ made, order }} or {{ from, order }}"
            );
        };
        if opt_enum(m, "order", &["first", "last"]).is_none() {
            bail!("{what}'s animation {}: \"order\" is \"first\" (before the game's) or \"last\"", cut(leaf(f), 60));
        }
    }
    Ok(())
}

/// An actor's "commands": what each command its behaviour asks plays in the mod's actor, what another command does
/// (its name) or one clip (`{ clip }`, `":<id>"` one an animationFile of the actor's makes), at most
/// [`asb::COMMANDS_MAX`].
fn commands_ok(c: &Content, d: &Json, what: &str) -> R {
    let Some(v) = d.get("commands") else { return Ok(()) };
    let list = v.as_object().unwrap_or_default();
    if list.is_empty() || list.len() > asb::COMMANDS_MAX {
        bail!(
            "{what}'s \"commands\" is an object of 1 to {} of its commands, each with the command it plays as (\"Walk\") \
             or {{ clip }}",
            asb::COMMANDS_MAX
        );
    }
    for key in ["params", "components"] {
        if d.get(key).and_then(Json::as_object).unwrap_or_default().iter().any(|(k, _)| ref_stem(k) == "AS") {
            bail!("{what} changes its AS component and has \"commands\", which go into that file: one of them");
        }
    }
    let of = |a: &Json| str_field(a, "ref").or_else(|| a.as_str()).is_some_and(|r| ref_stem(r) == "AS");
    if ["add", "remove"].iter().any(|k| d.get(k).and_then(Json::as_array).unwrap_or_default().iter().any(of)) {
        bail!("{what} adds or removes its AS component and has \"commands\", which go into that file: one of them");
    }
    // (which clips it has is asked of the actor copied and the "animations")
    let clips = list.iter().any(|(_, play)| play.as_object().is_some());
    if clips && kit_names(d, "Animation") {
        bail!(
            "{what} changes, adds or removes its Animation component and has \"commands\" with a {{ clip }}: give it the \
             files with \"animations\" instead"
        );
    }
    let name_ok = |n: &str| !n.is_empty() && n.len() <= 127 && !n.bytes().any(|c| c < 0x20 || c == 0x7f);
    for (command, play) in list {
        if !name_ok(command) {
            bail!("{what}'s \"commands\": a command's name is 1 to 127 bytes");
        }
        let which = format!("{what}'s command {}", cut(command, 60));
        if let Some(other) = play.as_str() {
            if other == command {
                bail!("{which} is set to itself: leave it out to keep what it plays");
            }
            if !name_ok(other) {
                bail!("{which}: the command it plays as is a name of 1 to 127 bytes");
            }
            continue;
        }
        if play.as_object().is_none() {
            bail!("{which} is the name of the command it plays as, or {{ clip }}");
        }
        only(play, &["clip"], &which)?;
        match str_field(play, "clip") {
            Some(clip) if name_ok(clip) => command_clip(c, d, clip).map_err(|why| format!("{which}: {why}"))?,
            _ => bail!("{which}: \"clip\" is a clip's name, 1 to 127 bytes"),
        };
    }
    Ok(())
}

/// The name of the clip a command's `{ clip }` is: as it is, or for `":<id>"` the made name of the clip that one of
/// the `animationFile`s in the actor's "animations", or in those of the mod's own actors it copies, has under it.
pub(super) fn command_clip(c: &Content, d: &Json, clip: &str) -> R<String> {
    let Some(id) = clip.strip_prefix(':') else { return Ok(clip.to_owned()) };
    let mut files: Vec<&Decl> = Vec::new();
    let mut actor = Some(d);
    for _ in 0..=c.decls.len() {
        let Some(d) = actor else { break };
        for name in d.get("animations").and_then(Json::as_array).unwrap_or_default().iter().filter_map(anim_made) {
            let file = c.decls.iter().find(|e| e.kind == Kind::AnimationFile && e.name == name);
            files.extend(file.filter(|f| !files.iter().any(|g| g.name == f.name)));
        }
        actor = str_field(d, "from").and_then(|from| own_actor(c, from)).map(|e| &e.json);
    }
    let has = |e: &&Decl| clip_made(e, id).map(|name| (e.id.clone(), name));
    let found: Vec<(String, String)> = files.iter().filter_map(has).collect();
    match found.as_slice() {
        [(_, name)] => Ok(name.clone()),
        [] if files.is_empty() => bail!(
            "\"{}\" is a clip of an animationFile() in the actor's \"animations\", and it has none there",
            cut(clip, 60)
        ),
        [] => {
            let all: Vec<&str> = files.iter().map(|f| f.id.as_str()).collect();
            bail!("no clip of {} is \"{}\"", all.join(" or "), cut(id, 60))
        }
        [(a, _), (b, _), ..] => bail!("both {a} and {b} have a clip \"{}\": give one another \"id\"", cut(id, 60)),
    }
}

/// The name an `animationFile`'s clip has in the file made, by its "id", or by its name for one with none.
fn clip_made(e: &Decl, id: &str) -> Option<String> {
    let clips = e.json.get("clips").and_then(Json::as_array).unwrap_or_default();
    let one = clips.iter().find(|m| str_field(m, "id") == Some(id));
    let one = one.or_else(|| clips.iter().find(|m| m.get("id").is_none() && str_field(m, "clip") == Some(id)))?;
    Some(clip_name(e, one))
}

/// The name of an `animationFile`'s clip in the file made.
pub(super) fn clip_name(e: &Decl, m: &Json) -> String {
    let own = str_field(m, "id").map(|id| format!("{}_{id}", e.name));
    own.unwrap_or_else(|| str_field(m, "clip").unwrap_or_default().to_owned())
}

/// An item's icon file: its value, or its "file" (`shadow`: its "shadow", else its "file").
pub(super) fn icon_file(v: &Json, shadow: bool) -> Option<&str> {
    if let Some(s) = v.as_str() {
        return Some(s);
    }
    let s = if shadow { str_field(v, "shadow") } else { None };
    s.or_else(|| str_field(v, "file"))
}

/// An item's icon in the pause menu: a .png of the mod's, or `{ file, shadow }` (its shadow's image; the icon's own
/// when left out).
fn icon_ok(v: Option<&Json>) -> R {
    let Some(v) = v else { return Ok(()) };
    only(v, &["file", "shadow"], "an item's icon")?;
    for k in [false, true] {
        let f = icon_file(v, k);
        if !f.is_some_and(|f| file_ok(f) && f.ends_with(".png"))
            || (k && v.get("shadow").is_some_and(|s| s.as_str().is_none()))
        {
            bail!("an item's \"icon\" is a .png image in the mod's folder (\"icons/x.png\"), or {{ file, shadow }}");
        }
    }
    Ok(())
}

/// An item can share a native slot or name an independent slot within its mod.
fn slot_ok(v: Option<&Json>) -> R {
    let Some(v) = v else { return Ok(()) };
    if let Some(id) = v.get("id") {
        only(v, &["id"], "an item's slot")?;
        if !id.as_str().is_some_and(super::id_ok) {
            bail!("a slot id starts with a letter and contains up to 24 letters and digits");
        }
        return Ok(());
    }
    if v.get("page").is_some() || v.get("index").is_some() {
        bail!(
            "an item's \"slot\": a new slot of the pause menu is not yet (its layout's panes are the game's): \
             {{ with: <an actor of a slot> }} puts the item in that slot"
        );
    }
    // (another field gets this message, not only()'s, as the C's did)
    if only(v, &["with"], "an item's slot").is_err() || !str_field(v, "with").is_some_and(game_name_ok) {
        bail!("an item's \"slot\" is {{ with: <an actor of a slot of the pause menu> }} (\"Item_X\")");
    }
    Ok(())
}

/// The "model" an item, actor or changed actor names: one content.model or content.modelOf gave, declared before.
fn model_named_ok(c: &Content, d: &Json, what: &str) -> R {
    if d.get("model").is_some()
        && !str_field(d, "model")
            .is_some_and(|m| c.decls.iter().any(|e| matches!(e.kind, Kind::Model | Kind::ModelOf) && e.name == m))
    {
        bail!("{what}'s \"model\" is a model's name that content.model or content.modelOf gave, declared before it");
    }
    Ok(())
}

/// An actor's "rows": an object of tables, each an object of paths (PouchActorInfo only when `pouch`).
fn rows_ok(d: &Json, what: &str, pouch: bool, names: &str) -> R {
    let Some(rows) = d.get("rows") else { return Ok(()) };
    let Some(members) = rows.as_object() else { bail!("{what}'s \"rows\" is an object of tables") };
    for (k, m) in members {
        if !TABLES.contains(&k.as_str()) || (!pouch && k == "PouchActorInfo") {
            bail!("{what}'s rows: \"{}\" is not {names}", cut(k, 40));
        }
        paths_ok(Some(m), &format!("{what}'s rows.{}", cut(k, 40)))?;
    }
    Ok(())
}

/// The actors an actor's "holds" names for its hands, right and left ("" for none).
pub(super) fn holds_hands(h: &Json) -> [&str; 2] {
    ["right", "left"].map(|k| str_field(h, k).unwrap_or_default())
}

/// An actor's "holds": another game actor's (`{ from }`), or an actor for each hand (`{ right, left }`).
fn holds_ok(c: &Content, d: &Json, what: &str) -> R {
    let Some(h) = d.get("holds") else { return Ok(()) };
    if h.as_object().is_none() {
        bail!(
            "{what}'s \"holds\" is {{ right, left }} (an actor for each hand) or {{ from }} (what another actor holds)"
        );
    }
    only(h, &["from", "right", "left"], "what an actor holds")?;
    let hands = h.get("right").is_some() || h.get("left").is_some();
    if h.get("from").is_some() == hands {
        bail!(
            "{what}'s \"holds\" is {{ right, left }} (an actor for each hand) or {{ from }} (what another actor holds)"
        );
    }
    for k in ["from", "right", "left"] {
        let Some(v) = h.get(k) else { continue };
        let Some(name) = v.as_str().filter(|n| game_name_ok(n)) else {
            bail!("{what}'s \"holds\": \"{k}\" is an actor's game name");
        };
        if names_a_word(name) && (k == "from" || own_actor(c, name).is_none()) {
            bail!(
                "{what}'s \"holds\": \"{k}\" is the game's actor{}",
                if k == "from" { "" } else { " or one of this mod's, declared before it" }
            );
        }
    }
    if kit_names(d, "EquipmentUser") {
        bail!("{what} changes its EquipmentUser component itself: \"holds\" or its own changes, one of them");
    }
    Ok(())
}

/// The distances an actor's "range" gives, in the order of [`RANGE_KEYS`]: one number is for all it does (`active` and
/// `drawn`, its files read 100 sooner, as the game's own rows have it); drawn farther, its files are read 100 sooner.
pub(super) fn range_of(d: &Json) -> [Option<f64>; 3] {
    let Some(r) = d.get("range") else { return [None; 3] };
    if let Some(n) = r.as_f64() {
        return [Some(n), Some(n), Some(n + RANGE_AHEAD)];
    }
    let at = |k: &str| r.get(k).and_then(Json::as_f64);
    let (active, drawn, loaded) = (at("active"), at("drawn"), at("loaded"));
    [active, drawn, loaded.or(drawn.map(|n| n + RANGE_AHEAD))]
}

/// The ActorInfo fields [`range_of`] gives values of.
pub(super) const RANGE_KEYS: [&str; 3] = ["CalcRadius", "DisplayRadius", "LoadRadius"];
/// How much sooner than it is drawn the game reads an actor's files (its LoadRadius over its DisplayRadius).
const RANGE_AHEAD: f64 = 100.0;
/// The farthest a distance may be.
const RANGE_MAX: f64 = 2000.0;

/// An actor's "range": a distance, or distances by what happens there, and no row's field given twice.
fn range_ok(d: &Json, what: &str) -> R {
    let Some(r) = d.get("range") else { return Ok(()) };
    if r.as_f64().is_none() {
        if r.as_object().is_none_or(|m| m.is_empty()) {
            bail!("{what}'s \"range\" is a distance, or {{ active, drawn, loaded }}");
        }
        only(r, &["active", "drawn", "loaded"], "an actor's range")?;
        for (k, v) in r.as_object().unwrap_or_default() {
            if v.as_f64().is_none() {
                bail!("{what}'s \"range\": \"{k}\" is a distance, in the map's units");
            }
        }
    }
    let range = range_of(d);
    // (active and drawn at most RANGE_MAX; loaded, read sooner, RANGE_AHEAD more: a single 2000 reads its files at 2100)
    let [active, drawn, loaded] = range;
    if [active, drawn].iter().flatten().any(|n| !(1.0..=RANGE_MAX).contains(n))
        || loaded.is_some_and(|n| !(1.0..=RANGE_MAX + RANGE_AHEAD).contains(&n))
    {
        bail!(
            "{what}'s \"range\" is a distance from 1 to {RANGE_MAX}, in the map's units (\"loaded\" to {})",
            RANGE_MAX + RANGE_AHEAD
        );
    }
    if let Some(loaded) = loaded
        && [active, drawn].iter().flatten().any(|n| *n > loaded)
    {
        bail!("{what}'s \"range\": its files are read (\"loaded\") before it is drawn and active");
    }
    for (key, _) in RANGE_KEYS.iter().zip(range).filter(|(_, n)| n.is_some()) {
        row_once(d, what, "ActorInfo", key, "range")?;
    }
    Ok(())
}

/// A field of a row one of an actor's own fields (`by`) gives: not in its "rows" too.
fn row_once(d: &Json, what: &str, table: &str, key: &str, by: &str) -> R {
    // (a path's leading slash is the same path: the patch reader strips it)
    let has = |t: &Json| t.as_object().is_some_and(|m| m.iter().any(|(k, _)| k.trim_start_matches('/') == key));
    if d.get("rows").and_then(|r| r.get(table)).is_some_and(has) {
        bail!("{what}'s {table} row has {key} by \"{by}\" and by \"rows\": one of them");
    }
    Ok(())
}

/// A character's "name": its text, or `false` for none.
fn name_ok(d: &Json, what: &str) -> R {
    let Some(n) = d.get("name") else { return Ok(()) };
    if *n == Json::Bool(false) {
        return row_once(d, what, "GameActorInfo", "HasSpeakerName", "name");
    }
    localized_ok(Some(n), &format!("{what}'s name"))?;
    row_once(d, what, "ActorInfo", "ActorName", "name")?;
    row_once(d, what, "GameActorInfo", "HasSpeakerName", "name")
}

// ---- the kinds

fn actor_ok(c: &Content, d: &Json, item: bool) -> R<String> {
    const ACTOR: &[&str] = &[
        "id",
        "from",
        "params",
        "rows",
        "model",
        "skin",
        "mesh",
        "animations",
        "commands",
        "components",
        "add",
        "remove",
        "gameParams",
        "scripts",
        "name",
        "holds",
        "range",
        "talk",
    ];
    const ITEM: &[&str] = &[
        "id",
        "from",
        "params",
        "rows",
        "model",
        "skin",
        "mesh",
        "animations",
        "components",
        "add",
        "remove",
        "gameParams",
        "scripts",
        "name",
        "description",
        "getMessage",
        "lateName",
        "pouch",
        "icon",
        "slot",
    ];
    let what = if item { "an item" } else { "an actor" };
    only(d, if item { ITEM } else { ACTOR }, what)?;
    let id = str_field(d, "id").unwrap_or_default();
    let Some(from) = str_field(d, "from").filter(|f| game_name_ok(f)) else {
        bail!("{what}'s \"from\" names the actor it copies (letters, digits and _)");
    };
    // (a copy of one of the mod's own actors copies one declared before it: never itself, nor one that copies it)
    if from.split('_').any(|p| p == c.word) && own_actor(c, from).is_none() {
        bail!(
            "{what}'s \"from\" {} is no actor of this mod's declared before it: it copies a game actor, or one this \
             mod declared earlier",
            cut(from, 63)
        );
    }
    model_named_ok(c, d, what)?;
    if d.get("talk").is_some_and(|t| !t.as_str().is_some_and(game_name_ok)) {
        bail!("{what}'s \"talk\" names the EventSetting row its talk is (letters, digits and _)");
    }
    if d.get("talk").is_some() && kit_names(d, "AISchedule") {
        bail!(
            "{what} has a \"talk\", which is its AISchedule component's: its own change of that or its talk, one of them"
        );
    }
    // (its category: what it copies' first part)
    let cat = match from.find('_') {
        Some(at) if at > 0 => &from[..at],
        _ => "Mod",
    };
    // A pickup can sort after Pouch_ rows without changing the actor its pack and rows copy.
    let cat = match d.get("lateName") {
        None | Some(Json::Bool(false)) => cat,
        Some(Json::Bool(true)) if cat == "Obj" => "Zed",
        Some(Json::Bool(true)) => bail!("an item's lateName requires an Obj_ actor"),
        Some(_) => bail!("an item's lateName is a boolean"),
    };
    if cat.len() + 1 + 9 + 1 + id.len() >= NAME {
        bail!("{what}'s name would be over 63 bytes: a shorter id (the actor it copies starts \"{cat}_\")");
    }
    let name = format!("{cat}_{}_{id}", c.word);
    kit_ok(d, what)?;
    skin_ok(c, d, what, id)?;
    if let Some(mesh) = d.get("mesh") {
        if mesh.as_object().is_none() {
            bail!("{what}'s mesh is {{ file, shape }}");
        }
        only(mesh, &["file", "shape"], "a static mesh")?;
        if !str_field(mesh, "file").is_some_and(|p| file_ok(p) && p.ends_with(".lsmesh"))
            || !str_field(mesh, "shape").is_some_and(texture_name_ok)
        {
            bail!("{what}'s mesh needs a .lsmesh file and a template shape name (letters, digits, _ . -)");
        }
        if d.get("model").is_some() {
            bail!("{what} has a model or a mesh, not both");
        }
        if c.decls.iter().any(|e| e.kind == Kind::Model && e.id == id) {
            bail!("{what}'s mesh model name is already declared");
        }
    }
    anims_ok(c, d, what)?;
    commands_ok(c, d, what)?;
    let names = if item { "ActorInfo or GameActorInfo or PouchActorInfo" } else { "ActorInfo or GameActorInfo" };
    rows_ok(d, what, item, names)?;
    if !item {
        name_ok(d, what)?;
        holds_ok(c, d, what)?;
        range_ok(d, what)?;
    }
    if item {
        localized_ok(d.get("name"), "an item's name")?;
        localized_ok(d.get("description"), "an item's description")?;
        localized_ok(d.get("getMessage"), "an item's getMessage")?;
        paths_ok(d.get("pouch"), "an item's pouch")?;
        if d.get("rows").and_then(|r| r.get("PouchActorInfo")).is_some() && d.get("pouch").is_some() {
            bail!("an item's pouch row is \"pouch\" or rows.PouchActorInfo, not both");
        }
        icon_ok(d.get("icon"))?;
        slot_ok(d.get("slot"))?;
        if let Some(id) = d.get("slot").and_then(|s| str_field(s, "id"))
            && c.decls
                .iter()
                .any(|e| e.kind == Kind::Item && e.json.get("slot").and_then(|s| str_field(s, "id")) == Some(id))
        {
            bail!("the item slot {id} is already assigned in this mod");
        }
    }
    Ok(name)
}

/// A model's texture: its file (a string, or `{ file, format, srgb }`).
pub(super) fn model_texture_file(t: &Json) -> Option<&str> {
    t.as_str().or_else(|| str_field(t, "file"))
}

/// The texture a model's texture file is: its file name without .bntx.zs or .png.
pub(super) fn texture_name_of(f: &str) -> &str {
    let l = leaf(f);
    l.strip_suffix(".bntx.zs").or_else(|| l.strip_suffix(".png")).unwrap_or(l)
}

fn model_ok(c: &Content, d: &Json) -> R<String> {
    if d.get("gltf").is_some() {
        return gltf_model_ok(c, d);
    }
    only(d, &["id", "file", "textures"], "a model")?;
    if !str_field(d, "file").is_some_and(|f| file_ok(f) && f.ends_with(".bfres.zs")) {
        bail!("a model's \"file\" is its .bfres.zs file in the mod's folder (\"models/x.bfres.zs\")");
    }
    let Some(list) = opt_list(d, "textures", 64) else { bail!("a model's \"textures\" is a list of at most 64 files") };
    for (i, t) in list.iter().enumerate() {
        let f = model_texture_file(t);
        let png = f.is_some_and(|f| f.ends_with(".png"));
        only(t, &["file", "format", "srgb"], "a model's texture")?;
        let Some(f) = f.filter(|f| file_ok(f) && (png || (t.as_str().is_some() && f.ends_with(".bntx.zs")))) else {
            bail!(
                "a model's textures are .bntx.zs files in the mod's folder, or .png images (\"x.png\" or {{ file, \
                 format, srgb }})"
            );
        };
        let l = leaf(f);
        if !(l.starts_with(c.word.as_str()) && l.as_bytes().get(9) == Some(&b'_')) {
            bail!(
                "a model's texture file is named {}_<name>{}, so it is no game texture and no other mod's (\"{}\")",
                c.word,
                if png { ".png" } else { ".bntx.zs" },
                cut(l, 60)
            );
        }
        if opt_enum(t, "format", &["bc7", "rgba8"]).is_none() {
            bail!("a model's texture {}: \"format\" is \"bc7\" or \"rgba8\"", cut(l, 60));
        }
        if opt_bool(t, "srgb").is_none() {
            bail!("a model's texture {}: \"srgb\" is true (colour) or false (data: normals, masks)", cut(l, 60));
        }
        let a = texture_name_of(f);
        if list[..i].iter().filter_map(model_texture_file).any(|u| texture_name_of(u) == a) {
            bail!("a model names the texture {} twice", cut(a, 60));
        }
    }
    let id = str_field(d, "id").unwrap_or_default();
    let name = format!("{}_{id}", c.word);
    if let Some(e) = c
        .decls
        .iter()
        .find(|e| e.kind.packed() && (e.json.get("skin").is_some() || e.json.get("mesh").is_some()) && e.id == id)
    {
        bail!("a model's name {name} is the skin of this mod's {} {} already: another id", e.kind.name(), e.id);
    }
    Ok(name)
}

/// A model made of a glTF of the mod's (`{ id, gltf, from, skin? }`, docs/modding/assets.md#models-from-gltf): the mesh
/// put in a copy of the game model `from` names (an actor's, or `<project>.<fmdb>`), drawn in its material; its
/// `skin` the images in place of that model's textures.
fn gltf_model_ok(c: &Content, d: &Json) -> R<String> {
    let what = "a glTF model";
    one_of(d, &["id", "gltf", "from", "wears", "gameTextures", "skin", "color"], what)?;
    if d.get("color").is_some() && str_field(d, "color").and_then(hex_color).is_none() {
        bail!("a glTF model's \"color\" is its vertices' colour, \"#rrggbb\" or \"#rrggbbaa\" (\"#dbc7a3\")");
    }
    if let Some(g) = d.get("gameTextures") {
        let tex = |t: &Json| t.as_str().is_some_and(|t| !t.is_empty() && t.len() < 128 && game_name_ok(t));
        let ok = g.as_object().is_some_and(|o| {
            !o.is_empty()
                && o.len() <= crate::assets::SKINS
                && o.iter().all(|(k, v)| !k.is_empty() && k.len() < 128 && game_name_ok(k) && tex(v))
        });
        if !ok {
            bail!(
                "a glTF model's \"gameTextures\" names, for textures of the copied model's, the game's textures its \
                 material samples instead ({{\"Road_Kakariko_Soil_A_Alb\": \"CmnTex_Map_CityPartsWoodA_Alb\"}}; at most 32)"
            );
        }
    }
    if d.get("wears").is_some()
        && !str_field(d, "wears").is_some_and(|t| !t.is_empty() && t.len() < 128 && game_name_ok(t))
    {
        bail!("a glTF model's \"wears\" is a texture of the copied model's (CmnTex_Rock_Goron_Block_T_Alb)");
    }
    if !str_field(d, "gltf").is_some_and(|f| file_ok(f) && (f.ends_with(".glb") || f.ends_with(".gltf"))) {
        bail!("a model's \"gltf\" is a .glb (or .gltf) file in the mod's folder (\"models/x.glb\")");
    }
    // (each part a game name: a model's project and fmdb are each up to NAME, so the pair is longer than one, as the
    // Fire Temple's Land_FireTemple_PavingStone_A.Land_FireTemple_Common_PavingStone_A_04)
    let from = str_field(d, "from").filter(|of| {
        let (a, b) = of.split_once('.').unwrap_or((of, of));
        game_name_ok(a) && game_name_ok(b) && !names_a_word(of)
    });
    if from.is_none() {
        bail!(
            "a glTF model's \"from\" is the game model whose material it is drawn in: a game actor's name \
             (Land_Kakariko_FlagStone_A_05) or a model's <project>.<fmdb>"
        );
    }
    let id = str_field(d, "id").unwrap_or_default();
    skin_ok(c, d, what, id)?;
    let name = format!("{}_{id}", c.word);
    // (an actor's skin and its static mesh are each served as the model of that name)
    if let Some(e) = c
        .decls
        .iter()
        .find(|e| e.kind.packed() && (e.json.get("skin").is_some() || e.json.get("mesh").is_some()) && e.id == id)
    {
        bail!("a model's name {name} is the skin or mesh of this mod's {} {} already: another id", e.kind.name(), e.id);
    }
    let members = |k: &str| d.get(k).and_then(Json::as_object).unwrap_or_default();
    if let Some((t, _)) = members("gameTextures").iter().find(|(t, _)| members("skin").iter().any(|(s, _)| s == t)) {
        bail!(
            "a glTF model's {} is in both \"skin\" and \"gameTextures\": an image of the mod's or a game texture",
            cut(t, 60)
        );
    }
    Ok(name)
}

/// A game model by name: `{"of": an actor's name, or a model's "<project>" or "<project>.<fmdb>"}`; read from the
/// player's copy when the outputs are made.
fn modelof_ok(d: &Json) -> R<String> {
    only(d, &["of"], "a modelOf")?;
    let of = str_field(d, "of");
    let ok = of.is_some_and(|of| {
        of.len() < NAME && {
            let (a, b) = of.split_once('.').unwrap_or((of, of));
            game_name_ok(a) && game_name_ok(b)
        }
    });
    let Some(of) = of.filter(|_| ok) else {
        bail!(
            "content.modelOf takes an actor's name (Enemy_Octorok) or a model's (Item_Harp_Sheik, or \
             <project>.<fmdb>): letters, digits and _, at most 63 bytes"
        );
    };
    if names_a_word(of) {
        bail!("content.modelOf(\"{of}\") names a mod's own: it takes the game's actors and models");
    }
    Ok(of.to_owned())
}

/// A changed game actor (`{ actor, model, skin, components, add, remove, gameParams, rows, animations, commands, sounds }`:
/// actor()'s kit on the game's own actor's pack, under its own name, and another's sounds); `own_id`: the stage's own
/// for it, "C" and the FNV-1a 32 of the actor's name.
fn change_actor_ok(c: &Content, d: &Json, own_id: &mut String) -> R<String> {
    const KNOWN: &[&str] = &[
        "actor",
        "model",
        "skin",
        "components",
        "add",
        "remove",
        "gameParams",
        "rows",
        "animations",
        "commands",
        "holds",
        "range",
        "sounds",
    ];
    let what = "a changed actor";
    only(d, KNOWN, what)?;
    let Some(actor) = str_field(d, "actor").filter(|a| game_name_ok(a)) else {
        bail!("a changed actor's \"actor\" is the game's actor it changes (letters, digits and _)");
    };
    if names_a_word(actor) {
        bail!(
            "content.changeActor changes the game's own actors: {actor} is a mod's (a mod's own is changed in its \
             actor())"
        );
    }
    if c.decls.iter().any(|e| e.kind == Kind::ChangeActor && e.name == actor) {
        bail!("{actor} is changed by this mod already: one changeActor an actor, with all its changes");
    }
    if count(d) < 2 {
        bail!(
            "a changed actor changes something: \"model\", \"skin\", \"components\", \"add\", \"remove\", \"rows\", \
             \"animations\", \"commands\", \"holds\", \"range\", \"sounds\" or \"gameParams\""
        );
    }
    model_named_ok(c, d, what)?;
    let id = format!("C{:08x}", crate::fnv::hash32(actor.as_bytes()));
    kit_ok(d, what)?;
    skin_ok(c, d, what, &id)?;
    anims_ok(c, d, what)?;
    commands_ok(c, d, what)?;
    rows_ok(d, what, true, "ActorInfo, GameActorInfo or PouchActorInfo")?;
    holds_ok(c, d, what)?;
    range_ok(d, what)?;
    sounds_ok(d, actor)?;
    *own_id = id;
    Ok(actor.to_owned())
}

/// The game's actor a changed actor's `sounds` plays the sound set of: `sounds` itself, or its `"use"`.
pub(super) fn sounds_use(d: &Json) -> Option<&str> {
    let v = d.get("sounds")?;
    v.as_str().or_else(|| str_field(v, "use"))
}

/// A changed actor's `sounds`: the game's actor whose sound set it plays, its own set's sounds where that one has none,
/// or `{ use, own?, voices?, keep?, drop?, skip?, map? }`, which of its own it keeps, which of the other's no trigger
/// plays, and which of its own it plays as the other's sounds
/// (`docs/modding/content.md#sounds-of-another-actor`).
fn sounds_ok(d: &Json, actor: &str) -> R {
    let Some(v) = d.get("sounds") else { return Ok(()) };
    if let Some(m) = v.as_object() {
        let known = ["use", "own", "voices", "keep", "drop", "skip", "map"];
        if let Some((k, _)) = m.iter().find(|(k, _)| !known.contains(&k.as_str())) {
            bail!(
                "{actor}'s \"sounds\" has \"use\", \"own\", \"voices\", \"keep\", \"drop\", \"skip\" and \"map\", \
                 not \"{}\"",
                cut(k, 40)
            );
        }
        if v.get("voices").is_some_and(|o| o.as_str().and_then(crate::patch::Voices::of).is_none()) {
            bail!(
                "{actor}'s \"sounds\": \"voices\" is \"own\" (its own voice lines where its own sounds play) or \
                 \"theirs\" (only the other's voice lines, but those \"keep\" or \"map\" names)"
            );
        }
        let map_ok = |l: &Json| {
            l.as_object().is_some_and(|o| {
                o.len() <= crate::patch::SOUND_NAMES_MAX
                    && o.iter().all(|(k, t)| {
                        crate::patch::sound_name_ok(k)
                            && t.as_str().is_some_and(|t| crate::patch::sound_name_ok(t) && !t.contains('*'))
                    })
            })
        };
        if v.get("map").is_some_and(|l| !map_ok(l)) {
            bail!(
                "{actor}'s \"sounds\": \"map\" is an object of at most {} of its own sound names (`*` any run of \
                 characters), each with the sound of \"use\" it plays in their place (a name, no `*`; `sounds(actor)` \
                 lists an actor's)",
                crate::patch::SOUND_NAMES_MAX
            );
        }
        if v.get("own").is_some_and(|o| o.as_str().and_then(crate::patch::Own::of).is_none()) {
            bail!(
                "{actor}'s \"sounds\": \"own\" is \"moves\" (its own sounds for the moments the other has none for), \
                 \"all\" (for every trigger the other lacks, both may play at once) or \"none\""
            );
        }
        for k in ["keep", "drop", "skip"] {
            let names_ok = |l: &Json| {
                l.as_array().is_some_and(|a| {
                    a.len() <= crate::patch::SOUND_NAMES_MAX
                        && a.iter().all(|x| x.as_str().is_some_and(crate::patch::sound_name_ok))
                })
            };
            if v.get(k).is_some_and(|l| !names_ok(l)) {
                bail!(
                    "{actor}'s \"sounds\": \"{k}\" is a list of at most {} sound names (`*` any run of characters; \
                     `sounds(actor)` lists an actor's)",
                    crate::patch::SOUND_NAMES_MAX
                );
            }
        }
    }
    let Some(of) = sounds_use(d).filter(|s| game_name_ok(s)) else {
        bail!(
            "a changed actor's \"sounds\" is the game's actor whose sounds it plays (letters, digits and _), or \
             {{ use, own?, voices?, keep?, drop?, skip?, map? }}"
        );
    };
    if names_a_word(of) {
        bail!("{actor}'s \"sounds\": {of} is a mod's actor, which has the sounds of the game's actor it copies");
    }
    if of == actor {
        bail!("{actor}'s \"sounds\" names another actor than itself");
    }
    // (the sound set its SLink names: one in place of its own, none of its own kept; "sounds" keeps it, so the SLink
    // stays the game's: its UserName unchanged (by any spelling of its path), the component neither replaced by a file
    // or another actor's, added, nor removed)
    let is_slink = |r: &str| r == "SLink" || r == "SLinkRef";
    let names_user = |v: &Json| {
        v.as_object().is_none_or(|m| {
            m.iter().any(|(k, _)| {
                let k = k.trim_start_matches('/');
                k == "UserName" || k.starts_with("UserName/")
            })
        })
    };
    let changed = (d.get("components").and_then(Json::as_object))
        .is_some_and(|m| m.iter().any(|(k, v)| is_slink(k) && names_user(v)));
    let list = |f: &str| d.get(f).and_then(Json::as_array).unwrap_or_default();
    let removed = list("remove").iter().any(|x| x.as_str().is_some_and(is_slink));
    let added = list("add").iter().any(|a| str_field(a, "ref").is_some_and(is_slink));
    if changed || removed || added {
        bail!(
            "{actor}: \"sounds\" or its SLink's UserName changed, or the SLink replaced, added or removed, not both \
             (\"sounds\" plays {of}'s and keeps its own for what {of}'s has none of)"
        );
    }
    Ok(())
}

pub(super) fn number_list(v: Option<&Json>, n: usize) -> bool {
    v.and_then(Json::as_array)
        .is_some_and(|a| a.len() == n && a.iter().all(|m| m.as_f64().is_some_and(|x| (-1e7..=1e7).contains(&x))))
}

/// A map's name as a declaration gives it: the game's word for it (`SomeVillage`, its two ages' maps), and for a map of no
/// age its name, with its folder where that is another (`DreamWorld/SomeStage`).
pub(super) fn map_name_ok(map: &str, age: Option<&str>) -> bool {
    match map.split_once('/') {
        None => game_name_ok(map),
        Some((folder, name)) => age == Some("none") && game_name_ok(folder) && game_name_ok(name),
    }
}

/// The files of a map's placements a declaration is in, a child's first: `age` child, adult, both (when left out), or
/// none (a map of no age has one).
pub(super) fn map_files(map: &str, age: Option<&str>, layer: Option<&str>) -> Vec<String> {
    if age == Some("none") {
        let (folder, name) = map.split_once('/').unwrap_or((map, map));
        let layer = if layer == Some("static") { "Static" } else { "Dynamic" };
        return vec![format!("Banc/{folder}/{name}_{layer}.bcett.byml.zs")];
    }
    let of = |adult: bool| place_file(map, adult, layer);
    match age {
        Some("child") => vec![of(false)],
        Some("adult") => vec![of(true)],
        _ => vec![of(false), of(true)],
    }
}

/// The map file a placement goes into, for its age (`adult`) and layer.
fn place_file(map: &str, adult: bool, layer: Option<&str>) -> String {
    let age = if adult { "Adult" } else { "Child" };
    let layer = if layer == Some("static") { "Static" } else { "Dynamic" };
    format!("Banc/{map}/{map}_{age}_{layer}.bcett.byml.zs")
}

fn place_ok(c: &Content, d: &Json) -> R<String> {
    const KNOWN: &[&str] = &[
        "id",
        "map",
        "actor",
        "position",
        "rotation",
        "scale",
        "params",
        "age",
        "layer",
        "name",
        "when",
        "createRange",
        "bakeable",
        "links",
        "logic",
        "solid",
        "navmesh",
    ];
    one_of(d, KNOWN, "a placement")?;
    let (age, layer) = (str_field(d, "age"), str_field(d, "layer"));
    let Some(map) = str_field(d, "map").filter(|m| map_name_ok(m, age)) else {
        bail!("a placement's \"map\" is a map's name (SomeField)");
    };
    super::maps::own_map_age_ok(c, d, "a placement")?;
    let Some(actor) = str_field(d, "actor").filter(|a| game_name_ok(a)) else {
        bail!("a placement's \"actor\" is an actor's game name");
    };
    if let Some(at) = actor.find("_M")
        && !c.decls.iter().any(|e| e.kind.is_actor() && e.name == actor)
    {
        // (a name with another mod's word after its category: "<cat>_M<8 hex>_...")
        let rest = &actor.as_bytes()[at..];
        let hex =
            rest.len() >= 11 && rest[10] == b'_' && rest[2..10].iter().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
        if hex && actor[at + 1..at + 10] != c.word {
            bail!("a placement's actor \"{}\" is another mod's: a mod places its own and the game's", cut(actor, 63));
        }
    }
    if !number_list(d.get("position"), 3) {
        bail!("a placement's \"position\" is [x, y, z]");
    }
    if d.get("rotation").is_some() && !number_list(d.get("rotation"), 3) {
        bail!("a placement's \"rotation\" is [x, y, z] in degrees");
    }
    if d.get("scale").is_some() && !number_list(d.get("scale"), 3) {
        bail!("a placement's \"scale\" is [x, y, z]");
    }
    if d.get("params").is_some_and(|p| p.as_object().is_none()) {
        bail!("a placement's \"params\" is an object (its Dynamic)");
    }
    if d.get("age").is_some() && !matches!(age, Some("child" | "adult" | "both" | "none")) {
        bail!("a placement's \"age\" is \"child\", \"adult\" or \"both\", or \"none\" (a map of no age)");
    }
    if d.get("layer").is_some() && !matches!(layer, Some("dynamic" | "static")) {
        bail!("a placement's \"layer\" is \"dynamic\" or \"static\"");
    }
    if d.get("createRange").is_some_and(|n| !n.as_f64().is_some_and(|n| (0.0..=RANGE_MAX).contains(&n))) {
        bail!("a placement's \"createRange\" is how much farther away it is made, 0 to {RANGE_MAX}");
    }
    if d.get("bakeable").is_some_and(|b| b.as_bool().is_none()) {
        bail!("a placement's \"bakeable\" is true (the map's baked light has it, by its placement id) or false");
    }
    if let Some(s) = d.get("solid") {
        if s.as_bool().is_none() {
            bail!("a placement's \"solid\" is false (Link walks through it) or true (the game's own shape of it)");
        }
        if !c.decls.iter().any(|e| e.kind == Kind::Map && e.name == map) {
            bail!("a placement's \"solid\" is for a map of the mod's own, made with map() before it");
        }
    }
    if let Some(n) = d.get("navmesh") {
        if n.as_str().and_then(crate::collision::scenery::Word::of).is_none() {
            bail!(
                "a placement's \"navmesh\" is \"whole\" (characters have its shape as it is) or \"none\" (they do not know \
                 of it)"
            );
        }
        if !c.decls.iter().any(|e| e.kind == Kind::Map && e.name == map) {
            bail!("a placement's \"navmesh\" is for a map of the mod's own, made with map() before it");
        }
        if d.get("solid").and_then(Json::as_bool) == Some(false) {
            bail!("a placement that is not solid has no \"navmesh\": it is in nobody's way");
        }
    }
    if d.get("name").is_some_and(|n| !n.as_str().is_some_and(game_name_ok)) {
        bail!("a placement's \"name\" is its own name in the map (letters, digits and _)");
    }
    when_ok(c, d, "a placement's \"when\"")?;
    let files = map_files(map, age, layer);
    // (a link or a logic module's part: a placement of this mod's declared before, in the same files, or one of the
    // game's, looked for in the player's game as the outputs are made: super::logic)
    let beside = |v: &Json, what: &str| -> R {
        let Some(id) = v.as_str().filter(|s| placement_id(s).is_some()) else {
            bail!("{what} is a placement: place()'s result, or one of the game's by its id (content.read.placements)");
        };
        let Some(own) = own_place(c, id) else { return Ok(()) };
        let (a, l) = (str_field(&own.json, "age"), str_field(&own.json, "layer"));
        if map_files(str_field(&own.json, "map").unwrap_or_default(), a, l) != files {
            bail!("{what} is in the same map, age and layer as the placement");
        }
        Ok(())
    };
    if let Some(ls) = d.get("links") {
        let what = "a placement's \"links\"";
        let Some(ls) = ls.as_array().filter(|l| (1..=LINKS).contains(&l.len())) else {
            bail!("{what} is a list of 1 to {LINKS} placements");
        };
        for l in ls {
            if l.as_object().is_some() {
                one_of(l, &["to", "name", "kind"], "a placement's link")?;
                for key in ["name", "kind"] {
                    if l.get(key).is_some() && !str_field(l, key).is_some_and(game_name_ok) {
                        bail!("a placement's link: \"{key}\" is a word of the game's (\"Reference\" when left out)");
                    }
                }
            }
            beside(link_to(l), &format!("each of {what}"))?;
        }
        let one = |l: &Json| {
            let name = l.get("name").and_then(Json::as_str).unwrap_or("Reference");
            (link_to(l).as_str().and_then(placement_id), name.to_owned())
        };
        if ls.iter().enumerate().any(|(i, l)| ls[..i].iter().any(|b| one(b) == one(l))) {
            bail!("{what} has one placement twice (none of the game's does)");
        }
    }
    if let Some(g) = d.get("logic") {
        let what = "a placement's \"logic\"";
        if g.as_object().is_none() {
            bail!("{what} is {{ module, as, parts }}");
        }
        if layer != Some("static") {
            bail!("{what} goes with \"layer\": \"static\": a map's AI groups are in its static file");
        }
        one_of(g, &["module", "as", "parts"], what)?;
        if str_field(g, "module").and_then(module_base).is_none() {
            bail!("{what}: \"module\" is a game logic module's name, ending in _ and 4 hex digits (SomeDoorSet_de9c)");
        }
        let Some(part) = str_field(g, "as").filter(|a| part_ok(a)) else {
            bail!("{what}: \"as\" is the placement's part in the module (DoorLocator_Dungeon_2733)");
        };
        let parts = g.get("parts").and_then(Json::as_object);
        if g.get("parts").is_some() && parts.is_none_or(|p| p.len() > PARTS) {
            bail!("{what}: \"parts\" is {{ part: placement }}, at most {PARTS} of the module's other parts");
        }
        for (k, v) in parts.into_iter().flatten() {
            if !part_ok(k) || k == part {
                bail!(
                    "{what}: a part is the module's name of it (ChainLockLocator_Door_48e3), not the placement's own"
                );
            }
            beside(v, &format!("{what}'s part {}", cut(k, 63)))?;
            // (none of the game's groups has one placement in two parts: a slip that leaves a part tied to nothing)
            let id = v.as_str().and_then(placement_id);
            let same = |o: &Json| o.as_str().and_then(placement_id) == id;
            if let Some((other, _)) = parts.into_iter().flatten().take_while(|(o, _)| o != k).find(|(_, o)| same(o)) {
                bail!("{what}: the parts {} and {} are one placement: each is its own", cut(other, 63), cut(k, 63));
            }
        }
    }
    Ok(format!("0x{:016x}", place_hash(&c.mod_id, &files[0], str_field(d, "id").unwrap_or_default())))
}

/// The most links a placement has.
const LINKS: usize = 64;
/// The most parts a logic module has besides the placement's own (the game's have 142).
const PARTS: usize = 256;

/// A part's name in a logic module; one of a module inside it by its path (`_44cc/Door_1111`).
fn part_ok(part: &str) -> bool {
    part.split('/').all(game_name_ok)
}

/// The placement a link names: the link itself, or its `to`.
pub(super) fn link_to(l: &Json) -> &Json {
    l.get("to").unwrap_or(l)
}

/// A logic module's folder: its name less its `_` and 4 hex digits (`SomeDoorSet` of `SomeDoorSet_de9c`), `None` when
/// the name is not one.
pub(super) fn module_base(m: &str) -> Option<&str> {
    let (base, tail) = m.rsplit_once('_')?;
    let hex = tail.len() == 4 && tail.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
    (hex && game_name_ok(m) && !base.is_empty()).then_some(base)
}

/// A thing's `when`, the flag it is there by (`{ flag, not }`), when it has one.
pub(super) fn when_ok(c: &Content, d: &Json, what: &str) -> R {
    let Some(w) = d.get("when") else { return Ok(()) };
    if w.as_object().is_none() {
        bail!("{what} is {{ flag, not }}");
    }
    one_of(w, &["flag", "not"], what)?;
    when_flag_ok(c, w.get("flag"), what)?;
    if w.get("not").is_some_and(|n| n.as_bool().is_none()) {
        bail!("{what}: \"not\" is true (there while the flag is clear) or false");
    }
    Ok(())
}

/// A placement's `when` flag: a bool, the game's by its name or one of this mod's declared before it (`":Id"`).
fn when_flag_ok(c: &Content, v: Option<&Json>, what: &str) -> R {
    let Some(flag) = v.and_then(Json::as_str).filter(|f| flag_ref_ok(f)) else {
        bail!("{what}: a flag is a bool: the game's by its name, or a content flag (\":Id\")");
    };
    // (another mod's flag is not known here to be a bool: the game's by its name, checked as the game starts, or this
    // mod's)
    if flag.split_once(':').is_some_and(|(owner, _)| !owner.is_empty() && owner != c.mod_id) {
        bail!("{what}: a flag is the game's by its name or this mod's (\":Id\"), not another mod's");
    }
    own_flag_ok(c, flag, what)
}

/// A placement's id as items.checked and content.read.placements give it: 16 hex digits, "0x" before them or not;
/// `None` when not (or 0).
pub(super) fn placement_id(s: &str) -> Option<u64> {
    let h = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    if h.len() != 16 || !h.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(h, 16).ok().filter(|&v| v != 0)
}

/// A map's file of placements as the host's reader names it: `Banc/<folder>/<map>_Dynamic.bcett.byml.zs` or
/// `_Static`.
fn change_file_ok(f: &str) -> bool {
    let Some(rest) = f.strip_prefix("Banc/") else { return false };
    let Some((folder, base)) = rest.split_once('/') else { return false };
    if folder.is_empty()
        || folder.len() > 63
        || base.contains('/')
        || !folder.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        return false;
    }
    ["_Dynamic.bcett.byml.zs", "_Static.bcett.byml.zs"].iter().any(|end| {
        base.strip_suffix(end).is_some_and(|stem| {
            !stem.is_empty() && stem.len() <= 63 && stem.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
    })
}

/// A change of one of the game's placements: its actor (Gyaml) and some of its parameters (Dynamic).
fn change_ok(d: &Json) -> R<String> {
    only(d, &["file", "placement", "actor", "params"], "a change")?;
    if !str_field(d, "file").is_some_and(change_file_ok) {
        bail!(
            "a change's \"file\" is the placement's map file, as read.placements gives it \
             (Banc/<folder>/<map>_Dynamic.bcett.byml.zs or _Static)"
        );
    }
    let Some(id) = str_field(d, "placement").and_then(placement_id) else {
        bail!("a change's \"placement\" is the placement's id: 16 hex digits (as content.read.placements gives it)");
    };
    let actor = str_field(d, "actor");
    if d.get("actor").is_some() && !actor.is_some_and(game_name_ok) {
        bail!("a change's \"actor\" is an actor's game name");
    }
    let params = d.get("params");
    if params.is_some_and(|p| p.as_object().is_none()) {
        bail!("a change's \"params\" is an object (keys of its Dynamic)");
    }
    for (k, m) in params.and_then(Json::as_object).unwrap_or_default() {
        if !game_name_ok(k) {
            bail!("a change's params are keys of letters, digits and _ (\"{}\" is not)", cut(k, 40));
        }
        if !matches!(m, Json::String(_) | Json::Number(_) | Json::Bool(_)) {
            bail!("a change's param \"{}\" is a string, a number or a boolean", cut(k, 40));
        }
    }
    if actor.is_none() && params.is_none_or(|p| count(p) == 0) {
        bail!("a change changes something: \"actor\", \"params\" or both");
    }
    Ok(format!("0x{id:016x}"))
}

/// What a walker does at a path's point before it walks on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Stop<'a> {
    /// Seconds it waits.
    pub(super) wait: f64,
    /// The animation it plays meanwhile (its actor's own name for one).
    pub(super) animation: Option<&'a str>,
    /// Degrees about y it turns to, standing on the point.
    pub(super) face: Option<f64>,
}

/// A path's points' stops, a point each (checked by [`path_ok`]): `None` where the walker walks through.
pub(super) fn path_stops(d: &Json) -> Vec<Option<Stop<'_>>> {
    fn stop(p: &Json) -> Option<Stop<'_>> {
        let wait = p.get("wait")?.as_f64()?;
        Some(Stop { wait, animation: str_field(p, "animation"), face: p.get("face").and_then(Json::as_f64) })
    }
    d.get("points").and_then(Json::as_array).unwrap_or_default().iter().map(stop).collect()
}

/// An angle about y in degrees, as a placement's rotation has one.
fn degrees_ok(v: &Json) -> bool {
    v.as_f64().is_some_and(|a| (-360.0..=360.0).contains(&a))
}

/// A path's point: `[x, y, z]`, or `{ at: [x, y, z], corner, wait, animation, face }`.
fn path_point(v: &Json) -> Option<Knot> {
    let (at, corner) = match v {
        Json::Object(_) => (v.get("at"), v.get("corner") == Some(&Json::Bool(true))),
        _ => (Some(v), false),
    };
    if !number_list(at, 3) {
        return None;
    }
    let a = at?.as_array()?;
    Some(Knot { at: [a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?], corner })
}

/// A path's points (checked by [`path_ok`]; a point that is not one is left out).
pub(super) fn path_knots(d: &Json) -> Vec<Knot> {
    d.get("points").and_then(Json::as_array).unwrap_or_default().iter().filter_map(path_point).collect()
}

/// Whether a path is a circuit ("closed": true).
pub(super) fn path_closed(d: &Json) -> bool {
    d.get("closed") == Some(&Json::Bool(true))
}

/// The map files a path's rail goes into, for its age: the static ones (where the game keeps its rails), a child's
/// first.
pub(super) fn path_files(d: &Json) -> Vec<String> {
    let (map, age) = (str_field(d, "map").unwrap_or_default(), str_field(d, "age"));
    map_files(map, age, Some("static"))
}

/// A path through a map (`{ id, map, age, points, closed, curve }`): one of the game's Guide rails, made of the mod's
/// waypoints.
fn path_ok(c: &Content, d: &Json) -> R<String> {
    only(d, &["id", "map", "age", "points", "closed", "curve"], "a path")?;
    const POINT: &str = "[x, y, z], or { at: [x, y, z], corner, wait, animation, face }";
    if !str_field(d, "map").is_some_and(|m| map_name_ok(m, str_field(d, "age"))) {
        bail!("a path's \"map\" is a map's name (SomeVillage)");
    }
    if opt_enum(d, "age", &["child", "adult", "both", "none"]).is_none() {
        bail!("a path's \"age\" is \"child\", \"adult\" or \"both\", or \"none\" (a map of no age)");
    }
    super::maps::own_map_age_ok(c, d, "a path")?;
    if opt_bool(d, "closed").is_none() {
        bail!("a path's \"closed\" is true (a circuit: its last point leads back to its first) or false");
    }
    if opt_enum(d, "curve", &["smooth", "straight"]).is_none() {
        bail!("a path's \"curve\" is \"smooth\" (a curve through its points) or \"straight\"");
    }
    let closed = path_closed(d);
    let Some(list) = d.get("points").and_then(Json::as_array) else {
        bail!("a path's \"points\" is a list of points: {POINT}");
    };
    if list.len() < if closed { 3 } else { 2 } || list.len() > PATH_POINTS {
        bail!("a path has 2 to {PATH_POINTS} points (a closed one 3 or more)");
    }
    let mut knots = Vec::with_capacity(list.len());
    for (i, p) in list.iter().enumerate() {
        if p.as_object().is_some() {
            only(p, &["at", "corner", "wait", "animation", "face"], "a path's point")?;
            if opt_bool(p, "corner").is_none() {
                bail!("a path's point {}: \"corner\" is true (the curve does not round it) or false", i + 1);
            }
            if p.get("wait").is_some_and(|w| !w.as_f64().is_some_and(|w| w > 0.0 && w <= PATH_WAIT)) {
                bail!(
                    "a path's point {}: \"wait\" is the seconds a walker stands there, above 0 to {PATH_WAIT}",
                    i + 1
                );
            }
            if p.get("animation").is_some_and(|a| !a.as_str().is_some_and(game_name_ok)) {
                bail!(
                    "a path's point {}: \"animation\" is the walker's own name for what it does while it waits \
                     (letters, digits and _)",
                    i + 1
                );
            }
            if p.get("face").is_some_and(|a| !degrees_ok(a)) {
                bail!(
                    "a path's point {}: \"face\" is the way it stands there, in degrees about y (-360 to 360)",
                    i + 1
                );
            }
            if p.get("wait").is_none() && (p.get("animation").is_some() || p.get("face").is_some()) {
                bail!("a path's point {}: \"animation\" and \"face\" go with \"wait\"", i + 1);
            }
        }
        let Some(k) = path_point(p) else {
            bail!("a path's point {} is {POINT}", i + 1);
        };
        knots.push(k);
    }
    let n = knots.len();
    for i in 0..if closed { n } else { n - 1 } {
        let j = (i + 1) % n;
        let apart = curve::distance(knots[i].at, knots[j].at);
        if apart < PATH_SPACING {
            bail!(
                "a path's points {} and {} are {:.2} apart: two points that follow each other are at least \
                 {PATH_SPACING} apart",
                i + 1,
                j + 1,
                apart
            );
        }
    }
    let files = path_files(d);
    let id = str_field(d, "id").unwrap_or_default();
    Ok(format!("0x{:016x}", path_hash(&c.mod_id, files.first().map_or("", String::as_str), id)))
}

/// A patrol's gait: "walk" when left out.
pub(super) fn patrol_gait(d: &Json) -> &str {
    str_field(d, "gait").unwrap_or("walk")
}

/// One thing a routine's walker does: a path walked, or a place gone to, from an hour on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Action<'a> {
    /// When it starts, hour and minute (`None`: the one action of a routine, at every hour).
    pub(super) at: Option<(u32, u32)>,
    /// The path walked (its id).
    pub(super) walk: Option<&'a str>,
    /// The place gone to.
    pub(super) go: Option<[f64; 3]>,
    /// How it stands at the place, in degrees about y.
    pub(super) face: Option<f64>,
    /// What it does at the place.
    pub(super) animation: Option<&'a str>,
    /// At a run.
    pub(super) run: bool,
    /// It goes home: to the schedule's `home`, and is gone till its next action.
    pub(super) home: bool,
    /// It sleeps at the schedule's `bed`.
    pub(super) sleep: bool,
    /// It is put there at once, not walking.
    pub(super) warp: bool,
    /// What it holds in its hands (`true`) or put out of sight (`false`); the game's own way when `None`.
    pub(super) holds: Option<bool>,
}

/// A time of day: `"6:30"`, `"18:00"` or `"7"`, or a whole number of hours.
fn clock(v: &Json) -> Option<(u32, u32)> {
    if let Some(h) = v.as_f64() {
        return (h.fract() == 0.0 && (0.0..24.0).contains(&h)).then_some((h as u32, 0));
    }
    let (h, m) = v.as_str()?.split_once(':').unwrap_or((v.as_str()?, "0"));
    let digits = |s: &str, max: usize| (1..=max).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_digit());
    if !digits(h, 2) || !digits(m, 2) {
        return None;
    }
    let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

/// A routine's actions in their order (a patrol's one walk, a schedule's `actions`), checked by its declaration.
pub(super) fn routine_actions(kind: Kind, d: &Json) -> Vec<Action<'_>> {
    if kind == Kind::Patrol {
        let run = patrol_gait(d) == "run";
        let holds = d.get("holds").and_then(Json::as_bool);
        return vec![Action {
            at: None,
            walk: str_field(d, "path"),
            go: None,
            face: None,
            animation: None,
            run,
            home: false,
            sleep: false,
            warp: false,
            holds,
        }];
    }
    d.get("actions").and_then(Json::as_array).unwrap_or_default().iter().map(action_of).collect()
}

/// An action of a schedule, checked by its declaration.
fn action_of(a: &Json) -> Action<'_> {
    let go = a.get("go").and_then(Json::as_array).filter(|g| g.len() == 3);
    Action {
        at: a.get("at").and_then(clock),
        walk: str_field(a, "walk"),
        go: go.map(|g| std::array::from_fn(|k| g[k].as_f64().unwrap_or(0.0))),
        face: a.get("face").and_then(Json::as_f64),
        animation: str_field(a, "animation"),
        run: patrol_gait(a) == "run",
        holds: a.get("holds").and_then(Json::as_bool),
        home: is(a, "home"),
        sleep: is(a, "sleep"),
        warp: is(a, "warp"),
    }
}

/// Whether `key` is true.
fn is(d: &Json, key: &str) -> bool {
    d.get(key) == Some(&Json::Bool(true))
}

/// A state of a schedule: the day it is while a flag is set (`not`: while it is clear).
pub(super) struct State<'a> {
    pub(super) flag: &'a str,
    pub(super) not: bool,
    pub(super) actions: Vec<Action<'a>>,
}

/// A schedule's states, in their order.
pub(super) fn routine_states(d: &Json) -> Vec<State<'_>> {
    let states = d.get("states").and_then(Json::as_array).unwrap_or_default();
    states
        .iter()
        .map(|s| State {
            flag: str_field(s, "flag").unwrap_or_default(),
            not: is(s, "not"),
            actions: s.get("actions").and_then(Json::as_array).unwrap_or_default().iter().map(action_of).collect(),
        })
        .collect()
}

/// A schedule's `home` or `bed`: where, and the way it faces there.
pub(super) fn routine_spot(d: &Json, key: &str) -> Option<([f64; 3], Option<f64>)> {
    let spot = d.get(key)?;
    let at = spot.get("at").and_then(Json::as_array).filter(|a| a.len() == 3)?;
    Some((std::array::from_fn(|k| at[k].as_f64().unwrap_or(0.0)), spot.get("face").and_then(Json::as_f64)))
}

/// The door of a schedule's `home`: its placement's id.
pub(super) fn routine_door(d: &Json) -> Option<u64> {
    d.get("home").and_then(|h| str_field(h, "door")).and_then(placement_id)
}

/// The map file a schedule is in: its placement's, its path's and its places'.
pub(super) fn schedule_file(d: &Json) -> String {
    map_files(str_field(d, "map").unwrap_or_default(), str_field(d, "age"), Some("static")).swap_remove(0)
}

/// Whether an actor's kit names the component `stem` (changed, added or taken away).
pub(super) fn kit_names(d: &Json, stem: &str) -> bool {
    let changed = ["params", "components"]
        .iter()
        .any(|l| d.get(l).and_then(Json::as_object).unwrap_or_default().iter().any(|(k, _)| ref_stem(k) == stem));
    let added = d.get("add").and_then(Json::as_array).unwrap_or_default().iter();
    let removed = d.get("remove").and_then(Json::as_array).unwrap_or_default().iter();
    changed
        || added.filter_map(|a| str_field(a, "ref")).any(|r| ref_stem(r) == stem)
        || removed.filter_map(Json::as_str).any(|r| ref_stem(r) == stem)
}

/// The actor of this mod's that a routine names (a new actor or item, by its game name).
pub(super) fn own_actor<'c>(c: &'c Content, actor: &str) -> Option<&'c Decl> {
    c.decls.iter().find(|e| e.kind.is_actor() && e.name == actor)
}

/// The placement of this mod's that a routine names (by its id).
pub(super) fn own_place<'c>(c: &'c Content, placement: &str) -> Option<&'c Decl> {
    c.decls.iter().find(|e| e.kind == Kind::Place && e.name == placement)
}

/// Who walks a routine (`what`: "a patrol", "a schedule") in the map file `file`: its actor and its placement, the
/// game's or this mod's own (a placement in that file). The placement's id.
fn walker_ok(c: &Content, d: &Json, what: &str, file: &str, kind: Kind) -> R<String> {
    let Some(actor) = str_field(d, "actor").filter(|a| game_name_ok(a)) else {
        bail!(
            "{what}'s \"actor\" is the actor that is placed there: the game's (Npc_SomeVillager), or one this mod's actor() gave"
        );
    };
    if names_a_word(actor) {
        if own_actor(c, actor).is_none() {
            bail!("{what}'s actor \"{}\" is another mod's: a mod schedules its own and the game's", cut(actor, 63));
        }
        // (the mod's actors it is a copy of too: its schedule starts from what they made of the game actor's)
        let mut at = actor;
        while let Some(own) = own_actor(c, at) {
            if kit_names(&own.json, "AISchedule") {
                let whose = if at == actor { String::new() } else { format!(" is a copy of {at}, which") };
                bail!(
                    "{what}'s actor {actor}{whose} changes its AISchedule component itself: {what} or its own changes, \
                     one of them"
                );
            }
            at = str_field(&own.json, "from").unwrap_or_default();
        }
    }
    let Some(id) = str_field(d, "placement").and_then(placement_id) else {
        bail!(
            "{what}'s \"placement\" is the id of the actor's placement in the map: 16 hex digits (as \
             content.read.placements gives it, or content.place)"
        );
    };
    let name = format!("0x{id:016x}");
    if let Some(p) = own_place(c, &name) {
        let placed = str_field(&p.json, "actor").unwrap_or_default();
        if placed != actor {
            bail!("{what}'s placement {name} is this mod's placement of {}, not of {actor}", cut(placed, 63));
        }
        let (age, layer) = (str_field(&p.json, "age"), str_field(&p.json, "layer"));
        let its = map_files(str_field(&p.json, "map").unwrap_or_default(), age, layer);
        if !matches!(age, Some("child" | "adult" | "none")) || its != [file] {
            bail!(
                "{what}'s placement {name} is not in the map's file of rails ({file}): a placement that walks is \
                 placed with layer \"static\" and one age"
            );
        }
    }
    for e in c.decls.iter().filter(|e| e.kind.is_routine()) {
        if e.name == name {
            bail!("the placement {name} has a patrol or a schedule already: one a placement");
        }
        if str_field(&e.json, "actor") != Some(actor) {
            continue;
        }
        // (the schedule is the actor's: every placement of it has the same day)
        if e.kind != Kind::Patrol || kind != Kind::Patrol {
            bail!("{actor} has a patrol or a schedule already: its schedule is one for all its placements");
        }
        if patrol_gait(&e.json) != patrol_gait(d) {
            bail!(
                "{actor} patrols at a {} already: its schedule is one gait for all its placements",
                patrol_gait(&e.json)
            );
        }
        if patrol_holds(c, actor, &e.json) != patrol_holds(c, actor, d) {
            bail!("{actor} patrols already, with another \"holds\": its schedule is one for all its placements");
        }
    }
    Ok(name)
}

/// What a patrol's walkers hold as its schedule will say: its own "holds", else in hand for an actor of the mod's that
/// was given something to hold (as `Content::routines` fills it), else left to the game's own schedule (`None`).
fn patrol_holds(c: &Content, actor: &str, d: &Json) -> Option<bool> {
    d.get("holds")
        .and_then(Json::as_bool)
        .or_else(|| own_actor(c, actor).is_some_and(|a| a.json.get("holds").is_some()).then_some(true))
}

/// A patrol (`{ path, actor, placement, gait }`): a placed character walking one of the mod's paths at every hour,
/// its actor's schedule made the walk.
fn patrol_ok(c: &Content, d: &Json) -> R<String> {
    only(d, &["path", "actor", "placement", "gait", "holds"], "a patrol")?;
    let path = str_field(d, "path").and_then(|p| c.decls.iter().find(|e| e.kind == Kind::Path && e.name == p));
    let Some(path) = path else {
        bail!("a patrol's \"path\" is a path's id that content.path gave, declared before it");
    };
    if !matches!(str_field(&path.json, "age"), Some("child" | "adult" | "none")) {
        bail!(
            "a patrol's path is of one age (\"child\" or \"adult\"; \"none\" in a map of no age): the placement that \
             walks it is in one of the map's files"
        );
    }
    if opt_enum(d, "gait", &["walk", "run"]).is_none() {
        bail!("a patrol's \"gait\" is \"walk\" or \"run\"");
    }
    if d.get("holds").is_some_and(|h| h.as_bool().is_none()) {
        bail!("a patrol's \"holds\" is true (in its hands) or false (out of sight)");
    }
    let file = path_files(&path.json).into_iter().next().unwrap_or_default();
    walker_ok(c, d, "a patrol", &file, Kind::Patrol)
}

/// What a schedule's lists of actions have in common: the path they walk, the places they go to, and whether they go
/// home or sleep.
#[derive(Default)]
struct Days<'c> {
    walked: Option<&'c str>,
    places: usize,
    home: bool,
    sleep: bool,
}

/// A schedule (`{ actor, placement, map, age, actions, states, home, bed }`): a placed character's day. Each action
/// walks a path, goes to a place, goes home or sleeps, from its hour until the next one's; a state's day is in place of
/// it while a flag is set.
fn schedule_ok(c: &Content, d: &Json) -> R<String> {
    only(d, &["actor", "placement", "map", "age", "actions", "states", "home", "bed"], "a schedule")?;
    if !str_field(d, "map").is_some_and(|m| map_name_ok(m, str_field(d, "age"))) {
        bail!("a schedule's \"map\" is a map's name (SomeVillage)");
    }
    if !matches!(str_field(d, "age"), Some("child" | "adult" | "none")) {
        bail!(
            "a schedule's \"age\" is \"child\" or \"adult\" (\"none\" in a map of no age): the placement is in one of \
             the map's files"
        );
    }
    super::maps::own_map_age_ok(c, d, "a schedule")?;
    let file = schedule_file(d);
    let mut days = Days::default();
    if d.get("actions").is_some() || d.get("states").is_none() {
        actions_ok(c, d, &file, &mut days, "a schedule's")?;
    }
    if let Some(v) = d.get("states") {
        let Some(states) = v.as_array().filter(|l| (1..=SCHEDULE_STATES).contains(&l.len())) else {
            bail!("a schedule's \"states\" is a list of 1 to {SCHEDULE_STATES} states: {{ flag, not, actions }}");
        };
        for (i, s) in states.iter().enumerate() {
            let what = format!("a schedule's state {}", i + 1);
            if s.as_object().is_none() {
                bail!("{what} is {{ flag, not, actions }}");
            }
            only(s, &["flag", "not", "actions"], "a schedule's state")?;
            let Some(flag) = str_field(s, "flag").filter(|f| flag_ref_ok(f)) else {
                bail!("{what}: \"flag\" is a bool flag: the game's by its name, or a content flag (\":Id\")");
            };
            own_flag_ok(c, flag, &what)?;
            if s.get("not").is_some_and(|n| n.as_bool().is_none()) {
                bail!("{what}: \"not\" is true (while the flag is clear) or false");
            }
            actions_ok(c, s, &file, &mut days, &format!("{what}'s"))?;
        }
    }
    for (key, used) in [("home", days.home), ("bed", days.sleep)] {
        let Some(spot) = d.get(key) else {
            if used {
                let how = if key == "home" { "home: true" } else { "sleep: true" };
                bail!("a schedule with {{ {how} }} has \"{key}\": {{ at: [x, y, z] }}");
            }
            continue;
        };
        let known: &[&str] = if key == "home" { &["at", "face", "door"] } else { &["at", "face", "inBed"] };
        if spot.as_object().is_none() || !number_list(spot.get("at"), 3) {
            bail!("a schedule's \"{key}\" is {{ at: [x, y, z] }}");
        }
        only(spot, known, &format!("a schedule's \"{key}\""))?;
        if spot.get("face").is_some_and(|f| !degrees_ok(f)) {
            bail!("a schedule's \"{key}\": \"face\" is the way it stands there, in degrees about y (-360 to 360)");
        }
        if spot.get("door").is_some() && routine_door(d).is_none() {
            bail!("a schedule's \"home\": \"door\" is a placement's id in the map (16 hex digits, or content.place's)");
        }
        if spot.get("inBed").is_some_and(|b| b.as_bool().is_none()) {
            bail!("a schedule's \"bed\": \"inBed\" is true (under its covers) or false");
        }
        if !used {
            bail!(
                "a schedule's \"{key}\" is where an action of it goes ({{ home: true }}, {{ sleep: true }}): none does"
            );
        }
    }
    walker_ok(c, d, "a schedule", &file, Kind::Schedule)
}

/// A flag named as content names one: a game's name, `":Id"` or `"owner/name:Id"`.
pub(super) fn flag_ref_ok(f: &str) -> bool {
    !f.is_empty()
        && f.len() < 256
        && f.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'/' | b'-'))
        && crate::evfl::flag_name("a/b", f).is_some()
}

/// A flag of this mod's own (`":Id"`) is a bool declared before it.
pub(super) fn own_flag_ok(c: &Content, flag: &str, what: &str) -> R {
    // (`":Id"`, or the mod's own id before the colon: the same flag, so the same check; another mod's or the game's is
    // not read here)
    let Some((owner, id)) = flag.split_once(':') else { return Ok(()) };
    if !owner.is_empty() && crate::plan::word(owner) != c.word {
        return Ok(());
    }
    if !c.decls.iter().any(|e| e.kind == Kind::Flag && e.id == id && str_field(&e.json, "kind") == Some("bool")) {
        bail!("{what}: \"{flag}\" is no bool flag of this mod's, declared before it");
    }
    Ok(())
}

/// One list of actions: a schedule's own (`whose`: "a schedule's"), or a state's ("a schedule's state 2's").
fn actions_ok<'c>(c: &'c Content, d: &Json, file: &str, days: &mut Days<'c>, whose: &str) -> R {
    let list = d.get("actions").and_then(Json::as_array).filter(|l| (1..=SCHEDULE_ACTIONS).contains(&l.len()));
    let Some(list) = list else {
        bail!(
            "{whose} \"actions\" is a list of 1 to {SCHEDULE_ACTIONS} actions: {{ at, walk }} or {{ at, go, face, \
             animation }}"
        );
    };
    let mut last = None::<(u32, u32)>;
    for (i, a) in list.iter().enumerate() {
        let n = i + 1;
        let what = format!("{whose} action {n}");
        if a.as_object().is_none() {
            bail!("{what} is {{ at, walk }} or {{ at, go, face, animation }}");
        }
        only(
            a,
            &["at", "walk", "go", "home", "sleep", "face", "animation", "gait", "holds", "warp"],
            "a schedule's action",
        )?;
        for key in ["home", "sleep", "warp"] {
            if a.get(key).is_some_and(|v| *v != Json::Bool(true)) {
                bail!("{what}: \"{key}\" is true, or left out");
            }
        }
        if ["walk", "go", "home", "sleep"].iter().filter(|k| a.get(k).is_some()).count() != 1 {
            bail!("{what} has \"walk\" (a path) or \"go\" (a place), one of them, or \"home\" or \"sleep\"");
        }
        if a.get("walk").is_some() {
            let path = str_field(a, "walk").and_then(|p| c.decls.iter().find(|e| e.kind == Kind::Path && e.name == p));
            let Some(path) = path else {
                bail!("{what}: \"walk\" is a path's id that content.path gave, declared before it");
            };
            if path_files(&path.json) != [file] {
                bail!("{what}: its path is not of the schedule's map and age alone ({file})");
            }
            if days.walked.is_some_and(|w| w != path.name) {
                bail!("a schedule walks one path, the rail its placement names: action {n} walks another");
            }
            days.walked = Some(path.name.as_str());
        } else if a.get("go").is_some() {
            if !number_list(a.get("go"), 3) {
                bail!("{what}: \"go\" is the place it goes to, [x, y, z]");
            }
            days.places += 1;
            if days.places > SCHEDULE_PLACES {
                bail!("a schedule goes to at most {SCHEDULE_PLACES} places");
            }
        }
        days.home |= is(a, "home");
        days.sleep |= is(a, "sleep");
        if a.get("go").is_none() && (a.get("face").is_some() || (a.get("animation").is_some() && !is(a, "sleep"))) {
            bail!(
                "{what}: \"face\" goes with \"go\" (a path's points have their own; a home's and a bed's are \"face\" in the schedule's \"home\" and \"bed\"), and \"animation\" with \"go\" or \"sleep\""
            );
        }
        if a.get("warp").is_some() && a.get("walk").is_some() {
            bail!("{what}: \"warp\" goes with a place, not with a path");
        }
        if a.get("face").is_some_and(|f| !degrees_ok(f)) {
            bail!("{what}: \"face\" is the way it stands there, in degrees about y (-360 to 360)");
        }
        if a.get("animation").is_some_and(|x| !x.as_str().is_some_and(game_name_ok)) {
            bail!("{what}: \"animation\" is the actor's own name for what it does there (letters, digits and _)");
        }
        if opt_enum(a, "gait", &["walk", "run"]).is_none() {
            bail!("{what}: \"gait\" is \"walk\" or \"run\"");
        }
        if a.get("holds").is_some_and(|h| h.as_bool().is_none()) {
            bail!("{what}: \"holds\" is true (in its hands) or false (out of sight)");
        }
        if list.len() == 1 {
            if a.get("at").is_some() {
                if whose == "a schedule's" {
                    bail!("a schedule of one action holds at every hour: it has no \"at\"");
                }
                bail!("{whose} one action holds at every hour: it has no \"at\"");
            }
            continue;
        }
        let Some(at) = a.get("at").and_then(clock) else {
            bail!("{what}: \"at\" is when it starts, as \"6:30\" or \"18:00\" (0:00 to 23:59)");
        };
        if last.is_some_and(|l| at <= l) {
            bail!("{whose} actions are in the order of their hours: action {n} starts no later than the one before it");
        }
        last = Some(at);
    }
    Ok(())
}

/// A tree's source, `AI/<name>.<kind>.ainb`: its `<kind>.ainb` ("action.root.ainb").
fn tree_rest(from: &str) -> Option<&str> {
    let name = from.strip_prefix("AI/")?;
    if name.contains('/') || !from.ends_with(".ainb") || !file_ok(from) {
        return None;
    }
    let dot = name.find('.')?;
    // (the dot after a name of its own, and before ".ainb")
    (dot > 0 && 3 + dot < from.len() - 5).then(|| &name[dot + 1..])
}

fn whole_in(v: &Json, max: f64) -> bool {
    v.as_f64().is_some_and(|n| n >= 0.0 && n < max && n.fract() == 0.0)
}

fn short_name(v: &Json) -> bool {
    v.as_str().is_some_and(|s| !s.is_empty() && s.len() < 128)
}

/// A tree's node: its index (a whole number), its name or a new node's id (a string), or `{"command": its index or
/// name}`.
fn node_ref_ok(v: Option<&Json>) -> bool {
    let Some(v) = v else { return false };
    if v.as_object().is_some() {
        return count(v) == 1 && v.get("command").is_some_and(|c| whole_in(c, 4096.0) || short_name(c));
    }
    whole_in(v, 65536.0) || short_name(v)
}

/// A value of a tree's change: a number, a bool, a string or [x, y, z].
fn value_ok(v: Option<&Json>) -> bool {
    match v {
        Some(Json::Number(_) | Json::String(_) | Json::Bool(_)) => true,
        Some(Json::Array(a)) => a.len() == 3 && a.iter().all(|e| e.as_f64().is_some()),
        _ => false,
    }
}

/// One of a tree's new nodes (its `add[i]`): its fields' shapes (what they name is checked against the player's
/// game's schema when the pack is made).
fn add_ok(d: &Json, i: usize, ids: &mut Vec<String>) -> R {
    const KNOWN: &[&str] = &["id", "kind", "class", "params", "inputs", "children", "cases", "default", "weights"];
    const KINDS: [&str; 5] = ["sequence", "simultaneous", "selector.bool", "selector.int", "selector.random"];
    let w = format!("a tree's add[{i}]");
    if d.as_object().is_none() {
        bail!("{w} is a new node: {{ id, kind or class, ... }}");
    }
    only(d, KNOWN, &w)?;
    let Some(id) = str_field(d, "id").filter(|id| super::id_ok(id)) else {
        bail!("{w} has \"id\": a letter, then letters and digits, at most {ID}");
    };
    if ids.iter().any(|x| x == id) {
        bail!("{w}: the id {id} is there twice");
    }
    ids.push(id.to_owned());
    let k = str_field(d, "kind").and_then(|kind| KINDS.iter().position(|x| *x == kind));
    let (has_kind, has_class) = (d.get("kind").is_some(), d.get("class").is_some());
    if has_kind == has_class
        || (has_kind && k.is_none())
        || (has_class && !str_field(d, "class").is_some_and(|c| !c.is_empty() && c.len() <= 127))
    {
        bail!(
            "{w} has a \"kind\" (sequence, simultaneous, selector.bool, selector.int, selector.random) or a \"class\" \
             (one of the game's), not both"
        );
    }
    for (pk, field) in [(false, "params"), (true, "inputs")] {
        let Some(o) = d.get(field) else { continue };
        let members = o.as_object().unwrap_or_default();
        if o.as_object().is_none() || members.len() > 64 {
            bail!("{w}'s \"{field}\" is an object of at most 64 names and values");
        }
        for (key, v) in members {
            if key.is_empty() || key.len() > 127 || !value_ok(Some(v)) {
                let which = if pk { "input" } else { "parameter" };
                bail!("{w}'s {which} {} is a number, a bool, a string or [x, y, z]", cut(key, 40));
            }
        }
    }
    let (ch, cases, def, weights) = (d.get("children"), d.get("cases"), d.get("default"), d.get("weights"));
    if (cases.is_some() || def.is_some()) && k != Some(3) {
        bail!("{w}: \"cases\" and \"default\" are a selector.int's");
    }
    if weights.is_some() && k != Some(4) {
        bail!("{w}: \"weights\" are a selector.random's");
    }
    match k {
        Some(0 | 1 | 4) => {
            let Some(list) = ch.and_then(Json::as_array).filter(|l| (1..=255).contains(&l.len())) else {
                bail!("{w}'s \"children\" is a list of 1 to 255 nodes");
            };
            if !list.iter().all(|e| node_ref_ok(Some(e))) {
                bail!("{w}'s children are nodes: an index, a name or id, or {{\"command\": n}}");
            }
            if let Some(weights) = weights {
                let ok = weights.as_array().is_some_and(|ws| {
                    ws.len() == list.len() && ws.iter().all(|e| e.as_f64().is_some_and(|n| n > 0.0 && n <= 3.4e38))
                });
                if !ok {
                    bail!("{w}'s \"weights\" are one number above 0 a child");
                }
            }
        }
        Some(2) => {
            let ok = ch.is_some_and(|c| count(c) == 2 && node_ref_ok(c.get("true")) && node_ref_ok(c.get("false")));
            if !ok {
                bail!("{w}'s \"children\" is {{ true: <node>, false: <node> }}");
            }
        }
        Some(3) => {
            if ch.is_some() {
                bail!("{w}: a selector.int's children are its \"cases\" and \"default\"");
            }
            let Some(list) =
                cases.and_then(Json::as_array).filter(|l| (1..=254).contains(&l.len()) && node_ref_ok(def))
            else {
                bail!("{w} has \"cases\" (1 to 254 of {{ is, child }}) and \"default\": a node");
            };
            for e in list {
                let ok = e.get("is").and_then(Json::as_f64).is_some_and(|n| n == f64::from(n as i32))
                    && count(e) == 2
                    && node_ref_ok(e.get("child"));
                if !ok {
                    bail!("{w}'s cases are {{ is: <a whole number>, child: <node> }}");
                }
            }
        }
        _ => {
            if let Some(ch) = ch {
                if ch.as_object().is_none() || count(ch) > 16 {
                    bail!("{w}'s \"children\" is an object of its class's slots and nodes");
                }
                if !ch.as_object().unwrap_or_default().iter().all(|(_, e)| node_ref_ok(Some(e))) {
                    bail!("{w}'s children are nodes: an index, a name or id, or {{\"command\": n}}");
                }
            }
        }
    }
    Ok(())
}

fn tree_ok(c: &Content, d: &Json) -> R<String> {
    only(d, &["id", "from", "add", "patch"], "a tree")?;
    let Some(rest) = str_field(d, "from").and_then(tree_rest) else {
        bail!("a tree's \"from\" is a behaviour tree of the pack: \"AI/<name>.<kind>.ainb\"");
    };
    let Some(patch) = opt_list(d, "patch", 256) else { bail!("a tree's \"patch\" is a list of at most 256 changes") };
    let Some(add) = opt_list(d, "add", crate::ainb::add::ADD_MAX) else {
        bail!("a tree's \"add\" is a list of at most {} new nodes", crate::ainb::add::ADD_MAX);
    };
    let mut ids = Vec::new();
    for (i, o) in add.iter().enumerate() {
        add_ok(o, i, &mut ids)?;
    }
    for (i, o) in patch.iter().enumerate() {
        patch_op_ok(o, i)?;
    }
    let rest = &rest[..rest.len() - 5];
    let name = format!("{}_{}.{rest}", c.word, str_field(d, "id").unwrap_or_default());
    if name.len() >= NAME {
        bail!("a tree's name would be over 63 bytes: a shorter id");
    }
    Ok(name)
}

/// One change of a tree's "patch".
fn patch_op_ok(o: &Json, i: usize) -> R {
    #[derive(PartialEq)]
    enum Op {
        Param,
        Blackboard,
        Link,
        Root,
    }
    let (op, known): (Op, &[&str]) = match str_field(o, "op") {
        Some("param" | "input") => (Op::Param, &["op", "node", "name", "value"]),
        Some("blackboard") => (Op::Blackboard, &["op", "name", "value"]),
        Some("link") => (Op::Link, &["op", "node", "link", "to"]),
        Some("root") => (Op::Root, &["op", "command", "to"]),
        _ => bail!("a tree's patch[{i}] has \"op\" \"param\", \"input\", \"blackboard\", \"link\" or \"root\""),
    };
    only(o, known, &format!("a tree's patch[{i}]"))?;
    let valued = op == Op::Param || op == Op::Blackboard;
    if valued && !str_field(o, "name").is_some_and(|n| !n.is_empty() && n.len() <= 127) {
        bail!("a tree's patch[{i}] has \"name\", the parameter's name");
    }
    if (op == Op::Param || op == Op::Link) && !node_ref_ok(o.get("node")) {
        bail!("a tree's patch[{i}] has \"node\": the node's index, or its name");
    }
    if valued && !value_ok(o.get("value")) {
        bail!("a tree's patch[{i}] has \"value\": a number, a bool, a string or [x, y, z]");
    }
    if op == Op::Link && !o.get("link").is_some_and(|l| whole_in(l, 256.0)) {
        bail!("a tree's patch[{i}] has \"link\": which of the node's links (0, 1...)");
    }
    if op == Op::Root && !o.get("command").is_some_and(|c| whole_in(c, 4096.0) || short_name(c)) {
        bail!("a tree's patch[{i}] has \"command\": the command's index, or its name");
    }
    if (op == Op::Link || op == Op::Root) && !node_ref_ok(o.get("to")) {
        bail!("a tree's patch[{i}] has \"to\": the node it leads to");
    }
    Ok(())
}

fn text_ok(d: &Json) -> R<String> {
    only(d, &["file", "label", "text"], "a text")?;
    if !str_field(d, "file").is_some_and(|f| file_ok(f) && f.ends_with(".msbt")) {
        bail!("a text's \"file\" is a message file in the archives (ActorMsg/PouchContent.msbt)");
    }
    let Some(label) = str_field(d, "label").filter(|l| !l.is_empty() && l.len() <= 255) else {
        bail!("a text's \"label\" is 1 to 255 bytes");
    };
    if !label_ok(label) {
        bail!("a text's label holds a character a label does not");
    }
    if d.get("text").is_none() {
        bail!("a text has \"text\"");
    }
    localized_ok(d.get("text"), "a text's text")?;
    Ok(cut(label, NAME - 1).to_owned())
}

/// A new message file (content.messages): "file" `<folder>/<name>.msbt` (a folder of letters, digits and _, at most 20;
/// the name an id), made `<folder>/<word>_<name>.msbt`; "labels" 1 to 1024 labels and their texts.
fn messages_ok(c: &Content, d: &Json) -> R<String> {
    only(d, &["file", "labels"], "a message file")?;
    let parts = str_field(d, "file").and_then(|f| {
        let (folder, rest) = f.split_once('/')?;
        let leaf = rest.strip_suffix(".msbt")?;
        let ok = !folder.is_empty()
            && folder.len() <= 20
            && leaf.len() <= ID
            && folder.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            && super::id_ok(leaf);
        ok.then_some((folder, leaf))
    });
    let Some((folder, leaf)) = parts else {
        bail!(
            "a message file's \"file\" is <folder>/<name>.msbt: a folder of letters, digits and _ (at most 20), a name \
             of a letter, then letters and digits (at most {ID}): EventFlowMsg/Signs.msbt"
        );
    };
    let name = cut(&format!("{folder}/{}_{leaf}.msbt", c.word), NAME - 1).to_owned();
    if c.decls.iter().any(|e| e.kind == Kind::Messages && e.name == name) {
        bail!("the message file {name} is this mod's already (content.text adds labels to it)");
    }
    let labels = d.get("labels").and_then(Json::as_object).filter(|l| (1..=1024).contains(&l.len()));
    let Some(labels) = labels else {
        bail!("a message file's \"labels\" is an object of 1 to 1024 labels and their texts: {{ \"Hello\": \"Hi!\" }}");
    };
    for (k, m) in labels {
        if !label_ok(k) {
            bail!("a message file's label \"{}\" is not 1 to 255 bytes of text a label holds", cut(k, 60));
        }
        localized_ok(Some(m), &format!("the text of {}", cut(k, 60)))?;
    }
    Ok(name)
}

/// A sound: one of the game's streams (`Sound/Resource/Stream/<replace>.bwav`) in place of which the mod's file plays.
fn sound_ok(c: &Content, d: &Json) -> R<String> {
    only(d, &["replace", "file", "loop", "loopStart"], "a sound")?;
    let Some(replace) = str_field(d, "replace").filter(|r| game_name_ok(r)) else {
        bail!(
            "a sound's \"replace\" is the name of one of the game's streams, its file in Sound/Resource/Stream without \
             .bwav: letters, digits and '_', at most {}",
            NAME - 1
        );
    };
    if !str_field(d, "file").is_some_and(|f| file_ok(f) && (f.ends_with(".ogg") || f.ends_with(".wav"))) {
        bail!("a sound's \"file\" is an .ogg or .wav file in the mod's folder (\"music/theme.ogg\")");
    }
    let start = d.get("loopStart");
    let Some(looped) = opt_bool(d, "loop") else {
        bail!("a sound's \"loop\" is true or false (left out: as the game's stream does)");
    };
    if start.is_some_and(|s| !s.as_f64().is_some_and(|n| (0.0..1200.0).contains(&n))) {
        bail!("a sound's \"loopStart\" is where its loop starts, in seconds from its start: 0 to 1200");
    }
    if start.is_some() && looped == Some(false) {
        bail!("a sound with \"loop\": false has no \"loopStart\"");
    }
    if c.decls.iter().any(|e| e.kind == Kind::Sound && e.name == replace) {
        bail!("the stream {replace} is this mod's sound already");
    }
    Ok(replace.to_owned())
}

/// An alias: one of the game's RomFS files (`from`) served at another RomFS path (`to`), copied from the player's own
/// game by the stage, so the mod ships nothing of it. Both are RomFS paths ("Model/X.bfres.zs"); both end in `.zs`, or
/// neither does, in any case (the copy is the game's file as it is). `to` is a path the stage can write on every
/// system and the layers serve: each part a portable name ([`crate::portable_part_ok`]), at most [`ROMFS_PARTS`] parts,
/// no folder named as an archive (`.zs`, which the layers read as its members), not a writer's temporary name
/// (any part ending in `.new`, or starting as a link being made does, [`super::LINK_TMP`]), and not an asset patch's
/// name (`.lspatch`, which the layers read as a patch of another file). Named by `to`: one alias a path.
fn alias_ok(c: &Content, d: &Json) -> R<String> {
    only(d, &["from", "to"], "an alias")?;
    let (Some(from), Some(to)) = (str_field(d, "from"), str_field(d, "to")) else {
        bail!("an alias has \"from\" and \"to\", two paths in the game's RomFS (\"Model/X.bfres.zs\")");
    };
    if !romfs_path_ok(from) {
        bail!(
            "an alias's \"from\" is a path in the game's RomFS (\"Model/X.bfres.zs\"): no leading '/', no '.' or '..' \
             part, no '\\' or ':', at most {ROMFS_PATH} bytes"
        );
    }
    if let Err(why) = new_path_ok(to) {
        bail!("an alias's \"to\" {}: {why}", cut(to, 60));
    }
    if from.eq_ignore_ascii_case(to) {
        bail!("an alias serves a file at another path: \"from\" and \"to\" are the same ({})", cut(to, 60));
    }
    if is_zs(from) != is_zs(to) {
        bail!(
            "an alias's \"from\" and \"to\" both end in .zs, or neither does: the file is served as the game has it ({} \
             to {})",
            cut(from, 60),
            cut(to, 60)
        );
    }
    path_free(c, to)?;
    Ok(to.to_owned())
}

/// One alias or serve a path in a mod, its letters in any case (the RomFS has one file there), and none under another's
/// path: that one would be a file and a folder.
fn path_free(c: &Content, to: &str) -> R {
    for e in c.decls.iter().filter(|e| matches!(e.kind, Kind::Alias | Kind::Serve)) {
        let is = if e.kind == Kind::Alias { "is this mod's alias" } else { "is served by this mod" };
        if e.name.eq_ignore_ascii_case(to) {
            bail!("{} {is} already", cut(to, 60));
        }
        if path_under(&e.name, to) || path_under(to, &e.name) {
            bail!(
                "{} cannot be served: {} {is}, and one of the two paths would be both a file and a folder",
                cut(to, 60),
                cut(&e.name, 60)
            );
        }
    }
    Ok(())
}

/// Whether `path` is somewhere under the folder `dir`, the letters of both in any case.
fn path_under(dir: &str, path: &str) -> bool {
    let (dir, path) = (dir.as_bytes(), path.as_bytes());
    path.get(dir.len()) == Some(&b'/') && path[..dir.len()].eq_ignore_ascii_case(dir)
}

/// A file of the mod's own (`file`, in its [`super::VARIANTS`] folder) served as it is at a RomFS path (`to`, by an
/// alias's rules: [`new_path_ok`]): both end in `.zs`, or neither does. From that folder alone, so what `mod check` says
/// of it, and a release's mark for replaced game files, hold for every file served. Named by `to`.
fn serve_ok(c: &Content, d: &Json) -> R<String> {
    only(d, &["file", "to"], "a serve")?;
    let (Some(file), Some(to)) = (str_field(d, "file"), str_field(d, "to")) else {
        bail!(
            "a serve has \"file\", a file in the mod's variants/ folder (\"variants/red/X.bntx.zs\"), and \"to\", a \
             path in the game's RomFS (\"UI/X.bntx.zs\")"
        );
    };
    if !file_ok(file) || !file.starts_with(super::VARIANTS) {
        bail!(
            "a serve's \"file\" is a file in the mod's variants/ folder (\"variants/red/X.bntx.zs\"), not \"{}\"",
            cut(file, 60)
        );
    }
    if file.to_ascii_lowercase().ends_with(crate::binpatch::EXTENSION) {
        bail!(
            "a serve's \"file\" is served as it is: {} is an asset patch, which is applied from romfs/ alone",
            cut(file, 60)
        );
    }
    if let Err(why) = new_path_ok(to) {
        bail!("a serve's \"to\" {}: {why}", cut(to, 60));
    }
    if is_zs(file) != is_zs(to) {
        bail!(
            "a serve's \"file\" and \"to\" both end in .zs, or neither does: the file is served as it is ({} to {})",
            cut(file, 60),
            cut(to, 60)
        );
    }
    path_free(c, to)?;
    Ok(to.to_owned())
}

/// An animation file of the mod's own (`content.animationFile`): 1 to [`clips::PICKS`] clips of the game's animation
/// files (`game`, a file's name; `clip`, the clip's in it), each under the mod's `id` for it or, with none, under the
/// name it has, its root bone's scale multiplied by `rootScale`. What each holds is the player's game's: a file or a
/// clip it has not is found when the file is made, and left out.
fn animation_file_ok(c: &Content, d: &Json) -> R<String> {
    let id = str_field(d, "id").unwrap_or_default();
    let what = format!("the animation file {id}");
    only(d, &["id", "clips"], &what)?;
    if let Some(e) = c.decls.iter().find(|e| e.kind == Kind::AnimationFile && e.id.eq_ignore_ascii_case(id)) {
        bail!("{what} would be the same file as {}, whose id differs only in capital and small letters", e.id);
    }
    let list = d.get("clips").and_then(Json::as_array).unwrap_or_default();
    if list.is_empty() || list.len() > clips::PICKS {
        bail!("{what}'s \"clips\" is a list of 1 to {} clips of the game's", clips::PICKS);
    }
    let mut games: Vec<&str> = Vec::new();
    let mut names: Vec<(bool, &str)> = Vec::new();
    for (n, m) in list.iter().enumerate() {
        let which = format!("{what}'s clip {}", n + 1);
        if m.as_object().is_none() {
            bail!("{which} is an object: {{ id, game, clip, rootScale }}");
        }
        only(m, &["id", "game", "clip", "rootScale"], &which)?;
        let (Some(game), Some(clip)) = (str_field(m, "game"), str_field(m, "clip")) else {
            bail!("{which} has \"game\", the name of one of the game's animation files, and \"clip\", a clip's in it");
        };
        if !clip_file_ok(game) || names_a_word(game) {
            bail!(
                "{which}: \"game\" is the name of one of the game's animation files (Model/<name>.anim.bfres.zs), \
                 without its folder and ending, not \"{}\"",
                cut(game, 60)
            );
        }
        if clip.is_empty() || clip.len() > 127 || clip.bytes().any(|c| c < 0x20 || c == 0x7f) {
            bail!("{which}: \"clip\" is a clip's name, 1 to 127 bytes");
        }
        let own = match m.get("id") {
            None => None,
            Some(v) => match v.as_str().filter(|id| super::id_ok(id)) {
                Some(id) => Some(id),
                None => bail!("{which}: \"id\" is a letter, then letters and digits, at most {}", super::ID),
            },
        };
        let name = (own.is_some(), own.unwrap_or(clip));
        if names.contains(&name) {
            bail!("{what} has two clips named {}: give one an \"id\" of its own", cut(name.1, 60));
        }
        names.push(name);
        if m.get("rootScale").is_some() && root_scale(m).is_none() {
            bail!("{which}: \"rootScale\" is [x, y, z], each 0.01 to 100");
        }
        if !games.contains(&game) {
            games.push(game);
        }
    }
    if games.len() > clips::DONORS {
        bail!("{what} takes clips from {} of the game's files: at most {}", games.len(), clips::DONORS);
    }
    Ok(format!("{}_{id}", c.word))
}

/// The name of one of the game's animation files (its longest has 66 bytes, past [`game_name_ok`]).
fn clip_file_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 127 && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

/// A picked clip's "rootScale": three numbers, each 0.01 to 100.
pub(super) fn root_scale(m: &Json) -> Option<[f32; 3]> {
    let [x, y, z] = m.get("rootScale")?.as_array()? else { return None };
    let one = |v: &Json| v.as_f64().filter(|n| (0.01..=100.0).contains(n)).map(|n| n as f32);
    Some([one(x)?, one(y)?, one(z)?])
}

/// The longest RomFS path an alias or a serve names.
pub(super) const ROMFS_PATH: usize = 255;
/// The most parts an alias's `to` has: the layers walk a mod's RomFS 24 folders deep.
pub(super) const ROMFS_PARTS: usize = 24;

/// Whether a RomFS path names a zstd frame: it ends in `.zs`, in any case, as the game's reader takes it (the RomFS
/// reader, `merge`, uses this rule too). Here, not in `merge`: the game's build has `plan` without the `runtime` feature.
#[must_use]
pub fn is_zs(p: &str) -> bool {
    p.len() >= 3 && p.as_bytes()[p.len() - 3..].eq_ignore_ascii_case(b".zs")
}

/// A path in the game's RomFS as an alias's `from` or an asset patch's source names it: relative, with `/` between its
/// parts, none empty, `.` or `..`, and no `\`, `:` or NUL.
pub(crate) fn romfs_path_ok(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= ROMFS_PATH
        && !p.contains(['\\', ':', '\0'])
        && p.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Why a mod's new file (an alias's or a serve's `to`, a file an asset patch makes) cannot be written and served at a
/// path, if it cannot.
pub fn new_path_ok(to: &str) -> Result<(), String> {
    if !romfs_path_ok(to) {
        return Err(format!(
            "is a path in the game's RomFS (\"Model/X.bfres.zs\"): no leading '/', no '.' or '..' part, no '\\' or ':', \
             at most {ROMFS_PATH} bytes"
        ));
    }
    let parts: Vec<&str> = to.split('/').collect();
    if parts.len() > ROMFS_PARTS {
        return Err(format!("has more than {ROMFS_PARTS} parts, deeper than the layers serve"));
    }
    if let Some(p) = parts.iter().find(|p| !crate::portable_part_ok(p)) {
        return Err(format!(
            "has the part \"{}\", which is no name every system holds (a device name, a '.' or ' ' at its end, or one of \
             <>:\"|?*)",
            cut(p, 40)
        ));
    }
    if parts[..parts.len() - 1].iter().any(|p| is_zs(p)) {
        return Err("has a folder ending in .zs, which the layers read as an archive's members".to_owned());
    }
    if parts.iter().any(|p| p.to_ascii_lowercase().ends_with(".new")) {
        return Err(
            "has a part ending in .new, the name a file is written under before it is moved to its own".to_owned()
        );
    }
    if parts.iter().any(|p| super::link_tmp(p)) {
        return Err(format!(
            "has a part starting with {}, the name a link has while the stage makes it",
            super::LINK_TMP
        ));
    }
    if to.to_ascii_lowercase().ends_with(crate::binpatch::EXTENSION) {
        return Err(format!(
            "ends in {}, the name of an asset patch, which the layers apply to another file rather than serve",
            crate::binpatch::EXTENSION
        ));
    }
    Ok(())
}

/// The hours a flag's `bind: { hours }` is set in.
pub(super) fn hours_of(bind: &Json) -> Option<[f64; 2]> {
    let h = bind.get("hours")?.as_array().filter(|h| h.len() == 2)?;
    let at = |k: usize| h[k].as_f64().filter(|v: &f64| (0.0..=24.0).contains(v));
    Some([at(0)?, at(1)?])
}

/// A flag: its op of a flags patch, read by [`crate::patch::check`], so the stage and the patch have one rule.
fn flag_ok(c: &Content, src: Src<'_>) -> Result<String, DeclareError> {
    let d = src.json;
    let invalid = |why: String| DeclareError::Invalid { why };
    only(d, &["id", "kind", "default", "values", "reset", "saved", "bind"], "a flag").map_err(invalid)?;
    let id = str_field(d, "id").unwrap_or_default();
    if let Some(bind) = d.get("bind") {
        if bind.as_object().is_some() {
            only(bind, &["hours"], "a flag's bind").map_err(invalid)?;
            if hours_of(bind).is_none() {
                return Err(invalid(
                    "a flag's \"bind\": \"hours\" is [from, to], the hours of the game's clock it is set in (0 to 24, \
                     [20, 6.5] over midnight)"
                        .to_owned(),
                ));
            }
        } else if !bind.as_str().is_some_and(|b| super::BINDS.contains(&b)) {
            return Err(invalid(format!(
                "a flag's \"bind\" is one of {} (what Longshot keeps it set to)",
                super::BINDS.iter().map(|b| format!("\"{b}\"")).collect::<Vec<_>>().join(", ")
            )));
        }
        if str_field(d, "kind") != Some("bool") {
            return Err(invalid("a flag with \"bind\" is a bool (Longshot sets it true or false)".to_owned()));
        }
    }
    let mut name = format!("{}.{id}", c.word);
    let Some(saved) = opt_bool(d, "saved") else {
        return Err(invalid("a flag's \"saved\" is true (kept in the save) or false".to_owned()));
    };
    let keep = saved == Some(true);
    if str_field(d, "kind") == Some("bool64") {
        // (a placement's done flag: its key the mod's placement of the same id)
        if !keep {
            return Err(invalid(
                "a bool64 flag is a placement's, which the game keeps in the save: it says \"saved\": true".to_owned(),
            ));
        }
        let Some(place) = c.decls.iter().find(|e| e.kind == Kind::Place && e.id == id) else {
            return Err(invalid(
                "a bool64 flag is the done flag of one of this mod's placements: its \"id\" is a placement's \
                 (content.place), declared before it"
                    .to_owned(),
            ));
        };
        name.clone_from(&place.name);
    } else if keep {
        return Err(invalid(
            "a flag: only a bool64 flag (a placement's) is saved yet: a saved flag of another kind would move the \
             offsets of the save (docs/modding/content.md#saved-flags)"
                .to_owned(),
        ));
    }
    if keep && !c.saved_allowed {
        return Err(DeclareError::NeedsSaveFlags { patch: false });
    }
    let mut b = super::outputs::Buf::default();
    b.s("{\"target\": \"x\", \"flags\": [");
    super::outputs::flag_op(&mut b, src, &name);
    b.s("]}");
    if let Err(e) = crate::patch::check(&b.0) {
        let why = e.to_string();
        let why = why.strip_prefix("op 1: ").unwrap_or(&why);
        return Err(invalid(format!("a flag: {why}")));
    }
    Ok(name)
}

/// `#rrggbb` (alpha 255) or `#rrggbbaa` as four 0..255 values.
pub(super) fn hex_color(c: &str) -> Option<[u8; 4]> {
    let h = c.strip_prefix('#').filter(|h| matches!(h.len(), 6 | 8) && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let v = |i: usize| h.get(i..i + 2).map_or(Some(255), |x| u8::from_str_radix(x, 16).ok());
    Some([v(0)?, v(2)?, v(4)?, v(6)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flag's `bind` to the clock's hours: two numbers from 0 to 24, and nothing beside them.
    #[test]
    fn a_flag_is_bound_to_two_hours_of_the_day() {
        let of = |bind: &str| {
            let flag = format!(r#"{{"id": "Night", "kind": "bool", "bind": {bind}}}"#);
            Content::new("a/b", "").declare("flag", flag.as_bytes()).map(drop).map_err(|e| e.to_string())
        };
        for good in ["[20, 6]", "[0, 24]", "[6.5, 6.5]"] {
            assert_eq!(of(&format!(r#"{{"hours": {good}}}"#)), Ok(()), "{good}");
        }
        for bad in ["[20]", "[20, 6, 7]", "[-1, 6]", "[20, 24.5]", r#"["20", 6]"#, "20"] {
            let why = of(&format!(r#"{{"hours": {bad}}}"#)).unwrap_err();
            assert!(why.contains("the hours of the game's clock"), "{bad}: {why}");
        }
        let why = of(r#"{"hours": [20, 6], "days": 2}"#).unwrap_err();
        assert!(why.contains("days"), "{why}");
        assert!(of(r#""night""#).unwrap_err().contains("ocarina.sung"));
    }

    #[test]
    fn a_text_the_patch_reader_refuses_is_refused_where_it_is_declared() {
        let mut c = Content::new("a/b", "");
        for (label, text) in [("L", "a\u{7f}b"), ("L\u{7f}", "a")] {
            let def = format!(r#"{{"file": "EventFlowMsg/Npc.msbt", "label": "{label}", "text": "{text}"}}"#);
            assert!(c.declare("text", def.as_bytes()).is_err(), "{def:?}");
        }
        c.declare("text", br#"{"file": "EventFlowMsg/Npc.msbt", "label": "L", "text": "a\nb"}"#).unwrap();
    }

    #[test]
    fn the_names_rules() {
        assert!(game_name_ok("Obj_Jar_A_01"));
        assert!(!game_name_ok("a-b"));
        assert!(!game_name_ok(&"a".repeat(64)));
        assert!(file_ok("models/x.bfres.zs"));
        for bad in ["", "/a", "a//b", "a/", "a/./b", "a/../b", "a\\b", "c:/x", "a\"b"] {
            assert!(!file_ok(bad), "{bad}");
        }
        assert_eq!(ref_stem("LifeRef"), "Life");
        assert_eq!(ref_stem("Ref"), "Ref");
        assert!(script_name_ok("mymod.Flee"));
        assert!(!script_name_ok("mymod."));
        assert!(!script_name_ok("Flee"));
        assert!(!script_name_ok("my.9x"));
        assert!(texture_name_ok("Mt_Body.Alb-1"));
        assert!(!texture_name_ok("123"));
        assert!(names_a_word("Obj_M1234abcd_X"));
        assert!(names_a_word("M1234abcd"));
        assert!(!names_a_word("Obj_M1234ABCD_X"));
        assert!(!names_a_word("ObjM1234abcd"));
        assert!(!names_a_word("Obj_M1234abc"));
        assert_eq!(placement_id("0x00a1b2c3d4e5f607"), Some(0x00a1_b2c3_d4e5_f607));
        assert_eq!(placement_id("00A1B2C3D4E5F607"), Some(0x00a1_b2c3_d4e5_f607));
        assert_eq!(placement_id("0x0000000000000000"), None);
        assert_eq!(placement_id("0x123"), None);
        assert!(change_file_ok("Banc/Field/Field_Child_Dynamic.bcett.byml.zs"));
        assert!(!change_file_ok("Banc/Field/_Dynamic.bcett.byml.zs"));
        assert!(!change_file_ok("Banc/Fi/eld/x_Static.bcett.byml.zs"));
        assert_eq!(tree_rest("AI/Enemy_Test.action.root.ainb"), Some("action.root.ainb"));
        assert_eq!(tree_rest("AI/Enemy.ainb"), None);
        assert_eq!(tree_rest("AI/.x.ainb"), None);
    }

    #[test]
    fn a_placement_of_another_mods_actor_is_refused() {
        let mut c = Content::new("a/b", "");
        let e = c
            .declare("place", br#"{"id": "P", "map": "Field", "actor": "Obj_M00000000_X", "position": [0, 0, 0]}"#)
            .unwrap_err();
        assert!(e.to_string().contains("is another mod's"), "{e}");
        let own = format!("Obj_{}_X", c.word());
        let def = format!(r#"{{"id": "P", "map": "Field", "actor": "{own}", "position": [0, 0, 0]}}"#);
        assert!(c.declare("place", def.as_bytes()).is_ok(), "its own word");
    }

    #[test]
    fn a_placements_bakeable_is_true_or_false() {
        let mut c = Content::new("a/b", "");
        let e = c
            .declare("place", br#"{"id": "Q", "map": "M", "actor": "Obj_A", "position": [0, 0, 0], "bakeable": 1}"#)
            .unwrap_err();
        assert!(e.to_string().contains("\"bakeable\" is true"), "{e}");
        let ok = br#"{"id": "Q", "map": "M", "actor": "Obj_A", "position": [0, 0, 0], "bakeable": false}"#;
        assert!(c.declare("place", ok).is_ok());
    }

    #[test]
    fn a_placements_solid_is_true_or_false_in_a_map_of_the_mods() {
        let mut c = Content::new("a/b", "");
        let map = c.declare("map", br#"{"id": "Cave", "like": "M", "collision": "a.glb"}"#).unwrap();
        let mut place = |id: &str, map: &str, solid: &str| {
            let def = format!(
                r#"{{"id": "{id}", "map": "{map}", "age": "none", "actor": "Obj_A", "position": [0, 0, 0], "solid": {solid}}}"#
            );
            c.declare("place", def.as_bytes()).map_err(|e| e.to_string())
        };
        assert!(place("A", &map, "false").is_ok() && place("B", &map, "true").is_ok());
        let e = place("C", &map, "\"wood\"").unwrap_err();
        assert!(e.contains("\"solid\" is false"), "{e}");
        let e = place("D", "M", "false").unwrap_err();
        assert!(e.contains("a map of the mod's own"), "{e}");
        // (an author's word on it in the walking mesh, in the same maps)
        assert!(place("E", &map, r#"true, "navmesh": "whole""#).is_ok());
        assert!(place("F", &map, r#"true, "navmesh": "none""#).is_ok());
        for (map, more, why) in [
            (&*map, r#"true, "navmesh": true"#, "\"navmesh\" is \"whole\""),
            (&*map, r#"false, "navmesh": "whole""#, "not solid"),
        ] {
            let e = place("G", map, more).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
        let def = br#"{"id": "H", "map": "M", "actor": "Obj_A", "position": [0, 0, 0], "navmesh": "none"}"#;
        let e = c.declare("place", def).unwrap_err().to_string();
        assert!(e.contains("a map of the mod's own"), "{e}");
    }

    #[test]
    fn a_path_and_its_patrol() {
        let mut c = Content::new("a/b", "");
        let loop_def = br#"{"id": "Loop", "map": "Village", "age": "adult", "closed": true,
            "points": [[0, 0, 0], {"at": [8, 0, 0], "corner": true}, [8, 1, 6], [0, 0, 6]]}"#;
        let rail = c.declare("path", loop_def).unwrap();
        let file = "Banc/Village/Village_Adult_Static.bcett.byml.zs";
        assert_eq!(rail, format!("0x{:016x}", path_hash("a/b", file, "Loop")));
        assert_eq!(c.declare("path", loop_def).unwrap_err().to_string(), "the id \"Loop\" is this mod's path already");
        let bad = |c: &mut Content, def: &str| c.declare("path", def.as_bytes()).unwrap_err().to_string();
        assert_eq!(
            bad(&mut c, r#"{"id": "A", "map": "Village", "points": [[0, 0, 0], [0.3, 0, 0.4]]}"#),
            "a path's points 1 and 2 are 0.50 apart: two points that follow each other are at least 0.65 apart"
        );
        assert_eq!(
            bad(&mut c, r#"{"id": "A", "map": "Village", "closed": true, "points": [[0, 0, 0], [4, 0, 0]]}"#),
            "a path has 2 to 64 points (a closed one 3 or more)"
        );
        assert_eq!(
            bad(&mut c, r#"{"id": "A", "map": "Village", "points": [[0, 0, 0], {"at": [4, 0], "corner": true}]}"#),
            "a path's point 2 is [x, y, z], or { at: [x, y, z], corner, wait, animation, face }"
        );
        assert_eq!(
            bad(&mut c, r#"{"id": "A", "map": "Village", "points": [[0, 0, 0], {"at": [4, 0, 0], "face": 90}]}"#),
            "a path's point 2: \"animation\" and \"face\" go with \"wait\""
        );
        assert_eq!(
            bad(&mut c, r#"{"id": "A", "map": "Village", "points": [[0, 0, 0], {"at": [4, 0, 0], "wait": 0}]}"#),
            "a path's point 2: \"wait\" is the seconds a walker stands there, above 0 to 3600"
        );
        let stops = c
            .declare(
                "path",
                br#"{"id": "Stops", "map": "Village", "age": "adult", "points": [[0, 0, 0],
                    {"at": [4, 0, 0], "wait": 2.5, "animation": "Act_LookAround", "face": -90}]}"#,
            )
            .map(|_| path_stops(&c.decls.last().unwrap().json));
        assert_eq!(
            stops.unwrap(),
            [None, Some(Stop { wait: 2.5, animation: Some("Act_LookAround"), face: Some(-90.0) })]
        );
        assert_eq!(
            bad(&mut c, r#"{"id": "A", "map": "Village", "points": [[0, 0, 0], [4, 0, 0]], "curve": "round"}"#),
            "a path's \"curve\" is \"smooth\" (a curve through its points) or \"straight\""
        );
        // a closed path's last point and its first are two that follow each other
        assert!(
            bad(
                &mut c,
                r#"{"id": "A", "map": "Village", "closed": true, "points": [[0, 0, 0], [4, 0, 0], [0.1, 0, 0]]}"#
            )
            .starts_with("a path's points 3 and 1 are 0.10 apart")
        );

        let patrol = |rail: &str, more: &str| {
            format!(r#"{{"path": "{rail}", "actor": "Npc_Villager", "placement": "00a1b2c3d4e5f607"{more}}}"#)
        };
        let id = c.declare("patrol", patrol(&rail, "").as_bytes()).unwrap();
        assert_eq!(id, "0x00a1b2c3d4e5f607");
        let bad = |c: &mut Content, def: String| c.declare("patrol", def.as_bytes()).unwrap_err().to_string();
        assert_eq!(
            bad(&mut c, patrol(&rail, "")),
            "the placement 0x00a1b2c3d4e5f607 has a patrol or a schedule already: one a placement"
        );
        assert_eq!(
            bad(&mut c, patrol("0x0000000000000001", "")),
            "a patrol's \"path\" is a path's id that content.path gave, declared before it"
        );
        assert_eq!(bad(&mut c, patrol(&rail, r#", "gait": "hop""#)), "a patrol's \"gait\" is \"walk\" or \"run\"");
        let other = patrol(&rail, r#", "gait": "run""#).replace("00a1b2c3d4e5f607", "00a1b2c3d4e5f608");
        assert_eq!(
            bad(&mut c, other),
            "Npc_Villager patrols at a walk already: its schedule is one gait for all its placements"
        );
        let other = patrol(&rail, "").replace("Npc_Villager", "Npc_M00000000_Theirs");
        assert!(bad(&mut c, other).contains("is another mod's: a mod schedules its own and the game's"));
        let both = c.declare("path", br#"{"id": "Both", "map": "Village", "points": [[0, 0, 0], [4, 0, 0]]}"#).unwrap();
        let said = bad(&mut c, patrol(&both, ""));
        assert!(said.starts_with("a patrol's path is of one age") && said.contains("\"none\""), "{said}");
    }

    #[test]
    fn a_characters_name_what_it_holds_and_its_distances() {
        let mut c = Content::new("a/b", "");
        let bad = |c: &mut Content, more: &str| {
            let def = format!(r#"{{"id": "Guard", "from": "Npc_Villager", {more}}}"#);
            c.declare("actor", def.as_bytes()).unwrap_err().to_string()
        };
        let cases = [
            (r#""name": true"#, "an actor's name"),
            (r#""holds": "Obj_Lamp""#, "an actor's \"holds\" is { right, left }"),
            (r#""holds": {"from": "Npc_Elder", "left": "Obj_Lamp"}"#, "an actor's \"holds\" is { right, left }"),
            (r#""holds": {}"#, "an actor's \"holds\" is { right, left }"),
            (r#""holds": {"right": "a lamp"}"#, "an actor's \"holds\": \"right\" is an actor's game name"),
            (r#""holds": {"right": "Obj_M00000000_Lamp"}"#, "\"right\" is the game's actor or one of this mod's"),
            (
                r#""holds": {"right": "Obj_Lamp"}, "remove": ["EquipmentUserRef"]"#,
                "changes its EquipmentUser component itself",
            ),
            (r#""range": 0"#, "an actor's \"range\" is a distance from 1 to 2000"),
            // (active and drawn to 2000, loaded to 2100: a single distance over 2000 is refused too)
            (r#""range": {"active": 2100}"#, "is a distance from 1 to 2000, in the map's units (\"loaded\" to 2100)"),
            (r#""range": {"drawn": 2001}"#, "is a distance from 1 to 2000"),
            (r#""range": {"loaded": 2101}"#, "is a distance from 1 to 2000"),
            (r#""range": 2001"#, "is a distance from 1 to 2000"),
            (r#""range": {}"#, "an actor's \"range\" is a distance, or { active, drawn, loaded }"),
            (r#""range": {"seen": 3}"#, "an actor's range"),
            (r#""range": {"drawn": 200, "loaded": 100}"#, "its files are read (\"loaded\") before"),
            (
                r#""range": 200, "rows": {"ActorInfo": {"CalcRadius": 3}}"#,
                "row has CalcRadius by \"range\" and by \"rows\"",
            ),
            (
                r#""name": false, "rows": {"GameActorInfo": {"HasSpeakerName": true}}"#,
                "row has HasSpeakerName by \"name\" and by \"rows\"",
            ),
            (
                r#""add": [{"ref": "Hold", "file": "a.bgyml", "set": {"A": 1}}]"#,
                "\"set\" changes the component of another",
            ),
        ];
        for (more, why) in cases {
            let said = bad(&mut c, more);
            assert!(said.contains(why), "{more}: {said}");
        }
        let lamp = c.declare("actor", br#"{"id": "Lamp", "from": "Obj_Lamp"}"#).unwrap();
        let def = format!(
            r#"{{"id": "Guard", "from": "Npc_Villager", "name": {{"en": "Guard"}}, "range": {{"drawn": 150}},
                "holds": {{"left": "{lamp}"}}, "add": [{{"ref": "Hold", "from": "Npc_Elder", "set": {{"A": 1}}}}]}}"#
        );
        c.declare("actor", def.as_bytes()).unwrap();
        assert_eq!(range_of(&c.decls.last().unwrap().json), [None, Some(150.0), Some(250.0)]);
        // (the farthest: 2000, its files read at 2100)
        c.declare("actor", br#"{"id": "Far", "from": "Npc_Villager", "range": 2000}"#).unwrap();
        assert_eq!(range_of(&c.decls.last().unwrap().json), [Some(2000.0), Some(2000.0), Some(2100.0)]);
        c.declare("actor", br#"{"id": "Far2", "from": "Npc_Villager", "range": {"drawn": 2000, "loaded": 2100}}"#)
            .unwrap();
        // (a row field written with a leading slash is the same field: not given twice)
        let e = c
            .declare(
                "actor",
                br#"{"id": "Slash", "from": "Npc_Villager", "range": 200, "rows": {"ActorInfo": {"/CalcRadius": 3}}}"#,
            )
            .unwrap_err();
        assert!(e.to_string().contains("CalcRadius"), "{e}");
        let e = c.declare("item", br#"{"id": "It", "from": "Obj_Gem", "holds": {"left": "Obj_Lamp"}}"#).unwrap_err();
        assert!(e.to_string().contains("holds"), "{e}");
        let place = |n: &str| {
            format!(r#"{{"id": "P", "map": "M", "actor": "Obj_A", "position": [0, 0, 0], "createRange": {n}}}"#)
        };
        let e = c.declare("place", place("-1").as_bytes()).unwrap_err();
        assert!(e.to_string().contains("\"createRange\" is how much farther away"), "{e}");
        c.declare("place", place("150").as_bytes()).unwrap();
    }

    #[test]
    fn a_schedule_by_the_hour() {
        let mut c = Content::new("a/b", "");
        let path = br#"{"id": "Loop", "map": "Village", "age": "adult", "closed": true,
            "points": [[0, 0, 0], [8, 0, 0], [8, 0, 6]]}"#;
        let rail = c.declare("path", path).unwrap();
        let day = |actions: &str| {
            format!(
                r#"{{"actor": "Npc_Villager", "placement": "00a1b2c3d4e5f607", "map": "Village", "age": "adult",
                    "actions": [{actions}]}}"#
            )
        };
        let bad =
            |c: &mut Content, actions: &str| c.declare("schedule", day(actions).as_bytes()).unwrap_err().to_string();
        let walk = format!(r#"{{"at": "6:00", "walk": "{rail}"}}"#);
        assert_eq!(
            bad(&mut c, &format!(r#"{walk}, {{"at": "5:30", "go": [1, 0, 1]}}"#)),
            "a schedule's actions are in the order of their hours: action 2 starts no later than the one before it"
        );
        assert_eq!(
            bad(&mut c, &format!(r#"{walk}, {{"go": [1, 0, 1]}}"#)),
            "a schedule's action 2: \"at\" is when it starts, as \"6:30\" or \"18:00\" (0:00 to 23:59)"
        );
        assert_eq!(
            bad(&mut c, r#"{"at": "6:00", "go": [1, 0, 1]}"#),
            "a schedule of one action holds at every hour: it has no \"at\""
        );
        assert_eq!(
            bad(&mut c, &format!(r#"{{"at": 6, "walk": "{rail}", "go": [1, 0, 1]}}, {walk}"#)),
            "a schedule's action 1 has \"walk\" (a path) or \"go\" (a place), one of them, or \"home\" or \"sleep\""
        );
        assert_eq!(
            bad(&mut c, &format!(r#"{{"at": 6, "walk": "{rail}", "face": 90}}, {{"at": 7, "go": [1, 0, 1]}}"#)),
            "a schedule's action 1: \"face\" goes with \"go\" (a path's points have their own; a home's and a bed's are \"face\" in the schedule's \"home\" and \"bed\"), and \"animation\" with \"go\" or \"sleep\""
        );
        let id = c
            .declare(
                "schedule",
                day(&format!(
                    r#"{walk}, {{"at": "12:30", "go": [1, 0, 1], "face": 90, "animation": "Act_Think_Wait"}},
                       {{"at": 20, "go": [3, 0, 3], "gait": "run"}}"#
                ))
                .as_bytes(),
            )
            .unwrap();
        assert_eq!(id, "0x00a1b2c3d4e5f607");
        let actions = routine_actions(Kind::Schedule, &c.decls.last().unwrap().json);
        assert_eq!(actions.iter().map(|a| a.at).collect::<Vec<_>>(), [Some((6, 0)), Some((12, 30)), Some((20, 0))]);
        assert_eq!(actions[0].walk, Some(rail.as_str()));
        assert_eq!(
            (actions[1].go, actions[1].face, actions[1].animation),
            (Some([1.0, 0.0, 1.0]), Some(90.0), Some("Act_Think_Wait"))
        );
        assert!(actions[2].run && !actions[1].run);
        // (a home and a bed are where an action goes, a state is under a flag)
        let more = |more: &str| {
            format!(
                r#"{{"actor": "Npc_Other", "placement": "00a1b2c3d4e5f699", "map": "Village", "age": "adult", {more}}}"#
            )
        };
        let cases = [
            (r#""actions": [{"home": true}]"#, "a schedule with { home: true } has \"home\""),
            (r#""actions": [{"sleep": true}]"#, "a schedule with { sleep: true } has \"bed\""),
            (r#""actions": [{"go": [0, 0, 0]}], "home": {"at": [0, 0, 0]}"#, "is where an action of it goes"),
            (r#""actions": [{"home": true}], "home": {"at": [0, 0, 0], "door": "x"}"#, "\"door\" is a placement's id"),
            (r#""actions": [{"home": false}], "home": {"at": [0, 0, 0]}"#, "\"home\" is true, or left out"),
            (r#""states": []"#, "a schedule's \"states\" is a list of 1 to 8"),
            (r#""states": [{"actions": [{"go": [0, 0, 0]}]}]"#, "a schedule's state 1: \"flag\" is a bool flag"),
            (r#""states": [{"flag": ":No", "actions": [{"go": [0, 0, 0]}]}]"#, "is no bool flag of this mod's"),
            (
                r#""states": [{"flag": "F", "actions": [{"at": 1, "go": [0, 0, 0]}]}]"#,
                "a schedule's state 1's one action",
            ),
        ];
        for (def, why) in cases {
            let said = c.declare("schedule", more(def).as_bytes()).unwrap_err().to_string();
            assert!(said.contains(why), "{def}: {said}");
        }
        // (the schedule is the actor's: no patrol of it beside)
        let patrol = format!(r#"{{"path": "{rail}", "actor": "Npc_Villager", "placement": "00a1b2c3d4e5f608"}}"#);
        assert_eq!(
            c.declare("patrol", patrol.as_bytes()).unwrap_err().to_string(),
            "Npc_Villager has a patrol or a schedule already: its schedule is one for all its placements"
        );
        assert_eq!(clock(&Json::String("7".to_owned())), Some((7, 0)));
        assert_eq!(clock(&Json::String("24:00".to_owned())), None);
        assert_eq!(clock(&Json::String("6:5x".to_owned())), None);
        assert_eq!(clock(&Json::Number(6.5)), None);
    }

    #[test]
    fn a_mods_own_actor_and_placement_walk() {
        let mut c = Content::new("a/b", "");
        let rail = c
            .declare("path", br#"{"id": "Loop", "map": "Village", "age": "adult", "points": [[0, 0, 0], [8, 0, 0]]}"#)
            .unwrap();
        let actor = c.declare("actor", br#"{"id": "Guard", "from": "Npc_Villager"}"#).unwrap();
        let place = |c: &mut Content, id: &str, more: &str| {
            let def = format!(r#"{{"id": "{id}", "map": "Village", "actor": "{actor}", "position": [1, 0, 2]{more}}}"#);
            c.declare("place", def.as_bytes()).unwrap()
        };
        let patrol = |placement: &str, actor: &str| {
            format!(r#"{{"path": "{rail}", "actor": "{actor}", "placement": "{placement}"}}"#)
        };
        let bad = |c: &mut Content, def: String| c.declare("patrol", def.as_bytes()).unwrap_err().to_string();
        let dynamic = place(&mut c, "Dyn", r#", "age": "adult""#);
        assert!(
            bad(&mut c, patrol(&dynamic, &actor)).contains("is not in the map's file of rails"),
            "the dynamic layer"
        );
        let both = place(&mut c, "Both", r#", "layer": "static""#);
        assert!(bad(&mut c, patrol(&both, &actor)).contains("is not in the map's file of rails"), "both ages");
        let placed = place(&mut c, "Post", r#", "age": "adult", "layer": "static""#);
        assert!(bad(&mut c, patrol(&placed, "Npc_Villager")).contains("is this mod's placement of"));
        assert_eq!(c.declare("patrol", patrol(&placed, &actor).as_bytes()).unwrap(), placed);
        // (an actor that changes its schedule itself, or copies one that does)
        let own = c
            .declare("actor", br#"{"id": "Odd", "from": "Npc_Villager", "components": {"AISchedule": {"A": 1}}}"#)
            .unwrap();
        assert!(bad(&mut c, patrol("00a1b2c3d4e5f607", &own)).contains("changes its AISchedule component itself"));
        let copy = |c: &mut Content, id: &str, from: &str| {
            c.declare("actor", format!(r#"{{"id": "{id}", "from": "{from}"}}"#).as_bytes()).unwrap()
        };
        let odd = copy(&mut c, "OddToo", &own);
        let why = bad(&mut c, patrol("00a1b2c3d4e5f607", &odd));
        assert!(why.contains(&format!("is a copy of {own}, which changes its AISchedule component itself")), "{why}");
        // (a copy of the mod's own actor walks as that one does)
        let second = copy(&mut c, "Second", &actor);
        assert_eq!(c.declare("patrol", patrol("00a1b2c3d4e5f607", &second).as_bytes()).unwrap(), "0x00a1b2c3d4e5f607");
    }

    #[test]
    fn patrols_of_one_actor_agree_on_what_it_holds_as_its_schedule_will_say() {
        let mut c = Content::new("a/b", "");
        let rail = c
            .declare("path", br#"{"id": "Loop", "map": "Village", "age": "adult", "points": [[0, 0, 0], [8, 0, 0]]}"#)
            .unwrap();
        let armed = c
            .declare("actor", br#"{"id": "Guard", "from": "Npc_Villager", "holds": {"right": "Npc_Equipment_003"}}"#)
            .unwrap();
        let plain = c.declare("actor", br#"{"id": "Plain", "from": "Npc_Villager"}"#).unwrap();
        let post = |c: &mut Content, actor: &str, id: &str| {
            let def = format!(
                r#"{{"id": "{id}", "map": "Village", "actor": "{actor}", "position": [1, 0, 2], "age": "adult", "layer": "static"}}"#
            );
            c.declare("place", def.as_bytes()).unwrap()
        };
        let patrol = |c: &mut Content, actor: &str, placement: &str, more: &str| {
            let def = format!(r#"{{"path": "{rail}", "actor": "{actor}", "placement": "{placement}"{more}}}"#);
            c.declare("patrol", def.as_bytes()).map_err(|e| e.to_string())
        };
        // (an actor of the mod's given something to hold has it in hand where a patrol says nothing: a patrol that says
        // `true` is the same, one that says `false` is not)
        let (a, b, d) = (post(&mut c, &armed, "A"), post(&mut c, &armed, "B"), post(&mut c, &armed, "D"));
        patrol(&mut c, &armed, &a, "").unwrap();
        patrol(&mut c, &armed, &b, r#", "holds": true"#).unwrap();
        let e = patrol(&mut c, &armed, &d, r#", "holds": false"#).unwrap_err();
        assert!(e.contains("with another \"holds\""), "{e}");
        // (with nothing to hold, left out is the game's own and `true` is not)
        let (p, q) = (post(&mut c, &plain, "P"), post(&mut c, &plain, "Q"));
        patrol(&mut c, &plain, &p, "").unwrap();
        let e = patrol(&mut c, &plain, &q, r#", "holds": true"#).unwrap_err();
        assert!(e.contains("with another \"holds\""), "{e}");
    }

    #[test]
    fn a_mods_own_flag_is_checked_whichever_way_it_is_spelled() {
        let mut c = Content::new("a/b", "");
        c.declare("flag", br#"{"id": "Count", "kind": "int"}"#).unwrap();
        let state = |flag: &str| {
            format!(
                r#"{{"actor": "Npc_Villager", "placement": "00a1b2c3d4e5f607", "map": "Village", "age": "adult",
                    "states": [{{"flag": "{flag}", "actions": [{{"go": [1, 0, 1]}}]}}]}}"#
            )
        };
        // (an int flag, or one never declared: refused as ":Count" and as "a/b:Count", the mod's own id)
        for flag in [":Count", "a/b:Count", ":Nope", "a/b:Nope"] {
            let e = c.declare("schedule", state(flag).as_bytes()).unwrap_err().to_string();
            assert!(e.contains("is no bool flag of this mod's"), "{flag}: {e}");
        }
        // (another mod's and the game's are not read here)
        c.declare("schedule", state("other/mod:Count").as_bytes()).unwrap();
    }

    #[test]
    fn a_kit_names_each_component_once() {
        let mut c = Content::new("a/b", "");
        let e = c
            .declare("actor", br#"{"id": "A", "from": "Obj_X", "params": {"Life": {"Max": 1}}, "remove": ["LifeRef"]}"#)
            .unwrap_err();
        assert_eq!(e.to_string(), "an actor names the component Life twice");
    }

    #[test]
    fn an_actor_copies_one_of_the_mods_declared_before_it() {
        let mut c = Content::new("a/b", "");
        let word = c.word.clone();
        let refused = |c: &mut Content, def: String| c.declare("actor", def.as_bytes()).unwrap_err().to_string();
        // (itself, by the name it would have, and one declared after it: no copy goes round)
        let e = refused(&mut c, format!(r#"{{"id": "A", "from": "Npc_{word}_A"}}"#));
        assert!(e.contains("is no actor of this mod's declared before it"), "{e}");
        assert!(refused(&mut c, format!(r#"{{"id": "A", "from": "Npc_{word}_B"}}"#)).contains("declared before it"));
        let first = c.declare("actor", br#"{"id": "B", "from": "Npc_Villager"}"#).unwrap();
        c.declare("actor", format!(r#"{{"id": "A", "from": "{first}"}}"#).as_bytes()).unwrap();
    }

    #[test]
    fn an_animation_the_mod_makes_is_named_as_the_games_are() {
        let of = |anims: &str| {
            let def = format!(r#"{{"id": "A", "from": "Npc_Villager", "animations": [{anims}]}}"#);
            Content::new("a/b", "").declare("actor", def.as_bytes()).map(drop).map_err(|e| e.to_string())
        };
        assert_eq!(of(r#"{"made": "Boss_Animation"}, {"made": "Other", "order": "last"}"#), Ok(()));
        for bad in ["Model/Boss", "Boss.anim.bfres", "", "M14cee539_A_A0"] {
            let e = of(&format!(r#"{{"made": "{bad}"}}"#)).unwrap_err();
            assert!(e.contains("\"made\" is what animationFile() gave you, or the name of an"), "{bad}: {e}");
        }
        for two in [r#""game": "X""#, r#""from": "Npc_Elder""#, r#""file": "a.anim.bfres""#] {
            let e = of(&format!(r#"{{"made": "Boss", {two}}}"#)).unwrap_err();
            assert!(e.contains("one of \"file\", \"game\", \"made\" and \"from\""), "{e}");
        }
        assert!(of(r#"{"made": "Boss", "order": "middle"}"#).unwrap_err().contains("\"order\" is \"first\""));
        assert!(of(r#"{"made": 3}"#).is_err());
    }

    #[test]
    fn an_animation_file_of_the_games_clips_is_checked_and_named() {
        let of =
            |def: &str| Content::new("a/b", "").declare("animationFile", def.as_bytes()).map_err(|e| e.to_string());
        let clips = |list: &str| of(&format!(r#"{{"id": "Moves", "clips": [{list}]}}"#));
        let word = Content::new("a/b", "").word;
        // (the longest of the game's names has 66 letters)
        let long = "Dm_ForestTemple_BossOut_Obj_ForestTemple_PhantomGanonPainting_A_01";
        let ok = format!(
            r#"{{"id": "Go", "game": "Enemy_Thief_Animation", "clip": "Run", "rootScale": [2, 0.5, 100]}},
               {{"game": "{long}", "clip": "C01-A"}}, {{"id": "Again", "game": "{long}", "clip": "C01-A"}}"#
        );
        assert_eq!(clips(&ok), Ok(format!("{word}_Moves")));
        for (bad, why) in [
            ("", "a list of 1 to 256"),
            (r#""Run""#, "clip 1 is an object"),
            (r#"{"clip": "Run"}"#, "clip 1 has \"game\""),
            (r#"{"game": "X"}"#, "clip 1 has \"game\""),
            (r#"{"game": "Model/X", "clip": "Run"}"#, "without its folder and ending"),
            (r#"{"game": "X.anim", "clip": "Run"}"#, "(Model/<name>.anim.bfres.zs), without its folder and ending"),
            (r#"{"game": "M1234abcd_X", "clip": "Run"}"#, "one of the game's animation files"),
            (r#"{"game": "X", "clip": ""}"#, "\"clip\" is a clip's name"),
            (r#"{"game": "X", "clip": "Run", "id": "1st"}"#, "\"id\" is a letter"),
            (r#"{"game": "X", "clip": "Run", "rootScale": 2}"#, "\"rootScale\" is [x, y, z]"),
            (r#"{"game": "X", "clip": "Run", "rootScale": [1, 1]}"#, "\"rootScale\" is [x, y, z]"),
            (r#"{"game": "X", "clip": "Run", "rootScale": [1, 0, 1]}"#, "\"rootScale\" is [x, y, z]"),
            (r#"{"game": "X", "clip": "Run", "scale": 2}"#, "scale"),
            (r#"{"game": "X", "clip": "Run"}, {"game": "Y", "clip": "Run"}"#, "two clips named Run"),
            (r#"{"id": "A", "game": "X", "clip": "R"}, {"id": "A", "game": "X", "clip": "S"}"#, "two clips named A"),
        ] {
            let e = clips(bad).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
        let many = |n: usize, game: fn(usize) -> String| {
            let one = |i| format!(r#"{{"id": "C{i}", "game": "{}", "clip": "Run"}}"#, game(i));
            clips(&(0..n).map(one).collect::<Vec<_>>().join(", "))
        };
        assert!(many(256, |i| format!("X{}", i % 16)).is_ok());
        assert!(many(257, |_| "X".into()).unwrap_err().contains("1 to 256"));
        assert!(many(17, |i| format!("X{i}")).unwrap_err().contains("from 17 of the game's files: at most 16"));
    }

    #[test]
    fn an_actor_names_an_animation_file_of_the_mods_declared_before_it() {
        let mut c = Content::new("a/b", "");
        let name = format!("{}_Moves", c.word);
        let actor =
            |id: &str| format!(r#"{{"id": "{id}", "from": "Npc_Villager", "animations": [{{"made": "{name}"}}]}}"#);
        let e = c.declare("actor", actor("Early").as_bytes()).unwrap_err().to_string();
        assert!(e.contains("what animationFile() gave you"), "{e}");
        let file = br#"{"id": "Moves", "clips": [{"id": "Go", "game": "X", "clip": "Run", "rootScale": [2, 2, 2]}]}"#;
        assert_eq!(c.declare("animationFile", file).unwrap(), name);
        assert!(c.declare("animationFile", file).is_err(), "one file an id");
        let e = c.declare("animationFile", br#"{"id": "moves", "clips": [{"game": "X", "clip": "Run"}]}"#).unwrap_err();
        assert!(e.to_string().contains("the same file as Moves"), "{e}");
        let alias = format!(r#"{{"from": "A/X.baev.zs", "to": "AnimationEvent/Animation/{name}.anim.baev.zs"}}"#);
        c.declare("alias", alias.as_bytes()).unwrap();
        c.declare("actor", actor("Boss").as_bytes()).unwrap();
        let outputs = c.outputs(&crate::plan::Game::default()).unwrap();
        let aliased = |o: &crate::plan::Output| matches!(o.file, crate::plan::OutputFile::Copy { .. });
        assert!(!outputs.iter().any(aliased), "the made event file is not the alias's");
        let made = outputs.iter().find_map(|o| match &o.file {
            crate::plan::OutputFile::Clips { id, events, picks } => Some((&o.path, id, events, picks)),
            _ => None,
        });
        let (path, id, events, picks) = made.expect("the file is one of the outputs");
        assert_eq!(*path, format!("romfs/Model/{name}.anim.bfres.zs"));
        assert_eq!(*events, format!("romfs/AnimationEvent/Animation/{name}.anim.baev.zs"));
        assert_eq!(id, "Moves");
        let want =
            clips::Pick { game: "X".into(), clip: "Run".into(), name: format!("{name}_Go"), root_scale: [2.0; 3] };
        assert_eq!(*picks, [want]);
    }

    #[test]
    fn an_actors_commands_are_checked_and_their_clips_named() {
        let mut c = Content::new("a/b", "");
        let word = c.word.clone();
        let clips = |id: &str, clip: &str| format!(r#"{{"id": "{id}", "clips": [{{"game": "X", {clip}}}]}}"#);
        let go = clips("Moves", r#""clip": "Run_F", "id": "Go"}, {"game": "X", "clip": "Walk_F""#);
        c.declare("animationFile", go.as_bytes()).unwrap();
        c.declare("animationFile", clips("More", r#""clip": "Run_F", "id": "Go""#).as_bytes()).unwrap();
        let def = |id: &str, from: &str, files: &[&str], more: &str| {
            let files: Vec<String> = files.iter().map(|f| format!(r#"{{"made": "{word}_{f}"}}"#)).collect();
            format!(r#"{{"id": "{id}", "from": "{from}", "animations": [{}], {more}}}"#, files.join(", "))
        };
        let mut why = |files: &[&str], more: &str| {
            c.declare("actor", def("Bad", "Npc_Villager", files, more).as_bytes()).unwrap_err().to_string()
        };
        for (commands, want) in [
            ("{}", "is an object of 1 to 256 of its commands"),
            (r#"["Run"]"#, "is an object of 1 to 256 of its commands"),
            (r#"{"": "Run"}"#, "a command's name is 1 to 127 bytes"),
            (r#"{"Run": "Run"}"#, "command Run is set to itself"),
            (r#"{"Run": ""}"#, "the command it plays as is a name of 1 to 127 bytes"),
            (r#"{"Run": 3}"#, "command Run is the name of the command it plays as, or { clip }"),
            (r#"{"Run": {"clip": 3}}"#, "\"clip\" is a clip's name, 1 to 127 bytes"),
            (r#"{"Run": {"clip": "X", "game": "Y"}}"#, "game"),
            (r#"{"Run": {"clip": ":Gone"}}"#, "command Run: no clip of Moves is \"Gone\""),
        ] {
            let e = why(&["Moves"], &format!(r#""commands": {commands}"#));
            assert!(e.contains(want), "{commands}: {e}");
        }
        let e = why(&["Moves", "More"], r#""commands": {"Run": {"clip": ":Go"}}"#);
        assert!(e.contains("both Moves and More have a clip \"Go\""), "{e}");
        let e = why(&["Moves"], r#""commands": {"Run": "Walk"}, "remove": ["ASRef"]"#);
        assert!(e.contains("adds or removes its AS component"), "{e}");
        let e = why(&["Moves"], r#""commands": {"Run": "Walk"}, "components": {"AS": {"X": 1}}"#);
        assert!(e.contains("changes its AS component"), "{e}");
        let list = r#""add": [{"ref": "AnimationRef", "from": "Npc_Elder"}], "commands": {"Run""#;
        let bad = |play: &str| format!(r#"{{"id": "Bad", "from": "Npc_Villager", {list}: {play}}}}}"#);
        let e = c.declare("actor", bad(r#"{"clip": "Sit"}"#).as_bytes()).unwrap_err().to_string();
        assert!(e.contains("its Animation component and has \"commands\" with a { clip }"), "{e}");
        assert!(c.declare("actor", bad(r#""Walk""#).replace("Bad", "Good").as_bytes()).is_ok());
        let none = r#"{"actor": "Npc_Villager", "commands": {"Run": {"clip": ":Go"}}}"#;
        let e = c.declare("changeActor", none.as_bytes()).unwrap_err().to_string();
        assert!(e.contains("\"animations\", and it has none there"), "{e}");
        let item = br#"{"id": "Sword", "from": "Weapon_Sword_Kokiri", "commands": {"Run": "Walk"}}"#;
        let e = c.declare("item", item).unwrap_err().to_string();
        assert!(e.contains("commands"), "an item plays none: {e}");

        // a clip by its id, by its name for one with none, a clip of the game's as it is, and one of a copied actor's file
        let more = r#""commands": {"Run": {"clip": ":Go"}, "Walk": {"clip": ":Walk_F"}, "Wait": {"clip": "Wait_B"}, "Hop": "Run"}"#;
        let first = c.declare("actor", def("One", "Npc_Villager", &["Moves"], more).as_bytes()).unwrap();
        let more = format!(r#"{{"id": "Two", "from": "{first}", "commands": {{"Run": {{"clip": ":Go"}}}}}}"#);
        let second = c.declare("actor", more.as_bytes()).unwrap();
        let outputs = c.outputs(&crate::plan::Game::default()).unwrap();
        let text = |path: String| match &outputs.iter().find(|o| o.path == path).expect("an output").file {
            crate::plan::OutputFile::Bytes(b) => String::from_utf8(b.clone()).unwrap(),
            _ => unreachable!(),
        };
        let made = format!("{word}_Moves_Go");
        let clip = |command: &str, name: &str| (command.to_owned(), asb::Play::Clip(name.to_owned()));
        assert_eq!(
            asb::changes(text(format!("packs/{first}/commands.json")).as_bytes()).unwrap(),
            [
                clip("Run", &made),
                clip("Walk", "Walk_F"),
                clip("Wait", "Wait_B"),
                ("Hop".to_owned(), asb::Play::As("Run".to_owned())),
            ]
        );
        let changes = asb::changes(text(format!("packs/{second}/commands.json")).as_bytes()).unwrap();
        assert_eq!(changes, [clip("Run", &made)]);
        let spec = text(format!("packs/{second}.txt"));
        assert!(spec.contains(&format!("\ncommands ASRef packs/{second}/commands.json\n")), "{spec}");
    }

    #[test]
    fn animations_and_the_rows_list_they_go_into_are_not_both_written() {
        let mut c = Content::new("a/b", "");
        for path in ["AnimationResources", "/AnimationResources/0/ModelProjectName"] {
            let def = format!(
                r#"{{"id": "A", "from": "Npc_Villager", "animations": [{{"game": "X"}}],
                    "rows": {{"ActorInfo": {{"{path}": []}}}}}}"#
            );
            let e = c.declare("actor", def.as_bytes()).unwrap_err().to_string();
            assert!(e.contains("writes its ActorInfo row's AnimationResources and has \"animations\""), "{e}");
        }
        let def = r#"{"actor": "Npc_Villager", "animations": [{"game": "X"}], "rows": {"ActorInfo": {"AnimationResources": []}}}"#;
        let e = c.declare("changeActor", def.as_bytes()).unwrap_err().to_string();
        assert!(e.contains("writes its ActorInfo row's AnimationResources"), "{e}");
        // (another path of the row stays the mod's)
        let def =
            r#"{"id": "A", "from": "Npc_Villager", "animations": [{"game": "X"}], "rows": {"ActorInfo": {"Size": 1}}}"#;
        c.declare("actor", def.as_bytes()).unwrap();
    }
}
