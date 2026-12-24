//! Watches an OpenXR runtime from outside.
//!
//! [`Observer`] connects as a second, invisible client: a headless session
//! that draws nothing and takes no input, so the application in the headset
//! keeps the display and the focus. It reads where the runtime says every
//! device is.

mod raw;

use std::time::{Duration, Instant};

use openxr as xr;
use vinux_core::live::{Device, FORMAT, Frame, Hello, Space};

/// Why there is nothing to watch.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// Nothing to connect to yet. Trying again later can work.
    #[error("{0}")]
    NotRunning(String),
    /// The runtime went away while it was being watched.
    #[error("{0}")]
    Lost(String),
    /// This runtime, or this machine, cannot be watched at all.
    #[error("{0}")]
    Unsupported(String),
}

/// How long the runtime gets to make a new session ready.
const READY_WITHIN: Duration = Duration::from_secs(2);

const NOT_RUNNING: &str = "No VR runtime is running. Start a VR session and this picks it up.";
const NO_LOADER: &str = "The OpenXR loader (libopenxr_loader.so.1) is not installed.";
const NO_HEADLESS: &str =
    "This runtime cannot be watched from outside: it has no XR_MND_headless. Monado and WiVRn do.";
const WENT_AWAY: &str = "The runtime went away.";

/// A device and the space that follows it.
struct Watched {
    id: u64,
    name: String,
    serial: String,
    space: Option<xr::Space>,
}

/// A connection to a running runtime.
pub struct Observer {
    instance: xr::Instance,
    /// Kept alive for the spaces; never drawn to.
    _session: xr::Session<xr::Headless>,
    base: xr::Space,
    devices: Vec<Watched>,
    hello: Hello,
    connected: Instant,
    events: xr::EventDataBuffer,
}

/// The runtime's name without the credits some runtimes append to it.
fn short_name(runtime_name: &str) -> &str {
    runtime_name.split(" by ").next().unwrap_or(runtime_name).trim()
}

/// What a located space says about a device.
fn located(device: &Watched, location: &xr::SpaceLocation, velocity: &xr::SpaceVelocity) -> Device {
    use xr::SpaceLocationFlags as Flags;
    let has = |flag| location.location_flags.contains(flag);
    let (position, orientation) = (location.pose.position, location.pose.orientation);
    let linear = velocity.linear_velocity;
    let moving = velocity.velocity_flags.contains(xr::SpaceVelocityFlags::LINEAR_VALID);

    Device {
        position: has(Flags::POSITION_VALID).then_some([position.x, position.y, position.z]),
        orientation: has(Flags::ORIENTATION_VALID).then_some([
            orientation.x,
            orientation.y,
            orientation.z,
            orientation.w,
        ]),
        position_tracked: has(Flags::POSITION_VALID | Flags::POSITION_TRACKED),
        orientation_tracked: has(Flags::ORIENTATION_VALID | Flags::ORIENTATION_TRACKED),
        velocity: moving.then_some([linear.x, linear.y, linear.z]),
        ..unlocated(device)
    }
}

/// A device the runtime has no pose for.
fn unlocated(device: &Watched) -> Device {
    Device {
        id: device.id,
        name: device.name.clone(),
        serial: device.serial.clone(),
        position: None,
        orientation: None,
        position_tracked: false,
        orientation_tracked: false,
        velocity: None,
    }
}

/// Whether a session in this state is on its way out.
fn is_ending(state: xr::SessionState) -> bool {
    use xr::SessionState as State;
    [State::STOPPING, State::LOSS_PENDING, State::EXITING].contains(&state)
}

fn not_running<E>(_: E) -> Error {
    Error::NotRunning(NOT_RUNNING.to_owned())
}

fn lost<E>(_: E) -> Error {
    Error::Lost(WENT_AWAY.to_owned())
}

/// Moves the runtime's local spaces to where the headset is right now, the
/// way SteamVR's or Oculus's own recenter does. Needs `libmonado`, next to
/// whatever runtime is running: see [`vinux_core::live::libmonado`].
pub fn recenter(library: &std::path::Path) -> Result<(), Error> {
    raw::recenter(library).map_err(recenter_error)
}

/// What a `raw::RecenterError` means for this crate's own [`Error`].
fn recenter_error(error: raw::RecenterError) -> Error {
    match error {
        raw::RecenterError::NoLibrary(detail) => {
            Error::Unsupported(format!("Recentring needs libmonado, Monado's own library: {detail}"))
        }
        raw::RecenterError::NotConnected => Error::NotRunning(NOT_RUNNING.to_owned()),
        raw::RecenterError::Unsupported => {
            Error::Unsupported("This runtime has no recentring for the devices it is driving.".to_owned())
        }
        raw::RecenterError::Refused(code) => {
            Error::Lost(format!("The runtime refused to recentre ({code})."))
        }
    }
}

