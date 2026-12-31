//! What a game's own rendering is written with. A package (`games/<id>/renderer/src/lib.rs`) implements
//! [`GameRenderer`] and names its programs and shaders in a [`Package`]; the renderer calls it at a few moments, and it
//! says there which shader runs over which buffers ([`Work`]). It sees no Vulkan and nothing of the game's side: what it
//! knows of the game comes through here. How and when: `docs/dev/reference/game-renderer.md`.

#![allow(unsafe_code)] // (the renderer is C: each service is called here alone, with its reason)

#[cfg(feature = "fake")]
pub mod fake;
pub mod ffi;
pub mod lists;
mod table;

use core::ffi::{CStr, c_int, c_void};
use core::marker::PhantomData;
use ffi::{LsBuffer, LsServices, LsWork};
use std::sync::OnceLock;

pub use ffi::{LS_READ_WORDS as READ_WORDS, LsMotion as Motion, LsState as State};
pub use table::table;

/// A game's own rendering: its moments, each nothing unless the package writes it.
///
/// They are called from the renderer's threads, several at once for a frame recorded in parts.
pub trait GameRenderer: Sync {
    /// Once, the device made. `false`: it cannot run here, and nothing else is called.
    fn start(&self) -> bool {
        true
    }
    /// After the start, and each time the game's settings moved ([`setting`]).
    fn settings(&self) {}
    /// The game submits work, on its thread: what the dispatches in it are to know ([`Program::state`]).
    fn submitted(&self) -> State {
        State::default()
    }
    /// A dispatch of a program the package named, before anything is made for it. `false`: it is left out.
    fn found(&self, _work: &mut Work<'_>, _program: &Program<'_>) -> bool {
        true
    }
    /// The same, with everything bound and what came before it ended. `false`: it is left out.
    fn before(&self, _work: &mut Work<'_>, _program: &Program<'_>) -> bool {
        true
    }
    /// Right after it.
    fn after(&self, _work: &mut Work<'_>, _program: &Program<'_>) {}
    /// A program the package named drew into a depth target of the scene's size, while something takes the motion image. To
    /// note what `motion` is to draw: no work is asked for here.
    fn drawn(&self, _seen: &Work<'_>, _program: &Program<'_>) {}
    /// The motion image has the camera's motion and the skinned models' in it, and is about to be used.
    fn motion(&self, _work: &mut Work<'_>, _frame: &Motion) {}
}

/// A package's rendering, its `RENDERER`.
#[derive(Clone, Copy)]
pub struct Package {
    tags: &'static [&'static str],
    shaders: &'static [&'static Shader],
    code: &'static dyn GameRenderer,
    lists: Option<&'static lists::Lists>,
}

impl Package {
    /// The tags of its programs (`own:<tag>` in its `shaders.txt`), its shaders and what it does.
    #[must_use]
    pub const fn new(
        tags: &'static [&'static str],
        shaders: &'static [&'static Shader],
        code: &'static dyn GameRenderer,
    ) -> Self {
        Self { tags, shaders, code, lists: None }
    }

    /// With more room for some of the game's lists ([`lists`]).
    #[must_use]
    pub const fn with_lists(self, lists: &'static lists::Lists) -> Self {
        Self { lists: Some(lists), ..self }
    }
}

impl core::fmt::Debug for Package {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Package").field("tags", &self.tags).field("shaders", &self.shaders).finish_non_exhaustive()
    }
}

/// A shader of the package's, a `static` given to [`Package::new`].
#[derive(Debug)]
pub struct Shader {
    name: &'static CStr,
    code: &'static [u8],
    fragment: &'static [u8],
    buffers: u32,
    push: u32,
}

impl Shader {
    /// A compute shader: its storage buffers are bindings 0 on, its push constants `push` words.
    #[must_use]
    pub const fn compute(name: &'static CStr, code: &'static Spirv, buffers: u32, push: u32) -> Self {
        Self { name, code: &code.0, fragment: &[], buffers, push }
    }

