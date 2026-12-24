//! What the app knows about the WayVR it opened.

use crate::feed::Line;

/// Where the WayVR this window opened is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    /// This window has not opened WayVR.
    #[default]
    Closed,
    Opening,
    Open,
    /// It was asked to close.
    Closing,
}

#[derive(Debug, Default)]
pub struct Session {
    pub phase: Phase,
    /// Why the last attempt did not open or did not last.
    pub failure: Option<String>,
    /// Which time this is that WayVR was opened here.
    pub attempt: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Open,
    Close,
    /// The next line from this window's own `vinux wayvr`.
    Line(Line),
}

/// What there is to say about WayVR right now, whoever opened it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status<'a> {
    Closed,
    /// It cannot be opened, and why.
    Blocked(&'a str),
    Opening,
    Open,
    /// It runs, but something else opened it.
    OpenElsewhere,
    Closing,
    /// It did not open or did not last, and why.
    Failed(&'a str),
}

impl Status<'_> {
    pub const fn can_open(&self) -> bool {
        matches!(self, Self::Closed | Self::Failed(_))
    }

    pub const fn can_close(&self) -> bool {
        matches!(self, Self::Opening | Self::Open | Self::OpenElsewhere)
    }
}

impl Session {
    /// What to show: this window's own attempt first, then one opened
    /// elsewhere, then why the last one ended, then what stands in the way.
    pub fn status<'a>(&'a self, running_elsewhere: bool, blocked: Option<&'a str>) -> Status<'a> {
        match (self.phase, running_elsewhere, self.failure.as_deref(), blocked) {
            (Phase::Opening, ..) => Status::Opening,
            (Phase::Open, ..) => Status::Open,
            (Phase::Closing, ..) => Status::Closing,
            (Phase::Closed, true, ..) => Status::OpenElsewhere,
            (Phase::Closed, false, _, Some(why)) => Status::Blocked(why),
            (Phase::Closed, false, Some(why), None) => Status::Failed(why),
            (Phase::Closed, false, None, None) => Status::Closed,
        }
    }

    pub const fn is_active(&self) -> bool {
        matches!(self.phase, Phase::Opening | Phase::Open | Phase::Closing)
    }

    pub fn update(&mut self, message: Message) {
        match message {
            Message::Open if !self.is_active() => {
                *self = Self { phase: Phase::Opening, attempt: self.attempt + 1, ..Self::default() };
            }
            Message::Open => {}
            Message::Close if self.is_active() => self.phase = Phase::Closing,
            Message::Close => {}
            Message::Line(Line::Text(_)) if self.phase != Phase::Closing => self.phase = Phase::Open,
            Message::Line(Line::Text(_)) => {}
            Message::Line(Line::Failed(why)) => self.failure = Some(why),
            Message::Line(Line::Ended) => self.phase = Phase::Closed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(messages: impl IntoIterator<Item = Message>) -> Session {
        let mut session = Session::default();
        messages.into_iter().for_each(|message| session.update(message));
        session
    }

    #[test]
    fn opening_begins_a_new_attempt_and_the_first_line_says_it_is_open() {
        let session = after([Message::Open, Message::Line(Line::Text("anything".into()))]);

        assert_eq!((session.phase, session.attempt), (Phase::Open, 1));
    }

    #[test]
    fn opening_twice_is_one_attempt() {
        assert_eq!(after([Message::Open, Message::Open]).attempt, 1);
    }

    #[test]
    fn closing_ends_once_the_command_does() {
        let mut session = after([Message::Open, Message::Close]);
        assert_eq!(session.phase, Phase::Closing, "it is closed when the command is");

        session.update(Message::Line(Line::Ended));
        assert_eq!(session.phase, Phase::Closed);
    }

    #[test]
    fn a_line_while_closing_does_not_un_close_it() {
        let mut session = after([Message::Open, Message::Close]);

        session.update(Message::Line(Line::Text("anything".into())));

        assert_eq!(session.phase, Phase::Closing);
    }

    #[test]
    fn closing_without_having_opened_changes_nothing() {
        assert_eq!(after([Message::Close]).phase, Phase::Closed);
    }

    #[test]
    fn a_failure_is_kept_and_a_new_attempt_clears_it() {
        let session = after([Message::Open, Message::Line(Line::Failed("no display".into()))]);
        assert_eq!(session.failure.as_deref(), Some("no display"));

        let mut session = session;
        session.update(Message::Line(Line::Ended));
        session.update(Message::Open);
        assert_eq!(session.failure, None);
    }

    #[test]
    fn the_status_puts_this_windows_attempt_first_then_elsewhere_then_an_obstacle() {
        let idle = Session::default();
        let failed = after([
            Message::Open,
            Message::Line(Line::Failed("no display".into())),
            Message::Line(Line::Ended),
        ]);

        assert_eq!(idle.status(false, None), Status::Closed);
        assert_eq!(idle.status(false, Some("not installed")), Status::Blocked("not installed"));
        assert_eq!(idle.status(true, Some("x")), Status::OpenElsewhere);
        assert_eq!(failed.status(false, None), Status::Failed("no display"));
        assert_eq!(after([Message::Open]).status(true, Some("x")), Status::Opening);
        assert_eq!(
            after([Message::Open, Message::Line(Line::Text("x".into()))]).status(false, None),
            Status::Open
        );
        assert_eq!(after([Message::Open, Message::Close]).status(false, None), Status::Closing);
    }

    #[test]
    fn what_can_be_done_follows_from_the_status() {
        let openable = [Status::Closed, Status::Failed("x")];
        let closeable = [Status::Opening, Status::Open, Status::OpenElsewhere];

        assert!(openable.iter().all(|status| status.can_open() && !status.can_close()));
        assert!(closeable.iter().all(|status| status.can_close() && !status.can_open()));
        assert!(!Status::Blocked("x").can_open() && !Status::Blocked("x").can_close());
        assert!(!Status::Closing.can_open() && !Status::Closing.can_close());
    }

    #[test]
    fn it_cannot_be_opened_again_while_it_is_already_opening_or_open() {
        let mut session = after([Message::Open]);

        session.update(Message::Open);

        assert_eq!(session.attempt, 1);
    }
}
