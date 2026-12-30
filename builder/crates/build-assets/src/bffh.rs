//! The game's layouts (BFFH, the screens' panes, several in one `.blarc`), read where their bytes lie: each copy of a
//! layout by its name, and its tables of named records.

/// The number at `at`: `None` past the end.
pub fn f32_at(d: &[u8], at: usize) -> Option<f32> {
    Some(f32::from_le_bytes(d.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// The number at `at`: `None` past the end.
pub fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// The offset at `at` (8 bytes): `None` past the end.
pub fn u64_at(d: &[u8], at: usize) -> Option<usize> {
    Some(u64::from_le_bytes(d.get(at..at.checked_add(8)?)?.try_into().ok()?) as usize)
}

fn find(hay: &[u8], needle: &[u8], from: usize, to: usize) -> Option<usize> {
    hay.get(from..to)?.windows(needle.len()).position(|w| w == needle).map(|i| from + i)
}

/// The (start, end) of each BFFH layout in the archive that is the layout `name`.
pub fn layout_copies(blarc: &[u8], name: &str) -> Vec<(usize, usize)> {
    let mut starts = Vec::new();
    let mut at = 0;
    while let Some(i) = find(blarc, b"BFFH", at, blarc.len()) {
        starts.push(i);
        at = i + 4;
    }
    let mut mark = vec![0];
    mark.extend_from_slice(name.as_bytes());
    mark.extend_from_slice(b"\0RootPane\0");
    let ends: Vec<usize> = starts.iter().skip(1).copied().chain(std::iter::once(blarc.len())).collect();
    starts.into_iter().zip(ends).filter(|&(a, z)| find(blarc, &mark, a, z).is_some_and(|i| i > 0)).collect()
}

/// A BFFH layout's panes: (name, its record's offset); the header gives the names' table (+0x118), the records' table
/// (+0x120) and the count (+0x130).
pub fn layout_panes(lay: &[u8]) -> Option<Vec<(String, usize)>> {
    layout_table(lay, 0x118, 0x120, 0x130)
}

/// One of a BFFH layout's tables of named records: (name, its record's offset), from where the header has the names'
/// table, the records' and their count.
pub fn layout_table(lay: &[u8], names: usize, recs: usize, count: usize) -> Option<Vec<(String, usize)>> {
    let (names, recs, n) = (u64_at(lay, names)?, u64_at(lay, recs)?, u32_at(lay, count)? as usize);
    // (each record is 8 bytes of each table: no more of them than the layout holds)
    let n = n.min(lay.len() / 8);
    let mut out = Vec::with_capacity(n);
    for k in 0..n {
        let name = u64_at(lay, names.checked_add(8 * k)?)?;
        let end = lay.get(name..)?.iter().position(|&b| b == 0)? + name;
        out.push((String::from_utf8_lossy(&lay[name..end]).into_owned(), u64_at(lay, recs.checked_add(8 * k)?)?));
    }
    Some(out)
}
