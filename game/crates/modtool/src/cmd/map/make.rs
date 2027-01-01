//! A scene of Blender's as a map: the definitions `longshot/content`'s calls take, and the files they name. Blender's
//! axes (Z up, a thing faces -Y) become the game's here and nowhere else (Y up, a thing faces +Z): x, z, -y.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use content::binpatch::sha256;
use content::collision::WALK_TRIANGLES;
use content::crc::crc32;
use content::json::{self, Json};
use content::plan::settings::{self, SETTINGS};

use super::glb::{self, numbers, object, text};
use crate::cmd::blender::scene::{Corner, Face, Given, Instance, Lamp, Props, Scene, Thing, srgb};

const GROUNDS: [&str; 9] = ["stone", "dirt", "grass", "sand", "snow", "metal", "wood", "ice", "none"];
const WATERS: [&str; 3] = ["water", "lava", "bog"];
const PLANTS: [&str; 5] = ["turf", "moss", "stone", "undergrowth4", "undergrowth8"];
const AGES: [&str; 4] = ["none", "child", "adult", "both"];
/// What a thing is: the custom property that says so, and the others it may have.
pub(super) const KINDS: [(&str, &[&str]); 6] = [
    ("actor", &["params", "name", "layer", "createRange", "bakeable", "when", "solid", "navmesh"]),
    ("entrance", &["leave", "boot", "title", "listed", "always"]),
    ("exit", &["when"]),
    ("water", &["surface"]),
    ("plants", &["plant", "spacing"]),
    ("grotto", &["floor", "depth", "out", "horse"]),
];
/// What the scene's own properties may say of the map itself.
const NAMED: [&str; 3] = ["id", "like", "name"];
/// The lists of a map's JSON, in its order.
pub(super) const LISTS: [&str; 7] = ["models", "places", "lights", "entrances", "exits", "plants", "grottoes"];
/// The properties of a lamp, and of a mesh that is none of [`KINDS`].
const LAMP: &[&str] = &["intensity", "flicker"];
const MESH: &[&str] = &["solid", "drawn", "navmesh"];
const YES_NO: [&str; 4] = ["bakeable", "listed", "always", "flicker"];
/// A stand-in's `solid` for the game's own shape of its actor.
const GAMES: &str = "game";
/// The game model whose material a part of the look is drawn in when its material names none, one of its own rocks, and
/// the texture of its colour; the bumps and the roughness are the same name with `_Nrm` and `_Rgh`.
const FROM: &str = "Land_LakeHrl_Rock_B.Land_LakeHrl_Rock_B_01";
const WEARS: &str = "Land_LakeHrl_Rock_B_Alb";
/// A part of the look is of one material within a square this wide, so the game draws only those near.
const CELL: f64 = 16.0;
/// A ground's triangles, at most (`content.map`'s).
const TRIANGLES: usize = 500_000;
/// The material of the letters on a catalog's stand-in, no part of its shape.
const LETTERS: &str = "Stand-in name";
/// A plants declaration's points, at most (`content.plants`'), and those of a mesh.
const POINTS: usize = 4096;
const PLANTED: usize = 65_536;
const WATER_BOXES: usize = 64;

/// The files of a map, by their paths in the mod.
pub(super) type Files = BTreeMap<String, Vec<u8>>;
/// Faces, by the name of their material.
type Parts = BTreeMap<Rc<str>, Vec<Face>>;

/// A map made of a scene.
#[derive(Debug)]
pub(super) struct Made {
    /// What its JSON has of the scene: the map's own fields, and its lists ([`super::files::merged`] puts it in the file).
    pub(super) doc: Json,
    /// The files it names.
    pub(super) files: Files,
    /// What is worth saying.
    pub(super) notes: Vec<String>,
}

/// `v` to a tenth of a millimetre (or of a thousandth of a degree), with no -0.
pub(super) fn rounded(v: f64) -> f64 {
    format!("{v:.4}").parse().unwrap_or(v) + 0.0
}

/// A place of Blender's in the game's axes.
pub(super) fn point(p: [f64; 3]) -> [f64; 3] {
    [rounded(p[0]), rounded(p[2]), rounded(-p[1])]
}

/// A turn, as its rows.
type Turn = [[f64; 3]; 3];

/// A rotation of Blender's (its rows) between the game's axes: C R C^T, C taking x, y, z to x, z, -y.
fn game_turn([[a, b, c], [d, e, f], [g, h, i]]: Turn) -> Turn {
    [[a, c, -b], [g, i, -h], [-d, -f, e]]
}

/// A rotation of Blender's as a placement's: degrees about the game's x, then y, then z. Of its two ways to say one,
/// the one with less about x and z (a thing turned about up alone is turned about y alone).
pub(super) fn degrees(turn: Turn) -> [f64; 3] {
    let r = game_turn(turn);
    let flat = r[0][0].hypot(r[1][0]);
    let y = (-r[2][0]).atan2(flat);
    // (straight up or down: about x and z are one turn, said as x's)
    let (x, z) =
        if flat < 1e-5 { ((-r[1][2]).atan2(r[1][1]), 0.0) } else { (r[2][1].atan2(r[2][2]), r[1][0].atan2(r[0][0])) };
    let one = [x, y, z].map(f64::to_degrees);
    let half = |v: f64| if v > 0.0 { v - 180.0 } else { v + 180.0 };
    let two = [half(one[0]), if one[1] > 0.0 { 180.0 - one[1] } else { -180.0 - one[1] }, half(one[2])];
    let aside = |v: [f64; 3]| format!("{:.3}", v[0].abs() + v[2].abs()).parse::<f64>().unwrap_or(f64::INFINITY);
    (if aside(two) < aside(one) { two } else { one }).map(rounded)
}

