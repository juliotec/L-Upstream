//! BC6H, the block format of bright-light pictures (skies, lights), decoded by the BPTC specification's
//! rules: each 16-byte block is 4x4 pixels, red, green and blue, one or two pairs of end colours and a weight a pixel.

use crate::assets::bfres::half_to_f32;

/// Where each header bit goes, by mode (its number, the bits of its first end and of the others' red, green and blue),
/// in the block's order after the mode's own bits: a colour (`r`, `g`, `b`), an end (`w`, `x`, `y`, `z`) and its bits,
/// `hi:lo` read from the lowest up, `lo:hi` from the highest down.
const FIELDS: [(u8, [u8; 4], &str); 14] = [
    (
        0,
        [10, 5, 5, 5],
        "gy4 by4 bz4 rw9:0 gw9:0 bw9:0 rx4:0 gz4 gy3:0 gx4:0 bz0 gz3:0 bx4:0 bz1 by3:0 ry4:0 bz2 rz4:0 bz3",
    ),
    (
        1,
        [7, 6, 6, 6],
        "gy5 gz4 gz5 rw6:0 bz0 bz1 by4 gw6:0 by5 bz2 gy4 bw6:0 bz3 bz5 bz4 rx5:0 gy3:0 gx5:0 gz3:0 bx5:0 by3:0 ry5:0 rz5:0",
    ),
    (
        2,
        [11, 5, 4, 4],
        "rw9:0 gw9:0 bw9:0 rx4:0 rw10 gy3:0 gx3:0 gw10 bz0 gz3:0 bx3:0 bw10 bz1 by3:0 ry4:0 bz2 rz4:0 bz3",
    ),
    (
        6,
        [11, 4, 5, 4],
        "rw9:0 gw9:0 bw9:0 rx3:0 rw10 gz4 gy3:0 gx4:0 gw10 gz3:0 bx3:0 bw10 bz1 by3:0 ry3:0 bz0 bz2 rz3:0 gy4 bz3",
    ),
    (
        10,
        [11, 4, 4, 5],
        "rw9:0 gw9:0 bw9:0 rx3:0 rw10 by4 gy3:0 gx3:0 gw10 bz0 gz3:0 bx4:0 bw10 by3:0 ry3:0 bz1 bz2 rz3:0 bz4 bz3",
    ),
    (
        14,
        [9, 5, 5, 5],
        "rw8:0 by4 gw8:0 gy4 bw8:0 bz4 rx4:0 gz4 gy3:0 gx4:0 bz0 gz3:0 bx4:0 bz1 by3:0 ry4:0 bz2 rz4:0 bz3",
    ),
    (
        18,
        [8, 6, 5, 5],
        "rw7:0 gz4 by4 gw7:0 bz2 gy4 bw7:0 bz3 bz4 rx5:0 gy3:0 gx4:0 bz0 gz3:0 bx4:0 bz1 by3:0 ry5:0 rz5:0",
    ),
    (
        22,
        [8, 5, 6, 5],
        "rw7:0 bz0 by4 gw7:0 gy5 gy4 bw7:0 gz5 bz4 rx4:0 gz4 gy3:0 gx5:0 gz3:0 bx4:0 bz1 by3:0 ry4:0 bz2 rz4:0 bz3",
    ),
    (
        26,
        [8, 5, 5, 6],
        "rw7:0 bz1 by4 gw7:0 by5 gy4 bw7:0 bz5 bz4 rx4:0 gz4 gy3:0 gx4:0 bz0 gz3:0 bx5:0 by3:0 ry4:0 bz2 rz4:0 bz3",
    ),
    (
        30,
        [6, 6, 6, 6],
        "rw5:0 gz4 bz0 bz1 by4 gw5:0 gy5 by5 bz2 gy4 bw5:0 gz5 bz3 bz5 bz4 rx5:0 gy3:0 gx5:0 gz3:0 bx5:0 by3:0 ry5:0 rz5:0",
    ),
    (3, [10, 10, 10, 10], "rw9:0 gw9:0 bw9:0 rx9:0 gx9:0 bx9:0"),
    (7, [11, 9, 9, 9], "rw9:0 gw9:0 bw9:0 rx8:0 rw10 gx8:0 gw10 bx8:0 bw10"),
    (11, [12, 8, 8, 8], "rw9:0 gw9:0 bw9:0 rx7:0 rw10:11 gx7:0 gw10:11 bx7:0 bw10:11"),
    (15, [16, 4, 4, 4], "rw9:0 gw9:0 bw9:0 rx3:0 rw10:15 gx3:0 gw10:15 bx3:0 bw10:15"),
];

/// Which of the two pairs each pixel is of, a bit a pixel, for the 32 shapes.
const SHAPES: [u16; 32] = [
    0xCCCC, 0x8888, 0xEEEE, 0xECC8, 0xC880, 0xFEEC, 0xFEC8, 0xEC80, 0xC800, 0xFFEC, 0xFE80, 0xE800, 0xFFE8, 0xFF00,
    0xFFF0, 0xF000, 0xF710, 0x008E, 0x7100, 0x08CE, 0x008C, 0x7310, 0x3100, 0x8CCE, 0x088C, 0x3110, 0x6666, 0x366C,
    0x17E8, 0x0FF0, 0x718E, 0x399C,
];
/// The second pair's first pixel, whose weight is a bit short, by shape.
const ANCHORS: [u8; 32] =
    [15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 2, 8, 2, 2, 8, 8, 15, 2, 8, 2, 2, 8, 8, 2, 2];
