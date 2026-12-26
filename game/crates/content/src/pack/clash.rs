//! Several mods' changes of one of the game's actors (`content.changeActor`): what of one is not used, and whose is.
//!
//! The changes are made one over the other, in the list's order, so most of them all apply: two mods change two places,
//! or the lower one's `{ $mul: 2 }` goes on top of what the other wrote. A clash is a place where one mod's change is
//! lost to another's.

use super::{LineKind, Read, Spec, TABLE_STEM};
use crate::byml::Node;
use crate::patch::value::{self, Value};
use crate::patch::{self, OpKind, Patch, PatchOp, Relative};
use std::collections::BTreeMap;
use std::sync::Arc;

/// What a spec does at a place.
enum What {
    /// The value there takes another. `on_top`: made of what is there (a relative value, a skin on the model there).
    /// `made`: the value as the file has it then, where the op alone says it (an object, a list, a value with its type;
    /// another keeps the type of the one in the game's file, not known here).
    Set { op: Box<PatchOp>, on_top: bool, made: Option<Node> },
    /// The model's texture there takes the mod's image (its bytes), or another of the game's (its name).
    Texture(Vec<u8>),
    /// Something is put into the list there (an actor's animations): all the mods' are, until one sets the whole list.
    Added,
    /// The component is taken away.
    Gone,
    /// The component, or the GameParameterTable's entry, is another: how and from where, as the spec says it.
    Other(LineKind, String, Option<Vec<u8>>),
}

impl What {
    /// Whether it is all of what is under its place too.
    fn whole(&self) -> bool {
        match self {
            What::Set { on_top, made, .. } => !on_top && made.as_ref().is_some_and(Node::is_container),
            What::Texture(_) | What::Added => false,
            What::Gone | What::Other(..) => true,
        }
    }

    /// Whether it leaves the place as `o` does, whatever was there.
    fn same(&self, o: &What) -> bool {
        match (self, o) {
            (What::Set { made: Some(a), .. }, What::Set { made: Some(b), .. }) => a == b,
            (What::Set { op: a, made: None, .. }, What::Set { op: b, made: None, .. }) => patch::same_value(a, b),
            (What::Texture(a), What::Texture(b)) => a == b,
            (What::Gone, What::Gone) => true,
            (What::Other(a, x, p), What::Other(b, y, q)) => (a, x, p) == (b, y, q),
            _ => false,
        }
    }

    /// Whether the value it sets has `o`'s at `at` inside it (`"/Max"`).
    fn has(&self, at: &str, o: &What) -> bool {
        let What::Set { on_top: false, made: Some(whole), .. } = self else { return false };
        let What::Set { op, on_top: false, made } = o else { return false };
        let Some(inside) = patch::node_at(whole, tail(&op.parts, at)) else { return false };
        match (made, &op.raw) {
            (Some(o), _) => inside == o,
            (None, Some(o)) => patch::is_value(inside, o),
            (None, None) => false,
        }
    }

    /// Makes what `o`, a later op of the same spec's, does at `at` inside the value this one sets (`"/Max"`; `""`: to
    /// the value itself) in it, as the patch does. `false`, nothing made: it has no such place.
    fn put(&mut self, at: &str, o: &PatchOp) -> bool {
        let What::Set { op, on_top: false, made } = self else { return false };
        if let Some(whole) = made {
            return patch::make_in(whole, o, tail(&o.parts, at));
        }
        let (Some(by), Some(raw), true) = (o.relative, &op.raw, at.is_empty()) else { return false };
        let Some(new) = changed(raw, by) else { return false };
        op.value = Some(new.to_json());
        op.raw = Some(Arc::new(new));
        true
    }

    /// Whether it goes on top of what is there, or beside it, which so is used too.
    fn on_top(&self) -> bool {
        matches!(self, What::Set { on_top: true, .. } | What::Added)
    }
}

