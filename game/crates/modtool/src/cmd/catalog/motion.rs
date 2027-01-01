//! The game's motion: each clip of its animation files (`Model/<name>.anim.bfres.zs`) and each camera move of its scenes
//! (`CameraAnimation/<scene>.camera.bfres.zs`), as a `.glb` Blender plays.
//!
//! A clip is its character's bones at rest, by the names [`super::super::skeleton`] gives them, and the clip on them: 60
//! frames a second, a key a frame. Blender puts it on the character's own model, whose bones are the same. A camera move
//! is one camera. The reader is `content::assets::bfres_anim`.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use content::assets::bfres::{self, Bone};
use content::assets::bfres_anim::{self, CameraMove, Clip, FPS, Pose};
use content::plan::{game_name_ok, names_a_word};
use serde_json::{Value, json};

use super::super::data::{Row as Line, row_id};
use super::super::skeleton;
use super::kind::{Game, Kind, Row, To, file};
use super::model::of_actor;
use super::packed;
use crate::gamedata::{ASSET, marked};

/// The clips and the camera moves.
pub(crate) struct Motions;

const FOLDER: (&str, &str) = ("game/motions", ".glb");
const CLIPS: (&str, &str) = ("Model", ".anim.bfres.zs");
const CAMERAS: (&str, &str) = ("CameraAnimation", ".camera.bfres.zs");
/// The most frames a clip `mod anim` writes has.
const WRITTEN_MAX: u32 = 1023;
/// The most bytes of keys one entry is written with.
const KEYS_MAX: usize = 256 << 20;

type Failed = String;

/// Each actor: its model when it has one, and the animation files its row names.
pub(crate) type Players = BTreeMap<String, (Option<String>, Vec<String>)>;

fn players(game: &mut Game<'_>) -> crate::error::Result<Rc<Players>> {
    if let Some(all) = &game.players {
        return Ok(Rc::clone(all));
    }
    let files = |r: &Line| -> Vec<String> {
        let list = r.get("AnimationResources").and_then(Value::as_array).into_iter().flatten();
        list.filter_map(|a| Some(a.get("ModelProjectName")?.as_str()?.to_owned())).collect()
    };
    let rows = game.reader.table("ActorInfo")?;
    let all: Rc<Players> = Rc::new(rows.iter().map(|r| (row_id(r), (of_actor(r), files(r)))).collect());
    game.players = Some(Rc::clone(&all));
    Ok(all)
}

/// The bones of a model, read once; None when it doesn't read.
fn bones_of(game: &mut Game<'_>, model: &str) -> Option<Rc<Vec<Bone>>> {
    if let Some(bones) = game.bones.get(model) {
        return bones.clone();
    }
    let read = game.reader.read(&format!("Model/{model}.bfres.zs")).ok();
    let bones = read.and_then(|b| bfres::skeleton(&b).ok()).map(Rc::new);
    game.bones.insert(model.to_owned(), bones.clone());
    bones
}

/// A camera move's name in its scene: a list of views keeps its file's ending, for the scene that has both of a name.
fn move_name(c: &CameraMove) -> String {
    format!("{}{}", c.name, if c.is_list() { ".recb" } else { "" })
}

fn row(name: String, from: &str, about: Value) -> Row {
    let files = vec![file(FOLDER.0, &name, FOLDER.1)];
    let about = about.as_object().cloned().unwrap_or_default();
    Row { name, from: from.to_owned(), files, about, ..Row::default() }
}

/// A length in seconds, to a hundredth.
fn seconds(frames: u32) -> f64 {
    (f64::from(frames) / f64::from(FPS) * 100.0).round() / 100.0
}

