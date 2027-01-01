//! `mod blender new map FILE.blend`: a map to start from, whole enough to walk in. Every size, name and property of it is
//! decided here ([`describe`]); `blender/start.py` builds it, and the map's own export makes its JSON.

use std::path::Path;

use content::json::Json;
use content::plan::settings::{self, BASES, NOTHING, PLAIN, SETTINGS, Takes};
use serde_json::{Value, json};

use super::{Wrong, export, files, place};
use crate::args::Args;
use crate::cmd::blender::start::{Material, Mesh, Object, Start, Text, What};
use crate::cmd::blender::{self, start};
use crate::cmd::init::title_of;
use crate::cx::BuilderCx;
use crate::download::ScratchDir;
use crate::error::{Error, Result};
use crate::moddir::ModDir;
use crate::out::Out;

/// The metres of its side, when `--size` says none; the fewest (the pond and the steps fit), and the most.
const SIZE: f64 = 24.0;
const SIZES: std::ops::RangeInclusive<f64> = 16.0..=200.0;
/// The letters its name gives its objects' names, whose ids are at most 24.
const LETTERS: usize = 14;

/// How to go on, in the file itself: every kind of object an export knows.
const READ_ME: &str = "\
A map for Longshot to start from. Change anything, save, then run in a terminal:

    Longshot.exe mod map <this file>     (writes the map's .json)
    Longshot.exe mod check
    Longshot.exe mod run                 (the map is in Cheats > Teleport)

One unit is one metre. An object faces the front view (Numpad 1).
What an object is, its custom properties say (Object Properties > Custom Properties):

    (none, a mesh)          seen and solid. solid = 0: only seen. drawn = 0: only solid
    (none, a light)         a point light. flicker = 1: as a flame
    actor = \"Obj_Pot\"       one of the game's objects stands here, solid as it is in the game
    entrance = 1            Link arrives here. title: its name in the Teleport list
    exit = \"CaveMouth\"      a box: who walks into it goes to that entrance
    water = \"water\"         a box, its top the surface (or \"lava\", \"bog\")
    grotto = 1              a hole to fall into. floor: the name of an object on the floor under it
    plants = \"turf\"         a mesh that grass grows on

A material's name starts with what Link walks on: Stone, Dirt, Grass, Sand, Snow, Metal, Wood, Ice.

@SETTINGS@
The way out leads to an entrance in a map of the game's. It is not in this file: it is in the .json, under \"entrances\".
What you write there stays when you run mod map again.

Everything a map can have: docs/modding/content.md, \"Build it in Blender\".
";

/// The text in the file: how to go on, with the bases and the settings a map has.
pub(super) fn read_me() -> String {
    let mut said = String::from(
        "What the map starts from, and its settings: run Longshot.exe mod catalog --open <this file>, then N in the 3D view\n\
         and the Longshot tab. They are the scene's properties too (Scene Properties > Custom Properties):\n\n",
    );
    let mut line = |name: &str, about: &str| said.push_str(&format!("    {name:<24}{about}\n"));
    for (base, about) in BASES {
        line(&format!("like = \"{base}\""), about);
    }
    line("like = \"SageRoom\"", "one of the game's maps: its sky, its light and its rules");
    for s in &SETTINGS {
        let takes = match s.takes {
            Takes::Words(w) => w.join(", "),
            Takes::GameMap => "a map of the game's".to_owned(),
        };
        line(s.key, &format!("{} ({takes})", s.about));
    }
    said.push_str("\nA setting you leave out is that of what the map is like.\n");
    READ_ME.replace("@SETTINGS@", said.trim_end())
}

/// Runs it.
pub(crate) fn new(a: &Args, file: &Path, cx: &BuilderCx<'_>, out: &mut Out) -> Result<()> {
    let like = a.value("--like").unwrap_or(PLAIN);
    let said = Json::Object(vec![("like".to_owned(), Json::String(like.to_owned()))]);
    settings::ok(&said).map_err(|why| Error::Usage(format!("mod blender: --like {like}: {why}")))?;
    let size = a.value("--size").map_or(Some(SIZE), |s| s.parse().ok()).filter(|s| SIZES.contains(s));
    let size = size.ok_or_else(|| {
        Error::Usage(format!("mod blender: --size: the metres of its side, {} to {}", SIZES.start(), SIZES.end()))
    })?;
    let file = super::blend("blender", file)?;
    let failed = |e: Wrong| match e {
        Wrong::Scene(lines) => Error::Failed(lines),
        Wrong::Run(e) => e,
    };
    let (folder, root, name) = place(&file, None).map_err(failed)?;
    let parts = folder.join(&name);
    start::all_free([&*file, &folder.join(format!("{name}.json")), &parts])?;
    let named = a.value("--blender").map(|o| std::path::absolute(o).map_err(|e| Error::io(o, e))).transpose()?;
    let program = blender::find(named)?;
    let scratch = ScratchDir::new(cx.cache_dir.join("tmp").join(format!("start-{}", std::process::id())))?;
    std::fs::create_dir_all(&folder).map_err(|e| Error::io(&folder, e))?;
    start::write(&program, &describe(&name, like, size), &file, scratch.path())?;
    let made = export(&file, None, &program, scratch.path(), Some(back(&name)));
    let (json, mut notes, made) = made.map_err(|e| {
        // (the file is this run's own, and the next run's to make)
        let _ = std::fs::remove_file(&file);
        failed(e)
    })?;
    if ModDir::open(&root).is_ok_and(|m| m.manifest.is_ok_and(|m| !m.adds_content())) {
        notes.push("mod.toml: add \"content.add\" to its \"permissions\", or the map is not in the game".into());
    }
    out.line(format!("wrote {} and {}", file.display(), json.display()));
    for n in &notes {
        out.line(format!("note: {n}"));
    }
    out.line(
        "next: mod check, then mod run: the map is in Cheats > Teleport. Change it in Blender, save, then mod map",
    );
    out.result(json!({"kind": "map", "file": file, "json": json, "made": made, "notes": notes}));
    Ok(())
}

/// What its objects' names start with: the map's own id, cut.
fn stem(name: &str) -> String {
    files::id_of(&format!("{name}.blend")).chars().take(LETTERS).collect()
}

/// The entrance its way out leads to: a map of the game's is in no .blend, so this is the JSON's from the start, as if the
/// author had written it. In Kokiri Forest, on the open ground.
pub(super) fn back(name: &str) -> Json {
    let entrance = json!({
        "id": format!("{}Back", stem(name)), "map": "KokiriForest", "age": "child", "position": [-84, 117, -6], "face": 0,
        "listed": false
    });
    content::json::parse(json!({"entrances": [entrance]}).to_string().as_bytes()).unwrap_or(Json::Null)
}

/// The map: a ground `size` metres wide with a wall round it, steps, a pond, a torch, a way in and a way out. From
/// nothing: a slab to arrive on, the way in and the way out.
pub(super) fn describe(name: &str, like: &str, size: f64) -> Start {
    let (half, stem) = (size / 2.0, stem(name));
    let object = |name: &str, within: &'static str, at: [f64; 3], props: Value, what: What| Object {
        name: name.to_owned(),
        within,
        at,
        turn: [0.0; 3],
        scale: [1.0; 3],
        label: !matches!(what, What::Mesh(_)),
        props,
        what,
    };
    let of_map = |part: &str| format!("{stem}{part}");
    let cube = || What::Empty { shown: "CUBE", size: 1.0 };
    let (shapes, ways) = ("Ground and walls", "Ways in and out");

    // (the pond: 6 m wide, its banks a slope he walks out on; its water a little into the banks, all round)
    let (pond, wide, flat, deep, surface) = (half / 2.0, 3.0, 1.0, 1.5, 0.2);
    let wet = wide - (wide - flat) * surface / deep + 0.1;
    let mut ground = Mesh::of(&["Grass", "Dirt"]);
    let lines = lines(-half, half, pond - wide, pond + wide);
    for (x, y) in lines.windows(2).flat_map(|x| lines.windows(2).map(move |y| (x, y))) {
        let in_pond = |v: &[f64]| (pond - wide..pond + wide).contains(&v[0]);
        if !(in_pond(x) && in_pond(y)) {
            ground.face(0, [[x[0], y[0], 0.0], [x[1], y[0], 0.0], [x[1], y[1], 0.0], [x[0], y[1], 0.0]]);
        }
    }
    let ring = |r: f64, z: f64| [(-r, -r), (r, -r), (r, r), (-r, r)].map(|(x, y)| [pond + x, pond + y, z]);
    let (rim, bed) = (ring(wide, 0.0), ring(flat, -deep));
    for k in 0..4 {
        let next = (k + 1) % 4;
        ground.face(1, [rim[k], rim[next], bed[next], bed[k]]);
    }
    ground.face(1, bed);

    let (inner, tall) = (half - 0.5, 3.0);
    let mut walls = Mesh::of(&["Stone"]);
    walls.block(0, [-half, inner, 0.0], [half, half, tall]);
    walls.block(0, [-half, -half, 0.0], [half, -inner, tall]);
    walls.block(0, [-half, -inner, 0.0], [-inner, inner, tall]);
    walls.block(0, [inner, -inner, 0.0], [half, inner, tall]);

    // (five steps of 20 cm, the last one a place to stand)
    let (mut steps, left, rise, run) = (Mesh::of(&["Wood"]), -half / 2.0, 0.2, 0.35);
    for n in 0..5 {
        let (n, long) = (f64::from(n), if n == 4 { 2.0 } else { run });
        steps.block(0, [left - 1.0, n * run, 0.0], [left + 1.0, n * run + long, (n + 1.0) * rise]);
    }

    let bare = like == NOTHING;
    let arrives = if bare { 0.0 } else { 4.0 - half };
    let title = json!({"entrance": 1, "title": title_of(name)});
    let arrows = What::Empty { shown: "ARROWS", size: 1.0 };
    let mut arrival = object(&of_map("Arrival"), ways, [0.0, arrives, 0.0], title, arrows);
    // (away from the way out, which is behind him)
    arrival.turn = [0.0, 0.0, 180.0];
    let mut leave = object(&of_map("WayOut"), ways, [0.0, arrives - 2.5, 1.5], json!({"exit": of_map("Back")}), cube());
    leave.scale = [1.5, 0.6, 1.5];
    let middle = -(surface + deep) / 2.0;
    let mut pool = object(&of_map("Pond"), "Water", [pond, pond, middle], json!({"water": "water"}), cube());
    pool.scale = [wet, wet, (deep - surface) / 2.0];
    let torch = json!({"actor": "Obj_CandleStick_A_01"});
    let stands = What::Empty { shown: "PLAIN_AXES", size: 0.5 };
    let torch = object(&of_map("Torch"), "Objects of the game", [3.0, arrives, 0.0], torch, stands);
    let lit = What::Light { kind: "POINT", watts: 125.0, color: [1.0, 0.45, 0.15], radius: 0.15 };
    let light = object(&of_map("TorchLight"), "Lights", [3.0, arrives, 2.0], json!({"flicker": 1}), lit);

    let plain = |name, color, roughness| Material { name, color, roughness, props: json!({}) };
    let texts = vec![Text { name: "READ ME", text: read_me() }];
    if bare {
        let mut slab = Mesh::of(&["Stone"]);
        slab.block(0, [-4.0, -4.0, -0.5], [4.0, 4.0, 0.0]);
        return Start {
            collection: title_of(name),
            scene: json!({"like": like}),
            materials: vec![plain("Stone", [0.25, 0.24, 0.22], 0.85)],
            objects: vec![object("Ground", shapes, [0.0; 3], json!({}), What::Mesh(slab)), arrival, leave],
            texts,
        };
    }
    Start {
        collection: title_of(name),
        scene: json!({"like": like}),
        materials: vec![
            plain("Grass", [0.09, 0.2, 0.04], 0.9),
            plain("Dirt", [0.17, 0.1, 0.05], 0.95),
            plain("Stone", [0.25, 0.24, 0.22], 0.85),
            plain("Wood", [0.22, 0.11, 0.05], 0.8),
        ],
        objects: vec![
            object("Ground", shapes, [0.0; 3], json!({}), What::Mesh(ground)),
            object("Walls", shapes, [0.0; 3], json!({}), What::Mesh(walls)),
            object("Steps", shapes, [0.0; 3], json!({}), What::Mesh(steps)),
            arrival,
            leave,
            pool,
            torch,
            light,
        ],
        texts,
    }
}

/// Where the ground is cut, from `low` to `high`: at `a` and `b`, and between them in parts of at most 8 m.
fn lines(low: f64, high: f64, a: f64, b: f64) -> Vec<f64> {
    let mut out = vec![low];
    for (from, to) in [(low, a), (a, b), (b, high)] {
        let parts = ((to - from) / 8.0).ceil().max(1.0) as u32;
        let cut = |n| from + (to - from) * f64::from(n) / f64::from(parts);
        out.extend((1..parts).map(cut).chain([to]));
    }
    out
}
