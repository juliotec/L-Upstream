//! The events of an animation file's clips (`AnimationEvent/Animation/<animation file>.anim.baev`: footsteps, weapon
//! trails): a clip's read out of one such file, and a file written of those picked from several.
//!
//! The file: a `BFFH` header, then a record for each clip that has events, sorted by the FNV-1a 32 of the clip's name;
//! a record lists its groups, a group its tracks (`FloorContact`, `WeaponBlur`), a track its events (the frames each
//! starts and ends at, its parameters). The names are in a pool at the end. Its offsets are plain ones: it has no
//! relocation table.

use std::collections::{BTreeMap, HashMap};

use crate::bin::{array_at, cstr_at, put_u32, put_u64, u32_at, u64_at};
use crate::fnv;
use crate::room::Room;

/// Where the header ends and the records start.
const RECORDS: usize = 0x130;
/// Where the header counts its first section from.
const SECTION: usize = 0xf8;
/// The most the events of one made file's clips may take once read, in bytes, far past the game's own (its largest file
/// has 382 KB): lists that lead to the same bytes over and over are not followed.
pub const ROOM: u64 = 64 << 20;

#[derive(Debug, Clone, PartialEq)]
enum Param {
    /// Type 5: a text.
    Text(Vec<u8>),
    /// Any other known type: its 8 bytes, or type 3's 16.
    Raw(u64, Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
struct Event {
    params: Vec<Param>,
    /// The frames it starts and ends at.
    frames: [u8; 8],
}

#[derive(Debug, Clone, PartialEq)]
struct Track {
    name: Vec<u8>,
    /// Its last word: the kind of event the game takes it for.
    kind: u32,
    events: Vec<Event>,
}

#[derive(Debug, Clone, PartialEq)]
struct Group {
    tracks: Vec<Track>,
    /// Its last 8 bytes: a number of its own, and the clip's frames.
    tail: [u8; 8],
}

/// The events of one clip.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipEvents(Vec<Group>);

/// An event file being read.
#[derive(Debug)]
pub struct EventFile<'a> {
    b: &'a [u8],
    /// What is left for the clips read.
    room: &'a Room,
}

fn at(b: &[u8], p: usize) -> Option<usize> {
    usize::try_from(u64_at(b, p)?).ok()
}

impl<'a> EventFile<'a> {
    /// The file, if it is one of the version this reads.
    #[must_use]
    pub fn open(b: &'a [u8], room: &'a Room) -> Option<EventFile<'a>> {
        let ours = b.get(..4)? == b"BFFH"
            && u32_at(b, 8)? as usize == b.len()
            && u32_at(b, 0x100)? == 0x0002_0100
            && u32_at(b, 0xb8)? as usize == SECTION;
        ours.then_some(EventFile { b, room })
    }

    /// Takes `n` bytes of the room: `None` when it has no more.
    fn take(&self, n: usize) -> Option<()> {
        self.room.take(n as u64).then_some(())
    }

    /// The length of a list of things of `each` bytes: `None` when there is no room for them.
    fn len(&self, p: usize, each: usize) -> Option<usize> {
        let n = u32_at(self.b, p)? as usize;
        self.take(n.checked_mul(each)?)?;
        Some(n)
    }

    fn text(&self, p: usize) -> Option<Vec<u8>> {
        let text = cstr_at(self.b, at(self.b, p)?)?;
        self.take(text.len())?;
        Some(text.to_vec())
    }

