//! A sound archive's (BARS) assets: their names, what `content.read`'s sound list and `mod data` give of a `.bars`
//! file, and their sounds.

fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// A sound archive's asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset<'a> {
    /// Its name; empty when its metadata has none.
    pub name: String,
    /// Its sound (a BWAV), up to where the archive's next part starts: `None` when the archive has none for it.
    pub sound: Option<&'a [u8]>,
}

/// The names of a sound archive's (BARS) assets, in its order: those of [`assets`] that have one.
pub fn names(b: &[u8]) -> Result<Vec<String>, String> {
    Ok(assets(b)?.into_iter().map(|a| a.name).filter(|n| !n.is_empty()).collect())
}

/// A sound archive's (BARS) assets, in its order (host/audio_source.h's table: a count at 0xc, that many name hashes,
/// then that many {AMTA offset, BWAV offset} pairs; each asset's name the last run of 4 or more name characters of its
/// AMTA block, the block bounded by the next one).
pub fn assets(b: &[u8]) -> Result<Vec<Asset<'_>>, String> {
    let n = b.len();
    if n < 0x10 || &b[..4] != b"BARS" || b[8..10] != [0xff, 0xfe] {
        return Err("not a sound archive (BARS)".into());
    }
    let count = u32_at(b, 0x0c) as usize;
    if count > (n - 0x10) / 12 {
        return Err("its table does not fit".into());
    }
    let pairs = 0x10 + 4 * count;
    let part = |i: usize, h: usize| u32_at(b, pairs + 8 * i + 4 * h) as usize;
    for i in 0..count {
        let amta = part(i, 0);
        if amta > n - 12 || &b[amta..amta + 4] != b"AMTA" {
            return Err("an asset's metadata lies outside it".into());
        }
    }
    // (each part ends where the next one starts, or with the archive)
    let mut starts: Vec<usize> = (0..count).flat_map(|i| [part(i, 0), part(i, 1)]).filter(|&at| at < n).collect();
    starts.sort_unstable();
    let next = |at: usize| starts.get(starts.partition_point(|&s| s <= at)).copied().unwrap_or(n);
    let asset = |i: usize| {
        let (amta, bwav) = (part(i, 0), part(i, 1));
        let size = u32_at(b, amta + 8) as usize;
        let end = if size < 12 || size > n - amta { n } else { amta + size };
        let sound = b.get(bwav..next(bwav).max(bwav)).filter(|s| s.starts_with(b"BWAV"));
        Asset { name: asset_name(&b[amta..end.min(next(amta))]), sound }
    };
    Ok((0..count).map(asset).collect())
}

/// An asset's name in its AMTA block: the last run of 4 or more name characters (A-Z a-z 0-9 _ - .), past the magic.
fn asset_name(amta: &[u8]) -> String {
    let is_name = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'-' || c == b'.';
    let (mut best, mut run) = (None, 0usize);
    for i in 4..=amta.len() {
        if i < amta.len() && is_name(amta[i]) {
            run += 1;
            continue;
        }
        if run >= 4 {
            best = Some((i - run, run.min(127)));
        }
        run = 0;
    }
    best.map(|(at, len)| String::from_utf8_lossy(&amta[at..at + len]).into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bars(names: &[&str]) -> Vec<u8> {
        let count = names.len();
        let mut b = Vec::new();
        b.extend_from_slice(b"BARS");
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&[0xff, 0xfe, 0, 0]);
        b.extend_from_slice(&(count as u32).to_le_bytes());
        b.extend(std::iter::repeat_n(0u8, 4 * count));
        let table = b.len();
        b.extend(std::iter::repeat_n(0u8, 8 * count));
        for (i, name) in names.iter().enumerate() {
            let at = b.len() as u32;
            let mut block = b"AMTA".to_vec();
            block.extend_from_slice(&[0; 4]);
            let size = (12 + 4 + name.len() + 1) as u32;
            block.extend_from_slice(&size.to_le_bytes());
            block.extend_from_slice(&[1, 2, 3, 4]);
            block.extend_from_slice(name.as_bytes());
            block.push(0);
            b.extend_from_slice(&block);
            b[table + 8 * i..table + 8 * i + 4].copy_from_slice(&at.to_le_bytes());
            b[table + 8 * i + 4..table + 8 * i + 8].copy_from_slice(&u32::MAX.to_le_bytes());
        }
        b
    }

    #[test]
    fn a_sound_archives_names_are_read() {
        assert_eq!(names(&bars(&["SE_Bomb", "BGM_Field"])).unwrap(), ["SE_Bomb", "BGM_Field"]);
        assert!(names(b"BARS").is_err());
        assert!(names(&[0u8; 32]).is_err());
    }

    #[test]
    fn a_sound_archives_sounds_end_where_the_next_part_starts() {
        let mut b = bars(&["SE_Bomb", "SE_Door", "SE_Lost"]);
        let pairs = 0x10 + 4 * 3;
        let mut put = |i: usize, sound: &[u8]| {
            let at = b.len() as u32;
            b[pairs + 8 * i + 4..pairs + 8 * i + 8].copy_from_slice(&at.to_le_bytes());
            b.extend_from_slice(sound);
        };
        put(0, b"BWAV-one");
        put(1, b"BWAV-the-other");
        let all = assets(&b).unwrap();
        let sounds: Vec<_> = all.iter().map(|a| (a.name.as_str(), a.sound)).collect();
        let want: [(&str, Option<&[u8]>); 3] =
            [("SE_Bomb", Some(b"BWAV-one")), ("SE_Door", Some(b"BWAV-the-other")), ("SE_Lost", None)];
        assert_eq!(sounds, want);
        // cut anywhere, or any byte of it changed: an error or other assets, never a panic
        for n in 0..b.len() {
            let _ = assets(&b[..n]);
            for v in [0, 0x7f, 0xff] {
                let mut bad = b.clone();
                bad[n] = v;
                let _ = assets(&bad);
            }
        }
    }
}