/// The way a thing faces, in degrees about the game's y (Blender's -Y is 0).
pub(super) fn face(turn: Turn) -> f64 {
    let r = game_turn(turn);
    let y = rounded(r[0][2].atan2(r[2][2]).to_degrees());
    if y == -180.0 { 180.0 } else { y }
}

/// A turn about up alone, for a particle's: its axis lying flattest gives the way it is turned (Blender lays an object
/// on a hair along it).
fn heading(turn: Turn) -> Turn {
    let axis = |k: usize| turn.map(|row| row[k]);
    let x = [1, 2].into_iter().map(axis).fold(axis(0), |best, v| if v[2].abs() < best[2].abs() { v } else { best });
    let n = x[0].hypot(x[1]);
    let (c, s) = (x[0] / n, x[1] / n);
    [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]]
}

/// An object's name as an id: its letters and digits (`Torch.001` is `Torch001`).
fn ident(name: &str) -> String {
    name.chars().filter(char::is_ascii_alphanumeric).collect()
}

/// A material's name in a file's: as it is, or what a name can have of it and a sum of the whole.
fn in_a_name(name: &str) -> String {
    let id = ident(name);
    if id == name && id.len() <= 24 { id } else { format!("{id:.16}-{:08x}", crc32(name.as_bytes())) }
}

/// A letter, then letters and digits, at most 24.
pub(super) fn is_id(id: &str) -> bool {
    id.len() <= 24 && id.starts_with(|c: char| c.is_ascii_alphabetic()) && id.chars().all(|c| c.is_ascii_alphanumeric())
}

/// The property of this name.
fn prop<'p>(props: &'p [(String, Json)], key: &str) -> Option<&'p Json> {
    props.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// A property of the author's, not one Blender and Longshot keep for themselves.
fn own((key, _): &&(String, Json)) -> bool {
    !key.starts_with('_') && !key.starts_with("longshot_") && key != "cycles"
}

/// A value as a yes or a no: none, 0 and what is empty are a no.
fn yes(v: &Json) -> bool {
    match v {
        Json::Null => false,
        Json::Bool(b) => *b,
        Json::Number(n) => *n != 0.0,
        Json::String(s) => !s.is_empty(),
        Json::Array(v) => !v.is_empty(),
        Json::Object(v) => !v.is_empty(),
    }
}

/// A number, a yes being 1 and a no 0.
fn number(v: &Json) -> Option<f64> {
    v.as_bool().map(|b| f64::from(u8::from(b))).or(v.as_f64())
}

/// A property as the text it is meant as.
fn said(v: &Json) -> String {
    v.as_str().map_or_else(|| v.to_text(), str::to_owned)
}

/// `value` given to `key` of an object's members: in the place of the one before, else at the end.
fn set(members: &mut Props, key: &str, value: Json) {
    match members.iter_mut().find(|(k, _)| k == key) {
        Some((_, v)) => *v = value,
        None => members.push((key.to_owned(), value)),
    }
}

/// A material's ground: its property, else the ground its name starts with (`wood`, `Wood.001`, `wood_old`).
fn ground_of(name: &str, props: &[(String, Json)]) -> Option<Json> {
    if let Some(g) = prop(props, "ground") {
        return Some(g.clone());
    }
    let name = name.to_lowercase();
    let word = &name[..name.find(|c: char| !c.is_ascii_lowercase()).unwrap_or(name.len())];
    GROUNDS.contains(&word).then(|| text(word))
}

/// Places on `faces`, about `spacing` apart seen from above, each on the face it is over: the same every time. `None`
/// for too many.
fn spread(faces: &[Face], spacing: f64) -> Option<Vec<[f64; 3]>> {
    let mut out = Vec::new();
    for f in faces {
        let [a, b, c] = f.corners.map(|c| c.at);
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
        // (it faces down, or stands: nothing grows on it)
        if area < 1e-9 {
            continue;
        }
        let low = [0, 1].map(|k| (a[k].min(b[k]).min(c[k]) / spacing).floor() as i64);
        let high = [0, 1].map(|k| (a[k].max(b[k]).max(c[k]) / spacing).floor() as i64);
        let looked = (high[0] - low[0] + 1).saturating_mul(high[1] - low[1] + 1);
        if (out.len() as i64).saturating_add(looked) > 8 * PLANTED as i64 {
            return None;
        }
        for (i, j) in (low[0]..=high[0]).flat_map(|i| (low[1]..=high[1]).map(move |j| (i, j))) {
            let h = crc32(&[i.to_le_bytes(), j.to_le_bytes()].concat());
            let x = (i as f64 + f64::from(h & 0xFFFF) / 65536.0) * spacing;
            let y = (j as f64 + f64::from(h >> 16) / 65536.0) * spacing;
            let v = ((x - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (y - a[1])) / area;
            let w = ((b[0] - a[0]) * (y - a[1]) - (x - a[0]) * (b[1] - a[1])) / area;
            // (a place on an edge two faces share is one's: from 0, not to 1)
            if v >= 0.0 && w >= 0.0 && v + w < 1.0 {
                out.push(point([x, y, a[2] + v * (b[2] - a[2]) + w * (c[2] - a[2])]));
            }
        }
        if out.len() > PLANTED {
            return None;
        }
    }
    Some(out)
}

/// A thing of the map's: as it is shown, or one of those scattered.
struct Item<'s> {
    name: String,
    props: Props,
    turn: Turn,
    of: &'s Thing,
}

impl Item<'_> {
    fn prop(&self, key: &str) -> Option<&Json> {
        prop(&self.props, key)
    }

    /// The turn of it as it is seen: its axes, turned round where its scale is below 0 (Blender says a mirrored thing
    /// as another turn with a scale below 0 on all three).
    fn seen(&self) -> Turn {
        self.turn.map(|row| [0, 1, 2].map(|k| if self.of.scale[k] >= 0.0 { row[k] } else { -row[k] }))
    }

    /// The first of [`KINDS`] it is.
    fn kind(&self) -> Option<&'static str> {
        KINDS.iter().map(|(k, _)| *k).find(|k| self.prop(k).is_some())
    }
}