    /// Triangles into the motion image. Binding 0 is the cameras' block, 1 the scene's depth, its buffers (the vertex
    /// stage's) 2 on.
    #[must_use]
    pub const fn motion(
        name: &'static CStr,
        vertex: &'static Spirv,
        fragment: &'static Spirv,
        buffers: u32,
        push: u32,
    ) -> Self {
        Self { name, code: &vertex.0, fragment: &fragment.0, buffers, push }
    }

    /// Its pipeline, made the first time. `false`: it cannot be made, and it does nothing.
    pub fn ready(&'static self) -> bool {
        // SAFETY: the renderer's service, which takes any number.
        unsafe { (services().ready)(table::index_of(self)) != 0 }
    }
}

/// A shader's SPIR-V, on words ([`spirv!`]).
#[repr(C, align(4))]
#[derive(Debug)]
pub struct Spirv<T: ?Sized = [u8]>(pub T);

/// The SPIR-V of `games/<path>` (`"<id>/renderer/shaders/<file>"` by `"<id>/<file>"`), as gen-shaders compiled it.
/// Empty in a build of tools or tests with no glslang.
#[macro_export]
macro_rules! spirv {
    ($path:literal) => {{
        static CODE: &$crate::Spirv =
            &$crate::Spirv(*include_bytes!(concat!(env!("OUT_DIR"), "/spirv/", $path, ".spv")));
        CODE
    }};
}

/// A storage buffer on the GPU, or part of one. [`Buffer::NONE`] is read as zeros.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct Buffer(LsBuffer);

impl Buffer {
    /// No buffer.
    pub const NONE: Self = Self(LsBuffer { buffer: 0, offset: 0, size: 0, skip: 0 });

    /// `bytes` of the game's memory at `address`. It begins [`Buffer::skip`] bytes before, where a binding may. `None`:
    /// it cannot be bound.
    #[must_use]
    pub fn game(address: u64, bytes: u64, written: bool) -> Option<Self> {
        // SAFETY: the renderer's service, which answers for any address.
        let b = Self(unsafe { (services().game_buffer)(address, bytes, c_int::from(written)) });
        (b != Self::NONE).then_some(b)
    }

    /// `bytes` of it from `offset`.
    #[must_use]
    pub fn part(self, offset: u64, bytes: u64) -> Self {
        assert!(offset + bytes <= self.0.size, "a part past the buffer's end");
        Self(LsBuffer { offset: self.0.offset + offset, size: bytes, skip: 0, ..self.0 })
    }

    /// Its bytes before the address that was asked for.
    #[must_use]
    pub fn skip(self) -> u64 {
        self.0.skip
    }

    /// Its bytes.
    #[must_use]
    pub fn size(self) -> u64 {
        self.0.size
    }
}

/// A buffer of the package's own on the GPU, with anything in it when made. Dropped, it goes once the GPU is done with it.
#[derive(Debug, PartialEq, Eq)]
pub struct Own(Buffer);

impl Own {
    /// One of `bytes`. `None`: there is no memory for it.
    #[must_use]
    pub fn new(bytes: u64) -> Option<Self> {
        // SAFETY: the renderer's service, which takes any size.
        let b = Buffer(unsafe { (services().buffer)(bytes) });
        (b != Buffer::NONE).then_some(Self(b))
    }
}

impl core::ops::Deref for Own {
    type Target = Buffer;
    fn deref(&self) -> &Buffer {
        &self.0
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        // SAFETY: this buffer, once: nothing else owns it.
        unsafe { (services().free)(self.0.0) }
    }
}

/// A dispatch or draw of a program the package named.
#[derive(Clone, Copy, Debug)]
pub struct Program<'a> {
    /// Its tag.
    pub tag: &'static str,
    /// Its line's numbers, in their order.
    pub values: &'a [f32],
    /// A dispatch's: the address its counts are read from, 0 for none.
    pub indirect: u64,
    /// A draw's depth target: [`Motion::depth`] when it is the scene's.
    pub depth: u64,
    /// A dispatch's: what [`GameRenderer::submitted`] gave when the game submitted it.
    pub state: State,
}

