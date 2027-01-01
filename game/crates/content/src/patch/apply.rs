//! Applying patches to a BYML document: the keys' ops by path, a table's rows, a map's placements and rails and the
//! flag list's new entries (`host/mod_patch.c`'s `mod_patch_apply` and the `apply_*` functions), and a links patch's
//! fallbacks in the sound lists. A texts patch's ops apply to a text archive instead ([`crate::text`]): here each
//! fails. Every reason is the C's (the rails' and the links' are new).

use std::collections::{BTreeMap, HashSet};

use super::parse::{POINT_NUMBERS, POINT_VECTORS, hash_text, split_path};
use super::value::{Num, Value};
use super::{
    Applied, FLAG_TEXT, FlagKind, OPS, OpFailure, OpKind, Patch, PatchKind, PatchOp, PatchUse, Relative, Select,
    WRITES, flag_hash,
};
use crate::byml::{Dict, Document, Node, kind};

/// Why one op did not apply.
type Why = &'static str;

const NOT_IN: Why = "its path is not in the document";
const THROUGH: Why = "its path goes through a value that is not a container";
const WRONG: Why = "the value is not of the node's type (or the one \"type\" names)";
const NO_ROW: Why = "the table has no row of that key";
const NO_PLACEMENT: Why = "the file has no placement of that hash";
const NO_RAIL: Why = "the file has no rail of that hash";
const TOO_BIG: Why = "the copies of the file are more bytes than the patches of a file may make in all";
pub(crate) const TOO_MUCH: Why =
    "the sound sets one mod's ops go through in a file are more bytes than they may be in all";
const TOO_DEEP: Why = "the copy would go deeper than a patch's containers may";

/// The ops of `uses` applied to `doc`, in order. An op that does not apply (its path is not there, a value that does
/// not fit) is left out, and said in [`Applied::failures`]. A `"where"` op is resolved on the document as the ops before
/// it left it, each match applied as an op of its own ([`Applied::resolved`], which keeps the matches that applied);
/// one that matches nothing is said in [`Applied::unmatched`], one whose matches would take its patch past [`OPS`] ops,
/// or its value written to them past [`WRITES`] bytes, is a failure, none of it applied. The `item` ops of flags patches
/// apply after all the others: an item whose flags a mod adds with ops of its own (as the API guide once said to) keeps
/// those, and is not in the list twice.
pub fn apply(doc: &mut Document, uses: &[PatchUse<'_>]) -> Applied {
    apply_counting(doc, uses, &mut 0)
}

/// [`apply`], for a caller that applies its ops a few at a time: `copied`, the bytes the copies of all of them have made
/// so far, bounded in all ([`COPIES`]).
pub(crate) fn apply_counting(doc: &mut Document, uses: &[PatchUse<'_>], copied: &mut usize) -> Applied {
    let mut out = Applied::default();
    let mut items = Vec::new();
    // (what each mod's ops on the sound lists have read, by its layer: one that reads too much leaves another's alone)
    let mut sounds: BTreeMap<i32, usize> = BTreeMap::new();
    for (u, used) in uses.iter().enumerate() {
        let p = used.patch;
        let copied = if p.kind == PatchKind::Links { sounds.entry(used.layer).or_default() } else { &mut *copied };
        if p.ops.iter().all(|o| o.select.is_none()) {
            for (k, op) in p.ops.iter().enumerate() {
                if super::item_from(p, op).is_some() {
                    items.push((u, k));
                    continue;
                }
                match apply_op(doc, p, op, copied) {
                    Ok(()) => out.applied += 1,
                    Err(why) => out.failures.push(OpFailure { patch: u, op: k, why: why.to_owned() }),
                }
            }
            out.resolved.push(None);
            continue;
        }
        // (the ops written out count toward the cap, then each match of a "where")
        let mut room = OPS.saturating_sub(p.ops.iter().filter(|o| o.select.is_none()).count());
        let mut write_room = WRITES;
        let mut ops = Vec::with_capacity(p.ops.len());
        for (k, op) in p.ops.iter().enumerate() {
            if op.select.is_none() {
                match apply_op(doc, p, op, copied) {
                    Ok(()) => out.applied += 1,
                    Err(why) => out.failures.push(OpFailure { patch: u, op: k, why: why.to_owned() }),
                }
                ops.push(bare(op));
                continue;
            }
            // (at most one past the room: enough to know the op is over it, and no more held)
            let found = match matches(doc, p, op, room.saturating_add(1)) {
                Ok(found) => found,
                Err(why) => {
                    out.failures.push(OpFailure { patch: u, op: k, why: why.to_owned() });
                    continue;
                }
            };
            if found.is_empty() {
                out.unmatched.push((u, k));
                continue;
            }
            if found.len() > room {
                let why =
                    format!("its \"where\" matches more than the {room} ops left: the patch would be over {OPS} ops");
                out.failures.push(OpFailure { patch: u, op: k, why });
                continue;
            }
            // (a set's value is written to each match: a relative changes a number in place, a remove writes nothing)
            let size = if op.op == OpKind::Set && op.relative.is_none() {
                op.raw.as_deref().map_or(0, Value::size)
            } else {
                0
            };
            let writes = size.saturating_mul(found.len());
            if writes > write_room {
                let why = format!(
                    "its \"where\" would write its value ({size} bytes) to {} matches, more than the {write_room} bytes left: \
                     a patch's \"where\" ops write at most {WRITES} bytes",
                    found.len()
                );
                out.failures.push(OpFailure { patch: u, op: k, why });
                continue;
            }
            write_room -= writes;
            room -= found.len();
            // (one op keyed in turn as each match; its value shared by every match that applies)
            let mut one = bare(op);
            for (key, hash) in found {
                // (the path as written: the key in place of its first part, "*")
                one.path = format!("{}{}", key.replace('~', "~0").replace('/', "~1"), &op.path[1..]);
                one.parts[0].clone_from(&key);
                one.key = Some(key);
                one.hash = hash;
                match apply_op(doc, p, &one, copied) {
                    Ok(()) => {
                        out.applied += 1;
                        ops.push(one.clone());
                    }
                    // (a match that did not apply writes nothing: no conflict is read from it)
                    Err(why) => {
                        let why = format!("at {}: {why}", one.key.as_deref().unwrap_or_default());
                        out.failures.push(OpFailure { patch: u, op: k, why });
                    }
                }
            }
        }
        out.resolved.push(Some(Patch {
            target: p.target.clone(),
            ops,
            kind: p.kind,
            column: p.column.clone(),
            file: p.file.clone(),
            create: p.create,
            replace: p.replace,
            from: p.from.clone(),
            own: p.own,
        }));
    }
    for (u, k) in items {
        let p = uses[u].patch;
        match apply_op(doc, p, &p.ops[k], copied) {
            Ok(()) => out.applied += 1,
            Err(why) => out.failures.push(OpFailure { patch: u, op: k, why: why.to_owned() }),
        }
    }
    out
}

/// `op` as a resolved patch keeps it: what applying and [`super::conflicts`] read, with no `"where"` and no plain-JSON
/// value (its value, as written, shared).
fn bare(op: &PatchOp) -> PatchOp {
    PatchOp {
        op: op.op,
        path: op.path.clone(),
        parts: op.parts.clone(),
        value: None,
        value_type: op.value_type,
        flag: op.flag,
        key: op.key.clone(),
        hash: op.hash,
        rail: op.rail,
        link: op.link,
        group: op.group,
        from: op.from.clone(),
        select: None,
        relative: op.relative,
        raw: op.raw.clone(),
        sounds: op.sounds.clone(),
        if_file: None,
    }
}

// ---- "where": an op for each row, placement or rail it matches

/// The rows, placements or rails `op`'s `"where"` matches in `doc` as it is, in the file's order, at most `cap` of
/// them: each by the key and hash a keyed op names it by. Only the one a keyed op reaches is matched: the first of its
/// key or hash (a rail's not 0). A map without `Actors` or `Rails` has none to match.
fn matches(doc: &Document, p: &Patch, op: &PatchOp, cap: usize) -> Result<Vec<(String, u64)>, Why> {
    let Some(sel) = &op.select else { return Ok(Vec::new()) };
    let root = doc.root.as_ref();
    let column = p.column.as_deref().unwrap_or("__RowId");
    let items = match p.kind {
        PatchKind::Rows => {
            root.and_then(Node::as_array).map(Vec::as_slice).ok_or("the file is not a table (an array of rows)")?
        }
        PatchKind::Placements => map_list(
            root,
            "Actors",
            "the file is not a map's placements (a dictionary of Actors)",
            "the file has no Actors array",
        )?,
        PatchKind::Rails => map_list(
            root,
            "Rails",
            "the file is not a map's (a dictionary with its Rails)",
            "the file has no Rails array",
        )?,
        _ => return Err("only rows, placements and rails are found by \"where\""),
    };
    let mut out = Vec::new();
    let mut seen_keys = std::collections::HashSet::new();
    let mut seen_hashes = std::collections::HashSet::new();
    for item in items.iter().filter(|i| i.as_dict().is_some()) {
        let (key, hash, name) = if p.kind == PatchKind::Rows {
            // (a row without a key of text: no op can name it)
            let Some(key) = row_key(item, column).and_then(|k| std::str::from_utf8(k).ok()) else { continue };
            if !seen_keys.insert(key) {
                continue;
            }
            (key.to_owned(), 0, Some(key.as_bytes()))
        } else {
            // (no rail's id is 0; a link never leads to the placement itself)
            let Some(h) = place_hash(item) else { continue };
            if !seen_hashes.insert(h) || (p.kind == PatchKind::Rails && h == 0) || op.link == Some(h) {
                continue;
            }
            (format!("0x{h:016x}"), h, item.get("Gyaml").and_then(Node::as_bytes))
        };
        if !selects(sel, item, name) {
            continue;
        }
        out.push((key, hash));
        if out.len() >= cap {
            break;
        }
    }
    Ok(out)
}

/// A map's list of `key`: none when the map has no such key, `Err` when the root is no map (`not_map`) or the value is no
/// array (`not_list`).
fn map_list<'d>(root: Option<&'d Node>, key: &str, not_map: Why, not_list: Why) -> Result<&'d [Node], Why> {
    match root.filter(|r| r.as_dict().is_some()).ok_or(not_map)?.get(key) {
        None => Ok(&[]),
        Some(n) => n.as_array().map(Vec::as_slice).ok_or(not_list),
    }
}

/// Whether `item` (its name `name`) is one `sel` matches.
fn selects(sel: &Select, item: &Node, name: Option<&[u8]>) -> bool {
    sel.name.as_deref().is_none_or(|g| name.is_some_and(|n| glob(g.as_bytes(), n)))
        && sel.has.as_deref().is_none_or(|h| node_at(item, h).is_some())
        && sel.fields.iter().all(|(path, v)| node_at(item, path).is_some_and(|n| same(n, v)))
}

/// `name` matched by `pat`, a `*` of it any run of bytes.
pub(crate) fn glob(pat: &[u8], name: &[u8]) -> bool {
    let (mut p, mut n) = (0, 0);
    // (the last '*' seen, and where in the name it took up to)
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        if p < pat.len() && pat[p] == b'*' {
            star = Some((p, n));
            p += 1;
        } else if p < pat.len() && pat[p] == name[n] {
            p += 1;
            n += 1;
        } else if let Some((sp, sn)) = star {
            p = sp + 1;
            n = sn + 1;
            star = Some((sp, sn + 1));
        } else {
            return false;
        }
    }
    pat[p..].iter().all(|&c| c == b'*')
}

/// The node at `parts` under `n`.
pub(crate) fn node_at<'n>(n: &'n Node, parts: &[String]) -> Option<&'n Node> {
    parts.iter().try_fold(n, |n, part| n.child(child_at(n, part)?))
}

/// Whether the node is the value: a number by its value (as a float holds it, for a float; exactly as written, for an
/// integer: [`Num::whole`]), text by its bytes, an array item for item, an object by each of its keys.
fn same(n: &Node, v: &Value) -> bool {
    match (n, v) {
        (Node::Null, Value::Null) => true,
        (Node::Bool(a), Value::Bool(b)) => a == b,
        (Node::Float(f), Value::Num(x)) => *f == x.value as f32,
        (Node::Bool(_), Value::Num(_)) => false,
        // (an integer equals the whole number the text is exactly, however written; never the double it rounds to)
        (_, Value::Num(x)) => match int_value(n) {
            Some(a) => x.whole == Some(a),
            None => n.as_f64() == Some(x.value),
        },
        (_, Value::Str(s)) => n.as_bytes() == Some(s.as_bytes()),
        (Node::Array(a), Value::Arr(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b)),
        (Node::Dict(d), Value::Obj(m)) => m.iter().all(|(k, v)| d.get(k).is_some_and(|n| same(n, v))),
        _ => false,
    }
}

/// An integer node's value.
fn int_value(n: &Node) -> Option<i128> {
    match *n {
        Node::Int(v) => Some(v.into()),
        Node::UInt(v) => Some(v.into()),
        Node::Int64(v) => Some(v.into()),
        Node::UInt64(v) => Some(v.into()),
        _ => None,
    }
}

/// A relative change of the number at `parts` under `n`.
fn relative_at(n: &mut Node, parts: &[String], rel: Relative) -> Result<(), Why> {
    let mut n = n;
    for part in parts {
        if !n.is_container() {
            return Err(THROUGH);
        }
        let at = child_at(n, part).ok_or(NOT_IN)?;
        n = n.child_mut(at).ok_or(NOT_IN)?;
    }
    rel.change(n)
}

fn apply_op(doc: &mut Document, p: &Patch, op: &PatchOp, copied: &mut usize) -> Result<(), Why> {
    match p.kind {
        PatchKind::Rows => apply_row(doc, p, op, copied),
        PatchKind::Placements => apply_place(doc, op),
        PatchKind::Texts => Err("a text's op applies to a text archive, not to BYML"),
        PatchKind::Flow => Err("a flow's op applies to an event flow, not to BYML"),
        PatchKind::Links => apply_sound_list(doc, op, copied),
        PatchKind::Flags => apply_flag(doc, op, copied),
        PatchKind::Rails => apply_rail(doc, op),
        PatchKind::Keys => {
            let root = doc.root.as_mut().ok_or("the document is empty")?;
            if let Some(from) = &op.from {
                return copy_at(root, from, op.raw.as_deref(), &op.parts, copied);
            }
            match op.relative {
                Some(rel) => relative_at(root, &op.parts, rel),
                None => apply_at(root, op.op, &op.parts, op.raw.as_deref(), op.value_type),
            }
        }
    }
}

// ---- paths

/// An array's index: digits (no leading 0), at most 9 of them, at most `end`.
fn index_of(part: &str, end: usize) -> Option<usize> {
    let b = part.as_bytes();
    if b.is_empty() || b.len() > 9 || !b.iter().all(u8::is_ascii_digit) || (b[0] == b'0' && b.len() > 1) {
        return None;
    }
    part.parse::<usize>().ok().filter(|&v| v <= end)
}

/// A hash map's key: `0x` and hex digits, or decimal digits.
///
/// (The C read it with `strtoull`, which took a number past 64 bits as 2^64 - 1 and skipped leading tabs and line
/// breaks; such a part names no key here.)
fn hash_of(part: &str) -> Option<u64> {
    if let Some(hex) = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
        if hex.is_empty() || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        return u64::from_str_radix(hex, 16).ok();
    }
    if part.is_empty() || !part.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    part.parse().ok()
}

/// The place of `c`'s child named by `part`.
fn child_at(c: &Node, part: &str) -> Option<usize> {
    match c {
        Node::Dict(d) => d.position(part),
        // (`-` is the last item: what an add at `-` just put there, for the ops after it)
        Node::Array(v) if part == "-" => v.len().checked_sub(1),
        Node::Array(v) => v.len().checked_sub(1).and_then(|end| index_of(part, end)),
        Node::Hash32(h) | Node::Hash64(h) => hash_of(part).and_then(|k| h.position(k)),
        _ => None,
    }
}

// ---- values

/// The type a new value takes from its JSON.
fn infer(v: &Value) -> u8 {
    match v {
        Value::Null => kind::NULL,
        Value::Bool(_) => kind::BOOL,
        Value::Str(_) => kind::STRING,
        Value::Arr(_) => kind::ARRAY,
        Value::Obj(_) => kind::DICT,
        Value::Num(Num { int: None, .. }) => kind::FLOAT,
        Value::Num(Num { int: Some((neg, mag)), .. }) => {
            if (*neg && *mag <= 0x8000_0000) || (!*neg && *mag <= 0x7FFF_FFFF) {
                kind::INT
            } else if (*neg && *mag <= 0x8000_0000_0000_0000) || (!*neg && *mag <= 0x7FFF_FFFF_FFFF_FFFF) {
                kind::INT64
            } else {
                kind::UINT64
            }
        }
    }
}

/// A whole number within `[-neg_max, pos_max]`, as its two's complement bits. A number written as a fraction counts
/// by its value (12.0, 1e3).
fn integer(n: &Num, neg_max: u64, pos_max: u64) -> Option<u64> {
    let (neg, mag) = match n.int {
        Some(x) => x,
        None => {
            let a = n.value.abs();
            if a >= 18_446_744_073_709_551_616.0 || a.fract() != 0.0 {
                return None;
            }
            (n.value < 0.0, a as u64)
        }
    };
    if (neg && mag > neg_max) || (!neg && mag > pos_max) {
        return None;
    }
    Some(if neg { mag.wrapping_neg() } else { mag })
}

/// A JSON value as a node of type `ty`.
fn convert(v: &Value, ty: u8) -> Result<Node, Why> {
    Ok(match (ty, v) {
        (kind::NULL, Value::Null) => Node::Null,
        (kind::BOOL, Value::Bool(b)) => Node::Bool(*b),
        (kind::INT | kind::UINT | kind::INT64 | kind::UINT64, Value::Num(n)) => {
            let (neg_max, pos_max) = match ty {
                kind::INT => (0x8000_0000, 0x7FFF_FFFF),
                kind::UINT => (0, 0xFFFF_FFFF),
                kind::INT64 => (0x8000_0000_0000_0000, 0x7FFF_FFFF_FFFF_FFFF),
                _ => (0, u64::MAX),
            };
            let bits = integer(n, neg_max, pos_max).ok_or("the number does not fit the value's type")?;
            match ty {
                kind::INT => Node::Int(bits as u32 as i32),
                kind::UINT => Node::UInt(bits as u32),
                kind::INT64 => Node::Int64(bits as i64),
                _ => Node::UInt64(bits),
            }
        }
        (kind::FLOAT, Value::Num(n)) => {
            // (a number fits when it rounds to a finite float: the reader's double can land a hair past f32::MAX,
            // as f32::MAX written out in 9 digits or in full does)
            let f = n.value as f32;
            if !f.is_finite() {
                return Err("the number does not fit a float");
            }
            Node::Float(f)
        }
        (kind::DOUBLE, Value::Num(n)) => Node::Double(n.value),
        (kind::STRING, Value::Str(s)) => Node::string(s),
        (kind::ARRAY, Value::Arr(items)) => {
            Node::Array(items.iter().map(|x| convert(x, infer(x))).collect::<Result<_, _>>()?)
        }
        (kind::DICT, Value::Obj(members)) => {
            let mut d = Dict::new();
            for (k, x) in members {
                d.insert(k.as_bytes(), convert(x, infer(x))?);
            }
            Node::Dict(d)
        }
        _ => return Err(WRONG),
    })
}

/// Bytes the copies of all the ops applied to one document (what a `from` names, a row or a value, the flags an item's op
/// copies) may make in all, at most (each node's own and its strings', binaries' and keys'): a copy is made of the
/// document as the ops before it left it, so a small patch could copy a subtree into itself again and again, or copy a
/// long string many times, and grow the document without bound before the writer's own limit is reached. A copy made
/// for an op that then fails counts too. What the ops on the sound lists read has a bound of the same size, each mod's
/// its own.
pub const COPIES: usize = 64 << 20;

/// The bytes under `n` (itself included: its node, and its string's, binary's or keys' bytes) and the depth of its
/// containers, counting at most `room` bytes: `None` once there are more.
fn measure(n: &Node, room: usize, depth: usize) -> Option<(usize, usize)> {
    if depth > crate::patch::DEPTH {
        return None;
    }
    let own = size_of::<Node>()
        + match n {
            Node::String(b) | Node::Binary(b) => b.len(),
            Node::Dict(d) => d.keys().map(<[u8]>::len).sum(),
            _ => 0,
        };
    let (mut bytes, mut deepest) = (own, depth);
    if bytes > room {
        return None;
    }
    for i in 0..n.len() {
        let Some(c) = n.child(i) else { continue };
        let (k, d) = measure(c, room - bytes, depth + 1)?;
        bytes += k;
        deepest = deepest.max(d);
        if bytes > room {
            return None;
        }
    }
    Some((bytes, deepest))
}

/// A copy's `"set"` (a rows add's or a keys add's that copies: an object of paths inside the copy and their values)
/// made in `copy`: a relative value changes the number there; a path the copy has is set, as a set op sets it; one it
/// lacks is added. A path it has whose set fails (a value of another type into a typed array) fails the whole edit,
/// rather than being added beside what is there.
fn edit_copy(copy: &mut Node, set: Option<&Value>) -> Result<(), Why> {
    let Some(Value::Obj(set)) = set else { return Ok(()) };
    for (path, v) in set {
        let parts = split_path(path).map_err(|_| "its \"set\" has a path that is not one")?;
        if let Some(rel) = super::relative(v) {
            relative_at(copy, &parts, rel)?;
            continue;
        }
        let op = if has_path(copy, &parts) { OpKind::Set } else { OpKind::Add };
        apply_at(copy, op, &parts, Some(v), None)?;
    }
    Ok(())
}

/// Whether `n` has a node at `parts`. A last part `-` in an array names no node there: it is where an add appends, so
/// a set of `List/-` adds an item rather than replacing the last. In a dictionary `-` is a key like any other.
fn has_path(n: &Node, parts: &[String]) -> bool {
    let Some((last, through)) = parts.split_last() else { return true };
    let mut at = n;
    for part in through {
        match child_at(at, part).and_then(|i| at.child(i)) {
            Some(c) => at = c,
            None => return false,
        }
    }
    if last == "-" && matches!(at, Node::Array(_)) {
        return false;
    }
    child_at(at, last).and_then(|i| at.child(i)).is_some()
}

