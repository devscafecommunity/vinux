//! The stream the live view draws, read from `vinux live --json` running as
//! a child process.
//!
//! It is a separate process for two reasons. The runtime's client library is
//! somebody else's C code, loaded at run time, and the window should outlive
//! it. And the OpenXR loader takes its runtime from the environment, which
//! that command arranges by starting itself again.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::pin::Pin;
use std::process::{Child, Command, Stdio};
use std::task::{Context, Poll};

use iced::futures::channel::mpsc;
use iced::futures::executor::block_on;
use iced::futures::{SinkExt, Stream};
use vinux_core::live::{self, Record, State, Status};

use super::session::Message;

const ARGUMENTS: [&str; 2] = ["live", "--json"];
/// Messages that may queue up for the app before the child is made to wait.
const BUFFERED: usize = 64;

/// What a feed is started from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Source {
    /// The vinux binary.
    pub program: PathBuf,
    /// Which time this is that the stream was asked for. A new number is a
    /// new child process.
    pub attempt: u32,
}

/// The messages of one run of the child, ending with [`Message::Ended`].
pub struct Feed {
    messages: mpsc::Receiver<Message>,
    /// Stopped when the feed is dropped, which is how the view stops watching.
    child: Option<Child>,
}

impl Feed {
    pub fn start(source: &Source) -> Self {
        Self::run(Self::command(source))
    }

    /// The command whose output is the stream.
    fn command(source: &Source) -> Command {
        let mut command = Command::new(&source.program);
        command.args(ARGUMENTS);
        command
    }

    fn run(mut command: Command) -> Self {
        let (mut sender, messages) = mpsc::channel(BUFFERED);
        let child = match command.stdin(Stdio::null()).stdout(Stdio::piped()).spawn() {
            Ok(mut child) => {
                let output =
                    child.stdout.take().into_iter().flat_map(|output| BufReader::new(output).lines());
                std::thread::spawn(move || pump(output, sender));
                Some(child)
            }
            Err(error) => {
                let program = command.get_program().to_string_lossy();
                let detail = format!("vinux could not start its live view ({program}): {error}");
                let status = Record::Status(Status { state: State::Unsupported, detail });
                // Two messages fit in a channel nobody has read from yet.
                let _ = sender.try_send(Message::Record(status));
                let _ = sender.try_send(Message::Ended);
                None
            }
        };
        Self { messages, child }
    }
}

/// Sends on the records in `lines` until they end or nobody is listening,
/// and then that the stream ended. Lines that are not records are skipped:
/// a newer vinux may write kinds this one does not know.
fn pump(lines: impl Iterator<Item = std::io::Result<String>>, mut sender: mpsc::Sender<Message>) {
    let records = lines.map_while(Result::ok).filter_map(|line| live::decode(&line).ok());
    for message in records.map(Message::Record).chain([Message::Ended]) {
        if block_on(sender.send(message)).is_err() {
            return;
        }
    }
}

impl Stream for Feed {
    type Item = Message;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Message>> {
        Pin::new(&mut self.messages).poll_next(context)
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::futures::StreamExt;
    use vinux_core::fixture;

    use super::*;

    /// A feed from a shell script instead of vinux.
    fn feed_from(script: &str) -> Feed {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        Feed::run(command)
    }

    fn all(feed: Feed) -> Vec<Message> {
        block_on(feed.collect())
    }

    fn unsupported(messages: &[Message]) -> Option<&str> {
        match messages {
            [
                Message::Record(Record::Status(Status { state: State::Unsupported, detail })),
                Message::Ended,
            ] => Some(detail),
            _ => None,
        }
    }

    #[test]
    fn it_passes_on_every_record_and_then_says_the_stream_ended() {
        let session = fixture::live_session();
        let lines: Vec<String> = session[..3].iter().map(live::encode).collect();
        let script = format!("printf '%s\\n' '{}' 'not a record' '{}' '{}'", lines[0], lines[1], lines[2]);

        let messages = all(feed_from(&script));

        let expected: Vec<Message> =
            session[..3].iter().cloned().map(Message::Record).chain([Message::Ended]).collect();
        assert_eq!(messages, expected);
    }

    #[test]
    fn it_asks_vinux_for_the_stream_as_json() {
        let source = Source { program: "/opt/vinux/bin/vinux".into(), attempt: 3 };

        let command = Feed::command(&source);

        assert_eq!(command.get_program(), "/opt/vinux/bin/vinux");
        assert_eq!(command.get_args().collect::<Vec<_>>(), ["live", "--json"]);
    }

    #[test]
    fn a_program_that_says_nothing_just_ends() {
        assert_eq!(all(feed_from("exit 3")), [Message::Ended]);
    }

    #[test]
    fn a_program_that_cannot_be_started_is_explained() {
        let nowhere = Source { program: "/nonexistent/vinux".into(), attempt: 1 };

        let messages = all(Feed::start(&nowhere));

        let detail = unsupported(&messages).expect("one status, then the end");
        assert!(detail.starts_with("vinux could not start its live view (/nonexistent/vinux): "), "{detail}");
    }

    #[test]
    fn dropping_the_feed_stops_the_program() {
        let mut feed = feed_from("echo started; exec sleep 600");
        let process = format!("/proc/{}", feed.child.as_ref().unwrap().id());
        // Wait for a sign of life, which the pump skips, so nothing arrives.
        assert!(std::path::Path::new(&process).exists());
        assert!(block_on(async { iced::futures::poll!(feed.next()) }).is_pending());

        drop(feed);

        assert!(!std::path::Path::new(&process).exists(), "the child is gone and reaped");
    }

    #[test]
    fn the_pump_stops_reading_when_nobody_is_listening() {
        let (sender, receiver) = mpsc::channel(1);
        drop(receiver);
        let line = live::encode(&fixture::live_session()[0]);
        let mut read = 0;
        let lines = std::iter::repeat_with(|| Ok(line.clone())).take(1000).inspect(|_| read += 1);

        pump(lines, sender);

        assert_eq!(read, 1, "it stopped at the first record it could not hand on");
    }
}