    /// A clip's events: `Ok(None)` when it has none, an error when they are not what this reads.
    pub fn clip(&self, name: &str) -> Result<Option<ClipEvents>, &'static str> {
        let b = self.b;
        let hash = u64::from(fnv::hash32(name.as_bytes()));
        let count = u32_at(b, 0x118).unwrap_or(0) as usize;
        let Some(r) =
            (0..count).map(|i| RECORDS + 24 * i).take_while(|r| *r < b.len()).find(|r| u64_at(b, *r) == Some(hash))
        else {
            return Ok(None);
        };
        self.groups(r).map(|g| Some(ClipEvents(g))).ok_or("its events are of a kind Longshot does not know")
    }

    fn groups(&self, record: usize) -> Option<Vec<Group>> {
        let b = self.b;
        let (list, table) = (at(b, record + 8)?, at(b, 0x120)?);
        (0..self.len(record + 16, size_of::<Group>())?)
            .map(|i| {
                let g = table.checked_add(24 * u32_at(b, list.checked_add(4 * i)?)? as usize)?;
                let tracks = at(b, g)?;
                Some(Group {
                    tracks: (0..self.len(g + 8, size_of::<Track>())?)
                        .map(|t| self.track(tracks.checked_add(48 * t)?))
                        .collect::<Option<_>>()?,
                    tail: array_at(b, g + 16)?,
                })
            })
            .collect()
    }

    fn track(&self, t: usize) -> Option<Track> {
        let b = self.b;
        if u64_at(b, t + 8)? != 0 || u64_at(b, t + 16)? != 0 || u32_at(b, t + 0x24)? != 24 || u32_at(b, t + 0x28)? != 1
        {
            return None;
        }
        let events = at(b, t + 0x18)?;
        Some(Track {
            name: self.text(t)?,
            kind: u32_at(b, t + 0x2c)?,
            events: (0..self.len(t + 0x20, size_of::<Event>())?)
                .map(|e| self.event(events.checked_add(24 * e)?))
                .collect::<Option<_>>()?,
        })
    }

    fn event(&self, e: usize) -> Option<Event> {
        let b = self.b;
        let list = at(b, e)?;
        let param = |i: usize| {
            let v = at(b, list.checked_add(8 * i)?)?;
            Some(match u64_at(b, v)? {
                5 => Param::Text(self.text(v + 8)?),
                3 => Param::Raw(3, array_at::<16>(b, v + 8)?.to_vec()),
                ty @ (0 | 1 | 7) => Param::Raw(ty, array_at::<8>(b, v + 8)?.to_vec()),
                _ => return None,
            })
        };
        Some(Event {
            params: (0..self.len(e + 8, 2 * size_of::<Param>())?).map(param).collect::<Option<_>>()?,
            frames: array_at(b, e + 16)?,
        })
    }
}

/// The file's bytes, and where each pointer to a text goes once the pool is known.
struct Out {
    b: Vec<u8>,
    texts: Vec<(usize, Vec<u8>)>,
}

impl Out {
    fn alloc(&mut self, k: usize) -> usize {
        let at = self.b.len().next_multiple_of(8);
        self.b.resize(at + k, 0);
        at
    }
}

/// The event file of these clips by their names, its header `like`'s (the donor's: a header is the same in every one of
/// the game's but for its sizes). `None` when no clip has events, or `like` is not an event file.
#[must_use]
pub fn write(like: &[u8], clips: &BTreeMap<u32, ClipEvents>) -> Option<Vec<u8>> {
    EventFile::open(like, &Room::new(0))?;
    if clips.is_empty() {
        return None;
    }
    let mut o = Out { b: like.get(..RECORDS)?.to_vec(), texts: Vec::new() };
    o.b.resize(RECORDS + 24 * clips.len(), 0);
    let groups: Vec<&Group> = clips.values().flat_map(|c| &c.0).collect();
    let list = o.b.len();
    let table = {
        o.b.resize(list + 4 * groups.len(), 0);
        o.alloc(24 * groups.len())
    };
    let mut no = 0;
    for (i, (hash, clip)) in clips.iter().enumerate() {
        let r = RECORDS + 24 * i;
        put_u64(&mut o.b, r, u64::from(*hash));
        put_u64(&mut o.b, r + 8, (list + 4 * no) as u64);
        put_u32(&mut o.b, r + 16, clip.0.len() as u32);
        put_u32(&mut o.b, r + 20, 4);
        for _ in &clip.0 {
            put_u32(&mut o.b, list + 4 * no, no as u32);
            no += 1;
        }
    }
    for (i, g) in groups.iter().enumerate() {
        let tracks = o.alloc(48 * g.tracks.len());
        let p = table + 24 * i;
        put_u64(&mut o.b, p, tracks as u64);
        put_u32(&mut o.b, p + 8, g.tracks.len() as u32);
        put_u32(&mut o.b, p + 12, 48);
        o.b[p + 16..p + 24].copy_from_slice(&g.tail);
        for (k, t) in g.tracks.iter().enumerate() {
            write_track(&mut o, tracks + 48 * k, t);
        }
    }
    // the pool: an empty text (the file's own name, which the game's leave empty), then each text once
    let pool = o.alloc(1);
    let mut texts: HashMap<Vec<u8>, usize> = HashMap::from([(Vec::new(), pool)]);
    for (p, text) in std::mem::take(&mut o.texts) {
        let to = *texts.entry(text).or_insert_with_key(|text| {
            let to = o.b.len();
            o.b.extend_from_slice(text);
            o.b.push(0);
            to
        });
        put_u64(&mut o.b, p, to as u64);
    }
    let size = u32::try_from(o.b.len()).ok()?;
    let pool32 = pool as u32;
    put_u32(&mut o.b, 8, size);
    put_u32(&mut o.b, 0xb0, pool32 - SECTION as u32);
    put_u32(&mut o.b, 0xd4, pool32);
    put_u32(&mut o.b, 0xd8, size - pool32);
    put_u32(&mut o.b, 0xe0, pool32);
    put_u64(&mut o.b, 0x108, pool as u64);
    put_u64(&mut o.b, 0x110, RECORDS as u64);
    put_u32(&mut o.b, 0x118, clips.len() as u32);
    put_u32(&mut o.b, 0x11c, 24);
    put_u64(&mut o.b, 0x120, table as u64);
    put_u32(&mut o.b, 0x128, groups.len() as u32);
    put_u32(&mut o.b, 0x12c, 24);
    Some(o.b)
}

