//! `vinux live` end to end, fed from recordings. Nothing here talks to a
//! real runtime.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

use vinux_core::fixture::ENV;
use vinux_core::live::{Device, FORMAT, Frame, Hello, Record, Space, State, Status, decode, encode};

fn hello() -> Record {
    Record::Hello(Hello {
        format: FORMAT,
        runtime: "Monado".into(),
        runtime_version: "25.1.0".into(),
        space: Space::Stage,
        tracks_position: true,
    })
}

fn frame(time: f64) -> Record {
    let headset = Device {
        id: 1,
        name: "Headset".into(),
        serial: String::new(),
        position: Some([0.0, 1.6, 0.0]),
        orientation: Some([0.0, 0.0, 0.0, 1.0]),
        position_tracked: true,
        orientation_tracked: true,
        velocity: None,
    };
    Record::Frame(Frame { time, devices: vec![headset] })
}

/// A recording with a hello and a frame at each of `times`, and the
/// directory that keeps it alive.
fn recording(times: &[f64]) -> (tempfile::TempDir, std::path::PathBuf, Vec<Record>) {
    let records: Vec<Record> =
        std::iter::once(hello()).chain(times.iter().map(|&time| frame(time))).collect();
    let text: String = records.iter().map(|record| encode(record) + "\n").collect();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.jsonl");
    std::fs::write(&path, text).unwrap();
    (dir, path, records)
}

fn command(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vinux"));
    command.arg("live").args(args).env_clear().envs(ENV.iter().copied());
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    command
}

fn replay(file: &Path, args: &[&str]) -> Output {
    command(args).env("VINUX_REPLAY", file).output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

#[test]
fn a_recording_is_played_back_as_text() {
    let (_dir, file, _) = recording(&[0.0, 0.05]);

    let output = replay(&file, &[]);

    let text = stdout(&output);
    assert!(
        text.starts_with("Watching Monado 25.1.0. Positions are in metres from the middle of the floor.\n"),
        "{text}"
    );
    assert!(
        text.contains("  Headset  +0.00 +1.60 +0.00 m   yaw   +0.0  pitch   +0.0  roll   +0.0\n"),
        "{text}"
    );
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn json_output_is_the_stream_itself() {
    let (_dir, file, records) = recording(&[0.0, 0.05, 0.1]);

    let output = replay(&file, &["--json"]);

    let written: Vec<Record> = stdout(&output).lines().map(|line| decode(line).unwrap()).collect();
    assert_eq!(written, records);
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn playback_keeps_the_recorded_pace() {
    let (_dir, file, _) = recording(&[0.0, 0.2, 0.5]);

    let started = Instant::now();
    replay(&file, &["--json"]);
    let took = started.elapsed();

    assert!(took >= Duration::from_millis(500), "frames came too early: {took:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");
}

#[test]
fn a_file_that_is_not_a_recording_exits_2_and_names_the_line() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.txt");
    std::fs::write(&file, format!("{}\nthe headset fell off here\n", encode(&hello()))).unwrap();

    let output = replay(&file, &[]);

    let complaint = stderr(&output);
    assert!(
        complaint.contains("notes.txt is not a recording: line 2 is not a live stream record"),
        "{complaint}"
    );
    assert_eq!(stdout(&output), "");
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn a_recording_that_cannot_be_read_exits_2() {
    let output = replay(Path::new("/nonexistent/session.jsonl"), &[]);

    assert!(stderr(&output).starts_with("Cannot read the recording /nonexistent/session.jsonl: "));
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn a_captured_machine_has_nothing_to_watch() {
    let machine = tempfile::tempdir().unwrap();
    let on_machine = |args: &[&str]| command(args).env("VINUX_SYSROOT", machine.path()).output().unwrap();

    let text = on_machine(&[]);
    let json = on_machine(&["--json"]);

    assert_eq!(
        stdout(&text),
        "Cannot watch this runtime. A captured machine has no runtime to watch. Point VINUX_REPLAY at a \
         recording to play one.\n"
    );
    assert_eq!(text.status.code(), Some(1));
    let Ok(Record::Status(Status { state, .. })) = decode(stdout(&json).trim()) else {
        panic!("a status record")
    };
    assert_eq!(state, State::Unsupported);
}

/// How `child` ended, unless it is still running after `seconds`.
fn exit_within(child: &mut Child, seconds: u64) -> Option<ExitStatus> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        match child.try_wait().unwrap() {
            Some(status) => return Some(status),
            None if Instant::now() > deadline => return None,
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// Starts `command`, reads the first line it writes and stops reading.
fn first_line_then_leave(mut command: Command) -> (Child, String) {
    let mut child = command.spawn().unwrap();
    let mut first = String::new();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    reader.read_line(&mut first).unwrap();
    (child, first)
}

#[test]
fn it_stops_when_nobody_is_reading() {
    let times: Vec<f64> = (0..600).map(|tick| f64::from(tick) * 0.05).collect();
    let (_dir, file, _) = recording(&times);
    let mut playing = command(&["--json"]);
    playing.env("VINUX_REPLAY", &file);

    let (mut child, first) = first_line_then_leave(playing);
    let exit = exit_within(&mut child, 3);

    let _ = child.kill();
    assert_eq!(decode(&first), Ok(hello()));
    assert_eq!(exit.and_then(|status| status.code()), Some(0), "it kept playing a 30 s recording to nobody");
}

/// Pointed at a runtime that is not there, it says so once and then has
/// nothing more to write. It still must not outlive its reader. The manifest
/// does not exist, so no real runtime is involved even if one is running.
#[test]
fn it_stops_waiting_for_a_runtime_when_nobody_is_reading() {
    let dir = tempfile::tempdir().unwrap();
    let mut waiting = command(&["--json"]);
    waiting.env("XR_RUNTIME_JSON", dir.path().join("no-such-runtime.json"));

    let (mut child, first) = first_line_then_leave(waiting);
    let exit = exit_within(&mut child, 5);

    let _ = child.kill();
    assert!(matches!(decode(&first), Ok(Record::Status(_))), "{first}");
    assert!(exit.is_some(), "it kept waiting for a runtime with nobody to tell");
}

#[test]
fn the_window_shows_the_stream_so_asking_for_both_is_refused() {
    let output = command(&["--window", "--json"]).output().unwrap();

    let complaint = stderr(&output);
    assert!(complaint.contains("the argument '--window' cannot be used with '--json'"), "{complaint}");
    assert_eq!(output.status.code(), Some(2));
}

/// Reads what `child` writes for `seconds`, then stops it.
fn lines_for(mut child: Child, seconds: u64) -> Vec<String> {
    let reader = BufReader::new(child.stdout.take().unwrap());
    let collected = std::thread::spawn(move || reader.lines().map_while(Result::ok).collect::<Vec<String>>());
    std::thread::sleep(Duration::from_secs(seconds));
    let _ = child.kill();
    let _ = child.wait();
    collected.join().unwrap()
}

/// It looks for the runtime every second. What it found is news only once.
/// As above, the manifest does not exist, so no real runtime is involved.
#[test]
fn it_says_that_it_is_waiting_once_not_every_time_it_looks() {
    let dir = tempfile::tempdir().unwrap();
    let mut waiting = command(&["--json"]);
    waiting.env("XR_RUNTIME_JSON", dir.path().join("no-such-runtime.json"));

    let lines = lines_for(waiting.spawn().unwrap(), 3);

    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(matches!(decode(&lines[0]), Ok(Record::Status(_))), "{lines:?}");
}
