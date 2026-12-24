//! Writing a stream to standard output, and noticing when nobody reads it.

use std::io::Write;

use rustix::event::{PollFd, PollFlags, Timespec, poll};

/// Standard output is gone: whoever was reading has left.
pub struct Closed;

/// Writes `text` and hands it to the reader right away.
pub fn write(text: &str) -> Result<(), Closed> {
    let mut out = std::io::stdout().lock();
    out.write_all(text.as_bytes()).and_then(|()| out.flush()).map_err(|_| Closed)
}

/// Fails once whoever was reading standard output has gone. A write finds
/// that out by itself; this is for the stretches with nothing to write, such
/// as waiting for a runtime, which would otherwise go on for ever.
pub fn still_read() -> Result<(), Closed> {
    let stdout = std::io::stdout();
    let mut watched = [PollFd::new(&stdout, PollFlags::empty())];
    // A pipe whose reader has gone reports an error without being asked.
    let _ = poll(&mut watched, Some(&Timespec::default()));
    let gone = watched[0].revents().intersects(PollFlags::ERR | PollFlags::HUP);
    if gone { Err(Closed) } else { Ok(()) }
}
