//! The headset's motion controllers, seen and switched through the PC's
//! Bluetooth.
//!
//! A recipe names each controller by the Bluetooth name it announces. BlueZ
//! knows which of those are paired and connected, and connects or
//! disconnects them for the user who is logged in, through its own
//! command-line client, `bluetoothctl`. That needs no administrator rights
//! and changes nothing `fix` would have to journal: it is what the desktop's
//! Bluetooth settings do. Pairing a controller for the first time needs the
//! controller's own pairing button, so it stays in those settings.

use std::path::Path;

use crate::recipe::{Controller, Hand};
use crate::{Catalog, Host, doctor};

/// BlueZ's command-line client.
pub const BLUETOOTHCTL: &str = "bluetoothctl";

/// How long a connection attempt may take, in seconds. A controller that is
/// switched off never answers, and `bluetoothctl` would wait for good.
pub const CONNECT_TIMEOUT_S: u32 = 15;

/// How a controller stands with the PC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    /// The PC does not know it: it has to be paired first.
    NotPaired,
    /// Paired, but not connected right now: switched off, asleep or away.
    Paired,
    Connected,
}

/// What each link means, for people.
const LINKS: &[(Link, &str)] = &[
    (Link::NotPaired, "not paired with this PC"),
    (Link::Paired, "paired, not connected"),
    (Link::Connected, "connected"),
];

impl Link {
    /// `paired, not connected`.
    pub fn describe(self) -> &'static str {
        LINKS.iter().find(|(link, _)| *link == self).map(|(_, words)| *words).expect("every link is in LINKS")
    }
}

/// One of the headset's controllers, as the PC's Bluetooth sees it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub hand: Hand,
    /// The name it announces over Bluetooth.
    pub name: String,
    /// Its Bluetooth address, once the PC knows it.
    pub address: Option<String>,
    pub link: Link,
    /// Charge left, in percent, when the controller reports it.
    pub battery: Option<u8>,
}

/// What the user can ask of a controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    Connect,
    Disconnect,
}

/// Every request: its id on the command line (also `bluetoothctl`'s own
/// command), the link it needs to start from, and what it says when done.
const WANTS: &[(Want, &str, Link, &str)] = &[
    (Want::Connect, "connect", Link::Paired, "connected"),
    (Want::Disconnect, "disconnect", Link::Connected, "disconnected"),
];

impl Want {
    fn entry(self) -> (Want, &'static str, Link, &'static str) {
        *WANTS.iter().find(|(want, ..)| *want == self).expect("every request is in WANTS")
    }

    /// `connect`, as the command line and `bluetoothctl` write it.
    pub fn id(self) -> &'static str {
        self.entry().1
    }

    /// `connected`: what the controller is once it is done.
    pub fn done(self) -> &'static str {
        self.entry().3
    }

    pub fn from_id(id: &str) -> Option<Self> {
        WANTS.iter().find(|(_, known, ..)| *known == id).map(|(want, ..)| *want)
    }
}

impl Seen {
    /// Whether `want` makes sense from where the controller is now.
    pub fn can(&self, want: Want) -> bool {
        self.address.is_some() && self.link == want.entry().2
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("bluetoothctl is not installed, so vinux cannot see the controllers (it comes with BlueZ)")]
    NoBluetoothctl,
    #[error("the {} controller is not paired with this PC: pair it in the desktop's Bluetooth settings", .0.name().to_lowercase())]
    NotPaired(Hand),
    #[error("the {} controller is already {}", hand.name().to_lowercase(), want.done())]
    Already { hand: Hand, want: Want },
    #[error("bluetoothctl {command} failed: {why}")]
    Failed { command: String, why: String },
}

/// What one `bluetoothctl info` says about a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Info {
    pub paired: bool,
    pub connected: bool,
    pub battery: Option<u8>,
}

/// The `(address, name)` of every device in `bluetoothctl devices`.
pub fn parse_devices(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| line.strip_prefix("Device ")?.split_once(' '))
        .filter(|(address, _)| is_address(address))
        .map(|(address, name)| (address.to_owned(), name.to_owned()))
        .collect()
}