impl Kind for Motions {
    fn name(&self) -> &'static str {
        "motion"
    }

    fn folders(&self) -> &'static [(&'static str, &'static str)] {
        &[FOLDER]
    }

    fn writer(&self) -> u32 {
        1
    }

    fn list(&self, game: &mut Game<'_>) -> crate::error::Result<Vec<Row>> {
        let actors = players(game)?;
        let mut out = Vec::new();
        for from in game.reader.under(CLIPS.0) {
            let Some(name) = from.strip_prefix("Model/").and_then(|f| f.strip_suffix(CLIPS.1)) else { continue };
            let read = game.reader.read(&from).map_err(|e| e.to_string());
            let clips = match read.and_then(|b| bfres_anim::clips(&b).map_err(|e| e.to_string())) {
                Ok(clips) => clips,
                Err(why) => {
                    out.push(Row { unread: Some(why), ..row(name.to_owned(), &from, json!({"kind": "clips"})) });
                    continue;
                }
            };
            let listed: Vec<String> = actors
                .iter()
                .filter(|(_, (_, files))| files.iter().any(|f| f == name))
                .map(|(a, _)| a.clone())
                .collect();
            // (a scene's own file is on no actor's list: it is named after its scene and the actor it moves)
            let scene = || {
                let with_model = actors.iter().filter(|(_, (model, _))| model.is_some()).map(|(a, _)| a);
                with_model.filter(|a| name.strip_suffix(a.as_str()).is_some_and(|s| s.ends_with('_')))
            };
            let used = if listed.is_empty() {
                scene().max_by_key(|a| a.len()).cloned().into_iter().collect()
            } else {
                listed.clone()
            };
            let bodies = used.iter().filter_map(|a| actors.get(a)).any(|(model, _)| model.is_some());
            for (clip, c) in clips {
                let c = match c {
                    Ok(c) => c,
                    Err(why) => {
                        let about = json!({"kind": "clip", "clip": clip});
                        let bad = row(format!("{name}/{clip}"), &from, about);
                        out.push(Row { unread: Some(why.to_string()), used: used.clone(), ..bad });
                        continue;
                    }
                };
                let mut about = json!({"kind": "clip", "clip": c.name, "seconds": seconds(c.frames), "frames": c.frames,
                    "bones": c.bones, "loops": c.looping});
                if c.frames > WRITTEN_MAX {
                    about["note"] = json!("longer than the 1023 frames mod anim writes at most");
                }
                let mut r = row(format!("{name}/{}", c.name), &from, about);
                r.used.clone_from(&used);
                if used.is_empty() {
                    r.unread = Some("no actor of the game names its file, so its bones are not known".to_owned());
                } else if !bodies {
                    r.unread =
                        Some("the actors that name its file have no model, so its bones are not known".to_owned());
                }
                if !listed.is_empty() && game_name_ok(name) && !names_a_word(name) {
                    r.how = format!("on an actor of yours made from {}, animations: [{{ game: \"{name}\" }}]", used[0]);
                }
                out.push(r);
            }
        }
        for from in game.reader.under(CAMERAS.0) {
            let Some(scene) = from.strip_prefix("CameraAnimation/").and_then(|f| f.strip_suffix(CAMERAS.1)) else {
                continue;
            };
            let read = game.reader.read(&from).map_err(|e| e.to_string());
            match read.and_then(|b| bfres_anim::cameras(&b).map_err(|e| e.to_string())) {
                Ok(all) => out.extend(all.iter().map(|(name, c)| {
                    let c = match c {
                        Ok(c) => c,
                        Err(why) => {
                            let bad = row(format!("{scene}.camera/{name}"), &from, json!({"kind": "camera"}));
                            return Row { unread: Some(why.to_string()), used: vec![scene.to_owned()], ..bad };
                        }
                    };
                    let how = if c.is_list() { "a list of views, mixed here in a line" } else { "a camera on curves" };
                    let about = json!({"kind": "camera", "seconds": seconds(c.frames), "frames": c.frames, "made": how,
                        "note": "to look at: a scene of yours has its own, the camera of its cinematic/1"});
                    Row {
                        used: vec![scene.to_owned()],
                        ..row(format!("{scene}.camera/{}", move_name(c)), &from, about)
                    }
                })),
                Err(why) => {
                    let bad = row(format!("{scene}.camera"), &from, json!({"kind": "camera"}));
                    out.push(Row { unread: Some(why), ..bad });
                }
            }
        }
        Ok(out)
    }

    fn size(&self, _: &mut Game<'_>, row: &Row) -> Result<u64, Failed> {
        let number = |k: &str, none: u64| row.about.get(k).and_then(Value::as_u64).unwrap_or(none);
        // (most of a clip's bones only turn: a turn a frame)
        Ok(4096 + (number("frames", 0) + 1) * 16 * number("bones", 2) + 300 * number("bones", 2))
    }

    fn write(&self, game: &mut Game<'_>, row: &Row, to: &mut To<'_>) -> Result<(), Failed> {
        let b = game.file(&row.from)?;
        let (_, name) = row.name.split_once('/').ok_or("no clip of that name")?;
        if row.from.ends_with(CAMERAS.1) {
            let all = bfres_anim::cameras(&b).map_err(|e| e.to_string())?;
            let c = all.iter().filter_map(|(_, c)| c.as_ref().ok()).find(|c| move_name(c) == name);
            return to.put(&row.files[0], &camera_glb(c.ok_or("its file has no such camera")?));
        }
        let clip = bfres_anim::clip(&b, name).map_err(|e| e.to_string())?;
        let actors = players(game).map_err(|e| e.to_string())?;
        // (the skeleton of the actors that play it with the most of its bones: most often the first's)
        let mut best: Option<Fit<'_>> = None;
        let mut tried = BTreeSet::new();
        for model in row.used.iter().filter_map(|a| actors.get(a)?.0.as_deref()).filter(|m| tried.insert(*m)) {
            let Some(bones) = bones_of(game, model) else { continue };
            let has: BTreeSet<&str> = bones.iter().map(|b| b.name.as_str()).collect();
            let lacks: Vec<&str> = clip.bones.iter().map(|c| c.bone.as_str()).filter(|b| !has.contains(b)).collect();
            if best.as_ref().is_none_or(|b| lacks.len() < b.lacks.len()) {
                let whole = lacks.is_empty();
                best = Some(Fit { model, bones, lacks });
                if whole {
                    break;
                }
            }
        }
        let all = clip.bones.len();
        let best = best.filter(|b| b.lacks.len() < all);
        let Fit { model, bones, lacks } = best.ok_or("no model of its actors has its bones")?;
        to.put(&row.files[0], &clip_glb(&clip, &bones)?)?;
        if !lacks.is_empty() {
            to.say(lacking(&lacks, all, model));
        }
        Ok(())
    }
}

