//! The game's atlas of grass patches: where they are, a tile of up to 256 at a time.

use game_renderer::{Buffer, Work, left, max_groups, read_game};

use super::population::MOST_IN_A_PATCH;

/// The atlas as the shader reads it.
#[derive(Clone, Copy, Debug)]
pub struct Terrain {
    pub buffer: Buffer,
    pub tiles: u32,
}

/// The one a pools' program reads, whose address is at an address in its constants. `None`: it is no atlas this knows.
pub fn read(work: &Work<'_>) -> Option<Terrain> {
    const HEADER_WORDS: u64 = 8;
    let table = work.address(0, 0x40);
    let mut at = [0; 2];
    if table == 0 || !read_game(table, &mut at) {
        return None;
    }
    let at = u64::from(at[0]) | u64::from(at[1]) << 32;
    let mut header = [0; 2];
    if at & 3 != 0 || left(at) < 8 || !read_game(at, &mut header) {
        return None;
    }
    let [kind, tiles] = header;
    if kind != 4 || tiles == 0 || tiles > max_groups() {
        return None;
    }
    // (after the header an origin a tile, then where each tile's patches begin and, last, how many there are: three words
    // each)
    let tables = (HEADER_WORDS + 1 + 2 * u64::from(tiles)) * 4;
    let mut patches = [0];
    if tables > left(at) || !read_game(at + tables - 4, &mut patches) {
        return None;
    }
    let bytes = tables + 12 * u64::from(patches[0]);
    if u64::from(patches[0]) > 256 * u64::from(tiles) || patches[0] > u32::MAX / MOST_IN_A_PATCH || bytes > left(at) {
        return None;
    }
    Some(Terrain { buffer: Buffer::game(at, bytes, false)?, tiles })
}