impl Observer {
    /// Connects to the runtime the OpenXR loader finds: the one named by
    /// `XR_RUNTIME_JSON`, or else the selected one.
    pub fn connect() -> Result<Self, Error> {
        let entry = raw::load_entry().map_err(|_| Error::Unsupported(NO_LOADER.to_owned()))?;
        let available = entry.enumerate_extensions().map_err(not_running)?;
        if !(available.mnd_headless && available.khr_convert_timespec_time) {
            return Err(Error::Unsupported(NO_HEADLESS.to_owned()));
        }
        let xdev_extension = format!("{}\0", raw::XDEV_SPACE_EXTENSION).into_bytes();
        let has_xdev_spaces = available.other.contains(&xdev_extension);

        let mut extensions = xr::ExtensionSet::default();
        extensions.mnd_headless = true;
        extensions.khr_convert_timespec_time = true;
        extensions.other.extend(has_xdev_spaces.then_some(xdev_extension));
        let application = xr::ApplicationInfo {
            application_name: "vinux live",
            application_version: 1,
            engine_name: "vinux",
            engine_version: 1,
            api_version: xr::Version::new(1, 0, 0),
        };
        let instance = entry.create_instance(&application, &extensions, &[], &()).map_err(not_running)?;
        let system = instance.system(xr::FormFactor::HEAD_MOUNTED_DISPLAY).map_err(not_running)?;
        let tracking = instance.system_properties(system).map_err(not_running)?.tracking_properties;
        let runtime = instance.properties().map_err(not_running)?;

        let session = raw::create_headless_session(&instance, system).map_err(not_running)?;
        let mut events = xr::EventDataBuffer::new();
        begin(&instance, &session, &mut events)?;

        let spaces = session.enumerate_reference_spaces().map_err(not_running)?;
        let (space, reference) = match spaces.contains(&xr::ReferenceSpaceType::STAGE) {
            true => (Space::Stage, xr::ReferenceSpaceType::STAGE),
            false => (Space::Local, xr::ReferenceSpaceType::LOCAL),
        };
        let base = session.create_reference_space(reference, xr::Posef::IDENTITY).map_err(not_running)?;
        let devices = match has_xdev_spaces {
            true => every_device(&instance, &session)?,
            false => headset_only(&session)?,
        };

        let hello = Hello {
            format: FORMAT,
            runtime: short_name(&runtime.runtime_name).to_owned(),
            runtime_version: runtime.runtime_version.to_string(),
            space,
            tracks_position: tracking.position_tracking,
        };
        Ok(Self { instance, _session: session, base, devices, hello, connected: Instant::now(), events })
    }

    /// What is being watched.
    pub fn hello(&self) -> &Hello {
        &self.hello
    }

    /// Where every device is right now.
    pub fn sample(&mut self) -> Result<Frame, Error> {
        while let Some(event) = self.instance.poll_event(&mut self.events).map_err(lost)? {
            let ending = match event {
                xr::Event::SessionStateChanged(change) => is_ending(change.state()),
                xr::Event::InstanceLossPending(_) => true,
                _ => false,
            };
            if ending {
                return Err(lost(()));
            }
        }

        let now = self.instance.now().map_err(lost)?;
        let locate = |device: &Watched| -> Result<Device, Error> {
            let Some(space) = &device.space else { return Ok(unlocated(device)) };
            let (location, velocity) = space.relate(&self.base, now).map_err(lost)?;
            Ok(located(device, &location, &velocity))
        };
        let devices = self.devices.iter().map(locate).collect::<Result<_, _>>()?;
        Ok(Frame { time: self.connected.elapsed().as_secs_f64(), devices })
    }
}

