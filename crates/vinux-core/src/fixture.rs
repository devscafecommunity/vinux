//! Builds fake machine trees for tests, examples and demos.
//!
//! Enabled by the `fixture` feature (always on in this crate's own tests). A
//! [`Tree`] writes the sysfs, `/dev` and config files a [`Host`] would read on
//! a real machine, so the doctor can be exercised without the hardware.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::Host;
use crate::live::{Device, FORMAT, Frame, Hello, Record, Space};

/// A fake machine rooted at a directory the caller owns.
pub struct Tree {
    root: PathBuf,
}

/// One USB device as it appears under `/sys/bus/usb/devices`.
pub struct UsbFixture<'a> {
    pub sysname: &'a str,
    /// `vid:pid` in hex, as printed by `lsusb`.
    pub id: &'a str,
    pub product: &'a str,
    /// Contents of sysfs `speed`, in Mb/s.
    pub speed: &'a str,
    /// Contents of sysfs `power/control`: `on` or `auto`.
    pub power_control: &'a str,
    pub bus: u16,
    pub dev: u16,
    pub hidraw: &'a [&'a str],
    /// Whether the user may open the device nodes.
    pub accessible: bool,
}

impl Tree {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn at(&self, logical: &str) -> PathBuf {
        self.root.join(logical.trim_start_matches('/'))
    }

    pub fn file(&self, logical: &str, contents: &str) -> &Self {
        let path = self.at(logical);
        fs::create_dir_all(path.parent().expect("file has a parent")).expect("create parent");
        fs::write(path, contents).expect("write fixture file");
        self
    }

    /// A file that is not text, such as a [`shared_library`].
    pub fn bytes(&self, logical: &str, contents: &[u8]) -> &Self {
        let path = self.at(logical);
        fs::create_dir_all(path.parent().expect("file has a parent")).expect("create parent");
        fs::write(path, contents).expect("write fixture file");
        self
    }

    /// A program: a file that may be run.
    pub fn executable(&self, logical: &str, contents: &str) -> &Self {
        self.file(logical, contents);
        fs::set_permissions(self.at(logical), fs::Permissions::from_mode(0o755)).expect("chmod program");
        self
    }

    pub fn symlink(&self, logical: &str, target: &str) -> &Self {
        let path = self.at(logical);
        fs::create_dir_all(path.parent().expect("link has a parent")).expect("create parent");
        std::os::unix::fs::symlink(target, path).expect("create fixture symlink");
        self
    }

    fn node(&self, logical: &str, accessible: bool) -> &Self {
        let mode = if accessible { 0o600 } else { 0o000 };
        self.file(logical, "");
        fs::set_permissions(self.at(logical), fs::Permissions::from_mode(mode)).expect("chmod node");
        self
    }

    pub fn usb(&self, usb: &UsbFixture<'_>) -> &Self {
        let (vid, pid) = usb.id.split_once(':').expect("usb id is vid:pid");
        let sys = format!("/sys/bus/usb/devices/{}", usb.sysname);
        self.file(&format!("{sys}/idVendor"), vid)
            .file(&format!("{sys}/idProduct"), pid)
            .file(&format!("{sys}/product"), usb.product)
            .file(&format!("{sys}/speed"), usb.speed)
            .file(&format!("{sys}/power/control"), usb.power_control)
            .file(&format!("{sys}/busnum"), &usb.bus.to_string())
            .file(&format!("{sys}/devnum"), &usb.dev.to_string())
            .node(&format!("/dev/bus/usb/{:03}/{:03}", usb.bus, usb.dev), usb.accessible);
        for name in usb.hidraw {
            let hid = format!("{sys}/{}:1.0/0003:{vid}:{pid}.0001/hidraw/{name}/dev", usb.sysname);
            self.file(&hid, "243:0").node(&format!("/dev/{name}"), usb.accessible);
        }
        self
    }

    /// Stores an extended attribute the way captured trees carry them.
    pub fn xattr(&self, logical: &str, name: &str, value: &[u8]) -> &Self {
        let path = self.at(&format!("{logical}.xattr.{name}"));
        fs::write(path, value).expect("write fixture xattr");
        self
    }

