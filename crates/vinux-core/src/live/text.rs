//! The live stream as text, for `vinux live` in a terminal.

use super::angles::yaw_pitch_roll;
use super::{Device, Frame, Hello, Monitor, Record, Space, State, Status};

/// Seconds between two printed frames. The stream itself is much faster.
const PRINT_EVERY: f64 = 1.0;

/// Turns a stream into lines for a person: who is being watched, one frame a
/// second, and every event the moment it happens.
#[derive(Debug, Default)]
pub struct Printer {
    monitor: Monitor,
    /// Stream time from which the next frame gets printed.
    next_frame: f64,
}

impl Printer {
    /// The text to print for the next record of the stream. Empty for a
    /// frame that is neither due nor eventful.
    pub fn feed(&mut self, record: &Record) -> String {
        match record {
            Record::Hello(hello) => {
                *self = Self::default();
                opening(hello)
            }
            Record::Frame(frame) => self.frame(frame),
            Record::Status(status) => closing(status),
        }
    }

    fn frame(&mut self, frame: &Frame) -> String {
        let events = self.monitor.observe(frame);
        let due = frame.time >= self.next_frame;
        if !due && events.is_empty() {
            return String::new();
        }

        let mut lines = vec![format!("\n{:>8.1} s", frame.time)];
        if due {
            self.next_frame = frame.time + PRINT_EVERY;
            let width = frame.devices.iter().map(|device| device.name.chars().count()).max().unwrap_or(0);
            lines.extend(frame.devices.iter().map(|device| device_line(device, width)));
        }
        lines.extend(events.iter().map(|event| format!("  + {}", event.describe())));
        lines.join("\n") + "\n"
    }
}

fn opening(hello: &Hello) -> String {
    let origin = match hello.space {
        Space::Stage => "the middle of the floor",
        Space::Local => "where the headset started",
    };
    let rotation_only = (!hello.tracks_position)
        .then_some("The runtime tracks rotation only: positions are a fixed guess, not where things are.\n");
    format!(
        "Watching {} {}. Positions are in metres from {origin}.\n{}",
        hello.runtime,
        hello.runtime_version,
        rotation_only.unwrap_or_default()
    )
}

fn closing(status: &Status) -> String {
    let state = match status.state {
        State::Waiting => "Waiting.",
        State::Unsupported => "Cannot watch this runtime.",
    };
    format!("{state} {}\n", status.detail)
}

