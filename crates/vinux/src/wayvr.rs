//! `vinux wayvr`: open WayVR with the layout you locked in, on top of
//! whatever VR session is running.

use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitCode};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use vinux_core::Host;
use vinux_core::wayvr::{self, Stop};

const LOOK_EVERY: Duration = Duration::from_millis(50);

pub fn open() -> ExitCode {
    let host = Host::live();
    if wayvr::running(&host).is_some() {
        eprintln!("WayVR is already open. `vinux wayvr --close` closes it.");
        return ExitCode::FAILURE;
    }
    if let Err(error) = wayvr::recover(&host) {
        eprintln!("An earlier WayVR could not be cleaned up: {error}");
        return ExitCode::FAILURE;
    }
    let session_running = vinux_core::run::running(&host).is_some();
    let program = match wayvr::check(&host, session_running) {
        Ok(program) => program,
        Err(blocked) => {
            eprintln!("{blocked}");
            return ExitCode::FAILURE;
        }
    };
    let asked_to_stop = match crate::run::stop_signals() {
        Ok(flag) => flag,
        Err(error) => {
            eprintln!("vinux could not listen for Ctrl+C: {error}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(error) = wayvr::prepare(&host) {
        eprintln!("WayVR's layout could not be carried over: {error}");
        return ExitCode::FAILURE;
    }
    match supervise(&host, &program, &asked_to_stop) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn start(host: &Host, program: &std::path::Path) -> std::io::Result<Child> {
    // `--openxr` picks the OpenXR backend; `--show` forces the locked panel
    // visible at startup. Without it WayVR opens with nothing shown but the
    // wrist menu, even though the layout says to spawn it.
    Command::new(host.resolve(program)).args(["--openxr", "--show"]).process_group(0).spawn()
}

fn supervise(host: &Host, program: &std::path::Path, asked_to_stop: &AtomicBool) -> std::io::Result<()> {
    let mut child = start(host, program)?;
    wayvr::begin(host, child.id())?;
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            wayvr::end(host)?;
            return if status.success() {
                Ok(())
            } else {
                Err(std::io::Error::other(format!("WayVR stopped by itself ({status})")))
            };
        }
        if asked_to_stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return wayvr::end(host);
        }
        std::thread::sleep(LOOK_EVERY);
    }
}

pub fn close() -> ExitCode {
    let host = Host::live();
    let (said, status) = match wayvr::stop(&host) {
        Ok(Stop::NotRunning) => ("WayVR is not open.".to_owned(), ExitCode::SUCCESS),
        Ok(Stop::Recovered) => ("WayVR had already closed.".to_owned(), ExitCode::SUCCESS),
        Ok(Stop::Asked(_)) => ("Closing WayVR.".to_owned(), ExitCode::SUCCESS),
        Err(error) => (format!("WayVR could not be closed: {error}"), ExitCode::FAILURE),
    };
    println!("{said}");
    status
}
