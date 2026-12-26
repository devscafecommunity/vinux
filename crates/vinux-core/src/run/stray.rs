//! Runtimes running outside any vinux session: left behind by a crash, or
//! started by Envision or by hand. While one runs, no session can start.

use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};

use crate::Host;

/// How long a runtime gets to shut down cleanly before it is killed.
pub const GRACE: Duration = Duration::from_secs(3);

/// How often a stopping runtime is looked at.
const POLL: Duration = Duration::from_millis(50);

/// Stops every process called `program`: asks each to stop, and kills the
/// ones still there after `grace`. Before killing, it checks again that the
/// id still belongs to `program`, so a reused id is left alone. Returns the
/// ids it stopped.
pub fn stop_strays(host: &Host, program: &str, grace: Duration) -> std::io::Result<Vec<u32>> {
    let strays = host.processes_named(program);
    for &pid in &strays {
        signal(pid, Signal::TERM)?;
    }
    let still_there = |pid: &u32| Host::process_alive(*pid) && is_named(host, *pid, program);
    let deadline = Instant::now() + grace;
    while strays.iter().any(still_there) && Instant::now() < deadline {
        std::thread::sleep(POLL);
    }
    for pid in strays.iter().filter(|pid| still_there(pid)) {
        signal(*pid, Signal::KILL)?;
    }
    Ok(strays)
}

fn is_named(host: &Host, pid: u32, program: &str) -> bool {
    host.read(format!("/proc/{pid}/comm")).is_some_and(|comm| comm.trim() == program)
}

/// Sends `signal` to `pid`. One that is already gone is not an error.
fn signal(pid: u32, signal: Signal) -> std::io::Result<()> {
    let target = i32::try_from(pid).ok().and_then(Pid::from_raw);
    let target = target.ok_or_else(|| std::io::Error::other(format!("{pid} is not a process id")))?;
    match kill_process(target, signal) {
        Err(rustix::io::Errno::SRCH) => Ok(()),
        sent => sent.map_err(Into::into),
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Child, Command, ExitStatus};
    use std::sync::mpsc;

    use super::*;
    use crate::fixture::{ENV, Tree};

    /// A real process the fake machine says is `monado-service`. Its exit
    /// status arrives on the channel once it is gone. The scripts end by
    /// themselves after about 20 s, so a failing test leaves nothing behind.
    fn runtime(tree: &Tree, script: &str) -> (u32, mpsc::Receiver<ExitStatus>) {
        let mut child: Child = Command::new("sh")
            .args(["-c", script])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        tree.file(&format!("/proc/{pid}/comm"), "monado-service\n");
        let (sender, ended) = mpsc::channel();
        std::thread::spawn(move || sender.send(child.wait().unwrap()));
        // Let the shell install its traps before it is signalled.
        std::thread::sleep(Duration::from_millis(200));
        (pid, ended)
    }

    fn signal_of(status: ExitStatus) -> Option<i32> {
        std::os::unix::process::ExitStatusExt::signal(&status)
    }

    #[test]
    fn a_runtime_that_listens_is_asked_to_stop() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        tree.file("/proc/77/comm", "bash\n");
        let (pid, ended) = runtime(&tree, "trap 'exit 0' TERM; for _ in $(seq 400); do sleep 0.05; done");

        let stopped = stop_strays(&tree.host(ENV), "monado-service", Duration::from_secs(5)).unwrap();

        assert_eq!(stopped, [pid]);
        let status = ended.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(status.code(), Some(0), "it shut down by itself: {status:?}");
    }

    #[test]
    fn a_runtime_that_does_not_listen_is_killed_after_the_grace() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        let (pid, ended) = runtime(&tree, "trap '' TERM; for _ in $(seq 400); do sleep 0.05; done");

        let started = Instant::now();
        let stopped = stop_strays(&tree.host(ENV), "monado-service", Duration::from_millis(300)).unwrap();

        assert_eq!(stopped, [pid]);
        assert!(started.elapsed() >= Duration::from_millis(300), "it was given the grace first");
        let status = ended.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(signal_of(status), Some(9), "{status:?}");
    }

    #[test]
    fn nothing_running_is_nothing_to_stop() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        tree.file("/proc/77/comm", "bash\n");

        assert_eq!(stop_strays(&tree.host(ENV), "monado-service", GRACE).unwrap(), Vec::<u32>::new());
    }

    #[test]
    fn an_id_that_now_belongs_to_another_program_is_not_killed() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        let (pid, ended) = runtime(&tree, "trap '' TERM; for _ in $(seq 400); do sleep 0.05; done");
        let renamed = tree.root().join(format!("proc/{pid}/comm"));
        // The id is handed to another program while the runtime is given its grace.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            std::fs::write(renamed, "firefox\n").unwrap();
        });

        let stopped = stop_strays(&tree.host(ENV), "monado-service", Duration::from_millis(400)).unwrap();

        assert_eq!(stopped, [pid], "it was asked to stop all the same");
        assert!(ended.recv_timeout(Duration::from_millis(300)).is_err(), "and not killed");
        kill_process(Pid::from_raw(pid.cast_signed()).unwrap(), Signal::KILL).unwrap();
    }
}
