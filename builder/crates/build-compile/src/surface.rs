//! What a runtime built with no game exports for the game modules to come: every global its objects and the game's Rust
//! define whose name starts as the runtime's names do ([`PREFIXES`]). A module's own imports say what one game needs;
//! here there is none to ask, so the runtime offers all it has, and the module's link names what it lacks.
//!
//! Small readers of the files the links take: a 64-bit ELF or COFF object, and an archive of them.

use build_core::{Error, IoContext, Result};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// How the names a lifted game calls or reads start: the lift's runtime (`a64_`, `recomp_`), the SDK functions the host
/// implements and its hooks at a function's entry (`imp_`, `entry_sym_`), the host's and the game's Rust's (`hos_`: the
/// hook sites' flags and slots, the rules' tables) and the graphics API's (`nvn2_`).
pub const PREFIXES: [&str; 6] = ["a64_", "entry_sym_", "hos_", "imp_", "nvn2_", "recomp_"];

/// The names `files` (objects and archives) define for a game module, sorted.
pub fn names(files: &[PathBuf]) -> Result<Vec<String>> {
    let mut out = BTreeSet::new();
    for f in files {
        let data = std::fs::read(f).at(f)?;
        let bad = || Error::format(f.display().to_string(), "not an object or an archive of them with a symbol table");
        for name in defined(&data).ok_or_else(bad)? {
            if PREFIXES.iter().any(|p| name.starts_with(p)) {
                out.insert(name);
            }
        }
    }
    Ok(out.into_iter().collect())
}

/// Whether `path` is an archive by its name (a link's arguments: the game's Rust among libraries' names).
pub fn is_archive(path: &str) -> bool {
    Path::new(path).extension().is_some_and(|e| e == "a")
}

/// The names an object, or each object of an archive, defines for others: global or weak, neither hidden (nothing outside
/// its image can bind one) nor thread-local (no module can import one). `None`: not one, or its tables run past its end.
pub fn defined(data: &[u8]) -> Option<Vec<String>> {
    let Some(members) = data.strip_prefix(b"!<arch>\n") else { return object(data) };
    let mut out = Vec::new();
    let mut at = 0;
    while at + 60 <= members.len() {
        let head = &members[at..at + 60];
        let size: usize = std::str::from_utf8(&head[48..58]).ok()?.trim().parse().ok()?;
        let body = members.get(at + 60..(at + 60).checked_add(size)?)?;
        // (`/` and `//`: the archive's own index and long names. rustc's `lib.rmeta` is no object: it defines nothing)
        if !matches!(&head[..2], b"/ " | b"//") && !head.starts_with(b"/SYM64/") && is_object(body) {
            out.extend(object(body)?);
        }
        at += 60 + size + size % 2;
    }
    Some(out)
}

const X86_64: u16 = 0x8664;

fn is_object(d: &[u8]) -> bool {
    d.starts_with(b"\x7fELF") || int::<2>(d, 0) == Some(X86_64.into()) || is_bigobj(d)
}

/// A COFF object with more sections than its small header counts (`-bigobj`).
fn is_bigobj(d: &[u8]) -> bool {
    d.starts_with(&[0, 0, 0xFF, 0xFF])
        && int::<2>(d, 4).is_some_and(|v| v >= 2)
        && int::<2>(d, 6) == Some(X86_64.into())
}

fn object(d: &[u8]) -> Option<Vec<String>> {
    if d.starts_with(b"\x7fELF") { elf(d) } else { coff(d) }
}

/// The little-endian integer of `N` bytes at `at`.
fn int<const N: usize>(d: &[u8], at: usize) -> Option<usize> {
    let b = d.get(at..at.checked_add(N)?)?;
    usize::try_from(b.iter().rev().fold(0u64, |v, &x| v << 8 | u64::from(x))).ok()
}

/// The text at `at`, up to its zero byte.
fn text(d: &[u8], at: usize) -> Option<String> {
    let t = d.get(at..)?;
    Some(String::from_utf8_lossy(&t[..t.iter().position(|&b| b == 0)?]).into_owned())
}

fn elf(d: &[u8]) -> Option<Vec<String>> {
    if d.get(4..6)? != [2, 1] {
        return None; // (64-bit, little-endian)
    }
    let (shoff, shentsize, shnum) = (int::<8>(d, 0x28)?, int::<2>(d, 0x3A)?, int::<2>(d, 0x3C)?);
    let head = |i: usize| shoff.checked_add(i.checked_mul(shentsize)?);
    // (past 65,279 sections the count is in the first section's size)
    let shnum = if shnum == 0 && shoff != 0 { int::<8>(d, head(0)? + 0x20)? } else { shnum };
    const SYMTAB: usize = 2;
    let mut out = Vec::new();
    for i in 0..shnum {
        let h = head(i)?;
        if int::<4>(d, h + 4)? != SYMTAB {
            continue;
        }
        let (off, size, link) = (int::<8>(d, h + 0x18)?, int::<8>(d, h + 0x20)?, int::<4>(d, h + 0x28)?);
        let strings = int::<8>(d, head(link)? + 0x18)?;
        for k in 1..size / 24 {
            let e = off.checked_add(k * 24)?;
            let (info, other, section) = (*d.get(e + 4)?, *d.get(e + 5)?, int::<2>(d, e + 6)?);
            let (bind, thread_local, hidden) = (info >> 4, info & 15 == 6, matches!(other & 3, 1 | 2));
            if matches!(bind, 1 | 2) && section != 0 && !thread_local && !hidden {
                out.push(text(d, strings.checked_add(int::<4>(d, e)?)?)?);
            }
        }
    }
    Some(out)
}