/// One `Field: value` line of `bluetoothctl info`, and what it says.
type InfoField = (&'static str, fn(&mut Info, &str));

/// The fields of `bluetoothctl info` that matter, and where each goes.
const INFO_FIELDS: &[InfoField] = &[
    ("Paired", |info, value| info.paired = value == "yes"),
    ("Connected", |info, value| info.connected = value == "yes"),
    // `0x55 (85)`: the percentage is the part in brackets.
    ("Battery Percentage", |info, value| {
        info.battery = value.split_once('(').and_then(|(_, rest)| rest.strip_suffix(')')?.parse().ok());
    }),
];

/// Reads `bluetoothctl info <address>`.
pub fn parse_info(text: &str) -> Info {
    let mut info = Info::default();
    for line in text.lines().filter_map(|line| line.strip_prefix('\t')) {
        let Some((field, value)) = line.split_once(": ") else { continue };
        if let Some((_, apply)) = INFO_FIELDS.iter().find(|(known, _)| *known == field) {
            apply(&mut info, value.trim());
        }
    }
    info
}

/// Whether `text` is a Bluetooth address, `D8:C4:97:6B:AE:C3`, and nothing
/// else: it goes on `bluetoothctl`'s command line.
pub fn is_address(text: &str) -> bool {
    let parts: Vec<&str> = text.split(':').collect();
    parts.len() == 6
        && parts.iter().all(|part| part.len() == 2 && part.chars().all(|c| c.is_ascii_hexdigit()))
}

/// The name of the headset that is plugged in and the controllers its recipe
/// lists, or `None` when no known headset is plugged in.
pub fn declared(host: &Host) -> Option<(String, Vec<Controller>)> {
    let catalog = Catalog::load(host);
    let report = doctor::run_with(host, &catalog);
    let headset = report.headsets.first()?;
    let controllers = catalog.get(&headset.id).map_or_else(Vec::new, |recipe| recipe.controllers.clone());
    Some((headset.name.clone(), controllers))
}

/// How each of `controllers` stands with the PC now.
pub fn look(host: &Host, controllers: &[Controller]) -> Result<Vec<Seen>, Error> {
    if controllers.is_empty() {
        return Ok(Vec::new());
    }
    let program = program(host)?;
    let devices = parse_devices(&text(&run(host, &program, &["devices"])?));
    let seen = |controller: &Controller| -> Result<Seen, Error> {
        let address =
            devices.iter().find(|(_, name)| *name == controller.bluetooth_name).map(|(a, _)| a.clone());
        let info = match &address {
            Some(address) => parse_info(&text(&run(host, &program, &["info", address])?)),
            None => Info::default(),
        };
        let link = match (info.paired, info.connected) {
            (false, _) => Link::NotPaired,
            (true, false) => Link::Paired,
            (true, true) => Link::Connected,
        };
        Ok(Seen {
            hand: controller.hand,
            name: controller.bluetooth_name.clone(),
            address,
            link,
            battery: info.battery,
        })
    };
    controllers.iter().map(seen).collect()
}

/// Connects or disconnects one controller, and waits until it is done.
pub fn change(host: &Host, seen: &Seen, want: Want) -> Result<(), Error> {
    let address = seen.address.as_deref().filter(|address| is_address(address));
    let Some(address) = address.filter(|_| seen.link != Link::NotPaired) else {
        return Err(Error::NotPaired(seen.hand));
    };
    if !seen.can(want) {
        return Err(Error::Already { hand: seen.hand, want });
    }
    let program = program(host)?;
    let timeout = CONNECT_TIMEOUT_S.to_string();
    let output = run(host, &program, &["--timeout", &timeout, want.id(), address])?;
    let said = text(&output);
    let failure = said.lines().find(|line| line.starts_with("Failed"));
    match (output.status.success(), failure) {
        (true, None) => Ok(()),
        (_, Some(line)) => Err(Error::Failed { command: want.id().to_owned(), why: line.to_owned() }),
        (false, None) => Err(Error::Failed { command: want.id().to_owned(), why: output.status.to_string() }),
    }
}

fn program(host: &Host) -> Result<std::path::PathBuf, Error> {
    host.which(BLUETOOTHCTL).ok_or(Error::NoBluetoothctl)
}

fn run(host: &Host, program: &Path, args: &[&str]) -> Result<std::process::Output, Error> {
    host.output(program, args)
        .map_err(|error| Error::Failed { command: args.join(" "), why: error.to_string() })
}

fn text(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{self, ENV, FakeController, Tree};

    const LEFT: Controller = Controller { hand: Hand::Left, bluetooth_name: String::new() };

    fn wmr() -> Vec<Controller> {
        vec![
            Controller { bluetooth_name: "Motion controller - Left".into(), ..LEFT },
            Controller { hand: Hand::Right, bluetooth_name: "Motion controller - Right".into() },
        ]
    }

    const DEVICES: &str = "Device E3:48:D7:DA:C3:65 keyboard\n\
                           Device D8:C4:97:6B:AE:C3 Motion controller - Right\n\
                           Device D8:C4:97:6B:A9:F3 Motion controller - Left\n";

    const INFO: &str = "Device D8:C4:97:6B:AE:C3 (public)\n\
                        \tName: Motion controller - Right\n\
                        \tAlias: Motion controller - Right\n\
                        \tPaired: yes\n\
                        \tBonded: yes\n\
                        \tTrusted: yes\n\
                        \tConnected: yes\n\
                        \tBattery Percentage: 0x55 (85)\n";

    #[test]
    fn devices_are_read_by_address_and_name() {
        let devices =
            parse_devices(&format!("{DEVICES}Device not-an-address Fake\nController 00:1A:7D:DA:71:13 pc\n"));

        assert_eq!(
            devices,
            [
                ("E3:48:D7:DA:C3:65".to_owned(), "keyboard".to_owned()),
                ("D8:C4:97:6B:AE:C3".to_owned(), "Motion controller - Right".to_owned()),
                ("D8:C4:97:6B:A9:F3".to_owned(), "Motion controller - Left".to_owned()),
            ]
        );
    }

    #[test]
    fn info_says_whether_it_is_paired_and_connected_and_its_charge() {
        assert_eq!(parse_info(INFO), Info { paired: true, connected: true, battery: Some(85) });
        let away =
            INFO.replace("Connected: yes", "Connected: no").replace("\tBattery Percentage: 0x55 (85)\n", "");
        assert_eq!(parse_info(&away), Info { paired: true, connected: false, battery: None });
        assert_eq!(parse_info("Device 00:11:22:33:44:55 not available\n"), Info::default());
        // The device's name does not count as a field.
        assert!(!parse_info("\tName: Paired: yes\n").paired);
        // Only a plain yes is a yes.
        assert_eq!(parse_info("\tPaired: unknown\n\tConnected: maybe\n"), Info::default());
    }

    #[test]
    fn only_a_real_address_is_one() {
        assert!(is_address("D8:C4:97:6B:AE:C3"));
        assert!(is_address("d8:c4:97:6b:ae:c3"));
        for not in [
            "",
            "D8:C4:97:6B:AE",
            "D8:C4:97:6B:AE:C3:00",
            "D8-C4-97-6B-AE-C3",
            "D8:C4:97:6B:AE:CG",
            "--help:00:00:00",
            "D8:C4:97:6B:AE:C30",
            "D:C4:97:6B:AE:C3",
        ] {
            assert!(!is_address(not), "{not}");
        }
    }

    #[test]
    fn each_controller_is_seen_as_paired_connected_or_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        fixture::bluetooth(
            &tree,
            &[
                FakeController { battery: Some(40), ..fixture::WMR_RIGHT },
                FakeController { connected: false, ..fixture::WMR_LEFT },
            ],
        );

        let seen = look(&tree.host(ENV), &wmr()).unwrap();

        assert_eq!(
            seen,
            [
                Seen {
                    hand: Hand::Left,
                    name: "Motion controller - Left".into(),
                    address: Some(fixture::WMR_LEFT.address.into()),
                    link: Link::Paired,
                    battery: None,
                },
                Seen {
                    hand: Hand::Right,
                    name: "Motion controller - Right".into(),
                    address: Some(fixture::WMR_RIGHT.address.into()),
                    link: Link::Connected,
                    battery: Some(40),
                },
            ]
        );
    }

    #[test]
    fn a_controller_the_pc_does_not_know_is_not_paired() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        fixture::bluetooth(
            &tree,
            &[fixture::WMR_RIGHT, FakeController { paired: false, ..fixture::WMR_LEFT }],
        );

        let seen = look(&tree.host(ENV), &wmr()).unwrap();

        assert_eq!(
            (seen[0].link, seen[0].address.as_deref()),
            (Link::NotPaired, Some(fixture::WMR_LEFT.address))
        );
        assert_eq!(seen[1].link, Link::Connected);

        fixture::bluetooth(&tree, &[fixture::WMR_RIGHT]);
        let missing = look(&tree.host(ENV), &wmr()).unwrap();
        assert_eq!((missing[0].link, missing[0].address.as_deref()), (Link::NotPaired, None));
    }

    #[test]
    fn without_bluetoothctl_the_controllers_cannot_be_seen() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());

        let error = look(&tree.host(ENV), &wmr()).unwrap_err();

        assert!(matches!(error, Error::NoBluetoothctl), "{error}");
        assert!(look(&tree.host(ENV), &[]).unwrap().is_empty(), "no controllers, nothing to ask");
    }

    #[test]
    fn connecting_asks_bluetooth_for_that_controller_with_a_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        fixture::bluetooth(
            &tree,
            &[fixture::WMR_RIGHT, FakeController { connected: false, ..fixture::WMR_LEFT }],
        );
        let host = tree.host(ENV);
        let left = look(&host, &wmr()).unwrap().remove(0);

        change(&host, &left, Want::Connect).unwrap();

        assert_eq!(
            fixture::bluetooth_asked(&tree),
            format!("--timeout {CONNECT_TIMEOUT_S} connect {}\n", fixture::WMR_LEFT.address)
        );
        assert_eq!(look(&host, &wmr()).unwrap()[0].link, Link::Connected);
    }

    #[test]
    fn disconnecting_asks_for_that_controller() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        fixture::bluetooth(&tree, &[fixture::WMR_LEFT, fixture::WMR_RIGHT]);
        let host = tree.host(ENV);
        let right = look(&host, &wmr()).unwrap().remove(1);

        change(&host, &right, Want::Disconnect).unwrap();

        assert_eq!(
            fixture::bluetooth_asked(&tree),
            format!("--timeout {CONNECT_TIMEOUT_S} disconnect {}\n", fixture::WMR_RIGHT.address)
        );
        assert_eq!(look(&host, &wmr()).unwrap()[1].link, Link::Paired);
    }

    #[test]
    fn a_request_that_cannot_be_carried_out_is_refused_before_bluetooth_is_asked() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        fixture::bluetooth(
            &tree,
            &[fixture::WMR_RIGHT, FakeController { paired: false, ..fixture::WMR_LEFT }],
        );
        let host = tree.host(ENV);
        let seen = look(&host, &wmr()).unwrap();

        let unpaired = change(&host, &seen[0], Want::Connect).unwrap_err();
        let already = change(&host, &seen[1], Want::Connect).unwrap_err();

        assert_eq!(
            unpaired.to_string(),
            "the left controller is not paired with this PC: pair it in the desktop's Bluetooth settings"
        );
        assert_eq!(already.to_string(), "the right controller is already connected");
        assert_eq!(fixture::bluetooth_asked(&tree), "");
    }

    #[test]
    fn an_address_that_is_not_one_never_reaches_the_command_line() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        fixture::bluetooth(&tree, &[]);
        let forged = Seen {
            hand: Hand::Left,
            name: "x".into(),
            address: Some("--help".into()),
            link: Link::Paired,
            battery: None,
        };

        let error = change(&tree.host(ENV), &forged, Want::Connect).unwrap_err();

        assert!(matches!(error, Error::NotPaired(Hand::Left)), "{error}");
        assert_eq!(fixture::bluetooth_asked(&tree), "");
    }

    #[test]
    fn a_connection_that_fails_says_what_bluetooth_answered() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        fixture::bluetooth(&tree, &[FakeController { connected: false, ..fixture::WMR_LEFT }]);
        fixture::bluetooth_refuses(
            &tree,
            "Failed to connect: org.bluez.Error.Failed br-connection-page-timeout",
        );
        let host = tree.host(ENV);
        let left = look(&host, &wmr()[..1]).unwrap().remove(0);

        let error = change(&host, &left, Want::Connect).unwrap_err();

        assert_eq!(
            error.to_string(),
            "bluetoothctl connect failed: Failed to connect: org.bluez.Error.Failed br-connection-page-timeout"
        );
    }

    #[test]
    fn a_request_that_fails_without_saying_why_reports_how_it_ended() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        fixture::bluetooth(&tree, &[FakeController { connected: false, ..fixture::WMR_LEFT }]);
        fixture::bluetooth_refuses(&tree, "Attempting to connect to D8:C4:97:6B:A9:F3");
        let host = tree.host(ENV);
        let left = look(&host, &wmr()[..1]).unwrap().remove(0);

        let error = change(&host, &left, Want::Connect).unwrap_err();

        assert_eq!(error.to_string(), "bluetoothctl connect failed: exit status: 1");
    }

    #[test]
    fn the_plugged_in_headset_says_which_controllers_it_has() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        assert_eq!(declared(&tree.host(ENV)), None, "no headset, no controllers");

        fixture::hp_vr1000_ready(&tree);
        let (headset, controllers) = declared(&tree.host(ENV)).unwrap();

        assert_eq!(headset, "HP Windows Mixed Reality Headset (VR1000)");
        assert_eq!(controllers, wmr());
    }

    #[test]
    fn a_controller_without_an_address_can_be_asked_nothing() {
        let paired = Seen {
            hand: Hand::Left,
            name: "x".into(),
            address: Some(fixture::WMR_LEFT.address.into()),
            link: Link::Paired,
            battery: None,
        };
        assert!(paired.can(Want::Connect));
        assert!(!paired.can(Want::Disconnect));
        assert!(!Seen { address: None, ..paired }.can(Want::Connect));
    }

    #[test]
    fn each_link_says_what_it_means() {
        assert_eq!(Link::NotPaired.describe(), "not paired with this PC");
        assert_eq!(Link::Paired.describe(), "paired, not connected");
        assert_eq!(Link::Connected.describe(), "connected");
    }

    #[test]
    fn requests_have_ids_and_say_what_they_did() {
        assert_eq!((Want::Connect.id(), Want::Connect.done()), ("connect", "connected"));
        assert_eq!((Want::Disconnect.id(), Want::Disconnect.done()), ("disconnect", "disconnected"));
        assert_eq!(Want::from_id("disconnect"), Some(Want::Disconnect));
        assert_eq!(Want::from_id("pair"), None);
    }
}
