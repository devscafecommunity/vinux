//! `vinux controllers` end to end, on a fake machine with an HP VR1000
//! plugged in and a shell script standing in for BlueZ's `bluetoothctl`.

use std::path::Path;
use std::process::{Command, Output, Stdio};

use vinux_core::fixture::{self, ENV, FakeController, Tree};

/// A machine with an HP VR1000 (or none) and Bluetooth that knows `devices`.
fn machine(headset: bool, devices: &[FakeController]) -> (tempfile::TempDir, Tree) {
    let dir = tempfile::tempdir().unwrap();
    let tree = Tree::new(dir.path());
    if headset {
        fixture::hp_vr1000_ready(&tree);
    }
    fixture::bluetooth(&tree, devices);
    (dir, tree)
}

fn vinux(machine: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_vinux"))
        .args(args)
        .env_clear()
        .envs(ENV.iter().copied())
        .env("VINUX_SYSROOT", machine)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[test]
fn lists_each_controller_and_how_it_stands() {
    let (dir, _tree) = machine(
        true,
        &[
            FakeController { battery: Some(85), ..fixture::WMR_RIGHT },
            FakeController { connected: false, ..fixture::WMR_LEFT },
        ],
    );

    let out = vinux(dir.path(), &["controllers"]);

    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "Controllers of the HP Windows Mixed Reality Headset (VR1000):\n\n  \
         left   paired, not connected\n  \
         right  connected, battery 85%\n\n\
         Connect one with `vinux controllers connect <hand>`, \
         or disconnect it with `vinux controllers disconnect <hand>`.\n"
    );
}

#[test]
fn connects_a_controller_by_its_hand() {
    let (dir, tree) =
        machine(true, &[fixture::WMR_RIGHT, FakeController { connected: false, ..fixture::WMR_LEFT }]);

    let out = vinux(dir.path(), &["controllers", "connect", "left"]);

    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "Connected the left controller.\n");
    assert_eq!(
        fixture::bluetooth_asked(&tree),
        format!("--timeout 15 connect {}\n", fixture::WMR_LEFT.address)
    );
}

#[test]
fn disconnects_a_controller_by_its_hand() {
    let (dir, tree) = machine(true, &[fixture::WMR_LEFT, fixture::WMR_RIGHT]);

    let out = vinux(dir.path(), &["controllers", "disconnect", "right"]);

    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "Disconnected the right controller.\n");
    assert_eq!(
        fixture::bluetooth_asked(&tree),
        format!("--timeout 15 disconnect {}\n", fixture::WMR_RIGHT.address)
    );
}

#[test]
fn a_request_bluetooth_refuses_fails_with_its_answer() {
    let (dir, tree) = machine(true, &[FakeController { connected: false, ..fixture::WMR_LEFT }]);
    fixture::bluetooth_refuses(&tree, "Failed to connect: org.bluez.Error.Failed br-connection-page-timeout");

    let out = vinux(dir.path(), &["controllers", "connect", "left"]);

    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr),
        "Could not connect the left controller: bluetoothctl connect failed: \
         Failed to connect: org.bluez.Error.Failed br-connection-page-timeout\n"
    );
}

#[test]
fn a_hand_the_headset_does_not_have_is_refused() {
    let (dir, tree) = machine(true, &[fixture::WMR_LEFT, fixture::WMR_RIGHT]);

    let out = vinux(dir.path(), &["controllers", "connect", "middle"]);

    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr),
        "The HP Windows Mixed Reality Headset (VR1000) has no `middle` controller: say left or right.\n"
    );
    assert_eq!(fixture::bluetooth_asked(&tree), "");
}

#[test]
fn a_hand_the_recipe_does_not_list_is_refused() {
    let (dir, tree) = machine(true, &[fixture::WMR_LEFT, fixture::WMR_RIGHT]);
    let builtin = include_str!("../../../devices/hp-vr1000.toml");
    let right = "[[controller]]\nhand = \"right\"\nbluetooth_name = \"Motion controller - Right\"\n";
    assert!(builtin.contains(right));
    tree.file("/home/vr/.config/vinux/devices/hp-vr1000.toml", &builtin.replace(right, ""));

    let out = vinux(dir.path(), &["controllers", "disconnect", "right"]);

    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stderr),
        "The HP Windows Mixed Reality Headset (VR1000) has no `right` controller: say left.\n"
    );
    assert_eq!(fixture::bluetooth_asked(&tree), "");
}

#[test]
fn without_a_headset_there_is_nothing_to_list() {
    let (dir, _tree) = machine(false, &[fixture::WMR_LEFT]);

    let out = vinux(dir.path(), &["controllers"]);

    assert_eq!(out.status.code(), Some(3));
    assert_eq!(text(&out.stderr), "No known headset is plugged in.\n");
}