/// What `root` has at `from`, copied to the new place `parts`: a null is added there, for the types and the places an
/// add is held to, and takes the copy. With `set` (the op's `"set"`, an object of paths inside the copy and their
/// values), the copy is edited ([`edit_copy`]) before it is put in. The copy's bytes count toward `copied`
/// ([`COPIES`]), and what it would make the document's depth is checked ([`crate::patch::DEPTH`]) before it is copied
/// and again once it is edited, so an edit cannot make a container deeper than the writer takes.
fn copy_at(root: &mut Node, from: &str, set: Option<&Value>, parts: &[String], copied: &mut usize) -> Result<(), Why> {
    // (the bytes of `n` put in at `parts`, when they fit what is left of the bound and the depth)
    let fits = |n: &Node, copied: usize| -> Result<usize, Why> {
        let (bytes, depth) = measure(n, COPIES.saturating_sub(copied), 0).ok_or(TOO_BIG)?;
        if depth + parts.len() > crate::patch::DEPTH {
            return Err(TOO_DEEP);
        }
        Ok(bytes)
    };
    let mut at = &*root;
    for part in split_path(from).map_err(|_| "\"from\" is not a path")? {
        let i = child_at(at, &part).ok_or("the path it copies is not in the document")?;
        at = at.child(i).ok_or(NOT_IN)?;
    }
    if set.is_some() && !at.is_container() {
        return Err("its \"from\" is not a container, so \"set\" has nothing to set inside");
    }
    // (the source counts before it is cloned, and stays counted whatever its edit does: it was copied; an edited copy
    // that is larger counts in its place)
    let before = *copied;
    *copied += fits(at, before)?;
    let mut copy = cloned(at);
    edit_copy(&mut copy, set)?;
    *copied = (*copied).max(before + fits(&copy, before)?);
    apply_at(root, OpKind::Add, parts, Some(&Value::Null), None)?;
    let (last, through) = parts.split_last().ok_or(NOT_IN)?;
    let mut parent = root;
    for part in through {
        let i = child_at(parent, part).ok_or(NOT_IN)?;
        parent = parent.child_mut(i).ok_or(NOT_IN)?;
    }
    let i = match (&*parent, last.as_str()) {
        (Node::Array(v), "-") => v.len().saturating_sub(1),
        _ => child_at(parent, last).ok_or(NOT_IN)?,
    };
    *parent.child_mut(i).ok_or(NOT_IN)? = copy;
    Ok(())
}

/// A keys op at `root`: `kind` of `parts` with `value`, of type `ty` when `"type"` named one.
fn apply_at(root: &mut Node, op: OpKind, parts: &[String], value: Option<&Value>, ty: Option<u8>) -> Result<(), Why> {
    let Some((last, through)) = parts.split_last() else { return Err(NOT_IN) };
    let mut parent = root;
    for part in through {
        let at = child_at(parent, part).ok_or(NOT_IN)?;
        parent = parent.child_mut(at).ok_or(NOT_IN)?;
        if !parent.is_container() {
            return Err(THROUGH);
        }
    }
    if !parent.is_container() {
        return Err(THROUGH);
    }
    let at = child_at(parent, last);
    match op {
        OpKind::Remove => {
            parent.remove_at(at.ok_or(NOT_IN)?);
            Ok(())
        }
        OpKind::Set => {
            let at = at.ok_or("its path is not in the document (add makes a new key)")?;
            let value = value.ok_or(WRONG)?;
            let slot = parent.child_mut(at).ok_or(NOT_IN)?;
            // (a scalar keeps its type, unless "type" names one or the value is a container)
            let ty = ty.unwrap_or_else(|| {
                if !slot.is_container() && !matches!(value, Value::Arr(_) | Value::Obj(_)) {
                    slot.kind()
                } else {
                    infer(value)
                }
            });
            *slot = convert(value, ty)?;
            Ok(())
        }
        OpKind::Add => {
            let value = value.ok_or(WRONG)?;
            enum Place {
                Key,
                Index(Option<usize>),
                Hash(u64),
            }
            let place = match parent {
                Node::Dict(_) => {
                    if let Some(there) = at.and_then(|i| parent.child(i)) {
                        // (the same value there already, another mod's patch having put it: as it asks)
                        // (never a null: a copy puts one there first, and is no more an add of what is there)
                        let same = !matches!(value, Value::Null)
                            && convert(value, ty.unwrap_or_else(|| infer(value))).is_ok_and(|v| v == *there);
                        return if same { Ok(()) } else { Err("its key is in the document already (set changes it)") };
                    }
                    Place::Key
                }
                Node::Array(v) => {
                    if last == "-" {
                        Place::Index(None)
                    } else {
                        Place::Index(Some(
                            index_of(last, v.len()).ok_or("its index is not one of the array's, nor \"-\"")?,
                        ))
                    }
                }
                Node::Hash32(_) | Node::Hash64(_) => {
                    let h = hash_of(last).ok_or("its key is not a hash this map takes")?;
                    if matches!(parent, Node::Hash32(_)) && h > 0xFFFF_FFFF {
                        return Err("its key is not a hash this map takes");
                    }
                    if at.is_some() {
                        return Err("its key is in the document already (set changes it)");
                    }
                    Place::Hash(h)
                }
                _ => return Err("its parent is not a container"),
            };
            let now = convert(value, ty.unwrap_or_else(|| infer(value)))?;
            match (parent, place) {
                (Node::Dict(d), Place::Key) => {
                    d.insert(last.as_bytes(), now);
                }
                (Node::Array(v), Place::Index(i)) => v.insert(i.unwrap_or(v.len()), now),
                (Node::Hash32(h) | Node::Hash64(h), Place::Hash(k)) => {
                    h.insert(k, now);
                }
                _ => return Err("its parent is not a container"),
            }
            Ok(())
        }
    }
}

/// The value a keys set puts in a file, where the op alone says its type: an object, a list, or one with a `"type"`.
/// Another takes the type of the value there.
pub(crate) fn made(op: &PatchOp) -> Option<Node> {
    let v = op.raw.as_deref()?;
    let ty = op.value_type.or_else(|| matches!(v, Value::Arr(_) | Value::Obj(_)).then(|| infer(v)))?;
    convert(v, ty).ok()
}

/// A keys op made at `parts` of `n`, a value from [`made`]: a set of what it lacks is an add, as for a component.
/// `false`: it cannot be, and `n` is as it was.
pub(crate) fn make_in(n: &mut Node, op: &PatchOp, parts: &[String]) -> bool {
    if let Some(rel) = op.relative {
        return relative_at(n, parts, rel).is_ok();
    }
    let mut make = |kind| apply_at(n, kind, parts, op.raw.as_deref(), op.value_type).is_ok();
    make(op.op) || (op.op == OpKind::Set && make(OpKind::Add))
}

/// Whether a set of `n` to `v` would leave it as it is.
pub(crate) fn is_value(n: &Node, v: &Value) -> bool {
    convert(v, n.kind()).is_ok_and(|v| v == *n)
}

// ---- rows: the root an array of dictionaries, sorted by the key column

fn row_key<'n>(row: &'n Node, column: &str) -> Option<&'n [u8]> {
    row.get(column)?.as_bytes()
}

fn row_find(table: &[Node], column: &str, key: &str) -> Option<usize> {
    table.iter().position(|r| row_key(r, column) == Some(key.as_bytes()))
}

/// Whether an add goes into a list of `doc` (the document before any patch): the place its path's parent names is an
/// array, or, in a row, a list the row lacks that the add makes (at the list's start or end).
pub(super) fn into_list(doc: &Document, p: &Patch, op: &PatchOp) -> bool {
    let Some((last, mut through)) = op.parts.split_last() else { return false };
    let at_end = matches!(last.as_str(), "0" | "-");
    let mut at = doc.root.as_ref();
    if p.kind == PatchKind::Rows {
        let Some(table) = at.and_then(Node::as_array) else { return false };
        let column = p.column.as_deref().unwrap_or("__RowId");
        let Some(row) = row_find(table, column, op.key.as_deref().unwrap_or_default()) else { return at_end };
        at = table.get(row);
        through = through.get(1..).unwrap_or_default();
    }
    for part in through {
        at = at.and_then(|n| n.child(child_at(n, part)?));
    }
    match at {
        Some(Node::Array(_)) => true,
        None => p.kind == PatchKind::Rows && at_end,
        Some(_) => false,
    }
}

/// An empty list put at `list` of the dictionary `through` names in `node`, when that dictionary has no `list`.
fn make_list(node: &mut Node, through: &[String], list: &str) {
    let mut at = node;
    for part in through {
        let Some(i) = child_at(at, part) else { return };
        let Some(next) = at.child_mut(i) else { return };
        at = next;
    }
    // (a dictionary that has it keeps its own)
    if let Node::Dict(d) = at {
        d.insert(list, Node::Array(Vec::new()));
    }
}

fn apply_row(doc: &mut Document, p: &Patch, op: &PatchOp, copied: &mut usize) -> Result<(), Why> {
    let table = doc.root.as_mut().and_then(Node::as_array_mut).ok_or("the file is not a table (an array of rows)")?;
    let column = p.column.as_deref().unwrap_or("__RowId");
    let key = op.key.as_deref().unwrap_or_default();
    let at = row_find(table, column, key);
    match op.op {
        OpKind::Remove => {
            table.remove(at.ok_or(NO_ROW)?);
            return Ok(());
        }
        OpKind::Set => {
            let at = at.ok_or(NO_ROW)?;
            if op.parts.len() == 2 && op.parts[1] == column {
                return Err("a row's key is not set (add a row of the new key)");
            }
            if let Some(rel) = op.relative {
                return relative_at(&mut table[at], &op.parts[1..], rel);
            }
            return apply_at(&mut table[at], OpKind::Set, &op.parts[1..], op.raw.as_deref(), op.value_type);
        }
        // (a value added inside a row)
        OpKind::Add if op.parts.len() > 1 => {
            let at = at.ok_or(NO_ROW)?;
            if op.parts.len() == 2 && op.parts[1] == column {
                return Err("a row's key is not added (the row has it)");
            }
            // (an add at a list's start or end makes the list where the row has none: the game's rows leave an empty
            // list out)
            if let [through @ .., list, last] = &op.parts[1..]
                && matches!(last.as_str(), "0" | "-")
            {
                make_list(&mut table[at], through, list);
            }
            return apply_at(&mut table[at], OpKind::Add, &op.parts[1..], op.raw.as_deref(), op.value_type);
        }
        OpKind::Add => {}
    }
    if at.is_some() {
        return Err("the table has a row of that key already (set changes it)");
    }
    let mut row = if let Some(from) = &op.from {
        let src = row_find(table, column, from).ok_or("the table has no row of the key it copies")?;
        // (counted as a keys copy is, in `copy_at`)
        let before = *copied;
        count_copy(&table[src], copied)?;
        let mut row = cloned(&table[src]);
        // (a copied row's ActorName that names the row it copies names the new one)
        if let Some(name) = row.get_mut("ActorName")
            && name.as_bytes() == Some(from.as_bytes())
        {
            *name = Node::string(key);
        }
        // (no "set": the copy as it is)
        edit_copy(&mut row, op.raw.as_deref())?;
        // (an edit may have made it deeper than the writer takes, one level below the table's root, which would lose
        // the whole table: the op fails instead, as a keys copy's does)
        if op.raw.is_some() && measure(&row, usize::MAX, 0).is_none_or(|(_, depth)| depth + 1 > crate::patch::DEPTH) {
            return Err(TOO_DEEP);
        }
        let mut edited = before;
        count_copy(&row, &mut edited)?;
        *copied = edited.max(*copied);
        row
    } else {
        convert(op.raw.as_deref().ok_or(WRONG)?, kind::DICT)?
    };
    // (its key column: the op's key)
    if let Some(d) = row.as_dict_mut() {
        d.set(column.as_bytes(), Node::string(key));
    }
    // (its sorted place: before the first row whose key is after it)
    let place =
        table.iter().position(|r| row_key(r, column).is_some_and(|k| k > key.as_bytes())).unwrap_or(table.len());
    table.insert(place, row);
    Ok(())
}

// ---- placements: the root a dictionary whose Actors is an array of dictionaries, each with its Hash

/// A placement's `Hash`, whatever whole number the file stores it as.
pub(crate) fn place_hash(a: &Node) -> Option<u64> {
    match a.get("Hash")? {
        Node::UInt64(h) => Some(*h),
        Node::Int64(h) => Some(*h as u64),
        Node::UInt(h) => Some(u64::from(*h)),
        // (the C kept an int's 32 bits, not sign-extended)
        Node::Int(h) => Some(u64::from(*h as u32)),
        _ => None,
    }
}

/// The keys whose arrays of numbers are always floats: a JSON whole number given there is still a float.
const FLOAT_ARRAYS: [&str; 3] = ["Translate", "Rotate", "Scale"];

/// The ints and int64s of the array at `key` made floats.
fn floats(a: &mut Node, key: &str) {
    let Some(Node::Array(v)) = a.get_mut(key) else { return };
    for x in v {
        match *x {
            Node::Int(i) => *x = Node::Float(i as f32),
            Node::Int64(i) => *x = Node::Float(i as f32),
            _ => {}
        }
    }
}

/// A dictionary of `d`'s key, made when it has none; `Err` when it is something else.
fn sub_dict<'d>(d: &'d mut Dict, key: &str, why: Why) -> Result<&'d mut Dict, Why> {
    if d.get(key).is_none() {
        d.insert(key.as_bytes(), Node::Dict(Dict::new()));
    }
    d.get_mut(key).and_then(Node::as_dict_mut).ok_or(why)
}

fn apply_place(doc: &mut Document, op: &PatchOp) -> Result<(), Why> {
    let root = doc
        .root
        .as_mut()
        .and_then(Node::as_dict_mut)
        .ok_or("the file is not a map's placements (a dictionary of Actors)")?;
    if op.group {
        return add_group(root, op);
    }
    if let Some(rail) = op.rail {
        return follow(root, op.hash, rail);
    }
    if let Some(to) = op.link {
        return link(root, op.hash, to);
    }
    if root.get("Actors").is_none() && op.op == OpKind::Add {
        // (a file with no actors yet)
        root.insert("Actors", Node::Array(Vec::new()));
    }
    let actors = root.get_mut("Actors").and_then(Node::as_array_mut).ok_or("the file has no Actors array")?;
    let found = actors.iter().position(|a| a.as_dict().is_some() && place_hash(a) == Some(op.hash));
    match op.op {
        OpKind::Remove => {
            actors.remove(found.ok_or(NO_PLACEMENT)?);
            Ok(())
        }
        OpKind::Set => {
            let at = found.ok_or(NO_PLACEMENT)?;
            if op.parts.get(1).is_some_and(|p| p == "Hash") {
                return Err("a placement's hash is not set (add one of the new hash)");
            }
            let a = &mut actors[at];
            // (the game leaves a placement's Rotate or Scale out at its default: a set of one makes it, and so
            // does a relative change of one of its numbers, which starts from that default: changed apart, and put
            // in only once the change applied)
            if let Some(key) = op.parts.get(1).filter(|k| FLOAT_ARRAYS.contains(&k.as_str()))
                && (op.parts.len() == 2
                    || (op.relative.is_some()
                        && op.parts.len() == 3
                        && matches!(op.parts[2].as_str(), "0" | "1" | "2")))
                && a.get(key).is_none()
                && let Some(d) = a.as_dict_mut()
            {
                let zero = if key == "Scale" { 1.0 } else { 0.0 };
                let mut made = Node::Array(vec![Node::Float(zero); 3]);
                if let Some(rel) = op.relative {
                    relative_at(&mut made, &op.parts[2..], rel)?;
                    d.insert(key.as_bytes(), made);
                    return Ok(());
                }
                d.insert(key.as_bytes(), made);
            }
            if let Some(rel) = op.relative {
                return relative_at(a, &op.parts[1..], rel);
            }
            apply_at(a, OpKind::Set, &op.parts[1..], op.raw.as_deref(), op.value_type)?;
            if op.parts.len() == 2 && FLOAT_ARRAYS.contains(&op.parts[1].as_str()) {
                floats(a, &op.parts[1]);
            }
            Ok(())
        }
        OpKind::Add => {
            if found.is_some() {
                return Err("the file has a placement of that hash already");
            }
            let mut a = convert(op.raw.as_deref().ok_or(WRONG)?, kind::DICT)?;
            for key in FLOAT_ARRAYS {
                floats(&mut a, key);
            }
            let d = a.as_dict_mut().ok_or(WRONG)?;
            // (its links' placements, as hashes: a JSON number cannot say a uint64 it would be read as another type)
            for l in d.get_mut("Links").and_then(Node::as_array_mut).into_iter().flatten() {
                for key in ["Dst", "Src"] {
                    let hash = l.get(key).and_then(Node::text).and_then(super::parse::hash_text);
                    if let (Some(h), Some(l)) = (hash, l.as_dict_mut()) {
                        l.set(key, Node::UInt64(h));
                    }
                }
            }
            // (and the rails it follows)
            for r in d.get_mut("Rails").and_then(Node::as_array_mut).into_iter().flatten() {
                let hash = r.get("Dst").and_then(Node::text).and_then(super::parse::hash_text);
                if let (Some(h), Some(r)) = (hash, r.as_dict_mut()) {
                    r.set("Dst", Node::UInt64(h));
                }
            }
            float_at(d, "ExtraCreateRadius");
            // (the game's SRTHash is a uint: a JSON whole number reads as an int, or past 2^31 as an int64)
            if let Some(srt) = d.get_mut("SRTHash") {
                match *srt {
                    Node::Int(v) => *srt = Node::UInt(v as u32),
                    Node::Int64(v) if u32::try_from(v).is_ok() => *srt = Node::UInt(v as u32),
                    _ => {}
                }
            }
            d.set("Hash", Node::UInt64(op.hash));
            let phive = sub_dict(d, "Phive", "its Phive is not a dictionary")?;
            let placement = sub_dict(phive, "Placement", "its Phive/Placement is not a dictionary")?;
            placement.set("ID", Node::UInt64(op.hash));
            actors.push(a);
            Ok(())
        }
    }
}

/// An AI group added to the file's `AiGroups` (a static layout's): its `Hash` the op's, each reference's `Reference`
/// (a placement's hash) written as `"0x"` text and made a uint64; the group's other keys (`Logic`, an `InstanceName`) and
/// a reference's (`Id`, `Path`) as given.
fn add_group(root: &mut Dict, op: &PatchOp) -> Result<(), Why> {
    // (the group is made and checked whole before the file is touched: a refused one leaves no empty AiGroups behind)
    match root.get("AiGroups") {
        None => {}
        Some(Node::Array(groups)) => {
            if groups.iter().any(|g| place_hash(g) == Some(op.hash)) {
                return Err("the file has an AI group of that hash already");
            }
        }
        Some(_) => return Err("the file's AiGroups is not an array"),
    }
    let g = group_node(op.raw.as_ref().ok_or(WRONG)?, op.hash)?;
    if root.get("AiGroups").is_none() {
        root.insert("AiGroups", Node::Array(Vec::new()));
    }
    root.get_mut("AiGroups").and_then(Node::as_array_mut).ok_or("the file's AiGroups is not an array")?.push(g);
    Ok(())
}

/// An AI group as the file holds it: its references' hashes and its own made `UInt64`s. Made as the op is read too
/// ([`super::parse`]), so a group that cannot be is refused there, and two of one hash keep the first one added.
pub(super) fn group_node(raw: &Value, hash: u64) -> Result<Node, Why> {
    let mut g = convert(raw, kind::DICT)?;
    let d = g.as_dict_mut().ok_or(WRONG)?;
    for r in d.get_mut("References").and_then(Node::as_array_mut).into_iter().flatten() {
        let hash = r.get("Reference").and_then(Node::text).and_then(super::parse::hash_text);
        match (hash, r.as_dict_mut()) {
            (Some(h), Some(r)) => {
                r.set("Reference", Node::UInt64(h));
            }
            _ => return Err("a group's reference has \"Reference\", a hash: \"0x\" and up to 16 hex digits"),
        }
    }
    d.set("Hash", Node::UInt64(hash));
    Ok(g)
}

// ---- rails: the root's Rails an array of dictionaries, each with its Hash and its Points

/// A whole number or a float of `d`'s key made a float (the game's distances and radii are floats).
fn float_at(d: &mut Dict, key: &str) {
    match d.get(key) {
        Some(&Node::Int(i)) => d.set(key.as_bytes(), Node::Float(i as f32)),
        Some(&Node::Int64(i)) => d.set(key.as_bytes(), Node::Float(i as f32)),
        _ => {}
    }
}

/// A rail's numbers made the game's types: each point's Hash a uint64 (written `"0x..."` or as a number), its
/// vectors and distances floats, its `Dynamic`'s WaitFrame a float.
fn rail_types(rail: &mut Node) {
    let Some(Node::Array(points)) = rail.get_mut("Points") else { return };
    for p in points {
        for key in POINT_VECTORS {
            floats(p, key);
        }
        let Some(d) = p.as_dict_mut() else { continue };
        let hash = match d.get("Hash") {
            Some(Node::String(s)) => std::str::from_utf8(s).ok().and_then(hash_text),
            Some(&Node::Int(v)) => Some(u64::from(v as u32)),
            Some(&Node::UInt(v)) => Some(u64::from(v)),
            Some(&Node::Int64(v)) => Some(v as u64),
            _ => None,
        };
        if let Some(h) = hash {
            d.set("Hash", Node::UInt64(h));
        }
        for key in POINT_NUMBERS {
            float_at(d, key);
        }
        if let Some(dynamic) = d.get_mut("Dynamic").and_then(Node::as_dict_mut) {
            float_at(dynamic, "WaitFrame");
        }
    }
}

