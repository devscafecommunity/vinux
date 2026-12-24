//! Turning a stream of frames into the things worth noticing.

use super::{Device, Frame};

/// How far a device may move between two samples before it counts as a jump
/// rather than motion, and how close together those samples have to be. A
/// hand swings at a few metres per second; this is ten times that.
const JUMP_METRES: f32 = 0.3;
const JUMP_WITHIN_SECONDS: f64 = 0.1;

/// Something that happened to a device.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// Stream time of the frame it was seen in.
    pub time: f64,
    pub device: String,
    pub what: What,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum What {
    Appeared,
    Disappeared,
    PositionLost,
    PositionRegained,
    OrientationLost,
    OrientationRegained,
    /// The position moved this many metres from one sample to the next.
    Jumped(f32),
}

/// Remembers the last frame and reports what changed in the next one.
#[derive(Debug, Default)]
pub struct Monitor {
    last: Option<Frame>,
}

impl Monitor {
    /// Takes the next frame of the stream and returns what happened in it.
    pub fn observe(&mut self, frame: &Frame) -> Vec<Event> {
        let event = |device: &Device, what| Event { time: frame.time, device: device.name.clone(), what };
        let last = self.last.replace(frame.clone());
        let before: &[Device] = last.as_ref().map_or(&[], |last| &last.devices);
        let elapsed = last.as_ref().map_or(f64::INFINITY, |last| frame.time - last.time);
        let known = |devices: &[Device], id| devices.iter().any(|device| device.id == id);

        let mut events = Vec::new();
        for device in &frame.devices {
            match before.iter().find(|previous| previous.id == device.id) {
                None => events.push(event(device, What::Appeared)),
                Some(previous) => {
                    events.extend(changes(previous, device, elapsed).map(|what| event(device, what)));
                }
            }
        }
        let gone = before.iter().filter(|device| !known(&frame.devices, device.id));
        events.extend(gone.map(|device| event(device, What::Disappeared)));
        events
    }

    /// Forgets the last frame: the stream reconnected, so the next frame is a
    /// fresh start and not a change.
    pub fn reset(&mut self) {
        self.last = None;
    }
}

impl Event {
    /// The event as a sentence.
    pub fn describe(&self) -> String {
        let device = &self.device;
        match self.what {
            What::Appeared => format!("{device} appeared"),
            What::Disappeared => format!("{device} disappeared"),
            What::PositionLost => format!("{device} lost position tracking"),
            What::PositionRegained => format!("{device} has position tracking again"),
            What::OrientationLost => format!("{device} lost rotation tracking"),
            What::OrientationRegained => format!("{device} has rotation tracking again"),
            What::Jumped(metres) => format!("{device} jumped {metres:.2} m between two samples"),
        }
    }
}

/// What changed for one device from one sample to the next, `elapsed`
/// seconds later.
fn changes(before: &Device, now: &Device, elapsed: f64) -> impl Iterator<Item = What> {
    let tracking = [
        (before.position_tracked, now.position_tracked, What::PositionLost, What::PositionRegained),
        (
            before.orientation_tracked,
            now.orientation_tracked,
            What::OrientationLost,
            What::OrientationRegained,
        ),
    ];
    let transitions = tracking.into_iter().filter_map(|(was, is, lost, regained)| match (was, is) {
        (true, false) => Some(lost),
        (false, true) => Some(regained),
        _ => None,
    });
    transitions.chain(jump(before, now, elapsed))
}

