//! The little vector arithmetic the live view needs.

/// A point or a direction in the room: metres, +Y up, -Z forward.
pub type Vec3 = [f32; 3];

pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn scale(a: Vec3, by: f32) -> Vec3 {
    a.map(|component| component * by)
}

pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// `direction` turned by the unit quaternion `[x, y, z, w]`.
pub fn rotate([x, y, z, w]: [f32; 4], direction: Vec3) -> Vec3 {
    let axis = [x, y, z];
    let turned = cross(axis, direction);
    add(direction, scale(add(scale(turned, w), cross(axis, turned)), 2.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: Vec3, expected: Vec3) {
        let close = actual.iter().zip(expected).all(|(a, e)| (a - e).abs() < 1e-5);
        assert!(close, "{actual:?} is not {expected:?}");
    }

    /// A rotation of `degrees` about a unit axis.
    fn about(axis: Vec3, degrees: f32) -> [f32; 4] {
        let (sin, cos) = (degrees.to_radians() / 2.0).sin_cos();
        [axis[0] * sin, axis[1] * sin, axis[2] * sin, cos]
    }

    #[test]
    fn no_rotation_leaves_a_direction_alone() {
        assert_close(rotate([0.0, 0.0, 0.0, 1.0], [0.3, -2.0, 5.0]), [0.3, -2.0, 5.0]);
    }

    #[test]
    fn turning_left_swings_forward_towards_the_left() {
        // Forward is -Z and left is -X; a positive turn about +Y is to the left.
        assert_close(rotate(about([0.0, 1.0, 0.0], 90.0), [0.0, 0.0, -1.0]), [-1.0, 0.0, 0.0]);
    }

    #[test]
    fn looking_up_swings_forward_towards_the_ceiling() {
        assert_close(rotate(about([1.0, 0.0, 0.0], 90.0), [0.0, 0.0, -1.0]), [0.0, 1.0, 0.0]);
    }

    #[test]
    fn a_direction_keeps_its_length_when_turned() {
        let turned = rotate(about([0.6, 0.0, 0.8], 37.0), [1.0, 2.0, 2.0]);

        assert!((dot(turned, turned).sqrt() - 3.0).abs() < 1e-5);
    }

    #[test]
    fn the_cross_product_of_right_and_up_points_back() {
        assert_close(cross([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), [0.0, 0.0, 1.0]);
    }
}