    /// A host reading this tree with the given environment.
    pub fn host(&self, env: &[(&str, &str)]) -> Host {
        Host::at(&self.root, env.iter().map(|(k, v)| (k.to_string(), v.to_string())))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}
/// Environment of the fixture machines below.
pub const ENV: &[(&str, &str)] = &[
    ("PATH", "/usr/bin"),
    ("HOME", "/home/vr"),
    ("XDG_SESSION_TYPE", "wayland"),
    ("XDG_CURRENT_DESKTOP", "KDE"),
];

/// `security.capability` of a binary with `cap_sys_nice=eip`.
pub const CAP_SYS_NICE_EIP: [u8; 20] =
    [0x01, 0, 0, 0x02, 0, 0, 0x80, 0, 0, 0, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// The four USB devices of an HP VR1000. `tuned` is the state its recipe asks
/// for: awake, accessible, sensors on a USB 3 port.
fn hp_vr1000_usb(tree: &Tree, tuned: bool) {
    let power_control = if tuned { "on" } else { "auto" };
    let sensors_speed = if tuned { "5000" } else { "480" };
    let device = |sysname, id, product, speed, dev, hidraw| UsbFixture {
        sysname,
        id,
        product,
        speed,
        power_control,
        bus: 3,
        dev,
        hidraw,
        accessible: tuned,
    };
    tree.usb(&device("3-4", "04b4:6506", "USB2.0 Hub", "480", 5, &[]))
        .usb(&device("3-4.1", "03f0:0367", "HP Reverb VR Headset VR1000", "480", 6, &["hidraw4"]))
        .usb(&device("4-4", "04b4:6504", "USB3.0 Hub", "5000", 2, &[]))
        .usb(&device("4-4.1", "045e:0659", "HoloLens Sensors", sensors_speed, 3, &["hidraw5"]));
}

/// What every machine shares: an NVIDIA GPU, systemd, default USB autosuspend.
fn base_system(tree: &Tree) {
    tree.file("/usr/bin/systemd-tmpfiles", "")
        .file("/sys/class/drm/card1/device/vendor", "0x10de")
        .symlink("/sys/class/drm/card1/device/driver", "../../../bus/pci/drivers/nvidia")
        .file("/sys/class/drm/card1-HDMI-A-1/status", "connected")
        .file("/sys/module/nvidia/version", "620.85.02")
        .file("/sys/module/usbcore/parameters/autosuspend", "2");
}

/// A shared library as the dynamic linker sees it: what it needs in order to
/// load, and where it asks for that to be looked for.
#[derive(Debug, Clone, Copy, Default)]
pub struct SharedLibrary<'a> {
    /// Sonames, as `DT_NEEDED` entries.
    pub needs: &'a [&'a str],
    /// A `DT_RUNPATH` entry: directories separated by colons.
    pub runpath: Option<&'a str>,
    /// The older `DT_RPATH` entry.
    pub rpath: Option<&'a str>,
}

impl SharedLibrary<'_> {
    /// Where in the file [`shared_library`] puts the first dynamic entry:
    /// after the header and the two segment headers.
    pub const FIRST_ENTRY: usize = 64 + 2 * 56;
    /// The address the first byte of the file is mapped at.
    pub const MAPPED_AT: u64 = 0x40_0000;
}

