//! What the live view knows: the latest frame, where every device has just
//! been, and what went wrong along the way.

use std::collections::{BTreeMap, VecDeque};

use vinux_core::live::{Event, Frame, Hello, Monitor, Record, State, Status};

use super::camera::{Camera, Preset};
use super::space::Vec3;
use crate::feed::Line;

/// Seconds of movement every device leaves behind it.
pub const TRAIL_SECONDS: f64 = 3.0;
/// Events the log holds before the oldest fall off.
pub const EVENTS_KEPT: usize = 60;

const ENDED: &str = "The stream ended.";

/// How the view is connected to a runtime.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Link {
    /// The stream has not said anything yet.
    #[default]
    Connecting,
    Watching(Hello),
    /// There is no runtime to watch right now. The stream keeps trying.
    Waiting(String),
    /// The stream is over, and why.
    Stopped(String),
}

#[derive(Debug, Default)]
pub struct Session {
    pub link: Link,
    /// The picture: where every device is.
    pub frame: Option<Frame>,
    /// Whether the positions in the picture are measured. When the runtime
    /// tracks rotation only they are a fixed guess. Like the picture, this
    /// outlives the stream it came from.
    pub room_scale: bool,
    /// Where each device has been in the last [`TRAIL_SECONDS`], oldest
    /// first, by device id.
    pub trails: BTreeMap<u64, VecDeque<(f64, Vec3)>>,
    /// Newest first.
    pub events: VecDeque<Event>,
    pub camera: Camera,
    /// Whether the picture is held still. The log goes on.
    pub paused: bool,
    monitor: Monitor,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// The next line from `vinux live --json`.
    Line(Line),
    /// The next record of the stream.
    Record(Record),
    /// The stream is over.
    Ended,
    /// The pointer dragged the room this many pixels.
    Orbit {
        dx: f32,
        dy: f32,
    },
    /// The wheel turned this many notches towards the room.
    Zoom(f32),
    Look(Preset),
    Pause(bool),
}

impl Session {
    /// A session that has seen nothing yet, looking through this one's camera.
    pub fn fresh(&self) -> Self {
        Self { camera: self.camera, ..Self::default() }
    }

    pub fn update(&mut self, message: Message) {
        match message {
            Message::Line(Line::Text(line)) => self.read(&line),
            Message::Line(Line::Failed(why)) => {
                self.lose(Status { state: State::Unsupported, detail: why });
            }
            Message::Line(Line::Ended) => self.end(),
            Message::Record(Record::Hello(hello)) => self.connect(hello),
            Message::Record(Record::Frame(frame)) => self.sample(frame),
            Message::Record(Record::Status(status)) => self.lose(status),
            Message::Ended => self.end(),
            Message::Orbit { dx, dy } => self.camera = self.camera.orbit(dx, dy),
            Message::Zoom(notches) => self.camera = self.camera.zoom(notches),
            Message::Look(preset) => self.camera = preset.camera(),
            Message::Pause(paused) => self.pause(paused),
        }
    }

    /// Takes a line of the stream. One that is not a record is skipped: a
    /// newer vinux may write kinds this one does not know.
    fn read(&mut self, line: &str) {
        if let Ok(record) = vinux_core::live::decode(line) {
            self.update(Message::Record(record));
        }
    }

    /// A stream opened, for the first time or again: what came before says
    /// nothing about what comes next.
    fn connect(&mut self, hello: Hello) {
        self.room_scale = hello.tracks_position;
        self.link = Link::Watching(hello);
        self.start_over();
    }

    fn lose(&mut self, status: Status) {
        self.link = match status.state {
            State::Waiting => Link::Waiting(status.detail),
            State::Unsupported => Link::Stopped(status.detail),
        };
        self.start_over();
    }

    /// Empties the room. The log stays: it is what the user came to read.
    fn start_over(&mut self) {
        self.frame = None;
        self.trails.clear();
        self.monitor.reset();
    }

    /// The stream is over. If it said why, that reason stands.
    fn end(&mut self) {
        if !matches!(self.link, Link::Stopped(_)) {
            self.link = Link::Stopped(ENDED.to_owned());
        }
    }

    fn sample(&mut self, frame: Frame) {
        for event in self.monitor.observe(&frame) {
            self.events.push_front(event);
        }
        self.events.truncate(EVENTS_KEPT);
        if self.paused {
            return;
        }

        self.trails.retain(|id, _| frame.devices.iter().any(|device| device.id == *id));
        for device in &frame.devices {
            let trail = self.trails.entry(device.id).or_default();
            trail.extend(device.position.map(|position| (frame.time, position)));
            while trail.front().is_some_and(|(time, _)| frame.time - time > TRAIL_SECONDS) {
                trail.pop_front();
            }
        }
        self.frame = Some(frame);
    }

