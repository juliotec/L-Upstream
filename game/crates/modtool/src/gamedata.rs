//! `mod data`'s output kept out of a mod: its names and texts are the player's own game's, which never leave their
//! PC (CONTRIBUTING's rule), so `mod check` and `mod pack` refuse a mod folder that holds one, packed or not (a mod's
//! folder is often a repository). The output says so near its start, in its notice; a file is that output when its
//! first 4 KiB hold the notice's mark.
//!
//! `mod catalog`'s files each carry a mark of their own too ([`ASSET`]), which Blender keeps when it saves or exports
//! them, so one is refused wherever it lies and whatever its name: a model, a clip or a material has it in its name
//! and its custom properties, a picture in a text chunk, a sound in a comment.

use std::io::Read;
use std::path::Path;

/// The notice `mod data`'s output carries near its start.
pub(crate) const NOTICE: &str = "longshot mod data: made on this PC from the player's own game (its names and texts). \
                                 Keep it on this PC: never put it in a mod, a package, a repository, an issue or a chat.";
/// What is looked for: the notice's start.
const MARK: &[u8] = b"longshot mod data: made on this PC from the player's own game";
/// The mark in every file `mod catalog` writes. Blender keeps a name through every import, save and export; a custom
/// property (glTF's `extras`) only through an export with "Custom Properties" on, and an animation's never.
pub(crate) const ASSET: &str = "longshot_catalog";
/// The files looked at whole for [`ASSET`]: what holds a model, a clip, a picture or a sound (a script or a page that
/// only speaks of the mark is none).
const ASSET_ENDS: [&str; 10] = ["glb", "gltf", "bin", "blend", "png", "wav", "ogg", "opus", "flac", "mp3"];
/// How much of a file is looked at.
const HEAD: usize = 4096;
/// The deepest folder walked.
const DEPTH_MAX: usize = 32;

/// Whether the file at `path` is `mod data`'s output (its mark in its first 4 KiB).
#[must_use]
pub(crate) fn is_game_data(path: &Path) -> bool {
    let Ok(f) = std::fs::File::open(path) else { return false };
    let mut head = Vec::with_capacity(HEAD);
    if f.take(HEAD as u64).read_to_end(&mut head).is_err() {
        return false;
    }
    head.windows(MARK.len()).any(|w| w == MARK)
}

/// The marked name of a mesh, a material or a clip called `name`. (A node keeps its plain name: Blender links it by it.)
#[must_use]
pub(crate) fn marked(name: &str) -> String {
    format!("{ASSET}:{name}")
}

/// Whether `file` is of a kind that must carry [`ASSET`] and its `bytes` don't.
#[must_use]
pub(crate) fn unmarked(file: &str, bytes: &[u8]) -> bool {
    looked_at(Path::new(file)) && !marks(bytes)
}

/// Whether the file at `path` is one [`ASSET`] is looked for in, by its name's end.
fn looked_at(path: &Path) -> bool {
    let end = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    // (Blender's older saves beside a file: name.blend1, .blend2)
    let end = if end.starts_with("blend") { end.trim_end_matches(|c: char| c.is_ascii_digit()) } else { &end };
    ASSET_ENDS.contains(&end)
}

/// Whether the file at `path` carries [`ASSET`], anywhere in it.
pub(crate) fn is_asset(path: &Path) -> bool {
    looked_at(path) && pieces(path, ASSET.len() - 1, &mut marks)
}

fn marks(piece: &[u8]) -> bool {
    piece.windows(ASSET.len()).any(|w| w == ASSET.as_bytes())
}

