//! The second, optional part: lists the game's programs fill and read on the GPU, given more room than the game made for
//! them (`gpu/vk/game_lists.h` says how that works). For a pass that makes such a list bigger than the game's own would.

use crate::ffi::{LsList, LsListServices, LsLists, LsPoint, LsRecords, LsVariant};
use crate::{Buffer, State, ffi, services, table};
use std::ffi::CString;

/// A list of the game's: a header, its first words the counts of the work it starts, then its records.
#[derive(Debug)]
pub struct List {
    /// For the log.
    pub name: &'static str,
    /// The byte its first record is at, 64 at most.
    pub header: u32,
    /// A record's bytes.
    pub stride: u32,
    /// The game's own room, and the least the renderer's has.
    pub records: u32,
}

/// How a program uses a list.
#[derive(Clone, Copy, Debug)]
pub struct Records {
    /// The list.
    pub list: &'static List,
    /// The byte of constant buffer 0 its address is at. `None`: it is the one list the program reads.
    pub at: Option<u32>,
    /// The program holds its count to the list's room less this.
    pub less: u32,
    /// The stores that write one record. 0: it reads them.
    pub stores: u32,
}

/// A distance the variant measures from another point: the `x` of `fma(x, scale, bias)`, those two words of constant buffer
/// `bank`, made of the point at byte `from` of it. The variant has the point from the first three words of the renderer's
/// buffer of the list it reads.
pub type Point = LsPoint;

/// The second translation of a program, with the renderer's room for its lists.
#[derive(Debug)]
pub struct Variant {
    /// A compute program's tag. `None`: every mesh program that uses the lists so.
    pub tag: Option<&'static str>,
    /// Its lists.
    pub records: &'static [Records],
    /// The distance it measures from elsewhere.
    pub point: Option<Point>,
}

/// A package's variants. Their lists are 256 at most, in all.
#[derive(Debug)]
pub struct Lists {
    /// What their keys are made with: another name is other programs in the players' shader caches.
    pub name: &'static str,
    /// The variants.
    pub variants: &'static [Variant],
}

/// The renderer's buffer of a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Room {
    /// From the list's address ([`Buffer::skip`] bytes in): the header's room, unused, then the records.
    pub buffer: Buffer,
    /// How many it holds.
    pub records: u32,
    /// Whether a variant wrote what is in it.
    pub filled: bool,
}

/// The dispatches whose counts are in the list at `address` run their variants from here on, with this state.
pub fn take(address: u64, state: &State) {
    // SAFETY: the renderer's service; the state is read before it returns.
    unsafe { (list_services().take)(address, state) }
}

/// They run the game's own again.
pub fn leave(address: u64) {
    // SAFETY: the renderer's service.
    unsafe { (list_services().leave)(address) }
}

impl List {
    /// The renderer's buffer of this list at `address`. `None`: the game's own is used.
    #[must_use]
    pub fn room(&'static self, address: u64) -> Option<Room> {
        // SAFETY: the renderer's service, for one of the package's lists.
        let r = unsafe { (list_services().room)(self.index(), address) };
        (r.records != 0).then_some(Room { buffer: Buffer(r.buffer), records: r.records, filled: r.filled != 0 })
    }

    /// Room for that many records before a variant fills it next. It never gets smaller.
    pub fn want(&'static self, address: u64, records: u32) {
        // SAFETY: as `room`.
        unsafe { (list_services().want)(self.index(), address, records) }
    }

    fn index(&'static self) -> u32 {
        table::lists().and_then(|lists| lists.index_of(self)).expect("a list of one of the package's variants")
    }
}

fn list_services() -> &'static LsListServices {
    // SAFETY: the renderer's table, which lives as long as the program.
    unsafe { &*services().lists }
}

impl Lists {
    /// The lists of its variants, each once.
    pub(crate) fn all(&self) -> Vec<&'static List> {
        let mut all: Vec<&'static List> = Vec::new();
        for records in self.variants.iter().flat_map(|v| v.records) {
            if !all.iter().any(|l| core::ptr::eq(*l, records.list)) {
                all.push(records.list);
            }
        }
        all
    }

    fn index_of(&self, list: &List) -> Option<u32> {
        self.all().iter().position(|l| core::ptr::eq(*l, list)).map(|at| at as u32)
    }

    /// As the renderer takes them, for the rest of the run.
    pub(crate) fn table(&self) -> &'static LsLists {
        let name = |s: &str| CString::new(s).expect("a name has no NUL").into_raw().cast_const();
        let lists = self.all();
        assert!(lists.len() <= ffi::LS_MOST_LISTS, "{}: more than {} lists", self.name, ffi::LS_MOST_LISTS);
        let lists = lists.into_iter();
        let lists =
            lists.map(|l| LsList { name: name(l.name), header: l.header, stride: l.stride, records: l.records });
        let lists: &'static [LsList] = lists.collect::<Vec<_>>().leak();
        let variants = self.variants.iter().map(|v| {
            let records = v.records.iter().map(|r| LsRecords {
                list: self.index_of(r.list).expect("`all` has it"),
                at: r.at.unwrap_or(crate::ffi::LS_LIST_READ),
                less: r.less,
                stores: r.stores,
            });
            let records: &'static [LsRecords] = records.collect::<Vec<_>>().leak();
            LsVariant {
                tag: v.tag.map_or(core::ptr::null(), name),
                records: records.as_ptr(),
                records_n: records.len() as u32,
                point: v.point.map_or(core::ptr::null(), |p| core::ptr::from_ref(Box::leak(Box::new(p)))),
            }
        });
        let variants: &'static [LsVariant] = variants.collect::<Vec<_>>().leak();
        Box::leak(Box::new(LsLists {
            name: name(self.name),
            lists: lists.as_ptr(),
            lists_n: lists.len() as u32,
            variants: variants.as_ptr(),
            variants_n: variants.len() as u32,
        }))
    }
}