/// Who a barrier is between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum By {
    /// [`Work::fill`], [`Work::write`] and [`Work::read_back`].
    Copy = ffi::LS_COPY,
    /// [`Work::compute`].
    Compute = ffi::LS_COMPUTE,
    /// [`Work::draw_motion`]'s vertices and counts.
    Draw = ffi::LS_DRAW,
    /// [`By::Copy`] and [`By::Draw`].
    CopyAndDraw = ffi::LS_COPY | ffi::LS_DRAW,
    /// Everything, the game's work too.
    Any = ffi::LS_ANY,
}

/// The moment the package is called in: what it reads of the program there, and the work it asks for. Work runs in the
/// order asked, and waits for what is before it only where a [`Work::barrier`] says so.
#[derive(Debug)]
pub struct Work<'a> {
    raw: *mut LsWork,
    of: PhantomData<&'a mut LsWork>,
}

impl Work<'_> {
    /// The word at `byte` of the constant buffer `bank` the program reads.
    #[must_use]
    pub fn constant(&self, bank: u32, byte: u32) -> u32 {
        // SAFETY: `raw` is the renderer's call this one is in, for as long as `self`.
        unsafe { (services().constant)(self.raw, 0, bank, byte) }
    }

    /// [`Work::constant`] of the fragment stage of a draw.
    #[must_use]
    pub fn fragment_constant(&self, bank: u32, byte: u32) -> u32 {
        // SAFETY: as `constant`.
        unsafe { (services().constant)(self.raw, 1, bank, byte) }
    }

    /// The address in the two words at `byte` of the constant buffer `bank`.
    #[must_use]
    pub fn address(&self, bank: u32, byte: u32) -> u64 {
        u64::from(self.constant(bank, byte)) | u64::from(self.constant(bank, byte + 4)) << 32
    }

    /// What comes after waits for what came before, between these two.
    pub fn barrier(&mut self, before: By, after: By) {
        // SAFETY: as `constant`.
        unsafe { (services().barrier)(self.raw, before as c_int, after as c_int) }
    }

    /// Every word of `to` made `word`.
    pub fn fill(&mut self, to: Buffer, word: u32) {
        // SAFETY: as `constant`; the renderer bounds the fill by the buffer's size.
        unsafe { (services().fill)(self.raw, to.0, word) }
    }

    /// `words` written at the start of `to`: 16,384 at most.
    pub fn write(&mut self, to: Buffer, words: &[u32]) {
        assert!(words.len() <= 16_384 && size_of_val(words) as u64 <= to.size(), "more words than there is room for");
        // SAFETY: as `constant`; `words` is that many bytes, read before the call returns.
        unsafe { (services().write)(self.raw, to.0, words.as_ptr().cast::<c_void>(), size_of_val(words) as u32) }
    }

    /// `shader` run over `buffers`, `groups` of its workgroups.
    pub fn compute(&mut self, shader: &'static Shader, buffers: &[Buffer], push: &[u32], groups: [u32; 3]) {
        let (index, buffers, push) = bound(shader, buffers, push);
        let [x, y, z] = groups;
        // SAFETY: as `constant`; `bound` held both lists to what the shader takes.
        unsafe { (services().compute)(self.raw, index, buffers, push, x, y, z) }
    }

    /// `shader`'s triangles drawn into the motion image, over what is there. `vertices`: the four words of a draw's counts
    /// (vertices, instances, the first of each). In [`GameRenderer::motion`] alone.
    pub fn draw_motion(&mut self, shader: &'static Shader, buffers: &[Buffer], push: &[u32], vertices: Buffer) {
        let (index, buffers, push) = bound(shader, buffers, push);
        // SAFETY: as `compute`.
        unsafe { (services().draw_motion)(self.raw, index, buffers, push, vertices.0) }
    }

    /// The words of `from`, one buffer after another ([`READ_WORDS`] in all), copied for the CPU: [`Read::done`]. `None`:
    /// too many reads are waiting.
    #[must_use]
    pub fn read_back(&mut self, from: &[Buffer]) -> Option<Read> {
        // SAFETY: as `constant`; the list is that long, and a `Buffer` is an `LsBuffer`.
        let read = unsafe { (services().read_back)(self.raw, from.as_ptr().cast::<LsBuffer>(), from.len() as u32) };
        (read != 0).then_some(Read(read))
    }
}

