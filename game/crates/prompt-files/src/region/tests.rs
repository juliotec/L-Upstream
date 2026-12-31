//! The prompts' files changed where the game keeps them (was `tests/test_prompts_live.py` over `host/prompts.c`'s
//! `put_runs` and `hos_prompts_pool_gone`), in the stand-in host's guest memory.

use std::sync::Arc;

use host_sys::fake;

use super::*;

const N: usize = 4096;
const AT: u64 = 0x10_2000;

/// The game's file (4096 bytes of i * 7) and a base of all of it.
fn game() -> (Vec<u8>, Arc<Base>) {
    let game: Vec<u8> = (0..N).map(|i| (i * 7) as u8).collect();
    let mut b = b"HPBS".to_vec();
    b.extend(1u32.to_le_bytes());
    b.extend((N as u64).to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend(1u32.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend((N as u32).to_le_bytes());
    b.extend(&game);
    (game, Arc::new(Base::parse(b).expect("a base")))
}

fn run(off: u32, idx: u32, data: &[u8]) -> Run<'_> {
    Run { off, idx, data }
}

#[test]
fn a_change_puts_the_game_s_bytes_back_and_writes_its_runs_in_order() {
    fake::reset();
    fake::map(0x10_1000, 0x10000);
    let (game, src) = game();
    let mut window = game.clone();
    window[100..116].fill(0xAA);
    fake::write(AT, &window);
    let mut l = Region { src: Some(src), base: AT, lo: AT, hi: AT + N as u64, ..Region::default() };
    let aa = [0xAA; 16];
    l.keep_ranges(&[run(100, 0, &aa)]);
    // (the change: 0xBB at 200 (8), then 0xCC at 204 (8) over its end, and a run past the file's range)
    let (bb, cc) = ([0xBB; 8], [0xCC; 8]);
    let put = l.put_runs(&[run(200, 0, &bb), run(204, 1, &cc), run(N as u32 + 10, 2, &bb)]);
    assert_eq!(put, Put { written: 2, put_back: 1, outside: 1 });
    let now = fake::read(AT, N + 32);
    assert_eq!(&now[100..116], &game[100..116], "the game's own bytes back");
    assert_eq!(&now[200..204], &bb[..4]);
    assert_eq!(&now[204..212], &cc, "the later run over the earlier");
    assert_eq!(&now[..100], &game[..100]);
    assert_eq!(&now[212..N], &game[212..]);
    assert_eq!(now[N + 10], 0, "past the range: not written");
    assert_eq!(fake::marks(), vec![(AT + 100, 16), (AT + 200, 8), (AT + 204, 8)], "each write marked");
    assert_eq!(l.ranges, vec![(200, 8), (204, 8)], "the one not written: not kept");

    // (guarded: the game made a pointer at 300; a run over it is left alone, one beside it written)
    l.guarded = true;
    fake::write(AT + 300, &[0x7f; 8]);
    let put = l.put_runs(&[run(296, 0, &bb), run(400, 1, &cc)]);
    assert_eq!(put, Put { written: 1, put_back: 2, outside: 1 });
    let now = fake::read(AT, N);
    assert_eq!(&now[200..212], &game[200..212], "the change before: the game's bytes back");
    assert_eq!((now[296], now[300]), (game[296], 0x7f));
    assert_eq!(&now[400..408], &cc);
    assert_eq!(l.ranges, vec![(400, 8)]);

    // (the next change puts back only what was written: the game's pointer stays)
    let put = l.put_runs(&[run(N as u32 + 10, 0, &bb)]);
    assert_eq!((put.outside, put.put_back), (1, 1));
    let now = fake::read(AT, N);
    assert_eq!(now[300], 0x7f);
    assert_eq!(&now[400..408], &game[400..408]);

    // (the memory let go (base 0): nothing written, not even at a run's offset from 0)
    let before = fake::read(0x10_1000, 0x10000);
    l.base = 0;
    let put = l.put_runs(&[run(0x10_1000, 0, &bb)]);
    assert_eq!(put, Put::default());
    assert_eq!(fake::read(0x10_1000, 0x10000), before);
}
