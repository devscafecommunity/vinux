//! `vinux run` and `vinux stop` end to end, on fixture machines whose
//! runtime is a shell script. No real runtime is started or touched.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Output, Stdio};
use std::time::{Duration, Instant};

use vinux_core::fixture::{self, ENV, FakeRuntime, RUNTIME_DIR, SharedLibrary, Tree, shared_library};
use vinux_core::run::{Event, decode};

const SELECTION: &str = "home/vr/.config/openxr/1/active_runtime.json";
const RECORD: &str = "home/vr/.local/state/vinux/session.json";
const SOCKET: &str = "run/user/1000/monado_comp_ipc";

/// A ready machine whose runtime behaves as asked.
fn machine(behaviour: FakeRuntime) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let tree = Tree::new(dir.path());
    fixture::hp_vr1000_ready(&tree);
    fixture::fake_runtime(&tree, behaviour);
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

/// A session that is being read line by line.
struct Session {
    child: Child,
    lines: BufReader<ChildStdout>,
}

impl Session {
    fn start(machine: &Path, args: &[&str]) -> Self {
        let mut child = vinux(machine, &[&["run", "--json"], args].concat()).spawn().unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap());
        Self { child, lines }
    }

    fn next(&mut self) -> Option<Event> {
        let mut line = String::new();
        self.lines.read_line(&mut line).unwrap();
        (!line.is_empty()).then(|| decode(&line).unwrap_or_else(|| panic!("not an event: {line}")))
    }

    /// Reads up to and including the event that says the session is ready.
    fn until_ready(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        while let Some(event) = self.next() {
            let ready = matches!(event, Event::Ready { .. });
            events.push(event);
            if ready {
                return events;
            }
        }
        panic!("the session ended before it was ready: {events:?}");
    }

    /// Reads until the stream ends and returns what came, and the exit code.
    fn rest(mut self) -> (Vec<Event>, Option<i32>) {
        let events = std::iter::from_fn(|| self.next()).collect();
        (events, self.child.wait().unwrap().code())
    }
}

fn selection(machine: &Path) -> Option<PathBuf> {
    std::fs::read_link(machine.join(SELECTION)).ok()
}

fn logs(events: &[Event]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Log { line } => Some(line.as_str()),
            _ => None,
        })
        .collect()
}

/// Waits for `done` to hold, for a few seconds.
fn eventually(done: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    done()
}

#[test]
fn a_session_starts_the_runtime_in_the_default_mode_and_selects_it() {
    let machine = machine(FakeRuntime::Works);
    let before = selection(machine.path());
    let mut session = Session::start(machine.path(), &[]);

    let events = session.until_ready();

    assert_eq!(
        events[0],
        Event::Starting {
            headset: "HP Windows Mixed Reality Headset (VR1000)".into(),
            mode: "Rotation only".into(),
            runtime: "Monado".into()
        }
    );
    assert_eq!(logs(&events), ["fake runtime: WMR_SLAM=0"]);
    assert_eq!(selection(machine.path()), Some(machine.path().join("usr/share/openxr/1/openxr_monado.json")));
    assert!(machine.path().join(RECORD).is_file());

    let stopping = vinux(machine.path(), &["stop"]).output().unwrap();
    let (rest, code) = session.rest();

    assert_eq!(stdout(&stopping), "Stopped.\n");
    assert_eq!(stopping.status.code(), Some(0));
    assert_eq!(rest.last(), Some(&Event::Stopped));
    assert!(logs(&rest).contains(&"fake runtime: bye"), "it was asked to stop, not killed: {rest:?}");
    assert_eq!(code, Some(0));
    assert_eq!(selection(machine.path()), before, "the selection is as it was");
    assert!(!machine.path().join(RECORD).exists() && !machine.path().join(SOCKET).exists());
}

#[test]
fn another_mode_changes_what_the_runtime_is_started_with() {
    let machine = machine(FakeRuntime::Works);
    let mut session = Session::start(machine.path(), &["--mode", "room-scale"]);

    let events = session.until_ready();

    assert!(matches!(&events[0], Event::Starting { mode, .. } if mode == "Room scale"));
    assert_eq!(logs(&events), ["fake runtime: WMR_SLAM=1"]);
    vinux(machine.path(), &["stop"]).output().unwrap();
    assert_eq!(session.rest().1, Some(0));
}

#[test]
fn a_runtime_that_gives_up_fails_the_session_and_leaves_nothing_behind() {
    let machine = machine(FakeRuntime::Crashes);
    let before = selection(machine.path());

    let (events, code) = Session::start(machine.path(), &[]).rest();

    assert_eq!(logs(&events), ["ERROR [wmr] controller did not answer"]);
    assert_eq!(
        events.last(),
        Some(&Event::Failed {
            reason: "monado-service stopped by itself before it was ready (exit status: 1). Its last lines are above."
                .into()
        })
    );
    assert_eq!(code, Some(1));
    assert_eq!(selection(machine.path()), before);
    assert!(!machine.path().join(RECORD).exists());
}

#[test]
fn a_stale_socket_from_a_killed_runtime_does_not_count_as_ready() {
    let machine = machine(FakeRuntime::Crashes);
    std::fs::write(machine.path().join(SOCKET), "").unwrap();

    let (events, code) = Session::start(machine.path(), &[]).rest();

    assert!(!events.iter().any(|event| matches!(event, Event::Ready { .. })), "{events:?}");
    assert_eq!(code, Some(1));
}

