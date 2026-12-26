//! `vinux tool` end to end, on a fake machine with an HP VR1000 plugged in
//! and a shell script standing in for the user's tuner.

use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use vinux_core::fixture::{self, ENV, Tree};

const TOOLS: &str = r#"
[[tool]]
id = "wmr-tuner"
device = "hp-vr1000"
name = "WMR tuner"
description = "Recalibrate the gyros and line the controllers up with the headset."
command = ["~/wmr-vr-tuner/start-preview.sh", "--calibrate"]

[[tool]]
id = "index-tool"
device = "valve-index"
name = "Index tool"
description = "For another headset."
command = ["/usr/bin/true"]
"#;

const TUNER: &str = "/home/vr/wmr-vr-tuner/start-preview.sh";

/// A machine with an HP VR1000, optionally with the user's tools declared.
fn machine(tools: Option<&str>, headset: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let tree = Tree::new(dir.path());
    if headset {
        fixture::hp_vr1000_ready(&tree);
    }
    if let Some(tools) = tools {
        tree.file("/home/vr/.config/vinux/tools.toml", tools);
    }
    tree.executable(TUNER, "#!/bin/sh\necho \"$@\" > \"$0.tmp\" && mv \"$0.tmp\" \"$0.ran\"\n");
    dir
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
fn lists_the_tools_for_the_headset_that_is_plugged_in() {
    let machine = machine(Some(TOOLS), true);

    let output = vinux(machine.path(), &["tool"]);

    let out = text(&output.stdout);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(out.starts_with("Tools for the HP Windows Mixed Reality Headset (VR1000):"), "{out}");
    assert!(out.contains("  wmr-tuner  WMR tuner\n      Recalibrate the gyros"), "{out}");
    assert!(!out.contains("index-tool"), "a tool for another headset is not listed: {out}");
}

#[test]
fn without_tools_it_shows_how_to_declare_one() {
    let machine = machine(None, true);

    let output = vinux(machine.path(), &["tool"]);

    let out = text(&output.stdout);
    assert!(output.status.success());
    assert!(out.contains("No tools for the HP Windows Mixed Reality Headset (VR1000) yet."), "{out}");
    assert!(out.contains("/home/vr/.config/vinux/tools.toml"), "{out}");
    assert!(out.contains("[[tool]]"), "{out}");
}

#[test]
fn without_a_headset_it_says_so_like_the_doctor() {
    let machine = machine(Some(TOOLS), false);

    let output = vinux(machine.path(), &["tool"]);

    assert_eq!(output.status.code(), Some(3));
    assert_eq!(text(&output.stderr), "No known headset is plugged in.\n");
}

#[test]
fn opens_a_tool_by_its_id() {
    let machine = machine(Some(TOOLS), true);

    let output = vinux(machine.path(), &["tool", "wmr-tuner"]);

    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "Opened WMR tuner.\n");
    let ran = machine.path().join(format!("{}.ran", TUNER.trim_start_matches('/')));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ran.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(std::fs::read_to_string(ran).unwrap(), "--calibrate\n");
}

#[test]
fn an_unknown_id_or_a_skipped_tool_is_reported() {
    let broken = TOOLS.replace("~/wmr-vr-tuner/start-preview.sh", "start-preview.sh");
    let machine = machine(Some(&broken), true);

    let output = vinux(machine.path(), &["tool", "wmr-tuner"]);

    let err = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        err.contains(
            "Skipped: /home/vr/.config/vinux/tools.toml: tool `wmr-tuner`: its program must be a full path"
        ),
        "{err}"
    );
    assert!(err.contains("There is no tool `wmr-tuner` in /home/vr/.config/vinux/tools.toml."), "{err}");
}
