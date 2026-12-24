//! `vinux wayvr` and `vinux wayvr --close` end to end, with a shell script
//! standing in for the AppImage and a fake VR session already running.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use vinux_core::fixture::{self, ENV, FakeRuntime, RUNTIME_DIR, Tree};

const STATE: &str = "home/vr/.local/state/vinux/wayvr.json";
const LOCKED: &str = "home/vr/.config/wayvr/headlock.json5";
const LIVE: &str = "home/vr/.config/wayvr/conf.d/zz-saved-state.json5";

/// What a stand-in WayVR does when it runs.
#[derive(Clone, Copy)]
enum Fake {
    /// Runs until told to stop, saying so first.
    Opens,
    /// Gives up right away.
    Crashes,
}

/// A machine with a VR session already running and WayVR installed.
fn machine(fake: Fake) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let tree = Tree::new(dir.path());
    fixture::hp_vr1000_ready(&tree);
    fixture::fake_runtime(&tree, FakeRuntime::Works);
    let script = match fake {
        Fake::Opens => "trap 'exit 0' TERM INT; while :; do sleep 0.05; done",
        Fake::Crashes => "echo 'ERROR: no display' >&2; exit 1",
    };
    tree.executable("/home/vr/Applications/WayVR-v26.8.0-x86_64.AppImage", &format!("#!/bin/sh\n{script}\n"));
    tree.file(LOCKED, r#"{"sets": []}"#);
    dir
}

fn vinux(machine: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vinux"));
    command
        .args(args)
        .env_clear()
        .envs(ENV.iter().copied())
        .envs([RUNTIME_DIR])
        .env("VINUX_SYSROOT", machine);
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    command
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

/// Waits up to a few seconds for `done` to hold.
fn eventually(done: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    done()
}

/// A VR session in the background. Dropping it stops it the way Ctrl+C
/// does, so `vinux run` stops its runtime too; killing it would leave the
/// fake runtime running after the test, where it looks like a real one.
struct Session(std::process::Child);

impl Drop for Session {
    fn drop(&mut self) {
        let _ = Command::new("kill").args(["-TERM", &self.0.id().to_string()]).status();
        let _ = self.0.wait();
    }
}

/// Starts a VR session, in the background, so WayVR has one to run on top of.
fn start_session(machine: &Path) -> Session {
    let mut session = vinux(machine, &["run", "--json"]).spawn().unwrap();
    let mut lines = BufReader::new(session.stdout.take().unwrap()).lines();
    while let Some(Ok(line)) = lines.next() {
        if line.contains("\"ready\"") {
            break;
        }
    }
    // Keep the reader alive so the session is not stopped from under the test.
    std::mem::forget(lines);
    Session(session)
}

#[test]
fn opening_carries_the_layout_over_and_tracks_the_process() {
    let machine = machine(Fake::Opens);
    let session = start_session(machine.path());
    let mut wayvr = vinux(machine.path(), &["wayvr"]).spawn().unwrap();

    assert!(eventually(|| machine.path().join(STATE).is_file()));
    let live = std::fs::read_to_string(machine.path().join(LIVE)).unwrap();
    assert_eq!(live, r#"{"sets": []}"#);

    let closing = vinux(machine.path(), &["wayvr", "--close"]).output().unwrap();

    assert_eq!(stdout(&closing), "Closing WayVR.\n");
    assert_eq!(wayvr.wait().unwrap().code(), Some(0));
    assert!(!machine.path().join(STATE).exists());
    drop(session);
}

#[test]
fn without_wayvr_installed_it_says_so() {
    let machine = machine(Fake::Opens);
    std::fs::remove_file(machine.path().join("home/vr/Applications/WayVR-v26.8.0-x86_64.AppImage")).unwrap();
    let session = start_session(machine.path());

    let output = vinux(machine.path(), &["wayvr"]).output().unwrap();

    assert!(stderr(&output).contains("WayVR is not installed."), "{}", stderr(&output));
    assert_eq!(output.status.code(), Some(1));
    drop(session);
}

#[test]
fn without_a_locked_layout_it_says_so() {
    let machine = machine(Fake::Opens);
    std::fs::remove_file(machine.path().join(LOCKED)).unwrap();
    let session = start_session(machine.path());

    let output = vinux(machine.path(), &["wayvr"]).output().unwrap();

    assert!(stderr(&output).contains("WayVR has no saved layout yet."), "{}", stderr(&output));
    assert_eq!(output.status.code(), Some(1));
    drop(session);
}

#[test]
fn without_a_vr_session_it_says_so_and_does_not_open_it() {
    let machine = machine(Fake::Opens);

    let output = vinux(machine.path(), &["wayvr"]).output().unwrap();

    assert_eq!(stderr(&output), "WayVR needs a VR session to put its windows into. Start one first.\n");
    assert_eq!(output.status.code(), Some(1));
    assert!(!machine.path().join(STATE).exists());
}

#[test]
fn a_wayvr_that_gives_up_is_reported_and_leaves_nothing_behind() {
    let machine = machine(Fake::Crashes);
    let session = start_session(machine.path());

    let output = vinux(machine.path(), &["wayvr"]).output().unwrap();

    assert!(stderr(&output).contains("WayVR stopped by itself"), "{}", stderr(&output));
    assert_eq!(output.status.code(), Some(1));
    assert!(!machine.path().join(STATE).exists());
    drop(session);
}

#[test]
fn opening_it_twice_is_refused() {
    let machine = machine(Fake::Opens);
    let session = start_session(machine.path());
    let mut first = vinux(machine.path(), &["wayvr"]).spawn().unwrap();
    assert!(eventually(|| machine.path().join(STATE).is_file()));

    let second = vinux(machine.path(), &["wayvr"]).output().unwrap();

    assert_eq!(stderr(&second), "WayVR is already open. `vinux wayvr --close` closes it.\n");
    assert_eq!(second.status.code(), Some(1));
    vinux(machine.path(), &["wayvr", "--close"]).output().unwrap();
    assert_eq!(first.wait().unwrap().code(), Some(0));
    drop(session);
}

#[test]
fn closing_without_wayvr_open_says_so() {
    let machine = machine(Fake::Opens);

    let output = vinux(machine.path(), &["wayvr", "--close"]).output().unwrap();

    assert_eq!(stdout(&output), "WayVR is not open.\n");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn it_stops_cleanly_when_sent_a_signal_directly() {
    let machine = machine(Fake::Opens);
    let session = start_session(machine.path());
    let mut wayvr = vinux(machine.path(), &["wayvr"]).spawn().unwrap();
    assert!(eventually(|| machine.path().join(STATE).is_file()));

    let sent = Command::new("kill").args(["-TERM", &wayvr.id().to_string()]).status().unwrap();

    assert!(sent.success());
    assert_eq!(wayvr.wait().unwrap().code(), Some(0));
    assert!(eventually(|| !machine.path().join(STATE).exists()));
    drop(session);
}
