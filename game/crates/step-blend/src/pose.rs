//! A pose, and the one between two.

/// A matrix by its vectors: the three axes (their lengths the scale), then the place. The fourth number of each is
/// carried along.
pub type Pose = [[f32; 4]; 4];

/// The cosine from which an axis turned so little that the straight line between keeps its length (to 0.0025 %).
const SMALL_TURN: f32 = 0.9999;
/// The cosine under which an axis turned too far in a step to say which way it went: over 100 degrees.
const UNKNOWN_TURN: f32 = -0.17;

/// Each number `t` of the way from `a` to `b`.
#[must_use]
pub fn lerp<const N: usize>(a: &[f32; N], b: &[f32; N], t: f32) -> [f32; N] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn dot(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The pose `t` of the way from `a` to `b`.
#[must_use]
pub fn blend(a: &Pose, b: &Pose, t: f32) -> Pose {
    let mut out: Pose = std::array::from_fn(|i| lerp(&a[i], &b[i], t));
    for i in 0..3 {
        let (aa, bb, ab) = (dot(&a[i], &a[i]), dot(&b[i], &b[i]), dot(&a[i], &b[i]));
        let lengths = (aa * bb).sqrt();
        if ab >= SMALL_TURN * lengths {
            continue;
        }
        if ab < UNKNOWN_TURN * lengths {
            return [b[0], b[1], b[2], out[3]];
        }
        let length = aa.sqrt() + (bb.sqrt() - aa.sqrt()) * t;
        let k = length / dot(&out[i], &out[i]).sqrt();
        out[i][..3].iter_mut().for_each(|v| *v *= k);
    }
    out
}

/// Whether the places of `a` and `b` are within `reach` of each other.
#[must_use]
pub fn near(a: &Pose, b: &Pose, reach: f32) -> bool {
    let d: [f32; 4] = std::array::from_fn(|i| b[3][i] - a[3][i]);
    dot(&d, &d) <= reach * reach
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Turned by `degrees` about y, `scale` times as large, at `x`.
    fn pose(degrees: f32, scale: f32, x: f32) -> Pose {
        let (s, c) = degrees.to_radians().sin_cos();
        [
            [c * scale, 0.0, -s * scale, 0.0],
            [0.0, scale, 0.0, 0.0],
            [s * scale, 0.0, c * scale, 0.0],
            [x, 0.0, 0.0, 1.0],
        ]
    }

    fn close(a: &Pose, b: &Pose) -> bool {
        a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-3)
    }

    #[test]
    fn the_ends_are_the_two_poses() {
        for degrees in [0.0, 1.0, 40.0, 90.0] {
            let (a, b) = (pose(0.0, 1.0, 2.0), pose(degrees, 3.0, 5.0));
            assert!(close(&blend(&a, &b, 0.0), &a) && close(&blend(&a, &b, 1.0), &b), "{degrees}");
        }
    }

    #[test]
    fn halfway_a_turn_keeps_the_size() {
        for degrees in [2.0, 40.0, 90.0] {
            let out = blend(&pose(0.0, 2.0, 0.0), &pose(degrees, 2.0, 6.0), 0.5);
            assert!(close(&out, &pose(degrees / 2.0, 2.0, 3.0)), "{degrees}: {out:?}");
        }
    }

    #[test]
    fn a_turn_too_far_to_follow_is_the_newer_one_s_and_the_place_still_moves() {
        let out = blend(&pose(0.0, 1.0, 0.0), &pose(170.0, 1.0, 4.0), 0.25);
        assert!(close(&out, &pose(170.0, 1.0, 1.0)), "{out:?}");
    }

    #[test]
    fn a_pose_of_no_size_grows_without_a_fault() {
        let out = blend(&pose(0.0, 0.0, 0.0), &pose(30.0, 2.0, 0.0), 0.5);
        assert!(close(&out, &pose(30.0, 1.0, 0.0)), "{out:?}");
    }

    #[test]
    fn near_is_by_the_place_and_a_place_that_is_no_number_is_near_nothing() {
        let at = |x| pose(0.0, 1.0, x);
        assert!(near(&at(0.0), &at(10.0), 10.0) && !near(&at(0.0), &at(10.1), 10.0));
        assert!(!near(&at(0.0), &at(f32::NAN), 10.0));
    }
}