/// What is shown, with the actors scattered over it (by particles or geometry nodes: the object scattered is then a
/// pattern, not placed itself).
fn items(scene: &Scene) -> Vec<Item<'_>> {
    let (mut out, mut patterns, mut count) = (Vec::new(), Vec::<&str>::new(), HashMap::<&str, usize>::new());
    for t in &scene.things {
        let mut props: Props = t.props.iter().filter(own).cloned().collect();
        let (mut name, mut turn) = (t.name.clone(), t.turn);
        if let Some(instance) = t.instance {
            if instance != Instance::Collection && prop(&props, "actor").is_some() {
                patterns.push(&t.name);
            }
            let n = count.entry(&t.name).and_modify(|n| *n += 1).or_insert(1);
            let id = ident(&prop(&props, "id").map_or_else(|| name.clone(), said));
            set(&mut props, "id", text(format!("{}x{n}", &id[..id.len().min(16)])));
            name = format!("{name} ({n} of those scattered)");
            if instance == Instance::Particles {
                turn = heading(turn);
            }
        }
        out.push(Item { name, props, turn, of: t });
    }
    out.retain(|i| !patterns.contains(&&*i.name));
    out
}

/// A material of what is drawn or solid: its colour, its roughness and its pictures, by what they are (`Alb`).
struct Look {
    props: Props,
    color: String,
    rough: f64,
    pictures: Vec<(&'static str, Picture)>,
}

/// The normal map of a plain surface, as [`bumps`] makes one.
const NO_BUMPS: [u8; 4] = [128; 4];

/// A normal map of Blender's (X in red, Y in green, up) as the game's `_Nrm` textures are: X in red, green and blue, and Y
/// in alpha, down. One with no alpha has each surface lit as if it lay along its side.
fn bumps(png: &[u8]) -> Result<Vec<u8>, String> {
    let mut p = content::assets::png::decode_rgba(png, content::assets::SIDE).map_err(|e| e.to_string())?;
    for c in p.rgba.as_chunks_mut::<4>().0 {
        *c = [c[0], c[0], c[0], 255 - c[1]];
    }
    content::assets::png::encode_rgba(p.width, p.height, &p.rgba).ok_or_else(|| "it has no size".into())
}

enum Picture {
    /// One of the mod's, by its path.
    Mine(String),
    Png(Rc<[u8]>),
}

/// The materials of what is drawn or solid, by their names. The first picture that is none, or does not read, is an
/// error.
fn looks(scene: &Scene, items: &[Item]) -> Result<HashMap<Rc<str>, Look>, String> {
    let mut out = HashMap::new();
    let is_shown = |i: &&Item| match i.kind() {
        None => true,
        Some(kind) => kind != "plants" && i.prop("solid").is_some_and(|s| yes(s) && s.as_str() != Some(GAMES)),
    };
    for name in items.iter().filter(is_shown).flat_map(|i| scene.worn(i.of)) {
        if out.contains_key(&name) {
            continue;
        }
        let Some(m) = scene.material(&name) else {
            out.insert(name, Look { props: vec![], color: "#cccccc".into(), rough: 0.5, pictures: vec![] });
            continue;
        };
        let mut pictures = Vec::new();
        for (slot, input) in [("Alb", "Base Color"), ("Nrm", "Normal"), ("Rgh", "Roughness")] {
            let given = m.inputs.iter().find(|(k, _)| k == input).map(|(_, g)| g);
            let picture = match given.filter(|_| prop(&m.props, "game_texture").is_none()) {
                None => continue,
                Some(Given::Kept(path)) => Picture::Mine(path.clone()),
                Some(Given::Png(data)) if slot == "Nrm" => match bumps(data) {
                    Ok(made) => Picture::Png(made.into()),
                    Err(why) => return Err(format!("material {name}: its Normal picture does not read ({why})")),
                },
                Some(Given::Png(data)) => Picture::Png(data.clone()),
                Some(Given::Unread(image, why)) => {
                    return Err(format!("material {name}: its picture {image} does not read ({why})"));
                }
                Some(Given::Node(kind)) => {
                    return Err(format!("material {name}: {input} is an image, or a value (not a {kind} node)"));
                }
            };
            pictures.push((slot, picture));
        }
        let props = m.props.iter().filter(own).cloned().collect();
        out.insert(name, Look { props, color: srgb(m.color), rough: m.rough, pictures });
    }
    Ok(out)
}

/// The map being made: its lists, its files, what is wrong with it and what is only worth saying.
struct Map<'s> {
    scene: &'s Scene,
    folder: &'s str,
    age: &'s str,
    looks: HashMap<Rc<str>, Look>,
    bad: Vec<String>,
    notes: Vec<String>,
    files: Files,
    lists: BTreeMap<&'static str, Vec<Json>>,
    water: Vec<Json>,
    ground: Parts,
    look: BTreeMap<(Rc<str>, i64, i64), Vec<Face>>,
    walk: Parts,
    /// A file's path in small letters (on Windows `Wood` and `wood` are one file), to its path.
    names: HashMap<String, String>,
    /// The author's pictures, in small letters.
    theirs: Vec<String>,
    /// Where each thing stands, by its name.
    at: HashMap<String, [f64; 3]>,
    /// The id of each list's things, in small letters, to the first thing's name.
    ids: HashMap<(&'static str, String), String>,
}

/// The map of `scene`, its files to be in `folder` (a path in the mod, with `/`); or what is wrong with it, a line
/// each.
pub(super) fn make(scene: &Scene, folder: &str) -> Result<Made, Vec<String>> {
    let mut items = items(scene);
    let looks = looks(scene, &items).map_err(|e| vec![e])?;
    items.sort_by(|a, b| a.name.cmp(&b.name));
    let age = prop(&scene.props, "age").map_or("none", |a| a.as_str().unwrap_or_default());
    let pictures = looks.values().flat_map(|l| &l.pictures);
    let theirs = pictures.filter_map(|(_, p)| if let Picture::Mine(p) = p { Some(p.to_lowercase()) } else { None });
    let mut m = Map {
        scene,
        folder,
        age,
        theirs: theirs.collect(),
        looks,
        bad: vec![],
        notes: vec![],
        files: Files::new(),
        lists: LISTS.map(|l| (l, vec![])).into(),
        water: vec![],
        ground: Parts::new(),
        look: BTreeMap::new(),
        walk: Parts::new(),
        names: HashMap::new(),
        at: items.iter().map(|i| (i.name.clone(), i.of.at)).collect(),
        ids: HashMap::new(),
    };
    if !AGES.contains(&age) {
        m.bad.push(format!("the scene's age is one of {}", AGES.join(", ")));
    } else if age != "none" && prop(&scene.props, "like").is_some_and(|l| !l.is_null()) {
        m.bad.push(format!(
            "the scene's age is \"{age}\", and a map of your own (one with a \"like\") has none: Link keeps the age he comes \
             in with. It is for a scene whose things go in a map of the game's"
        ));
    }
    let solid = &GROUNDS[..GROUNDS.len() - 1];
    let ground = prop(&scene.props, "ground").filter(|g| !g.is_null());
    if ground.is_some_and(|g| !g.as_str().is_some_and(|g| solid.contains(&g))) {
        m.bad.push(format!("the scene's ground is one of {}", solid.join(", ")));
    }
    let own = |key: &str| prop(&scene.props, key).filter(|v| !v.is_null());
    if own("id").is_some_and(|id| !id.as_str().is_some_and(is_id)) {
        m.bad.push("the scene's id is a letter, then letters and digits, at most 24".into());
    }
    let chosen = settings_of(&scene.props);
    let like = own("like").map(|l| ("like".to_owned(), l.clone()));
    if let Err(why) = settings::ok(&Json::Object(like.into_iter().chain(chosen.iter().cloned()).collect())) {
        m.bad.push(format!("the scene: {why}"));
    }
    if own("like").is_none()
        && let Some((key, _)) = chosen.iter().find(|(k, _)| k != "sky")
    {
        m.bad.push(format!("the scene has {key} and no like: what its map starts from (outside) is missing"));
    }
    items.iter().for_each(|i| m.thing(i));
    let collision = m.collision(ground);
    if m.bad.is_empty() {
        m.draw();
    }
    if m.bad.is_empty() { Ok(m.done(collision, chosen)) } else { Err(m.bad) }
}

/// What a scene says of its map's settings, as the map's JSON has it.
fn settings_of(props: &[(String, Json)]) -> Props {
    let mut out = Props::new();
    for s in &SETTINGS {
        let Some(v) = prop(props, s.key).filter(|v| !v.is_null()) else { continue };
        out.push((s.key.to_owned(), v.clone()));
    }
    out
}

impl Map<'_> {
    fn done(mut self, collision: Option<Json>, settings: Props) -> Made {
        if collision.is_none() {
            self.notes.push("no mesh is solid: the map has no ground of its own".into());
        }
        let navmesh = self.navmesh();
        if (self.scene.unit - 1.0).abs() > 1e-6 {
            self.notes.push(format!(
                "the scene's unit scale is {}: a unit is taken as a metre all the same (Scene > Units > Unit Scale: 1 \
                 shows you the sizes of the game)",
                Json::Number(rounded(self.scene.unit))
            ));
        }
        let named = NAMED.map(|k| (k, prop(&self.scene.props, k).filter(|v| !v.is_null()).cloned()));
        let some = |(k, v): (&str, Option<Json>)| Some((k.to_owned(), v?));
        let mut doc: Props = named.into_iter().filter_map(some).collect();
        doc.extend(settings);
        doc.extend([("collision", collision), ("navmesh", navmesh)].into_iter().filter_map(some));
        doc.extend(LISTS.map(|l| (l.to_owned(), Json::Array(self.lists.remove(l).unwrap_or_default()))));
        Made { doc: Json::Object(doc), files: self.files, notes: self.notes }
    }