/// One device: name, position, angles, and what the runtime is unsure of.
fn device_line(device: &Device, name_width: usize) -> String {
    let position = device
        .position
        .map_or_else(|| "no position".to_owned(), |[x, y, z]| format!("{x:+.2} {y:+.2} {z:+.2} m"));
    let rotation = device.orientation.map(yaw_pitch_roll).map_or_else(
        || "no rotation".to_owned(),
        |[yaw, pitch, roll]| format!("yaw {yaw:>+6.1}  pitch {pitch:>+6.1}  roll {roll:>+6.1}"),
    );
    let unsure = [
        (device.position.is_some() && !device.position_tracked, "position not tracked"),
        (device.orientation.is_some() && !device.orientation_tracked, "rotation not tracked"),
    ];
    let notes: Vec<&str> = unsure.into_iter().filter(|(applies, _)| *applies).map(|(_, note)| note).collect();

    let line = format!("  {:<name_width$}  {position:<19}   {rotation}   {}", device.name, notes.join(", "));
    line.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::FORMAT;

    fn hello(space: Space, tracks_position: bool) -> Record {
        Record::Hello(Hello {
            format: FORMAT,
            runtime: "Monado".into(),
            runtime_version: "25.1.0".into(),
            space,
            tracks_position,
        })
    }

    fn headset() -> Device {
        Device {
            id: 1,
            name: "Headset".into(),
            serial: String::new(),
            position: Some([0.0, 1.6, -0.25]),
            orientation: Some([0.0, 0.0, 0.0, 1.0]),
            position_tracked: true,
            orientation_tracked: true,
            velocity: None,
        }
    }

    fn frame(time: f64, devices: &[Device]) -> Record {
        Record::Frame(Frame { time, devices: devices.to_vec() })
    }

    /// Everything a fresh printer prints for `records`.
    fn printed(records: &[Record]) -> String {
        let mut printer = Printer::default();
        records.iter().map(|record| printer.feed(record)).collect()
    }

    #[test]
    fn the_stream_opens_by_saying_what_is_watched_and_where_the_origin_is() {
        assert_eq!(
            printed(&[hello(Space::Stage, true)]),
            "Watching Monado 25.1.0. Positions are in metres from the middle of the floor.\n"
        );
        assert_eq!(
            printed(&[hello(Space::Local, true)]),
            "Watching Monado 25.1.0. Positions are in metres from where the headset started.\n"
        );
    }

    #[test]
    fn a_runtime_that_only_tracks_rotation_is_called_out() {
        let text = printed(&[hello(Space::Stage, false)]);

        assert!(
            text.ends_with(
                "\nThe runtime tracks rotation only: positions are a fixed guess, not where things are.\n"
            ),
            "{text}"
        );
    }

    #[test]
    fn a_frame_lists_every_device_with_its_position_and_angles() {
        let turned = [0.0, 0.258_819_04, 0.0, 0.965_925_8]; // 30 degrees to the left
        let controller = Device {
            id: 2,
            name: "Left controller".into(),
            position: Some([-0.2, 1.1, -0.4]),
            orientation: Some(turned),
            ..headset()
        };

        let text = printed(&[frame(4.0, &[headset(), controller])]);

        assert_eq!(
            text,
            "\n     4.0 s\n  \
             Headset          +0.00 +1.60 -0.25 m   yaw   +0.0  pitch   +0.0  roll   +0.0\n  \
             Left controller  -0.20 +1.10 -0.40 m   yaw  +30.0  pitch   +0.0  roll   +0.0\n  \
             + Headset appeared\n  \
             + Left controller appeared\n"
        );
    }

    #[test]
    fn what_the_runtime_does_not_know_is_said_instead_of_shown_as_zero() {
        let lost = Device { position: None, orientation: None, ..headset() };
        let guessed = Device { position_tracked: false, orientation_tracked: false, ..headset() };

        let lost = printed(&[frame(0.0, &[lost])]);
        let guessed = printed(&[frame(0.0, &[guessed])]);

        assert!(lost.contains("  Headset  no position           no rotation\n"), "{lost}");
        assert!(guessed.contains("roll   +0.0   position not tracked, rotation not tracked\n"), "{guessed}");
    }

    #[test]
    fn frames_are_printed_once_a_second_however_fast_they_arrive() {
        let stream: Vec<Record> = (0..=60).map(|tick| frame(f64::from(tick) / 30.0, &[headset()])).collect();

        let text = printed(&stream);

        let stamps: Vec<&str> = text.lines().filter(|line| line.ends_with(" s")).map(str::trim).collect();
        assert_eq!(stamps, ["0.0 s", "1.0 s", "2.0 s"]);
    }

    #[test]
    fn an_event_between_two_printed_frames_is_printed_right_away() {
        let jumped = Device { position: Some([0.0, 1.6, -1.25]), ..headset() };

        let text = printed(&[frame(0.0, &[headset()]), frame(0.03, &[headset()]), frame(0.06, &[jumped])]);

        assert!(text.ends_with("\n     0.1 s\n  + Headset jumped 1.00 m between two samples\n"), "{text}");
    }

    #[test]
    fn a_status_says_why_there_is_nothing_to_show() {
        let waiting = Status { state: State::Waiting, detail: "No OpenXR runtime is running.".into() };
        let unsupported = Status { state: State::Unsupported, detail: "It cannot be watched.".into() };

        assert_eq!(printed(&[Record::Status(waiting)]), "Waiting. No OpenXR runtime is running.\n");
        assert_eq!(
            printed(&[Record::Status(unsupported)]),
            "Cannot watch this runtime. It cannot be watched.\n"
        );
    }

    #[test]
    fn a_reconnect_starts_over() {
        let text = printed(&[
            hello(Space::Stage, true),
            frame(7.5, &[headset()]),
            hello(Space::Stage, true),
            frame(0.0, &[headset()]),
        ]);

        assert_eq!(text.matches("+ Headset appeared").count(), 2);
        assert!(text.contains("\n     0.0 s\n"), "the clock starts again:\n{text}");
    }
}
