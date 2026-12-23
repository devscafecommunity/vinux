//! USB devices as the kernel enumerates them in sysfs.

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::Host;

const USB_DEVICES: &str = "/sys/bus/usb/devices";

/// A `vid:pid` pair, written in hex like `lsusb` prints it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct UsbId {
    pub vid: u16,
    pub pid: u16,
}

/// One enumerated USB device.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UsbDevice {
    pub id: UsbId,
    /// Kernel name of the device, e.g. `3-4`.
    pub sysname: String,
    pub product: Option<String>,
    /// Negotiated link speed in Mb/s (1.5 and 12 = USB 1, 480 = USB 2, 5000 = USB 3).
    pub speed_mbps: Option<f32>,
    /// Runtime power policy: `on` keeps the device awake, `auto` lets it suspend.
    pub power_control: Option<String>,
    /// Device nodes a driver opens: the usbfs node plus any hidraw nodes.
    pub nodes: Vec<PathBuf>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("`{0}` is not a USB id; expected four hex digits each, like `03f0:0367`")]
pub struct UsbIdError(String);

impl FromStr for UsbId {
    type Err = UsbIdError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let is_hex4 = |part: &str| part.len() == 4 && part.bytes().all(|b| b.is_ascii_hexdigit());
        let half = |part: &str| is_hex4(part).then(|| u16::from_str_radix(part, 16).ok()).flatten();
        let parsed =
            text.split_once(':').and_then(|(vid, pid)| Some(UsbId { vid: half(vid)?, pid: half(pid)? }));
        parsed.ok_or_else(|| UsbIdError(text.to_owned()))
    }
}

impl TryFrom<String> for UsbId {
    type Error = UsbIdError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<UsbId> for String {
    fn from(id: UsbId) -> Self {
        id.to_string()
    }
}

impl fmt::Display for UsbId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04x}:{:04x}", self.vid, self.pid)
    }
}

/// Every USB device currently enumerated, in sysfs order.
pub fn scan(host: &Host) -> Vec<UsbDevice> {
    host.list(USB_DEVICES).into_iter().filter_map(|sysname| read_device(host, sysname)).collect()
}

fn read_device(host: &Host, sysname: String) -> Option<UsbDevice> {
    let dir = PathBuf::from(USB_DEVICES).join(&sysname);
    let attr = |name: &str| host.read(dir.join(name));
    let hex = |name: &str| u16::from_str_radix(&attr(name)?, 16).ok();
    let id = UsbId { vid: hex("idVendor")?, pid: hex("idProduct")? };

    Some(UsbDevice {
        id,
        product: attr("product"),
        speed_mbps: attr("speed").and_then(|speed| speed.parse().ok()),
        power_control: attr("power/control"),
        nodes: usbfs_node(&attr).into_iter().chain(hidraw_nodes(host, &dir, &sysname)).collect(),
        sysname,
    })
}

/// `/dev/bus/usb/BBB/DDD`, the node libusb opens.
fn usbfs_node(attr: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let number = |name: &str| attr(name)?.parse::<u16>().ok();
    Some(PathBuf::from(format!("/dev/bus/usb/{:03}/{:03}", number("busnum")?, number("devnum")?)))
}

/// hidraw nodes live at `<device>/<interface>/<hid device>/hidraw/hidrawN`.
fn hidraw_nodes(host: &Host, dir: &std::path::Path, sysname: &str) -> Vec<PathBuf> {
    let interface_prefix = format!("{sysname}:");
    let children = |parent: PathBuf| host.list(&parent).into_iter().map(move |name| parent.join(name));
    children(dir.to_path_buf())
        .filter(|interface| {
            interface.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&interface_prefix))
        })
        .flat_map(children)
        .flat_map(|hid_device| host.list(hid_device.join("hidraw")))
        .map(|name| PathBuf::from("/dev").join(name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{Tree, UsbFixture};

    fn headset() -> UsbFixture<'static> {
        UsbFixture {
            sysname: "3-4",
            id: "03f0:0367",
            product: "HP Reverb VR Headset VR1000",
            speed: "480",
            power_control: "auto",
            bus: 3,
            dev: 7,
            hidraw: &["hidraw4"],
            accessible: true,
        }
    }

    #[test]
    fn usb_id_round_trips_through_lsusb_notation() {
        let id: UsbId = "03F0:0367".parse().unwrap();

        assert_eq!(id, UsbId { vid: 0x03f0, pid: 0x0367 });
        assert_eq!(id.to_string(), "03f0:0367");
    }

    #[test]
    fn usb_id_rejects_malformed_text() {
        for bad in ["03f0", "03f0:", "zzzz:0367", "03f0:0367:1", "103f0:0367", "+3f0:0367"] {
            assert!(bad.parse::<UsbId>().is_err(), "{bad} should not parse");
        }
    }

    #[test]
    fn scan_reads_identity_speed_and_power_policy() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        tree.usb(&headset());

        let devices = scan(&tree.host(&[]));

        assert_eq!(devices.len(), 1);
        let dev = &devices[0];
        assert_eq!(dev.id.to_string(), "03f0:0367");
        assert_eq!(dev.sysname, "3-4");
        assert_eq!(dev.product.as_deref(), Some("HP Reverb VR Headset VR1000"));
        assert_eq!(dev.speed_mbps, Some(480.0));
        assert_eq!(dev.power_control.as_deref(), Some("auto"));
    }

    #[test]
    fn scan_collects_usbfs_and_hidraw_nodes() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        tree.usb(&headset());

        let devices = scan(&tree.host(&[]));

        assert_eq!(devices[0].nodes, [PathBuf::from("/dev/bus/usb/003/007"), PathBuf::from("/dev/hidraw4")]);
    }

    #[test]
    fn scan_skips_interfaces_and_entries_without_ids() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        tree.usb(&headset()).file("/sys/bus/usb/devices/9-9/product", "no ids here");

        let names: Vec<String> = scan(&tree.host(&[])).into_iter().map(|d| d.sysname).collect();

        assert_eq!(names, ["3-4"]);
    }

    #[test]
    fn low_speed_links_keep_their_fraction() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        tree.usb(&UsbFixture { speed: "1.5", ..headset() });

        assert_eq!(scan(&tree.host(&[]))[0].speed_mbps, Some(1.5));
    }
}