/// What one spec changes, by place: `"Life/LifeParameters/MaxLife"` (the component's reference without `Ref`, then the
/// path a component change sets), the reference alone for a component added or taken away, a GameParameterTable's entry
/// as `"GameParameterTable/Components/<entry>"`, then the path changed in it.
pub(crate) struct Changes(BTreeMap<String, What>);

/// Places where the change of `loser` is not used, but that of `winner` (both by their place in the list compared).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Clash {
    pub loser: usize,
    pub winner: usize,
    pub places: Vec<String>,
}

/// The last of a path's `parts`: as many as `at` has (`"/Max"`: 1).
fn tail<'p>(parts: &'p [String], at: &str) -> &'p [String] {
    &parts[parts.len().saturating_sub(at.matches('/').count())..]
}

/// The number `v` changed by `by` with the patch's own arithmetic, written as a mod would write the result. Whole
/// numbers are counted as an integer, others as a float: the type of the one in the game's file is not known here.
fn changed(v: &Value, by: Relative) -> Option<Value> {
    let Value::Num(n) = v else { return None };
    let (Relative::Add(x) | Relative::Mul(x) | Relative::AtLeast(x)) = by;
    let whole = n.whole.filter(|_| x.whole.is_some());
    let mut node = match whole {
        Some(w) if let Ok(w) = i64::try_from(w) => Node::Int64(w),
        _ => Node::Float(n.value as f32),
    };
    by.change(&mut node).ok()?;
    let text = match node {
        Node::Int64(i) => i.to_string(),
        // (the shortest that reads as this float: 0.3, not 0.30000001192092896)
        Node::Float(f) => f.to_string(),
        _ => return None,
    };
    value::read(text.as_bytes()).ok()
}

/// `place` and every place it is in, the nearest first.
fn up(place: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(place), |p| p.rsplit_once('/').map(|(over, _)| over))
}

