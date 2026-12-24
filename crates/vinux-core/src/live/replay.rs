//! Playing a recorded stream back at the speed it was made.
//!
//! A recording is the output of `vinux live --json`, saved to a file.

use super::{DecodeError, Record, decode};

/// Environment variable that makes `vinux live` play a recording instead of
/// watching the runtime.
pub const REPLAY_ENV: &str = "VINUX_REPLAY";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReplayError {
    #[error("line {line} is {source}")]
    Line { line: usize, source: DecodeError },
    #[error("there are no frames in it")]
    Empty,
}

/// Reads a recording. Blank lines are skipped; anything else has to be a record.
pub fn parse(text: &str) -> Result<Vec<Record>, ReplayError> {
    let lines = text.lines().enumerate().filter(|(_, line)| !line.trim().is_empty());
    let records: Vec<Record> = lines
        .map(|(index, line)| decode(line).map_err(|source| ReplayError::Line { line: index + 1, source }))
        .collect::<Result<_, _>>()?;
    let has_frames = records.iter().any(|record| matches!(record, Record::Frame(_)));
    if has_frames { Ok(records) } else { Err(ReplayError::Empty) }
}

/// Seconds to wait before each record so the frames come out as far apart as
/// they were recorded. A hello restarts the clock, as a reconnect did.
pub fn delays(records: &[Record]) -> Vec<f64> {
    let mut previous: Option<f64> = None;
    let mut delay = |record: &Record| match record {
        Record::Frame(frame) => {
            let since = previous.replace(frame.time).map_or(0.0, |before| frame.time - before);
            since.max(0.0)
        }
        Record::Hello(_) => {
            previous = None;
            0.0
        }
        Record::Status(_) => 0.0,
    };
    records.iter().map(&mut delay).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::{FORMAT, Frame, Hello, Space, State, Status};

    fn hello() -> Record {
        Record::Hello(Hello {
            format: FORMAT,
            runtime: "Monado".into(),
            runtime_version: "25.1.0".into(),
            space: Space::Stage,
            tracks_position: true,
        })
    }

    fn frame(time: f64) -> Record {
        Record::Frame(Frame { time, devices: Vec::new() })
    }

    #[test]
    fn a_recording_is_read_line_by_line() {
        let text = format!(
            "{}\n\n{}\n{}\n",
            crate::live::encode(&hello()),
            crate::live::encode(&frame(0.0)),
            crate::live::encode(&frame(0.5))
        );

        assert_eq!(parse(&text), Ok(vec![hello(), frame(0.0), frame(0.5)]));
    }

    /// One second recorded from an HP VR1000 on Monado 25.1.0 with no
    /// positional tracking: the headset lay still while its yaw drifted.
    #[test]
    fn reads_what_a_real_runtime_wrote() {
        let records = parse(include_str!("testdata/hp-vr1000-3dof.jsonl")).unwrap();

        let Record::Hello(hello) = &records[0] else { panic!("a recording opens with a hello") };
        assert_eq!(
            (hello.runtime.as_str(), hello.space, hello.tracks_position),
            ("Monado(XRT)", Space::Stage, false)
        );
        let frames: Vec<&Frame> = records
            .iter()
            .filter_map(|record| match record {
                Record::Frame(frame) => Some(frame),
                _ => None,
            })
            .collect();
        assert_eq!(frames.len(), 30);
        assert!(frames.iter().all(|frame| frame.devices[0].name == "HP Windows Mixed Reality Headset"));
        assert!(frames.iter().all(|frame| frame.devices[0].position == Some([0.0, 1.6, 0.0])));
        let total: f64 = delays(&records).iter().sum();
        assert!((0.9..1.1).contains(&total), "30 samples a second: {total}");
    }

    #[test]
    fn a_line_that_is_not_a_record_is_named_by_its_number() {
        let text = format!(
            "{}\n{}\nmonado crashed here\n",
            crate::live::encode(&hello()),
            crate::live::encode(&frame(0.0))
        );

        let error = parse(&text).unwrap_err();

        assert!(error.to_string().starts_with("line 3 is not a live stream record: "), "{error}");
    }

    #[test]
    fn a_file_without_frames_is_not_a_recording() {
        let waiting = Record::Status(Status { state: State::Waiting, detail: String::new() });

        assert_eq!(parse(""), Err(ReplayError::Empty));
        assert_eq!(parse(&crate::live::encode(&hello())), Err(ReplayError::Empty));
        assert_eq!(parse(&crate::live::encode(&waiting)), Err(ReplayError::Empty));
    }

    #[test]
    fn frames_are_spaced_as_they_were_recorded() {
        let records = [hello(), frame(2.0), frame(2.25), frame(3.0)];

        // The first frame comes at once, wherever the recording's clock was.
        assert_eq!(delays(&records), [0.0, 0.0, 0.25, 0.75]);
    }

    #[test]
    fn a_hello_restarts_the_clock_and_a_clock_running_backwards_never_waits() {
        let records = [hello(), frame(8.0), frame(9.0), hello(), frame(0.5), frame(1.0), frame(0.25)];

        assert_eq!(delays(&records), [0.0, 0.0, 1.0, 0.0, 0.0, 0.5, 0.0]);
    }

    #[test]
    fn the_first_frame_after_a_reconnect_comes_at_once_even_if_its_clock_is_ahead() {
        // Two recordings glued together: the second one's clock says nothing
        // about how long after the first it was made.
        let records = [hello(), frame(1.0), hello(), frame(60.0), frame(60.5)];

        assert_eq!(delays(&records), [0.0, 0.0, 0.0, 0.0, 0.5]);
    }
}