/// The bytes of a small 64-bit little-endian ELF shared object with nothing
/// in it but what the dynamic linker reads first: one loaded segment, and a
/// dynamic section whose names sit at the end of the file.
pub fn shared_library(library: &SharedLibrary<'_>) -> Vec<u8> {
    const NEEDED: u64 = 1;
    const STRTAB: u64 = 5;
    const STRSZ: u64 = 10;
    const RPATH: u64 = 15;
    const RUNPATH: u64 = 29;

    let mut names = vec![0u8];
    let mut named = |tag: u64, text: &str| {
        let at = names.len() as u64;
        names.extend(text.bytes());
        names.push(0);
        (tag, at)
    };
    let needs: Vec<(u64, u64)> = library.needs.iter().map(|soname| named(NEEDED, soname)).collect();
    let paths: Vec<(u64, u64)> = [(RUNPATH, library.runpath), (RPATH, library.rpath)]
        .into_iter()
        .filter_map(|(tag, path)| Some(named(tag, path?)))
        .collect();

    let dynamic_at = SharedLibrary::FIRST_ENTRY as u64;
    let dynamic_size = (needs.len() + paths.len() + 3) as u64 * 16;
    let names_at = dynamic_at + dynamic_size;
    let size = names_at + names.len() as u64;
    let table = [(STRTAB, SharedLibrary::MAPPED_AT + names_at), (STRSZ, names.len() as u64)];
    let entries = needs.into_iter().chain(table).chain(paths).chain([(0, 0)]);

    let mut file = Vec::new();
    // The header: magic, 64-bit, little-endian, version 1, then padding.
    file.extend(b"\x7fELF\x02\x01\x01");
    file.extend([0u8; 9]);
    // A shared object for x86-64, version 1, no entry point.
    file.extend(3u16.to_le_bytes());
    file.extend(62u16.to_le_bytes());
    file.extend(1u32.to_le_bytes());
    file.extend(0u64.to_le_bytes());
    // Segment headers follow the header; there are no section headers.
    file.extend(64u64.to_le_bytes());
    file.extend(0u64.to_le_bytes());
    file.extend(0u32.to_le_bytes());
    // Sizes: this header, one segment header, how many; one section header, none.
    file.extend([64u16, 56, 2, 64, 0, 0].into_iter().flat_map(u16::to_le_bytes));

    let mut segment = |kind: u32, flags: u32, offset: u64, size: u64, align: u64| {
        file.extend(kind.to_le_bytes());
        file.extend(flags.to_le_bytes());
        let address = SharedLibrary::MAPPED_AT + offset;
        file.extend([offset, address, address, size, size, align].into_iter().flat_map(u64::to_le_bytes));
    };
    // The whole file is loaded, read-only; the dynamic section is inside it.
    segment(1, 4, 0, size, 0x1000);
    segment(2, 6, dynamic_at, dynamic_size, 8);

    file.extend(entries.flat_map(|(tag, value)| [tag, value]).flat_map(u64::to_le_bytes));
    file.extend(names);
    file
}

/// A plugged-in HP VR1000 on a machine set up the way its recipe asks.
pub fn hp_vr1000_ready(tree: &Tree) {
    hp_vr1000_usb(tree, true);
    base_system(tree);
    tree.file("/usr/bin/monado-service", "")
        .xattr("/usr/bin/monado-service", "security.capability", &CAP_SYS_NICE_EIP)
        .file("/usr/lib/libbasalt.so.2", "")
        .file("/usr/lib/libopenxr_monado.so", "")
        .file(
            "/usr/share/openxr/1/openxr_monado.json",
            r#"{"file_format_version": "1.0.0", "runtime": {"name": "Monado", "library_path": "../../../lib/libopenxr_monado.so"}}"#,
        )
        .symlink(
            "/home/vr/.config/openxr/1/active_runtime.json",
            "../../../../../usr/share/openxr/1/openxr_monado.json",
        )
        .file(
            "/home/vr/.config/openvr/openvrpaths.vrpath",
            r#"{"runtime": ["/usr/lib/xrizer"], "version": 1}"#,
        );
}

/// The same headset on a machine where nothing has been set up yet, plugged
/// into a USB 2 port.
pub fn hp_vr1000_fresh(tree: &Tree) {
    hp_vr1000_usb(tree, false);
    base_system(tree);
}

/// The fresh machine once Monado is installed: everything `vinux fix` can do
/// is still to be done.
pub fn hp_vr1000_unconfigured(tree: &Tree) {
    hp_vr1000_fresh(tree);
    tree.file("/usr/bin/monado-service", "");
}