#[test]
fn what_blocks_a_session_is_said_and_nothing_is_touched() {
    let empty = tempfile::tempdir().unwrap();
    let ready = machine(FakeRuntime::Works);

    let no_headset = vinux(empty.path(), &["run"]).output().unwrap();
    let bad_mode = vinux(ready.path(), &["run", "--mode", "seated"]).output().unwrap();

    assert_eq!(stdout(&no_headset), "No headset vinux knows is plugged in.\n");
    assert_eq!(no_headset.status.code(), Some(3));
    assert_eq!(stdout(&bad_mode), "This headset has no mode `seated`. It has: rotation-only, room-scale.\n");
    assert_eq!(bad_mode.status.code(), Some(1));
    assert!(!ready.path().join(RECORD).exists());
}

#[test]
fn a_mode_that_needs_what_cannot_load_is_refused_before_anything_starts() {
    let machine = machine(FakeRuntime::Works);
    let basalt = SharedLibrary { needs: &["libopencv_core.so.500"], ..SharedLibrary::default() };
    Tree::new(machine.path()).bytes("/usr/lib/libbasalt.so.2", &shared_library(&basalt));

    let refused = vinux(machine.path(), &["run", "--mode", "room-scale"]).output().unwrap();

    assert_eq!(
        stdout(&refused),
        "The Room scale mode cannot work on this machine yet. Basalt is installed for positional tracking: \
         /usr/lib/libbasalt.so.2 cannot be loaded: it needs libopencv_core.so.500, which is not installed. `vinux \
         doctor` says what to do about it.\n"
    );
    assert_eq!(refused.status.code(), Some(1));
    assert!(!machine.path().join(RECORD).exists());
    assert!(!machine.path().join(SOCKET).exists());
}

#[test]
fn a_second_session_is_refused_while_one_runs() {
    let machine = machine(FakeRuntime::Works);
    let mut first = Session::start(machine.path(), &[]);
    first.until_ready();

    let second = vinux(machine.path(), &["run"]).output().unwrap();

    assert_eq!(
        stdout(&second),
        "A session is already running: HP Windows Mixed Reality Headset (VR1000), Rotation only. `vinux stop` stops it.\n"
    );
    assert_eq!(second.status.code(), Some(1));
    assert!(machine.path().join(RECORD).is_file(), "the first session is not disturbed");
    vinux(machine.path(), &["stop"]).output().unwrap();
    assert_eq!(first.rest().1, Some(0));
}

#[test]
fn stopping_without_a_session_says_so() {
    let machine = machine(FakeRuntime::Works);

    let output = vinux(machine.path(), &["stop"]).output().unwrap();

    assert_eq!(stdout(&output), "No session is running.\n");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn in_a_terminal_it_reads_as_sentences() {
    let machine = machine(FakeRuntime::Works);
    let mut child = vinux(machine.path(), &["run"]).spawn().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok);

    let mut lines: Vec<String> = output.by_ref().take_while(|line| !line.starts_with("Press ")).collect();
    vinux(machine.path(), &["stop"]).output().unwrap();
    lines.extend(output);

    assert_eq!(lines[0], "Starting Monado for HP Windows Mixed Reality Headset (VR1000), Rotation only.");
    assert!(lines.contains(&"  fake runtime: WMR_SLAM=0".to_owned()), "{lines:?}");
    assert!(lines.iter().any(|line| line.starts_with("Ready after ")), "{lines:?}");
    assert_eq!(lines.last().unwrap(), "Stopped. The OpenXR runtime selection is as it was before.");
    assert_eq!(child.wait().unwrap().code(), Some(0));
}

#[test]
fn it_says_how_to_stop_once_it_is_ready() {
    let machine = machine(FakeRuntime::Works);
    let mut child = vinux(machine.path(), &["run"]).spawn().unwrap();
    let output = BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok);

    let after_ready = output.skip_while(|line| !line.starts_with("Ready after ")).nth(1);

    assert_eq!(after_ready.as_deref(), Some("Press Ctrl+C to stop it, or run `vinux stop`."));
    vinux(machine.path(), &["stop"]).output().unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(0));
}

#[test]
fn a_session_does_not_outlive_whoever_was_reading_it() {
    let machine = machine(FakeRuntime::Works);
    let before = selection(machine.path());
    let mut session = Session::start(machine.path(), &[]);
    session.until_ready();

    drop(session.lines);

    assert!(eventually(|| !machine.path().join(RECORD).exists()), "the session went on with nobody to tell");
    assert_eq!(session.child.wait().unwrap().code(), Some(0));
    assert_eq!(selection(machine.path()), before);
    assert!(!machine.path().join(SOCKET).exists());
}

#[test]
fn a_session_whose_owner_was_killed_is_cleaned_up_by_the_next_command() {
    let machine = machine(FakeRuntime::Works);
    let before = selection(machine.path());
    let mut session = Session::start(machine.path(), &[]);
    session.until_ready();
    session.child.kill().unwrap();
    session.child.wait().unwrap();
    assert_ne!(selection(machine.path()), before);

    let output = vinux(machine.path(), &["stop"]).output().unwrap();

    assert_eq!(
        stdout(&output),
        "The session had already died. The OpenXR runtime selection is as it was before.\n"
    );
    assert_eq!(selection(machine.path()), before);
    // The fake runtime is left running by the kill; stop it so the test leaves nothing behind.
    let _ = Command::new("pkill").args(["-f", machine.path().to_str().unwrap()]).status();
}
