//! The line a shot of Link's is aimed along now, while he aims the bow, the slingshot or the boomerang: what
//! [`crate::rays::shot_ask`] needs to ask the game's own question of where the shot is aimed.
//!
//! The game works that point out only as the shot leaves, in functions that read more than is there when they are asked
//! at another time (the slingshot has no shooter's part: a read below the first page, which faults on Windows). None of
//! them is called here: the line is read from the game's records, each read a copy that never faults, each record told
//! by its class or its link's id. A read that is empty gives no line, never a number in its place.

use crate::layout::shot_line::{self as layout, Param};
use crate::layout::{camera::input, player};
use crate::locations::Location;
use crate::mem;
use crate::rays::ShotLine;
use crate::rules::{Linked, Reads, link_state};

/// What Link aims.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Aimed {
    /// The bow or the slingshot, drawn.
    Bow,
    /// The hookshot or the longshot.
    Hookshot,
    /// The boomerang.
    Boomerang,
}

/// The aim camera: where it is and where it looks.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Camera {
    eye: [f32; 3],
    dir: [f32; 3],
    near: f32,
}

/// What `link` (Link's actor) aims now, `None` for nothing.
#[must_use]
pub fn aimed(link: u64) -> Option<Aimed> {
    let data = player::COMPONENTS.copy(link).and_then(|c| player::COMPONENTS_PLAYER.copy(c))?;
    if player::PLAYER_ACTOR.copy(data)? != link {
        return None;
    }
    aimed_by(data)
}

/// What Link aims now, by his data.
pub(crate) fn aimed_by(data: u64) -> Option<Aimed> {
    match input::LINK_ITEM.copy(data)? {
        3 => Some(Aimed::Bow),
        4 => Some(Aimed::Hookshot),
        5 => Some(Aimed::Boomerang),
        _ => None,
    }
}

/// The line of the shot `link` (Link's actor) aims now. `None` while he aims nothing, for the hookshot (the game keeps its
/// point itself), and when anything on the way is not there.
#[must_use]
pub fn now(link: u64) -> Option<ShotLine> {
    line(link, aimed(link)?, floats(link, player::POS_AT)?)
}

/// The line of a shot of `what` by `link`, standing at `at`.
fn line(link: u64, what: Aimed, [x, y, z]: [f32; 3]) -> Option<ShotLine> {
    let (range, radius, thrown) = match what {
        Aimed::Bow => {
            let param = bow_param(link)?;
            (number(param, &layout::PARAM_RANGE, 1.0..=100.0)?, number(param, &layout::PARAM_WIDTH, 0.0..=1.0)?, false)
        }
        Aimed::Boomerang => (layout::THROW_RANGE, 0.0, true),
        Aimed::Hookshot => return None,
    };
    let Camera { eye, dir, near } = camera()?;
    let chest = [x - eye[0], y + layout::CHEST - eye[1], z - eye[2]];
    let t = chest[0] * dir[0] + chest[1] * dir[1] + chest[2] * dir[2];
    Some(ShotLine { eye, dir, near, beside: core::array::from_fn(|i| eye[i] + dir[i] * t), range, radius, thrown })
}

pub(crate) fn floats(base: u64, off: u64) -> Option<[f32; 3]> {
    let v = [mem::copy::<f32>(base, off)?, mem::copy(base, off + 4)?, mem::copy(base, off + 8)?];
    v.iter().all(|x| x.is_finite()).then_some(v)
}

/// The components of the actor the actor link at `at` names, while it lives.
fn linked_components(at: u64) -> Option<u64> {
    let Linked::Actor { actor, .. } = link_state(at, Reads::Copied) else { return None };
    player::COMPONENTS.copy(actor)
}