/// Waits for the runtime to make the session ready, then begins it.
fn begin(
    instance: &xr::Instance,
    session: &xr::Session<xr::Headless>,
    events: &mut xr::EventDataBuffer,
) -> Result<(), Error> {
    let deadline = Instant::now() + READY_WITHIN;
    while Instant::now() < deadline {
        while let Some(event) = instance.poll_event(events).map_err(not_running)? {
            let xr::Event::SessionStateChanged(change) = event else { continue };
            if change.state() == xr::SessionState::READY {
                session.begin(xr::ViewConfigurationType::PRIMARY_STEREO).map_err(not_running)?;
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err(not_running(()))
}

/// Every device the runtime drives, through `XR_MNDX_xdev_space`.
fn every_device(instance: &xr::Instance, session: &xr::Session<xr::Headless>) -> Result<Vec<Watched>, Error> {
    let devices = raw::xdevs(instance, session).map_err(not_running)?;
    let watched = |device: raw::XDev| Watched {
        id: device.id,
        name: device.name,
        serial: device.serial,
        space: device.space,
    };
    Ok(devices.into_iter().map(watched).collect())
}

/// What any OpenXR runtime can tell: where the headset is.
fn headset_only(session: &xr::Session<xr::Headless>) -> Result<Vec<Watched>, Error> {
    let view = session
        .create_reference_space(xr::ReferenceSpaceType::VIEW, xr::Posef::IDENTITY)
        .map_err(not_running)?;
    Ok(vec![Watched { id: 0, name: "Headset".to_owned(), serial: String::new(), space: Some(view) }])
}

#[cfg(test)]
mod tests {
    use super::*;
    use xr::{SpaceLocationFlags as L, SpaceVelocityFlags as V};

    fn controller() -> Watched {
        Watched { id: 7, name: "Left controller".into(), serial: "A85C".into(), space: None }
    }

    #[test]
    fn each_recenter_error_becomes_its_own_kind_of_the_crates_error() {
        assert!(matches!(recenter_error(raw::RecenterError::NoLibrary("x".into())), Error::Unsupported(_)));
        assert_eq!(
            recenter_error(raw::RecenterError::NotConnected),
            Error::NotRunning(NOT_RUNNING.to_owned())
        );
        assert!(matches!(recenter_error(raw::RecenterError::Unsupported), Error::Unsupported(_)));
        let refused = recenter_error(raw::RecenterError::Refused(-7));
        assert!(matches!(&refused, Error::Lost(message) if message.contains("-7")), "{refused:?}");
    }

    fn pose() -> xr::Posef {
        xr::Posef {
            orientation: xr::Quaternionf { x: 0.1, y: 0.2, z: 0.3, w: 0.9 },
            position: xr::Vector3f { x: 1.0, y: 1.5, z: -2.0 },
        }
    }

    fn still() -> xr::SpaceVelocity {
        xr::SpaceVelocity {
            velocity_flags: V::EMPTY,
            linear_velocity: xr::Vector3f::default(),
            angular_velocity: xr::Vector3f::default(),
        }
    }

    fn at(flags: L) -> Device {
        located(&controller(), &xr::SpaceLocation { location_flags: flags, pose: pose() }, &still())
    }

    #[test]
    fn a_fully_tracked_pose_is_passed_on_with_the_device_it_belongs_to() {
        let device =
            at(L::POSITION_VALID | L::POSITION_TRACKED | L::ORIENTATION_VALID | L::ORIENTATION_TRACKED);

        assert_eq!(
            device,
            Device {
                id: 7,
                name: "Left controller".into(),
                serial: "A85C".into(),
                position: Some([1.0, 1.5, -2.0]),
                orientation: Some([0.1, 0.2, 0.3, 0.9]),
                position_tracked: true,
                orientation_tracked: true,
                velocity: None,
            }
        );
    }

    #[test]
    fn what_the_runtime_marks_invalid_is_left_out() {
        let rotation_only = at(L::ORIENTATION_VALID | L::ORIENTATION_TRACKED);
        let nothing = at(L::EMPTY);

        assert_eq!((rotation_only.position, rotation_only.orientation), (None, Some([0.1, 0.2, 0.3, 0.9])));
        assert_eq!((nothing.position, nothing.orientation), (None, None));
    }

    #[test]
    fn valid_but_not_tracked_is_kept_and_marked() {
        let held = at(L::POSITION_VALID | L::ORIENTATION_VALID);

        assert_eq!(held.position, Some([1.0, 1.5, -2.0]));
        assert!(!held.position_tracked && !held.orientation_tracked);
    }

    #[test]
    fn tracked_without_valid_does_not_count() {
        let confused = at(L::POSITION_TRACKED | L::ORIENTATION_TRACKED);

        assert!(!confused.position_tracked && !confused.orientation_tracked);
    }

    #[test]
    fn velocity_is_passed_on_only_when_the_runtime_vouches_for_it() {
        let moving = |flags| xr::SpaceVelocity {
            velocity_flags: flags,
            linear_velocity: xr::Vector3f { x: 0.5, y: 0.0, z: -1.0 },
            angular_velocity: xr::Vector3f::default(),
        };
        let location = xr::SpaceLocation { location_flags: L::POSITION_VALID, pose: pose() };

        let known = located(&controller(), &location, &moving(V::LINEAR_VALID));
        let unknown = located(&controller(), &location, &moving(V::ANGULAR_VALID));

        assert_eq!(known.velocity, Some([0.5, 0.0, -1.0]));
        assert_eq!(unknown.velocity, None);
    }

    #[test]
    fn a_device_without_a_space_is_listed_without_a_pose() {
        let device = unlocated(&controller());

        assert_eq!((device.id, device.name.as_str()), (7, "Left controller"));
        assert_eq!((device.position, device.orientation, device.velocity), (None, None, None));
        assert!(!device.position_tracked && !device.orientation_tracked);
    }

    #[test]
    fn runtime_names_lose_their_credits() {
        assert_eq!(short_name("Monado(XRT) by Collabora et al 'v25.1.0-891-gec188bb13'"), "Monado(XRT)");
        assert_eq!(short_name("SteamVR/OpenXR"), "SteamVR/OpenXR");
    }

    #[test]
    fn a_session_that_is_stopping_or_lost_is_ending() {
        use xr::SessionState as S;

        for state in [S::STOPPING, S::LOSS_PENDING, S::EXITING] {
            assert!(is_ending(state), "{state:?}");
        }
        for state in [S::IDLE, S::READY, S::SYNCHRONIZED, S::VISIBLE, S::FOCUSED] {
            assert!(!is_ending(state), "{state:?}");
        }
    }
}
