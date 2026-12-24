//! `vinux run` and `vinux stop`: a VR session from start to stop.

use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitCode, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};
use vinux_core::Host;
use vinux_core::run::{self, Blocked, Event, Plan, Stop};

use crate::output::{self, still_read};

/// Exit status when no known headset is plugged in, as `vinux doctor` has it.
const NO_HEADSET: u8 = 3;

/// How long the runtime gets to accept applications, and to go away.
const READY_WITHIN: Duration = Duration::from_secs(30);
const STOP_WITHIN: Duration = Duration::from_secs(5);
/// How long `vinux stop` waits for the session's owner to finish.
const STOPPED_WITHIN: Duration = Duration::from_secs(10);
const LOOK_EVERY: Duration = Duration::from_millis(50);
/// How long the runtime's last lines are waited for once it is gone.
const LAST_WORDS_WITHIN: Duration = Duration::from_millis(500);

const HOW_TO_STOP: &str = "Press Ctrl+C to stop it, or run `vinux stop`.";

pub struct Options {
    pub mode: Option<String>,
    pub json: bool,
}

/// Where the session's events go: JSON Lines for programs, sentences for
/// people.
struct Sink {
    json: bool,
}

impl Sink {
    /// Writes an event. Fails when nobody is reading any more.
    fn emit(&self, event: &Event) -> Result<(), output::Closed> {
        let hint = matches!(event, Event::Ready { .. }).then_some(HOW_TO_STOP);
        let text = match (self.json, hint) {
            (true, _) => run::encode(event) + "\n",
            (false, Some(hint)) => format!("{}\n{hint}\n", event.describe()),
            (false, None) => event.describe() + "\n",
        };
        output::write(&text)
    }

    /// Says why there is no session and gives the exit status for it.
    fn refuse(&self, reason: String, status: u8) -> ExitCode {
        let _ = self.emit(&Event::Failed { reason });
        ExitCode::from(status)
    }
}