const WEIGHTS3: [i32; 8] = [0, 9, 18, 27, 37, 46, 55, 64];
const WEIGHTS4: [i32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

/// The 16 pixels of a block, rows top first, each red, green and blue (1: a screen's white; a light has more). `signed`:
/// the format's signed form. A block of a mode the format keeps for later is black.
#[must_use]
pub fn block(b: &[u8; 16], signed: bool) -> [[f32; 3]; 16] {
    halves(b, signed).map(|px| px.map(half_to_f32))
}

/// [`block`], as the half floats the format makes.
fn halves(b: &[u8; 16], signed: bool) -> [[u16; 3]; 16] {
    let bits = u128::from_le_bytes(*b);
    let mut at = 0;
    let mut take = |n: u32| {
        let v = (bits >> at) & ((1 << n) - 1);
        at += n;
        v as i32
    };
    let mut mode = take(2) as u8;
    if mode > 1 {
        mode |= (take(3) as u8) << 2;
    }
    let mut out = [[0u16; 3]; 16];
    let Some(&(_, size, fields)) = FIELDS.iter().find(|f| f.0 == mode) else { return out };
    // (the ends w, x, y and z, three colours each)
    let mut ends = [[0i32; 3]; 4];
    for field in fields.split(' ') {
        let (which, range) = field.split_at(2);
        let which = which.as_bytes();
        let colour = usize::from(which[0] != b'r') + usize::from(which[0] == b'b');
        let (first, last) = range.split_once(':').unwrap_or((range, range));
        let (first, last) = (first.parse::<u32>().unwrap_or(0), last.parse::<u32>().unwrap_or(0));
        let n = first.abs_diff(last) + 1;
        let v = take(n);
        let v = if first < last { (0..n).map(|i| ((v >> i) & 1) << (last - i)).sum::<i32>() } else { v << last };
        ends[usize::from(which[1] - b'w')][colour] |= v;
    }
    let two = mode & 3 != 3;
    let shape = if two { take(5) as usize } else { 0 };
    let sign = |v: i32, n: u8| (v << (32 - u32::from(n))) >> (32 - u32::from(n));
    let whole = size[0];
    for c in 0..3 {
        if signed {
            ends[0][c] = sign(ends[0][c], whole);
        }
        let first = ends[0][c];
        for end in ends.iter_mut().skip(1) {
            // (the modes 3 and 30 hold the ends themselves, the others how far each is from the first)
            if mode != 3 && mode != 30 {
                let v = (first + sign(end[c], size[c + 1])) & ((1 << whole) - 1);
                end[c] = if signed { sign(v, whole) } else { v };
            } else if signed {
                end[c] = sign(end[c], size[c + 1]);
            }
        }
    }
    let ends = ends.map(|end| end.map(|v| widened(v, whole, signed)));
    for (i, px) in out.iter_mut().enumerate() {
        let pair = if two { usize::from((SHAPES[shape] >> i) & 1) * 2 } else { 0 };
        let anchor = i == 0 || (two && i == usize::from(ANCHORS[shape]));
        let k = take(if two { 3 } else { 4 } - u32::from(anchor)) as usize;
        let w = if two { WEIGHTS3[k] } else { WEIGHTS4[k] };
        for (c, out) in px.iter_mut().enumerate() {
            let v = (ends[pair][c] * (64 - w) + ends[pair + 1][c] * w + 32) >> 6;
            *out = match v {
                _ if !signed => ((v * 31) >> 6) as u16,
                ..0 => 0x8000 | ((-v * 31) >> 5) as u16,
                _ => ((v * 31) >> 5) as u16,
            };
        }
    }
    out
}

/// An end colour of `n` bits as one of 16.
fn widened(v: i32, n: u8, signed: bool) -> i32 {
    if n >= 16 {
        return v;
    }
    if !signed {
        return match v {
            0 => 0,
            _ if v == (1 << n) - 1 => 0xFFFF,
            _ => ((v << 16) + 0x8000) >> n,
        };
    }
    let wide = match v.abs() {
        0 => 0,
        a if a >= (1 << (n - 1)) - 1 => 0x7FFF,
        a => ((a << 15) + 0x4000) >> (n - 1),
    };
    if v < 0 { -wide } else { wide }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mode_s_header_fills_each_end_once() {
        for (mode, size, fields) in FIELDS {
            let mut seen = std::collections::BTreeSet::new();
            for f in fields.split(' ') {
                let (a, b) = f[2..].split_once(':').unwrap_or((&f[2..], &f[2..]));
                let (a, b): (u8, u8) = (a.parse().unwrap(), b.parse().unwrap());
                for bit in a.min(b)..=a.max(b) {
                    assert!(seen.insert((f[..2].to_owned(), bit)), "mode {mode}: {f} twice");
                }
            }
            let two = mode & 3 != 3;
            let ends: usize = size[1..].iter().map(|n| usize::from(*n)).sum();
            assert_eq!(seen.len(), usize::from(size[0]) * 3 + ends * if two { 3 } else { 1 }, "mode {mode}");
            let header = seen.len() + if mode > 1 { 5 } else { 2 } + if two { 5 } else { 0 };
            assert_eq!(header, if two { 82 } else { 65 }, "mode {mode}");
        }
    }

    #[test]
    fn a_flat_block_is_one_colour_and_a_kept_mode_is_black() {
        // (mode 3: red's two ends at their most, green's and blue's 0, every weight 0)
        let b = (3u128 | (0x3FF << 5) | (0x3FF << 35)).to_le_bytes();
        assert_eq!(halves(&b, false), [[0x7BFF, 0, 0]; 16]);
        assert_eq!(block(&b, false), [[65504.0, 0.0, 0.0]; 16]);
        for kept in [0x13u8, 0x17, 0x1B, 0x1F] {
            let mut b = [0xFF; 16];
            b[0] = kept;
            assert_eq!(block(&b, false), [[0.0; 3]; 16], "{kept:#x}");
        }
    }
}