fn write_track(o: &mut Out, p: usize, t: &Track) {
    let events = o.alloc(24 * t.events.len());
    o.texts.push((p, t.name.clone()));
    put_u64(&mut o.b, p + 0x18, events as u64);
    put_u32(&mut o.b, p + 0x20, t.events.len() as u32);
    put_u32(&mut o.b, p + 0x24, 24);
    put_u32(&mut o.b, p + 0x28, 1);
    put_u32(&mut o.b, p + 0x2c, t.kind);
    for (i, e) in t.events.iter().enumerate() {
        let list = o.alloc(8 * e.params.len());
        let q = events + 24 * i;
        put_u64(&mut o.b, q, list as u64);
        put_u32(&mut o.b, q + 8, e.params.len() as u32);
        put_u32(&mut o.b, q + 12, 8);
        o.b[q + 16..q + 24].copy_from_slice(&e.frames);
        for (k, param) in e.params.iter().enumerate() {
            let v = match param {
                Param::Text(text) => {
                    let v = o.alloc(16);
                    put_u64(&mut o.b, v, 5);
                    o.texts.push((v + 8, text.clone()));
                    v
                }
                Param::Raw(ty, bytes) => {
                    let v = o.alloc(8 + bytes.len());
                    put_u64(&mut o.b, v, *ty);
                    o.b[v + 8..v + 8 + bytes.len()].copy_from_slice(bytes);
                    v
                }
            };
            put_u64(&mut o.b, list + 8 * k, v as u64);
        }
    }
}

/// Test helper: the header of an event file, as much of it as is read ([`super::clips::testkit`]).
#[cfg(any(test, feature = "testkit"))]
pub(super) fn an_empty_file() -> Vec<u8> {
    let mut b = vec![0; RECORDS];
    b[..4].copy_from_slice(b"BFFH");
    put_u32(&mut b, 8, RECORDS as u32);
    put_u32(&mut b, 0xb8, SECTION as u32);
    put_u32(&mut b, 0x100, 0x0002_0100);
    b
}

/// Test helper: a clip's one footstep, at `frame`, with a parameter of each kind.
#[cfg(any(test, feature = "testkit"))]
pub(super) fn one_step(frame: u32) -> ClipEvents {
    let mut frames = [0; 8];
    frames[..4].copy_from_slice(&(frame as f32).to_le_bytes());
    let params = vec![Param::Text(b"Foot_L".to_vec()), Param::Raw(3, vec![3; 16]), Param::Raw(1, vec![1; 8])];
    let track = Track { name: b"FloorContact".to_vec(), kind: 1, events: vec![Event { params, frames }] };
    ClipEvents(vec![Group { tracks: vec![track], tail: [9; 8] }])
}