/// Gives `f` what the file at `path` holds, a piece at a time, each after the first starting with the last `keep` bytes
/// of the one before, until `f` says it is enough: whether it did. A `.blend` saved with Compress by Blender 3.0 or
/// later is unpacked for it (an older one's gzip isn't); of a damaged file, what can be read.
pub(crate) fn pieces(path: &Path, keep: usize, f: &mut dyn FnMut(&[u8]) -> bool) -> bool {
    let mut held = Held { piece: vec![0u8; (1 << 16) + keep], have: 0, keep };
    let Ok(mut file) = std::fs::File::open(path) else { return false };
    let mut magic = [0u8; 4];
    let packed = file.read_exact(&mut magic).is_ok() && magic == ZSTD;
    if std::io::Seek::rewind(&mut file).is_err() {
        return false;
    }
    let mut file = std::io::BufReader::new(file);
    if !packed {
        return held.read(&mut file, f);
    }
    // (Blender packs a file as many frames one after the other, then an index in a frame to skip, where this ends)
    while let Ok(mut frame) = ruzstd::decoding::StreamingDecoder::new(&mut file) {
        if held.read(&mut frame, f) {
            return true;
        }
    }
    false
}

/// A zstd frame's first bytes.
const ZSTD: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];

/// The piece of a file being read: `have` bytes of it, carried from one frame to the next.
struct Held {
    piece: Vec<u8>,
    have: usize,
    keep: usize,
}

impl Held {
    fn read(&mut self, r: &mut dyn Read, f: &mut dyn FnMut(&[u8]) -> bool) -> bool {
        loop {
            let n = match r.read(&mut self.piece[self.have..]) {
                Ok(0) | Err(_) => return false,
                Ok(n) => n,
            };
            self.have += n;
            if f(&self.piece[..self.have]) {
                return true;
            }
            let from = self.have.saturating_sub(self.keep);
            self.piece.copy_within(from..self.have, 0);
            self.have -= from;
        }
    }
}

/// The files of the mod's folder that are `mod data`'s output, or carry `mod catalog`'s mark, relative with `/`,
/// sorted: every file, shipped or not, dot files too (`node_modules`, `.git` and `.jj` left out; links not followed).
#[must_use]
pub(crate) fn files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    walk(dir, "", 0, &mut out);
    out.sort_unstable();
    out
}

fn walk(dir: &Path, rel: &str, depth: usize, out: &mut Vec<String>) {
    // (a folder whose index.json is marked is `mod catalog`'s: every file under it is the game's, its models and
    // textures carrying no mark of their own)
    if is_game_data(&dir.join("index.json")) && !rel.is_empty() {
        all(dir, rel, depth, out);
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if matches!(name.as_str(), "node_modules" | ".git" | ".jj") {
            continue;
        }
        let sub = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() && depth < DEPTH_MAX {
            walk(&entry.path(), &sub, depth + 1, out);
        } else if kind.is_file() && (is_game_data(&entry.path()) || is_asset(&entry.path())) {
            out.push(sub);
        }
    }
}

/// Every file under `dir` (links not followed).
fn all(dir: &Path, rel: &str, depth: usize, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let sub = format!("{rel}/{}", entry.file_name().to_string_lossy());
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() && depth < DEPTH_MAX {
            all(&entry.path(), &sub, depth + 1, out);
        } else if kind.is_file() {
            out.push(sub);
        }
    }
}

