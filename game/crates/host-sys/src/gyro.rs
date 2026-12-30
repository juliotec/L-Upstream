/// Whether the custom gyro's turn may go to the camera now (Gyro active).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Counts {
    /// Not: Custom is off, or the controller does not count.
    No,
    /// At any time.
    Always,
    /// While the game aims.
    Aiming,
}

/// Whether the turn may go to the camera now.
#[must_use]
pub fn counts() -> Counts {
    // SAFETY: a value call.
    match unsafe { crate::host::hos_gyro_cam_counts() } {
        0 => Counts::No,
        1 => Counts::Always,
        _ => Counts::Aiming,
    }
}

/// The turn since the camera's last update, in degrees right and up with the sensitivity rows; `None` with none to add.
/// Called at every update: `allowed`, it may turn the camera now, is also what the readings are gathered by.
#[must_use]
pub fn take(allowed: bool) -> Option<[f64; 2]> {
    let mut turn = [0.0; 2];
    // SAFETY: the pointer is a local's.
    (unsafe { crate::host::hos_gyro_cam_take(i32::from(allowed), turn.as_mut_ptr()) } != 0).then_some(turn)
}

/// The camera took that turn: the native mouse look goes on from the angles after it.
pub fn turned() {
    // SAFETY: a value call.
    unsafe { crate::host::hos_gyro_cam_turned() }
}
