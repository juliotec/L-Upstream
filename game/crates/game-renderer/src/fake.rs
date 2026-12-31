//! A renderer that runs nothing and notes what it was asked, for a package's tests. Each thread has its own.

use crate::ffi::{self, LsBuffer, LsListRoom, LsListServices, LsProgram, LsServices, LsState, LsWork};
use crate::lists::{List, Room};
use crate::{Buffer, By, Motion, Package, READ_WORDS, State};
use core::ffi::{CStr, c_char, c_int, c_void};
use std::cell::RefCell;
use std::collections::HashMap;

/// Work a package asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum Asked {
    Barrier(By, By),
    Fill(Buffer, u32),
    Write(Buffer, Vec<u32>),
    Compute { shader: String, buffers: Vec<Buffer>, push: Vec<u32>, groups: [u32; 3] },
    DrawMotion { shader: String, buffers: Vec<Buffer>, push: Vec<u32>, vertices: Buffer },
    ReadBack(Vec<Buffer>),
}

/// What the fake answers and what it was asked.
#[derive(Debug, Default)]
pub struct Fake {
    /// The work, in its order.
    pub asked: Vec<Asked>,
    /// The program's constants, by (whether the fragment stage's, bank, byte); the others are 0.
    pub constants: HashMap<(bool, u32, u32), u32>,
    /// The game's memory, by its words' addresses; the rest is not there.
    pub memory: HashMap<u64, u32>,
    /// The settings' numbers.
    pub settings: HashMap<String, i32>,
    /// The player's place.
    pub player: Option<[f32; 3]>,
    /// The frame.
    pub frame: u64,
    /// What the next reads answer once `gpu_done`.
    pub reads: Vec<[u32; READ_WORDS]>,
    /// Whether the GPU has passed what was asked for.
    pub gpu_done: bool,
    /// No shader can run here.
    pub no_shaders: bool,
    /// There is no memory for another buffer.
    pub full: bool,
    /// The lists' rooms, by the list's name and its address.
    pub rooms: HashMap<(&'static str, u64), Room>,
    /// The records wanted of a list.
    pub wanted: HashMap<(&'static str, u64), u32>,
    /// The lists that are taken, with their state.
    pub taken: HashMap<u64, State>,
    /// The package's buffers now, by their name.
    pub buffers: HashMap<u64, u64>,
    /// What the package logged.
    pub said: Vec<String>,
    package: Option<&'static Package>,
    made: u64,
}

thread_local!(static FAKE: RefCell<Fake> = RefCell::default());

/// Looks at or changes this thread's.
pub fn with<R>(f: impl FnOnce(&mut Fake) -> R) -> R {
    FAKE.with_borrow_mut(f)
}

/// The work asked for since the last time.
#[must_use]
pub fn asked() -> Vec<Asked> {
    with(|f| core::mem::take(&mut f.asked))
}

/// Starts `package` as the renderer does, for this thread.
pub fn start(package: &'static Package) -> bool {
    with(|f| f.package = Some(package));
    let table = crate::table(package);
    let (Some(start), Some(settings)) = (table.start, table.settings) else { unreachable!("`table` fills both") };
    // SAFETY: the table's own functions, as the renderer calls them.
    unsafe {
        let runs = start(&raw const SERVICES) != 0;
        if runs {
            settings();
        }
        runs
    }
}

/// A dispatch of the program tagged `tag`, told at its three moments. Whether the game's own ran. Its state is what the
/// package gave with the list at `indirect` if it took it, else what it says at the submission.
pub fn dispatch(tag: &str, values: &[f32], indirect: u64) -> bool {
    let package = package();
    let table = crate::table(package);
    let (Some(submitted), Some(dispatch)) = (table.submitted, table.dispatch) else { unreachable!() };
    let mut state = State::default();
    // SAFETY: as `start`.
    unsafe { submitted(&raw mut state) };
    if let Some(taken) = with(|f| f.taken.get(&indirect).copied()) {
        state = taken;
    }
    let program = program(package, tag, values, indirect, 0, state);
    [ffi::LS_DISPATCH_FOUND, ffi::LS_DISPATCH_BEFORE, ffi::LS_DISPATCH_AFTER]
        .iter()
        // SAFETY: as `start`.
        .all(|m| unsafe { dispatch(core::ptr::null_mut(), &raw const program, *m) != 0 })
}

/// A draw of the program tagged `tag` into `depth`.
pub fn drawn(tag: &str, values: &[f32], depth: u64) {
    let package = package();
    let program = program(package, tag, values, 0, depth, State::default());
    let Some(drawn) = crate::table(package).drawn else { unreachable!() };
    // SAFETY: as `start`.
    unsafe { drawn(core::ptr::null_mut(), &raw const program) }
}

/// The motion image of `frame`.
pub fn motion(frame: Motion) {
    let Some(motion) = crate::table(package()).motion else { unreachable!() };
    // SAFETY: as `start`.
    unsafe { motion(core::ptr::null_mut(), &raw const frame) }
}

fn program(package: &Package, tag: &str, values: &[f32], indirect: u64, depth: u64, state: State) -> LsProgram {
    let tag = package.tags.iter().position(|t| *t == tag).expect("one of the package's tags") as u32;
    LsProgram { tag, values_n: values.len() as u32, values: values.as_ptr(), indirect, depth, state }
}

static SERVICES: LsServices = LsServices {
    max_groups: 65_535,
    max_mesh_groups: 4_096,
    options: c"".as_ptr(),
    log,
    frame,
    setting,
    player,
    constant,
    read_game,
    left,
    game_buffer,
    buffer,
    free,
    ready,
    barrier,
    fill,
    write,
    compute,
    draw_motion,
    read_back,
    read_done,
    lists: &LISTS,
};
static LISTS: LsListServices = LsListServices { take, leave, room, want };

/// The offset a binding must be a multiple of here.
const ALIGN: u64 = 64;

unsafe extern "C" fn log(line: *const c_char) {
    // SAFETY: the package's C string.
    let line = unsafe { CStr::from_ptr(line) }.to_string_lossy().into_owned();
    eprintln!("{line}");
    with(|f| f.said.push(line));
}
unsafe extern "C" fn frame() -> u64 {
    with(|f| f.frame)
}
unsafe extern "C" fn setting(key: *const c_char) -> i32 {
    // SAFETY: the package's C string.
    let key = unsafe { CStr::from_ptr(key) }.to_string_lossy();
    with(|f| f.settings.get(&*key).copied().unwrap_or(i32::MIN))
}
unsafe extern "C" fn player(at: *mut f32) -> c_int {
    with(|f| f.player).map_or(0, |p| {
        // SAFETY: room for three numbers.
        unsafe { at.cast::<[f32; 3]>().write(p) };
        1
    })
}
unsafe extern "C" fn constant(_: *mut LsWork, fragment: c_int, bank: u32, byte: u32) -> u32 {
    with(|f| f.constants.get(&(fragment != 0, bank, byte)).copied().unwrap_or(0))
}
unsafe extern "C" fn read_game(address: u64, out: *mut c_void, bytes: u32) -> c_int {
    (0..u64::from(bytes / 4))
        .all(|i| {
            with(|f| f.memory.get(&(address + i * 4)).copied()).is_some_and(|w| {
                // SAFETY: room for `bytes`.
                unsafe { out.cast::<u32>().add(i as usize).write(w) };
                true
            })
        })
        .into()
}
unsafe extern "C" fn left(address: u64) -> u64 {
    with(|f| f.memory.keys().max().map_or(0, |end| (end + 4).saturating_sub(address)))
}
/// The game's memory is one buffer, named 1.
unsafe extern "C" fn game_buffer(address: u64, bytes: u64, _: c_int) -> LsBuffer {
    let skip = address % ALIGN;
    if address == 0 {
        LsBuffer::default()
    } else {
        LsBuffer { buffer: 1, offset: address - skip, size: skip + bytes, skip }
    }
}
unsafe extern "C" fn buffer(bytes: u64) -> LsBuffer {
    with(|f| {
        if f.full {
            return LsBuffer::default();
        }
        f.made += 1;
        f.buffers.insert(f.made + 1, bytes);
        LsBuffer { buffer: f.made + 1, offset: 0, size: bytes, skip: 0 }
    })
}
unsafe extern "C" fn free(b: LsBuffer) {
    assert!(with(|f| f.buffers.remove(&b.buffer)).is_some(), "a buffer freed twice");
}
unsafe extern "C" fn ready(_: u32) -> c_int {
    c_int::from(with(|f| !f.no_shaders))
}
unsafe extern "C" fn barrier(_: *mut LsWork, before: c_int, after: c_int) {
    let by = |n| [By::Copy, By::Compute, By::Draw, By::CopyAndDraw, By::Any].into_iter().find(|b| *b as c_int == n);
    ask(Asked::Barrier(by(before).expect("a By"), by(after).expect("a By")));
}
unsafe extern "C" fn fill(_: *mut LsWork, to: LsBuffer, word: u32) {
    ask(Asked::Fill(Buffer(to), word));
}
unsafe extern "C" fn write(_: *mut LsWork, to: LsBuffer, from: *const c_void, bytes: u32) {
    // SAFETY: the package's words.
    ask(Asked::Write(
        Buffer(to),
        unsafe { core::slice::from_raw_parts(from.cast::<u32>(), bytes as usize / 4) }.to_vec(),
    ));
}
unsafe extern "C" fn compute(
    _: *mut LsWork,
    index: u32,
    with: *const LsBuffer,
    push: *const c_void,
    x: u32,
    y: u32,
    z: u32,
) {
    // SAFETY: lists as long as the shader's, as `compute`'s contract has them.
    let (shader, buffers, push) = unsafe { lists(index, with, push) };
    ask(Asked::Compute { shader, buffers, push, groups: [x, y, z] });
}
unsafe extern "C" fn draw_motion(
    _: *mut LsWork,
    index: u32,
    with: *const LsBuffer,
    push: *const c_void,
    vertices: LsBuffer,
) {
    // SAFETY: as `compute`.
    let (shader, buffers, push) = unsafe { lists(index, with, push) };
    ask(Asked::DrawMotion { shader, buffers, push, vertices: Buffer(vertices) });
}
unsafe extern "C" fn read_back(_: *mut LsWork, from: *const LsBuffer, n: u32) -> u32 {
    // SAFETY: the package's list, that long.
    let from = unsafe { core::slice::from_raw_parts(from, n as usize) };
    ask(Asked::ReadBack(from.iter().map(|b| Buffer(*b)).collect()));
    1
}
unsafe extern "C" fn read_done(_: u32, words: *mut u32) -> u32 {
    let answer = with(|f| (f.gpu_done && !f.reads.is_empty()).then(|| f.reads.remove(0)));
    answer.map_or(0, |a| {
        // SAFETY: room for as many words.
        unsafe { words.cast::<[u32; READ_WORDS]>().write(a) };
        READ_WORDS as u32
    })
}

unsafe extern "C" fn take(address: u64, state: *const LsState) {
    // SAFETY: the package's.
    let state = unsafe { *state };
    with(|f| f.taken.insert(address, state));
}
unsafe extern "C" fn leave(address: u64) {
    with(|f| f.taken.remove(&address));
}
fn list_name(list: u32) -> &'static str {
    let lists: Vec<&List> = package().lists.expect("it has lists").all();
    lists[list as usize].name
}
unsafe extern "C" fn room(list: u32, address: u64) -> LsListRoom {
    let name = list_name(list);
    let room = with(|f| f.rooms.get(&(name, address)).copied());
    room.map_or_else(LsListRoom::default, |r| LsListRoom {
        buffer: r.buffer.0,
        records: r.records,
        filled: u32::from(r.filled),
    })
}
unsafe extern "C" fn want(list: u32, address: u64, records: u32) {
    let name = list_name(list);
    with(|f| f.wanted.insert((name, address), records));
}

pub(crate) fn package() -> &'static Package {
    with(|f| f.package).expect("started")
}

fn ask(what: Asked) {
    with(|f| f.asked.push(what));
}

/// # Safety
///
/// The lists are as long as the shader's.
unsafe fn lists(index: u32, with_: *const LsBuffer, push: *const c_void) -> (String, Vec<Buffer>, Vec<u32>) {
    let shader = package().shaders[index as usize];
    // SAFETY: the caller's contract.
    let (buffers, push) = unsafe {
        (
            core::slice::from_raw_parts(with_, shader.buffers as usize),
            core::slice::from_raw_parts(push.cast::<u32>(), shader.push as usize),
        )
    };
    (shader.name.to_string_lossy().into_owned(), buffers.iter().map(|b| Buffer(*b)).collect(), push.to_vec())
}