fn apply_rail(doc: &mut Document, op: &PatchOp) -> Result<(), Why> {
    let root =
        doc.root.as_mut().and_then(Node::as_dict_mut).ok_or("the file is not a map's (a dictionary with its Rails)")?;
    if root.get("Rails").is_none() && op.op == OpKind::Add {
        // (a map with no rails yet)
        root.insert("Rails", Node::Array(Vec::new()));
    }
    let rails = root.get_mut("Rails").and_then(Node::as_array_mut).ok_or("the file has no Rails array")?;
    let found = rails.iter().position(|r| r.as_dict().is_some() && place_hash(r) == Some(op.hash));
    match op.op {
        OpKind::Remove => {
            rails.remove(found.ok_or(NO_RAIL)?);
            Ok(())
        }
        OpKind::Set => {
            let at = found.ok_or(NO_RAIL)?;
            if op.parts.get(1).is_some_and(|p| p == "Hash") {
                return Err("a rail's hash is not set (add one of the new hash)");
            }
            let r = &mut rails[at];
            match op.relative {
                Some(rel) => relative_at(r, &op.parts[1..], rel)?,
                None => apply_at(r, OpKind::Set, &op.parts[1..], op.raw.as_deref(), op.value_type)?,
            }
            rail_types(r);
            Ok(())
        }
        OpKind::Add => {
            if found.is_some() {
                return Err("the file has a rail of that hash already");
            }
            let mut r = convert(op.raw.as_deref().ok_or(WRONG)?, kind::DICT)?;
            rail_types(&mut r);
            r.as_dict_mut().ok_or(WRONG)?.set("Hash", Node::UInt64(op.hash));
            rails.push(r);
            Ok(())
        }
    }
}

/// Three numbers of a node's key.
fn vec3(n: &Node, key: &str) -> Option<[f64; 3]> {
    let v = n.get(key)?.as_array()?;
    if v.len() != 3 {
        return None;
    }
    Some([v[0].as_f64()?, v[1].as_f64()?, v[2].as_f64()?])
}

/// Steps a span of a rail is sampled at, for how far the rail reaches.
const REACH_STEPS: usize = 16;

/// Places along a rail: each span the cubic from a point by its `Control1` and the next point's `Control0` (a point
/// without one: the point itself, a straight end), a closed rail's last span back to its first point.
fn rail_samples(rail: &Node) -> Vec<[f64; 3]> {
    let Some(points) = rail.get("Points").and_then(Node::as_array) else { return Vec::new() };
    let at: Vec<[f64; 3]> = points.iter().filter_map(|p| vec3(p, "Translate")).collect();
    if at.len() != points.len() || at.is_empty() {
        return at;
    }
    let closed = matches!(rail.get("IsClosed"), Some(Node::Bool(true)));
    let spans = if closed { at.len() } else { at.len() - 1 };
    let mut out = at.clone();
    for i in 0..spans {
        let j = (i + 1) % at.len();
        let (p0, p3) = (at[i], at[j]);
        let p1 = vec3(&points[i], "Control1").unwrap_or(p0);
        let p2 = vec3(&points[j], "Control0").unwrap_or(p3);
        for s in 1..REACH_STEPS {
            let t = s as f64 / REACH_STEPS as f64;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * t * u * u, 3.0 * t * t * u, t * t * t);
            out.push(std::array::from_fn(|k| a * p0[k] + b * p1[k] + c * p2[k] + d * p3[k]));
        }
    }
    out
}

/// The placement `actor` follows the rail `rail` of the same file: its `Rails` names the rail, in place of the rail of
/// the same kind (`Gyaml`) it named, and its `MoveRadius` reaches the farthest place of the rail from where it is
/// placed (the game's own placements': the radius is no smaller than it was).
fn follow(root: &mut Dict, actor: u64, rail: u64) -> Result<(), Why> {
    let rails = root.get("Rails").and_then(Node::as_array).ok_or(NO_RAIL)?;
    let target = rails.iter().find(|r| r.as_dict().is_some() && place_hash(r) == Some(rail)).ok_or(NO_RAIL)?;
    let kind_of = |r: &Node| r.get("Gyaml").and_then(Node::as_bytes).map(<[u8]>::to_vec);
    let kind = kind_of(target);
    // (the rails of the same kind: one of them named by the placement is the one replaced)
    let same: Vec<u64> = rails.iter().filter(|r| kind_of(r) == kind).filter_map(place_hash).collect();
    let samples = rail_samples(target);
    let actors = root.get_mut("Actors").and_then(Node::as_array_mut).ok_or("the file has no Actors array")?;
    let a = actors.iter_mut().find(|a| a.as_dict().is_some() && place_hash(a) == Some(actor)).ok_or(NO_PLACEMENT)?;
    let home = vec3(a, "Translate");
    let d = a.as_dict_mut().ok_or(NO_PLACEMENT)?;
    if d.get("Rails").is_none() {
        d.insert("Rails", Node::Array(Vec::new()));
    }
    let refs = d.get_mut("Rails").and_then(Node::as_array_mut).ok_or("the placement's Rails is not an array")?;
    match refs.iter_mut().find(|r| dst(r).is_some_and(|h| same.contains(&h))) {
        Some(r) => {
            if let Some(r) = r.as_dict_mut() {
                r.set("Dst", Node::UInt64(rail));
            }
        }
        None => refs.push(entry(vec![
            ("Dst", Node::UInt64(rail)),
            ("Gyaml", Node::string("Reference")),
            ("Name", Node::string("Reference")),
        ])),
    }
    reach(d, home, &samples);
    Ok(())
}

/// A placement's `MoveRadius` made to reach `places` from where it is placed (`home`), never smaller than it was.
fn reach(d: &mut Dict, home: Option<[f64; 3]>, places: &[[f64; 3]]) {
    let Some(home) = home else { return };
    let far = places
        .iter()
        .map(|p| (0..3).map(|k| (p[k] - home[k]) * (p[k] - home[k])).sum::<f64>().sqrt())
        .fold(0.0f64, f64::max);
    let had = d.get("MoveRadius").and_then(Node::as_f64).unwrap_or(0.0);
    d.set("MoveRadius", Node::Float(far.max(had) as f32));
}

/// A reference's `Dst`.
fn dst(r: &Node) -> Option<u64> {
    match r.get("Dst") {
        Some(&Node::UInt64(h)) => Some(h),
        Some(&Node::Int64(h)) => Some(h as u64),
        _ => None,
    }
}

/// The placement `actor` is linked to the placement `to` of the same file (a character to the place one of its
/// schedule's actions goes to): its `Links` leads there, in place of its link to a placement of the same actor
/// (`Gyaml`: a character has one anchor of each kind), and its `MoveRadius` reaches it.
fn link(root: &mut Dict, actor: u64, to: u64) -> Result<(), Why> {
    let actors = root.get_mut("Actors").and_then(Node::as_array_mut).ok_or("the file has no Actors array")?;
    let kind_of = |a: &Node| a.get("Gyaml").and_then(Node::as_bytes).map(<[u8]>::to_vec);
    let target = actors
        .iter()
        .find(|a| a.as_dict().is_some() && place_hash(a) == Some(to))
        .ok_or("the file has no placement of the hash it links to")?;
    let (kind, there) = (kind_of(target), vec3(target, "Translate"));
    let same: Vec<u64> = actors.iter().filter(|a| kind_of(a) == kind).filter_map(place_hash).collect();
    let a = actors.iter_mut().find(|a| a.as_dict().is_some() && place_hash(a) == Some(actor)).ok_or(NO_PLACEMENT)?;
    let home = vec3(a, "Translate");
    let d = a.as_dict_mut().ok_or(NO_PLACEMENT)?;
    if d.get("Links").is_none() {
        d.insert("Links", Node::Array(Vec::new()));
    }
    let links = d.get_mut("Links").and_then(Node::as_array_mut).ok_or("the placement's Links is not an array")?;
    match links.iter_mut().find(|l| dst(l).is_some_and(|h| same.contains(&h))) {
        Some(l) => {
            if let Some(l) = l.as_dict_mut() {
                l.set("Dst", Node::UInt64(to));
            }
        }
        None => links.push(entry(vec![
            ("Dst", Node::UInt64(to)),
            ("Gyaml", Node::string("Reference")),
            ("Name", Node::string("Reference")),
            ("Src", Node::UInt64(actor)),
        ])),
    }
    reach(d, home, there.as_slice());
    Ok(())
}

// ---- flags: the root a dictionary of Data (a list of entries for each kind) and MetaData

/// MetaData's `key` grown by `add` (an int or uint, as the game's file has it; absent or another type: left).
fn grow(meta: Option<&mut Node>, key: &str, add: u32) {
    match meta.and_then(|m| m.get_mut(key)) {
        Some(Node::Int(v)) => *v = (*v as u32).wrapping_add(add) as i32,
        Some(Node::UInt(v)) => *v = v.wrapping_add(add),
        _ => {}
    }
}

/// MetaData's list `key`'s `i`-th int grown by `add` (absent, short or another type: left).
fn grow_at(meta: Option<&mut Node>, key: &str, i: usize, add: u32) {
    match meta.and_then(|m| m.get_mut(key)).and_then(|l| l.as_array_mut()).and_then(|l| l.get_mut(i)) {
        Some(Node::Int(v)) => *v = (*v as u32).wrapping_add(add) as i32,
        Some(Node::UInt(v)) => *v = v.wrapping_add(add),
        _ => {}
    }
}

/// An op object's `"reset"`, as the int the entry keeps.
fn reset_of(o: Option<&Value>) -> i32 {
    o.and_then(|o| o.get("reset")).and_then(Value::as_f64).map_or(0, |r| r as i64 as u32 as i32)
}

/// An array of `data`'s key, made when it has none.
fn list_of<'d>(data: &'d mut Dict, key: &str, why: Why) -> Result<&'d mut Vec<Node>, Why> {
    if data.get(key).is_none() {
        // (a list the file does not have yet)
        data.insert(key.as_bytes(), Node::Array(Vec::new()));
    }
    data.get_mut(key).and_then(Node::as_array_mut).ok_or(why)
}

fn entry(fields: Vec<(&str, Node)>) -> Node {
    let mut e = Dict::new();
    for (k, v) in fields {
        e.insert(k.as_bytes(), v);
    }
    Node::Dict(e)
}

/// A saved bool64 flag: a Bool64bitKey entry by its 64-bit key, put in at its sorted place (the list is sorted by
/// key; the save writes the keys set of that file, 8 bytes each, in the room SaveDataSize keeps for every entry of the
/// list: docs/dev/reference/content.md#new-flags-in-the-games-list).
fn apply_flag64(root: &mut Dict, op: &PatchOp) -> Result<(), Why> {
    if op.hash == 0 {
        return Err("its key is 0, which the game takes for no flag");
    }
    let data = root.get_mut("Data").and_then(Node::as_dict_mut).ok_or(NOT_FLAGS)?;
    let list = list_of(data, "Bool64bitKey", "the file's Bool64bitKey list is not an array")?;
    let (mut place, mut sfi) = (list.len(), None::<i32>);
    let mut prev = 0u64;
    for (i, e) in list.iter().enumerate() {
        let k = match e.get("Hash") {
            Some(Node::UInt64(k)) => *k,
            Some(Node::Int64(k)) => *k as u64,
            _ => return Err("the file's Bool64bitKey list has an entry without its 64-bit Hash"),
        };
        if i > 0 && k <= prev {
            return Err("the file's Bool64bitKey list is not sorted by key");
        }
        if k == op.hash {
            return Err("the list has a flag of that key already");
        }
        if k > op.hash && place == list.len() {
            place = i;
        }
        prev = k;
        if sfi.is_none()
            && let Some(Node::Int(f)) = e.get("SaveFileIndex")
        {
            sfi = Some(*f);
        }
    }
    let sfi = sfi.unwrap_or(0);
    let e = entry(vec![
        ("Hash", Node::UInt64(op.hash)),
        ("ResetTypeValue", Node::Int(reset_of(op.raw.as_deref()))),
        ("SaveFileIndex", Node::Int(sfi)),
    ]);
    list.insert(place, e);
    // (no offset moves: the keys are the file's data, after SaveDataOffsetPos)
    let mut meta = root.get_mut("MetaData");
    if let Ok(i) = usize::try_from(sfi) {
        grow_at(meta.as_deref_mut(), "SaveDataSize", i, 8);
    }
    grow(meta, "AllDataSaveSize", 8);
    Ok(())
}

const NOT_FLAGS: Why = "the file is not a flag list (a dictionary whose Data has the lists)";

/// An entry's 32-bit Hash (Bool64bitKey's are 64 bits, and are not looked at).
fn entry_hash(e: &Node) -> Option<u32> {
    match e.get("Hash")? {
        Node::UInt(h) => Some(*h),
        Node::Int(h) => Some(*h as u32),
        _ => None,
    }
}

/// A links op on the sound lists (`Sound/ResourceListPack/BarslistPack.*.byml.zs`): the set it changes (its key) loads
/// the archives and choice assets of the set it uses (its value) too, each of that set's lists' names it has not added
/// at its list's end. A set with no line of its own gets one (the archives of the set it uses, then, are all it
/// loads); a used set with no line has no archive to add. Either way the sound links' half, [`crate::xlink`]'s, finds
/// the archives its calls play loaded.
fn apply_sound_list(doc: &mut Document, op: &PatchOp, copied: &mut usize) -> Result<(), Why> {
    let (Some(user), Some(set)) = (op.key.as_deref(), op.value.as_ref().and_then(crate::json::Json::as_str)) else {
        return Err("a links op names a set and the set it uses");
    };
    sound_list_fallback(doc, user, set, copied).map(|_| ())
}

/// The sound lists `doc` with `user`'s set loading `set`'s archives too: each of `set`'s lists' names it has not added
/// at the end of its own list; whether that changed anything. Both sets count toward `copied` ([`COPIES`]) as they are
/// read, so an op given again and again ends too; what is copied is part of them.
fn sound_list_fallback(doc: &mut Document, user: &str, set: &str, copied: &mut usize) -> Result<bool, Why> {
    const NOT_LISTS: Why = "the file is neither the sound links nor the sound lists (a BarslistTable)";
    let table = doc.root.as_mut().and_then(|r| r.get_mut("BarslistTable")).and_then(Node::as_dict_mut);
    let table = table.ok_or(NOT_LISTS)?;
    let Some(used) = table.get(set) else { return Ok(false) };
    let own = table.get(user);
    for read in [Some(used), own].into_iter().flatten() {
        *copied += measure(read, COPIES.saturating_sub(*copied), 0).ok_or(TOO_MUCH)?.0;
    }
    let used = used.as_dict().ok_or("the set it uses is not a set of lists")?;
    let own = own.map(|o| o.as_dict().ok_or("the set is not a set of lists")).transpose()?;
    // (what the set lacks, found before any of it is copied)
    let mut lacks: Vec<(&[u8], Vec<&Node>)> = Vec::new();
    for (name, list) in used.iter() {
        let Some(names) = list.as_array() else { continue };
        // (each of its lists the other set has is a list, or the op changes nothing)
        let mine =
            own.and_then(|o| o.get(name)).map(|l| l.as_array().ok_or("the set's list is not a list")).transpose()?;
        let mut had = strings(mine);
        let new: Vec<&Node> = names.iter().filter(|n| n.as_bytes().is_some_and(|b| had.insert(b))).collect();
        if mine.is_none() || !new.is_empty() {
            lacks.push((name, new));
        }
    }
    let lacks: Vec<(Vec<u8>, Vec<Node>)> =
        lacks.into_iter().map(|(name, new)| (name.to_vec(), new.into_iter().map(cloned).collect())).collect();
    let mut changed = !lacks.is_empty();
    if table.get(user).is_none() {
        table.insert(user, Node::Dict(crate::byml::Dict::new()));
        changed = true;
    }
    let own = table.get_mut(user).and_then(Node::as_dict_mut).ok_or("the set is not a set of lists")?;
    for (name, new) in lacks {
        if own.get(&name).is_none() {
            own.insert(name.clone(), Node::Array(Vec::new()));
        }
        own.get_mut(&name).and_then(Node::as_array_mut).ok_or("the set's list is not a list")?.extend(new);
    }
    Ok(changed)
}

/// The strings of a list of a sound set, to look names up in.
fn strings(list: Option<&Vec<Node>>) -> HashSet<&[u8]> {
    list.into_iter().flatten().filter_map(Node::as_bytes).collect()
}

/// The sound lists' table of `doc` (its `BarslistTable`), `None` when it has none.
fn sound_table(doc: &Document) -> Option<&Dict> {
    doc.root.as_ref().and_then(|r| r.get("BarslistTable")).and_then(Node::as_dict)
}

/// What a links op of `set` needs the set it changes to load, as the sound lists `doc` stand when it applies: `set`'s
/// lists (`Some(None)`: `set` has no line, nothing to load, as [`apply_sound_list`] leaves it), `None` when `doc` is
/// no sound lists or `set`'s line no set of lists.
#[must_use]
pub fn sound_list_needs<'a>(doc: &'a Document, set: &str) -> Option<Option<&'a Dict>> {
    match sound_table(doc)?.get(set) {
        None => Some(None),
        Some(line) => line.as_dict().map(Some),
    }
}

/// A links op (`user`'s set given `set`'s sounds) applied to the sound lists `doc` alone ([`apply_sound_list`]):
/// whether it changed them.
pub fn apply_sound_list_op(doc: &mut Document, user: &str, set: &str) -> bool {
    sound_list_fallback(doc, user, set, &mut 0).is_ok_and(|changed| changed)
}

/// Whether the sound lists `doc` hold what a links op needs `user` to load ([`sound_list_needs`]): every name of each
/// of the needed lists in `user`'s list of the same name. Read from the lists as made, so a later patch that took the
/// names away again counts.
#[must_use]
pub fn sound_list_holds(doc: &Document, user: &str, needs: Option<&Dict>) -> bool {
    let Some(table) = sound_table(doc) else { return false };
    let Some(used) = needs else { return true };
    let own = table.get(user).and_then(Node::as_dict);
    used.iter().all(|(name, list)| {
        let mine = own.and_then(|o| o.get(name)).and_then(Node::as_array);
        let mine = strings(mine);
        list.as_array().is_none_or(|names| strings(Some(names)).is_subset(&mine))
    })
}

/// A flag an item op adds: the list it goes in, its hash, the flag it is a copy of (not copied yet: [`NewFlag::entry`]),
/// the hashes its members' values become (a struct's), and the bytes its value takes in the all-data layout past its
/// 8-byte pair (`None`: a struct, which has no pair). `file`: the save file it is kept in (an index of MetaData's lists).
struct NewFlag<'a> {
    list: &'a [u8],
    hash: u32,
    of: &'a Node,
    members: Vec<u32>,
    room: Option<u32>,
    file: Option<usize>,
}

impl NewFlag<'_> {
    /// Its entry: the copy made, under its own hash, its members naming their own copies.
    fn entry(&self) -> Node {
        let mut entry = cloned(self.of);
        let Some(d) = entry.as_dict_mut() else { return entry };
        d.set("Hash", hash_as(d.get("Hash"), self.hash));
        if self.file.is_none() {
            d.set("SaveFileIndex", Node::Int(-1));
        }
        if self.room.is_none()
            && let Some(members) = d.get_mut("DefaultValue").and_then(Node::as_array_mut)
        {
            for (m, &copy) in members.iter_mut().zip(&self.members) {
                if let Some(m) = m.as_dict_mut() {
                    m.set("Value", hash_as(m.get("Value"), copy));
                }
            }
        }
        entry
    }
}

/// Structs nested in the flag of an item an item op copies, at most ([`copy_flag`]).
const COPY_DEPTH: usize = 8;
/// Flags one item op adds, at most.
const COPY_MAX: usize = 4096;
/// Why an item op's flags are too large.
const NO_ROOM: Why = "the flags of the item it is made from do not fit in the save's layout";

/// Why an item op that may not add to what the game saves adds nothing. With flags of the session alone the pouch took the
/// item, a load took it from Link again, and its button, which the game saves by the donor's name, let him use the donor.
pub(crate) const NOT_KEPT: Why = "the bag cannot hold the item: the save would not keep it (save.flags)";
/// Why an item op's flags cannot be saved.
const NO_FILE_ROOM: Why = "the flag list does not say where that save's values start, or has no room for more there";

/// Whether MetaData's list `key` holds a number at `i` that [`grow_at`] can add `add` to. A list without one is refused: the
/// game writes a save's values from there on, and would write them over the end of its longer table.
fn can_grow_at(meta: Option<&Node>, key: &str, i: usize, add: u32) -> bool {
    match meta.and_then(|m| m.get(key)).and_then(Node::as_array).and_then(|l| l.get(i)) {
        Some(Node::Int(v)) => i32::try_from(add).is_ok_and(|a| *v >= 0 && v.checked_add(a).is_some()),
        Some(Node::UInt(v)) => v.checked_add(add).is_some(),
        _ => false,
    }
}

/// Whether MetaData's `key` holds a number [`grow`] can add `add` to (absent or another type: nothing to add to).
fn can_grow(meta: Option<&Node>, key: &str, add: u32) -> bool {
    match meta.and_then(|m| m.get(key)) {
        Some(Node::Int(v)) => i32::try_from(add).is_ok_and(|a| *v >= 0 && v.checked_add(a).is_some()),
        Some(Node::UInt(v)) => v.checked_add(add).is_some(),
        _ => true,
    }
}

