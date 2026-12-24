//! `vinux live` end to end, fed from recordings. Nothing here talks to a
//! real runtime.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Output, Stdio};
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

#[test]
fn it_stops_when_nobody_is_reading() {
    let times: Vec<f64> = (0..600).map(|tick| f64::from(tick) * 0.05).collect();
    let (_dir, file, _) = recording(&times);
    let mut child = command(&["--json"]).env("VINUX_REPLAY", &file).spawn().unwrap();

    let mut first = String::new();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    reader.read_line(&mut first).unwrap();
    drop(reader);

    let deadline = Instant::now() + Duration::from_secs(3);
    let exit = loop {
        match child.try_wait().unwrap() {
            Some(status) => break Some(status),
            None if Instant::now() > deadline => break None,
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let _ = child.kill();
    assert_eq!(decode(&first), Ok(hello()));
    assert_eq!(exit.and_then(|status| status.code()), Some(0), "it kept playing a 30 s recording to nobody");
}
