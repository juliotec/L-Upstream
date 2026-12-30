//! Match only the indexed launcher and chain draws in this installation.
//! Read once on a successful request for extra Longshot reach. No model bytes
//! or identifiers are stored on disk or supplied by the script.
use content::assets::bfres;
use host_sys::romfs;

const FNV: u64 = 14_695_981_039_346_656_037;
const MAX_MODEL: usize = 32 << 20;
const MAX_ROWS: usize = 64;
type Row = [u64; 12];

fn fold(seed: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(seed, |h, &x| (h ^ u64::from(x)).wrapping_mul(1_099_511_628_211))
}

fn field<const N: usize>(data: &[u8], at: usize) -> Option<[u8; N]> {
    data.get(at..at.checked_add(N)?)?.try_into().ok()
}

fn word(data: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(field(data, at)?) as usize)
}

fn size(data: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32::from_le_bytes(field(data, at)?)).ok()
}

// Bound every pointer before adding the small, bounded record offsets.
fn pointer(data: &[u8], at: usize) -> Option<usize> {
    let n = usize::try_from(u64::from_le_bytes(field(data, at)?)).ok()?;
    (n != 0 && n < data.len()).then_some(n)
}

fn insert(rows: &mut Vec<Row>, row: Row) -> Option<()> {
    // Identical draws at two levels of detail are fine. Never choose between
    // different geometry roles or layouts for the same indexed positions.
    if let Some(old) = rows.iter().find(|r| r[..4] == row[..4]) {
        return (old[4..6] == row[4..6] && old[7..] == row[7..]).then_some(());
    }
    if rows.len() == MAX_ROWS {
        return None;
    }
    rows.push(row);
    Some(())
}

fn attribute(data: &[u8], vertex: usize, name: &[u8; 3], format: usize) -> Option<usize> {
    let start = pointer(data, vertex + 8)?;
    let mut found = None;
    for i in 0..usize::from(*data.get(vertex + 76)?) {
        let attr = start + i * 16;
        let label = pointer(data, attr)?;
        if word(data, label)? != 3 || field::<3>(data, label + 2)? != *name {
            continue;
        }
        if found.is_some() || word(data, attr + 8)? != format || word(data, attr + 14)? != 0 {
            return None;
        }
        found = Some(word(data, attr + 12)?);
    }
    found
}

// Match the renderer's sorted, distinct indexed vertices. Hash the six
// position bytes per vertex, independent of padding and unrelated attributes.
fn positions(indices: &[u8], width: usize, base: usize, vertices: &[u8], stride: usize, pos: usize) -> Option<u64> {
    if !matches!(width, 1 | 2 | 4)
        || !indices.len().is_multiple_of(width)
        || indices.is_empty()
        || stride == 0
        || !vertices.len().is_multiple_of(stride)
        || pos.checked_add(6)? > stride
    {
        return None;
    }
    let mut used = vec![false; vertices.len() / stride];
    for index in indices.chunks_exact(width) {
        let mut bytes = [0; 4];
        bytes[..width].copy_from_slice(index);
        let id = base.checked_add(usize::try_from(u32::from_le_bytes(bytes)).ok()?)?;
        *used.get_mut(id)? = true;
    }
    let mut hash = FNV;
    for (use_it, v) in used.into_iter().zip(vertices.chunks_exact(stride)) {
        if use_it {
            hash = fold(hash, &v[pos..pos + 6]);
        }
    }
    Some(hash)
}