pub fn run(options: &Options) -> ExitCode {
    let host = Host::live();
    let sink = Sink { json: options.json };
    if let Some(state) = run::running(&host) {
        let already = format!(
            "A session is already running: {}, {}. `vinux stop` stops it.",
            state.headset, state.mode
        );
        return sink.refuse(already, 1);
    }
    if let Err(error) = run::recover(&host) {
        return sink.refuse(format!("An earlier session could not be cleaned up: {error}"), 1);
    }
    let plan = match run::plan(&host, options.mode.as_deref()) {
        Ok(plan) => plan,
        Err(blocked) => {
            let status = if blocked == Blocked::NoHeadset { NO_HEADSET } else { 1 };
            return sink.refuse(blocked.to_string(), status);
        }
    };
    let asked_to_stop = match stop_signals() {
        Ok(flag) => flag,
        Err(error) => return sink.refuse(format!("vinux could not listen for Ctrl+C: {error}"), 1),
    };

    let end = session(&host, &plan, &sink, &asked_to_stop);
    let _ = sink.emit(&end);
    if end == Event::Stopped { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// A flag that turns true when the process is asked to stop.
pub(crate) fn stop_signals() -> std::io::Result<Arc<AtomicBool>> {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    let flag = Arc::new(AtomicBool::new(false));
    for signal in [SIGINT, SIGTERM, SIGHUP] {
        signal_hook::flag::register(signal, Arc::clone(&flag))?;
    }
    Ok(flag)
}

/// Runs one session and puts the machine back. Returns how it ended.
fn session(host: &Host, plan: &Plan, sink: &Sink, asked_to_stop: &AtomicBool) -> Event {
    let begun = run::begin(host, plan, std::process::id()).and_then(|_| run::clear_stale_socket(host, plan));
    let end = match begun {
        Ok(()) => supervise(host, plan, sink, asked_to_stop),
        Err(error) => Event::Failed { reason: format!("vinux could not select the runtime: {error}") },
    };
    // Whatever happened, the runtime is gone by now and so is its socket.
    let put_back = run::clear_stale_socket(host, plan).and_then(|()| run::end(host));
    match put_back {
        Ok(()) => end,
        Err(error) => {
            Event::Failed { reason: format!("The OpenXR runtime selection could not be put back: {error}") }
        }
    }
}

fn program_name(plan: &Plan) -> String {
    plan.program.file_name().unwrap_or(plan.program.as_os_str()).to_string_lossy().into_owned()
}

/// Starts the runtime the way the plan says, in a process group of its own
/// so a Ctrl+C in the terminal reaches vinux and vinux stops the runtime.
fn start(host: &Host, plan: &Plan) -> std::io::Result<Child> {
    let mut command = Command::new(host.resolve(&plan.program));
    command.envs(&plan.mode.env).process_group(0);
    // On a captured machine the runtime directory is inside the capture.
    command.envs(host.runtime_dir().map(|dir| ("XDG_RUNTIME_DIR", host.resolve(dir))));
    // Monado quits when its standard input ends, so it gets one that never does.
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
}

/// Everything the runtime writes, line by line.
fn follow(child: &mut Child) -> Receiver<String> {
    let (sender, lines) = mpsc::channel();
    let outputs: [Option<Box<dyn Read + Send>>; 2] = [
        child.stdout.take().map(|output| Box::new(output) as Box<dyn Read + Send>),
        child.stderr.take().map(|output| Box::new(output) as Box<dyn Read + Send>),
    ];
    for output in outputs.into_iter().flatten() {
        let sender = sender.clone();
        std::thread::spawn(move || {
            let lines = BufReader::new(output).lines().map_while(Result::ok);
            lines.take_while(|line| sender.send(line.clone()).is_ok()).for_each(drop);
        });
    }
    lines
}

/// Asks the runtime to stop, and makes it when it does not.
fn shut_down(child: &mut Child) {
    let asked =
        i32::try_from(child.id()).ok().and_then(Pid::from_raw).map(|pid| kill_process(pid, Signal::TERM));
    let deadline = Instant::now() + STOP_WITHIN;
    while asked.is_some() && Instant::now() < deadline && matches!(child.try_wait(), Ok(None)) {
        std::thread::sleep(LOOK_EVERY);
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Passes on what the runtime still had to say once it is gone.
fn last_words(lines: &Receiver<String>, sink: &Sink) {
    let deadline = Instant::now() + LAST_WORDS_WITHIN;
    while let Ok(line) = lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        let _ = sink.emit(&Event::Log { line });
    }
}

fn gone_by_itself(plan: &Plan, ready: bool, status: ExitStatus) -> Event {
    let program = program_name(plan);
    let reason = if ready {
        format!("{program} stopped by itself ({status}). Its last lines are above.")
    } else {
        format!("{program} stopped by itself before it was ready ({status}). Its last lines are above.")
    };
    Event::Failed { reason }
}

/// Starts the runtime and stays with it until it ends or has to be stopped.
fn supervise(host: &Host, plan: &Plan, sink: &Sink, asked_to_stop: &AtomicBool) -> Event {
    let program = program_name(plan);
    let mut child = match start(host, plan) {
        Ok(child) => child,
        Err(error) => return Event::Failed { reason: format!("{program} could not be started: {error}") },
    };
    let lines = follow(&mut child);
    let started = Instant::now();
    let starting = Event::Starting {
        headset: plan.headset.clone(),
        mode: plan.mode.name.clone(),
        runtime: plan.runtime.clone(),
    };
    let mut reader_left = sink.emit(&starting).is_err();
    let mut ready = false;

    loop {
        reader_left |= still_read().is_err();
        reader_left |= lines.try_iter().any(|line| sink.emit(&Event::Log { line }).is_err());
        if reader_left || asked_to_stop.load(Ordering::Relaxed) {
            shut_down(&mut child);
            last_words(&lines, sink);
            return Event::Stopped;
        }
        if let Ok(Some(status)) = child.try_wait() {
            last_words(&lines, sink);
            return gone_by_itself(plan, ready, status);
        }
        if !ready && host.resolve(&plan.socket).exists() {
            ready = true;
            reader_left |= sink.emit(&Event::Ready { seconds: started.elapsed().as_secs_f64() }).is_err();
        }
        if !ready && started.elapsed() > READY_WITHIN {
            shut_down(&mut child);
            last_words(&lines, sink);
            let waited = READY_WITHIN.as_secs();
            return Event::Failed {
                reason: format!("{program} was not ready within {waited} s. Its last lines are above."),
            };
        }
        std::thread::sleep(LOOK_EVERY);
    }
}

/// Whether the session is gone within [`STOPPED_WITHIN`].
fn ends_in_time(host: &Host) -> bool {
    let deadline = Instant::now() + STOPPED_WITHIN;
    while run::running(host).is_some() && Instant::now() < deadline {
        std::thread::sleep(LOOK_EVERY);
    }
    run::running(host).is_none()
}

pub fn stop() -> ExitCode {
    let host = Host::live();
    let (said, status) = match run::stop(&host) {
        Ok(Stop::NotRunning) => ("No session is running.".to_owned(), ExitCode::SUCCESS),
        Ok(Stop::Recovered) => (
            "The session had already died. The OpenXR runtime selection is as it was before.".to_owned(),
            ExitCode::SUCCESS,
        ),
        Ok(Stop::Asked(_)) if ends_in_time(&host) => ("Stopped.".to_owned(), ExitCode::SUCCESS),
        Ok(Stop::Asked(owner)) => (
            format!("The session (process {owner}) did not stop within {} s.", STOPPED_WITHIN.as_secs()),
            ExitCode::FAILURE,
        ),
        Err(error) => (format!("The session could not be stopped: {error}"), ExitCode::FAILURE),
    };
    println!("{said}");
    status
}
