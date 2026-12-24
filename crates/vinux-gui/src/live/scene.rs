//! The room as a list of things to draw, in room coordinates. The canvas
//! only has to push them through the camera.

use iced::Color;
use vinux_core::live::Device;

use super::session::Session;
use super::space::{Vec3, add, rotate, scale};
use crate::style;

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Line {
        from: Vec3,
        to: Vec3,
        color: Color,
        width: f32,
    },
    /// A disc that keeps its size on screen however far away it is.
    Dot {
        at: Vec3,
        radius: f32,
        color: Color,
    },
    Label {
        at: Vec3,
        text: String,
        color: Color,
        anchor: Anchor,
    },
}

/// Where a label sits relative to the point it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    Centred,
    AboveRight,
    BelowRight,
    AboveLeft,
    BelowLeft,
}

/// The corners names are put in, in turn: devices that stand close together
/// then keep their names apart.
const CORNERS: [Anchor; 4] = [Anchor::AboveRight, Anchor::BelowRight, Anchor::AboveLeft, Anchor::BelowLeft];

/// The floor is drawn this many metres out from the middle, each way.
const FLOOR_REACH: i16 = 3;
/// Length of the axes at the middle of the floor, and of a device's own.
const ROOM_AXES: f32 = 0.5;
const DEVICE_AXES: f32 = 0.14;
/// Length of the line that shows which way a device points.
const AIM: f32 = 0.6;

/// The three axes and their colours: right, up and back. Forward is -Z.
const AXES: [(Vec3, Color); 3] =
    [([1.0, 0.0, 0.0], style::FAIL), ([0.0, 1.0, 0.0], style::OK), ([0.0, 0.0, 1.0], style::INFO)];
const FORWARD: Vec3 = [0.0, 0.0, -1.0];
/// How solid the newest end of a trail is.
const TRAIL_OPACITY: f32 = 0.8;

/// Colours that tell devices apart, in the order the runtime lists them.
const TINTS: [Color; 4] = [style::ACCENT, style::TINT_2, style::TINT_3, style::TINT_4];

/// The colour of the `index`th device, here and wherever else it is named.
pub fn tint(index: usize) -> Color {
    TINTS[index % TINTS.len()]
}

/// Everything in the room, in the order it is drawn: what is drawn later
/// covers what came before.
pub fn scene(session: &Session) -> Vec<Shape> {
    let devices: &[Device] = session.frame.as_ref().map_or(&[], |frame| &frame.devices);
    let trails = devices.iter().enumerate().flat_map(|(index, device)| {
        let travelled = session.trails.get(&device.id).into_iter().flatten();
        let points: Vec<Vec3> = travelled.map(|(_, point)| *point).collect();
        trail(&points, tint(index))
    });
    let bodies = devices.iter().enumerate().flat_map(|(index, each)| device(each, index));
    floor().into_iter().chain(trails).chain(bodies).collect()
}

fn line(from: Vec3, to: Vec3, color: Color, width: f32) -> Shape {
    Shape::Line { from, to, color, width }
}

fn floor() -> Vec<Shape> {
    let reach = f32::from(FLOOR_REACH);
    let grid = (-FLOOR_REACH..=FLOOR_REACH).map(f32::from).flat_map(|metre| {
        [
            line([metre, 0.0, -reach], [metre, 0.0, reach], style::BORDER, 1.0),
            line([-reach, 0.0, metre], [reach, 0.0, metre], style::BORDER, 1.0),
        ]
    });
    let axes = AXES.map(|(axis, color)| line([0.0; 3], scale(axis, ROOM_AXES), color, 2.0));
    let forward = Shape::Label {
        at: [0.0, 0.0, -reach - 0.25],
        text: "forward".into(),
        color: style::TEXT_FAINT,
        anchor: Anchor::Centred,
    };
    grid.chain(axes).chain([forward]).collect()
}

/// Where a device has been, oldest point first, fading towards the past.
fn trail(points: &[Vec3], tint: Color) -> Vec<Shape> {
    let steps = points.len().saturating_sub(1) as f32;
    let step = |(index, pair): (usize, &[Vec3])| {
        let freshness = (index + 1) as f32 / steps;
        line(pair[0], pair[1], style::with_alpha(tint, TRAIL_OPACITY * freshness), 2.0)
    };
    points.windows(2).enumerate().map(step).collect()
}

