//! Runs of bytes to write over one of the game's files, in the files the prompts leave for the game
//! (`textures.bin`, `ring.bin`): a magic, `u32` count, then each entry's 4 bytes and its runs.

use crate::texture::Run;

/// `runs` without those that reach past a file of `len` bytes (the host writes a run where the game's file is).
pub fn keep_within(runs: &mut Vec<Run>, len: usize) {
    runs.retain(|(o, v)| o.checked_add(v.len()).is_some_and(|end| end <= len));
}

/// Runs as `u32 count`, then each `u32 offset, u32 length, the bytes`.
pub fn put_runs(out: &mut Vec<u8>, runs: &[Run]) {
    out.extend_from_slice(&(runs.len() as u32).to_le_bytes());
    for (off, data) in runs {
        out.extend_from_slice(&(*off as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
    }
}

/// A file's runs' ranges (`textures.bin`, `ring.bin`: a magic, u32 count, then each entry's 4 bytes, u32 runs and the
/// runs).
pub fn run_ranges(bin: &[u8]) -> Vec<(usize, usize)> {
    let u32_at = |at: usize| {
        bin.get(at..at.checked_add(4)?).map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")) as usize)
    };
    let mut out = Vec::new();
    let Some(count) = u32_at(4) else { return out };
    let mut at = 8;
    for _ in 0..count {
        let Some(nr) = u32_at(at + 4) else { break };
        at += 8;
        for _ in 0..nr {
            let (Some(off), Some(len)) = (u32_at(at), u32_at(at + 4)) else { return out };
            out.push((off, len));
            at += 8 + len;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_past_the_file_are_left_out() {
        let mut runs: Vec<Run> = vec![(0, vec![1; 4]), (96, vec![2; 4]), (98, vec![3; 4]), (usize::MAX, vec![4])];
        keep_within(&mut runs, 100);
        assert_eq!(runs, [(0, vec![1; 4]), (96, vec![2; 4])]);
    }

    #[test]
    fn a_bin_s_ranges() {
        let mut bin = b"HPTX".to_vec();
        bin.extend(1u32.to_le_bytes());
        bin.extend([0xff, 0, 0, 0]);
        bin.extend(2u32.to_le_bytes());
        for (off, data) in [(64u32, &b"ab"[..]), (900, b"xyz")] {
            bin.extend(off.to_le_bytes());
            bin.extend((data.len() as u32).to_le_bytes());
            bin.extend(data);
        }
        assert_eq!(run_ranges(&bin), [(64, 2), (900, 3)]);
    }
}