/// A shader's number, and its lists as the renderer takes them.
fn bound(shader: &'static Shader, buffers: &[Buffer], push: &[u32]) -> (u32, *const LsBuffer, *const c_void) {
    assert_eq!(buffers.len(), shader.buffers as usize, "{:?}: its buffers", shader.name);
    assert_eq!(push.len(), shader.push as usize, "{:?}: its push constants", shader.name);
    // (a `Buffer` is an `LsBuffer`)
    (table::index_of(shader), buffers.as_ptr().cast::<LsBuffer>(), push.as_ptr().cast::<c_void>())
}

/// Words on their way to the CPU ([`Work::read_back`]). Asked for until they came: a read never asked for keeps its room.
#[derive(Debug, PartialEq, Eq)]
pub struct Read(u32);

impl Read {
    /// The words (zeros after them), once the GPU has written them; else the read again.
    ///
    /// # Errors
    ///
    /// The read itself, while the GPU has not written it.
    pub fn done(self) -> Result<[u32; READ_WORDS], Self> {
        let mut words = [0; READ_WORDS];
        // SAFETY: room for as many words as a read holds.
        let n = unsafe { (services().read_done)(self.0, words.as_mut_ptr()) };
        if n == 0 { Err(self) } else { Ok(words) }
    }
}

/// The frame being recorded.
#[must_use]
pub fn frame() -> u64 {
    // SAFETY: the renderer's service.
    unsafe { (services().frame)() }
}

/// The workgroups a dispatch may have in a row on this device.
#[must_use]
pub fn max_groups() -> u32 {
    services().max_groups
}

/// The same for a draw of a mesh program.
#[must_use]
pub fn max_mesh_groups() -> u32 {
    services().max_mesh_groups
}

/// The words of `RX_VK_GAME_RENDERER`, for trying things.
#[must_use]
pub fn options() -> &'static str {
    // SAFETY: a C string that lives as long as the program.
    unsafe { CStr::from_ptr(services().options) }.to_str().unwrap_or_default()
}

/// A setting's number now, by its key.
#[must_use]
pub fn setting(key: &CStr) -> Option<i32> {
    // SAFETY: a C string, read before the call returns.
    let v = unsafe { (services().setting)(key.as_ptr()) };
    (v != i32::MIN).then_some(v)
}

/// Where the player is, in the game's units. `None`: nowhere now.
#[must_use]
pub fn player() -> Option<[f32; 3]> {
    let mut at = [0.0; 3];
    // SAFETY: room for the three numbers.
    (unsafe { (services().player)(at.as_mut_ptr()) } != 0).then_some(at)
}

/// The game's memory at `address` into `words`, as this submission has it. `false`: not all of it is there.
#[must_use]
pub fn read_game(address: u64, words: &mut [u32]) -> bool {
    // SAFETY: room for that many bytes.
    unsafe { (services().read_game)(address, words.as_mut_ptr().cast::<c_void>(), size_of_val(words) as u32) != 0 }
}

/// Bytes from `address` to the end of the game's memory there: 0 where it has none.
#[must_use]
pub fn left(address: u64) -> u64 {
    // SAFETY: the renderer's service, which answers for any address.
    unsafe { (services().left)(address) }
}

/// A line in the log.
pub fn log(line: &str) {
    let line = std::ffi::CString::new(line.replace('\0', " ")).unwrap_or_default();
    // SAFETY: a C string, read before the call returns.
    unsafe { (services().log)(line.as_ptr()) }
}

/// The renderer's services, from [`GameRenderer::start`] on.
static SERVICES: OnceLock<LsServices> = OnceLock::new();

fn services() -> &'static LsServices {
    SERVICES.get().expect("the renderer's services are there from the start on")
}
