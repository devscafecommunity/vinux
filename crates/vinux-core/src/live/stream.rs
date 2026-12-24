//! The live stream on the wire: JSON Lines, one [`Record`] per line.

use super::Record;

/// Version of the stream format this vinux writes.
pub const FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("not a live stream record: {0}")]
pub struct DecodeError(String);

/// One record as one line, without the newline.
pub fn encode(record: &Record) -> String {
    serde_json::to_string(record).expect("a record is plain data")
}

/// Reads one line of a stream.
pub fn decode(line: &str) -> Result<Record, DecodeError> {
    serde_json::from_str(line.trim()).map_err(|error| DecodeError(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::{Device, Frame, Hello, Space, State, Status};

    fn headset() -> Device {
        Device {
            id: 1,
            name: "HP Reverb VR Headset VR1000".into(),
            serial: "WMR HMD".into(),
            position: Some([0.0, 1.5, -0.25]),
            orientation: Some([0.0, 0.0, 0.0, 1.0]),
            position_tracked: false,
            orientation_tracked: true,
            velocity: None,
        }
    }

    #[test]
    fn a_frame_is_one_line_of_json_that_names_its_kind() {
        let frame = Record::Frame(Frame { time: 0.5, devices: vec![headset()] });

        assert_eq!(
            encode(&frame),
            r#"{"kind":"frame","time":0.5,"devices":[{"id":1,"name":"HP Reverb VR Headset VR1000","serial":"WMR HMD","position":[0.0,1.5,-0.25],"orientation":[0.0,0.0,0.0,1.0],"position_tracked":false,"orientation_tracked":true,"velocity":null}]}"#
        );
    }

    #[test]
    fn every_kind_of_record_survives_the_round_trip() {
        let records = [
            Record::Hello(Hello {
                format: FORMAT,
                runtime: "Monado".into(),
                runtime_version: "25.1.0".into(),
                space: Space::Stage,
                tracks_position: true,
            }),
            Record::Frame(Frame { time: 12.25, devices: vec![headset()] }),
            Record::Frame(Frame { time: 12.5, devices: Vec::new() }),
            Record::Status(Status { state: State::Waiting, detail: "No OpenXR runtime is running.".into() }),
        ];

        for record in records {
            assert_eq!(decode(&encode(&record)), Ok(record));
        }
    }

    #[test]
    fn reads_a_stream_written_by_hand() {
        let hello = r#"{"kind":"hello","format":1,"runtime":"Monado","runtime_version":"25.1.0","space":"local","tracks_position":false}"#;
        let status = r#" {"kind":"status","state":"unsupported","detail":"x"} "#;

        let Ok(Record::Hello(hello)) = decode(hello) else { panic!("a hello") };
        assert_eq!(hello.space, Space::Local);
        assert_eq!(
            decode(status),
            Ok(Record::Status(Status { state: State::Unsupported, detail: "x".into() }))
        );
    }

    #[test]
    fn anything_else_is_refused_with_the_reason() {
        let error = decode(r#"{"kind":"selfie"}"#).unwrap_err();

        assert!(
            error.to_string().starts_with("not a live stream record: unknown variant `selfie`"),
            "{error}"
        );
        assert!(decode("").is_err());
        assert!(decode("12:00 monado started").is_err());
    }
}