fn camera() -> Option<Camera> {
    let holder = mem::copy::<u64>(Location::shots_cameraHolder.addr(), 0).and_then(|p| mem::copy::<u64>(p, 0))?;
    let part = layout::COMPONENTS_CAMERA.copy(linked_components(holder.checked_add(layout::HOLDER_CAMERA)?)?)?;
    is_class(layout::CAMERA_VTABLE, part, Location::shots_cameraVtable)?;
    let (eye, target) = (floats(part, layout::CAMERA_EYE)?, floats(part, layout::CAMERA_TARGET)?);
    let near = layout::SETTINGS_NEAR.copy(layout::CAMERA_SETTINGS.copy(part)?).filter(|n| (0.0..100.0).contains(n))?;
    let to: [f32; 3] = core::array::from_fn(|i| target[i] - eye[i]);
    let len = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
    (len.is_finite() && len > 1e-4).then(|| Camera { eye, dir: to.map(|v| v / len), near })
}

/// Where the actor link to the weapon in Link's hands is.
fn weapon_link(link: u64) -> Option<u64> {
    let held = layout::COMPONENTS_HELD.copy(player::COMPONENTS.copy(link)?)?;
    held.checked_add(layout::HELD_WEAPON)
}

/// What the bow or slingshot in Link's hands shoots, by its item's name.
pub(crate) fn ammunition(link: u64) -> Option<&'static str> {
    let Linked::Actor { actor, .. } = link_state(weapon_link(link)?, Reads::Copied) else { return None };
    let at = crate::layout::actors::FILE.copy(actor)?;
    crate::travel::WEAPON_AMMO.iter().find_map(|(weapon, ammo)| {
        // (its name to its end: the NUL after it)
        let mut name = [0u8; 32];
        let name = name.get_mut(..=weapon.len())?;
        (mem::copy_bytes(at, 0, name) && name.strip_suffix(b"\0") == Some(weapon.as_bytes())).then_some(*ammo)
    })
}

/// The parameters of the bow or slingshot in Link's hands.
fn bow_param(link: u64) -> Option<u64> {
    let weapon = linked_components(weapon_link(link)?)?;
    let param = layout::WEAPON_PARAM.iter().try_fold(weapon, |p, f| f.copy(p))?;
    is_class(layout::PARAM_VTABLE, param, Location::shots_bowParamVtable)?;
    Some(param)
}

/// A number of the parameters', or the parent's it is left to; `None` outside `sane`.
fn number(mut param: u64, which: &Param, sane: core::ops::RangeInclusive<f32>) -> Option<f32> {
    // (a file's parents are a few: more is a broken record)
    for _ in 0..8 {
        if which.set.copy(param)? & 1 == 0
            && let Some(up) = parent(param)?
        {
            param = up;
            continue;
        }
        return which.value.copy(param).filter(|v| sane.contains(v));
    }
    None
}

/// The parameters' parent: `Some(None)` with none, `None` when what is there cannot be told.
fn parent(param: u64) -> Option<Option<u64>> {
    if layout::PARENT_ANY.copy(param)? == 0 {
        return Some(None);
    }
    let handle = layout::PARENT_HANDLE.copy(param)?;
    if handle == 0 {
        return Some(None);
    }
    if layout::PARENT_HANDLE_ID.copy(handle)? != layout::PARENT_ID.copy(param)? {
        return Some(None);
    }
    let up = layout::PARENT_HANDLE_PARAM.copy(handle)?;
    if up == 0 {
        return Some(None);
    }
    is_class(layout::PARAM_VTABLE, up, Location::shots_bowParamVtable)?;
    Some(Some(up))
}

