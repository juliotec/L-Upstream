use super::*;

const RET: u32 = 0xd65f_03c0;
const MOV_SP_X2: u32 = 0x9100_005f;
const STR_X29_X0: u32 = 0xf900_001d;
const LDR_X2_X1: u32 = 0xf940_0022;
/// The end of the function before.
const BEFORE: [u32; 2] = [0x9400_0001, RET];

/// stp (or ldp) of each pair of X19 to X30, then of D8 to D15, from `base`.
fn pairs(load: bool, base: u32) -> Vec<u32> {
    let op = |kind: u32, r: u32, i: u32| kind | u32::from(load) << 22 | i << 16 | (r + 1) << 10 | base << 5 | r;
    let x = (19..31).step_by(2).enumerate().map(|(i, r)| op(0xa900_0000, r, i as u32));
    let d = (8..16).step_by(2).enumerate().map(|(i, r)| op(0x6d00_0000, r, 6 + i as u32));
    x.chain(d).collect()
}

/// The registers kept on the stack, sp by X29 in the first argument's place, the second's sp taken, and all back.
pub(crate) fn change() -> Vec<u32> {
    [pairs(false, 31), vec![STR_X29_X0, LDR_X2_X1, MOV_SP_X2], pairs(true, 31), vec![RET]].concat()
}

/// What is found in a main module of what is before, then `function`: at its first instruction, 0x1000.
fn found_in(function: &[u32]) -> Found {
    let code = [&BEFORE[..], function, &[0, 0]].concat();
    find([("main", 0x1000 - 8, &bytes(&code)[..])])
}

pub(crate) fn bytes(code: &[u32]) -> Vec<u8> {
    code.iter().flat_map(|w| w.to_le_bytes()).collect()
}

#[test]
fn a_change_of_stack_is_found_at_its_start() {
    let found = found_in(&change());
    assert_eq!((found.one(), found.clear.len(), found.half.len()), (Some(0x1000), 1, 0));
    // (alignment before it is not its start)
    let padded = [vec![0xd503_201f; 3], change()].concat();
    assert_eq!(found_in(&padded).one(), Some(0x100c));
    // (kept in a record the arguments name, not on the stack; the end a jump to what was kept)
    let record =
        [pairs(false, 0), vec![0x9100_03e9, 0xf900_4009, 0xf940_4029], pairs(true, 1), vec![0x9100_013f, 0xd61f_03c0]]
            .concat();
    assert_eq!(found_in(&record).one(), Some(0x1000));
}

#[test]
fn its_start_is_a_functions_start() {
    let after = |before: &[u32]| {
        let code = [before, &change(), &[0]].concat();
        find([("main", 0x1000, &bytes(&code)[..])])
    };
    let at = |i: u64| Some(0x1000 + 4 * i);
    // (nothing, a jump away, a trap or zeros before it: the function's start)
    assert_eq!(after(&[]).one(), at(0));
    for end in [0x1400_0100, 0xd420_0020, 0] {
        assert_eq!(after(&[0x9400_0001, end]).one(), at(2), "{end:#x}");
        assert_eq!(after(&[end, 0xd503_201f]).one(), at(2), "{end:#x}, then alignment");
    }
    // (a branch or a call it may go on after: the function began before it. cbz, b.ne, blr)
    for goes_on in [0xb400_0040, 0x5400_0041, 0xd63f_0100] {
        let found = after(&[RET, goes_on]);
        assert_eq!((found.one(), found.clear.len(), found.half.len()), (None, 0, 1), "{goes_on:#x}");
    }
    // (more before it than a change has)
    assert_eq!(after(&[0xd280_0009; 90]).one(), None);
    // (after a call that never returns, when something calls it: bl abort's place, then bl to it)
    assert_eq!(after(&[0x9400_0002, 0x9400_0100]).one(), at(2));
}

#[test]
fn what_is_nearly_one_is_not_taken_for_one() {
    let none = Found::default();
    // an ordinary function: it keeps the registers, works, and gives them back, sp by X29
    let ordinary = [pairs(false, 31), vec![0x9100_03fd, 0x9400_0010, 0x9100_03bf], pairs(true, 31), vec![RET]].concat();
    assert_eq!(found_in(&ordinary), none);
    // one with room of a size it works out, sp by X19: a call in it
    let room = [pairs(false, 31), vec![0x9100_03f3, 0xd63f_0100, 0x9100_027f], vec![0xa941_53f3, RET]].concat();
    assert_eq!(found_in(&room), none);
    // the half that keeps (setjmp) and the half that goes back (longjmp) alone
    assert_eq!(found_in(&[pairs(false, 0), vec![0x9100_03e2, 0xf900_4002, RET]].concat()), none);
    let back = [vec![0xf940_4002, MOV_SP_X2], pairs(true, 0), vec![RET]].concat();
    assert_eq!(found_in(&back), Found { clear: vec![], half: vec![0x1004] });
    // sp not kept anywhere; a register not kept; one not taken back
    for (without, half) in [(10, 1), (0, 1), (13, 0)] {
        let mut c = change();
        c.remove(without);
        let found = found_in(&c);
        assert_eq!((found.clear.len(), found.half.len(), found.one()), (0, half, None), "without {without}");
    }
    // a branch inside
    let mut c = change();
    c.insert(10, 0xb400_0040);
    assert_eq!(found_in(&c).one(), None);
}

#[test]
fn only_a_single_clear_one_is_done_and_the_rest_is_said() {
    assert_eq!(warning(&Found::default()), None);
    let code = bytes(&change());
    let one = find([("rtld", 0, &[][..]), ("main", 0x1000, &code), ("sdk", 0x9000, &code)]);
    assert_eq!((one.one(), warning(&one)), (Some(0x1000), None), "the SDK's is not the game's");
    let two = find([("main", 0x1000, &code[..]), ("subsdk0", 0x5000, &code)]);
    assert_eq!((two.clear.len(), two.one()), (2, None));
    let text = warning(&two).unwrap();
    assert!(text.starts_with("This game may change") && text.contains("0x1000, 0x5000"), "{text}");
    let half = Found { clear: vec![0x1000], half: vec![0x5000] };
    assert!(half.one().is_none() && warning(&half).is_some());
}