/// An item op: for each struct of the list that has a member named by the donor item (`from`): a member named by the new
/// item (`name`), holding a copy of the donor's member's flag under a name of its own (`IsGet.<name>` in `IsGet`, else
/// `<name>.<struct's hash>`); a struct flag's members copied the same way. Each copy is kept in the save file its original
/// is kept in, and the layout grows by what it takes: the game writes a file's table (a hash and a value for each flag of
/// it) and its values from `SaveDataOffsetPos` on, so both that and `SaveDataSize` grow, and reads it back by the hashes,
/// passing over one it does not have. Without `saved` nothing is copied ([`NOT_KEPT`]). An item the structs name already
/// keeps what it has: the same op again adds nothing, and one that would add to its members (another donor's, or
/// one a mod's own patch left out) fails. A donor no struct names fails, unless the op is `optional` (the content
/// stage's, one an item: many of the game's items, Obj_Bomb or Obj_Dungeon_SmallKey, are in no struct, and a copy of one
/// is then as its donor is).
/// Everything is worked out first, on the list as it is: an op that fails changes nothing and copies nothing. What it
/// copies counts toward `copied` ([`COPIES`]).
fn apply_item(root: &mut Dict, op: &PatchOp, copied: &mut usize) -> Result<(), Why> {
    let o = op.raw.as_deref();
    let text = |k: &str| o.and_then(|o| o.get(k)).and_then(Value::as_str).unwrap_or("");
    let (name, from) = (text("name"), text("from"));
    let (item, donor) = (flag_hash(name.as_bytes()), flag_hash(from.as_bytes()));
    if item == 0 {
        return Err("its name's hash is 0, which the game takes for no flag");
    }
    let data = root.get("Data").and_then(Node::as_dict).ok_or(NOT_FLAGS)?;
    let structs: &[Node] = match data.get("Struct") {
        Some(l) => l.as_array().ok_or("the file's Struct list is not an array")?,
        None => &[],
    };
    let has = |ms: &[Node]| ms.iter().any(|m| entry_hash(m) == Some(item));
    let there = structs.iter().filter_map(|s| s.get("DefaultValue")?.as_array()).any(|ms| has(ms));
    let (mut made, mut members, mut named) = (Vec::new(), Vec::new(), false);
    for (i, s) in structs.iter().enumerate() {
        let (Some(st), Some(Node::Array(ms))) = (entry_hash(s), s.get("DefaultValue")) else { continue };
        let Some(m) = ms.iter().find(|m| entry_hash(m) == Some(donor)) else { continue };
        named = true;
        if has(ms) {
            continue;
        }
        if there {
            return Err("the list has the item already, with other flags: those stay");
        }
        if !super::item_saved(op) {
            return Err(NOT_KEPT);
        }
        let of = member_value(m).ok_or("a member of the item it is made from holds no flag")?;
        let own = if st == flag_hash(b"IsGet") { format!("IsGet.{name}") } else { format!("{name}.{st:08x}") };
        let copy = copy_flag(data, of, &own, &mut Vec::new(), &mut made)?;
        members.push((i, m, copy));
    }
    if !named {
        return match o.and_then(|o| o.get("optional")) {
            Some(Value::Bool(true)) => Ok(()),
            _ => Err("no struct of the flag list names the item it is made from"),
        };
    }
    let (mut pairs, mut size) = (0u32, 0u32);
    let mut files: BTreeMap<usize, (u32, u32)> = BTreeMap::new();
    for (room, file) in made.iter().filter_map(|f| Some((f.room?, f.file))) {
        pairs = pairs.checked_add(8).ok_or(NO_ROOM)?;
        size = size.checked_add(8).and_then(|s| s.checked_add(room)).ok_or(NO_ROOM)?;
        // (no more than the sums above: these cannot overflow)
        if let Some((p, s)) = file.map(|i| files.entry(i).or_default()) {
            (*p, *s) = (*p + 8, *s + 8 + room);
        }
    }
    let meta = root.get("MetaData");
    if !can_grow(meta, "AllDataSaveOffset", pairs) || !can_grow(meta, "AllDataSaveSize", size) {
        return Err(NO_ROOM);
    }
    if !files.iter().all(|(&i, &(pairs, size))| {
        can_grow_at(meta, "SaveDataOffsetPos", i, pairs) && can_grow_at(meta, "SaveDataSize", i, size)
    }) {
        return Err(NO_FILE_ROOM);
    }
    // (last of what may fail: an op the save has no room for is not even measured)
    let mut bytes = *copied;
    for n in made.iter().map(|f| f.of).chain(members.iter().map(|&(_, m, _)| m)) {
        count_copy(n, &mut bytes)?;
    }
    // (from here nothing fails: each list and each struct is one just read)
    *copied = bytes;
    let made: Vec<(Vec<u8>, Node)> = made.iter().map(|f| (f.list.to_vec(), f.entry())).collect();
    let member = |(i, m, copy): (usize, &Node, u32)| {
        let mut m = cloned(m);
        if let Some(d) = m.as_dict_mut() {
            d.set("Hash", hash_as(d.get("Hash"), item));
            d.set("Value", hash_as(d.get("Value"), copy));
        }
        (i, m)
    };
    let members: Vec<(usize, Node)> = members.into_iter().map(member).collect();
    let data = root.get_mut("Data").and_then(Node::as_dict_mut).ok_or(NOT_FLAGS)?;
    if let Some(structs) = data.get_mut("Struct").and_then(Node::as_array_mut) {
        for (i, m) in members {
            if let Some(ms) = structs[i].get_mut("DefaultValue").and_then(Node::as_array_mut) {
                ms.push(m);
            }
        }
    }
    for (list, entry) in made {
        if let Some(list) = data.get_mut(&list).and_then(Node::as_array_mut) {
            list.push(entry);
        }
    }
    let mut meta = root.get_mut("MetaData");
    for (i, (pairs, size)) in files {
        grow_at(meta.as_deref_mut(), "SaveDataOffsetPos", i, pairs);
        grow_at(meta.as_deref_mut(), "SaveDataSize", i, size);
    }
    grow(meta.as_deref_mut(), "AllDataSaveOffset", pairs);
    grow(meta, "AllDataSaveSize", size);
    Ok(())
}

/// A hash as the node it takes the place of holds one: an int or, as the game's file has them, a uint.
fn hash_as(old: Option<&Node>, v: u32) -> Node {
    match old {
        Some(Node::Int(_)) => Node::Int(v as i32),
        _ => Node::UInt(v),
    }
}

/// A member's flag (its Value's hash).
fn member_value(m: &Node) -> Option<u32> {
    match m.get("Value")? {
        Node::UInt(h) => Some(*h),
        Node::Int(h) => Some(*h as u32),
        _ => None,
    }
}

/// The bytes a flag's value takes in the all-data layout past its 8-byte pair, by its list: none for one the pair holds;
/// a text its list's length; an array its count, then its values. As the game's own MetaData adds up (1.1.1: the sum
/// over its lists is each of its files' SaveDataSize and AllDataSaveSize to the byte). A struct has no pair
/// (`Ok(None)`: only its members' flags take room). `Err` for a list no struct of the game's names a flag of.
fn value_room(list: &[u8], e: &Node) -> Result<Option<u32>, Why> {
    let int = |k: &str| match e.get(k) {
        Some(Node::Int(v)) => u32::try_from(*v).ok(),
        Some(Node::UInt(v)) => Some(*v),
        _ => None,
    };
    let array = |of: u32| int("TotalSize").and_then(|n| n.checked_mul(of)?.checked_add(4));
    let binary = || int("DefaultValue").and_then(|n| n.checked_add(4));
    let room = match list {
        b"Struct" => return Ok(None),
        b"Bool" | b"Int" | b"UInt" | b"Float" | b"Enum" => Some(0),
        b"Int64" | b"UInt64" => Some(8),
        b"Vector3" => Some(12),
        b"String16" => Some(16),
        b"String32" | b"WString16" => Some(32),
        b"String64" => Some(FLAG_TEXT as u32),
        b"Binary" => binary(),
        // (a bit each, in whole 32-bit words)
        b"BoolArray" => int("TotalSize").and_then(|n| n.div_ceil(32).checked_mul(4)?.checked_add(4)),
        b"IntArray" | b"UIntArray" | b"FloatArray" | b"EnumArray" => array(4),
        b"Int64Array" | b"UInt64Array" => array(8),
        b"WString16Array" => array(32),
        b"String64Array" => array(FLAG_TEXT as u32),
        b"BinaryArray" => int("ArraySize").zip(binary()).and_then(|(n, each)| n.checked_mul(each)?.checked_add(4)),
        _ => return Err("a member of the item it is made from holds a flag of a kind that is not copied"),
    };
    room.map(Some).ok_or("a flag of the item it is made from does not say its size")
}

/// A copy of `n`, whose bytes are counted already ([`count_copy`]); a test reads how many were copied.
fn cloned(n: &Node) -> Node {
    #[cfg(test)]
    tests::CLONED.with(|c| c.set(c.get() + measure(n, usize::MAX, 0).map_or(0, |(bytes, _)| bytes)));
    n.clone()
}

/// `n`'s bytes added to the `copied` ones before it is copied, when they fit what is left of [`COPIES`].
fn count_copy(n: &Node, copied: &mut usize) -> Result<(), Why> {
    *copied += measure(n, COPIES.saturating_sub(*copied), 0).ok_or(TOO_BIG)?.0;
    Ok(())
}

/// A copy to make of the flag `of` names, under `name` (its hash), kept in the save file that one is, put with the flags
/// of this op (`made`), after those its members hold when it is a struct (each copied under `<name>.<member's hash>`);
/// its hash. Nothing is copied here. `Err`, for the whole op: a flag the list does not have, a name whose hash a flag
/// there has already (another's: it may be saved, and is never shared), a struct with no list of members, one its own
/// members hold (`path`: the structs above it), or more than [`COPY_DEPTH`] structs deep or [`COPY_MAX`] flags.
fn copy_flag<'a>(
    data: &'a Dict,
    of: u32,
    name: &str,
    path: &mut Vec<u32>,
    made: &mut Vec<NewFlag<'a>>,
) -> Result<u32, Why> {
    if path.contains(&of) {
        return Err("a struct flag's members hold the struct itself (a loop): it cannot be copied");
    }
    if path.len() >= COPY_DEPTH {
        return Err("a struct flag's members nest too deep to be copied");
    }
    if made.len() >= COPY_MAX {
        return Err("a struct flag holds too many flags to be copied");
    }
    let find = |hash: u32| {
        data.iter().find_map(|(k, l)| Some((k, l.as_array()?.iter().find(|e| entry_hash(e) == Some(hash))?)))
    };
    let (list, old) = find(of).ok_or("a member of the item it is made from holds a flag the list does not have")?;
    let hash = flag_hash(name.as_bytes());
    if hash == 0 {
        return Err("its name's hash is 0, which the game takes for no flag");
    }
    let there = find(hash).map(|(k, _)| k).or_else(|| made.iter().find(|f| f.hash == hash).map(|f| f.list));
    if let Some(there) = there {
        return Err(if there == list {
            "the list has a flag of that name's hash already"
        } else {
            "the list has a flag of another kind of that name's hash"
        });
    }
    let room = value_room(list, old)?;
    let file = match old.get("SaveFileIndex") {
        Some(Node::Int(f)) if room.is_some() => usize::try_from(*f).ok(),
        _ => None,
    };
    let mut members = Vec::new();
    if room.is_none() {
        let held = old.get("DefaultValue").and_then(Node::as_array);
        path.push(of);
        for m in held.ok_or("a struct flag of the item it is made from has no list of members")? {
            let (Some(mh), Some(v)) = (entry_hash(m), member_value(m)) else {
                return Err("a member of a struct flag holds no flag");
            };
            members.push(copy_flag(data, v, &format!("{name}.{mh:08x}"), path, made)?);
        }
        path.pop();
    }
    made.push(NewFlag { list, hash, of: old, members, room, file });
    Ok(hash)
}

