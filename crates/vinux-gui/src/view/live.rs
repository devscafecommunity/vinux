//! The live view screen: the room, the devices in it and what happened.

use iced::widget::{canvas, column, container, row, scrollable, space, text};
use iced::{Alignment, Color, Fill, Font};
use vinux_core::live::{Device, Event, ROTATION_ONLY, What, signed, yaw_pitch_roll};

use super::widgets::{BOLD, El, SEMIBOLD, action, chip, dim, section_title};
use crate::app::Message;
use crate::live::{self, Link, Preset, Session, Viewport, tint};
use crate::style;

/// Width of the column beside the room: wide enough for three angles of
/// three digits each on one line.
const SIDE_WIDTH: f32 = 352.0;

const HOW_TO_LOOK: &str = "Drag to turn the room, scroll to move closer.";
const PAUSED: &str = "Paused. The picture holds still; the log goes on.";

/// The views the camera can be sent to, as they are labelled.
const VIEWS: [(&str, Preset); 3] = [("Room", Preset::Room), ("Top", Preset::Top), ("Side", Preset::Side)];

pub fn view(session: &Session) -> El<'_> {
    let room = container(canvas(Viewport { session }).width(Fill).height(Fill)).padding(1).style(style::card);
    let looks = VIEWS
        .map(|(label, preset)| action(label, style::tool, Some(Message::Live(live::Message::Look(preset)))));
    let under_the_room =
        row![dim(HOW_TO_LOOK), space::horizontal()].extend(looks).spacing(8).align_y(Alignment::Center);
    let side = column![devices(session), events(session)].spacing(16).width(SIDE_WIDTH);

    column![
        connection(session),
        row![column![room, under_the_room].spacing(10), side].spacing(16).height(Fill),
    ]
    .spacing(12)
    .padding(iced::Padding { top: 8.0, right: 24.0, bottom: 24.0, left: 24.0 })
    .height(Fill)
    .into()
}

// ---- the connection ---------------------------------------------------------

/// What the view is connected to, in a colour, a headline and the lines
/// under it.
fn status(session: &Session) -> (Color, String, Vec<(String, Color)>) {
    let plain = |line: &str| (line.to_owned(), style::TEXT_DIM);
    let (tint, headline, mut lines) = match &session.link {
        Link::Connecting => (style::TEXT_FAINT, "Connecting…".to_owned(), Vec::new()),
        Link::Watching(hello) => {
            let origin = format!("Positions are in metres from {}.", hello.space.origin());
            let rotation_only = (!hello.tracks_position).then(|| (ROTATION_ONLY.to_owned(), style::WARN));
            let lines = std::iter::once(plain(&origin)).chain(rotation_only).collect();
            (style::OK, format!("Watching {} {}", hello.runtime, hello.runtime_version), lines)
        }
        Link::Waiting(why) => (style::WARN, "Waiting for a runtime".to_owned(), vec![plain(why)]),
        Link::Stopped(why) => (style::TEXT_FAINT, "Not watching".to_owned(), vec![plain(why)]),
    };
    lines.extend(session.paused.then(|| (PAUSED.to_owned(), style::WARN)));
    (tint, headline, lines)
}

/// The one thing to do about the connection, when there is one.
fn control(session: &Session) -> Option<El<'_>> {
    let pause = |paused| Some(Message::Live(live::Message::Pause(paused)));
    match (&session.link, session.paused) {
        (Link::Stopped(_), _) => Some(action("Watch again", style::primary, Some(Message::OpenLive))),
        (Link::Watching(_), false) => Some(action("Pause", style::tool, pause(true))),
        (Link::Watching(_), true) => Some(action("Resume", style::primary, pause(false))),
        (Link::Connecting | Link::Waiting(_), _) => None,
    }
}

fn connection(session: &Session) -> El<'_> {
    let (tint, headline, lines) = status(session);
    let light = container(space().width(12).height(12)).style(style::swatch(tint));
    let lines = lines.into_iter().map(|(line, color)| text(line).size(13).color(color).into());
    let words = column![text(headline).size(18).font(BOLD)].extend(lines).spacing(4);

    container(row![light, words.width(Fill)].push(control(session)).spacing(16).align_y(Alignment::Center))
        .padding([14, 20])
        .width(Fill)
        .style(style::tinted_card(tint))
        .into()
}

// ---- the devices ------------------------------------------------------------

/// How well a device is tracked, as a label and its colour. `room_scale` is
/// whether the runtime follows positions at all.
fn tracking(device: &Device, room_scale: bool) -> (&'static str, Color) {
    match (device.orientation_tracked, device.position_tracked, room_scale) {
        (false, ..) => ("Not tracked", style::FAIL),
        (true, _, false) => ("Rotation only", style::INFO),
        (true, false, true) => ("Position lost", style::WARN),
        (true, true, true) => ("Tracked", style::OK),
    }
}

fn position_text(position: Option<[f32; 3]>) -> String {
    let [x, y, z] = match position {
        Some(position) => position.map(|metres| signed(metres, 2)),
        None => return "no position".to_owned(),
    };
    format!("x {x}   y {y}   z {z} m")
}

fn rotation_text(orientation: Option<[f32; 4]>) -> String {
    let [yaw, pitch, roll] = match orientation {
        Some(orientation) => yaw_pitch_roll(orientation).map(|degrees| signed(degrees, 1)),
        None => return "no rotation".to_owned(),
    };
    format!("yaw {yaw}°   pitch {pitch}°   roll {roll}°")
}

fn numbers<'a>(line: String) -> El<'a> {
    text(line).size(12).font(Font::MONOSPACE).color(style::TEXT_DIM).into()
}