    fn wrong(&mut self, t: &Item, what: &str) {
        self.bad.push(format!("{}: {what}", t.name));
    }

    fn put(&mut self, to: &'static str, mut entry: Props, more: Props) {
        more.into_iter().for_each(|(k, v)| set(&mut entry, &k, v));
        self.lists.entry(to).or_default().push(Json::Object(entry));
    }

    /// The first members of a thing's entry in a list: its id and its age.
    fn entry(&mut self, t: &Item, to: &'static str) -> Props {
        let id = self.id_of(t, to);
        vec![("id".to_owned(), text(id)), ("age".to_owned(), text(self.age))]
    }

    /// The id of a thing in a list: its property `id`, else its name's letters and digits.
    fn id_of(&mut self, t: &Item, to: &'static str) -> String {
        let id = t.prop("id").map_or_else(|| ident(&t.name), said);
        if !is_id(&id) {
            let rule = "a letter, then letters and digits, at most 24";
            self.wrong(t, &format!("\"{id}\" is no id ({rule}): rename it, or give it a property id"));
        }
        let first = self.ids.entry((to, id.to_lowercase())).or_insert_with(|| t.name.clone()).clone();
        if first != t.name {
            self.wrong(t, &format!("{first} has the id {id} too: rename one, or give it a property id"));
        }
        id
    }

