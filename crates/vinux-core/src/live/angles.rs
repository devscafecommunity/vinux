//! Reading a rotation the way a person would describe a head movement.

/// Yaw, pitch and roll of a unit quaternion `[x, y, z, w]`, in degrees.
///
/// In OpenXR's axes (+Y up, -Z forward): positive yaw turns to the left,
/// positive pitch looks up, positive roll tips the left side down. Yaw is
/// applied first, then pitch, then roll.
pub fn yaw_pitch_roll([x, y, z, w]: [f32; 4]) -> [f32; 3] {
    let yaw = (2.0 * (x * z + y * w)).atan2(1.0 - 2.0 * (x * x + y * y));
    let pitch = (2.0 * (x * w - y * z)).clamp(-1.0, 1.0).asin();
    let roll = (2.0 * (x * y + z * w)).atan2(1.0 - 2.0 * (x * x + z * z));
    // Adding zero turns a negative zero into a plain one, so it prints as +0.0.
    [yaw, pitch, roll].map(|angle| angle.to_degrees() + 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A rotation of `degrees` about a unit axis.
    fn about(axis: [f32; 3], degrees: f32) -> [f32; 4] {
        let (sin, cos) = (degrees.to_radians() / 2.0).sin_cos();
        [axis[0] * sin, axis[1] * sin, axis[2] * sin, cos]
    }

    /// The rotation that applies `second` after `first`.
    fn then(first: [f32; 4], second: [f32; 4]) -> [f32; 4] {
        let ([ax, ay, az, aw], [bx, by, bz, bw]) = (second, first);
        [
            aw * bx + ax * bw + ay * bz - az * by,
            aw * by - ax * bz + ay * bw + az * bx,
            aw * bz + ax * by - ay * bx + az * bw,
            aw * bw - ax * bx - ay * by - az * bz,
        ]
    }

    fn assert_close(actual: [f32; 3], expected: [f32; 3]) {
        let close = actual.iter().zip(expected).all(|(a, e)| (a - e).abs() < 0.01);
        assert!(close, "{actual:?} is not {expected:?}");
    }

    #[test]
    fn looking_straight_ahead_is_all_zeros() {
        assert_close(yaw_pitch_roll([0.0, 0.0, 0.0, 1.0]), [0.0, 0.0, 0.0]);
    }

    #[test]
    fn each_axis_maps_to_one_angle() {
        assert_close(yaw_pitch_roll(about([0.0, 1.0, 0.0], 30.0)), [30.0, 0.0, 0.0]);
        assert_close(yaw_pitch_roll(about([1.0, 0.0, 0.0], -20.0)), [0.0, -20.0, 0.0]);
        assert_close(yaw_pitch_roll(about([0.0, 0.0, 1.0], 10.0)), [0.0, 0.0, 10.0]);
    }

    #[test]
    fn a_head_that_turned_then_looked_up_reads_as_both() {
        // Turn left 90 degrees, then look up 45 degrees about the head's own side axis.
        let turned = about([0.0, 1.0, 0.0], 90.0);
        let looked_up = then(about([1.0, 0.0, 0.0], 45.0), turned);

        assert_close(yaw_pitch_roll(looked_up), [90.0, 45.0, 0.0]);
    }

    #[test]
    fn yaw_covers_the_full_turn() {
        assert_close(yaw_pitch_roll(about([0.0, 1.0, 0.0], 170.0)), [170.0, 0.0, 0.0]);
        assert_close(yaw_pitch_roll(about([0.0, 1.0, 0.0], -170.0)), [-170.0, 0.0, 0.0]);
    }
}
