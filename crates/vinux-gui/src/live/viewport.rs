//! The canvas the room is drawn on, and the pointer that turns it.

use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke, Text};
use iced::widget::text;
use iced::{Point, Rectangle, Renderer, Theme, Vector, alignment};

use super::camera::{Camera, Pixel};
use super::scene::{Anchor, Shape, scene};
use super::session::{Message, Session};

/// Pixels of a touchpad scroll that count as one notch of a wheel.
const PIXELS_PER_NOTCH: f32 = 40.0;
/// How far a label sits from the point it names: to the side, and above or
/// below.
const LABEL_OFFSET: (f32, f32) = (10.0, 11.0);
const LABEL_SIZE: f32 = 12.0;

/// Draws a session's room.
pub struct Viewport<'a> {
    pub session: &'a Session,
}

/// A drag in progress: where the pointer last was.
#[derive(Debug, Default, PartialEq)]
pub struct Drag(Option<Point>);

/// What a pointer event means for the view. `over` is where the pointer is
/// while it is over the canvas.
fn react(drag: &mut Drag, event: &mouse::Event, over: Option<Point>) -> Option<Message> {
    match event {
        mouse::Event::ButtonPressed(mouse::Button::Left) => {
            drag.0 = over;
            None
        }
        mouse::Event::ButtonReleased(mouse::Button::Left) => {
            drag.0 = None;
            None
        }
        mouse::Event::CursorMoved { position } => {
            let from = drag.0?;
            drag.0 = Some(*position);
            Some(Message::Orbit { dx: position.x - from.x, dy: position.y - from.y })
        }
        mouse::Event::WheelScrolled { delta } => over.map(|_| Message::Zoom(notches(*delta))),
        _ => None,
    }
}

/// A scroll as notches of a wheel, positive away from the user.
fn notches(delta: mouse::ScrollDelta) -> f32 {
    match delta {
        mouse::ScrollDelta::Lines { y, .. } => y,
        mouse::ScrollDelta::Pixels { y, .. } => y / PIXELS_PER_NOTCH,
    }
}