    fn pause(&mut self, paused: bool) {
        self.paused = paused;
        // The picture resumes somewhere else. A trail across the gap would
        // be a line nothing travelled along.
        if !paused {
            self.trails.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use vinux_core::fixture;
    use vinux_core::live::{Device, FORMAT, Space, What};

    use super::*;

    fn hello() -> Record {
        Record::Hello(Hello {
            format: FORMAT,
            runtime: "Monado(XRT)".into(),
            runtime_version: "25.1.0".into(),
            space: Space::Stage,
            tracks_position: true,
        })
    }

    fn device(position: Vec3, position_tracked: bool) -> Device {
        Device {
            id: 7,
            name: "Headset".into(),
            serial: String::new(),
            position: Some(position),
            orientation: Some([0.0, 0.0, 0.0, 1.0]),
            position_tracked,
            orientation_tracked: true,
            velocity: None,
        }
    }

    fn frame(time: f64, position: Vec3, position_tracked: bool) -> Record {
        Record::Frame(Frame { time, devices: vec![device(position, position_tracked)] })
    }

    fn after(records: impl IntoIterator<Item = Record>) -> Session {
        let mut session = Session::default();
        records.into_iter().for_each(|record| session.update(Message::Record(record)));
        session
    }

    fn feed(session: &mut Session, record: Record) {
        session.update(Message::Record(record));
    }

    fn whats(session: &Session) -> Vec<What> {
        session.events.iter().map(|event| event.what).collect()
    }

    #[test]
    fn it_is_connecting_until_a_hello_says_what_is_watched() {
        let mut session = Session::default();
        assert_eq!(session.link, Link::Connecting);

        feed(&mut session, hello());

        assert!(matches!(&session.link, Link::Watching(hello) if hello.runtime == "Monado(XRT)"));
    }

    #[test]
    fn the_latest_frame_is_the_picture() {
        let session = after([hello(), frame(0.0, [0.0, 1.6, 0.0], true), frame(0.03, [0.1, 1.6, 0.0], true)]);

        let picture = session.frame.unwrap();
        assert_eq!((picture.time, picture.devices[0].position), (0.03, Some([0.1, 1.6, 0.0])));
    }

    #[test]
    fn devices_leave_three_seconds_of_trail_oldest_first() {
        let session = after(fixture::live_session());

        assert_eq!(session.trails.len(), 3);
        for trail in session.trails.values() {
            let (oldest, newest) = (trail.front().unwrap().0, trail.back().unwrap().0);
            assert_eq!(newest, fixture::LIVE_SESSION_SECONDS);
            assert!(
                (TRAIL_SECONDS - 0.04..=TRAIL_SECONDS).contains(&(newest - oldest)),
                "{oldest}..{newest}"
            );
            assert!(trail.iter().zip(trail.iter().skip(1)).all(|(earlier, later)| earlier.0 < later.0));
        }
    }

    #[test]
    fn a_device_without_a_position_leaves_no_trail() {
        let nowhere = Device { position: None, ..device([0.0; 3], false) };

        let session = after([hello(), Record::Frame(Frame { time: 0.0, devices: vec![nowhere] })]);

        assert!(session.trails.values().all(VecDeque::is_empty));
    }

    #[test]
    fn a_device_that_disappears_takes_its_trail_with_it() {
        let other = Device { id: 8, ..device([1.0, 1.0, 0.0], true) };
        let both = Record::Frame(Frame { time: 0.0, devices: vec![device([0.0; 3], true), other] });

        let session = after([hello(), both, frame(0.03, [0.0; 3], true)]);

        assert_eq!(session.trails.keys().collect::<Vec<_>>(), [&7]);
    }

    #[test]
    fn what_goes_wrong_is_logged_newest_first() {
        let session = after(fixture::live_session());

        let wrong: Vec<String> = session
            .events
            .iter()
            .filter(|event| event.what != What::Appeared)
            .map(|event| event.describe())
            .collect();
        assert_eq!(wrong.len(), 4, "{wrong:?}");
        assert!(wrong[0].starts_with("WMR Right Controller jumped"), "{wrong:?}");
        assert_eq!(wrong[3], "WMR Left Controller lost position tracking");
        assert!(
            session
                .events
                .iter()
                .zip(session.events.iter().skip(1))
                .all(|(newer, older)| newer.time >= older.time)
        );
    }

    #[test]
    fn the_log_keeps_only_the_latest_events() {
        let flicker = (0..200).map(|tick| frame(f64::from(tick), [0.0, 1.6, 0.0], tick % 2 == 0));

        let session = after(std::iter::once(hello()).chain(flicker));

        assert_eq!(session.events.len(), EVENTS_KEPT);
        assert_eq!((session.events[0].time, session.events[0].what), (199.0, What::PositionLost));
    }

    #[test]
    fn a_reconnect_starts_over_without_inventing_a_jump() {
        let session =
            after([hello(), frame(10.0, [0.0, 1.6, 0.0], true), hello(), frame(0.0, [3.0, 1.6, 0.0], true)]);

        assert_eq!(whats(&session), [What::Appeared, What::Appeared]);
        assert_eq!(session.trails[&7].len(), 1, "the trail does not cross the reconnect");
    }

    #[test]
    fn while_the_runtime_is_away_the_room_is_empty_and_says_why() {
        let away = Record::Status(Status { state: State::Waiting, detail: "Monado went away.".into() });

        let session = after([hello(), frame(0.0, [0.0, 1.6, 0.0], true), away]);

        assert_eq!(session.link, Link::Waiting("Monado went away.".into()));
        assert_eq!(session.frame, None);
        assert!(session.trails.is_empty());
        assert_eq!(session.events.len(), 1, "the log is kept");
    }

    #[test]
    fn a_runtime_that_cannot_be_watched_stops_the_view_with_its_reason() {
        let unsupported =
            Record::Status(Status { state: State::Unsupported, detail: "SteamVR cannot be watched.".into() });
        let mut session = after([unsupported]);

        session.update(Message::Ended);

        assert_eq!(session.link, Link::Stopped("SteamVR cannot be watched.".into()));
    }

    #[test]
    fn a_stream_that_ends_says_so_and_leaves_its_last_picture() {
        let mut session = after([hello(), frame(0.0, [0.0, 1.6, 0.0], true)]);

        session.update(Message::Ended);

        assert_eq!(session.link, Link::Stopped("The stream ended.".into()));
        assert!(session.frame.is_some());
        assert!(session.room_scale, "the picture still means what it meant");
    }

    #[test]
    fn paused_the_picture_holds_still_while_the_log_goes_on() {
        let mut session = after([hello(), frame(0.0, [0.0, 1.6, 0.0], true)]);

        session.update(Message::Pause(true));
        feed(&mut session, frame(0.03, [0.2, 1.6, 0.0], false));

        assert_eq!(session.frame.as_ref().unwrap().time, 0.0);
        assert_eq!(session.trails[&7].len(), 1);
        assert_eq!(whats(&session), [What::PositionLost, What::Appeared]);
    }

    #[test]
    fn resuming_picks_the_picture_up_again_with_a_fresh_trail() {
        let mut session =
            after([hello(), frame(0.0, [0.0, 1.6, 0.0], true), frame(0.03, [0.0, 1.6, 0.0], true)]);
        session.update(Message::Pause(true));
        feed(&mut session, frame(2.0, [1.0, 1.6, 0.0], true));

        session.update(Message::Pause(false));
        feed(&mut session, frame(2.03, [1.0, 1.6, 0.0], true));

        assert_eq!(session.frame.as_ref().unwrap().time, 2.03);
        assert_eq!(session.trails[&7].len(), 1, "no line across the time it was paused");
        assert_eq!(whats(&session), [What::Appeared], "moving while paused is not a jump");
    }

    #[test]
    fn it_reads_the_stream_line_by_line_and_skips_what_it_does_not_know() {
        let lines =
            fixture::live_session().into_iter().take(2).map(|record| vinux_core::live::encode(&record));
        let mut session = Session::default();

        session.update(Message::Line(Line::Text("{\"kind\":\"from-the-future\"}".into())));
        lines.for_each(|line| session.update(Message::Line(Line::Text(line))));

        assert!(matches!(session.link, Link::Watching(_)));
        assert_eq!(session.frame.as_ref().map(|frame| frame.devices.len()), Some(3));
    }

    #[test]
    fn a_command_that_could_not_start_or_ended_stops_the_view() {
        let mut session = Session::default();
        session.update(Message::Line(Line::Failed("vinux could not start".into())));
        session.update(Message::Line(Line::Ended));
        assert_eq!(session.link, Link::Stopped("vinux could not start".into()));

        let mut session = after([hello()]);
        session.update(Message::Line(Line::Ended));
        assert_eq!(session.link, Link::Stopped("The stream ended.".into()));
    }

    #[test]
    fn a_fresh_session_keeps_nothing_but_the_camera() {
        let mut seen = after(fixture::live_session());
        seen.update(Message::Look(Preset::Side));
        seen.update(Message::Pause(true));

        let fresh = seen.fresh();

        assert_eq!(fresh.camera, Preset::Side.camera());
        assert_eq!(fresh.link, Link::Connecting);
        assert!(fresh.frame.is_none() && fresh.trails.is_empty() && fresh.events.is_empty() && !fresh.paused);
    }

    #[test]
    fn the_pointer_and_the_buttons_move_the_camera() {
        let mut session = Session::default();
        let start = session.camera;

        session.update(Message::Orbit { dx: 10.0, dy: 5.0 });
        assert_eq!(session.camera, start.orbit(10.0, 5.0));

        session.update(Message::Zoom(2.0));
        assert_eq!(session.camera, start.orbit(10.0, 5.0).zoom(2.0));

        session.update(Message::Look(Preset::Top));
        assert_eq!(session.camera, Preset::Top.camera());
    }
}
