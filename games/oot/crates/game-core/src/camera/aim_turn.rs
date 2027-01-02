//! Third person (docs/dev/reference/headset.md#links-body-while-he-aims): Link's body while he aims faces where his shot
//! goes, not where the head looks.
//!
//! While he aims, whatever he does (stands, walks, jumps, falls, rides), the game turns his body toward the forward of the
//! camera it draws, bends it to the shot and has his head look there; and who stands before that forward takes fright.
//! Each place reads the back row of the camera's view matrix. In flat play that camera is the one he aims with. With the
//! head on camera zero ([`super::head`]) the row is the head's, and all of it followed the head.
//!
//! So where each has loaded the row it is given the row the game's own camera had at that update
//! ([`super::head::own_back`]). A row the head did not write is left as it is, and so is every register then: no headset,
//! another View, a movie, a camera that is not the gameplay one.

use game_sites::SiteFn;
use guest::GuestCtx;

/// Where each site has the row: its x, y and z in these s registers.
const ROWS: [[usize; 3]; 10] =
    [[0, 1, 2], [0, 1, 2], [0, 1, 3], [0, 3, 4], [1, 2, 7], [0, 1, 2], [0, 1, 2], [0, 2, 3], [3, 4, 6], [7, 17, 18]];

/// Where `player.aimLook` has Link's data.
const LOOK_DATA_REG: usize = 19;

/// The sites, each where the row has just been loaded.
pub(crate) const ENGINE_CALLBACKS: &[(&str, SiteFn)] = &[
    ("player.aimTurn", |cx| on_row(cx.guest(), ROWS[0], super::head::own_back)),
    ("player.aimTurnOther", |cx| on_row(cx.guest(), ROWS[1], super::head::own_back)),
    ("player.aimTurnPoint", |cx| on_row(cx.guest(), ROWS[2], super::head::own_back)),
    ("player.aimPoint", |cx| on_row(cx.guest(), ROWS[3], super::head::own_back)),
    ("player.aimWaist", |cx| on_row(cx.guest(), ROWS[4], super::head::own_back)),
    ("player.aimThrow", |cx| on_row(cx.guest(), ROWS[5], super::head::own_back)),
    ("player.aimThrowOther", |cx| on_row(cx.guest(), ROWS[6], super::head::own_back)),
    ("player.aimLook", |cx| on_look(cx.guest(), super::head::own_back)),
    ("player.aimTerror", |cx| on_row(cx.guest(), ROWS[8], super::head::own_back)),
    ("player.aimTerrorLine", |cx| on_row(cx.guest(), ROWS[9], super::head::own_back)),
];

/// The row in the registers `regs`, changed for the one `own` has for it, if any.
fn on_row(g: &mut GuestCtx<'_>, regs: [usize; 3], own: impl Fn([f32; 3]) -> Option<[f32; 3]>) -> i32 {
    if let Some(row) = own(regs.map(|r| g.vreg_f32(r))) {
        for (r, v) in regs.into_iter().zip(row) {
            g.set_vreg_f32(r, v);
        }
    }
    0
}

/// `player.aimLook`: [`on_row`] while he aims. With an item ready and not aimed his head looks where the player does.
fn on_look(g: &mut GuestCtx<'_>, own: impl Fn([f32; 3]) -> Option<[f32; 3]>) -> i32 {
    let data = g.x(LOOK_DATA_REG);
    on_row(g, ROWS[7], |row| own(row).filter(|_| crate::shot_line::aimed_by(data).is_some()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use host_sys::fake;

    const HEADS: [f32; 3] = [0.5, 0.25, -0.75];
    const GAMES: [f32; 3] = [-0.125, 0.0, 1.0];

    /// The registers s0 to s31 after the site whose row is in `regs`, the row `row` in them and each other one its number
    /// and 90: the head wrote [`HEADS`] over [`GAMES`].
    fn after(regs: [usize; 3], row: [f32; 3]) -> [f32; 32] {
        let mut raw = guest::Ctx::zeroed();
        let mut g = GuestCtx::new(&mut raw);
        for r in 0..32 {
            g.set_vreg_f32(r, 90.0 + r as f32);
        }
        for (r, v) in regs.into_iter().zip(row) {
            g.set_vreg_f32(r, v);
        }
        assert_eq!(on_row(&mut g, regs, |row| (row == HEADS).then_some(GAMES)), 0, "the game goes on");
        core::array::from_fn(|r| g.vreg_f32(r))
    }

    #[test]
    fn link_is_turned_by_the_games_camera_and_not_by_the_head() {
        for ((site, _), regs) in ENGINE_CALLBACKS.iter().zip(ROWS) {
            let seen = after(regs, HEADS);
            assert_eq!(regs.map(|r| seen[r]), GAMES, "{site}: expected the game camera's row, seen another");
            for r in (0..32).filter(|r| !regs.contains(r)) {
                assert_eq!(seen[r], 90.0 + r as f32, "{site}: s{r} holds none of the row: expected it left alone");
            }
        }
    }

    #[test]
    fn each_rows_registers_are_the_ones_its_site_declares() {
        let sites = include_str!("../../../../sites.toml");
        for ((site, _), regs) in ENGINE_CALLBACKS.iter().zip(ROWS) {
            let (_, after) = sites.split_once(&format!("name = \"{site}\"\n")).expect("the site is in sites.toml");
            let args = after.lines().find(|line| line.starts_with("args = ")).expect("the site has args");
            for (r, axis) in regs.into_iter().zip(["X", "Y", "Z"]) {
                let want = format!("\"s{r}:f32:back{axis}\"");
                assert!(args.contains(&want), "{site}: expected {want}, seen {args}");
            }
        }
    }

    #[test]
    fn his_head_looks_along_the_games_camera_only_while_he_aims() {
        const DATA: u64 = 0x9000_0000;
        for (item, what, seen) in [
            (3, "the bow aimed", GAMES),
            (4, "the hookshot aimed", GAMES),
            (5, "the boomerang aimed", GAMES),
            (0, "nothing aimed", HEADS),
            (1, "a sword's swing", HEADS),
        ] {
            fake::reset();
            fake::map(DATA, 0x1000);
            fake::write_u32(DATA + 0xf84, item);
            let mut raw = guest::Ctx::zeroed();
            let mut g = GuestCtx::new(&mut raw);
            g.set_x(LOOK_DATA_REG, DATA);
            for (r, v) in ROWS[7].into_iter().zip(HEADS) {
                g.set_vreg_f32(r, v);
            }
            assert_eq!(on_look(&mut g, |row| (row == HEADS).then_some(GAMES)), 0, "the game goes on");
            assert_eq!(ROWS[7].map(|r| g.vreg_f32(r)), seen, "{what}");
        }
    }

    #[test]
    fn a_row_the_head_did_not_write_is_left_as_it_is() {
        let other = [0.0, 0.6, 0.8];
        for ((site, _), regs) in ENGINE_CALLBACKS.iter().zip(ROWS) {
            let seen = after(regs, other);
            assert_eq!(regs.map(|r| seen[r]), other, "{site}: expected the row as the game read it");
        }
    }
}