    /// The place a property names: an object of the scene's, by its name.
    fn place_of(&mut self, t: &Item, key: &str) -> [f64; 3] {
        let to = t.prop(key).map(said).unwrap_or_default();
        if let Some(at) = self.at.get(&to) {
            return point(*at);
        }
        self.wrong(t, &format!("{key} is the name of an object of the scene (there is no \"{to}\")"));
        [0.0; 3]
    }

    /// A thing's box as the game has one: the middle of its top, its sides, its turn about y.
    fn boxed(&mut self, t: &Item) -> ([f64; 3], [f64; 3], f64) {
        let turn = t.seen();
        // (its Z is the scene's, up or down)
        let Some(ends) = t.of.bounds.filter(|_| turn[2][2].abs() > 0.9998) else {
            self.wrong(t, "a box (an empty shown as a cube, or a mesh) turned about Z alone");
            return ([0.0; 3], [1.0; 3], 0.0);
        };
        let [low, high] = ends.map(|end| [0, 1, 2].map(|k| end[k] * t.of.scale[k].abs()));
        let top = if turn[2][2] > 0.0 { high[2] } else { low[2] };
        let middle = [(low[0] + high[0]) / 2.0, (low[1] + high[1]) / 2.0, top];
        let at = [0, 1, 2].map(|r| t.of.at[r] + (0..3).map(|k| turn[r][k] * middle[k]).sum::<f64>());
        let size = [0, 2, 1].map(|k| rounded((high[k] - low[k]).abs()));
        if size.iter().any(|s| *s <= 0.0) {
            self.wrong(t, "its box is flat: give it a height (water: how deep it is)");
        }
        (point(at), size, face(turn))
    }