fn is_class(vtable: mem::Field<u64>, object: u64, class: Location) -> Option<()> {
    (class.addr() != 0 && vtable.copy(object)? == class.addr()).then_some(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::layout::{actors, rules};
    use crate::locations::fake as locations;
    use host_sys::fake;

    const BASE: u64 = 0x9000_0000;
    pub(crate) const LINK: u64 = BASE;
    pub(crate) const LINK_PARTS: u64 = BASE + 0x1000;
    pub(crate) const LINK_DATA: u64 = BASE + 0x2000;
    pub(crate) const HELD: u64 = BASE + 0x3000;
    pub(crate) const WEAPON: u64 = BASE + 0x4000;
    pub(crate) const WEAPON_PARTS: u64 = BASE + 0x5000;
    pub(crate) const SHOOTER: u64 = BASE + 0x6000;
    pub(crate) const RESOURCE: u64 = BASE + 0x6400;
    pub(crate) const PARAM: u64 = BASE + 0x6800;
    const PARENT: u64 = BASE + 0x6c00;
    const PARENT_AT: u64 = BASE + 0x6f00;
    pub(crate) const SLOT: u64 = BASE + 0x7000;
    pub(crate) const HOLDER: u64 = BASE + 0x7100;
    pub(crate) const CAMERA_ACTOR: u64 = BASE + 0x8000;
    pub(crate) const CAMERA_PARTS: u64 = BASE + 0x9000;
    pub(crate) const CAMERA: u64 = BASE + 0xa000;
    const SETTINGS: u64 = BASE + 0xb000;
    const HANDLES: u64 = BASE + 0xc000;
    const CAMERA_CLASS: u64 = 0x84b6_e500;
    const PARAM_CLASS: u64 = 0x84b5_cda0;

    pub(crate) fn f32s(at: u64, v: &[f32]) {
        for (i, x) in v.iter().enumerate() {
            fake::write_u32(at + 4 * i as u64, x.to_bits());
        }
    }

    fn link_to(at: u64, actor: u64, n: u32) {
        let handle = HANDLES + 0x100 * u64::from(n);
        fake::write_u64(at + actors::LINK_HANDLE.offset(), handle);
        fake::write_u32(at + actors::LINK_ID.offset(), n);
        fake::write_u64(handle + actors::HANDLE_ACTOR.offset(), actor);
        fake::write_u32(handle + actors::HANDLE_ID.offset(), n);
        fake::write_u32(actor + rules::ACTOR_SERIAL.offset(), 100 + n);
    }

    /// Link at (1, 0, 0) with the slingshot drawn (range 20, no width of its own or its parent's); the camera 3 m behind
    /// him at 2 m, looking level along +z, its near 0.5.
    pub(crate) fn world(item: u32) {
        fake::reset();
        locations::reset();
        fake::map(BASE, 0x10000);
        locations::set(Location::shots_cameraHolder, SLOT);
        locations::set(Location::shots_cameraVtable, CAMERA_CLASS);
        locations::set(Location::shots_bowParamVtable, PARAM_CLASS);
        fake::write_u64(LINK + 0x270, LINK_PARTS);
        fake::write_u64(LINK_PARTS + 0x358, LINK_DATA);
        fake::write_u64(LINK_DATA + 24, LINK);
        fake::write_u32(LINK_DATA + 0xf84, item);
        f32s(LINK + player::POS_AT, &[1.0, 0.0, 0.0]);
        fake::write_u64(LINK_PARTS + 0x200, HELD);
        link_to(HELD + 0x68, WEAPON, 1);
        fake::write_u64(WEAPON + 0x270, WEAPON_PARTS);
        fake::write_u64(WEAPON_PARTS + 0x180, SHOOTER);
        fake::write_u64(SHOOTER + 0x10, RESOURCE);
        fake::write_u64(RESOURCE + 0x150, PARAM);
        fake::write_u64(PARAM, PARAM_CLASS);
        f32s(PARAM + 0x144, &[20.0]);
        fake::write(PARAM + 0x165, &[1]);
        fake::write_u64(SLOT, SLOT + 8);
        fake::write_u64(SLOT + 8, HOLDER);
        link_to(HOLDER + 0x230, CAMERA_ACTOR, 2);
        fake::write_u64(CAMERA_ACTOR + 0x270, CAMERA_PARTS);
        fake::write_u64(CAMERA_PARTS + 0x360, CAMERA);
        fake::write_u64(CAMERA, CAMERA_CLASS);
        f32s(CAMERA + 0xaa8, &[0.0, 2.0, -3.0, 0.0, 2.0, 1.0]);
        fake::write_u64(CAMERA + 0x38, SETTINGS);
        f32s(SETTINGS + 0xbc, &[0.5]);
    }

    #[test]
    fn the_slingshots_line_is_the_aim_cameras_from_beside_link_with_the_weapons_range() {
        world(3);
        assert_eq!(aimed(LINK), Some(Aimed::Bow));
        let want = ShotLine {
            eye: [0.0, 2.0, -3.0],
            dir: [0.0, 0.0, 1.0],
            near: 0.5,
            beside: [0.0, 2.0, 0.0],
            range: 20.0,
            radius: 0.0,
            thrown: false,
        };
        assert_eq!(now(LINK), Some(want));
        // (the boomerang: the same line, the range typed in the game, its own last ray)
        world(5);
        assert_eq!(now(LINK), Some(ShotLine { range: 10.0, thrown: true, ..want }));
    }

    #[test]
    fn a_number_not_set_is_the_parents() {
        world(3);
        fake::write_u64(PARAM + 0x10, 1);
        fake::write_u64(PARAM + 0x18, PARENT_AT);
        fake::write_u32(PARAM + 0x20, 9);
        fake::write_u64(PARENT_AT, PARENT);
        fake::write_u32(PARENT_AT + 0xc, 9);
        fake::write_u64(PARENT, PARAM_CLASS);
        f32s(PARENT + 0x144, &[35.0]);
        f32s(PARENT + 0x14c, &[0.1]);
        fake::write(PARENT + 0x170, &[1]);
        let line = now(LINK).unwrap();
        assert_eq!((line.range, line.radius), (20.0, 0.1), "its own range, its parent's width");
        // (the parent let go: the value here)
        fake::write_u32(PARENT_AT + 0xc, 10);
        assert_eq!(now(LINK).unwrap().radius, 0.0);
        // (a parent of another class: nothing)
        fake::write_u32(PARENT_AT + 0xc, 9);
        fake::write_u64(PARENT, 0x1234);
        assert_eq!(now(LINK), None);
    }

    #[test]
    fn anything_missing_on_the_way_gives_no_line() {
        for (what, at) in [
            ("Link's components", LINK + 0x270),
            ("his player object", LINK_PARTS + 0x358),
            ("what he holds", LINK_PARTS + 0x200),
            ("the weapon's components", WEAPON + 0x270),
            ("its shooting part", WEAPON_PARTS + 0x180),
            ("its resource", SHOOTER + 0x10),
            ("its parameters", RESOURCE + 0x150),
            ("their class", PARAM),
            ("the camera's slot", SLOT),
            ("the camera's holder", SLOT + 8),
            ("the camera's components", CAMERA_ACTOR + 0x270),
            ("its part", CAMERA_PARTS + 0x360),
            ("the part's class", CAMERA),
            ("the camera's settings", CAMERA + 0x38),
        ] {
            world(3);
            assert!(now(LINK).is_some());
            fake::write_u64(at, 0);
            assert_eq!(now(LINK), None, "without {what}");
        }
        for (what, link) in [("no weapon", HELD + 0x68), ("no camera", HOLDER + 0x230)] {
            world(3);
            fake::write_u32(link + 0x10, u32::MAX);
            assert_eq!(now(LINK), None, "{what}");
        }
        // (the camera looking nowhere, a number that is none, a range that is none)
        world(3);
        f32s(CAMERA + 0xab4, &[0.0, 2.0, -3.0]);
        assert_eq!(now(LINK), None);
        world(3);
        f32s(CAMERA + 0xaa8, &[f32::NAN]);
        assert_eq!(now(LINK), None);
        world(3);
        f32s(PARAM + 0x144, &[0.0]);
        assert_eq!(now(LINK), None);
        // (nothing aimed, and the hookshot, whose point the game keeps)
        for item in [0, 1, 4] {
            world(item);
            assert_eq!(now(LINK), None, "item {item}");
        }
    }
}