fn apply_flag(doc: &mut Document, op: &PatchOp, copied: &mut usize) -> Result<(), Why> {
    let root = doc.root.as_mut().and_then(Node::as_dict_mut).ok_or(NOT_FLAGS)?;
    if root.get("Data").and_then(Node::as_dict).is_none() {
        return Err(NOT_FLAGS);
    }
    // (an op with no kind of flag is an item op: patch::parse)
    let Some(flag) = op.flag else { return apply_item(root, op, copied) };
    if flag == FlagKind::Bool64 {
        return apply_flag64(root, op);
    }
    if op.hash == 0 {
        return Err("its name's hash is 0, which the game takes for no flag");
    }
    let data = root.get_mut("Data").and_then(Node::as_dict_mut).ok_or(NOT_FLAGS)?;
    // (every list's: the game looks an unknown hash of a save up in the next list too)
    for (name, list) in data.iter() {
        let Node::Array(entries) = list else { continue };
        if entries.iter().any(|e| entry_hash(e) == Some(op.hash as u32)) {
            return Err(if name == flag.list().as_bytes() {
                "the list has a flag of that name's hash already"
            } else {
                "the list has a flag of another kind of that name's hash"
            });
        }
    }
    let list = list_of(data, flag.list(), "the file's list of that kind is not an array")?;
    let o = op.raw.as_deref();
    let dflt = o.and_then(|o| o.get("default"));
    let mut fields: Vec<(&str, Node)> = Vec::new();
    let def = match flag {
        FlagKind::Bool => Node::Bool(matches!(dflt, Some(Value::Bool(true)))),
        FlagKind::Int | FlagKind::UInt | FlagKind::Float | FlagKind::String => {
            let ty = match flag {
                FlagKind::Int => kind::INT,
                FlagKind::UInt => kind::UINT,
                FlagKind::Float => kind::FLOAT,
                _ => kind::STRING,
            };
            match dflt {
                Some(d) => convert(d, ty)?,
                None => Node::empty(ty).ok_or(WRONG)?,
            }
        }
        FlagKind::Enum | FlagKind::Bool64 => {
            // (RawValues the names, Values their hashes as uint64s, DefaultValue the default's hash as a uint)
            let names: Vec<&str> = match o.and_then(|o| o.get("values")) {
                Some(Value::Arr(v)) => v.iter().filter_map(Value::as_str).collect(),
                _ => Vec::new(),
            };
            let d = dflt.and_then(Value::as_str).or_else(|| names.first().copied()).ok_or(WRONG)?;
            fields.push(("RawValues", Node::Array(names.iter().map(|n| Node::string(n)).collect())));
            fields.push((
                "Values",
                Node::Array(names.iter().map(|n| Node::UInt64(u64::from(flag_hash(n.as_bytes())))).collect()),
            ));
            Node::UInt(flag_hash(d.as_bytes()))
        }
    };
    fields.push(("DefaultValue", def));
    fields.push(("Hash", Node::UInt(op.hash as u32)));
    fields.push(("ResetTypeValue", Node::Int(reset_of(o))));
    fields.push(("SaveFileIndex", Node::Int(-1)));
    list.push(entry(fields));
    // (MetaData: every entry of these kinds has an 8-byte pair in the all-data layout, a string its 64 bytes beside it)
    let mut meta = root.get_mut("MetaData");
    grow(meta.as_deref_mut(), "AllDataSaveOffset", 8);
    grow(meta, "AllDataSaveSize", if flag == FlagKind::String { 8 + FLAG_TEXT as u32 } else { 8 });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::byml::HashMap;

    fn hash32(entries: Vec<(u64, Node)>) -> Node {
        Node::Hash32(HashMap::from_entries(entries).unwrap())
    }

    fn doc(root: Node) -> Document {
        Document { big_endian: false, version: 7, root: Some(root) }
    }
    fn dict(fields: Vec<(&str, Node)>) -> Node {
        entry(fields)
    }
    fn run(d: &mut Document, patch: &str) -> Applied {
        let p = Patch::parse(patch.as_bytes()).unwrap();
        apply(d, &[PatchUse { patch: &p, layer: 1 }])
    }
    const NOT_A_NUMBER_WHY: &str = "the value there is not a number ($add, $mul and $atLeast change numbers)";
    fn whys(a: &Applied) -> Vec<&str> {
        a.failures.iter().map(|f| f.why.as_str()).collect()
    }

    #[test]
    fn copies_of_a_file_into_itself_are_bounded_in_all_and_in_depth() {
        let mut d = doc(dict(vec![("A", Node::Array(vec![Node::Int(1), Node::Int(2)]))]));
        // (each copy doubles the list it copies into itself: the ones past the bound are refused, none is made)
        let ops: Vec<String> = (0..40).map(|_| r#"{"op": "add", "path": "A/-", "from": "A"}"#.to_owned()).collect();
        let a = run(&mut d, &format!(r#"{{"target": "t", "ops": [{}]}}"#, ops.join(",")));
        assert!(a.applied > 0 && !a.failures.is_empty(), "{} applied, {} failed", a.applied, a.failures.len());
        assert!(whys(&a).iter().all(|w| w.starts_with("the copies of the file are more bytes")), "{:?}", whys(&a));
        let (bytes, _) = measure(d.root.as_ref().unwrap(), usize::MAX, 0).unwrap();
        assert!(bytes < 3 * COPIES, "the document stays within the bound: {bytes} bytes");
        // (a long string copied many times, each copy a few nodes: its bytes count, across the patches of the file)
        let long = "x".repeat(1 << 20);
        let mut d = doc(dict(vec![("S", Node::string(&long)), ("B", Node::Array(vec![]))]));
        let ops: Vec<String> = (0..50).map(|_| r#"{"op": "add", "path": "B/-", "from": "S"}"#.to_owned()).collect();
        let patch = Patch::parse(format!(r#"{{"target": "t", "ops": [{}]}}"#, ops.join(",")).as_bytes()).unwrap();
        let a = apply(&mut d, &[PatchUse { patch: &patch, layer: 1 }, PatchUse { patch: &patch, layer: 2 }]);
        assert!(a.applied < 64 && a.applied > 32, "{} copies of 1 MiB made", a.applied);
        assert!(whys(&a).iter().all(|w| w.starts_with("the copies of the file are more bytes")), "{:?}", whys(&a));
        // (a copy that would go deeper than a patch's containers may is refused)
        let mut deep = Node::Int(0);
        for _ in 0..crate::patch::DEPTH - 1 {
            deep = Node::Array(vec![deep]);
        }
        let mut d = doc(dict(vec![("A", deep), ("B", Node::Array(vec![]))]));
        let a = run(&mut d, r#"{"target": "t", "ops": [{"op": "add", "path": "B/-", "from": "A"}]}"#);
        assert_eq!(a.applied, 0);
        assert!(whys(&a)[0].contains("deeper"), "{:?}", whys(&a));
    }

    /// `-` in a path is an array's last item: the ops after an add at `-` reach what it put there, whatever the
    /// array held before (another patch's items, fewer than planned).
    #[test]
    fn a_dash_in_a_path_is_the_arrays_last_item() {
        for before in [vec![], vec![Node::Int(1)], vec![Node::Int(1), Node::Int(2), Node::Int(3)]] {
            let n = before.len();
            let mut d = doc(dict(vec![("L", Node::Array(before))]));
            let a = run(
                &mut d,
                r#"{"target": "t", "ops": [{"op": "add", "path": "L/-", "value": {"A": 1}},
                  {"op": "add", "path": "L/-/B", "value": 2}, {"op": "set", "path": "L/-/A", "value": 5}]}"#,
            );
            assert!(a.failures.is_empty(), "{:?}", whys(&a));
            let l = d.root.as_ref().unwrap().get("L").unwrap().as_array().unwrap();
            assert_eq!(l.len(), n + 1);
            assert_eq!(l[n], dict(vec![("A", Node::Int(5)), ("B", Node::Int(2))]));
        }
        // (in an empty array `-` names no item: only an add's last part)
        let mut d = doc(dict(vec![("L", Node::Array(vec![]))]));
        let a = run(&mut d, r#"{"target": "t", "ops": [{"op": "set", "path": "L/-/A", "value": 1}]}"#);
        assert_eq!(a.applied, 0);
    }

    #[test]
    fn a_keys_add_that_copies_sets_inside_the_copy() {
        // (a table of entries by name, each a dictionary of places: what a new entry made from an old one looks like)
        let place = |x: f32, id: u64| {
            dict(vec![
                ("Trans", Node::Array(vec![Node::Float(x), Node::Float(2.0), Node::Float(3.0)])),
                ("Id", Node::UInt64(id)),
            ])
        };
        let mut d = doc(dict(vec![
            ("Old", dict(vec![("", place(1.0, 11)), ("Gate", place(4.0, 12))])),
            ("List", Node::Array(vec![place(7.0, 21), Node::UInt(8)])),
        ]));
        let a = run(
            &mut d,
            r#"{"target": "t.byml", "ops": [
              {"op": "add", "path": "New", "from": "Old", "set": {"Gate/Trans/1": 20, "Gate/Trans/0": {"$add": 1},
                                                                 "Extra": 1.5}},
              {"op": "add", "path": "List/-", "from": "List/0", "set": {"Id": 22}},
              {"op": "add", "path": "Odd", "from": "List/1", "set": {"A": 1}}]}"#,
        );
        assert_eq!(a.applied, 2);
        assert_eq!(whys(&a), ["its \"from\" is not a container, so \"set\" has nothing to set inside"]);
        let r = d.root.as_ref().unwrap();
        let new = r.get("New").unwrap();
        let gate = new.get("Gate").unwrap();
        // (the copy keeps every type it has: a whole number set on a float is a float, a uint64 stays one)
        assert_eq!(gate.get("Trans"), Some(&Node::Array(vec![Node::Float(5.0), Node::Float(20.0), Node::Float(3.0)])));
        assert_eq!(gate.get("Id"), Some(&Node::UInt64(12)));
        assert_eq!(new.get("").unwrap().get("Id"), Some(&Node::UInt64(11)));
        assert_eq!(new.get("Extra"), Some(&Node::Float(1.5)), "a path the copy lacks is added");
        // (the node copied is left as it was; a copy appended to a list is changed where its index is not yet known)
        assert_eq!(r.get("Old").unwrap().get("Gate"), Some(&place(4.0, 12)));
        assert_eq!(r.get("List"), Some(&Node::Array(vec![place(7.0, 21), Node::UInt(8), place(7.0, 22)])));
        assert!(r.get("Odd").is_none());
    }

    /// A copy's `set` at a path ending in `-` appends to a list that has items, as an add there does, rather than
    /// replacing its last item; a path through `-` reaches what is last at that point.
    #[test]
    fn a_copys_set_at_a_dash_appends() {
        let list = |items: &[i32]| Node::Array(items.iter().map(|&i| Node::Int(i)).collect());
        let mut d = doc(dict(vec![("A", dict(vec![("L", list(&[1, 2]))]))]));
        let a = run(
            &mut d,
            r#"{"target": "t", "ops": [{"op": "add", "path": "B", "from": "A", "set": {"L/-": 3}},
              {"op": "add", "path": "C", "from": "A", "set": {"L/-": {"X": 1}, "L/-/Y": 2}}]}"#,
        );
        assert!(a.failures.is_empty(), "{:?}", whys(&a));
        let r = d.root.as_ref().unwrap();
        assert_eq!(r.get("B").unwrap().get("L"), Some(&list(&[1, 2, 3])));
        let c = r.get("C").unwrap().get("L").unwrap().as_array().unwrap();
        assert_eq!(c[..2], [Node::Int(1), Node::Int(2)]);
        assert_eq!(c[2], dict(vec![("X", Node::Int(1)), ("Y", Node::Int(2))]));
        assert_eq!(r.get("A").unwrap().get("L"), Some(&list(&[1, 2])));

        // (the same in a copied row)
        let mut d = doc(Node::Array(vec![dict(vec![("__RowId", Node::string("a")), ("Entries", list(&[5]))])]));
        let a = run(
            &mut d,
            r#"{"target": "t", "rows": [{"op": "add", "key": "b", "from": "a", "set": {"Entries/-": 6}}]}"#,
        );
        assert!(a.failures.is_empty(), "{:?}", whys(&a));
        let rows = d.root.as_ref().unwrap().as_array().unwrap();
        assert_eq!(rows[1].get("Entries"), Some(&list(&[5, 6])));
    }

    #[test]
    fn a_copys_set_of_a_key_named_dash_sets_it() {
        // (in a dictionary `-` is a key: set as it is, while a list's `-` still appends)
        let mut d = doc(dict(vec![("A", dict(vec![("-", Node::Int(1)), ("L", Node::Array(vec![Node::Int(1)]))]))]));
        let a = run(
            &mut d,
            r#"{"target": "t", "ops": [{"op": "add", "path": "B", "from": "A", "set": {"-": 2, "L/-": 3}}]}"#,
        );
        assert!(a.failures.is_empty(), "{:?}", whys(&a));
        let b = d.root.as_ref().unwrap().get("B").unwrap();
        assert_eq!(b.get("-"), Some(&Node::Int(2)));
        assert_eq!(b.get("L"), Some(&Node::Array(vec![Node::Int(1), Node::Int(3)])));

        // (the same in a copied row)
        let mut d = doc(Node::Array(vec![dict(vec![("__RowId", Node::string("a")), ("-", Node::Int(1))])]));
        let a = run(&mut d, r#"{"target": "t", "rows": [{"op": "add", "key": "b", "from": "a", "set": {"-": 2}}]}"#);
        assert!(a.failures.is_empty(), "{:?}", whys(&a));
        assert_eq!(d.root.as_ref().unwrap().as_array().unwrap()[1].get("-"), Some(&Node::Int(2)));
    }

    #[test]
    fn a_copied_row_edited_too_deep_is_not_put_in() {
        // (a row whose deepest container, an empty array, is as deep as a row's may be: under the table's root array,
        // the row's dictionary and DEPTH - 1 arrays)
        let mut deep = Node::Array(vec![]);
        for _ in 0..crate::patch::DEPTH - 2 {
            deep = Node::Array(vec![deep]);
        }
        let inner = vec!["0"; crate::patch::DEPTH - 2].join("/");
        let mut d =
            doc(Node::Array(vec![dict(vec![("__RowId", Node::string("a")), ("Deep", deep), ("Life", Node::Int(1))])]));
        assert!(d.write().is_ok(), "the table as it is fits");
        let a = run(
            &mut d,
            &format!(
                r#"{{"target": "t", "rows": [
                  {{"op": "add", "key": "b", "from": "a", "set": {{"Deep/{inner}/-": []}}}},
                  {{"op": "add", "key": "c", "from": "a", "set": {{"Life": 2}}}},
                  {{"op": "set", "key": "a", "path": "Life", "value": 3}}]}}"#
            ),
        );
        assert_eq!(a.applied, 2, "{:?}", whys(&a));
        assert!(whys(&a)[0].contains("deeper"), "{:?}", whys(&a));
        let rows = d.root.as_ref().unwrap().as_array().unwrap();
        assert_eq!(rows.len(), 2, "the row too deep is not put in");
        assert_eq!(rows[0].get("Life"), Some(&Node::Int(3)));
        assert_eq!(rows[1].get("Life"), Some(&Node::Int(2)));
        // (the table is still written with the ops that applied)
        assert!(d.write().is_ok());
    }

    #[test]
    fn a_copy_whose_edit_fails_or_goes_too_deep_is_not_put_in() {
        let trans = || Node::Array(vec![Node::Float(1.0), Node::Float(2.0), Node::Float(3.0)]);
        // (the deepest container an empty array at depth 63 of what is copied: the copy fits at "B", one level down,
        // until an edit puts a container inside it)
        let mut deep = Node::Array(vec![]);
        for _ in 0..crate::patch::DEPTH - 1 {
            deep = Node::Array(vec![deep]);
        }
        let inner = vec!["0"; crate::patch::DEPTH - 1].join("/");
        let mut d = doc(dict(vec![("A", dict(vec![("Trans", trans())])), ("Deep", deep), ("C", Node::Int(1))]));
        let a = run(
            &mut d,
            &format!(
                r#"{{"target": "t", "ops": [
                  {{"op": "add", "path": "Bad", "from": "A", "set": {{"Trans/1": "two"}}}},
                  {{"op": "add", "path": "Scalar", "from": "C", "set": {{}}}},
                  {{"op": "add", "path": "B", "from": "Deep", "set": {{"{inner}/-": []}}}},
                  {{"op": "add", "path": "Fits", "from": "Deep"}},
                  {{"op": "set", "path": "C", "value": 2}}]}}"#
            ),
        );
        assert_eq!(a.applied, 2, "{:?}", whys(&a));
        let w = whys(&a);
        assert_eq!(w.len(), 3);
        assert!(!w[0].is_empty(), "a string set into a float array fails rather than being inserted");
        assert_eq!(w[1], "its \"from\" is not a container, so \"set\" has nothing to set inside");
        assert!(w[2].contains("deeper"), "{w:?}");
        let r = d.root.as_ref().unwrap();
        // (no copy was put in where its edit failed, and the node it copies is as it was)
        assert!(r.get("Bad").is_none() && r.get("Scalar").is_none() && r.get("B").is_none());
        assert_eq!(r.get("A").unwrap().get("Trans"), Some(&trans()));
        assert_eq!(r.get("C"), Some(&Node::Int(2)));
        // (the file is still written with the ops that applied)
        assert!(d.write().is_ok());
    }

    #[test]
    fn an_add_goes_inside_a_row() {
        let row = |id: &str, list: &[i32]| {
            let mut d = Dict::new();
            d.insert(b"__RowId".as_slice(), Node::string(id));
            d.insert(b"List".as_slice(), Node::Array(list.iter().map(|&i| Node::Int(i)).collect()));
            Node::Dict(d)
        };
        let table = Node::Array(vec![row("Obj_A", &[1]), row("Obj_B", &[2])]);
        let mut d = Document { big_endian: false, version: 7, root: Some(table) };
        let a = run(
            &mut d,
            r#"{"target": "t", "rows": [
              {"op": "add", "key": "Obj_B", "path": "List/0", "value": 7},
              {"op": "add", "key": "Obj_B", "path": "List/-", "value": 9},
              {"op": "add", "key": "Obj_C", "from": "Obj_B"},
              {"op": "add", "key": "Obj_C", "path": "List/1", "value": 8},
              {"op": "add", "key": "Obj_C", "path": "Life", "value": 3},
              {"op": "add", "key": "Obj_C", "path": "Life", "value": 4},
              {"op": "add", "key": "Obj_Q", "path": "List/-", "value": 1},
              {"op": "add", "key": "Obj_B", "path": "__RowId", "value": "x"},
              {"op": "add", "key": "Obj_N", "value": {"__RowId": "Obj_N"}},
              {"op": "add", "key": "Obj_N", "path": "List/-", "value": 5},
              {"op": "add", "key": "Obj_N", "path": "List/0", "value": 4},
              {"op": "add", "key": "Obj_N", "path": "Gone/1", "value": 1}]}"#,
        );
        assert_eq!((a.applied, a.failures.len()), (8, 4), "{a:?}");
        // (a list the row has not is made by an add at its start or end, not at another place)
        let rows = d.root.as_ref().and_then(Node::as_array).unwrap();
        let n = rows.iter().find(|r| r.get("__RowId").and_then(Node::text) == Some("Obj_N")).unwrap();
        assert_eq!(*n.get("List").and_then(Node::as_array).unwrap(), [Node::Int(4), Node::Int(5)]);
        assert_eq!(n.get("Gone"), None);
        let list = |d: &Document, i: usize| -> Vec<Node> {
            let rows = d.root.as_ref().and_then(Node::as_array).unwrap();
            rows[i].get("List").and_then(Node::as_array).unwrap().to_vec()
        };
        assert_eq!(list(&d, 0), [Node::Int(1)]);
        assert_eq!(list(&d, 1), [Node::Int(7), Node::Int(2), Node::Int(9)]);
        assert_eq!(list(&d, 2), [Node::Int(7), Node::Int(8), Node::Int(2), Node::Int(9)]);
        assert_eq!(d.root.as_ref().and_then(Node::as_array).unwrap()[2].get("Life"), Some(&Node::Int(3)));
    }

    /// Two mods that add the same key: the same value is as both ask, another is refused.
    #[test]
    fn a_key_added_again_with_its_value_is_no_failure() {
        let mut d = doc(dict(vec![("Life", Node::Int(3))]));
        let two =
            |v: &str| format!(r#"{{"target": "t.bgyml", "ops": [{{"op": "add", "path": "Scene", "value": "{v}"}}]}}"#);
        assert!(run(&mut d, &two("Mine")).failures.is_empty());
        assert!(run(&mut d, &two("Mine")).failures.is_empty(), "there as asked");
        assert_eq!(whys(&run(&mut d, &two("Other"))), ["its key is in the document already (set changes it)"]);
        assert_eq!(d.root.as_ref().unwrap().get("Scene").and_then(Node::text), Some("Mine"));
        let life = r#"{"target": "t.bgyml", "ops": [{"op": "add", "path": "Life", "value": 3, "type": "uint"}]}"#;
        assert_eq!(run(&mut d, life).failures.len(), 1, "3 of another type is not the value there");
        // (a copy to a key that is there, null or not, is refused as before)
        let mut d = doc(dict(vec![("From", Node::Int(3)), ("Empty", Node::Null)]));
        for op in [r#""from": "From""#, r#""value": null"#] {
            let a =
                run(&mut d, &format!(r#"{{"target": "t.bgyml", "ops": [{{"op": "add", "path": "Empty", {op}}}]}}"#));
            assert_eq!(whys(&a), ["its key is in the document already (set changes it)"], "{op}");
        }
        assert_eq!(d.root.as_ref().unwrap().get("Empty"), Some(&Node::Null));
    }

    #[test]
    fn keys_set_add_remove() {
        let mut d = doc(dict(vec![
            ("Life", Node::Int(3)),
            ("Speed", Node::Float(1.0)),
            ("Drops", Node::Array(vec![Node::Int(1)])),
            ("Unused", Node::Null),
            ("Map", hash32(vec![(5, Node::Int(0))])),
        ]));
        let a = run(
            &mut d,
            r#"{"target": "t.bgyml", "ops": [
              {"op": "set", "path": "Life", "value": 12},
              {"op": "set", "path": "Speed", "value": 2},
              {"op": "add", "path": "Drops/-", "value": {"Name": "Rupee", "Count": 1}},
              {"op": "add", "path": "Drops/0", "value": 1.5},
              {"op": "remove", "path": "Unused"},
              {"op": "add", "path": "Map/0x7", "value": 9},
              {"op": "add", "path": "Big", "value": 5000000000},
              {"op": "set", "path": "Life", "value": 1, "type": "uint"},
              {"op": "set", "path": "Nope", "value": 1},
              {"op": "add", "path": "Life", "value": 1},
              {"op": "set", "path": "Life/x", "value": 1},
              {"op": "set", "path": "Speed", "value": "fast"},
              {"op": "add", "path": "Map/5", "value": 1}]}"#,
        );
        assert_eq!(a.applied, 8);
        assert_eq!(
            whys(&a),
            [
                "its path is not in the document (add makes a new key)",
                "its key is in the document already (set changes it)",
                "its path goes through a value that is not a container",
                "the value is not of the node's type (or the one \"type\" names)",
                "its key is in the document already (set changes it)",
            ]
        );
        assert_eq!(a.failures[0].op, 8);
        let r = d.root.as_ref().unwrap();
        assert_eq!(r.get("Life"), Some(&Node::UInt(1)));
        assert_eq!(r.get("Speed"), Some(&Node::Float(2.0)), "a scalar keeps its type");
        let drops = r.get("Drops").unwrap().as_array().unwrap();
        assert_eq!(drops[0], Node::Float(1.5));
        assert_eq!(drops[2].get("Count"), Some(&Node::Int(1)));
        assert!(r.get("Unused").is_none());
        assert_eq!(r.get("Map").unwrap().as_hash_map().unwrap().get(7), Some(&Node::Int(9)));
        assert_eq!(r.get("Big"), Some(&Node::Int64(5_000_000_000)));
    }

    #[test]
    fn numbers_fit_or_fail() {
        let mut d = doc(dict(vec![("I", Node::Int(0)), ("U", Node::UInt(0)), ("F", Node::Float(0.0))]));
        let a = run(
            &mut d,
            r#"{"target": "t", "ops": [
              {"op": "set", "path": "I", "value": 2147483648},
              {"op": "set", "path": "U", "value": -1},
              {"op": "set", "path": "F", "value": 1e300},
              {"op": "set", "path": "I", "value": 12.0},
              {"op": "set", "path": "U", "value": 1.5}]}"#,
        );
        assert_eq!(
            whys(&a),
            [
                "the number does not fit the value's type",
                "the number does not fit the value's type",
                "the number does not fit a float",
                "the number does not fit the value's type",
            ]
        );
        assert_eq!(d.root.unwrap().get("I"), Some(&Node::Int(12)));
        // (the float's ends, as C's %.9g writes them and in full, fit; a number past them does not)
        for (text, want) in
            [("3.40282347e+38", Some(f32::MAX)), ("-3.4028234663852886e38", Some(f32::MIN)), ("3.5e38", None)]
        {
            let mut d = doc(dict(vec![("F", Node::Float(0.0))]));
            let ops = format!(r#"{{"target": "t", "ops": [{{"op": "set", "path": "F", "value": {text}}}]}}"#);
            let a = run(&mut d, &ops);
            match want {
                Some(f) => assert_eq!(d.root.unwrap().get("F"), Some(&Node::Float(f)), "{text}"),
                None => assert_eq!(whys(&a), ["the number does not fit a float"], "{text}"),
            }
        }
    }

    #[test]
    fn rows_add_copy_set_remove() {
        let row = |k: &str, life: i32| {
            dict(vec![("__RowId", Node::string(k)), ("ActorName", Node::string(k)), ("Life", Node::Int(life))])
        };
        let mut d = doc(Node::Array(vec![row("Obj_A", 1), row("Obj_C", 3), row("Obj_D", 4)]));
        let a = run(
            &mut d,
            r#"{"target": "RSDB/X.rstbl.byml", "rows": [
              {"op": "add", "key": "Obj_B", "from": "Obj_A", "set": {"Life": 9, "Extra": 1.5}},
              {"op": "set", "key": "Obj_C", "path": "Life", "value": 30},
              {"op": "remove", "key": "Obj_D"},
              {"op": "add", "key": "Obj_Z", "value": {"Life": 26}},
              {"op": "add", "key": "Obj_A", "value": {}},
              {"op": "set", "key": "Obj_C", "path": "__RowId", "value": "x"},
              {"op": "add", "key": "Obj_Q", "from": "Obj_None"}]}"#,
        );
        assert_eq!(a.applied, 4);
        assert_eq!(
            whys(&a),
            [
                "the table has a row of that key already (set changes it)",
                "a row's key is not set (add a row of the new key)",
                "the table has no row of the key it copies",
            ]
        );
        let t = d.root.unwrap();
        let t = t.as_array().unwrap();
        let keys: Vec<_> = t.iter().map(|r| r.get("__RowId").unwrap().text().unwrap().to_owned()).collect();
        assert_eq!(keys, ["Obj_A", "Obj_B", "Obj_C", "Obj_Z"]);
        assert_eq!(t[1].get("ActorName"), Some(&Node::string("Obj_B")));
        assert_eq!(t[1].get("Life"), Some(&Node::Int(9)));
        assert_eq!(t[1].get("Extra"), Some(&Node::Float(1.5)));
        assert_eq!(t[2].get("Life"), Some(&Node::Int(30)));
    }

    #[test]
    fn placements_add_set_remove() {
        let actor = dict(vec![
            ("Gyaml", Node::string("Obj_A")),
            ("Hash", Node::UInt64(0x11)),
            ("Links", Node::Array(vec![Node::Int(1)])),
            ("Rotate", Node::Array(vec![Node::Float(0.0); 3])),
        ]);
        let mut d = doc(dict(vec![("Actors", Node::Array(vec![actor]))]));
        let a = run(
            &mut d,
            r#"{"target": "Banc/m.bcett.byml", "placements": [
              {"op": "add", "hash": "0x22", "value": {"Gyaml": "Obj_B", "Translate": [1, 2.5, 3], "SRTHash": 7}},
              {"op": "add", "hash": "0x23", "value": {"Gyaml": "Obj_C", "Translate": [0, 0, 0], "SRTHash": 3000000000}},
              {"op": "set", "hash": "0x11", "path": "Rotate", "value": [0, 1, 0]},
              {"op": "set", "hash": "0x11", "path": "Links", "value": [2]},
              {"op": "add", "hash": "0x11", "value": {}},
              {"op": "set", "hash": "0x11", "path": "Hash", "value": 1},
              {"op": "remove", "hash": "0x33"}]}"#,
        );
        assert_eq!(a.applied, 4);
        assert_eq!(
            whys(&a),
            [
                "the file has a placement of that hash already",
                "a placement's hash is not set (add one of the new hash)",
                "the file has no placement of that hash",
            ]
        );
        let big = &d.root.as_ref().unwrap().get("Actors").unwrap().as_array().unwrap()[2];
        assert_eq!(big.get("SRTHash"), Some(&Node::UInt(3_000_000_000)), "a hash past 2^31 is a uint too");
        let r = d.root.unwrap();
        let actors = r.get("Actors").unwrap().as_array().unwrap();
        let first = &actors[0];
        assert_eq!(first.get("Rotate").unwrap().as_array().unwrap()[1], Node::Float(1.0));
        assert_eq!(first.get("Links").unwrap().as_array().unwrap()[0], Node::Int(2), "only TRS arrays are floats");
        let new = &actors[1];
        assert_eq!(new.get("Hash"), Some(&Node::UInt64(0x22)));
        assert_eq!(new.get("SRTHash"), Some(&Node::UInt(7)));
        assert_eq!(new.get("Translate").unwrap().as_array().unwrap()[0], Node::Float(1.0));
        assert_eq!(new.get("Phive").unwrap().get("Placement").unwrap().get("ID"), Some(&Node::UInt64(0x22)));
    }

    #[test]
    fn a_placements_missing_scale_or_rotate_is_made_by_a_set() {
        let actor = dict(vec![("Gyaml", Node::string("Land_A")), ("Hash", Node::UInt64(0x11))]);
        let mut d = doc(dict(vec![("Actors", Node::Array(vec![actor]))]));
        let a = run(
            &mut d,
            r#"{"target": "Banc/m.bcett.byml", "placements": [
              {"op": "set", "hash": "0x11", "path": "Scale", "value": [2, 1, 0.5]},
              {"op": "set", "hash": "0x11", "path": "Rotate", "value": [0, 1.5, 0]},
              {"op": "set", "hash": "0x11", "path": "Gyaml", "value": "Land_B"},
              {"op": "set", "hash": "0x11", "path": "Nope", "value": 1}]}"#,
        );
        assert_eq!(a.applied, 3);
        assert_eq!(whys(&a), ["its path is not in the document (add makes a new key)"], "only TRS keys are made");
        let r = d.root.unwrap();
        let first = &r.get("Actors").unwrap().as_array().unwrap()[0];
        let f = |k: &str| first.get(k).unwrap().as_array().unwrap().clone();
        assert_eq!(f("Scale"), [Node::Float(2.0), Node::Float(1.0), Node::Float(0.5)]);
        assert_eq!(f("Rotate")[1], Node::Float(1.5));
        assert_eq!(first.get("Gyaml"), Some(&Node::string("Land_B")));
    }

    #[test]
    fn a_relative_on_a_missing_scale_or_rotate_starts_from_its_default() {
        let actor = dict(vec![("Gyaml", Node::string("Land_A")), ("Hash", Node::UInt64(0x11))]);
        let mut d = doc(dict(vec![("Actors", Node::Array(vec![actor]))]));
        let a = run(
            &mut d,
            r#"{"target": "Banc/m.bcett.byml", "placements": [
              {"op": "set", "hash": "0x11", "path": "Scale/1", "value": {"$mul": 2}},
              {"op": "set", "hash": "0x11", "path": "Rotate/2", "value": {"$add": 0.5}},
              {"op": "set", "hash": "0x11", "path": "Translate/3", "value": {"$add": 1}}]}"#,
        );
        assert_eq!(a.applied, 2, "{:?}", whys(&a));
        let r = d.root.unwrap();
        let first = &r.get("Actors").unwrap().as_array().unwrap()[0];
        let f = |k: &str| first.get(k).unwrap().as_array().unwrap().clone();
        assert_eq!(f("Scale"), [Node::Float(1.0), Node::Float(2.0), Node::Float(1.0)]);
        assert_eq!(f("Rotate"), [Node::Float(0.0), Node::Float(0.0), Node::Float(0.5)]);
        assert!(first.get("Translate").is_none(), "a relative past the array makes nothing");
    }

    #[test]
    fn a_placements_file_without_actors_gets_them() {
        let mut d = doc(dict(vec![]));
        let a = run(&mut d, r#"{"target": "m", "placements": [{"op": "add", "hash": "0x1", "value": {}}]}"#);
        assert_eq!(a.applied, 1);
        let mut d = doc(dict(vec![]));
        let a = run(&mut d, r#"{"target": "m", "placements": [{"op": "remove", "hash": "0x1"}]}"#);
        assert_eq!(whys(&a), ["the file has no Actors array"]);
    }

    fn guide(hash: u64, x: f32) -> Node {
        let point = |h: u64, x: f32, z: f32| {
            dict(vec![
                ("Hash", Node::UInt64(h)),
                ("Translate", Node::Array(vec![Node::Float(x), Node::Float(0.0), Node::Float(z)])),
            ])
        };
        dict(vec![
            ("Gyaml", Node::string("Guide")),
            ("Hash", Node::UInt64(hash)),
            ("IsClosed", Node::Bool(true)),
            ("Points", Node::Array(vec![point(hash + 1, x, 0.0), point(hash + 2, x, 4.0)])),
        ])
    }

    #[test]
    fn rails_add_set_remove_with_the_games_types() {
        let mut d = doc(dict(vec![("Rails", Node::Array(vec![guide(0x10, 1.0)]))]));
        let a = run(
            &mut d,
            r#"{"target": "Banc/m_Static.bcett.byml", "rails": [
              {"op": "add", "hash": "0x20", "value": {"Gyaml": "Guide", "Name": "Guide", "IsClosed": true, "Points": [
                {"Gyaml": "Guide", "Hash": "0x21", "Translate": [1, 2, 3], "NextDistance": 5, "PrevDistance": 4.5},
                {"Gyaml": "Guide", "Hash": 34, "Translate": [6, 2, 3], "Control0": [5, 2, 3], "Control1": [7, 2, 3],
                 "Dynamic": {"WaitFrame": 60, "WaitASKeyName": "Act_Think_Wait"}}]}},
              {"op": "set", "hash": "0x10", "path": "IsClosed", "value": false},
              {"op": "add", "hash": "0x10", "value": {"Points": [{"Hash": 1, "Translate": [0, 0, 0]},
                {"Hash": 2, "Translate": [1, 0, 0]}]}},
              {"op": "set", "hash": "0x10", "path": "Hash", "value": 1},
              {"op": "remove", "hash": "0x30"}]}"#,
        );
        assert_eq!(a.applied, 2);
        assert_eq!(
            whys(&a),
            [
                "the file has a rail of that hash already",
                "a rail's hash is not set (add one of the new hash)",
                "the file has no rail of that hash",
            ]
        );
        let r = d.root.unwrap();
        let rails = r.get("Rails").unwrap().as_array().unwrap();
        assert_eq!(rails[0].get("IsClosed"), Some(&Node::Bool(false)));
        let new = &rails[1];
        assert_eq!(new.get("Hash"), Some(&Node::UInt64(0x20)));
        let points = new.get("Points").unwrap().as_array().unwrap();
        assert_eq!(points[0].get("Hash"), Some(&Node::UInt64(0x21)), "a hash written as text");
        assert_eq!(points[1].get("Hash"), Some(&Node::UInt64(34)), "a hash written as a number");
        assert_eq!(points[0].get("Translate").unwrap().as_array().unwrap()[0], Node::Float(1.0));
        assert_eq!(points[0].get("NextDistance"), Some(&Node::Float(5.0)));
        assert_eq!(points[0].get("PrevDistance"), Some(&Node::Float(4.5)));
        assert_eq!(points[1].get("Control1").unwrap().as_array().unwrap()[0], Node::Float(7.0));
        assert_eq!(points[1].get("Dynamic").unwrap().get("WaitFrame"), Some(&Node::Float(60.0)));
    }

    #[test]
    fn a_map_without_rails_gets_them() {
        let mut d = doc(dict(vec![]));
        let a = run(
            &mut d,
            r#"{"target": "m", "rails": [{"op": "add", "hash": "0x1", "value": {"Points": [
              {"Hash": 2, "Translate": [0, 0, 0]}, {"Hash": 3, "Translate": [1, 0, 0]}]}}]}"#,
        );
        assert_eq!(a.applied, 1);
        let mut d = doc(dict(vec![]));
        let a = run(&mut d, r#"{"target": "m", "rails": [{"op": "remove", "hash": "0x1"}]}"#);
        assert_eq!(whys(&a), ["the file has no Rails array"]);
    }

    #[test]
    fn a_placement_follows_a_rail() {
        let other = dict(vec![("Gyaml", Node::string("SoundControl")), ("Hash", Node::UInt64(0x50))]);
        let reference = |h: u64| {
            dict(vec![
                ("Dst", Node::UInt64(h)),
                ("Gyaml", Node::string("Reference")),
                ("Name", Node::string("Reference")),
            ])
        };
        let at = |x: f32| Node::Array(vec![Node::Float(x), Node::Float(0.0), Node::Float(0.0)]);
        // one that names a rail of another kind and a Guide already, one that names none
        let walker = dict(vec![
            ("Hash", Node::UInt64(0x1)),
            ("MoveRadius", Node::Float(2.0)),
            ("Rails", Node::Array(vec![reference(0x50), reference(0x10)])),
            ("Translate", at(0.0)),
        ]);
        let stander =
            dict(vec![("Hash", Node::UInt64(0x2)), ("MoveRadius", Node::Float(50.0)), ("Translate", at(0.0))]);
        let mut d = doc(dict(vec![
            ("Actors", Node::Array(vec![walker, stander])),
            ("Rails", Node::Array(vec![guide(0x10, 1.0), other, guide(0x20, 3.0)])),
        ]));
        let a = run(
            &mut d,
            r#"{"target": "m", "placements": [
              {"op": "set", "hash": "0x1", "rail": "0x20"},
              {"op": "set", "hash": "0x2", "rail": "0x20"},
              {"op": "set", "hash": "0x2", "rail": "0x99"},
              {"op": "set", "hash": "0x3", "rail": "0x20"}]}"#,
        );
        assert_eq!(a.applied, 2);
        assert_eq!(whys(&a), ["the file has no rail of that hash", "the file has no placement of that hash"]);
        let r = d.root.unwrap();
        let actors = r.get("Actors").unwrap().as_array().unwrap();
        let refs = actors[0].get("Rails").unwrap().as_array().unwrap();
        assert_eq!(refs.len(), 2, "the Guide it named is the one replaced");
        assert_eq!(refs[0].get("Dst"), Some(&Node::UInt64(0x50)));
        assert_eq!(refs[1].get("Dst"), Some(&Node::UInt64(0x20)));
        // (the rail's far point is at (3, 0, 4): 5 away)
        assert_eq!(actors[0].get("MoveRadius"), Some(&Node::Float(5.0)));
        let refs = actors[1].get("Rails").unwrap().as_array().unwrap();
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].get("Dst"), Some(&Node::UInt64(0x20)));
        assert_eq!(refs[0].get("Gyaml"), Some(&Node::string("Reference")));
        assert_eq!(refs[0].get("Name"), Some(&Node::string("Reference")));
        assert_eq!(actors[1].get("MoveRadius"), Some(&Node::Float(50.0)), "a radius is never made smaller");
    }

    #[test]
    fn a_placement_is_linked_to_another() {
        let at = |x: f32| Node::Array(vec![Node::Float(x), Node::Float(0.0), Node::Float(0.0)]);
        let anchor = |h: u64, kind: &str, x: f32| {
            dict(vec![("Gyaml", Node::string(kind)), ("Hash", Node::UInt64(h)), ("Translate", at(x))])
        };
        let old = dict(vec![
            ("Dst", Node::UInt64(0x10)),
            ("Gyaml", Node::string("Reference")),
            ("Name", Node::string("Reference")),
            ("Src", Node::UInt64(0x1)),
        ]);
        let villager = dict(vec![
            ("Gyaml", Node::string("Npc_Villager")),
            ("Hash", Node::UInt64(0x1)),
            ("Links", Node::Array(vec![old])),
            ("MoveRadius", Node::Float(1.0)),
            ("Translate", at(0.0)),
        ]);
        let mut d = doc(dict(vec![(
            "Actors",
            Node::Array(vec![
                villager,
                anchor(0x10, "AnchorAction1", 2.0),
                anchor(0x20, "AnchorAction1", 6.0),
                anchor(0x30, "AnchorAction2", 3.0),
            ]),
        )]));
        let a = run(
            &mut d,
            r#"{"target": "m", "placements": [
              {"op": "set", "hash": "0x1", "link": "0x20"},
              {"op": "set", "hash": "0x1", "link": "0x30"},
              {"op": "set", "hash": "0x1", "link": "0x99"},
              {"op": "set", "hash": "0x9", "link": "0x20"}]}"#,
        );
        assert_eq!(a.applied, 2);
        assert_eq!(
            whys(&a),
            ["the file has no placement of the hash it links to", "the file has no placement of that hash"]
        );
        let r = d.root.unwrap();
        let villager = &r.get("Actors").unwrap().as_array().unwrap()[0];
        let links = villager.get("Links").unwrap().as_array().unwrap();
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].get("Dst"), Some(&Node::UInt64(0x20)), "its anchor of that kind is the one replaced");
        assert_eq!(links[1].get("Dst"), Some(&Node::UInt64(0x30)));
        assert_eq!(links[1].get("Src"), Some(&Node::UInt64(0x1)));
        assert_eq!(links[1].get("Name"), Some(&Node::string("Reference")));
        assert_eq!(villager.get("MoveRadius"), Some(&Node::Float(6.0)));
    }

    #[test]
    fn an_ai_group_and_placements_linked_as_added() {
        let mut d = doc(dict(vec![("Actors", Node::Array(Vec::new()))]));
        let a = run(
            &mut d,
            r#"{"target": "m", "placements": [
              {"op": "add", "hash": "0x2", "value": {"Gyaml": "Obj_Lock", "Translate": [0, 0, 0]}},
              {"op": "add", "hash": "0x1", "value": {"Gyaml": "Obj_Door", "Translate": [0, 0, 0],
                "Links": [{"Dst": "0x2", "Gyaml": "Reference", "Name": "Reference", "Src": "0x1"}]}},
              {"op": "add", "hash": "0xa1", "group": true, "value": {"Logic": "Logic/Module/Set/Set_00a1.logic.module.ain",
                "References": [
                {"Id": "Lock_1", "Path": "Lock_1", "Reference": "0x2"},
                {"Id": "Door_1", "Path": "Door_1", "Reference": "0xfedcba9876543210"}]}},
              {"op": "add", "hash": "0xa1", "group": true, "value": {"References": []}}]}"#,
        );
        assert_eq!(a.applied, 3);
        assert_eq!(whys(&a), ["the file has an AI group of that hash already"], "the first of one hash is kept");
        let r = d.root.unwrap();
        let door = &r.get("Actors").unwrap().as_array().unwrap()[1];
        let link = &door.get("Links").unwrap().as_array().unwrap()[0];
        assert_eq!(link.get("Dst"), Some(&Node::UInt64(0x2)));
        assert_eq!(link.get("Src"), Some(&Node::UInt64(0x1)));
        let groups = r.get("AiGroups").unwrap().as_array().unwrap();
        assert_eq!(groups.len(), 1, "the group refused leaves nothing");
        assert_eq!(groups[0].get("Hash"), Some(&Node::UInt64(0xa1)));
        assert_eq!(groups[0].get("Logic"), Some(&Node::string("Logic/Module/Set/Set_00a1.logic.module.ain")));
        let refs = groups[0].get("References").unwrap().as_array().unwrap();
        assert_eq!(refs[0].get("Reference"), Some(&Node::UInt64(0x2)));
        assert_eq!(refs[1].get("Reference"), Some(&Node::UInt64(0xfedc_ba98_7654_3210)));
        assert_eq!(refs[1].get("Path"), Some(&Node::string("Door_1")));
    }

    #[test]
    fn a_group_that_cannot_be_made_is_refused_as_it_is_read() {
        // (so it never fails as it is added: of two of one hash, the one added first is the one kept)
        let op =
            r#"{"op": "add", "hash": "0xa2", "group": true, "value": {"References": [{"Id": "X", "Reference": 5}]}}"#;
        let e = Patch::parse(format!(r#"{{"target": "m", "placements": [{op}]}}"#).as_bytes()).unwrap_err();
        assert!(e.to_string().contains("a group's reference has \"Reference\", a hash"), "{e}");
    }

    #[test]
    fn a_group_add_takes_no_type() {
        let op = r#"{"op": "add", "hash": "0xa2", "group": true, "type": "uint64", "value": {"References": []}}"#;
        let e = Patch::parse(format!(r#"{{"target": "m", "placements": [{op}]}}"#).as_bytes()).unwrap_err();
        assert!(e.to_string().contains("only a set op has a type"), "{e}");
    }

    fn flag_list() -> Document {
        let bool_entry =
            dict(vec![("Hash", Node::UInt(flag_hash(b"Game.Taken"))), ("DefaultValue", Node::Bool(false))]);
        let key = |k: u64, f: i32| dict(vec![("Hash", Node::UInt64(k)), ("SaveFileIndex", Node::Int(f))]);
        doc(dict(vec![
            (
                "Data",
                dict(vec![
                    ("Bool", Node::Array(vec![bool_entry])),
                    ("Bool64bitKey", Node::Array(vec![key(0x10, 2), key(0x30, 2)])),
                ]),
            ),
            (
                "MetaData",
                dict(vec![
                    ("AllDataSaveOffset", Node::Int(100)),
                    ("AllDataSaveSize", Node::Int(1000)),
                    ("SaveDataSize", Node::Array(vec![Node::Int(0), Node::Int(0), Node::Int(64)])),
                ]),
            ),
        ]))
    }

    #[test]
    fn flags_of_every_kind() {
        let mut d = flag_list();
        let a = run(
            &mut d,
            r#"{"target": "GameData/GameDataList.Product.1.byml.zs", "flags": [
              {"op": "add", "name": "M1.On", "kind": "bool", "default": true},
              {"op": "add", "name": "M1.Count", "kind": "int", "default": -2, "reset": 3},
              {"op": "add", "name": "M1.Text", "kind": "string"},
              {"op": "add", "name": "M1.Mode", "kind": "enum", "values": ["A", "B"]},
              {"op": "add", "name": "0x0000000000000020", "kind": "bool64", "saved": true},
              {"op": "add", "name": "Game.Taken", "kind": "int"},
              {"op": "add", "name": "0x0000000000000010", "kind": "bool64", "saved": true}]}"#,
        );
        assert_eq!(
            whys(&a),
            ["the list has a flag of another kind of that name's hash", "the list has a flag of that key already"]
        );
        let r = d.root.unwrap();
        let data = r.get("Data").unwrap();
        let int = &data.get("Int").unwrap().as_array().unwrap()[0];
        assert_eq!(int.get("DefaultValue"), Some(&Node::Int(-2)));
        assert_eq!(int.get("ResetTypeValue"), Some(&Node::Int(3)));
        assert_eq!(int.get("SaveFileIndex"), Some(&Node::Int(-1)));
        assert_eq!(int.get("Hash"), Some(&Node::UInt(flag_hash(b"M1.Count"))));
        let s = &data.get("String64").unwrap().as_array().unwrap()[0];
        assert_eq!(s.get("DefaultValue"), Some(&Node::string("")));
        let e = &data.get("Enum").unwrap().as_array().unwrap()[0];
        assert_eq!(e.get("DefaultValue"), Some(&Node::UInt(flag_hash(b"A"))));
        assert_eq!(e.get("RawValues").unwrap().len(), 2);
        let keys = data.get("Bool64bitKey").unwrap().as_array().unwrap();
        assert_eq!(keys[1].get("Hash"), Some(&Node::UInt64(0x20)), "put in at its sorted place");
        assert_eq!(keys[1].get("SaveFileIndex"), Some(&Node::Int(2)));
        let meta = r.get("MetaData").unwrap();
        // (four session flags: 8 bytes each, the string 64 more; the bool64: 8)
        assert_eq!(meta.get("AllDataSaveOffset"), Some(&Node::Int(100 + 4 * 8)));
        assert_eq!(meta.get("AllDataSaveSize"), Some(&Node::Int(1000 + 4 * 8 + 64 + 8)));
        assert_eq!(meta.get("SaveDataSize").unwrap().as_array().unwrap()[2], Node::Int(72));
    }

    /// A flag list with the game's kinds of struct members for its Kokiri Sword (IsGet's Bool, a struct of Bools, and a
    /// struct of struct flags, each holding an Int, a text and an array), and its MetaData.
    fn item_list() -> Document {
        let h = |n: &str| Node::UInt(flag_hash(n.as_bytes()));
        let member = |n: &str, v: &str| dict(vec![("Hash", h(n)), ("Value", h(v))]);
        let flag = |n: &str, v: Node, more: Vec<(&str, Node)>| {
            let mut f = vec![("DefaultValue", v), ("Hash", h(n)), ("SaveFileIndex", Node::Int(0))];
            f.extend(more);
            dict(f)
        };
        let st = |n: &str, ms: Vec<Node>| {
            dict(vec![("DefaultValue", Node::Array(ms)), ("Hash", h(n)), ("SaveFileIndex", Node::Int(-1))])
        };
        let sword = "Weapon_Sword_Kokiri";
        let structs = vec![
            st("IsGet", vec![member(sword, "IsGet.Weapon_Sword_Kokiri")]),
            st("Seen", vec![member(sword, "Seen.Kokiri"), member("Weapon_Sword_Master", "Seen.Master")]),
            st("Info", vec![member(sword, "Info.Kokiri")]),
            st("Info.Kokiri", vec![member("Level", "Level.K"), member("Text", "Text.K"), member("List", "List.K")]),
            st("Other", vec![member("Weapon_Sword_Master", "Other.Master")]),
        ];
        let no = || Node::Bool(false);
        let bools = [flag("IsGet.Weapon_Sword_Kokiri", no(), vec![]), flag("Seen.Kokiri", no(), vec![])];
        let lists = vec![
            ("Bool", Node::Array(bools.to_vec())),
            ("Int", Node::Array(vec![flag("Level.K", Node::Int(3), vec![])])),
            ("IntArray", Node::Array(vec![flag("List.K", Node::Int(0), vec![("TotalSize", Node::Int(5))])])),
            ("String64", Node::Array(vec![flag("Text.K", Node::string(""), vec![])])),
            ("Struct", Node::Array(structs)),
        ];
        let ints = |v: [i32; 3]| Node::Array(v.map(Node::Int).to_vec());
        let meta = vec![
            ("AllDataSaveOffset", Node::Int(100)),
            ("AllDataSaveSize", Node::Int(1000)),
            ("SaveDataOffsetPos", ints([80, 16, 24])),
            ("SaveDataSize", ints([800, 160, 240])),
        ];
        doc(dict(vec![("Data", dict(lists)), ("MetaData", dict(meta))]))
    }

    #[test]
    fn a_new_items_saved_flags_are_kept_where_its_donors_are() {
        // (the game's flags for the Hookshot are in progress.sav and a mod's copies were in no file: a load took the mod's
        // item from Link. The game writes a file's values from SaveDataOffsetPos on, after its table of 8 bytes a flag)
        let op = r#"{"target": "GameData/GameDataList.Product.1.byml.zs", "flags": [
            {"op": "item", "name": "Weapon_M1_Blade", "from": "Weapon_Sword_Kokiri", "saved": true}]}"#;
        let at =
            |n: &Node, k: &str, i: usize| n.get("MetaData").unwrap().get(k).unwrap().as_array().unwrap()[i].clone();
        // (a text kept in another file than the rest)
        let mut d = item_list();
        let data = d.root.as_mut().unwrap().get_mut("Data").unwrap();
        let text = &mut data.get_mut("String64").unwrap().as_array_mut().unwrap()[0];
        text.as_dict_mut().unwrap().set("SaveFileIndex", Node::Int(2));
        let was = d.root.clone().unwrap();
        assert!(whys(&run(&mut d, op)).is_empty());
        let r = d.root.unwrap();
        for (list, file) in [("Bool", 0), ("Int", 0), ("IntArray", 0), ("String64", 2), ("Struct", -1)] {
            let of = |r: &Node| r.get("Data").unwrap().get(list).unwrap().as_array().unwrap().to_vec();
            let (had, has) = (of(&was).len(), of(&r));
            assert!(has.len() > had, "{list}");
            for f in &has[had..] {
                assert_eq!(f.get("SaveFileIndex"), Some(&Node::Int(file)), "{list}");
            }
        }
        // (two Bools, an Int and an array of 5 in the first file; the text in the third; the second as it was)
        let ints = |k: &str| [0, 1, 2].map(|i| at(&r, k, i));
        assert_eq!(ints("SaveDataOffsetPos"), [80 + 4 * 8, 16, 24 + 8].map(Node::Int));
        assert_eq!(ints("SaveDataSize"), [800 + 4 * 8 + 4 + 5 * 4, 160, 240 + 8 + 64].map(Node::Int));
        // (a list that does not say where a file's values start: the longer table would run into them)
        for key in ["SaveDataOffsetPos", "SaveDataSize"] {
            let mut d = item_list();
            let meta = d.root.as_mut().unwrap().get_mut("MetaData").unwrap();
            *meta.get_mut(key).unwrap() = Node::Array(Vec::new());
            let was = d.root.clone();
            assert_eq!(whys(&run(&mut d, op)), [NO_FILE_ROOM], "{key}");
            assert!(d.root == was, "{key}: nothing changed");
        }
    }

    /// [`item_list`] with its first flag, the Kokiri Sword's, an eighth of [`COPIES`] long.
    fn large_flag(mut d: Document) -> Document {
        let data = d.root.as_mut().unwrap().get_mut("Data").unwrap();
        let flag = &mut data.get_mut("Bool").unwrap().as_array_mut().unwrap()[0];
        flag.as_dict_mut().unwrap().set("Note", Node::string(&"x".repeat(COPIES / 8)));
        d
    }

    /// A flags patch of these ops.
    fn item_ops(ops: String) -> String {
        format!(r#"{{"target": "GameData/GameDataList.Product.1.byml.zs", "flags": [{ops}]}}"#)
    }

    /// Many items made from one whose flag is large: their copies count toward the bound the other copies have, in all.
    #[test]
    fn the_flags_items_copy_are_bounded_in_all() {
        let mut d = large_flag(item_list());
        let op = |i: usize| {
            format!(r#"{{"op": "item", "name": "Weapon_M{i}_Blade", "from": "Weapon_Sword_Kokiri", "saved": true}}"#)
        };
        let ops: Vec<String> = (0..12).map(op).collect();
        let patch = item_ops(ops.join(","));
        let a = run(&mut d, &patch);
        // (as many as the bound has room for: each copies an eighth of it and a little)
        assert_eq!(a.applied, 7, "{} MiB copied by a patch of {} bytes", (a.applied * COPIES / 8) >> 20, patch.len());
        assert_eq!(whys(&a), [TOO_BIG; 5]);
        // (the ops past it changed nothing: the list is as the first seven alone make it)
        let mut e = large_flag(item_list());
        assert!(whys(&run(&mut e, &item_ops(ops[..7].join(",")))).is_empty());
        assert!(d.root == e.root);
    }

    thread_local! {
        /// The bytes [`cloned`] copied on this thread.
        pub(super) static CLONED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// `patch` applied to `d`, and the bytes its ops copied, those of the ops that failed too.
    fn run_counted(d: &mut Document, patch: &str) -> (Applied, usize) {
        CLONED.set(0);
        let a = run(d, patch);
        (a, CLONED.get())
    }

    /// The flag list with a large flag, no room in the save for it and room for a small one's; ten items made from the
    /// large one, then one from the small.
    fn ten_that_fail_and_one() -> (Document, Vec<String>) {
        let mut d = large_flag(item_list());
        let root = d.root.as_mut().unwrap();
        // (room for the 8 bytes of one Bool, not for what the Kokiri Sword's five flags take)
        *root.get_mut("MetaData").unwrap().get_mut("AllDataSaveSize").unwrap() = Node::Int(i32::MAX - 60);
        let h = |n: &str| Node::UInt(flag_hash(n.as_bytes()));
        let data = root.get_mut("Data").unwrap();
        let bools = data.get_mut("Bool").unwrap().as_array_mut().unwrap();
        let mut small = bools[0].clone();
        small.as_dict_mut().unwrap().set("Hash", h("Only.Small"));
        bools.push(small);
        let member = dict(vec![("Hash", h("Obj_Small")), ("Value", h("Only.Small"))]);
        let only =
            vec![("DefaultValue", Node::Array(vec![member])), ("Hash", h("Only")), ("SaveFileIndex", Node::Int(-1))];
        data.get_mut("Struct").unwrap().as_array_mut().unwrap().push(dict(only));
        let op = |i: usize, from: &str| {
            format!(r#"{{"op": "item", "name": "Weapon_M{i}_Blade", "from": "{from}", "saved": true}}"#)
        };
        let mut ops: Vec<String> = (0..10).map(|i| op(i, "Weapon_Sword_Kokiri")).collect();
        ops.push(op(10, "Obj_Small"));
        (d, ops)
    }

    /// An item the save has no room for takes nothing from the bound: one after it that fits is still made.
    #[test]
    fn an_item_that_fails_leaves_the_copies_of_the_others_their_room() {
        let (mut d, ops) = ten_that_fail_and_one();
        let a = run(&mut d, &item_ops(ops.join(",")));
        assert_eq!((a.applied, whys(&a)), (1, vec![NO_ROOM; 10]));
    }

    /// Nor does it copy the flags to find out: a patch may have thousands of such ops.
    #[test]
    fn an_item_that_fails_copies_nothing() {
        let (mut d, ops) = ten_that_fail_and_one();
        let (a, copied) = run_counted(&mut d, &item_ops(ops[..10].join(",")));
        assert_eq!((a.applied, whys(&a)), (0, vec![NO_ROOM; 10]));
        assert_eq!(copied, 0, "{} MiB copied by ten items that fail", copied >> 20);
    }

    /// A copy whose edit fails was made all the same: it counts, so a patch of them ends too.
    #[test]
    fn copies_whose_edit_fails_are_bounded_in_all() {
        let mut d = doc(dict(vec![
            ("A", dict(vec![("S", Node::string(&"x".repeat(1 << 20))), ("N", Node::Int(1))])),
            ("B", Node::Array(vec![])),
        ]));
        let op = r#"{"op": "add", "path": "B/-", "from": "A", "set": {"N/M": 1}}"#;
        let (a, copied) = run_counted(&mut d, &format!(r#"{{"target": "t", "ops": [{}]}}"#, [op; 100].join(",")));
        assert_eq!(a.applied, 0);
        assert!(copied <= COPIES, "{} MiB copied by 100 copies whose edit fails", copied >> 20);
    }

    /// A copy whose edit makes it small was large when it was made: it counts as that, for a value and for a row.
    #[test]
    fn copies_that_an_edit_shrinks_count_as_they_were_copied() {
        let row = || {
            let long = ("Text", Node::string(&"x".repeat(1 << 20)));
            dict(vec![("__RowId", Node::string("Obj_A")), long])
        };
        let mut d = doc(dict(vec![("A", row()), ("B", Node::Array(vec![]))]));
        let op = r#"{"op": "add", "path": "B/-", "from": "A", "set": {"Text": ""}}"#;
        let (a, copied) = run_counted(&mut d, &format!(r#"{{"target": "t", "ops": [{}]}}"#, [op; 100].join(",")));
        assert!(copied <= COPIES, "{} MiB copied by 100 values made small", copied >> 20);
        assert_eq!(a.applied, 63);
        let mut d = doc(Node::Array(vec![row()]));
        let op = |i: usize| format!(r#"{{"op": "add", "key": "Obj_B{i}", "from": "Obj_A", "set": {{"Text": ""}}}}"#);
        let ops: Vec<String> = (0..100).map(op).collect();
        let patch = format!(r#"{{"target": "RSDB/X.rstbl.byml", "rows": [{}]}}"#, ops.join(","));
        let (a, copied) = run_counted(&mut d, &patch);
        assert!(copied <= COPIES, "{} MiB copied by 100 rows made small", copied >> 20);
        assert_eq!(a.applied, 63);
    }

    /// A sound set given to the same one again and again adds nothing, and what is read to see that is bounded too.
    #[test]
    fn a_sound_set_given_again_counts_what_is_read() {
        let set = dict(vec![("BarsList", Node::Array(vec![Node::string(&"x".repeat(1 << 20))]))]);
        let mut d = doc(dict(vec![("BarslistTable", dict(vec![("Big", set)]))]));
        let op = r#"{"op": "fallback", "user": "Obj", "use": "Big"}"#;
        let target = "Sound/ResourceListPack/BarslistPack.Product.100.byml.zs";
        let patch = format!(r#"{{"target": "{target}", "links": [{}]}}"#, [op; 100].join(","));
        let (a, copied) = run_counted(&mut d, &patch);
        // (the first reads 1 MiB, each after it both sets, 2 MiB)
        assert_eq!((a.applied, a.failures.len()), (32, 68));
        assert_eq!(copied >> 20, 1, "copied once");
    }

    /// Two mods' ops on the sound lists: the one that gives too much is cut at its own bound, and the other's op applies,
    /// whichever comes first.
    #[test]
    fn a_mod_that_uses_up_its_sound_lists_takes_nothing_from_another() {
        let patch = |ops: Vec<String>| {
            let target = "Sound/ResourceListPack/BarslistPack.Product.100.byml.zs";
            Patch::parse(format!(r#"{{"target": "{target}", "links": [{}]}}"#, ops.join(",")).as_bytes()).unwrap()
        };
        let op = |user: String, set: &str| format!(r#"{{"op": "fallback", "user": "{user}", "use": "{set}"}}"#);
        let greedy = patch((0..100).map(|i| op(format!("Obj_{i}"), "Big")).collect());
        let other = patch(vec![op("Other".into(), "Small")]);
        let set = |name: &str| dict(vec![("BarsList", Node::Array(vec![Node::string(name)]))]);
        for greedy_at in [0, 1] {
            let sets = dict(vec![("Big", set(&"x".repeat(1 << 20))), ("Small", set("a.bars"))]);
            let mut d = doc(dict(vec![("BarslistTable", sets)]));
            let mut patches = [&other, &other];
            patches[greedy_at] = &greedy;
            let uses = [PatchUse { patch: patches[0], layer: 1 }, PatchUse { patch: patches[1], layer: 2 }];
            let a = apply(&mut d, &uses);
            assert_eq!(a.applied, 63 + 1, "the greedy mod at {greedy_at}");
            assert!(a.failures.iter().all(|f| f.patch == greedy_at), "only its own ops fail");
        }
    }

    /// Rows made from one with a long text: their copies count as a keys add's do, edited or not.
    #[test]
    fn copied_rows_are_bounded_in_all() {
        for set in ["", r#", "set": {"Life": 2}"#, r#", "set": {"Life/None": 2}"#] {
            let long = ("Text", Node::string(&"x".repeat(1 << 20)));
            let row = dict(vec![("__RowId", Node::string("Obj_A")), ("Life", Node::Int(1)), long]);
            let mut d = doc(Node::Array(vec![row]));
            let op = |i: usize| format!(r#"{{"op": "add", "key": "Obj_B{i}", "from": "Obj_A"{set}}}"#);
            let ops: Vec<String> = (0..100).map(op).collect();
            let patch = format!(r#"{{"target": "RSDB/X.rstbl.byml", "rows": [{}]}}"#, ops.join(","));
            let (a, copied) = run_counted(&mut d, &patch);
            assert!(copied <= COPIES, "{} MiB copied by 100 rows of 1 MiB{set}", copied >> 20);
            assert_eq!(a.applied, if set.contains("None") { 0 } else { 63 });
        }
    }

    /// A sound set given to many others: what each takes counts too.
    #[test]
    fn sound_sets_given_to_others_are_bounded_in_all() {
        let set = dict(vec![("BarsList", Node::Array(vec![Node::string(&"x".repeat(1 << 20))]))]);
        let mut d = doc(dict(vec![("BarslistTable", dict(vec![("Big", set)]))]));
        let op = |i: usize| format!(r#"{{"op": "fallback", "user": "Obj_{i}", "use": "Big"}}"#);
        let ops: Vec<String> = (0..100).map(op).collect();
        let target = "Sound/ResourceListPack/BarslistPack.Product.100.byml.zs";
        let patch = format!(r#"{{"target": "{target}", "links": [{}]}}"#, ops.join(","));
        let (a, copied) = run_counted(&mut d, &patch);
        assert!(copied <= COPIES, "{} MiB copied for 100 sets", copied >> 20);
        assert_eq!(a.applied, 63);
        let sets = d.root.as_ref().unwrap().get("BarslistTable").unwrap().as_dict().unwrap();
        assert_eq!(sets.iter().count(), 1 + a.applied, "one refused gets no line of its own");
    }

    #[test]
    fn a_new_item_the_save_would_not_keep_gets_no_flag() {
        // (with flags of the session alone the pouch took the item, and after a load its button still threw a boomerang
        // Link did not have)
        let op = |more: &str| {
            let op = format!(r#"{{"op": "item", "name": "Weapon_M1_Blade", "from": "Weapon_Sword_Kokiri"{more}}}"#);
            format!(r#"{{"target": "GameData/GameDataList.Product.1.byml.zs", "flags": [{op}]}}"#)
        };
        for more in ["", r#", "optional": true"#] {
            let mut d = item_list();
            let was = d.root.clone();
            let a = run(&mut d, &op(more));
            assert_eq!((a.applied, whys(&a)), (0, vec![NOT_KEPT]), "{more}");
            assert!(d.root == was, "{more}: nothing added");
        }
        // (a donor the list's structs do not name needs no flag, so there is nothing to say)
        let mut d = item_list();
        let key = op(r#", "optional": true"#).replace("Weapon_Sword_Kokiri", "Obj_SmallKey");
        assert!(whys(&run(&mut d, &key)).is_empty());
    }

    #[test]
    fn a_new_item_gets_every_member_its_donor_has() {
        // (a new item made from the Kokiri Sword gets a member in each struct that names the sword, holding a copy of
        // the sword's flag)
        let h = |n: &str| Node::UInt(flag_hash(n.as_bytes()));
        let mut d = item_list();
        let a = run(
            &mut d,
            r#"{"target": "GameData/GameDataList.Product.1.byml.zs", "flags": [
              {"op": "item", "name": "Weapon_M1_Blade", "from": "Weapon_Sword_Kokiri", "saved": true},
              {"op": "item", "name": "Weapon_M1_Blade", "from": "Weapon_Sword_Kokiri", "saved": true},
              {"op": "item", "name": "Weapon_M1_Key", "from": "Obj_SmallKey", "saved": true, "optional": true},
              {"op": "item", "name": "Weapon_M1_Other", "from": "Weapon_NoSuch", "saved": true}]}"#,
        );
        assert_eq!(whys(&a), ["no struct of the flag list names the item it is made from"]);
        let r = d.root.unwrap();
        let data = r.get("Data").unwrap();
        let find = |k: &str, n: &str| {
            data.get(k).unwrap().as_array().unwrap().iter().find(|e| e.get("Hash") == Some(&h(n))).cloned()
        };
        let value_in = |s: &str, item: &str| {
            let of: Vec<Node> = find("Struct", s).unwrap().get("DefaultValue").unwrap().as_array().unwrap().to_vec();
            let of: Vec<_> = of.iter().filter(|m| m.get("Hash") == Some(&h(item))).collect();
            assert!(of.len() <= 1, "made once, the second op leaves it");
            of.first().and_then(|m| m.get("Value").cloned())
        };
        let blade = "Weapon_M1_Blade";
        let under = |n: &str, m: &str| format!("{n}.{:08x}", flag_hash(m.as_bytes()));
        assert_eq!(value_in("IsGet", blade), Some(h("IsGet.Weapon_M1_Blade")), "IsGet's by the game's name");
        assert_eq!(value_in("Seen", blade), Some(h(&under(blade, "Seen"))));
        assert_eq!(value_in("Other", blade), None, "a struct that does not name the donor");
        for (list, name, value) in [
            ("Bool", "IsGet.Weapon_M1_Blade".to_owned(), Node::Bool(false)),
            ("Bool", under(blade, "Seen"), Node::Bool(false)),
            ("Int", under(&under(blade, "Info"), "Level"), Node::Int(3)),
            ("String64", under(&under(blade, "Info"), "Text"), Node::string("")),
            ("IntArray", under(&under(blade, "Info"), "List"), Node::Int(0)),
        ] {
            let f = find(list, &name).unwrap_or_else(|| panic!("{name}"));
            assert_eq!(f.get("DefaultValue"), Some(&value), "{name}");
            assert_eq!(f.get("SaveFileIndex"), Some(&Node::Int(0)), "{name}: saved as the sword's");
        }
        // (the struct flag copied, its members holding the copies)
        let info = under(blade, "Info");
        assert_eq!(value_in("Info", blade), Some(h(&info)));
        assert_eq!(value_in(&info, "Level"), Some(h(&under(&info, "Level"))));
        for s in ["IsGet", "Seen", "Info"] {
            assert_eq!(value_in(s, "Weapon_M1_Key"), None, "optional: nothing for a donor no struct names");
        }
        // (#4528 review 8819: the save's layout grows by each copy: two Bools and an Int, 8 bytes each; a text, 8 and
        // its 64; an array of 5, 8, its count and its values. The struct has no room of its own)
        let meta = r.get("MetaData").unwrap();
        assert_eq!(meta.get("AllDataSaveOffset"), Some(&Node::Int(100 + 5 * 8)));
        assert_eq!(meta.get("AllDataSaveSize"), Some(&Node::Int(1000 + 5 * 8 + 64 + 4 + 5 * 4)));
        for bad in [
            r#"{"op": "item", "name": "X"}"#,
            r#"{"op": "item", "name": "X", "from": "Y", "optional": 1}"#,
            r#"{"op": "item", "name": "X", "from": "Y", "saved": false}"#,
            r#"{"op": "item", "name": "X", "from": "Y", "kind": "bool"}"#,
        ] {
            let text = format!(r#"{{"target": "GameData/GameDataList.Product.1.byml.zs", "flags": [{bad}]}}"#);
            assert!(Patch::parse(text.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_item_op_that_cannot_copy_every_flag_changes_nothing() {
        // (#4528 review 8819: the donor's last flag is the one at fault, after others that could be copied: a flag the
        // list does not have, a struct that holds itself, a kind not copied, a copy's name taken by another kind; #4574
        // review 8905: one taken by a flag of its own kind, a struct without its members, a layout with no room left)
        let h = |n: &str| Node::UInt(flag_hash(n.as_bytes()));
        let last = |d: &mut Document, value: Node| {
            let structs = d.root.as_mut().unwrap().get_mut("Data").unwrap().get_mut("Struct").unwrap();
            let info = &mut structs.as_array_mut().unwrap()[3];
            let ms = info.get_mut("DefaultValue").unwrap().as_array_mut().unwrap();
            ms.push(dict(vec![("Hash", h("Last")), ("Value", value)]));
        };
        let put = |d: &mut Document, list: &str, name: &str| {
            let data = d.root.as_mut().unwrap().get_mut("Data").unwrap().as_dict_mut().unwrap();
            list_of(data, list, "").unwrap().push(dict(vec![("Hash", h(name)), ("DefaultValue", Node::Int(0))]));
        };
        for (why, value) in [
            ("a member of the item it is made from holds a flag the list does not have", "None"),
            ("a struct flag's members hold the struct itself (a loop): it cannot be copied", "Info.Kokiri"),
            ("a member of the item it is made from holds a flag of a kind that is not copied", "Exp"),
            ("a flag of the item it is made from does not say its size", "NoSize"),
            ("a struct flag of the item it is made from has no list of members", "NoList"),
            ("a struct flag of the item it is made from has no list of members", "NoValue"),
            ("the list has a flag of another kind of that name's hash", "Taken.UInt"),
            ("the list has a flag of that name's hash already", "Taken.Bool"),
            ("the flags of the item it is made from do not fit in the save's layout", "Full.Offset"),
            ("the flags of the item it is made from do not fit in the save's layout", "Full.Size"),
            ("the flags of the item it is made from do not fit in the save's layout", "Large"),
        ] {
            let mut d = item_list();
            last(&mut d, h(value));
            put(&mut d, "BoolExp", "Exp");
            put(&mut d, "IntArray", "NoSize");
            put(&mut d, "Struct", "NoList");
            let structs = d.root.as_mut().unwrap().get_mut("Data").unwrap().get_mut("Struct").unwrap();
            structs.as_array_mut().unwrap().push(dict(vec![("Hash", h("NoValue"))]));
            match value.split_once('.') {
                Some(("Taken", list)) => {
                    put(&mut d, "Int", value);
                    put(&mut d, list, "IsGet.Weapon_M1_Blade");
                }
                Some(("Full", _)) => {
                    // (a flag of the list, so that only the layout is at fault: a few bytes short of the most it holds)
                    put(&mut d, "Int", value);
                    let key = if value == "Full.Size" { "AllDataSaveSize" } else { "AllDataSaveOffset" };
                    let meta = d.root.as_mut().unwrap().get_mut("MetaData").unwrap().as_dict_mut().unwrap();
                    meta.set(key, Node::Int(i32::MAX - 20));
                }
                _ => {}
            }
            if value == "Large" {
                // (an array whose own size is a 32-bit number, and its sum with the others' is not)
                let size = Node::Int(((u32::MAX - 16) / 4) as i32);
                let large = dict(vec![("Hash", h("Large")), ("DefaultValue", Node::Int(0)), ("TotalSize", size)]);
                let data = d.root.as_mut().unwrap().get_mut("Data").unwrap().as_dict_mut().unwrap();
                list_of(data, "IntArray", "").unwrap().push(large);
            }
            let before = d.root.clone();
            let a = run(
                &mut d,
                r#"{"target": "GameData/GameDataList.Product.1.byml.zs", "flags": [
                  {"op": "item", "name": "Weapon_M1_Blade", "from": "Weapon_Sword_Kokiri", "saved": true}]}"#,
            );
            assert_eq!(whys(&a), [why], "{value}");
            assert_eq!(d.root, before, "{value}: nothing changed");
        }
    }

    #[test]
    fn an_item_keeps_the_flags_of_the_first_item_it_is_made_from() {
        // (#4574 review 8905: another donor's members are not added to it, and the conflict says whose stay)
        let of = |donor: &str, more: &str| {
            let op = format!(r#"{{"op": "item", "name": "Weapon_M1_Blade", "from": "{donor}", "saved": true{more}}}"#);
            let text = format!(r#"{{"target": "GameData/GameDataList.Product.1.byml.zs", "flags": [{op}]}}"#);
            Patch::parse(text.as_bytes()).unwrap()
        };
        let (kokiri, master) = (of("Weapon_Sword_Kokiri", ""), of("Weapon_Sword_Master", ""));
        let uses = |b| [PatchUse { patch: &kokiri, layer: 1 }, PatchUse { patch: b, layer: 2 }];
        let mut one = item_list();
        assert_eq!(apply(&mut one, &uses(&master)[..1]).applied, 1);
        let mut both = item_list();
        let a = apply(&mut both, &uses(&master));
        assert_eq!(whys(&a), ["the list has the item already, with other flags: those stay"]);
        assert_eq!(both.root, one.root, "the first donor's flags alone");
        let found = crate::patch::conflicts(&uses(&master));
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].path.as_str(), found[0].loser, found[0].winner), ("item Weapon_M1_Blade", 1, 0));
        // (the same donor: one says it may be in no struct)
        let again = of("Weapon_Sword_Kokiri", r#", "optional": true"#);
        let mut twice = item_list();
        assert!(whys(&apply(&mut twice, &uses(&again))).is_empty());
        assert_eq!(twice.root, one.root);
        assert!(crate::patch::conflicts(&uses(&again)).is_empty());
    }

    #[test]
    fn an_item_a_mod_added_by_hand_is_in_each_struct_once() {
        // (a mod made as the API guide once said adds its item's members and flags with ops of its own; the content
        // stage's item op, which comes before them, must not add them a second time)
        let h = |n: &str| flag_hash(n.as_bytes());
        let target = r#""target": "GameData/GameDataList.Product.1.byml.zs""#;
        // (with save.flags and without: a mod that keeps its patch works as before)
        let item = |saved: &str| {
            let op = r#""op": "item", "name": "Weapon_M1_Blade", "from": "Weapon_Sword_Kokiri", "optional": true"#;
            format!(r#"{{{target}, "flags": [{{{op}{saved}}}]}}"#)
        };
        // (copies of the sword's, which keep the hashes unsigned, as the game's file has them)
        let member = |at: usize, flag: &str| {
            let (list, hash, value) = (format!("Data/Struct/{at}/DefaultValue"), h("Weapon_M1_Blade"), h(flag));
            format!(
                r#"{{"op": "add", "path": "{list}/-", "from": "{list}/0", "set": {{"Hash": {hash}, "Value": {value}}}}}"#
            )
        };
        let flag = |n: &str| {
            let set = format!(r#"{{"Hash": {}, "SaveFileIndex": -1}}"#, h(n));
            format!(r#"{{"op": "add", "path": "Data/Bool/-", "from": "Data/Bool/0", "set": {set}}}"#)
        };
        let all =
            [member(0, "M1.Got"), member(1, "M1.Seen"), member(2, "Info.Kokiri"), flag("M1.Got"), flag("M1.Seen")];
        // (every struct that names the sword, then one of them alone: the item keeps what its mod gave it)
        let one = [member(0, "M1.Got"), flag("M1.Got")];
        for (ops, refused, saved) in [
            (&all[..], 0, r#", "saved": true"#),
            (&all[..], 0, ""),
            (&one[..], 1, r#", "saved": true"#),
            (&one[..], 1, ""),
        ] {
            let item = item(saved);
            let hand = format!(r#"{{{target}, "ops": [{}]}}"#, ops.join(", "));
            let (item, hand) = (Patch::parse(item.as_bytes()).unwrap(), Patch::parse(hand.as_bytes()).unwrap());
            let mut alone = item_list();
            let a = apply(&mut alone, &[PatchUse { patch: &hand, layer: 1 }]);
            assert_eq!((a.applied, whys(&a).len()), (ops.len(), 0));
            for pair in [[&item, &hand], [&hand, &item]] {
                let mut both = item_list();
                let a = apply(&mut both, &pair.map(|patch| PatchUse { patch, layer: 1 }));
                assert_eq!(whys(&a), vec!["the list has the item already, with other flags: those stay"; refused]);
                assert_eq!(both.root, alone.root);
            }
        }
    }

    fn pot(hash: u64, actor: &str, y: f32, drop: Option<&str>) -> Node {
        let mut fields = vec![
            ("Gyaml", Node::string(actor)),
            ("Hash", Node::UInt64(hash)),
            ("Translate", Node::Array(vec![Node::Float(1.0), Node::Float(y), Node::Float(2.0)])),
        ];
        if let Some(d) = drop {
            fields.push(("Dynamic", dict(vec![("Drop__DropActor", Node::string(d)), ("Count", Node::Int(2))])));
        }
        dict(fields)
    }

    fn actors(d: &Document) -> &[Node] {
        d.root.as_ref().unwrap().get("Actors").unwrap().as_array().unwrap()
    }

    fn y(a: &Node) -> &Node {
        &a.get("Translate").unwrap().as_array().unwrap()[1]
    }

    #[test]
    fn where_finds_placements_by_a_glob_has_and_params() {
        let map = || {
            doc(dict(vec![(
                "Actors",
                Node::Array(vec![
                    pot(0x1, "Obj_Pot_A_01", 10.0, Some("Obj_Rupee_Red")),
                    pot(0x2, "Obj_Pot_B", 20.0, None),
                    pot(0x3, "Obj_Rock", 30.0, Some("Obj_Rupee_Red")),
                    pot(0x4, "Obj_Pot_A_01", 40.0, Some("Obj_Heart")),
                ]),
            )]))
        };
        // a glob over several
        let mut d = map();
        let a = run(
            &mut d,
            r#"{"target": "m", "placements": [
              {"op": "set", "where": {"actor": "Obj_Pot*"}, "path": "Translate/1", "value": {"$add": 60}}]}"#,
        );
        assert_eq!((a.applied, a.failures.len()), (3, 0));
        let ys: Vec<&Node> = actors(&d).iter().map(y).collect();
        assert_eq!(ys, [&Node::Float(70.0), &Node::Float(80.0), &Node::Float(30.0), &Node::Float(100.0)]);
        let ops = &a.resolved[0].as_ref().unwrap().ops;
        assert_eq!(ops.len(), 3);
        assert_eq!(ops[0].path, "0x0000000000000001/Translate/1");
        assert_eq!(ops[2].parts, ["0x0000000000000004", "Translate", "1"]);
        // has, params (a string, and an int by its value) and a remove
        let mut d = map();
        let a = run(
            &mut d,
            r#"{"target": "m", "placements": [
              {"op": "set", "where": {"has": "Drop__DropActor", "params": {"Drop__DropActor": "Obj_Rupee_Red", "Count": 2.0}},
               "path": "Dynamic/Drop__DropActor", "value": "Obj_Rupee_Blue"},
              {"op": "remove", "where": {"actor": "Obj_Pot_A_01", "params": {"Drop__DropActor": "Obj_Heart"}}},
              {"op": "remove", "where": {"actor": "Enemy_*"}}]}"#,
        );
        assert_eq!((a.applied, a.failures.len()), (3, 0));
        assert_eq!(a.unmatched, [(0, 2)], "a where that matches nothing is no failure");
        let all = actors(&d);
        assert_eq!(all.len(), 3);
        let drop = |a: &Node| a.get("Dynamic").unwrap().get("Drop__DropActor").unwrap().clone();
        assert_eq!(drop(&all[0]), Node::string("Obj_Rupee_Blue"));
        assert_eq!(drop(&all[2]), Node::string("Obj_Rupee_Blue"));
        assert!(all[1].get("Dynamic").is_none());
    }

    #[test]
    fn where_sees_the_ops_before_it() {
        let mut d = doc(dict(vec![("Actors", Node::Array(vec![pot(0x1, "Obj_Pot", 0.0, None)]))]));
        let a = run(
            &mut d,
            r#"{"target": "m", "placements": [
              {"op": "add", "hash": "0x2", "value": {"Gyaml": "Obj_Pot", "Translate": [0, 5, 0]}},
              {"op": "set", "where": {"actor": "Obj_Pot"}, "path": "Translate/1", "value": {"$add": 1}}]}"#,
        );
        assert_eq!(a.applied, 3);
        let ys: Vec<&Node> = actors(&d).iter().map(y).collect();
        assert_eq!(ys, [&Node::Float(1.0), &Node::Float(6.0)]);
    }

    #[test]
    fn where_counts_toward_the_ops_cap() {
        let three = || {
            let pots = (1..=3).map(|h| pot(h, "Obj_Pot", 0.0, None)).collect();
            doc(dict(vec![("Actors", Node::Array(pots))]))
        };
        // (ops written out, each of a placement the map lacks, and a where matching three)
        let patch = |written: usize| {
            let mut ops = vec![r#"{"op": "remove", "hash": "0xfff"}"#; written];
            ops.push(r#"{"op": "set", "where": {"actor": "Obj_Pot"}, "path": "Translate/1", "value": {"$add": 1}}"#);
            format!(r#"{{"target": "m", "placements": [{}]}}"#, ops.join(","))
        };
        let mut d = three();
        let a = run(&mut d, &patch(super::OPS - 3));
        assert_eq!(a.applied, 3, "the cap itself is in");
        assert_eq!(y(&actors(&d)[2]), &Node::Float(1.0));
        let mut d = three();
        let a = run(&mut d, &patch(super::OPS - 2));
        assert_eq!(a.applied, 0);
        assert_eq!(
            a.failures.last().unwrap().why,
            "its \"where\" matches more than the 2 ops left: the patch would be over 10000 ops"
        );
        assert_eq!(y(&actors(&d)[0]), &Node::Float(0.0), "none of it applied");
    }

    #[test]
    fn where_bounds_what_its_value_writes() {
        let pots = |n: u64| {
            let pots = (1..=n).map(|h| pot(h, "Obj_Pot", 0.0, None)).collect();
            doc(dict(vec![("Actors", Node::Array(pots))]))
        };
        // (a 64 KiB string set on each match: 8 + 65536 bytes a match)
        let big = "x".repeat(1 << 16);
        let patch = format!(
            r#"{{"target": "m", "placements": [{{"op": "set", "where": {{"actor": "*"}}, "path": "Gyaml", "value": "{big}"}}]}}"#
        );
        let mut d = pots(200);
        let a = run(&mut d, &patch);
        assert_eq!(a.applied, 200, "13 MiB is in");
        let mut d = pots(300);
        let a = run(&mut d, &patch);
        assert_eq!(a.applied, 0);
        assert_eq!(
            whys(&a),
            [format!(
                "its \"where\" would write its value (65544 bytes) to 300 matches, more than the {WRITES} bytes left: \
                 a patch's \"where\" ops write at most {WRITES} bytes"
            )]
        );
        assert!(actors(&d).iter().all(|a| a.get("Gyaml") == Some(&Node::string("Obj_Pot"))), "none of it written");
        // (the budget is the patch's: a second "where" has what the first left)
        let two = format!(
            r#"{{"target": "m", "placements": [{{"op": "set", "where": {{"actor": "*"}}, "path": "Gyaml", "value": "{big}"}},
                {{"op": "set", "where": {{"actor": "*"}}, "path": "Gyaml", "value": "{big}"}}]}}"#
        );
        let mut d = pots(200);
        let a = run(&mut d, &two);
        assert_eq!(a.applied, 200);
        assert_eq!(a.failures.len(), 1);
        assert_eq!(a.failures[0].op, 1);
        // (a relative value writes nothing new: no budget spent however many it matches)
        let mut d = pots(300);
        let a = run(
            &mut d,
            r#"{"target": "m", "placements": [{"op": "set", "where": {"actor": "Obj_Pot"}, "path": "Translate/1", "value": {"$add": 1}}]}"#,
        );
        assert_eq!(a.applied, 300);
    }

    #[test]
    fn where_finds_rows_and_rails() {
        let row = |k: &str, cat: &str, life: i32| {
            dict(vec![("__RowId", Node::string(k)), ("Category", Node::string(cat)), ("Life", Node::Int(life))])
        };
        let mut d = doc(Node::Array(vec![
            row("Enemy_Bat", "Enemy", 3),
            row("Enemy_Boss", "Boss", 40),
            row("Obj_Pot", "Object", 1),
        ]));
        let a = run(
            &mut d,
            r#"{"target": "RSDB/X.rstbl.byml", "rows": [
              {"op": "set", "where": {"key": "Enemy_*", "fields": {"Category": "Enemy"}}, "path": "Life", "value": {"$mul": 2.5}},
              {"op": "remove", "where": {"key": "*Pot"}}]}"#,
        );
        assert_eq!((a.applied, a.failures.len()), (2, 0));
        let t = d.root.unwrap();
        let t = t.as_array().unwrap();
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].get("Life"), Some(&Node::Int(8)), "7.5 rounded away from zero, still an int");
        assert_eq!(t[1].get("Life"), Some(&Node::Int(40)));
        let mut d = doc(dict(vec![("Rails", Node::Array(vec![guide(0x10, 1.0), guide(0x20, 3.0)]))]));
        let a = run(
            &mut d,
            r#"{"target": "m", "rails": [{"op": "set", "where": {"gyaml": "Guide", "fields": {"IsClosed": true}},
              "path": "IsClosed", "value": false}]}"#,
        );
        assert_eq!(a.applied, 2);
        assert_eq!(a.resolved[0].as_ref().unwrap().ops[1].hash, 0x20);
    }

    #[test]
    fn relative_values_keep_the_type() {
        let mut d = doc(dict(vec![
            ("I", Node::Int(3)),
            ("U", Node::UInt(1)),
            ("F", Node::Float(1.5)),
            ("S", Node::string("x")),
            ("Drops", Node::Array(vec![Node::Int(1)])),
        ]));
        let a = run(
            &mut d,
            r#"{"target": "t", "ops": [
              {"op": "set", "path": "I", "value": {"$add": 1.4}},
              {"op": "set", "path": "U", "value": {"$add": -5}},
              {"op": "set", "path": "F", "value": {"$mul": 3}},
              {"op": "set", "path": "S", "value": {"$add": 1}},
              {"op": "set", "path": "Nope", "value": {"$add": 1}},
              {"op": "set", "path": "Drops/0", "value": {"$mul": -2.5}}]}"#,
        );
        assert_eq!(whys(&a), [NOT_A_NUMBER_WHY, "its path is not in the document"]);
        let r = d.root.unwrap();
        assert_eq!(r.get("I"), Some(&Node::Int(4)));
        assert_eq!(r.get("U"), Some(&Node::UInt(0)), "kept inside a uint");
        assert_eq!(r.get("F"), Some(&Node::Float(4.5)));
        assert_eq!(r.get("Drops").unwrap().as_array().unwrap()[0], Node::Int(-3));
    }

    /// `$atLeast`: the greatest any mod asks for holds, whichever is applied first, and a file with more keeps it.
    #[test]
    fn of_two_mods_least_values_the_greatest_holds() {
        let least = |n: i32| {
            let p =
                format!(r#"{{"target": "t", "ops": [{{"op": "set", "path": "Max", "value": {{"$atLeast": {n}}}}}]}}"#);
            Patch::parse(p.as_bytes()).unwrap()
        };
        for (own, a, b, want) in [(512, 1024, 2048, 2048), (512, 2048, 1024, 2048), (4096, 1024, 2048, 4096)] {
            let mut d = doc(dict(vec![("Max", Node::Int(own))]));
            let (a, b) = (least(a), least(b));
            let uses = [PatchUse { patch: &a, layer: 1 }, PatchUse { patch: &b, layer: 2 }];
            assert!(crate::patch::conflicts(&uses).is_empty(), "no conflict");
            assert_eq!(apply(&mut d, &uses).applied, 2);
            assert_eq!(d.root.unwrap().get("Max"), Some(&Node::Int(want)), "{own}");
        }
    }

    #[test]
    fn relatives_of_two_mods_stack() {
        let mut d = doc(dict(vec![("Actors", Node::Array(vec![pot(0x1, "Obj_Pot", 10.0, None)]))]));
        let up = Patch::parse(
            br#"{"target": "m", "placements": [
              {"op": "set", "where": {"actor": "Obj_Pot"}, "path": "Translate/1", "value": {"$add": 60}}]}"#,
        )
        .unwrap();
        let twice = Patch::parse(
            br#"{"target": "m", "placements": [
              {"op": "set", "hash": "0x1", "path": "Translate/1", "value": {"$mul": 2}}]}"#,
        )
        .unwrap();
        let a = apply(&mut d, &[PatchUse { patch: &up, layer: 1 }, PatchUse { patch: &twice, layer: 2 }]);
        assert_eq!(a.applied, 2);
        assert_eq!(y(&actors(&d)[0]), &Node::Float(140.0));
        assert!(a.resolved[1].is_none(), "a patch without where is as given");
    }

    #[test]
    fn a_copied_row_takes_a_relative_set() {
        let mut d = doc(Node::Array(vec![dict(vec![("__RowId", Node::string("Obj_A")), ("Life", Node::Int(4))])]));
        let a = run(
            &mut d,
            r#"{"target": "t", "rows": [{"op": "add", "key": "Obj_B", "from": "Obj_A", "set": {"Life": {"$mul": 3}}}]}"#,
        );
        assert_eq!(a.applied, 1);
        assert_eq!(d.root.unwrap().as_array().unwrap()[1].get("Life"), Some(&Node::Int(12)));
    }

    #[test]
    fn globs() {
        assert!(glob(b"Obj_Pot*", b"Obj_Pot_A_01"));
        assert!(glob(b"Obj_Pot*", b"Obj_Pot"));
        assert!(!glob(b"Obj_Pot*", b"Obj_Po"));
        assert!(glob(b"*_01", b"Obj_Pot_A_01"));
        assert!(glob(b"*Pot*01", b"Obj_Pot_A_01"));
        assert!(glob(b"*", b""));
        assert!(glob(b"a*b*c", b"aXbYbZc"));
        assert!(!glob(b"a*b*c", b"aXbYbZ"));
        assert!(glob(b"Obj_Rock", b"Obj_Rock"));
        assert!(!glob(b"Obj_Rock", b"Obj_Rocks"));
    }

    #[test]
    fn a_where_compares_64_bit_integers_exactly() {
        let v = |s: &str| super::super::value::read(s.as_bytes()).unwrap();
        let big = (1u64 << 60) + 1;
        assert!(same(&Node::UInt64(big), &v(&big.to_string())));
        assert!(!same(&Node::UInt64(big), &v(&(big - 1).to_string())), "2^53 and past: not equal through a double");
        assert!(same(&Node::UInt64(u64::MAX), &v("18446744073709551615")));
        assert!(same(&Node::Int64(i64::MIN), &v("-9223372036854775808")));
        assert!(!same(&Node::Int64(-1), &v("18446744073709551615")));
        assert!(same(&Node::Int(1000), &v("1e3")), "a whole value written with an exponent");
        assert!(!same(&Node::Int(1), &v("1.5")));
        // (written with a fraction or an exponent: the value the text is, not the double it rounds to)
        assert!(same(&Node::UInt64(9_007_199_254_740_993), &v("9007199254740993.0")));
        assert!(!same(&Node::UInt64(9_007_199_254_740_992), &v("9007199254740993.0")));
        assert!(same(&Node::UInt64(u64::MAX), &v("1.8446744073709551615e19")), "a whole u64 with an exponent");
        assert!(!same(&Node::UInt64(1), &v("1.0000000000000000001")));
    }

    #[test]
    fn a_where_removes_only_the_row_its_large_number_names() {
        let row = |k: &str, id: u64| dict(vec![("__RowId", Node::string(k)), ("Id", Node::UInt64(id))]);
        let mut d = doc(Node::Array(vec![row("A", 9_007_199_254_740_992), row("B", 9_007_199_254_740_993)]));
        let a = run(
            &mut d,
            r#"{"target": "t", "rows": [{"op": "remove", "where": {"fields": {"Id": 9007199254740993.0}}}]}"#,
        );
        assert_eq!(a.applied, 1);
        let t = d.root.unwrap();
        assert_eq!(row_key(&t.as_array().unwrap()[0], "__RowId"), Some(&b"A"[..]));
    }

    #[test]
    fn a_relative_change_by_a_large_whole_number_is_exact() {
        let mut d = doc(dict(vec![("Big", Node::Int64(9_007_199_254_740_993))]));
        let a = run(
            &mut d,
            r#"{"target": "t", "ops": [{"op": "set", "path": "Big", "value": {"$add": -9007199254740993}}]}"#,
        );
        assert_eq!(a.applied, 1);
        assert_eq!(d.root.unwrap().get("Big"), Some(&Node::Int64(0)), "not 1, as through a double");
        // (a copied row's "set" too)
        let mut d = doc(Node::Array(vec![dict(vec![("__RowId", Node::string("A")), ("Id", Node::UInt64(1))])]));
        let a = run(
            &mut d,
            r#"{"target": "t", "rows": [{"op": "add", "key": "B", "from": "A", "set": {"Id": {"$add": 9007199254740993}}}]}"#,
        );
        assert_eq!(a.applied, 1);
        assert_eq!(d.root.unwrap().as_array().unwrap()[1].get("Id"), Some(&Node::UInt64(9_007_199_254_740_994)));
    }

    #[test]
    fn a_relative_change_that_fails_makes_no_default_transform() {
        let mut d = doc(dict(vec![("Actors", Node::Array(vec![pot(0x1, "Obj_Pot", 0.0, None)]))]));
        let a = run(
            &mut d,
            r#"{"target": "m", "placements": [
              {"op": "set", "hash": "0x1", "path": "Scale/1", "value": {"$mul": 1e300}},
              {"op": "set", "hash": "0x1", "path": "Rotate", "value": {"$add": 1}}]}"#,
        );
        assert_eq!(whys(&a), ["the change would not make a number", NOT_A_NUMBER_WHY]);
        assert!(actors(&d)[0].get("Scale").is_none(), "no Scale made for a change that did not apply");
        assert!(actors(&d)[0].get("Rotate").is_none());
    }

    #[test]
    fn a_where_match_that_fails_is_no_conflict() {
        let counted = |h: u64, count: Node| {
            dict(vec![
                ("Gyaml", Node::string("Obj_Pot")),
                ("Hash", Node::UInt64(h)),
                ("Dynamic", dict(vec![("Count", count)])),
            ])
        };
        let mut d =
            doc(dict(vec![("Actors", Node::Array(vec![counted(0x1, Node::Int(2)), counted(0x2, Node::string("x"))]))]));
        let all = Patch::parse(
            br#"{"target": "m", "placements": [
              {"op": "set", "where": {"actor": "Obj_Pot"}, "path": "Dynamic/Count", "value": {"$add": 1}}]}"#,
        )
        .unwrap();
        let two = Patch::parse(
            br#"{"target": "m", "placements": [{"op": "set", "hash": "0x2", "path": "Dynamic/Count", "value": "y"}]}"#,
        )
        .unwrap();
        let uses = [PatchUse { patch: &all, layer: 1 }, PatchUse { patch: &two, layer: 2 }];
        let a = apply(&mut d, &uses);
        assert_eq!(whys(&a), [format!("at 0x0000000000000002: {NOT_A_NUMBER_WHY}")]);
        let ops = &a.resolved[0].as_ref().unwrap().ops;
        assert_eq!(ops.len(), 1, "only the match that applied");
        assert_eq!(ops[0].hash, 0x1);
        assert!(super::super::conflicts(&a.checked(&uses)).is_empty());
    }

    #[test]
    fn a_where_on_a_map_without_actors_or_rails_matches_nothing() {
        for kind in ["placements", "rails"] {
            let name = if kind == "rails" { "gyaml" } else { "actor" };
            let mut d = doc(dict(vec![("Other", Node::Int(1))]));
            let a = run(
                &mut d,
                &format!(r#"{{"target": "m", "{kind}": [{{"op": "remove", "where": {{"{name}": "X"}}}}]}}"#),
            );
            assert_eq!((a.applied, a.failures.len(), a.unmatched.as_slice()), (0, 0, &[(0, 0)][..]), "{kind}");
        }
        let mut d = doc(dict(vec![("Actors", Node::Int(1))]));
        let a = run(&mut d, r#"{"target": "m", "placements": [{"op": "remove", "where": {"actor": "X"}}]}"#);
        assert_eq!(whys(&a), ["the file has no Actors array"], "another value there is still refused");
    }

    #[test]
    fn a_where_matches_as_a_hash_names() {
        // (a placement of hash 0, as a keyed op reaches it; of two of one hash, the first, which a keyed op changes)
        let mut d = doc(dict(vec![(
            "Actors",
            Node::Array(vec![
                pot(0x0, "Obj_Pot", 1.0, None),
                pot(0x5, "Obj_Rock", 2.0, None),
                pot(0x5, "Obj_Pot", 3.0, None),
            ]),
        )]));
        let a = run(
            &mut d,
            r#"{"target": "m", "placements": [{"op": "set", "where": {"actor": "Obj_Pot"}, "path": "Translate/1", "value": 9}]}"#,
        );
        assert_eq!(a.applied, 1);
        let ys: Vec<&Node> = actors(&d).iter().map(y).collect();
        assert_eq!(ys, [&Node::Float(9.0), &Node::Float(2.0), &Node::Float(3.0)]);
        assert_eq!(a.resolved[0].as_ref().unwrap().ops[0].path, "0x0000000000000000/Translate/1");
    }

    #[test]
    fn texts_ops_fail_on_byml() {
        let mut d = doc(dict(vec![]));
        let a = run(&mut d, r#"{"target": "t", "file": "a.msbt", "texts": [{"op": "remove", "label": "L"}]}"#);
        assert_eq!(whys(&a), ["a text's op applies to a text archive, not to BYML"]);
    }

    #[test]
    fn paths_by_index_and_hash() {
        assert_eq!(index_of("0", 0), Some(0));
        assert_eq!(index_of("01", 5), None);
        assert_eq!(index_of("6", 5), None);
        assert_eq!(hash_of("0x1F"), Some(0x1F));
        assert_eq!(hash_of("31"), Some(31));
        assert_eq!(hash_of("+3"), None);
        assert_eq!(hash_of("0x"), None);
        assert_eq!(hash_of("0x1ffffffffffffffff"), None);
    }
}