    fn actor(&mut self, t: &Item, name: &Json) {
        let is_word = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '_');
        if !name.as_str().is_some_and(is_word) {
            self.wrong(t, "actor is an actor's name (Obj_CandleStick_A_01)");
        }
        let mut d = self.entry(t, "places");
        set(&mut d, "actor", name.clone());
        set(&mut d, "position", numbers(&point(t.of.at)));
        let turn = degrees(t.turn);
        if turn != [0.0; 3] {
            set(&mut d, "rotation", numbers(&turn));
        }
        let scale = [0, 2, 1].map(|k| rounded(t.of.scale[k]));
        if scale.iter().any(|s| *s <= 0.0) {
            self.wrong(t, "its scale is above 0 (a mirrored actor is not the game's)");
        }
        if scale != [1.0; 3] {
            set(&mut d, "scale", numbers(&scale));
        }
        let mut more = given(t, KINDS[0].1);
        if let Some(params) = prop(&more, "params").and_then(Json::as_str) {
            match json::parse(params.as_bytes()) {
                Ok(v) => set(&mut more, "params", v),
                Err(e) => self.wrong(t, &format!("params is not JSON ({e})")),
            }
        }
        if prop(&more, "params").is_some_and(|p| p.as_object().is_none()) {
            self.wrong(t, "params is an object: {\"Drop__DropActor\": \"Obj_Rupee_Blue\"}");
        }
        // (left out: solid as it is in the game, by the game's own shape of it)
        more.retain(|(k, _)| k != "solid");
        let solid = t.prop("solid").filter(|s| !s.is_null());
        if let Some(solid) = solid {
            set(&mut more, "solid", Json::Bool(solid.as_str() == Some(GAMES)));
        }
        if let Some(solid) = solid.filter(|s| yes(s) && s.as_str() != Some(GAMES)) {
            let faces = self.scene.faces(t.of).unwrap_or_default();
            if faces.is_empty() {
                let what = "solid is a mesh's (its own faces, in place of the game's shape), not an empty's: 0 to walk \
                            through it, \"game\" for the game's shape";
                self.wrong(t, what);
            }
            for f in faces.into_iter().filter(|f| &*f.material != LETTERS) {
                let name = solid.as_str().map_or_else(|| f.material.clone(), Rc::from);
                self.stand(name, f);
            }
        }
        self.put("places", d, more);
    }

    fn entrance(&mut self, t: &Item) {
        let mut d = self.entry(t, "entrances");
        set(&mut d, "position", numbers(&point(t.of.at)));
        set(&mut d, "face", Json::Number(face(t.seen())));
        let mut more = given(t, KINDS[1].1);
        if prop(&more, "leave").is_some() {
            set(&mut more, "leave", numbers(&self.place_of(t, "leave")));
        }
        self.put("entrances", d, more);
    }

    fn exit(&mut self, t: &Item, to: &Json) {
        let to = said(to);
        if !is_id(to.rsplit(':').next().unwrap_or_default()) {
            self.wrong(t, "exit is the entrance it leads to (\"CaveMouth\", or \"owner/name:Gate\")");
        }
        let (mut center, size, turn) = self.boxed(t);
        center[1] = rounded(center[1] - size[1] / 2.0);
        let mut d = self.entry(t, "exits");
        set(&mut d, "center", numbers(&center));
        set(&mut d, "size", numbers(&size));
        set(&mut d, "face", Json::Number(turn));
        set(&mut d, "to", text(if to.contains(':') { to } else { format!(":{to}") }));
        self.put("exits", d, given(t, KINDS[2].1));
    }

    fn pool(&mut self, t: &Item, kind: &Json) {
        let kind = if number(kind) == Some(1.0) { text("water") } else { kind.clone() };
        if !kind.as_str().is_some_and(|k| WATERS.contains(&k)) {
            self.wrong(t, &format!("water is one of {}", WATERS.join(", ")));
        }
        let (top, size, turn) = self.boxed(t);
        let surface = t.prop("surface").filter(|s| !s.is_null());
        if surface.is_some_and(|s| number(s) != Some(0.0) && s.as_str().is_none()) {
            self.wrong(t, "surface is the actor that draws it, or 0 (you do)");
        }
        let mut d = Props::new();
        set(&mut d, "top", numbers(&top));
        set(&mut d, "size", numbers(&size));
        set(&mut d, "face", Json::Number(turn));
        set(&mut d, "kind", kind);
        if let Some(s) = surface {
            set(&mut d, "surface", if yes(s) { s.clone() } else { Json::Bool(false) });
        }
        self.water.push(Json::Object(d));
    }

    fn plants(&mut self, t: &Item, kind: &Json) {
        if !kind.as_str().is_some_and(|k| PLANTS.contains(&k)) {
            self.wrong(t, &format!("plants is one of {}", PLANTS.join(", ")));
        }
        if self.age == "both" {
            self.wrong(t, "plants are of one age: the scene's age is child, adult or none");
        }
        let spacing = t.prop("spacing").map_or(Some(0.5), number).filter(|s| (0.05..=100.0).contains(s));
        let Some(spacing) = spacing else {
            return self.wrong(t, "spacing is the metres between two plants, 0.05 to 100");
        };
        let points = spread(&self.scene.faces(t.of).unwrap_or_default(), spacing);
        if points.is_none() {
            self.wrong(t, &format!("more than {PLANTED} plants: a larger spacing, or a smaller mesh"));
        } else if points.as_ref().is_some_and(Vec::is_empty) {
            self.wrong(t, "no plant fits it: plants grow on the upper side of a mesh's faces");
        }
        let id = self.id_of(t, "plants");
        for (n, points) in points.unwrap_or_default().chunks(POINTS).enumerate() {
            let id = if n > 0 { format!("{id}x{}", n + 1) } else { id.clone() };
            self.lists.entry("plants").or_default().push(object([
                ("id", text(id)),
                ("age", text(self.age)),
                ("kind", kind.clone()),
                ("plant", t.prop("plant").cloned().unwrap_or(Json::Number(0.0))),
                ("points", Json::Array(points.iter().map(|p| numbers(p)).collect())),
            ]));
        }
    }

    fn grotto(&mut self, t: &Item) {
        let hole = point(t.of.at);
        let mut d = self.entry(t, "grottoes");
        set(&mut d, "hole", numbers(&hole));
        set(&mut d, "face", Json::Number(face(t.seen())));
        let mut more = given(t, KINDS[5].1);
        let floor = match prop(&more, "floor") {
            Some(Json::String(_)) => Some(self.place_of(t, "floor")[1]),
            other => other.and_then(number),
        };
        if floor.is_none() {
            self.wrong(t, "floor is the cave's floor: an object standing on it, or its height (Z)");
        }
        let floor = floor.unwrap_or(hole[1] - 16.0);
        if !(8.0..=200.0).contains(&(hole[1] - floor)) {
            let deep = Json::Number(rounded(hole[1] - floor));
            self.wrong(t, &format!("its floor is 8 to 200 m under the hole (this one {deep} m)"));
        }
        set(&mut more, "floor", Json::Number(rounded(floor)));
        for key in ["out", "horse"] {
            if prop(&more, key).is_some() {
                set(&mut more, key, numbers(&self.place_of(t, key)));
            }
        }
        self.put("grottoes", d, more);
    }

    fn light(&mut self, t: &Item, lamp: &Lamp) {
        if lamp.kind != "POINT" {
            let kind = lamp.kind.to_lowercase();
            self.notes.push(format!(
                "{}: a {kind} lamp is left out (a map's lamps are point lights; its sun is that of the map it is like)",
                t.name
            ));
            return;
        }
        let mut more = given(t, LAMP);
        // (a point lamp's power in watts is spread over a whole sphere: this is what goes each way)
        let power = lamp.watts / (4.0 * std::f64::consts::PI);
        let Some(strength) = prop(&more, "intensity").map_or(Some(power), number) else {
            return self.wrong(t, "intensity is a number (a door's highlight is 3, a torch 10)");
        };
        more.retain(|(k, _)| k != "intensity");
        let mut d = self.entry(t, "lights");
        set(&mut d, "position", numbers(&point(t.of.at)));
        set(&mut d, "intensity", Json::Number(rounded(strength.clamp(0.0, 10000.0))));
        if lamp.kelvin == 0.0 {
            set(&mut d, "color", text(srgb(lamp.color)));
        } else {
            set(&mut d, "temperature", Json::Number(rounded(lamp.kelvin.clamp(1000.0, 20000.0))));
        }
        set(&mut d, "radius", Json::Number(rounded(lamp.radius.clamp(0.01, 50.0))));
        self.put("lights", d, more);
    }

    /// A face of the ground, by its material (or a ground's own name: an actor's `solid = "wood"`).
    fn stand(&mut self, name: Rc<str>, face: Face) {
        if self.kind(&name) != Some(text("none")) {
            self.ground.entry(name).or_default().push(face);
        }
    }

    /// What a material is as a ground.
    fn kind(&self, name: &str) -> Option<Json> {
        ground_of(name, self.looks.get(name).map_or(&[][..], |l| &l.props))
    }

    fn mesh(&mut self, t: &Item, faces: Vec<Face>) {
        let is = |key: &str, left_out: bool| t.prop(key).map_or(left_out, yes);
        let (solid, drawn, walked) = (is("solid", true), is("drawn", true), is("navmesh", false));
        for f in faces {
            if walked {
                self.walk.entry(f.material.clone()).or_default().push(f);
                continue;
            }
            if solid {
                self.stand(f.material.clone(), f.clone());
            }
            if drawn {
                let square = |k: usize| (f.corners.iter().map(|c| c.at[k]).sum::<f64>() / 3.0 / CELL).floor() as i64;
                self.look.entry((f.material.clone(), square(0), square(1))).or_default().push(f);
            }
        }
    }

    fn thing(&mut self, t: &Item) {
        let kinds: Vec<&(&str, &[&str])> = KINDS.iter().filter(|(k, _)| t.prop(k).is_some()).collect();
        if kinds.len() > 1 {
            let kinds: Vec<&str> = kinds.iter().map(|(k, _)| *k).collect();
            return self.wrong(t, &format!("it is {}: one of them an object", kinds.join(" and ")));
        }
        let is_mesh = kinds.is_empty() && t.of.lamp.is_none();
        let faces = if is_mesh { self.scene.faces(t.of).unwrap_or_default() } else { vec![] };
        let known: Vec<&str> = match kinds.first() {
            Some((kind, more)) => more.iter().chain([kind]).copied().collect(),
            None if t.of.lamp.is_some() => LAMP.to_vec(),
            None if !faces.is_empty() => MESH.to_vec(),
            None => {
                if !t.props.is_empty() {
                    let kinds = KINDS.map(|(k, _)| k).join(", ");
                    self.notes.push(format!("{}: left out: none of its properties says what it is ({kinds})", t.name));
                }
                return;
            }
        };
        let strange = t.props.iter().map(|(k, _)| k.as_str()).filter(|k| !known.contains(k) && *k != "id");
        let strange = strange.collect::<Vec<_>>().join(", ");
        if !strange.is_empty() {
            self.notes.push(format!("{}: {strange}: not read (it has {}, id)", t.name, known.join(", ")));
        }
        let what = kinds.first().and_then(|(k, _)| Some((*k, t.prop(k)?)));
        match (what, &t.of.lamp) {
            (Some(("actor", v)), _) => self.actor(t, v),
            (Some(("entrance", _)), _) => self.entrance(t),
            (Some(("exit", v)), _) => self.exit(t, v),
            (Some(("water", v)), _) => self.pool(t, v),
            (Some(("plants", v)), _) => self.plants(t, v),
            (Some(_), _) => self.grotto(t),
            (None, Some(lamp)) => self.light(t, lamp),
            (None, None) => self.mesh(t, faces),
        }
    }

    /// A file of the map's: its path. Another of its name (two materials' once shortened, or `Wood` and `wood`), or a
    /// picture of the author's, keeps the name, and this one gets another.
    fn add_file(&mut self, name: &str, data: Vec<u8>) -> String {
        let mut name = name.to_owned();
        loop {
            let key = format!("{}/{name}", self.folder).to_lowercase();
            let path = self.names.entry(key.clone()).or_insert_with(|| format!("{}/{name}", self.folder)).clone();
            if !self.theirs.contains(&key) && self.files.get(&path).is_none_or(|d| *d == data) {
                self.files.insert(path.clone(), data);
                return path;
            }
            name.insert(0, 'x');
        }
    }

    /// The mod's picture for a texture of a material's: its own, or one colour.
    fn picture(&mut self, name: &str, slot: &str) -> String {
        let Some(m) = self.looks.get(name) else { return String::new() };
        let (file, data) = match m.pictures.iter().find(|(s, _)| *s == slot) {
            Some((_, Picture::Mine(path))) => return path.clone(),
            Some((_, Picture::Png(data))) => (format!("{}-{}.png", ident(name), slot.to_lowercase()), data.to_vec()),
            None if slot == "Nrm" => ("flat-nrm.png".into(), glb::flat_png(NO_BUMPS)),
            None if slot == "Rgh" => {
                let level = (255.0 * m.rough.clamp(0.0, 1.0)).round_ties_even() as u8;
                (format!("flat-rgh-{level}.png"), glb::flat_png([level; 3]))
            }
            None => {
                let hex = m.color.trim_start_matches('#');
                let [_, r, g, b] = u32::from_str_radix(hex, 16).unwrap_or_default().to_be_bytes();
                (format!("flat-{hex}.png"), glb::flat_png([r, g, b]))
            }
        };
        self.add_file(&file, data)
    }

    /// What a material of the look is drawn as: `model()`'s keys beside its id and its file.
    fn wear(&mut self, name: &str) -> Props {
        let Some(m) = self.looks.get(name) else { return vec![] };
        let names = ["game_texture", "from", "wears"].map(|k| prop(&m.props, k).filter(|v| !v.is_null()));
        if names.iter().flatten().any(|v| v.as_str().is_none()) {
            self.bad.push(format!("material {name}: game_texture, from and wears are names of the game's"));
            return vec![];
        }
        let [texture, source, wears] =
            names.map(|v| v.and_then(Json::as_str).filter(|v| !v.is_empty()).map(str::to_owned));
        let mut out = Props::new();
        set(&mut out, "from", text(source.as_deref().unwrap_or(FROM)));
        if source.is_some() && texture.is_none() && m.pictures.is_empty() {
            out.extend(wears.map(|w| ("wears".to_owned(), text(w))));
            return out;
        }
        if let (Some(source), None) = (&source, &wears) {
            let what = format!("wears is the texture of {source} its own takes the place of (.._Alb)");
            self.bad.push(format!("material {name}: {what}"));
        }
        let wears = wears.filter(|_| source.is_some()).unwrap_or_else(|| WEARS.to_owned());
        set(&mut out, "wears", text(&*wears));
        // (the names of its bumps and its roughness, beside one of a colour)
        let beside = |of: &str| of.strip_suffix("_Alb").map(|base| ["Nrm", "Rgh"].map(|s| format!("{base}_{s}")));
        let more = beside(&wears).into_iter().flatten();
        let mut own = Props::new();
        if let Some(texture) = texture {
            set(&mut own, &wears, text(&*texture));
            more.zip(beside(&texture).into_iter().flatten()).for_each(|(k, v)| set(&mut own, &k, text(v)));
            set(&mut out, "gameTextures", Json::Object(own));
            return out;
        }
        set(&mut own, &wears, text(self.picture(name, "Alb")));
        for (key, slot) in more.zip(["Nrm", "Rgh"]) {
            set(&mut own, &key, text(self.picture(name, slot)));
        }
        set(&mut out, "skin", Json::Object(own));
        out
    }

    /// The look: a model a material a square, and where each stands. A part is named by what it is, never by its number:
    /// one more square leaves the others as they were, so the game's files of them are not made again.
    fn draw(&mut self) {
        let mut worn: HashMap<Rc<str>, Props> = HashMap::new();
        for ((name, i, j), mut faces) in std::mem::take(&mut self.look) {
            if !worn.contains_key(&name) {
                let wear = self.wear(&name);
                worn.insert(name.clone(), wear);
            }
            let least =
                |of: fn(&Corner) -> f64| faces.iter().flat_map(|f| &f.corners).map(of).fold(f64::INFINITY, f64::min);
            let at = [(i as f64 + 0.5) * CELL, (j as f64 + 0.5) * CELL, least(|c| c.at[2])];
            // (whole repeats of the picture taken off its coordinates: small ones are exact in the game's)
            let repeats = [least(|c| c.uv[0]).floor(), least(|c| c.uv[1]).floor()];
            for c in faces.iter_mut().flat_map(|f| &mut f.corners) {
                c.at = [0, 1, 2].map(|a| c.at[a] - at[a]);
                c.uv = [c.uv[0] - repeats[0], c.uv[1] - repeats[1]];
            }
            let file = format!("look-{}-{i}_{j}.glb", in_a_name(&name));
            let file = self.add_file(&file, glb::write([(&*name, &*faces)]));
            let sum = sha256(format!("{}\n{name}\n{i} {j}", self.folder).as_bytes());
            let id = text(sum[..8].iter().fold("Look".to_owned(), |id, b| format!("{id}{b:02x}")));
            let model = vec![("id".to_owned(), id.clone()), ("gltf".to_owned(), text(file))];
            self.put("models", model, worn[&name].clone());
            self.lists.entry("places").or_default().push(object([
                ("id", id.clone()),
                ("age", text(self.age)),
                ("layer", text("static")),
                ("actor", id),
                ("position", numbers(&point(at))),
            ]));
        }
    }

    fn collision(&mut self, ground: Option<&Json>) -> Option<Json> {
        let count: usize = self.ground.values().map(Vec::len).sum();
        if count > TRIANGLES {
            self.bad.push(format!(
                "the ground has {count} triangles, of at most {TRIANGLES}: solid = 0 on what Link never touches"
            ));
        }
        if !self.water.is_empty() && count == 0 {
            self.bad.push("water is part of the map's ground, and no mesh is solid".into());
        }
        if self.water.len() > WATER_BOXES {
            self.bad.push(format!("{} boxes of water, of at most {WATER_BOXES}", self.water.len()));
        }
        if count == 0 || !self.bad.is_empty() {
            return None;
        }
        let mut named = Props::new();
        for name in self.ground.keys() {
            let Some(g) = self.kind(name).filter(|g| !g.is_null()) else { continue };
            if !g.as_str().is_some_and(|g| GROUNDS.contains(&g)) {
                self.bad.push(format!("material {name}: ground is one of {}", GROUNDS.join(", ")));
            }
            named.push((name.to_string(), g));
        }
        let data = glb_of(&self.ground);
        let mut d = Props::new();
        set(&mut d, "model", text(self.add_file("ground.glb", data)));
        if let Some(ground) = ground {
            set(&mut d, "ground", ground.clone());
        }
        if !named.is_empty() {
            set(&mut d, "materials", Json::Object(named));
        }
        if !self.water.is_empty() {
            set(&mut d, "water", Json::Array(std::mem::take(&mut self.water)));
        }
        Some(Json::Object(d))
    }

    /// `map()`'s navmesh: a model of the meshes that are one, none, or left out (made of the ground).
    fn navmesh(&mut self) -> Option<Json> {
        if prop(&self.scene.props, "navmesh").and_then(number) == Some(0.0) {
            return Some(Json::Bool(false));
        }
        let walk = if self.walk.is_empty() { &self.ground } else { &self.walk };
        let count: usize = walk.values().map(Vec::len).sum();
        if count > WALK_TRIANGLES {
            self.notes.push(format!(
                "the characters' ground has {count} triangles, and a walking mesh at most {WALK_TRIANGLES}: theirs is made \
                 plainer, and `mod check` says how far off (a mesh with navmesh = 1, of only where they go, is taken in its \
                 place)"
            ));
        }
        if self.walk.is_empty() {
            return None;
        }
        let data = glb_of(&self.walk);
        Some(text(self.add_file("navmesh.glb", data)))
    }
}

fn glb_of(parts: &Parts) -> Vec<u8> {
    glb::write(parts.iter().map(|(name, faces)| (&**name, &**faces)))
}

/// The thing's properties that are its definition's own, as the calls take them.
fn given(t: &Item, keys: &[&str]) -> Props {
    let value = |(k, v): &(String, Json)| {
        let v = match v {
            Json::String(flag) if k == "when" => match flag.strip_prefix('!') {
                Some(flag) => object([("flag", text(flag)), ("not", Json::Bool(true))]),
                None => object([("flag", text(flag.as_str()))]),
            },
            v if YES_NO.contains(&k.as_str()) && number(v).is_some_and(|n| n == 0.0 || n == 1.0) => Json::Bool(yes(v)),
            v => v.clone(),
        };
        (k.clone(), v)
    };
    t.props.iter().filter(|(k, _)| keys.contains(&k.as_str())).map(value).collect()
}