/// The `index`th device of a frame, which decides its colour and where its
/// name goes.
fn device(device: &Device, index: usize) -> Vec<Shape> {
    let Some(at) = device.position else { return Vec::new() };
    let tint = tint(index);
    let under = [at[0], 0.0, at[2]];
    let to_floor = [
        line(at, under, style::TEXT_FAINT, 1.0),
        Shape::Dot { at: under, radius: 2.5, color: style::TEXT_FAINT },
    ];
    let turned = device.orientation.into_iter().flat_map(|orientation| {
        let towards = |direction, length| add(at, scale(rotate(orientation, direction), length));
        let aim = line(at, towards(FORWARD, AIM), tint, 1.5);
        let axes = AXES.map(|(axis, color)| line(at, towards(axis, DEVICE_AXES), color, 2.5));
        std::iter::once(aim).chain(axes)
    });
    let body =
        Shape::Dot { at, radius: 5.0, color: if device.position_tracked { tint } else { style::WARN } };
    let name = Shape::Label {
        at,
        text: device.name.clone(),
        color: style::TEXT,
        anchor: CORNERS[index % CORNERS.len()],
    };
    to_floor.into_iter().chain(turned).chain([body, name]).collect()
}

#[cfg(test)]
mod tests {
    use vinux_core::fixture;
    use vinux_core::live::Record;

    use super::super::session::Message;
    use super::*;

    fn lines(shapes: &[Shape]) -> Vec<(Vec3, Vec3, Color)> {
        let line = |shape: &Shape| match shape {
            Shape::Line { from, to, color, .. } => Some((*from, *to, *color)),
            Shape::Dot { .. } | Shape::Label { .. } => None,
        };
        shapes.iter().filter_map(line).collect()
    }

    fn dots(shapes: &[Shape]) -> Vec<(Vec3, Color)> {
        let dot = |shape: &Shape| match shape {
            Shape::Dot { at, color, .. } => Some((*at, *color)),
            Shape::Line { .. } | Shape::Label { .. } => None,
        };
        shapes.iter().filter_map(dot).collect()
    }