/// The runtime directory of the user on a machine [`fake_runtime`] ran on.
pub const RUNTIME_DIR: (&str, &str) = ("XDG_RUNTIME_DIR", "/run/user/1000");

/// What the stand-in for `monado-service` does when it is started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FakeRuntime {
    /// Says how it was started, opens its socket and runs until told to stop.
    Works,
    /// Complains and gives up before it is ready, as Monado does when a
    /// controller fails to initialise.
    Crashes,
}

const RUNTIME_THAT_WORKS: &str = r#"#!/bin/sh
echo "fake runtime: WMR_SLAM=${WMR_SLAM:-unset}"
socket="$XDG_RUNTIME_DIR/monado_comp_ipc"
trap 'rm -f "$socket"; echo "fake runtime: bye"; exit 0' TERM INT
: > "$socket"
while :; do sleep 0.05; done
"#;

const RUNTIME_THAT_CRASHES: &str = r#"#!/bin/sh
echo "ERROR [wmr] controller did not answer" >&2
exit 1
"#;

/// Replaces `monado-service` on a machine with a shell script, so sessions
/// can be started for real without a runtime or a headset. Use it with
/// [`RUNTIME_DIR`] in the environment.
pub fn fake_runtime(tree: &Tree, behaviour: FakeRuntime) {
    let script = match behaviour {
        FakeRuntime::Works => RUNTIME_THAT_WORKS,
        FakeRuntime::Crashes => RUNTIME_THAT_CRASHES,
    };
    tree.executable("/usr/bin/monado-service", script).file(&format!("{}/.keep", RUNTIME_DIR.1), "");
}

/// A Bluetooth device the stand-in for `bluetoothctl` knows about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FakeController {
    pub name: &'static str,
    pub address: &'static str,
    pub paired: bool,
    pub connected: bool,
    /// Charge in percent, when the device reports it.
    pub battery: Option<u8>,
}

/// The HP VR1000's left motion controller, paired and connected.
pub const WMR_LEFT: FakeController = FakeController {
    name: "Motion controller - Left",
    address: "D8:C4:97:6B:A9:F3",
    paired: true,
    connected: true,
    battery: None,
};

/// The HP VR1000's right motion controller, paired and connected.
pub const WMR_RIGHT: FakeController =
    FakeController { name: "Motion controller - Right", address: "D8:C4:97:6B:AE:C3", ..WMR_LEFT };

/// Where the stand-in for `bluetoothctl` keeps what it knows and what it
/// was asked.
const BLUETOOTH_STATE: &str = "/usr/bin/bluetoothctl.d";

/// Answers `devices` and `info` from its state, and for `--timeout N
/// connect|disconnect <address>` notes the request, then connects or
/// disconnects the device, or prints the `refuse` file and fails.
const FAKE_BLUETOOTHCTL: &str = r#"#!/bin/sh
d="$0.d"
case "$1" in
devices) cat "$d/devices" ;;
info)
    if [ -f "$d/$2" ]; then cat "$d/$2"; else echo "Device $2 not available"; exit 1; fi ;;
--timeout)
    echo "$@" >> "$d/asked"
    if [ -f "$d/refuse" ]; then cat "$d/refuse"; exit 1; fi
    case "$3" in
    connect) from=no; to=yes; said="Connection successful" ;;
    disconnect) from=yes; to=no; said="Successful disconnected" ;;
    esac
    sed "s/Connected: $from/Connected: $to/" "$d/$4" > "$d/$4.tmp" && mv "$d/$4.tmp" "$d/$4"
    echo "$said" ;;
esac
"#;

