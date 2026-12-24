//! The eye the room is seen through: it circles a point, like the scene view
//! of a game editor.

use super::space::{Vec3, add, cross, dot, scale, sub};

/// A point on the canvas, in pixels from its top-left corner.
pub type Pixel = [f32; 2];

/// Vertical field of view.
const FIELD_OF_VIEW_DEGREES: f32 = 50.0;
/// Nothing closer to the eye than this is drawn, in metres.
const NEAR: f32 = 0.05;

const ORBIT_RADIANS_PER_PIXEL: f32 = 0.008;
/// The eye stays above the floor and short of straight overhead, where left
/// and right would stop meaning anything.
const PITCH: (f32, f32) = (0.0, 89.0 * std::f32::consts::PI / 180.0);
/// How much one notch of the wheel changes the distance.
const ZOOM_PER_NOTCH: f32 = 0.9;
const DISTANCE: (f32, f32) = (0.5, 20.0);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Radians around the target, seen from above. Zero looks the way a
    /// person standing in the room does: along -Z.
    pub yaw: f32,
    /// Radians above the floor.
    pub pitch: f32,
    /// Metres between the eye and the target.
    pub distance: f32,
    /// The point in the room that stays in the middle of the view.
    pub target: Vec3,
}

/// Views worth a button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    /// From behind and above, a little to the right.
    Room,
    /// Straight down, forward at the top: a floor plan.
    Top,
    /// From the right, forward to the right: heights and reach.
    Side,
}

impl Preset {
    /// Every preset looks at a point above the middle of the floor, at the
    /// height that puts the floor and a standing person both in view.
    pub const fn camera(self) -> Camera {
        let (yaw, pitch, distance, height) = match self {
            Self::Room => (0.5, 0.6, 9.0, 0.5),
            Self::Top => (0.0, PITCH.1, 8.0, 0.0),
            Self::Side => (std::f32::consts::FRAC_PI_2, 0.0, 7.5, 1.0),
        };
        Camera { yaw, pitch, distance, target: [0.0, height, 0.0] }
    }
}

impl Default for Camera {
    fn default() -> Self {
        Preset::Room.camera()
    }
}

impl Camera {
    /// The camera after the pointer dragged the room `dx` pixels right and
    /// `dy` pixels down.
    pub fn orbit(self, dx: f32, dy: f32) -> Self {
        Self {
            yaw: self.yaw - dx * ORBIT_RADIANS_PER_PIXEL,
            pitch: (self.pitch + dy * ORBIT_RADIANS_PER_PIXEL).clamp(PITCH.0, PITCH.1),
            ..self
        }
    }

    /// The camera after `notches` of the wheel; positive moves closer.
    pub fn zoom(self, notches: f32) -> Self {
        let distance = (self.distance * ZOOM_PER_NOTCH.powf(notches)).clamp(DISTANCE.0, DISTANCE.1);
        Self { distance, ..self }
    }

    /// Where `point` lands on a canvas of `size`, unless it is behind the eye.
    pub fn project(&self, point: Vec3, size: Pixel) -> Option<Pixel> {
        let seen = self.seen(point);
        (seen[2] >= NEAR).then(|| flatten(seen, size))
    }

    /// The part of the line from `from` to `to` that is in front of the eye,
    /// on a canvas of `size`.
    pub fn segment(&self, from: Vec3, to: Vec3, size: Pixel) -> Option<(Pixel, Pixel)> {
        let (from, to) = (self.seen(from), self.seen(to));
        // An end that is too close moves along the line to where drawing starts.
        let cut = |end: Vec3, other: Vec3| {
            let along = if end[2] < NEAR { (NEAR - end[2]) / (other[2] - end[2]) } else { 0.0 };
            add(end, scale(sub(other, end), along))
        };
        (from[2] >= NEAR || to[2] >= NEAR)
            .then(|| (flatten(cut(from, to), size), flatten(cut(to, from), size)))
    }

