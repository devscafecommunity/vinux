//! Starting and stopping a VR session: the runtime, started the way the
//! headset's recipe says, and selected as the OpenXR runtime while it runs.
//!
//! `vinux run` owns a session from start to stop and writes what happens as
//! a stream of [`Event`]s. The app reads that stream; nothing else differs
//! between a session started in a terminal and one started in the app.

mod plan;
mod state;
mod stray;

pub use plan::{Blocked, Plan, available_modes, modes, plan};
pub use state::{Previous, State, Stop, begin, clear_stale_socket, end, recover, running, stop};
pub use stray::{GRACE, stop_strays};

use serde::{Deserialize, Serialize};

/// One line of a session's stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Event {
    /// The runtime is being started.
    Starting { headset: String, mode: String, runtime: String },
    /// A line the runtime wrote.
    Log { line: String },
    /// The runtime accepts applications, this long after it was started.
    Ready { seconds: f64 },
    /// The session is over and the machine is as it was.
    Stopped,
    /// The session could not start, or ended by itself.
    Failed { reason: String },
}

/// One event as one line of JSON, without the newline.
pub fn encode(event: &Event) -> String {
    serde_json::to_string(event).expect("an event is plain data")
}

/// Reads one line of a session's stream.
pub fn decode(line: &str) -> Option<Event> {
    serde_json::from_str(line.trim()).ok()
}

impl Event {
    /// The event as a line for a person.
    pub fn describe(&self) -> String {
        match self {
            Self::Starting { headset, mode, runtime } => format!("Starting {runtime} for {headset}, {mode}."),
            Self::Log { line } => format!("  {line}"),
            Self::Ready { seconds } => format!("Ready after {seconds:.1} s."),
            Self::Stopped => "Stopped. The OpenXR runtime selection is as it was before.".to_owned(),
            Self::Failed { reason } => reason.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_survive_the_trip_through_a_line_of_json() {
        let events = [
            Event::Starting {
                headset: "HP VR1000".into(),
                mode: "Rotation only".into(),
                runtime: "Monado".into(),
            },
            Event::Log { line: "WARN [x] \"quoted\"".into() },
            Event::Ready { seconds: 2.25 },
            Event::Stopped,
            Event::Failed { reason: "it fell over".into() },
        ];

        for event in events {
            let line = encode(&event);
            assert!(!line.contains('\n'));
            assert_eq!(decode(&line), Some(event));
        }
        assert_eq!(encode(&Event::Stopped), r#"{"kind":"stopped"}"#);
        assert_eq!(decode("monado says hello"), None);
    }

    #[test]
    fn events_read_as_sentences() {
        let starting = Event::Starting {
            headset: "HP VR1000".into(),
            mode: "Rotation only".into(),
            runtime: "Monado".into(),
        };

        assert_eq!(starting.describe(), "Starting Monado for HP VR1000, Rotation only.");
        assert_eq!(Event::Log { line: "hello".into() }.describe(), "  hello");
        assert_eq!(Event::Ready { seconds: 2.25 }.describe(), "Ready after 2.2 s.");
        assert_eq!(Event::Stopped.describe(), "Stopped. The OpenXR runtime selection is as it was before.");
        assert_eq!(Event::Failed { reason: "it fell over".into() }.describe(), "it fell over");
    }
}