impl canvas::Program<crate::Message> for Viewport<'_> {
    type State = Drag;

    fn update(
        &self,
        drag: &mut Drag,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<crate::Message>> {
        let canvas::Event::Mouse(event) = event else { return None };
        let message = react(drag, event, cursor.position_over(bounds))?;
        Some(canvas::Action::publish(crate::Message::Live(message)).and_capture())
    }

    fn draw(
        &self,
        _drag: &Drag,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let size = [bounds.width, bounds.height];
        for shape in scene(self.session) {
            paint(&mut frame, &self.session.camera, size, shape);
        }
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(&self, drag: &Drag, bounds: Rectangle, cursor: mouse::Cursor) -> mouse::Interaction {
        match (drag.0.is_some(), cursor.is_over(bounds)) {
            (true, _) => mouse::Interaction::Grabbing,
            (false, true) => mouse::Interaction::Grab,
            (false, false) => mouse::Interaction::default(),
        }
    }
}

/// Where a label goes from its point, and which of its ends stays there.
const fn placed(anchor: Anchor) -> (Vector, text::Alignment) {
    let (aside, apart) = LABEL_OFFSET;
    match anchor {
        Anchor::Centred => (Vector::new(0.0, 0.0), text::Alignment::Center),
        Anchor::AboveRight => (Vector::new(aside, -apart), text::Alignment::Left),
        Anchor::BelowRight => (Vector::new(aside, apart), text::Alignment::Left),
        Anchor::AboveLeft => (Vector::new(-aside, -apart), text::Alignment::Right),
        Anchor::BelowLeft => (Vector::new(-aside, apart), text::Alignment::Right),
    }
}

fn point([x, y]: Pixel) -> Point {
    Point::new(x, y)
}

/// Draws one shape as the camera sees it, or nothing when it is out of sight.
fn paint(frame: &mut Frame, camera: &Camera, size: Pixel, shape: Shape) {
    match shape {
        Shape::Line { from, to, color, width } => {
            let Some((from, to)) = camera.segment(from, to, size) else { return };
            let stroke = Stroke::default().with_color(color).with_width(width);
            frame.stroke(&Path::line(point(from), point(to)), stroke);
        }
        Shape::Dot { at, radius, color } => {
            let Some(at) = camera.project(at, size) else { return };
            frame.fill(&Path::circle(point(at), radius), color);
        }
        Shape::Label { at, text, color, anchor } => {
            let Some(at) = camera.project(at, size) else { return };
            let (offset, align_x) = placed(anchor);
            frame.fill_text(Text {
                content: text,
                position: point(at) + offset,
                color,
                size: LABEL_SIZE.into(),
                align_x,
                align_y: alignment::Vertical::Center,
                ..Text::default()
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::mouse::{Button, Event, ScrollDelta};

    use super::*;

    const INSIDE: Option<Point> = Some(Point::new(100.0, 100.0));

    fn moved(x: f32, y: f32) -> Event {
        Event::CursorMoved { position: Point::new(x, y) }
    }

    /// What the view is told as `events` arrive, each with where the pointer
    /// is over the canvas.
    fn told(events: &[(Event, Option<Point>)]) -> Vec<Message> {
        let mut drag = Drag::default();
        events.iter().filter_map(|(event, over)| react(&mut drag, event, *over)).collect()
    }

    #[test]
    fn pressing_on_the_room_and_moving_turns_it_by_how_far_the_pointer_went() {
        let messages = told(&[
            (Event::ButtonPressed(Button::Left), INSIDE),
            (moved(110.0, 96.0), INSIDE),
            (moved(125.0, 96.0), INSIDE),
        ]);

        assert_eq!(messages, [Message::Orbit { dx: 10.0, dy: -4.0 }, Message::Orbit { dx: 15.0, dy: 0.0 }]);
    }

    #[test]
    fn moving_without_pressing_does_nothing() {
        assert_eq!(told(&[(moved(110.0, 96.0), INSIDE), (moved(125.0, 96.0), INSIDE)]), []);
    }

    #[test]
    fn a_press_outside_the_room_does_not_grab_it() {
        assert_eq!(told(&[(Event::ButtonPressed(Button::Left), None), (moved(110.0, 96.0), INSIDE)]), []);
    }

    #[test]
    fn only_the_left_button_grabs() {
        assert_eq!(told(&[(Event::ButtonPressed(Button::Right), INSIDE), (moved(110.0, 96.0), INSIDE)]), []);
    }

    #[test]
    fn letting_go_ends_the_drag() {
        let messages = told(&[
            (Event::ButtonPressed(Button::Left), INSIDE),
            (Event::ButtonReleased(Button::Left), INSIDE),
            (moved(110.0, 96.0), INSIDE),
        ]);

        assert_eq!(messages, []);
    }

    #[test]
    fn a_drag_carries_on_when_the_pointer_leaves_the_canvas() {
        let messages = told(&[
            (Event::ButtonPressed(Button::Left), INSIDE),
            (moved(-20.0, 100.0), None),
            (moved(-30.0, 100.0), None),
        ]);

        assert_eq!(messages, [Message::Orbit { dx: -120.0, dy: 0.0 }, Message::Orbit { dx: -10.0, dy: 0.0 }]);
    }

    #[test]
    fn the_wheel_zooms_only_over_the_room() {
        let wheel = Event::WheelScrolled { delta: ScrollDelta::Lines { x: 0.0, y: 2.0 } };

        assert_eq!(told(&[(wheel, INSIDE)]), [Message::Zoom(2.0)]);
        assert_eq!(told(&[(wheel, None)]), []);
    }

    #[test]
    fn a_touchpad_scrolls_in_pixels_forty_to_the_notch() {
        let swipe = Event::WheelScrolled { delta: ScrollDelta::Pixels { x: 3.0, y: -80.0 } };

        assert_eq!(told(&[(swipe, INSIDE)]), [Message::Zoom(-2.0)]);
    }
}