fn coff(d: &[u8]) -> Option<Vec<String>> {
    let big = is_bigobj(d);
    if !big && int::<2>(d, 0)? != usize::from(X86_64) {
        return None;
    }
    // (the sections' headers, then the symbols, each with its section's number in 2 bytes, 4 in a big object)
    let (heads, table, count, entry) = if big {
        (56, int::<4>(d, 48)?, int::<4>(d, 52)?, 20)
    } else {
        (20 + int::<2>(d, 16)?, int::<4>(d, 8)?, int::<4>(d, 12)?, 18)
    };
    let strings = table.checked_add(count.checked_mul(entry)?)?;
    let mut out = Vec::new();
    let mut i = 0;
    while i < count {
        let e = table + i * entry;
        let section = if big { int::<4>(d, e + 12)? } else { int::<2>(d, e + 12)? };
        let (class, aux) = (*d.get(e + entry - 2)?, *d.get(e + entry - 1)?);
        i += 1 + usize::from(aux);
        // (external, in a section: 0 is undefined, the top values absolute or debug)
        const EXTERNAL: u8 = 2;
        if class != EXTERNAL || section == 0 || section >= if big { 0xFFFF_FFFE } else { 0xFFFE } {
            continue;
        }
        if d.get(heads + (section - 1) * 40..)?.starts_with(b".tls") {
            continue;
        }
        out.push(match int::<4>(d, e)? {
            0 => text(d, strings.checked_add(int::<4>(d, e + 4)?)?)?,
            _ => String::from_utf8_lossy(d.get(e..e + 8)?).trim_end_matches('\0').to_string(),
        });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: &str = "int hos_shared = 3; __thread int hos_mine = 4; static int hos_own; int other;\n\
                     __attribute__((weak)) void imp_weak(void) {}\n\
                     void hos_missing(void); void hos_a_name_past_eight_bytes(void) { hos_own = hos_mine; hos_missing(); }\n";

    /// Objects of the PC's clang, ELF and COFF, alone and in an archive: the names defined for others, none else.
    #[test]
    fn the_names_an_object_and_an_archive_define() {
        let Some(clang) = crate::toolchain::which("clang") else {
            assert_eq!(std::env::var("LONGSHOT_NO_CLANG").as_deref(), Ok("1"), "no clang to compile with");
            return;
        };
        let d = crate::testdir("surface");
        std::fs::write(d.join("a.c"), C).unwrap();
        // (COFF's weak definition is an alias to a hidden default, which names no section of its own: not taken)
        for (target, weak, more) in [
            ("x86_64-unknown-linux-gnu", true, &[][..]),
            ("x86_64-w64-windows-gnu", false, &["-femulated-tls"][..]),
            ("x86_64-w64-windows-gnu", false, &["-fno-emulated-tls"][..]),
            ("x86_64-w64-windows-gnu", false, &["-fno-emulated-tls", "-Wa,-mbig-obj"][..]),
        ] {
            let o = d.join("a.o");
            let made = crate::toolchain::clang(&clang)
                .args([&format!("--target={target}"), "-c", "-O1", "-o"])
                .arg(&o)
                .args(more)
                .arg(d.join("a.c"))
                .status()
                .unwrap();
            assert!(made.success(), "{target} {more:?}");
            let mut want = vec!["hos_a_name_past_eight_bytes", "hos_shared"];
            if weak {
                want.push("imp_weak");
            }
            let got: Vec<String> =
                names(std::slice::from_ref(&o)).unwrap().into_iter().filter(|n| weak || n != "imp_weak").collect();
            assert_eq!(got, want, "{target} {more:?}");
            let body = std::fs::read(&o).unwrap();
            let member = |name: &str, b: &[u8]| {
                let mut m = format!("{name:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", 0, 0, 0, 644, b.len()).into_bytes();
                m.extend(b);
                m.resize(m.len().next_multiple_of(2), b'\n');
                m
            };
            let mut ar = b"!<arch>\n".to_vec();
            ar.extend(member("/", b"the index"));
            ar.extend(member("lib.rmeta/", b"no object"));
            ar.extend(member("a.o/", &body));
            assert_eq!(defined(&ar), defined(&body), "{target}");
            assert_eq!(defined(&ar[..ar.len() - 40]), None, "cut short");
        }
        assert_eq!(defined(b"int main;"), None);
        assert!(names(&[d.join("a.c")]).is_err(), "a file that is no object is said");
    }
}
