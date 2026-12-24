//! Watching the runtime while it runs: where it thinks every device is.
//!
//! `vinux live` samples the runtime and writes a stream of [`Record`]s. The
//! app's live view, a recording on disk and the terminal output are all that
//! same stream, read by different consumers.

mod angles;
mod monitor;
pub mod replay;
mod stream;
mod text;
mod watch;

pub use angles::yaw_pitch_roll;
pub use monitor::{Event, Monitor, What};
pub use stream::{DecodeError, FORMAT, decode, encode};
pub use text::{Printer, signed};
pub use watch::{CHOSEN_ENV, Choice, RUNTIME_ENV, choose, libmonado, manifest, missing_environment};

use serde::{Deserialize, Serialize};

/// One line of a live stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Record {
    /// Opens a stream, and opens it again after every reconnect.
    Hello(Hello),
    /// Where every device was at one moment.
    Frame(Frame),
    /// Why there are no frames right now.
    Status(Status),
}

/// What is being watched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    /// Version of the stream format, [`FORMAT`] when written by this vinux.
    pub format: u32,
    pub runtime: String,
    pub runtime_version: String,
    /// The reference space positions are given in.
    pub space: Space,
    /// Whether the runtime follows the headset through the room. When it
    /// does not, positions are a fixed guess and only rotation is real.
    pub tracks_position: bool,
}

/// The origin positions are measured from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Space {
    /// Origin on the floor, in the middle of the play area.
    Stage,
    /// Origin where the headset was when the runtime started.
    Local,
}

impl Space {
    /// The origin in words, to finish "metres from ...".
    pub const fn origin(self) -> &'static str {
        match self {
            Self::Stage => "the middle of the floor",
            Self::Local => "where the headset started",
        }
    }
}

/// What a user has to know when [`Hello::tracks_position`] is false.
pub const ROTATION_ONLY: &str =
    "The runtime tracks rotation only: positions are a fixed guess, not where things are.";

/// One sample of every device, taken at the same moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    /// Seconds since the stream connected to the runtime.
    pub time: f64,
    pub devices: Vec<Device>,
}

/// Where the runtime says a device is. Right-handed, metres, +Y up and -Z
/// forward, as in OpenXR.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    /// The runtime's id for the device; stable while the stream is connected.
    pub id: u64,
    pub name: String,
    pub serial: String,
    /// `None` when the runtime has no position at all for the device.
    pub position: Option<[f32; 3]>,
    /// Unit quaternion, `[x, y, z, w]`.
    pub orientation: Option<[f32; 4]>,
    /// Whether the position is measured right now, rather than held or guessed.
    pub position_tracked: bool,
    pub orientation_tracked: bool,
    /// Metres per second, when the runtime reports it.
    pub velocity: Option<[f32; 3]>,
}

/// The stream is connected to nothing, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub state: State,
    /// A sentence for the user.
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// No runtime to watch yet. The stream keeps trying.
    Waiting,
    /// The runtime cannot be watched. The stream ends.
    Unsupported,
}