fn jump(before: &Device, now: &Device, elapsed: f64) -> Option<What> {
    let (from, to) = (before.position?, now.position?);
    let distance = (0..3).map(|axis| (to[axis] - from[axis]).powi(2)).sum::<f32>().sqrt();
    (elapsed <= JUMP_WITHIN_SECONDS && distance >= JUMP_METRES).then_some(What::Jumped(distance))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: u64, name: &str, position: [f32; 3]) -> Device {
        Device {
            id,
            name: name.into(),
            serial: String::new(),
            position: Some(position),
            orientation: Some([0.0, 0.0, 0.0, 1.0]),
            position_tracked: true,
            orientation_tracked: true,
            velocity: None,
        }
    }

    fn headset(position: [f32; 3]) -> Device {
        device(1, "Headset", position)
    }

    fn frame(time: f64, devices: &[Device]) -> Frame {
        Frame { time, devices: devices.to_vec() }
    }

    /// What a monitor reports for the last of `frames`.
    fn last_events(frames: &[Frame]) -> Vec<(String, What)> {
        let mut monitor = Monitor::default();
        let events = frames.iter().map(|frame| monitor.observe(frame)).last().unwrap_or_default();
        events.into_iter().map(|event| (event.device, event.what)).collect()
    }

    #[test]
    fn the_first_frame_introduces_every_device() {
        let controller = device(2, "Left controller", [0.0; 3]);

        let events = last_events(&[frame(0.0, &[headset([0.0; 3]), controller])]);

        assert_eq!(events, [("Headset".into(), What::Appeared), ("Left controller".into(), What::Appeared)]);
    }

    #[test]
    fn nothing_is_reported_while_nothing_changes() {
        let still = [frame(0.0, &[headset([0.0; 3])]), frame(0.03, &[headset([0.0; 3])])];

        assert_eq!(last_events(&still), []);
    }

    #[test]
    fn devices_are_followed_by_id_as_they_come_and_go() {
        let controller = device(2, "Left controller", [0.0; 3]);
        let both = frame(0.0, &[headset([0.0; 3]), controller.clone()]);

        let gone = last_events(&[both.clone(), frame(0.03, &[headset([0.0; 3])])]);
        let back = last_events(&[frame(0.0, &[headset([0.0; 3])]), both]);

        assert_eq!(gone, [("Left controller".into(), What::Disappeared)]);
        assert_eq!(back, [("Left controller".into(), What::Appeared)]);
    }

    #[test]
    fn losing_and_regaining_tracking_is_reported_per_component() {
        let lost = Device { position_tracked: false, ..headset([0.0; 3]) };
        let blind = Device { orientation_tracked: false, ..headset([0.0; 3]) };
        let fine = headset([0.0; 3]);
        let at = |time, device: &Device| frame(time, std::slice::from_ref(device));

        assert_eq!(last_events(&[at(0.0, &fine), at(0.03, &lost)]), [("Headset".into(), What::PositionLost)]);
        assert_eq!(
            last_events(&[at(0.0, &lost), at(0.03, &fine)]),
            [("Headset".into(), What::PositionRegained)]
        );
        assert_eq!(
            last_events(&[at(0.0, &fine), at(0.03, &blind)]),
            [("Headset".into(), What::OrientationLost)]
        );
        assert_eq!(
            last_events(&[at(0.0, &blind), at(0.03, &fine)]),
            [("Headset".into(), What::OrientationRegained)]
        );
    }

    #[test]
    fn a_position_that_teleports_between_samples_is_a_jump() {
        let frames = [frame(1.0, &[headset([0.0, 1.5, 0.0])]), frame(1.03, &[headset([0.0, 1.5, -0.5])])];

        assert_eq!(last_events(&frames), [("Headset".into(), What::Jumped(0.5))]);
    }

    #[test]
    fn ordinary_motion_and_gaps_in_the_stream_are_not_jumps() {
        // A fast hand: 3 m/s.
        let moving = [frame(1.0, &[headset([0.0; 3])]), frame(1.03, &[headset([0.09, 0.0, 0.0])])];
        // Half a metre, but over a second without samples.
        let gap = [frame(1.0, &[headset([0.0; 3])]), frame(2.0, &[headset([0.5, 0.0, 0.0])])];
        // No position before, so nothing to jump from.
        let found = [
            frame(1.0, &[Device { position: None, ..headset([0.0; 3]) }]),
            frame(1.03, &[headset([2.0, 0.0, 0.0])]),
        ];

        assert_eq!(last_events(&moving), []);
        assert_eq!(last_events(&gap), []);
        assert_eq!(last_events(&found), []);
    }

    #[test]
    fn after_a_reset_the_next_frame_is_a_fresh_start() {
        let mut monitor = Monitor::default();
        monitor.observe(&frame(5.0, &[headset([0.0; 3])]));

        monitor.reset();
        let events = monitor.observe(&frame(0.0, &[headset([3.0, 0.0, 0.0])]));

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].what, What::Appeared);
        assert_eq!(events[0].time, 0.0);
    }

    #[test]
    fn events_read_as_sentences() {
        let say = |what| Event { time: 0.0, device: "Headset".into(), what }.describe();

        assert_eq!(say(What::Appeared), "Headset appeared");
        assert_eq!(say(What::Disappeared), "Headset disappeared");
        assert_eq!(say(What::PositionLost), "Headset lost position tracking");
        assert_eq!(say(What::PositionRegained), "Headset has position tracking again");
        assert_eq!(say(What::OrientationLost), "Headset lost rotation tracking");
        assert_eq!(say(What::OrientationRegained), "Headset has rotation tracking again");
        assert_eq!(say(What::Jumped(0.52)), "Headset jumped 0.52 m between two samples");
    }
}