fn model(data: &[u8], body: bool, rows: &mut Vec<Row>) -> Option<()> {
    if data.len() > MAX_MODEL {
        return None;
    }
    let data = data.get(..size(data, 28)?)?;
    // A companion resource can share the tool name without containing
    // a model. It has no draws. Keep rejecting ambiguous or broken models.
    let shapes = match bfres::shapes(data) {
        Ok(shapes) => shapes,
        Err(bfres::BfresError::Models { models: 0 }) => return Some(()),
        Err(_) => return None,
    };
    let table = pointer(data, pointer(data, 40)? + 40)?;
    let pool = size(data, pointer(data, 176)? + 8)?;
    if pool >= data.len() || shapes.len() > 4096 {
        return None;
    }
    let mut total_indices = 0u32;
    for (i, shape) in shapes.iter().enumerate() {
        let links = usize::from(shape.skin);
        if shape.lods.is_empty() || (body && shape.skinned.len() != 1) || (!body && links != 4) {
            continue;
        }
        if i > 15 || !(1..=4).contains(&links) || shape.lods.len() > 16 || !(1..=65536).contains(&shape.vertices) {
            return None;
        }
        let record = table + 96 * i;
        let v = pointer(data, record + 16)?;
        if *data.get(v + 77)? != 1 {
            return None;
        }
        let stride = size(data, pointer(data, v + 56)?)?;
        let pos = attribute(data, v, b"_p0", 0x1505)?;
        let bone = attribute(data, v, b"_i0", if links == 1 { 0x0203 } else { 0x0b03 })?;
        let weight = if links == 1 { 0 } else { attribute(data, v, b"_w0", 0x0b01)? };
        if !(1..=256).contains(&stride) || pos + 6 > stride || bone + links > stride || weight + links > stride {
            return None;
        }
        let start = pool.checked_add(size(data, v + 72)?)?;
        let vertices = data.get(start..start.checked_add(stride * shape.vertices as usize)?)?;
        let meshes = pointer(data, record + 24)?;
        for (lod, &count) in shape.lods.iter().enumerate() {
            total_indices = total_indices.checked_add(count)?;
            if total_indices > 1_000_000 {
                return None;
            }
            let at = meshes + 56 * lod + 32;
            let format = size(data, at + 8)?;
            if size(data, at + 4)? != 3 || format > 2 || !(12..=200000).contains(&count) {
                return None;
            }
            let start = pool.checked_add(size(data, at)?)?;
            let indices = data.get(start..start.checked_add((count as usize) << format)?)?;
            let hash = positions(indices, 1 << format, size(data, at + 16)?, vertices, stride, pos)?;
            insert(
                rows,
                [
                    u64::from(count),
                    format as u64,
                    fold(FNV, indices),
                    hash,
                    if body { 1 } else { 3 },
                    i as u64,
                    lod as u64,
                    pos as u64,
                    bone as u64,
                    weight as u64,
                    stride as u64,
                    links as u64,
                ],
            )?;
        }
    }
    Some(())
}

