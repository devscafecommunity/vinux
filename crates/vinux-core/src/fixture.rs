//! Builds fake machine trees for tests, examples and demos.
//!
//! Enabled by the `fixture` feature (always on in this crate's own tests). A
//! [`Tree`] writes the sysfs, `/dev` and config files a [`Host`] would read on
//! a real machine, so the doctor can be exercised without the hardware.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::Host;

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
const CAP_SYS_NICE_EIP: [u8; 20] = [0x01, 0, 0, 0x02, 0, 0, 0x80, 0, 0, 0, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0];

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
