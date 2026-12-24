//! Reading what a `vinux` command writes, line by line, while it runs.
//!
//! The live view and the session are both another `vinux` running as a
//! child process (`vinux live --json`, `vinux run --json`). The runtime and
//! its client library are somebody else's code and the window should outlive
//! them, and the commands already know how to wait, reconnect and clean up.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::pin::Pin;
use std::process::{Child, Command, Stdio};
use std::task::{Context, Poll};

use iced::futures::channel::mpsc;
use iced::futures::executor::block_on;
use iced::futures::{SinkExt, Stream};
use rustix::process::{Pid, Signal, kill_process};

/// Lines that may queue up for the app before the child is made to wait.
const BUFFERED: usize = 64;

/// What a feed is started from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Source {
    /// The vinux binary.
    pub program: PathBuf,
    pub arguments: Vec<String>,
    /// Which time this is that the feed was asked for. A new number is a new
    /// child process.
    pub attempt: u32,
}

/// What a feed delivers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// A line the command wrote.
    Text(String),
    /// The command could not be started, and why. `Ended` follows.
    Failed(String),
    /// The command is over. Nothing follows.
    Ended,
}

/// The lines of one run of a command.
pub struct Feed {
    lines: mpsc::Receiver<Line>,
    /// Told to stop when the feed is dropped.
    child: Option<Child>,
}

impl Feed {
    pub fn start(source: &Source) -> Self {
        Self::run(Self::command(source))
    }

    fn command(source: &Source) -> Command {
        let mut command = Command::new(&source.program);
        command.args(&source.arguments);
        command
    }

    fn run(mut command: Command) -> Self {
        let (mut sender, lines) = mpsc::channel(BUFFERED);
        let child = match command.stdin(Stdio::null()).stdout(Stdio::piped()).spawn() {
            Ok(mut child) => {
                let output =
                    child.stdout.take().into_iter().flat_map(|output| BufReader::new(output).lines());
                std::thread::spawn(move || pump(output, sender));
                Some(child)
            }
            Err(error) => {
                let program = command.get_program().to_string_lossy();
                // Two lines fit in a channel nobody has read from yet.
                let _ = sender.try_send(Line::Failed(format!("vinux could not start {program}: {error}")));
                let _ = sender.try_send(Line::Ended);
                None
            }
        };
        Self { lines, child }
    }
}

/// Sends `output` on until it ends or nobody is listening, and then that it
/// ended.
fn pump(output: impl Iterator<Item = std::io::Result<String>>, mut sender: mpsc::Sender<Line>) {
    let lines = output.map_while(Result::ok).map(Line::Text).chain([Line::Ended]);
    for line in lines {
        if block_on(sender.send(line)).is_err() {
            return;
        }
    }
}

impl Stream for Feed {
    type Item = Line;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Line>> {
        Pin::new(&mut self.lines).poll_next(context)
    }
}

impl Drop for Feed {
    /// Asks the command to stop, the way Ctrl+C would, so it can clean up
    /// after itself, and does not wait for it.
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else { return };
        if let Some(pid) = i32::try_from(child.id()).ok().and_then(Pid::from_raw) {
            let _ = kill_process(pid, Signal::TERM);
        }
        std::thread::spawn(move || child.wait());
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use iced::futures::StreamExt;

    use super::*;

    /// A feed from a shell script instead of vinux.
    fn feed_from(script: &str) -> Feed {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        Feed::run(command)
    }

    fn all(feed: Feed) -> Vec<Line> {
        block_on(feed.collect())
    }

    fn text(line: &str) -> Line {
        Line::Text(line.to_owned())
    }

    #[test]
    fn it_passes_on_every_line_and_then_says_the_command_ended() {
        let lines = all(feed_from("echo one; echo; echo three"));

        assert_eq!(lines, [text("one"), text(""), text("three"), Line::Ended]);
    }

    #[test]
    fn it_runs_the_program_with_its_arguments() {
        let source = Source {
            program: "/opt/vinux/bin/vinux".into(),
            arguments: vec!["live".into(), "--json".into()],
            attempt: 3,
        };

        let command = Feed::command(&source);

        assert_eq!(command.get_program(), "/opt/vinux/bin/vinux");
        assert_eq!(command.get_args().collect::<Vec<_>>(), ["live", "--json"]);
    }

    #[test]
    fn a_program_that_says_nothing_just_ends() {
        assert_eq!(all(feed_from("exit 3")), [Line::Ended]);
    }

    #[test]
    fn a_program_that_cannot_be_started_is_explained() {
        let nowhere = Source { program: "/nonexistent/vinux".into(), arguments: Vec::new(), attempt: 1 };

        let lines = all(Feed::start(&nowhere));

        let [Line::Failed(why), Line::Ended] = lines.as_slice() else { panic!("{lines:?}") };
        assert!(why.starts_with("vinux could not start /nonexistent/vinux: "), "{why}");
    }

    #[test]
    fn dropping_the_feed_asks_the_program_to_stop_and_lets_it_clean_up() {
        let dir = tempfile::tempdir().unwrap();
        let (started, cleaned) = (dir.path().join("started"), dir.path().join("cleaned-up"));
        let script = format!(
            "trap 'touch {}; exit 0' TERM; touch {}; while :; do sleep 0.02; done",
            cleaned.display(),
            started.display()
        );
        let feed = feed_from(&script);
        let process = format!("/proc/{}", feed.child.as_ref().unwrap().id());
        let within = |done: &dyn Fn() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !done() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            done()
        };
        assert!(within(&|| started.exists()));

        drop(feed);

        assert!(within(&|| cleaned.exists()), "it was asked, not killed");
        assert!(within(&|| !std::path::Path::new(&process).exists()), "and it is gone and reaped");
    }

    #[test]
    fn the_pump_stops_reading_when_nobody_is_listening() {
        let (sender, receiver) = mpsc::channel(1);
        drop(receiver);
        let mut read = 0;
        let output = std::iter::repeat_with(|| Ok("line".to_owned())).take(1000).inspect(|_| read += 1);

        pump(output, sender);

        assert_eq!(read, 1, "it stopped at the first line it could not hand on");
    }
}