    /// `point` as the eye sees it: metres to its right, above it and ahead.
    fn seen(&self, point: Vec3) -> Vec3 {
        let ((sin_yaw, cos_yaw), (sin_pitch, cos_pitch)) = (self.yaw.sin_cos(), self.pitch.sin_cos());
        let back = [cos_pitch * sin_yaw, sin_pitch, cos_pitch * cos_yaw];
        let ahead = scale(back, -1.0);
        let right = [cos_yaw, 0.0, -sin_yaw];
        let up = cross(right, ahead);
        let from_eye = sub(point, add(self.target, scale(back, self.distance)));
        [dot(from_eye, right), dot(from_eye, up), dot(from_eye, ahead)]
    }
}

/// Where something `ahead` metres in front of the eye lands on the canvas.
fn flatten([right, up, ahead]: Vec3, [width, height]: Pixel) -> Pixel {
    let focal = height / 2.0 / (FIELD_OF_VIEW_DEGREES.to_radians() / 2.0).tan();
    [width / 2.0 + right / ahead * focal, height / 2.0 - up / ahead * focal]
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Pixel = [800.0, 600.0];
    const MIDDLE: Pixel = [400.0, 300.0];

    /// Looking level from two metres behind the middle of the room.
    const BEHIND: Camera = Camera { yaw: 0.0, pitch: 0.0, distance: 2.0, target: [0.0, 1.0, 0.0] };

    fn on_screen(camera: Camera, point: Vec3) -> Pixel {
        camera.project(point, SIZE).unwrap()
    }

    fn assert_close(actual: Pixel, expected: Pixel) {
        let close = actual.iter().zip(expected).all(|(a, e)| (a - e).abs() < 0.01);
        assert!(close, "{actual:?} is not {expected:?}");
    }

    #[test]
    fn what_it_looks_at_is_in_the_middle_of_the_view() {
        for preset in [Preset::Room, Preset::Top, Preset::Side] {
            let camera = preset.camera();

            assert_close(on_screen(camera, camera.target), MIDDLE);
        }
    }

    #[test]
    fn from_behind_right_is_right_and_up_is_up() {
        let [right, level] = on_screen(BEHIND, [0.5, 1.0, 0.0]);
        let [centred, above] = on_screen(BEHIND, [0.0, 1.5, 0.0]);

        assert!(right > MIDDLE[0] && (level - MIDDLE[1]).abs() < 0.01, "{right} {level}");
        assert!(above < MIDDLE[1] && (centred - MIDDLE[0]).abs() < 0.01, "{centred} {above}");
    }

    #[test]
    fn half_a_metre_across_fills_what_the_field_of_view_says() {
        // 0.5 m at 2 m, with 300 px for tan(25 degrees) of height.
        let expected = 400.0 + 0.5 / 2.0 * (300.0 / 25.0_f32.to_radians().tan());

        assert_close(on_screen(BEHIND, [0.5, 1.0, 0.0]), [expected, 300.0]);
    }

    #[test]
    fn nearer_things_are_drawn_bigger() {
        let width =
            |depth: f32| on_screen(BEHIND, [0.5, 1.0, depth])[0] - on_screen(BEHIND, [0.0, 1.0, depth])[0];

        assert!(width(1.0) > width(0.0) && width(0.0) > width(-3.0));
    }

    #[test]
    fn the_top_view_is_a_floor_plan_with_forward_at_the_top() {
        let camera = Preset::Top.camera();
        let [ahead_x, ahead_y] = on_screen(camera, add(camera.target, [0.0, 0.0, -1.0]));
        let [right_x, right_y] = on_screen(camera, add(camera.target, [1.0, 0.0, 0.0]));

        assert!(ahead_y < MIDDLE[1] - 50.0 && (ahead_x - MIDDLE[0]).abs() < 1.0, "{ahead_x} {ahead_y}");
        assert!(right_x > MIDDLE[0] + 50.0 && (right_y - MIDDLE[1]).abs() < 1.0, "{right_x} {right_y}");
    }

    #[test]
    fn the_side_view_has_forward_to_the_right_and_up_at_the_top() {
        let camera = Preset::Side.camera();
        let [ahead_x, ahead_y] = on_screen(camera, add(camera.target, [0.0, 0.0, -1.0]));
        let [_, above_y] = on_screen(camera, add(camera.target, [0.0, 1.0, 0.0]));

        assert!(ahead_x > MIDDLE[0] + 50.0 && (ahead_y - MIDDLE[1]).abs() < 1.0, "{ahead_x} {ahead_y}");
        assert!(above_y < MIDDLE[1] - 50.0);
    }

    #[test]
    fn what_is_behind_the_eye_is_not_drawn() {
        assert_eq!(BEHIND.project([0.0, 1.0, 2.5], SIZE), None);
        assert_eq!(BEHIND.segment([0.0, 1.0, 2.5], [1.0, 1.0, 3.0], SIZE), None);
    }

    #[test]
    fn a_line_that_passes_the_eye_is_cut_where_it_can_still_be_seen() {
        // Along the floor, from in front of the eye to behind it.
        let (start, end) = BEHIND.segment([0.3, 0.0, 0.0], [0.3, 0.0, 4.0], SIZE).unwrap();
        let whole = BEHIND.segment([0.3, 0.0, 0.0], [0.3, 0.0, 1.0], SIZE).unwrap();

        assert_close(start, on_screen(BEHIND, [0.3, 0.0, 0.0]));
        assert!(end.iter().all(|coordinate| coordinate.is_finite()));
        assert!(end[1] > whole.1[1], "it carries on past the part in view, towards the bottom edge");
        assert_close(whole.1, on_screen(BEHIND, [0.3, 0.0, 1.0]));
    }

    #[test]
    fn the_cut_does_not_depend_on_which_end_is_behind() {
        let (a, b) = BEHIND.segment([0.3, 0.0, 0.0], [0.3, 0.0, 4.0], SIZE).unwrap();
        let (c, d) = BEHIND.segment([0.3, 0.0, 4.0], [0.3, 0.0, 0.0], SIZE).unwrap();

        assert_close(a, d);
        assert_close(b, c);
    }

    #[test]
    fn dragging_right_brings_the_near_side_of_the_room_with_it() {
        // A point between the eye and what it looks at.
        let before = on_screen(BEHIND, [0.0, 1.0, 1.0])[0];
        let after = on_screen(BEHIND.orbit(40.0, 0.0), [0.0, 1.0, 1.0])[0];

        assert_eq!(BEHIND.orbit(40.0, 0.0).pitch, BEHIND.pitch);
        assert!(after > before, "the point followed the pointer: {before} -> {after}");
    }

    #[test]
    fn dragging_down_lifts_the_eye_but_never_over_the_top_or_under_the_floor() {
        let lifted = BEHIND.orbit(0.0, 50.0);
        let floored = lifted.orbit(0.0, -5000.0);
        let topped = lifted.orbit(0.0, 5000.0);

        assert!(lifted.pitch > 0.0 && lifted.yaw == BEHIND.yaw);
        assert_eq!(floored.pitch, 0.0);
        assert!(topped.pitch < std::f32::consts::FRAC_PI_2);
        assert!(topped.project(topped.target, SIZE).is_some());
    }

    #[test]
    fn the_wheel_moves_closer_and_away_within_limits() {
        assert!(BEHIND.zoom(1.0).distance < BEHIND.distance);
        assert!(BEHIND.zoom(-1.0).distance > BEHIND.distance);
        assert!((BEHIND.zoom(1.0).zoom(-1.0).distance - BEHIND.distance).abs() < 1e-5);
        assert_eq!(BEHIND.zoom(1000.0).distance, 0.5);
        assert_eq!(BEHIND.zoom(-1000.0).distance, 20.0);
    }
}