    fn labels(shapes: &[Shape]) -> Vec<(Vec3, &str)> {
        shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Label { at, text, .. } => Some((*at, text.as_str())),
                Shape::Line { .. } | Shape::Dot { .. } => None,
            })
            .collect()
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5)
    }

    /// Whether a line from `from` to `to` is among `lines`.
    fn has_line(lines: &[(Vec3, Vec3, Color)], from: Vec3, to: Vec3) -> bool {
        lines.iter().any(|(start, end, _)| close(*start, from) && close(*end, to))
    }

    const HERE: Vec3 = [0.5, 1.2, -0.3];
    /// Turned a quarter to the left.
    const LEFT: [f32; 4] = [0.0, std::f32::consts::FRAC_1_SQRT_2, 0.0, std::f32::consts::FRAC_1_SQRT_2];

    fn controller() -> Device {
        Device {
            id: 2,
            name: "WMR Left Controller".into(),
            serial: String::new(),
            position: Some(HERE),
            orientation: Some(LEFT),
            position_tracked: true,
            orientation_tracked: true,
            velocity: None,
        }
    }

    fn session_after(records: impl IntoIterator<Item = Record>) -> Session {
        let mut session = Session::default();
        records.into_iter().for_each(|record| session.update(Message::Record(record)));
        session
    }

    #[test]
    fn the_floor_is_a_grid_of_metre_squares() {
        let floor = floor();
        let grid: Vec<_> = lines(&floor).into_iter().filter(|(.., color)| *color == style::BORDER).collect();

        assert_eq!(grid.len(), 14, "seven lines each way");
        assert!(grid.iter().all(|(from, to, _)| from[1] == 0.0 && to[1] == 0.0));
        for metre in [-3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0] {
            assert!(has_line(&grid, [metre, 0.0, -3.0], [metre, 0.0, 3.0]), "along the room at {metre}");
            assert!(has_line(&grid, [-3.0, 0.0, metre], [3.0, 0.0, metre]), "across the room at {metre}");
        }
    }

    #[test]
    fn the_middle_of_the_floor_shows_the_three_axes_and_which_way_is_forward() {
        let floor = floor();
        let axes = lines(&floor);

        for (end, color) in
            [([0.5, 0.0, 0.0], style::FAIL), ([0.0, 0.5, 0.0], style::OK), ([0.0, 0.0, 0.5], style::INFO)]
        {
            assert!(axes.contains(&([0.0; 3], end, color)), "{end:?}");
        }
        let forward = labels(&floor);
        assert!(
            matches!(forward.as_slice(), [(at, "forward")] if at[2] < -3.0 && at[0] == 0.0),
            "{forward:?}"
        );
    }

    #[test]
    fn a_device_is_drawn_where_the_runtime_says_with_its_own_axes() {
        let shapes = device(&controller(), 0);
        let lines = lines(&shapes);

        // Turned left, its right points forward, its back points right, and
        // it aims to the left.
        assert!(has_line(&lines, HERE, add(HERE, [0.0, 0.0, -0.14])), "{lines:?}");
        assert!(has_line(&lines, HERE, add(HERE, [0.0, 0.14, 0.0])));
        assert!(has_line(&lines, HERE, add(HERE, [0.14, 0.0, 0.0])));
        assert!(has_line(&lines, HERE, add(HERE, [-0.6, 0.0, 0.0])));
        assert!(dots(&shapes).contains(&(HERE, style::ACCENT)));
        assert_eq!(labels(&shapes), [(HERE, "WMR Left Controller")]);
    }

    #[test]
    fn a_device_is_tied_to_the_floor_under_it() {
        let shapes = device(&controller(), 0);
        let under = [HERE[0], 0.0, HERE[2]];

        assert!(has_line(&lines(&shapes), HERE, under));
        assert!(dots(&shapes).iter().any(|(at, _)| *at == under));
    }

    #[test]
    fn a_device_whose_position_is_not_tracked_is_marked() {
        let held = Device { position_tracked: false, ..controller() };

        let shapes = device(&held, 0);

        assert!(dots(&shapes).contains(&(HERE, style::WARN)));
        assert!(!dots(&shapes).contains(&(HERE, style::ACCENT)));
    }

    #[test]
    fn a_device_without_a_position_is_not_in_the_room() {
        let nowhere = Device { position: None, ..controller() };

        assert_eq!(device(&nowhere, 0), []);
    }

    #[test]
    fn a_device_without_a_rotation_has_no_axes_to_show() {
        let unturned = Device { orientation: None, ..controller() };

        let shapes = device(&unturned, 0);

        assert_eq!(lines(&shapes).len(), 1, "only the line to the floor");
        assert!(dots(&shapes).contains(&(HERE, style::ACCENT)));
        assert_eq!(labels(&shapes).len(), 1);
    }

    #[test]
    fn devices_that_stand_together_keep_their_names_apart() {
        let anchor = |index: usize| match device(&controller(), index).last() {
            Some(Shape::Label { anchor, .. }) => *anchor,
            other => panic!("a device ends with its name, not {other:?}"),
        };

        let corners: Vec<Anchor> = (0..4).map(anchor).collect();

        assert_eq!(corners, [Anchor::AboveRight, Anchor::BelowRight, Anchor::AboveLeft, Anchor::BelowLeft]);
        assert_eq!(anchor(4), Anchor::AboveRight, "a fifth device starts the round again");
        let forward = floor().into_iter().find(|shape| matches!(shape, Shape::Label { .. }));
        assert!(matches!(forward, Some(Shape::Label { anchor: Anchor::Centred, .. })));
    }

    #[test]
    fn a_device_takes_the_colour_of_its_place_in_the_list() {
        for index in 0..5 {
            assert!(dots(&device(&controller(), index)).contains(&(HERE, tint(index))));
        }
    }

    #[test]
    fn a_trail_fades_towards_where_the_device_was() {
        let points = [[0.0, 1.0, 0.0], [0.1, 1.0, 0.0], [0.2, 1.0, 0.0], [0.3, 1.0, 0.0]];

        let shapes = trail(&points, style::ACCENT);

        let lines = lines(&shapes);
        assert_eq!(lines.len(), 3);
        assert!(has_line(&lines, points[0], points[1]) && has_line(&lines, points[2], points[3]));
        let alphas: Vec<f32> = lines.iter().map(|(.., color)| color.a).collect();
        assert!(alphas.windows(2).all(|pair| pair[0] < pair[1]), "{alphas:?}");
        assert!(alphas[0] > 0.0 && alphas[2] <= 1.0);
        assert!(
            lines.iter().all(|(.., color)| (color.r, color.g, color.b)
                == (style::ACCENT.r, style::ACCENT.g, style::ACCENT.b))
        );
    }

    #[test]
    fn a_single_point_is_not_a_trail_yet() {
        assert_eq!(trail(&[[0.0, 1.0, 0.0]], style::ACCENT), []);
        assert_eq!(trail(&[], style::ACCENT), []);
    }

    #[test]
    fn an_empty_room_is_just_the_floor() {
        assert_eq!(scene(&Session::default()), floor());
    }

    #[test]
    fn every_device_is_in_the_room_in_its_own_colour_over_its_trail() {
        let session = session_after(fixture::live_session());

        let shapes = scene(&session);

        let names: Vec<&str> = labels(&shapes).into_iter().map(|(_, text)| text).collect();
        assert_eq!(
            names,
            ["forward", "HP Windows Mixed Reality Headset", "WMR Left Controller", "WMR Right Controller"]
        );
        let devices = &session.frame.as_ref().unwrap().devices;
        for (index, device) in devices.iter().enumerate() {
            assert!(dots(&shapes).contains(&(device.position.unwrap(), tint(index))), "{}", device.name);
        }
        assert_ne!(tint(0), tint(1));
        assert_ne!(tint(1), tint(2));

        let faint = |shape: &Shape| matches!(shape, Shape::Line { color, .. } if color.a < 1.0 && *color != style::BORDER);
        let last_trail = shapes.iter().rposition(faint).unwrap();
        let first_label =
            shapes.iter().position(|shape| matches!(shape, Shape::Label { text, .. } if text != "forward"));
        assert!(last_trail < first_label.unwrap(), "trails are drawn under the devices");
        assert!(shapes.starts_with(&floor()));
    }
}