/// Puts a stand-in for BlueZ's `bluetoothctl` on the machine that knows
/// `devices`, and forgets any request made of it before.
pub fn bluetooth(tree: &Tree, devices: &[FakeController]) {
    let yes_no = |flag: bool| if flag { "yes" } else { "no" };
    let listed: String =
        devices.iter().map(|device| format!("Device {} {}\n", device.address, device.name)).collect();
    tree.executable("/usr/bin/bluetoothctl", FAKE_BLUETOOTHCTL)
        .file(&format!("{BLUETOOTH_STATE}/devices"), &listed);
    for device in devices {
        let battery = device
            .battery
            .map(|percent| format!("\tBattery Percentage: 0x{percent:02x} ({percent})\n"))
            .unwrap_or_default();
        let info = format!(
            "Device {address} (public)\n\tName: {name}\n\tAlias: {name}\n\tPaired: {paired}\n\tConnected: {connected}\n{battery}",
            address = device.address,
            name = device.name,
            paired = yes_no(device.paired),
            connected = yes_no(device.connected),
        );
        tree.file(&format!("{BLUETOOTH_STATE}/{}", device.address), &info);
    }
    for stale in ["asked", "refuse"] {
        let _ = fs::remove_file(tree.at(&format!("{BLUETOOTH_STATE}/{stale}")));
    }
}

/// Makes the stand-in for `bluetoothctl` refuse every connect and
/// disconnect, answering `reply`.
pub fn bluetooth_refuses(tree: &Tree, reply: &str) {
    tree.file(&format!("{BLUETOOTH_STATE}/refuse"), &format!("{reply}\n"));
}

/// What the stand-in for `bluetoothctl` was asked to connect or disconnect,
/// one request a line.
pub fn bluetooth_asked(tree: &Tree) -> String {
    fs::read_to_string(tree.at(&format!("{BLUETOOTH_STATE}/asked"))).unwrap_or_default()
}

/// Seconds the demo session lasts. It ends where it began, so it can loop.
pub const LIVE_SESSION_SECONDS: f64 = 6.0;

/// A recorded session that never happened: someone walks a small circle
/// while swinging both controllers. Twice something goes wrong, the way it
/// does on real hardware: the left controller loses its position for half a
/// second, and the right one is reported 0.6 m away for a moment.
///
/// It is what `vinux live --json` would have written, for trying the live
/// view without a headset.
pub fn live_session() -> Vec<Record> {
    const SAMPLES_A_SECOND: f64 = 30.0;
    let hello = Hello {
        format: FORMAT,
        runtime: "Monado(XRT)".into(),
        runtime_version: "25.1.0".into(),
        space: Space::Stage,
        tracks_position: true,
    };
    let ticks = 0..=(LIVE_SESSION_SECONDS * SAMPLES_A_SECOND) as u32;
    let frames = ticks.map(|tick| Record::Frame(live_frame(f64::from(tick) / SAMPLES_A_SECOND)));
    std::iter::once(Record::Hello(hello)).chain(frames).collect()
}