fn under(place: &str, over: &str) -> bool {
    place.strip_prefix(over).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

impl Changes {
    /// A spec's, its files read with `read` (`has:<file>`: whether the layers or the game have one). Its commands are
    /// none: the merge, which makes their file, compares them itself.
    pub(crate) fn of(spec: &[u8], read: &mut Read<'_>) -> Changes {
        let mut out = BTreeMap::new();
        let skin = super::skin(spec).unwrap_or_default();
        // (a skin with no model of its own is a copy of the model there, its textures replaced)
        let on_model = skin.on_model();
        for t in &skin.textures {
            let image = read(&t.file).unwrap_or_default();
            out.insert(format!("ModelInfo/{}", t.texture), What::Texture(image));
        }
        for (own, game) in &skin.game {
            out.insert(format!("ModelInfo/{own}"), What::Texture(game.clone().into_bytes()));
        }
        for l in Spec::parse(spec).map(|s| s.lines).unwrap_or_default() {
            let stem = l.reference.strip_suffix("Ref").filter(|s| !s.is_empty()).unwrap_or(&l.reference).to_owned();
            let mut sets = |at: &str, file: &str| {
                let Some(mut patch) = read(file).and_then(|text| Patch::parse(&text).ok()) else { return };
                patch.without_absent(|file| read(&format!("has:{file}")).is_some());
                for op in patch.ops {
                    // (a path may begin with a `/`)
                    let place = format!("{at}/{}", op.path.strip_prefix('/').unwrap_or(&op.path));
                    let skinned = on_model && place == "ModelInfo/ModelProjectName";
                    let on_top = op.op == OpKind::Add || op.relative.is_some() || skinned;
                    if !on_top {
                        // (what it did there before is gone)
                        out.remove(&place);
                        let inside = format!("{place}/");
                        while let Some((p, _)) =
                            out.range(inside.clone()..).next().filter(|(p, _)| p.starts_with(&inside))
                        {
                            let p = p.clone();
                            out.remove(&p);
                        }
                    }
                    // (what it does inside a value it set is that value's: what the spec leaves in the end is compared)
                    let over = up(&place).find(|p| matches!(out.get(*p), Some(What::Set { on_top: false, .. })));
                    let over = over.map(str::to_owned);
                    if over.is_some_and(|p| out.get_mut(&p).is_some_and(|w| w.put(&place[p.len()..], &op))) {
                        continue;
                    }
                    match op.op {
                        OpKind::Set => {
                            let made = if on_top { None } else { patch::made(&op) };
                            out.insert(place, What::Set { op: Box::new(op), on_top, made });
                        }
                        OpKind::Add => drop(out.insert(place, What::Added)),
                        // (no changed actor's patch takes one out)
                        OpKind::Remove => {}
                    }
                }
            };
            match l.kind {
                LineKind::Tree | LineKind::Commands => {}
                LineKind::Component => sets(&stem, &l.arg),
                // (an entry of the actor's own table, changed in places)
                LineKind::Param if l.arg == "-" => {
                    sets(&format!("{TABLE_STEM}/Components/{}", l.reference), &l.arg2);
                }
                LineKind::Param => {
                    let what = What::Other(l.kind, l.arg, read(&l.arg2));
                    out.insert(format!("{TABLE_STEM}/Components/{}", l.reference), what);
                }
                LineKind::Remove => drop(out.insert(stem, What::Gone)),
                LineKind::AddFile | LineKind::AddFrom => drop(out.insert(stem, What::Other(l.kind, l.arg, None))),
                LineKind::ComponentFrom => {
                    let patch = read(&l.arg2);
                    out.insert(stem, What::Other(l.kind, l.arg, patch));
                }
            }
        }
        Changes(out)
    }

    /// What these changes need of a component that one of `before`, made in that order, took away (`true`), and with
    /// `no_texture`, their skin not made as the model has not its texture, the one that gave the actor that model
    /// (`false`): each component with that one. The pack of these is refused for it.
    pub(crate) fn needs_gone(&self, before: &[&Changes], no_texture: bool) -> Vec<(String, usize, bool)> {
        let last = |place: &str| before.iter().enumerate().rev().find_map(|(i, c)| Some((i, c.0.get(place)?)));
        let mut out: Vec<(String, usize, bool)> = Vec::new();
        for (place, what) in &self.0 {
            let stem = up(place).last().unwrap_or(place);
            if stem == place || out.iter().any(|(s, ..)| s == stem) {
                continue;
            }
            match last(stem) {
                Some((i, What::Gone)) => out.push((stem.to_owned(), i, true)),
                _ if no_texture && matches!(what, What::Texture(_)) => {
                    // (a skin of another's is a copy of the model there)
                    let gives = |c: &&Changes| {
                        let places = ["ModelInfo", "ModelInfo/ModelProjectName", "ModelInfo/FmdbName"];
                        places.iter().any(|p| c.0.get(*p).is_some_and(|w| !w.on_top()))
                    };
                    out.extend(before.iter().rposition(gives).map(|i| (stem.to_owned(), i, false)));
                }
                _ => {}
            }
        }
        out
    }
}

/// What of several changes of one actor, made in this order, is lost to a later one: each with the one whose change of
/// the place is used in the end.
pub(crate) fn clashes(all: &[&Changes]) -> Vec<Clash> {
    let mut out: Vec<Clash> = Vec::new();
    for (i, x) in all.iter().enumerate() {
        let mut lost: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for (place, what) in &x.0 {
            for (by, at) in lost_of(place, what, i, all) {
                let list = lost.entry(by).or_default();
                if list.last() != Some(&at) {
                    list.push(at);
                }
            }
        }
        out.extend(lost.into_iter().map(|(winner, places)| Clash { loser: i, winner, places }));
    }
    out
}

/// What of the change `what` of `place`, the `i`th's, is lost: the winner and the place it changed.
fn lost_of(place: &str, what: &What, i: usize, all: &[&Changes]) -> Vec<(usize, String)> {
    let mut lost: BTreeMap<String, usize> = BTreeMap::new();
    for (j, y) in all.iter().enumerate().skip(i + 1) {
        let hit = up(place).find_map(|p| y.0.get_key_value(p).filter(|(_, w)| !w.on_top()));
        // (one under a place lost already changes what the other mod put there)
        let known = |p: &str, lost: &BTreeMap<String, usize>| up(p).skip(1).any(|over| lost.contains_key(over));
        match hit {
            Some((p, w)) if (p == place && w.same(what)) || (p != place && w.has(&place[p.len()..], what)) => {
                lost.clear();
            }
            Some((p, _)) => {
                if !known(p, &lost) {
                    lost.retain(|q, _| !under(q, p));
                    lost.insert(p.clone(), j);
                }
            }
            None if what.whole() => {
                let inside = format!("{place}/");
                for (p, w) in y.0.range(inside.clone()..).take_while(|(p, _)| p.starts_with(&inside)) {
                    if w.on_top() || known(p, &lost) {
                        continue;
                    }
                    lost.retain(|q, _| !under(q, p));
                    if !what.has(&p[place.len()..], w) {
                        lost.insert(p.clone(), j);
                    }
                }
            }
            None => {}
        }
    }
    lost.into_iter().map(|(p, j)| (j, p)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The changes a spec of `lines` makes: a patch file `x=5`, `x*2`, `x+4` or `x=5,y=1` sets those paths so (a `;`
    /// in a value is a comma), and `x/-&1` adds a 1 to the list `x`.
    fn changes(lines: &str) -> Changes {
        let mut read = |file: &str| -> Option<Vec<u8>> {
            let op = |set: &str| {
                let at = set.find(['=', '*', '+', '&'])?;
                let (path, value) = (&set[..at], &set[at + 1..].replace(';', ","));
                let value = match &set[at..=at] {
                    "&" => return Some(format!(r#"{{"op": "add", "path": "{path}", "value": {value}}}"#)),
                    "=" => value.to_owned(),
                    "*" => format!(r#"{{"$mul": {value}}}"#),
                    _ => format!(r#"{{"$add": {value}}}"#),
                };
                Some(format!(r#"{{"op": "set", "path": "{path}", "value": {value}}}"#))
            };
            let ops = file.split(',').map(op).collect::<Option<Vec<_>>>()?;
            Some(format!(r#"{{"target": "component", "ops": [{}]}}"#, ops.join(", ")).into_bytes())
        };
        Changes::of(format!("longshot content pack 1\nname Obj_A\nfrom Obj_A\n{lines}\n").as_bytes(), &mut read)
    }

    /// The clashes of these specs, each `loser winner places`.
    fn found(specs: &[&str]) -> Vec<String> {
        let all: Vec<Changes> = specs.iter().map(|s| changes(s)).collect();
        let all: Vec<&Changes> = all.iter().collect();
        clashes(&all).iter().map(|c| format!("{} {} {}", c.loser, c.winner, c.places.join(", "))).collect()
    }

    const NONE: [&str; 0] = [];

    #[test]
    fn two_values_of_one_place_are_a_clash() {
        assert_eq!(found(&["component LifeRef Max=5", "component Life Max=7,Other=1"]), ["0 1 Life/Max"]);
        assert_eq!(found(&["component LifeRef Max=5", "component LifeRef Max=5"]), NONE, "the same value");
        assert_eq!(found(&["component LifeRef Max=5", "component LifeRef Min=7"]), NONE);
        assert_eq!(found(&["component LifeRef Max=5", "component LifeRef Maximum=7"]), NONE);
        assert_eq!(found(&["component LifeRef P/Max=5", "component LifeRef P=1"]), ["0 1 Life/P"]);
        assert_eq!(found(&["component LifeRef /P/Max=5", "component LifeRef P/Max=7"]), ["0 1 Life/P/Max"]);
        // (inside a value the other sets whole)
        let whole = r#"component LifeRef P={"Max":3;"Min":1}"#;
        assert_eq!(found(&[whole, "component LifeRef P/Max=5"]), ["0 1 Life/P/Max"]);
        assert_eq!(found(&[whole, "component LifeRef P/Max=3"]), NONE, "the value it has");
        assert_eq!(found(&[whole, "component LifeRef P/Max*2"]), NONE);
        assert_eq!(found(&[r#"component LifeRef P=[{"X":1}]"#, "component LifeRef P/0/X=1"]), NONE);
        assert_eq!(found(&[r#"component LifeRef P=[{"X":1}]"#, "component LifeRef P/0/X=2"]).len(), 1);
        assert_eq!(found(&["component LifeRef P/Max=3", whole]), NONE);
        assert_eq!(found(&["component LifeRef P/Max=5", whole]), ["0 1 Life/P"]);
    }

    #[test]
    fn what_a_mod_leaves_in_the_end_is_compared() {
        // (a value set whole, then one inside it)
        let of = |max: u32, more: &str| format!(r#"component LifeRef P={{"Max":{max};"Min":1}}{more}"#);
        let (five, nine, then) = (of(5, ""), of(9, ""), of(5, ",P/Max=9"));
        assert_eq!(found(&[&five, &then]), ["0 1 Life/P"], "its last write is another");
        assert_eq!(found(&[&five, "component LifeRef P/Max=7", &then]), ["0 2 Life/P", "1 2 Life/P"]);
        assert_eq!(found(&["component LifeRef P/Max=5", &then]), ["0 1 Life/P"]);
        assert_eq!(found(&[&then, &nine]), NONE, "the same in the end");
        assert_eq!(found(&[&then, "component LifeRef P/Max=9"]), NONE);
        assert_eq!(found(&["component LifeRef P/Max=9", &then]), NONE);
        // (the other way round, only the whole value is left)
        let whole_last = format!("component LifeRef P/Max=9\n{five}");
        assert_eq!(found(&[&five, &whole_last]), NONE);
        assert_eq!(found(&[&nine, &whole_last]), ["0 1 Life/P"]);
        assert_eq!(found(&["component LifeRef P/Max=5", &whole_last]), NONE);
        // (in a list, and two deep)
        let list = |more: &str| format!(r#"component LifeRef P=[{{"X":{{"Y":1}}}}]{more}"#);
        assert_eq!(found(&[&list(""), &list(",P/0/X/Y=2")]), ["0 1 Life/P"]);
        assert_eq!(found(&[&list(",P/0/X/Y=2"), &list(",P/0/X/Y=2")]), NONE);
        // (a relative one, or one put into a list, is of its own value then, not on top of the other's)
        let twice = of(5, ",P/Max*2");
        assert_eq!(found(&[&five, &twice]), ["0 1 Life/P"]);
        assert_eq!(found(&[&twice, &twice]), NONE);
        assert_eq!(found(&[&twice, &of(5, ",P/Max*3")]), ["0 1 Life/P"]);
        assert_eq!(found(&["component LifeRef Max=5", "component LifeRef Max=5,Max*2"]), ["0 1 Life/Max"]);
        // (it is worked out, so a mod that writes the result itself has no conflict)
        assert_eq!(found(&["component LifeRef Max=10", "component LifeRef Max=5,Max*2"]), NONE);
        assert_eq!(found(&["component LifeRef Max=5,Max*2", "component LifeRef Max=10"]), NONE);
        assert_eq!(found(&["component LifeRef Max=11", "component LifeRef Max=5,Max*2"]), ["0 1 Life/Max"]);
        assert_eq!(found(&["component LifeRef Max=13", "component LifeRef Max=5,Max*2,Max+3"]), NONE);
        assert_eq!(found(&["component LifeRef Max=0.3", "component LifeRef Max=0.1,Max*3"]), NONE);
        assert_eq!(found(&["component LifeRef Max=10", "component LifeRef Max=2.5,Max*4"]), NONE);
        assert_eq!(found(&["component LifeRef Max=7.5", "component LifeRef Max=5,Max*1.5"]), NONE);
        assert_eq!(found(&[&of(10, ""), &twice]), NONE);
        assert_eq!(found(&["component LifeRef P/Max=10", &twice]), NONE);
        assert_eq!(found(&["component LifeRef Max=1e30", "component LifeRef Max=1e30,Max*2"]), ["0 1 Life/Max"]);
        // (inside a whole value the patch makes 5 an integer, and rounds 7.5)
        let half = of(5, ",P/Max*1.5");
        assert_eq!(found(&[&of(8, ""), &half]), NONE);
        assert_eq!(found(&[r#"component LifeRef P={"Max":7.5;"Min":1}"#, &half]), ["0 1 Life/P"]);
        assert_eq!(found(&[r#"component LifeRef P={"X":0.3}"#, r#"component LifeRef P={"X":0.1},P/X*3"#]), NONE);
        assert_eq!(found(&["component LifeRef P/X=0.3", r#"component LifeRef P={"X":0.1},P/X*3"#]), NONE);
        // (a set of a key or an item the value lacks adds it)
        assert_eq!(found(&[r#"component LifeRef P={"Max":5;"Min":1;"New":2}"#, &of(5, ",P/New=2")]), NONE);
        assert_eq!(found(&[&five, &of(5, ",P/New=2")]), ["0 1 Life/P"]);
        assert_eq!(found(&["component LifeRef R=[1;2]", "component LifeRef R=[1],R/1=2"]), NONE);
        assert_eq!(found(&["component LifeRef R=[1]", "component LifeRef R=[1],R/1=2"]), ["0 1 Life/R"]);
        assert_eq!(found(&["component LifeRef R=[1]", "component LifeRef R=[1],R/-&2"]), ["0 1 Life/R"]);
        assert_eq!(found(&["component LifeRef R=[1;2]", "component LifeRef R=[1],R/-&2"]), NONE);
        // (a list's last item, and a key with a `/`)
        assert_eq!(found(&["component LifeRef R=[1]", "component LifeRef R=[1],R/-=2"]), ["0 1 Life/R"]);
        assert_eq!(found(&["component LifeRef R/-=2", "component LifeRef R=[1;2]"]), NONE);
        let slash = |more: &str| format!(r#"component LifeRef P={{"a/b":1}}{more}"#);
        assert_eq!(found(&[&slash(""), &slash(",P/a~1b=2")]), ["0 1 Life/P"]);
        assert_eq!(found(&[&slash(""), &slash(",P/a~1b=1")]), NONE);
    }

    #[test]
    fn a_relative_value_goes_on_top_of_the_others() {
        assert_eq!(found(&["component LifeRef Max=5", "component LifeRef Max*2"]), NONE);
        assert_eq!(found(&["component LifeRef Max*2", "component LifeRef Max+4"]), NONE);
        assert_eq!(found(&["component LifeRef Max*2", "component LifeRef Max=5"]), ["0 1 Life/Max"]);
        // (of three, the value it goes on is the second's)
        let three = ["component LifeRef Max=5", "component LifeRef Max=7", "component LifeRef Max*2"];
        assert_eq!(found(&three), ["0 1 Life/Max"]);
    }

    #[test]
    fn what_is_added_to_a_list_is_lost_to_another_list_alone() {
        let (add, set) = ("component AnimationRef R/-&1", "component AnimationRef R=[2]");
        assert_eq!(found(&[add, add]), NONE);
        assert_eq!(found(&[set, add]), NONE);
        assert_eq!(found(&[add, set]), ["0 1 Animation/R"]);
        assert_eq!(found(&["component AnimationRef R/0&1,R/1&2,R/-&3", set]), ["0 1 Animation/R"]);
        assert_eq!(found(&[add, "remove Animation"]), ["0 1 Animation"]);
        let needs = changes(add).needs_gone(&[&changes("remove Animation")], false);
        assert_eq!(needs, [("Animation".to_owned(), 0, true)]);
    }

    #[test]
    fn each_mod_is_told_whose_is_used_in_the_end() {
        let three = ["component LifeRef Max=5", "component LifeRef Max=7", "component LifeRef Max=9"];
        assert_eq!(found(&three), ["0 2 Life/Max", "1 2 Life/Max"]);
        let back = ["component LifeRef Max=5", "component LifeRef Max=7", "component LifeRef Max=5"];
        assert_eq!(found(&back), ["1 2 Life/Max"], "the first one's value is the last one's");
        let whole = ["component LifeRef Max=5", "add-from LifeRef Obj_B", "component LifeRef Max=7"];
        assert_eq!(found(&whole), ["0 1 Life", "1 2 Life/Max"]);
        // (what the second changed inside it, the third set whole)
        let whole = ["add-from LifeRef Obj_B", "component LifeRef P/Max=7", "component LifeRef P=1"];
        assert_eq!(found(&whole), ["0 2 Life/P", "1 2 Life/P"]);
    }

    #[test]
    fn a_component_taken_away_added_or_another() {
        let (gone, file, from) = ("remove Life", "add-file LifeRef x.bgyml", "add-from LifeRef Obj_B");
        let set = "component LifeRef Max=5,Min=1";
        assert_eq!(found(&[set, gone]), ["0 1 Life"], "one place, though it lost two");
        assert_eq!(found(&[gone, "remove LifeRef"]), NONE, "both take it away");
        assert_eq!(found(&[gone, file]), ["0 1 Life"]);
        assert_eq!(found(&[from, file]), ["0 1 Life"]);
        assert_eq!(found(&[from, from]), NONE);
        assert_eq!(found(&[from, "add-from LifeRef Obj_C"]), ["0 1 Life"]);
        assert_eq!(found(&[from, "component LifeRef Max=5"]), ["0 1 Life/Max"], "the rest of it is the other's");
        assert_eq!(found(&[from, "component LifeRef Max*2"]), NONE);
        let changed = "component-from LifeRef Obj_B Max=5";
        assert_eq!(found(&[changed, changed]), NONE);
        assert_eq!(found(&[changed, "component-from LifeRef Obj_B Max=7"]), ["0 1 Life"]);
        assert_eq!(found(&["add-from ALife Obj_B", "remove Life"]), NONE);
    }

    /// A skin is made on the model another mod gave the actor: both show, but for a texture both replace.
    #[test]
    fn a_skin_goes_on_another_mods_model() {
        let named = |name: &str| format!(r#"component ModelInfoRef ModelProjectName="{name}""#);
        let skin = |name: &str, more: &str| [&*named(name), &format!("skin-model {name}"), more].join("\n");
        let model = named("Other");
        let (a, b) = (skin("M1_X", "skin Tex_A bc7 a=1"), skin("M2_X", "skin Tex_A bc7 a=2"));
        assert_eq!(found(&[&model, &a]), NONE);
        assert_eq!(found(&[&a, &skin("M3_X", "skin Tex_B bc7 a=1")]), NONE);
        assert_eq!(found(&[&a, &skin("M2_X", "skin Tex_A bc7 a=1")]), NONE, "the same image");
        assert_eq!(found(&[&a, &b]), ["0 1 ModelInfo/Tex_A"]);
        assert_eq!(found(&[&a, &skin("M2_X", "skin-game Tex_A Tex_C")]), ["0 1 ModelInfo/Tex_A"]);
        assert_eq!(found(&[&a, &model]), ["0 1 ModelInfo/ModelProjectName"]);
        let own = skin("M2_X", "skin-donor Model/A.B.bfres.zs\nskin-mesh a=1");
        assert_eq!(found(&[&a, &own]), ["0 1 ModelInfo/ModelProjectName"], "a model of its own");
        let own = skin("M3_X", "skin-donor Model/A.B.bfres.zs\nskin-mesh a=1\nskin Tex_A bc7 a=1");
        assert_eq!(found(&[&own, &b]), ["0 1 ModelInfo/Tex_A"], "one of its own with a texture another replaces");

        // (a skin of a texture the model has not: with the one that gave the actor that model)
        let needs = |before: &[&str], no_texture: bool| {
            let before: Vec<Changes> = before.iter().map(|s| changes(s)).collect();
            changes(&b).needs_gone(&before.iter().collect::<Vec<_>>(), no_texture)
        };
        let other = |i| vec![("ModelInfo".to_owned(), i, false)];
        assert_eq!(needs(&[&model, &a], true), other(0), "the skin of another is on that model too");
        assert_eq!(needs(&[&model, "add-from ModelInfoRef Npc_T"], true), other(1));
        assert_eq!(needs(&[&a], true), []);
        assert_eq!(needs(&[&model], false), [], "not made for something else");
    }

    #[test]
    fn a_game_parameter_tables_entries() {
        let own = "param Terror - Radius=1";
        assert_eq!(found(&[own, "param Terror - Height=1"]), NONE);
        assert_eq!(found(&[own, "param Near - Radius=2"]), NONE);
        assert_eq!(found(&[own, "param TerrorNear Npc_T -"]), NONE, "another entry, whose name begins the same");
        assert_eq!(found(&[own, own]), NONE);
        assert_eq!(found(&[own, "param Terror - Radius=2"]), ["0 1 GameParameterTable/Components/Terror/Radius"]);
        assert_eq!(found(&[own, "param Terror Npc_T -"]), ["0 1 GameParameterTable/Components/Terror"]);
        assert_eq!(found(&["param Terror Npc_T -", own]), ["0 1 GameParameterTable/Components/Terror/Radius"]);
        let entry = "param Terror Npc_T -";
        assert_eq!(found(&[entry, "param Terror Npc_U -"]), ["0 1 GameParameterTable/Components/Terror"]);
        assert_eq!(found(&[entry, "param Terror Npc_T Radius=1"]), ["0 1 GameParameterTable/Components/Terror"]);
        assert_eq!(found(&[entry, "component GameParameterTableRef Components/Terror=1"]).len(), 1);
        assert_eq!(found(&[own, "remove GameParameterTableRef"]), ["0 1 GameParameterTable"]);
    }

    #[test]
    fn a_change_of_what_another_mod_took_away() {
        let needs = |before: &[&str], last: &str| {
            let before: Vec<Changes> = before.iter().map(|s| changes(s)).collect();
            changes(last).needs_gone(&before.iter().collect::<Vec<_>>(), false)
        };
        let gone = |i| vec![("Life".to_owned(), i, true)];
        assert_eq!(needs(&["remove LifeRef"], "component Life Max=5,Min=1"), gone(0));
        assert_eq!(needs(&["component Drop X=1", "remove LifeRef"], "component Life Max=5"), gone(1));
        assert_eq!(needs(&["remove LifeRef", "add-from LifeRef Obj_B"], "component Life Max=5"), []);
        assert_eq!(needs(&["remove LifeRef"], "component Drop X=1\nremove Life\n"), []);
        assert_eq!(needs(&["remove LifeRef"], "add-from Life Obj_B"), []);
        let table = "remove GameParameterTableRef";
        assert_eq!(needs(&[table], "param Terror Npc_T -"), [("GameParameterTable".to_owned(), 0, true)]);
        assert_eq!(needs(&[table], "param Terror - Radius=1"), [("GameParameterTable".to_owned(), 0, true)]);
    }

    /// Many changes of several mods: a place is looked up in the others', not searched for.
    #[test]
    fn a_thousand_places_of_ten_mods() {
        let mod_of = |n: usize| {
            let set = |i: usize| changes(&format!("component LifeRef P{i}/X={n}")).0;
            Changes((0..1000).flat_map(set).collect())
        };
        let all: Vec<Changes> = (0..10).map(mod_of).collect();
        let found = clashes(&all.iter().collect::<Vec<_>>());
        assert_eq!(found.len(), 9, "each with the last");
        assert!(found.iter().all(|c| c.winner == 9 && c.places.len() == 1000));
    }
}
