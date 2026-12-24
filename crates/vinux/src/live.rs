//! `vinux live`: watch where the runtime says every device is, or play a
//! recording of that.

use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};

use vinux_core::Host;
use vinux_core::live::replay::{self, REPLAY_ENV};
use vinux_core::live::{self, Printer, Record, State, Status};
use vinux_xr::{Error, Observer};

/// Exit status for a recording that cannot be played.
const UNPLAYABLE: u8 = 2;

/// Time between two samples: 30 a second, enough to see a jump as a jump.
const SAMPLE_EVERY: Duration = Duration::from_millis(33);
const RETRY_EVERY: Duration = Duration::from_secs(1);

const CAPTURED: &str =
    "A captured machine has no runtime to watch. Point VINUX_REPLAY at a recording to play one.";
const COMING_BACK: &str = "Waiting for it to come back.";

/// Standard output is gone: whoever was reading has left.
struct Closed;

/// Where the stream goes: JSON Lines for programs, text for people.
struct Sink {
    json: bool,
    printer: Printer,
    /// The status last written, so waiting is said once and not every second.
    said: Option<Status>,
}

impl Sink {
    fn write(&mut self, record: &Record) -> Result<(), Closed> {
        let text = if self.json { live::encode(record) + "\n" } else { self.printer.feed(record) };
        let mut out = std::io::stdout().lock();
        out.write_all(text.as_bytes()).and_then(|()| out.flush()).map_err(|_| Closed)
    }

    fn frames(&mut self, record: &Record) -> Result<(), Closed> {
        self.said = None;
        self.write(record)
    }

    fn status(&mut self, state: State, detail: String) -> Result<(), Closed> {
        let status = Status { state, detail };
        if self.said.as_ref() == Some(&status) {
            return Ok(());
        }
        self.said = Some(status.clone());
        self.write(&Record::Status(status))
    }
}

pub struct Options {
    pub json: bool,
    pub verbose: bool,
}

pub fn live(options: Options) -> ExitCode {
    let host = Host::live();
    let mut sink = Sink { json: options.json, printer: Printer::default(), said: None };
    let outcome = match host.env(REPLAY_ENV) {
        Some(file) => play(Path::new(file), &mut sink),
        None if host.is_captured() => {
            sink.status(State::Unsupported, CAPTURED.to_owned()).map(|()| ExitCode::FAILURE)
        }
        None => watch(&mut sink, options.verbose),
    };
    // A reader that left is how this usually ends; it is not a failure.
    outcome.unwrap_or(ExitCode::SUCCESS)
}

/// Plays a recording once, at the pace it was recorded.
fn play(file: &Path, sink: &mut Sink) -> Result<ExitCode, Closed> {
    let unplayable = |problem: String| {
        eprintln!("{problem}");
        Ok(ExitCode::from(UNPLAYABLE))
    };
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) => return unplayable(format!("Cannot read the recording {}: {error}", file.display())),
    };
    let records = match replay::parse(&text) {
        Ok(records) => records,
        Err(error) => return unplayable(format!("{} is not a recording: {error}", file.display())),
    };

    for (record, delay) in records.iter().zip(replay::delays(&records)) {
        std::thread::sleep(Duration::from_secs_f64(delay));
        sink.write(record)?;
    }
    Ok(ExitCode::SUCCESS)
}

/// Starts this command again with `environment` added, which is only safe to
/// do between processes. Unless `verbose`, what the runtime's client library
/// writes to stderr is dropped from then on: while the runtime is down that
/// is a few lines of errors every second. Returns only if the restart failed.
fn restart_with(environment: Vec<(String, String)>, verbose: bool) -> std::io::Error {
    let program = match std::env::current_exe() {
        Ok(program) => program,
        Err(error) => return error,
    };
    let stderr = if verbose { Stdio::inherit() } else { Stdio::null() };
    Command::new(program).args(std::env::args_os().skip(1)).envs(environment).stderr(stderr).exec()
}

/// Fails once whoever was reading standard output has gone. A write finds
/// that out by itself; this is for the stretches with nothing to write, such
/// as waiting for a runtime, which would otherwise go on for ever.
fn still_read() -> Result<(), Closed> {
    let stdout = std::io::stdout();
    let mut watched = [PollFd::new(&stdout, PollFlags::empty())];
    // A pipe whose reader has gone reports an error without being asked.
    let _ = poll(&mut watched, Some(&Timespec::default()));
    let gone = watched[0].revents().intersects(PollFlags::ERR | PollFlags::HUP);
    if gone { Err(Closed) } else { Ok(()) }
}

/// Watches the runtime until nobody reads any more, waiting for it to start
/// and to come back as often as it takes.
fn watch(sink: &mut Sink, verbose: bool) -> Result<ExitCode, Closed> {
    loop {
        let missing = live::missing_environment(&Host::live(), !verbose);
        if !missing.is_empty() {
            let error = restart_with(missing, verbose);
            eprintln!("vinux could not restart itself to reach the runtime: {error}");
            return Ok(ExitCode::FAILURE);
        }
        match Observer::connect() {
            Ok(observer) => follow(observer, sink)?,
            Err(Error::Unsupported(detail)) => {
                sink.status(State::Unsupported, detail)?;
                return Ok(ExitCode::FAILURE);
            }
            Err(Error::NotRunning(detail) | Error::Lost(detail)) => sink.status(State::Waiting, detail)?,
        }
        still_read()?;
        std::thread::sleep(RETRY_EVERY);
    }
}

/// Streams frames from a connected runtime until it goes away.
fn follow(mut observer: Observer, sink: &mut Sink) -> Result<(), Closed> {
    sink.frames(&Record::Hello(observer.hello().clone()))?;
    loop {
        match observer.sample() {
            Ok(frame) => sink.frames(&Record::Frame(frame))?,
            Err(error) => return sink.status(State::Waiting, format!("{error} {COMING_BACK}")),
        }
        std::thread::sleep(SAMPLE_EVERY);
    }
}