/// One device in the list.
struct Row<'a> {
    device: &'a Device,
    /// The colour it has in the room.
    colour: Color,
    /// Whether the runtime follows positions at all.
    room_scale: bool,
}

/// The devices of the picture, in the order the runtime lists them.
fn rows(session: &Session) -> Vec<Row<'_>> {
    let listed: &[Device] = session.frame.as_ref().map_or(&[], |frame| &frame.devices);
    let row = |(index, device)| Row { device, colour: tint(index), room_scale: session.room_scale };
    listed.iter().enumerate().map(row).collect()
}

fn device_block(row: Row<'_>) -> El<'_> {
    let device = row.device;
    let swatch = container(space().width(10).height(10)).style(style::swatch(row.colour));
    let name = row![swatch, text(&device.name).size(13).font(SEMIBOLD)].spacing(8).align_y(Alignment::Center);
    let (label, tint) = tracking(device, row.room_scale);

    column![
        name,
        chip(label.to_owned(), tint),
        numbers(position_text(device.position)),
        numbers(rotation_text(device.orientation)),
    ]
    .spacing(6)
    .into()
}

fn panel<'a>(title: &'a str, body: impl Into<El<'a>>) -> El<'a> {
    container(column![section_title(title), body.into()].spacing(12))
        .padding(16)
        .width(Fill)
        .style(style::card)
        .into()
}

fn devices(session: &Session) -> El<'_> {
    let rows = rows(session);
    let nobody = rows.is_empty().then(|| dim("No devices yet."));

    panel("Devices", column(rows.into_iter().map(device_block)).push(nobody).spacing(14))
}

// ---- the log ----------------------------------------------------------------

/// Whether an event is something going wrong or just something happening.
const fn severity(what: What) -> Color {
    match what {
        What::Appeared | What::PositionRegained | What::OrientationRegained => style::TEXT_DIM,
        What::Disappeared | What::PositionLost | What::OrientationLost | What::Jumped(_) => style::WARN,
    }
}

fn event_row(event: &Event) -> El<'_> {
    let when = text(format!("{:.1} s", event.time)).size(11).font(Font::MONOSPACE).color(style::TEXT_FAINT);
    let what = text(event.describe()).size(12).color(severity(event.what));
    row![container(when).width(52).align_x(Alignment::End), what.width(Fill)].spacing(10).into()
}

fn events(session: &Session) -> El<'_> {
    let rows = session.events.iter().map(event_row);
    let nothing = session.events.is_empty().then(|| dim("Nothing has happened yet."));
    // Room on the right for the scrollbar, which floats over the content.
    let beside_the_bar = iced::Padding { right: 14.0, ..iced::Padding::ZERO };
    let log = scrollable(column(rows).push(nothing).spacing(8).padding(beside_the_bar)).height(Fill);

    container(column![section_title("Events"), log].spacing(12))
        .padding(16)
        .width(Fill)
        .height(Fill)
        .style(style::card)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(position_tracked: bool, orientation_tracked: bool) -> Device {
        Device {
            id: 1,
            name: "Headset".into(),
            serial: String::new(),
            position: Some([0.0, 1.6, 0.0]),
            orientation: Some([0.0, 0.0, 0.0, 1.0]),
            position_tracked,
            orientation_tracked,
            velocity: None,
        }
    }

    #[test]
    fn tracking_is_named_for_what_the_runtime_can_know() {
        let label =
            |position, orientation, room_scale| tracking(&device(position, orientation), room_scale).0;

        assert_eq!(label(true, true, true), "Tracked");
        assert_eq!(label(false, true, true), "Position lost");
        assert_eq!(label(true, false, true), "Not tracked");
        assert_eq!(label(false, false, true), "Not tracked");
        // Without room scale there is no position to lose, whatever is claimed.
        assert_eq!(label(true, true, false), "Rotation only");
        assert_eq!(label(false, true, false), "Rotation only");
        assert_eq!(label(false, false, false), "Not tracked");
    }

    #[test]
    fn the_list_names_each_device_in_the_colour_it_has_in_the_room() {
        let mut session = Session::default();
        for record in vinux_core::fixture::live_session() {
            session.update(live::Message::Record(record));
        }

        let listed: Vec<(&str, Color)> =
            rows(&session).into_iter().map(|row| (row.device.name.as_str(), row.colour)).collect();

        assert_eq!(
            listed,
            [
                ("HP Windows Mixed Reality Headset", tint(0)),
                ("WMR Left Controller", tint(1)),
                ("WMR Right Controller", tint(2)),
            ]
        );
    }

    #[test]
    fn positions_and_rotations_read_the_same_whatever_their_sign() {
        assert_eq!(position_text(Some([0.6, 1.65, -0.0000001])), "x +0.60   y +1.65   z +0.00 m");
        assert_eq!(position_text(Some([-1.234, 0.0, -2.5])), "x -1.23   y +0.00   z -2.50 m");
        assert_eq!(position_text(None), "no position");

        let quarter_left = [0.0, std::f32::consts::FRAC_1_SQRT_2, 0.0, std::f32::consts::FRAC_1_SQRT_2];
        assert_eq!(rotation_text(Some(quarter_left)), "yaw +90.0°   pitch +0.0°   roll +0.0°");
        assert_eq!(rotation_text(None), "no rotation");
    }

    #[test]
    fn losing_something_stands_out_from_getting_it_back() {
        for wrong in [What::Disappeared, What::PositionLost, What::OrientationLost, What::Jumped(0.5)] {
            assert_eq!(severity(wrong), style::WARN, "{wrong:?}");
        }
        for fine in [What::Appeared, What::PositionRegained, What::OrientationRegained] {
            assert_eq!(severity(fine), style::TEXT_DIM, "{fine:?}");
        }
    }
}