/// A model a clip is tried on: its bones, and those the clip moves that it has not.
struct Fit<'a> {
    model: &'a str,
    bones: Rc<Vec<Bone>>,
    lacks: Vec<&'a str>,
}

/// What is said of a clip that moves bones its character's model has not: written without them.
fn lacking(lacks: &[&str], all: usize, model: &str) -> String {
    const NAMED: usize = 8;
    let more = if lacks.len() > NAMED { format!(" and {} more", lacks.len() - NAMED) } else { String::new() };
    let named = lacks.iter().take(NAMED).copied().collect::<Vec<_>>().join(", ");
    format!("{} of its {all} bones written, {model} has no {named}{more}", all - lacks.len())
}

/// The bytes and tables of a glTF being made.
#[derive(Default)]
struct Parts {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    samplers: Vec<Value>,
    channels: Vec<Value>,
}

impl Parts {
    /// `values`, `width` a key, as an accessor: its index.
    fn floats(&mut self, values: &[f32], width: usize) -> usize {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.views.push(json!({"buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len()}));
        self.bin.extend_from_slice(&bytes);
        let kind = ["", "SCALAR", "", "VEC3", "VEC4"].get(width).copied().unwrap_or("MAT4");
        self.accessors.push(json!({"bufferView": self.views.len() - 1, "componentType": 5126,
            "count": values.len() / width, "type": kind}));
        self.accessors.len() - 1
    }

    /// The times of a track, never going back, as an accessor: a glTF tells the first and the last of them.
    fn times(&mut self, times: &[f32]) -> usize {
        let at = self.floats(times, 1);
        self.accessors[at]["min"] = json!([times.first()]);
        self.accessors[at]["max"] = json!([times.last()]);
        at
    }

    fn track(&mut self, target: Value, times: usize, values: &[f32], width: usize) {
        let output = self.floats(values, width);
        self.samplers.push(json!({"input": times, "output": output, "interpolation": "LINEAR"}));
        self.channels.push(json!({"sampler": self.samplers.len() - 1, "target": target}));
    }

    /// The file: `doc` with what was put in, its motion called `name`.
    fn done(self, name: &str, mut doc: Value) -> Vec<u8> {
        doc["asset"] = json!({"version": "2.0",
            "generator": "Longshot.exe mod catalog (made of your own game's motion: never ship it)"});
        doc["scene"] = json!(0);
        doc["animations"] = json!([{"name": marked(name), "extras": {ASSET: name}, "samplers": self.samplers,
            "channels": self.channels}]);
        doc["accessors"] = json!(self.accessors);
        doc["bufferViews"] = json!(self.views);
        doc["buffers"] = json!([{"byteLength": self.bin.len()}]);
        packed(&doc, self.bin)
    }
}

/// The times of `frames` + 1 keys, in seconds.
fn times(frames: u32) -> Vec<f32> {
    (0..=frames).map(|f| f as f32 / FPS).collect()
}

/// `q` on the side of the turn before it: no turn the long way round between two frames.
fn beside(last: &mut [f32; 4], q: [f32; 4]) -> [f32; 4] {
    let dot: f32 = last.iter().zip(&q).map(|(a, b)| a * b).sum();
    *last = if dot < 0.0 { q.map(|v| -v) } else { q };
    *last
}

/// A clip on the bones of `bones`, those it does not have left out.
fn clip_glb(clip: &Clip, bones: &[Bone]) -> Result<Vec<u8>, Failed> {
    let frames = clip.head.frames;
    let mut p = Parts::default();
    let all = p.times(&times(frames));
    let first = p.times(&[0.0]);
    let (mut nodes, roots, binds) = skeleton::skin(bones, 0);
    for (i, bone) in bones.iter().enumerate() {
        nodes[i]["extras"] = json!({ASSET: bone.name});
        let Some(m) = clip.bones.iter().find(|m| m.bone == bone.name) else { continue };
        let rest = Pose::rest(bone);
        for (part, path) in ["scale", "rotation", "translation"].into_iter().enumerate() {
            if !m.gives()[part] {
                continue;
            }
            // (one key for what the clip holds still)
            let (keys, last) = if m.moves()[part] { (all, frames) } else { (first, 0) };
            let mut side = rest.turn;
            let values: Vec<f32> = (0..=last)
                .flat_map(|f| {
                    let at = m.pose(f as f32, rest);
                    match part {
                        0 => at.scale.to_vec(),
                        1 => beside(&mut side, at.turn).to_vec(),
                        _ => at.at.to_vec(),
                    }
                })
                .collect();
            if p.bin.len() + 4 * values.len() > KEYS_MAX {
                return Err("it is too long to write".to_owned());
            }
            p.track(json!({"node": i, "path": path}), keys, &values, if part == 1 { 4 } else { 3 });
        }
    }
    let binds: Vec<f32> = binds.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    let binds = p.floats(&binds, 16);
    let joints: Vec<usize> = (0..nodes.len()).collect();
    let name = &clip.head.name;
    // (a skin with no mesh: Blender makes an armature of the bones it names)
    Ok(p.done(
        name,
        json!({"scenes": [{"nodes": roots}], "nodes": nodes,
        "skins": [{"name": marked(name), "extras": {ASSET: name}, "joints": joints, "inverseBindMatrices": binds}]}),
    ))
}

/// A camera move: one camera, its place, its turn and its field of view.
fn camera_glb(c: &CameraMove) -> Vec<u8> {
    let mut p = Parts::default();
    let all = p.times(&times(c.frames));
    let views: Vec<_> = (0..=c.frames).map(|f| c.view(f as f32)).collect();
    let mut side = views[0].turn;
    let eyes: Vec<f32> = views.iter().flat_map(|v| v.eye).collect();
    let turns: Vec<f32> = views.iter().flat_map(|v| beside(&mut side, v.turn)).collect();
    let fovs: Vec<f32> = views.iter().map(|v| v.fov).collect();
    p.track(json!({"node": 0, "path": "translation"}), all, &eyes, 3);
    p.track(json!({"node": 0, "path": "rotation"}), all, &turns, 4);
    let zooms = fovs.iter().any(|f| (f - fovs[0]).abs() > 1e-5);
    if zooms {
        let pointer = json!({"pointer": "/cameras/0/perspective/yfov"});
        let target = json!({"path": "pointer", "extensions": {"KHR_animation_pointer": pointer}});
        p.track(target, all, &fovs, 1);
    }
    let [near, far] = c.depth.unwrap_or([0.1, 1000.0]);
    let lens = json!({"aspectRatio": c.aspect, "yfov": fovs[0], "znear": near, "zfar": far});
    let mut doc = json!({"scenes": [{"nodes": [0]}],
        "nodes": [{"name": c.name, "camera": 0, "extras": {ASSET: c.name}, "translation": views[0].eye,
            "rotation": views[0].turn}],
        "cameras": [{"name": marked(&c.name), "type": "perspective", "perspective": lens}]});
    if zooms {
        doc["extensionsUsed"] = json!(["KHR_animation_pointer"]);
    }
    p.done(&c.name, doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bfres::Rotation;
    use bfres_anim::make;
    use content::byml::{Dict, Document, Node};

    fn bones() -> Vec<Bone> {
        let bone = |name: &str, parent, translation| Bone {
            name: name.into(),
            parent,
            scale: [1.0; 3],
            rotation: Rotation::Euler([0.1, 0.2, 0.3]),
            translation,
        };
        vec![
            bone("Root", None, [0.0, 1.0, 0.0]),
            bone("Arm", Some(0), [0.25, 0.0, 0.0]),
            bone("Hand", Some(1), [0.0, 0.25, 0.0]),
            bone("Hat", Some(0), [0.0, 0.5, 0.0]),
        ]
    }

    /// A clip taken out and written again by `mod anim` is the same motion: each bone within 0.01 degree and 0.01 mm at
    /// each frame, and within 0.05 degree halfway between two (one key a frame, a straight line between them). As
    /// it is taken out it is refused, by its marked name.
    #[test]
    fn a_clip_taken_out_and_written_again_moves_the_same() {
        let was = bfres_anim::clip(&make::clip(), "Wave").expect("the made-up clip");
        let s = crate::testing::Scratch::new("motion-round");
        let taken = clip_glb(&was, &bones()).expect("its glb");
        let g = crate::anim::read_gltf(&s.write("taken.glb", &taken)).expect("mod anim reads it");
        let refused = crate::anim::sample_gltf(&g, f64::from(FPS), "taken.glb").expect_err("a clip of the game's");
        assert!(refused.contains("animation 0 has no name"), "{refused}");
        let (doc, bin) = content::assets::gltf::glb(&taken).expect("a glb");
        let mut doc: Value = serde_json::from_slice(doc).expect("its json");
        doc["animations"][0]["name"] = json!("Wave");
        let named = packed(&doc, bin.expect("its keys").to_vec());
        let g = crate::anim::read_gltf(&s.write("wave.glb", named)).expect("mod anim reads it");
        let anims = crate::anim::sample_gltf(&g, f64::from(FPS), "wave.glb").expect("its clips");
        let again = crate::anim::write_anim_file(&anims, "wave", true).expect("written");
        let now = bfres_anim::clip(&again, "Wave").expect("the clip written");
        assert_eq!((now.head.frames, now.bones.len()), (40, 3), "the hat, which it does not move, is left out");
        let (mut turn, mut between, mut place) = (0f32, 0f32, 0f32);
        for a in &was.bones {
            let z = now.bones.iter().find(|z| z.bone == a.bone).expect("the same bones");
            let rest = Pose::rest(bones().iter().find(|b| b.name == a.bone).expect("a bone"));
            for f in 0..=80u8 {
                let f = f32::from(f) / 2.0;
                let (a, z) = (a.pose(f, rest), z.pose(f, rest));
                // (the angle by the distance between the two turns: the cosine of a small one says nothing in 32 bits)
                let apart = |s: f32| (0..4).map(|k| (a.turn[k] - s * z.turn[k]).powi(2)).sum::<f32>().sqrt();
                let apart = 2.0 * apart(1.0).min(apart(-1.0)).to_degrees();
                // (a corner between two frames is rounded, so places are held at the frames)
                if f.fract() == 0.0 {
                    turn = turn.max(apart);
                    place = (0..3).map(|k| (a.at[k] - z.at[k]).abs()).fold(place, f32::max);
                } else {
                    between = between.max(apart);
                }
            }
        }
        assert!(turn < 0.01 && between < 0.05 && place < 1e-5, "{turn} and {between} degrees, {place} m");
    }

    /// The game's list and what a pick writes: a scene's clip is its actor's (its file is named after it), on the bones
    /// of that actor's model; a clip of nobody's and a file that doesn't read say why they can't be written.
    #[test]
    fn a_clip_is_listed_with_who_plays_it_and_written_on_their_bones() {
        let v = crate::testing::Scratch::new("catalog-motion");
        super::super::tests::fake_game(&v, "game", &["Npc_Fake"]);
        // (and an actor with clips and no model)
        let s = |t: &str| Node::String(t.as_bytes().to_vec());
        let dict = |all: Vec<(&str, Node)>| {
            let all = all.into_iter().map(|(k, n)| (k.as_bytes().to_vec(), n)).collect();
            Node::Dict(Dict::from_entries(all).expect("a row"))
        };
        let clips = Node::Array(vec![dict(vec![("ModelProjectName", s("Shop"))])]);
        let rows = Node::Array(vec![
            dict(vec![("FmdbName", s("Npc_Fake")), ("ModelProjectName", s("Fake")), ("__RowId", s("Npc_Fake"))]),
            dict(vec![("AnimationResources", clips), ("__RowId", s("Shop"))]),
        ]);
        let table = Document { big_endian: false, version: 7, root: Some(rows) }.write().expect("a table");
        v.write("game/romfs/RSDB/ActorInfo.Product.110.rstbl.byml.zs", build_assets::zs::compress(&table));
        let put = |file: &str, b: &[u8]| v.write(&format!("game/romfs/{file}"), build_assets::zs::compress(b));
        put("Model/Opening_Npc_Fake.anim.bfres.zs", &make::clip());
        put("Model/Nobody.anim.bfres.zs", &make::clip());
        put("Model/Shop.anim.bfres.zs", &make::clip());
        put("Model/Broken.anim.bfres.zs", b"no clips");
        put("CameraAnimation/Opening.camera.bfres.zs", &make::cameras());
        let m = super::super::tests::fake_mod(&v);
        let mut b = crate::testing::FakeBuilder::new("catalog-motion");
        b.version_dir = Some(v.path().join("game"));
        let out = v.path().join("out");
        let dir = out.to_string_lossy().into_owned();
        let run = |args: &[&str]| b.run(&[&["catalog", &*m, "--out", &*dir][..], args].concat());

        let (r, text) = run(&["--list", "--kinds", "motion"]);
        assert!(r.is_ok(), "{text}");
        let list = std::fs::read_to_string(out.join("list.jsonl")).expect("the list");
        let row = |name: &str| -> Value {
            let of = |l: &str| serde_json::from_str::<Value>(l).ok().filter(|r| r["name"] == name);
            list.lines().find_map(of).unwrap_or_else(|| panic!("no {name} in {list}"))
        };
        assert_eq!(row("Opening_Npc_Fake/Wave")["used"], json!(["Npc_Fake"]));
        // (a camera and a list of views of one name: two entries)
        assert_eq!(row("Opening.camera/Look")["used"], json!(["Opening"]));
        assert!(row("Opening.camera/Look.recb")["about"]["made"].as_str().is_some_and(|m| m.contains("list")));
        for name in ["Opening_Npc_Fake/Wave", "Opening.camera/Look", "Opening.camera/Look.recb"] {
            let files = super::super::kind::texts(&row(name)["files"]);
            let read = Row { name: name.to_owned(), files, ..Row::default() };
            assert!(Motions.owns(&read), "{name}: its row is kept by the next run");
        }
        let sold = row("Shop/Wave");
        assert_eq!(sold["used"], json!(["Shop"]));
        assert!(sold["how"].as_str().is_some_and(|h| h.contains("animations: [{ game: \"Shop\" }]")), "{sold}");
        for (name, why) in [("Nobody/Wave", "no actor of"), ("Shop/Wave", "have no model"), ("Broken", "")] {
            let r = row(name);
            assert!(r["unread"].as_str().is_some_and(|w| w.contains(why)), "{name} says why not: {r}");
        }

        let (r, text) = run(&["--take", "motion:Opening_Npc_Fake/Wave,motion:Opening.camera/*"]);
        assert!(r.is_ok() && text.contains("wrote 4 ("), "{text}");
        assert!(text.contains("Wave: 1 of its 3 bones written") && text.contains("has no Arm, Hand"), "{text}");
        let moves = [("Opening.camera/Turned", 3), ("Opening.camera/Look", 2), ("Opening.camera/Look.recb", 2)];
        for (name, tracks) in [("Opening_Npc_Fake/Wave", 3)].into_iter().chain(moves) {
            let r = row(name);
            let at = r["files"][0].as_str().expect("its file");
            let g = std::fs::read(out.join(at)).unwrap_or_else(|e| panic!("{at}: {e} ({text})"));
            let (doc, _) = content::assets::gltf::glb(&g).expect("a glb");
            let doc: Value = serde_json::from_slice(doc).expect("its JSON");
            // (the actor's model has the clip's Root alone: its size, its turn and its place)
            assert_eq!(doc["animations"][0]["channels"].as_array().map(Vec::len), Some(tracks), "{name}");
        }
    }

    #[test]
    fn a_camera_move_is_a_camera() {
        let all = bfres_anim::cameras(&make::cameras()).expect("the made-up cameras");
        let glb = |i: usize| camera_glb(all[i].1.as_ref().expect("a camera"));
        let g = glb(0);
        let (text, _) = content::assets::gltf::glb(&g).expect("a glb");
        let v: Value = serde_json::from_slice(text).expect("its JSON");
        assert_eq!((&v["nodes"][0]["camera"], v["accessors"][0]["count"].as_u64()), (&json!(0), Some(31)));
        assert_eq!(v["animations"][0]["name"], marked("Look"));
        assert!(!crate::gamedata::unmarked("game/motions/Look.glb", &g), "it carries the catalog's mark");
        // (one that zooms in and out: only the times have bounds, as its field of view ends where it starts)
        let g = glb(1);
        let v: Value = serde_json::from_slice(content::assets::gltf::glb(&g).expect("a glb").0).expect("its JSON");
        let samplers = v["animations"][0]["samplers"].as_array().expect("its tracks");
        assert_eq!((samplers.len(), &v["extensionsUsed"]), (3, &json!(["KHR_animation_pointer"])));
        for s in samplers {
            let of = |k: &str| &v["accessors"][s[k].as_u64().expect("an accessor") as usize];
            assert_eq!((&of("input")["min"], &of("input")["max"]), (&json!([0.0]), &json!([0.5])));
            assert!(of("output")["min"].is_null() && of("output")["max"].is_null());
        }
    }

    #[test]
    fn a_clip_says_how_many_of_its_bones_it_keeps() {
        assert_eq!(lacking(&["Tail"], 12, "Npc_Fake"), "11 of its 12 bones written, Npc_Fake has no Tail");
        let many: Vec<&str> = vec!["Fin"; 10];
        assert!(lacking(&many, 12, "Npc_Fake").ends_with("Fin and 2 more"));
    }
}