pub(super) fn catalog() -> Option<Vec<Row>> {
    let mut rows = Vec::new();
    let mut budget = 64 << 20;
    let mut remaining = 16usize;
    for file in romfs::list("Model")? {
        let name = file.name.to_ascii_lowercase();
        if file.is_dir
            || name.contains(['/', '\\'])
            || !(name.ends_with(".bfres.zs") || name.ends_with(".bfres"))
            || !name.contains("item")
            || !["hookshot", "longshot", "hook_shot", "long_shot", "grapple"].iter().any(|&s| name.contains(s))
        {
            continue;
        }
        let body = name.contains("body");
        if body == name.contains("chain") {
            continue;
        }
        remaining = remaining.checked_sub(1)?;
        let path = format!("Model/{}", file.name);
        let limit = MAX_MODEL.min(budget);
        let data = if name.ends_with(".zs") { romfs::read_zs(&path, limit)? } else { romfs::read(&path, limit)? };
        budget = budget.checked_sub(data.len())?;
        model(&data, body, &mut rows)?;
    }
    (rows.iter().any(|r| r[4] == 1) && rows.iter().any(|r| r[4] == 3)).then_some(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grapple_launcher_hashes_only_distinct_referenced_positions() {
        let vertices = [1, 2, 3, 4, 5, 6, 90, 91, 7, 8, 9, 10, 11, 12, 92, 93];
        let both = fold(fold(FNV, &vertices[..6]), &vertices[8..14]);
        assert_eq!(positions(&[1, 0, 1], 1, 0, &vertices, 8, 0), Some(both));
        assert_eq!(positions(&[0, 0, 1, 0], 2, 0, &vertices, 8, 0), Some(both));
        assert_eq!(positions(&[0; 4], 4, 1, &vertices, 8, 0), Some(fold(FNV, &vertices[8..14])));
        assert_eq!(positions(&[1], 1, 1, &vertices, 8, 0), None);
        assert_eq!(positions(&[0], 2, 0, &vertices, 8, 0), None);
        assert_eq!(positions(&[0], 1, 0, &vertices, 8, 3), None);
        assert!(model(&[0; 256], true, &mut Vec::new()).is_none());
    }

    #[test]
    fn grapple_launcher_refuses_ambiguous_parts_and_excess_rows() {
        let mut rows = Vec::new();
        let mut row = [1; 12];
        insert(&mut rows, row).unwrap();
        row[6] = 2;
        insert(&mut rows, row).unwrap();
        assert_eq!(rows.len(), 1);
        row[4] = 3;
        assert!(insert(&mut rows, row).is_none());
        for i in 2..=MAX_ROWS {
            row[0] = i as u64;
            insert(&mut rows, row).unwrap();
        }
        row[0] += 1;
        assert!(insert(&mut rows, row).is_none());
    }

    #[test]
    fn grapple_launcher_skips_only_empty_model_lists() {
        let mut data = bfres::make::bfres("test", "file", &[], &["base"], 0);
        let mut rows = vec![[1; 12]];
        data[0xDC] = 0;
        model(&data, false, &mut rows).expect("a container with no models must not discard the launcher");
        assert_eq!(rows, vec![[1; 12]]);
        data[0xDC] = 2;
        assert!(model(&data, false, &mut rows).is_none());
        data[0xDC] = 0;
        data[0] = 0;
        assert!(model(&data, false, &mut rows).is_none());
    }

    #[test]
    fn grapple_launcher_reads_a_generated_skin_and_rejects_an_invalid_index() {
        use bfres::make::{MadeShape, bfres as empty, with_shapes};

        // An artificial one-triangle mesh repeated four times. Put the
        // vertex streams after the test kit's shape and skeleton tables.
        for (skin, body, expected) in [(1, true, 1), (4, false, 3)] {
            let item = MadeShape { name: "test", material: 0, bone: 0, vertices: 3, skin, lods: &[12], skinned: &[0] };
            let mut data = with_shapes(empty("model", "file", &[], &["base"], 0), "test", &[item]);
            let record = pointer(&data, pointer(&data, 40).unwrap() + 40).unwrap();
            let vertex = pointer(&data, record + 16).unwrap();
            let info = data.len();
            let attrs = info + 16;
            let stride = attrs + 48;
            let pool = stride + 32;
            data.resize(pool + 24 + 3 * 16, 0);
            let len = data.len() as u32;
            data[28..32].copy_from_slice(&len.to_le_bytes());
            data[176..184].copy_from_slice(&(info as u64).to_le_bytes());
            data[info + 8..info + 12].copy_from_slice(&(pool as u32).to_le_bytes());
            data[vertex + 8..vertex + 16].copy_from_slice(&(attrs as u64).to_le_bytes());
            data[vertex + 56..vertex + 64].copy_from_slice(&(stride as u64).to_le_bytes());
            data[stride] = 16;
            data[vertex + 72] = 24;
            data[vertex + 76] = 3;
            data[vertex + 77] = 1;
            let joints = if body { 0x0203 } else { 0x0b03 };
            for (i, (name, fmt, offset)) in
                [(b"_p0", 0x1505_u16, 0), (b"_i0", joints, 8), (b"_w0", 0x0b01, 12)].into_iter().enumerate()
            {
                let key = stride + 8 + i * 8;
                data[key] = 3;
                data[key + 2..key + 5].copy_from_slice(name);
                let a = attrs + 16 * i;
                data[a..a + 8].copy_from_slice(&(key as u64).to_le_bytes());
                data[a + 8..a + 10].copy_from_slice(&fmt.to_le_bytes());
                data[a + 12] = offset;
            }
            for i in 0..12 {
                data[pool + i * 2] = (i % 3) as u8;
            }
            let mut rows = Vec::new();
            model(&data, body, &mut rows).unwrap();
            assert_eq!(rows.len(), 1);
            let row = rows[0];
            assert_eq!(row[0..2], [12, 1]);
            assert_eq!(row[2], fold(FNV, &data[pool..pool + 24]));
            assert_eq!(row[3], fold(FNV, &[0; 18]));
            assert_eq!(row[4], expected);
            assert_eq!(row[10..], [16, u64::from(skin)]);
            data[pool] = 3;
            assert!(model(&data, body, &mut Vec::new()).is_none());
        }
    }
}
