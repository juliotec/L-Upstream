//! A [`Package`] as the C table the renderer calls ([`LsGameRenderer`]).

use crate::ffi::{self, LsGameRenderer, LsMotion, LsProgram, LsServices, LsShader, LsState, LsWork};
use crate::lists::Lists;
use crate::{Package, Program, SERVICES, Shader, Work};
use core::ffi::{c_char, c_int};
use core::marker::PhantomData;
use std::ffi::CString;
#[cfg(not(feature = "fake"))]
use std::sync::OnceLock;

/// The one package a run has: the running game's.
#[cfg(not(feature = "fake"))]
static PACKAGE: OnceLock<&'static Package> = OnceLock::new();

#[cfg(not(feature = "fake"))]
fn package() -> &'static Package {
    PACKAGE.get().expect("called by the renderer, which has the table")
}

/// In a test, the one its thread started: one program tests every game's.
#[cfg(feature = "fake")]
fn package() -> &'static Package {
    crate::fake::package()
}

/// `package` as the renderer takes it, for the rest of the run: one package a run, the first.
pub fn table(package: &'static Package) -> &'static LsGameRenderer {
    #[cfg(not(feature = "fake"))]
    let package = PACKAGE.get_or_init(|| package);
    let tags: Vec<*const c_char> =
        package.tags.iter().map(|t| CString::new(*t).expect("a tag has no NUL").into_raw().cast_const()).collect();
    let shaders: Vec<LsShader> = package.shaders.iter().map(|s| raw(s)).collect();
    let (tags, shaders) = (tags.leak(), shaders.leak());
    Box::leak(Box::new(LsGameRenderer {
        tags: tags.as_ptr(),
        tags_n: tags.len() as u32,
        shaders: shaders.as_ptr(),
        shaders_n: shaders.len() as u32,
        start: Some(start),
        settings: Some(settings),
        submitted: Some(submitted),
        dispatch: Some(dispatch),
        drawn: Some(drawn),
        motion: Some(motion),
        lists: package.lists.map_or(core::ptr::null(), |l| core::ptr::from_ref(l.table())),
    }))
}

fn raw(s: &'static Shader) -> LsShader {
    LsShader {
        name: s.name.as_ptr(),
        code: s.code.as_ptr().cast::<u32>(),
        fragment: if s.fragment.is_empty() { core::ptr::null() } else { s.fragment.as_ptr().cast::<u32>() },
        code_bytes: s.code.len() as u32,
        fragment_bytes: s.fragment.len() as u32,
        buffers: s.buffers,
        push: s.push * 4,
    }
}

/// The package's lists.
pub(crate) fn lists() -> Option<&'static Lists> {
    package().lists
}

/// The shader's place in the package's list.
pub(crate) fn index_of(shader: &'static Shader) -> u32 {
    let at = package().shaders.iter().position(|s| core::ptr::eq(*s, shader));
    at.unwrap_or_else(|| panic!("{:?} is not in the package's shaders", shader.name)) as u32
}

unsafe extern "C" fn start(services: *const LsServices) -> c_int {
    // SAFETY: the renderer's table, whole; copied.
    let _ = SERVICES.set(unsafe { *services });
    c_int::from(package().code.start())
}

unsafe extern "C" fn settings() {
    package().code.settings();
}

unsafe extern "C" fn submitted(state: *mut LsState) {
    let made = package().code.submitted();
    // SAFETY: the renderer's, to write.
    unsafe { state.write(made) }
}

/// The renderer's call, and the program it is for, for its length.
///
/// # Safety
///
/// Both the renderer's, whole, and its for as long as `'a`.
unsafe fn told<'a>(work: *mut LsWork, program: *const LsProgram) -> (Work<'a>, Program<'a>) {
    // SAFETY: the caller's contract.
    let p = unsafe { &*program };
    let values = if p.values_n == 0 {
        &[][..]
    } else {
        // SAFETY: the renderer's list, that long, which is never written.
        unsafe { core::slice::from_raw_parts(p.values, p.values_n as usize) }
    };
    let program =
        Program { tag: package().tags[p.tag as usize], values, indirect: p.indirect, depth: p.depth, state: p.state };
    (Work { raw: work, of: PhantomData }, program)
}

unsafe extern "C" fn dispatch(work: *mut LsWork, program: *const LsProgram, moment: c_int) -> c_int {
    // SAFETY: the renderer's, for the length of this call.
    let (mut work, program) = unsafe { told(work, program) };
    let code = package().code;
    c_int::from(match moment {
        ffi::LS_DISPATCH_FOUND => code.found(&mut work, &program),
        ffi::LS_DISPATCH_BEFORE => code.before(&mut work, &program),
        _ => {
            code.after(&mut work, &program);
            true
        }
    })
}

unsafe extern "C" fn drawn(work: *mut LsWork, program: *const LsProgram) {
    // SAFETY: the renderer's, for the length of this call.
    let (work, program) = unsafe { told(work, program) };
    package().code.drawn(&work, &program);
}

unsafe extern "C" fn motion(work: *mut LsWork, frame: *const LsMotion) {
    // SAFETY: the renderer's, for the length of this call.
    let frame = unsafe { &*frame };
    package().code.motion(&mut Work { raw: work, of: PhantomData }, frame);
}