/// What `check` and `pack` say of such a file.
pub(crate) const PROBLEM: &str = "made from your own game by mod data or mod catalog (or saved or exported from a file \
                                  that was), which must never be in a mod's folder, a package or a repository: delete \
                                  it, or in Blender take the game's object, material, picture or clip out and save or \
                                  export again (your stand-ins stay; the catalog itself is kept outside the mod)";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Scratch;

    #[test]
    fn the_output_is_found_anywhere_in_the_folder_but_node_modules() {
        let s = Scratch::new("gamedata");
        let doc = format!("{{\"v\": 1, \"notice\": \"{NOTICE}\", \"actors\": []}}");
        s.write("notes/names.json", &doc);
        s.write(".hidden/copy.json", &doc);
        s.write("node_modules/x/names.json", &doc);
        s.write("src/main.ts", "export {};\n");
        assert_eq!(files(s.path()), [".hidden/copy.json", "notes/names.json"]);
    }

    #[test]
    fn a_marked_file_is_refused_wherever_it_lies_whatever_its_name() {
        let s = Scratch::new("gamedata-mark");
        // (its mark across two of the pieces read, as a big file's can be)
        let mut big = vec![b'x'; (1 << 16) - 5];
        big.extend_from_slice(marked("Pot").as_bytes());
        s.write("assets/mine.GLB", &big);
        s.write("art/room.blend", format!("BLENDER{ASSET}\0"));
        s.write("art/room.blend1", format!("BLENDER{ASSET}\0"));
        // (two frames, the mark in the second, then an index to skip, as Blender's Compress writes)
        let pack = |b: &[u8]| ruzstd::encoding::compress_to_vec(b, ruzstd::encoding::CompressionLevel::Fastest);
        let mut packed = pack(b"BLENDER");
        packed.extend(pack(marked("Pot").as_bytes()));
        packed.extend_from_slice(&[0x5E, 0x2A, 0x4D, 0x18, 1, 0, 0, 0, 0]);
        s.write("art/packed.blend", &packed);
        s.write("art/own.blend", pack(b"BLENDER my own"));
        s.write("art/cut.blend", &packed[..6]);
        s.write("assets/own.glb", "glTF my own longshot_catalo");
        s.write("tools/show.py", format!("KEY = \"{ASSET}\"\n"));
        s.write("README.md", format!("never ship {ASSET}\n"));
        assert_eq!(files(s.path()), ["art/packed.blend", "art/room.blend", "art/room.blend1", "assets/mine.GLB"]);
    }

    #[test]
    fn a_catalog_folder_is_refused_whole() {
        let s = Scratch::new("gamedata-catalog");
        s.write("catalog/index.json", format!("{{\"catalog\": 1, \"notice\": \"{NOTICE}\"}}"));
        s.write("catalog/game/models/Obj_Pot_A_01.glb", "glTF");
        s.write("catalog/game/textures/Pot_Alb.png", "png");
        s.write("src/main.ts", "export {};\n");
        assert_eq!(
            files(s.path()),
            ["catalog/game/models/Obj_Pot_A_01.glb", "catalog/game/textures/Pot_Alb.png", "catalog/index.json"]
        );
    }

    /// A `.blend` of the examples holds no folder of its maker's PC (Blender notes the last one its File Browser showed),
    /// which can show a user's name.
    #[test]
    fn no_example_blend_holds_a_home_folder() {
        use std::path::PathBuf;

        fn blends(dir: &Path, out: &mut Vec<PathBuf>) {
            for p in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
                if p.is_dir() {
                    blends(&p, out);
                } else if p.extension().is_some_and(|e| e.to_string_lossy().starts_with("blend")) {
                    out.push(p);
                }
            }
        }
        let unpacked = |bytes: &[u8]| {
            let (mut rest, mut all) = (bytes, Vec::new());
            while let Ok(mut frame) = ruzstd::decoding::StreamingDecoder::new(&mut rest) {
                frame.read_to_end(&mut all).unwrap();
            }
            all
        };
        // (also what is left of a path whose start was emptied: the field is saved at its whole length)
        let home = regex::bytes::Regex::new(r"(?i-u)[/\\\x00](home|users)[/\\]+[^/\\\x00]").unwrap();
        let paths = [r"/home/a", "/Users/a", r"C:\Users\a", "c:/users/a", "\0home/a", "\0:\\Users\\a"];
        assert!(paths.iter().all(|p| home.is_match(p.as_bytes())));
        let mut files = Vec::new();
        blends(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/modding/examples"), &mut files);
        assert!(files.len() >= 2, "{files:?}");
        for p in files {
            let bytes = std::fs::read(&p).unwrap();
            let bytes = if bytes.starts_with(&ZSTD) { unpacked(&bytes) } else { bytes };
            assert!(bytes.starts_with(b"BLENDER"), "{}: not a .blend", p.display());
            assert!(!home.is_match(&bytes), "{} holds a home folder: clear its File Browser's", p.display());
        }
    }
}