/// The demo session at one moment.
fn live_frame(time: f64) -> Frame {
    // Once around a circle of 0.6 m, counter-clockwise seen from above,
    // always facing the way of travel: the angle walked is also the yaw.
    let yaw = (time / LIVE_SESSION_SECONDS) as f32 * std::f32::consts::TAU;
    let head = [0.6 * yaw.cos(), 1.65 + 0.02 * (yaw * 6.0).sin(), -0.6 * yaw.sin()];
    // A point given relative to the head, in the room.
    let from_head = |[right, up, back]: [f32; 3]| {
        [
            head[0] + right * yaw.cos() + back * yaw.sin(),
            head[1] + up,
            head[2] - right * yaw.sin() + back * yaw.cos(),
        ]
    };
    // Yaw, then a pitch of `pitch` radians: how a hand holds a controller.
    let facing = |pitch: f32| {
        let ((sin_yaw, cos_yaw), (sin_pitch, cos_pitch)) = ((yaw / 2.0).sin_cos(), (pitch / 2.0).sin_cos());
        [cos_yaw * sin_pitch, sin_yaw * cos_pitch, -sin_yaw * sin_pitch, cos_yaw * cos_pitch]
    };
    let swing = 0.12 * (yaw * 4.0).sin();
    let glitch = if (4.0..4.2).contains(&time) { 0.6 } else { 0.0 };

    let device = |id, name: &str, position, orientation, position_tracked| Device {
        id,
        name: name.to_owned(),
        serial: String::new(),
        position: Some(position),
        orientation: Some(orientation),
        position_tracked,
        orientation_tracked: true,
        velocity: None,
    };
    let devices = vec![
        device(1, "HP Windows Mixed Reality Headset", head, facing(0.0), true),
        device(
            2,
            "WMR Left Controller",
            from_head([-0.22, -0.45, -0.30 - swing]),
            facing(-0.5),
            !(2.0..2.5).contains(&time),
        ),
        device(
            3,
            "WMR Right Controller",
            from_head([0.22 + glitch, -0.45, -0.30 + swing]),
            facing(-0.5),
            true,
        ),
    ];
    Frame { time, devices }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::{Monitor, What, encode, replay};

    fn frames(records: &[Record]) -> Vec<&Frame> {
        records
            .iter()
            .filter_map(|record| match record {
                Record::Frame(frame) => Some(frame),
                Record::Hello(_) | Record::Status(_) => None,
            })
            .collect()
    }

    #[test]
    fn the_demo_session_is_a_recording_vinux_can_play() {
        let session = live_session();
        let text: String = session.iter().map(|record| encode(record) + "\n").collect();

        let played = replay::parse(&text).unwrap();
        assert_eq!(played.len(), session.len());
        let changed = played.iter().zip(&session).position(|(played, written)| played != written);
        assert_eq!(changed, None, "the first record that changed on the way through a file");
        assert!(matches!(&session[0], Record::Hello(hello) if hello.tracks_position));
        let total: f64 = replay::delays(&session).iter().sum();
        assert!((total - LIVE_SESSION_SECONDS).abs() < 0.05, "{total}");
    }

    #[test]
    fn the_demo_session_has_a_headset_and_two_controllers_moving_through_the_room() {
        let session = live_session();
        let frames = frames(&session);
        let names: Vec<&str> = frames[0].devices.iter().map(|device| device.name.as_str()).collect();
        let headset_x = |frame: &Frame| frame.devices[0].position.unwrap()[0];
        let reach = frames
            .iter()
            .map(|frame| headset_x(frame))
            .fold((f32::MAX, f32::MIN), |(low, high), x| (low.min(x), high.max(x)));

        assert_eq!(
            names,
            ["HP Windows Mixed Reality Headset", "WMR Left Controller", "WMR Right Controller"]
        );
        assert!(reach.1 - reach.0 > 1.0, "the headset crosses more than a metre: {reach:?}");
        assert!(frames.iter().all(|frame| frame.devices.iter().all(|device| device.orientation.is_some())));
    }

    #[test]
    fn the_demo_session_ends_where_it_began() {
        let session = live_session();
        let frames = frames(&session);
        let (first, last) = (frames[0], frames[frames.len() - 1]);

        for (start, end) in first.devices.iter().zip(&last.devices) {
            let (from, to) = (start.position.unwrap(), end.position.unwrap());
            let apart = (0..3).map(|axis| (to[axis] - from[axis]).powi(2)).sum::<f32>().sqrt();
            assert!(apart < 0.1, "{} ends {apart} m from where it began", start.name);
        }
    }

    #[test]
    fn the_demo_session_goes_wrong_twice() {
        let mut monitor = Monitor::default();
        let session = live_session();
        let events: Vec<(String, What)> = frames(&session)
            .into_iter()
            .flat_map(|frame| monitor.observe(frame))
            .filter(|event| event.what != What::Appeared)
            .map(|event| (event.device, event.what))
            .collect();

        let kinds: Vec<(&str, std::mem::Discriminant<What>)> =
            events.iter().map(|(device, what)| (device.as_str(), std::mem::discriminant(what))).collect();
        let jumped = std::mem::discriminant(&What::Jumped(0.0));
        assert_eq!(
            kinds,
            [
                ("WMR Left Controller", std::mem::discriminant(&What::PositionLost)),
                ("WMR Left Controller", std::mem::discriminant(&What::PositionRegained)),
                ("WMR Right Controller", jumped),
                ("WMR Right Controller", jumped),
            ]
        );
    }
}
