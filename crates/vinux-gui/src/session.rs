//! What the app knows about the VR session it started.

use std::collections::VecDeque;

use vinux_core::recipe::Mode;
use vinux_core::run::{self, Event};

use crate::feed::Line;

/// Lines of the runtime's output the app keeps.
pub const LOG_KEPT: usize = 300;

const STOPPED_UNEXPECTEDLY: &str = "The session ended without saying why.";

/// Where the session this window started is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    /// This window runs no session.
    #[default]
    Idle,
    /// The runtime is coming up.
    Starting,
    /// The runtime accepts applications.
    Running,
    /// The session was asked to stop.
    Stopping,
}

#[derive(Debug, Default)]
pub struct Session {
    pub phase: Phase,
    /// Id of the mode the user picked, which the next session starts in.
    /// `None` is the headset's default. It can be picked while a session
    /// runs in another one: see [`Session::pending`].
    pub mode: Option<String>,
    /// What the runtime wrote, oldest first.
    pub log: VecDeque<String>,
    /// Why the last session did not start or did not last.
    pub failure: Option<String>,
    /// Seconds the runtime took to accept applications.
    pub ready_after: Option<f64>,
    /// Which time this is that a session was started here.
    pub attempt: u32,
    /// A session is to start, in the mode picked, as soon as the one that
    /// runs is gone.
    pub restart: bool,
}

/// What there is to say about VR on this machine right now, whoever
/// started it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status<'a> {
    Off,
    /// A session cannot start, and why.
    Blocked(&'a str),
    Starting,
    Running,
    /// A session runs that this window did not start.
    RunningElsewhere(&'a run::State),
    Stopping,
    /// The last session did not start or did not last, and why.
    Failed(&'a str),
}

impl Status<'_> {
    /// Whether a session could be started now.
    pub const fn can_start(&self) -> bool {
        matches!(self, Self::Off | Self::Failed(_))
    }

    /// Whether there is a session running to recentre, whoever started it.
    pub const fn can_recenter(&self) -> bool {
        matches!(self, Self::Running | Self::RunningElsewhere(_))
    }

    /// Whether there is a session that could be stopped.
    pub const fn can_stop(&self) -> bool {
        matches!(self, Self::Starting | Self::Running | Self::RunningElsewhere(_))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// Start a session in the chosen mode.
    Start,
    /// Stop the session, whoever started it.
    Stop,
    /// Pick the mode the next session starts in.
    Choose(String),
    /// Stop the session, whoever started it, and start one in the mode picked.
    Restart,
    /// The next line from the session's own `vinux run`.
    Line(Line),
}

impl Session {
    /// Whether this window has a session of its own going.
    pub fn is_active(&self) -> bool {
        self.phase != Phase::Idle
    }

    /// What to show: this window's own session first, then one started
    /// elsewhere, then why the last one ended, then what stands in the way.
    pub fn status<'a>(&'a self, running: Option<&'a run::State>, blocked: Option<&'a str>) -> Status<'a> {
        match (self.phase, running, self.failure.as_deref(), blocked) {
            (Phase::Starting, ..) => Status::Starting,
            (Phase::Running, ..) => Status::Running,
            (Phase::Stopping, ..) => Status::Stopping,
            (Phase::Idle, Some(elsewhere), ..) => Status::RunningElsewhere(elsewhere),
            (Phase::Idle, None, _, Some(why)) => Status::Blocked(why),
            (Phase::Idle, None, Some(why), None) => Status::Failed(why),
            (Phase::Idle, None, None, None) => Status::Off,
        }
    }

    /// The mode the next session starts in, out of the ones the headset has.
    pub fn chosen<'a>(&self, modes: &'a [Mode]) -> Option<&'a Mode> {
        modes.iter().find(|mode| Some(&mode.id) == self.mode.as_ref()).or(modes.first())
    }

    /// The mode that was picked while VR runs in another one: getting there
    /// takes a restart. `None` once that has been asked for.
    pub fn pending<'a>(&self, modes: &'a [Mode], running: Option<&run::State>) -> Option<&'a Mode> {
        let chosen = self.chosen(modes)?;
        let in_another = running.is_some_and(|state| state.mode != chosen.name);
        let on_its_way_out = self.restart || self.phase == Phase::Stopping;
        (in_another && !on_its_way_out).then_some(chosen)
    }

    /// What `vinux` has to be run with for the session as it is set up.
    pub fn arguments(&self) -> Vec<String> {
        let mode = self.mode.iter().flat_map(|mode| ["--mode".to_owned(), mode.clone()]);
        ["run".to_owned(), "--json".to_owned()].into_iter().chain(mode).collect()
    }

    pub fn update(&mut self, message: Message) {
        match message {
            Message::Start => self.start(),
            Message::Stop => {
                self.restart = false;
                self.stop();
            }
            Message::Choose(mode) => self.mode = Some(mode),
            Message::Restart => {
                self.restart = true;
                self.stop();
            }
            Message::Line(Line::Text(line)) => {
                run::decode(&line).into_iter().for_each(|event| self.hear(event))
            }
            Message::Line(Line::Failed(why)) => self.failure = Some(why),
            Message::Line(Line::Ended) => self.end(),
        }
    }

    fn start(&mut self) {
        if self.is_active() {
            return;
        }
        *self = Self {
            phase: Phase::Starting,
            mode: self.mode.take(),
            attempt: self.attempt + 1,
            ..Self::default()
        };
    }

    /// A session of this window's own is on its way out. One that something
    /// else started is stopped by the app, which this cannot see.
    fn stop(&mut self) {
        if self.is_active() {
            self.phase = Phase::Stopping;
        }
    }

    fn hear(&mut self, event: Event) {
        match event {
            Event::Starting { .. } | Event::Stopped => {}
            Event::Log { line } => {
                self.log.push_back(line);
                while self.log.len() > LOG_KEPT {
                    self.log.pop_front();
                }
            }
            Event::Ready { seconds } => {
                self.ready_after = Some(seconds);
                // A stop that was already asked for stands.
                if self.phase == Phase::Starting {
                    self.phase = Phase::Running;
                }
            }
            Event::Failed { reason } => self.failure = Some(reason),
        }
    }

    /// The command is over. If it was not asked to stop and gave no reason,
    /// that is worth saying.
    fn end(&mut self) {
        let unexplained = self.phase != Phase::Stopping && self.is_active() && self.failure.is_none();
        if unexplained {
            self.failure = Some(STOPPED_UNEXPECTEDLY.to_owned());
        }
        self.phase = Phase::Idle;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(event: &Event) -> Message {
        Message::Line(Line::Text(run::encode(event)))
    }

    fn log(line: &str) -> Message {
        event(&Event::Log { line: line.to_owned() })
    }

    fn after(messages: impl IntoIterator<Item = Message>) -> Session {
        let mut session = Session::default();
        messages.into_iter().for_each(|message| session.update(message));
        session
    }

    fn mode(id: &str) -> Mode {
        Mode {
            id: id.into(),
            name: id.to_uppercase(),
            description: String::new(),
            env: Default::default(),
            needs: Vec::new(),
        }
    }

    const READY: Event = Event::Ready { seconds: 1.5 };

    #[test]
    fn starting_begins_a_new_attempt_with_a_clean_slate() {
        let mut session = after([Message::Start, log("old"), event(&Event::Failed { reason: "no".into() })]);
        session.update(Message::Line(Line::Ended));
        assert_eq!((session.phase, session.attempt), (Phase::Idle, 1));

        session.update(Message::Start);

        assert_eq!((session.phase, session.attempt), (Phase::Starting, 2));
        assert!(session.log.is_empty() && session.failure.is_none() && session.ready_after.is_none());
    }

    #[test]
    fn starting_twice_is_one_session() {
        let session = after([Message::Start, log("kept"), Message::Start]);

        assert_eq!(session.attempt, 1);
        assert_eq!(session.log, ["kept"]);
    }

    #[test]
    fn it_runs_once_the_runtime_is_ready_and_says_how_long_that_took() {
        let session = after([Message::Start, event(&READY)]);

        assert_eq!(session.phase, Phase::Running);
        assert_eq!(session.ready_after, Some(1.5));
    }

    #[test]
    fn what_the_runtime_writes_is_kept_oldest_first_up_to_a_limit() {
        let lines = (0..LOG_KEPT + 20).map(|number| log(&format!("line {number}")));

        let session = after(std::iter::once(Message::Start).chain(lines));

        assert_eq!(session.log.len(), LOG_KEPT);
        assert_eq!(session.log.front().map(String::as_str), Some("line 20"));
        assert_eq!(session.log.back().map(String::as_str), Some("line 319"));
    }

    #[test]
    fn lines_that_are_not_events_are_skipped() {
        let session = after([Message::Start, Message::Line(Line::Text("not json".into()))]);

        assert!(session.log.is_empty() && session.failure.is_none());
    }

    #[test]
    fn stopping_waits_for_the_command_to_finish() {
        let mut session = after([Message::Start, event(&READY), Message::Stop]);
        assert_eq!(session.phase, Phase::Stopping);

        session.update(event(&Event::Stopped));
        assert_eq!(session.phase, Phase::Stopping, "it is over when the command is");

        session.update(Message::Line(Line::Ended));
        assert_eq!((session.phase, session.failure.as_deref()), (Phase::Idle, None));
    }

    #[test]
    fn a_stop_asked_while_starting_is_not_forgotten_when_the_runtime_gets_ready() {
        let session = after([Message::Start, Message::Stop, event(&READY)]);

        assert_eq!(session.phase, Phase::Stopping);
    }

    #[test]
    fn stop_without_a_session_of_its_own_changes_nothing() {
        assert_eq!(after([Message::Stop]).phase, Phase::Idle);
    }

    #[test]
    fn a_session_that_fails_keeps_its_reason_and_its_log() {
        let failed = Event::Failed { reason: "monado-service stopped by itself.".into() };

        let session = after([Message::Start, log("ERROR"), event(&failed), Message::Line(Line::Ended)]);

        assert_eq!(session.phase, Phase::Idle);
        assert_eq!(session.failure.as_deref(), Some("monado-service stopped by itself."));
        assert_eq!(session.log, ["ERROR"]);
    }

    #[test]
    fn a_command_that_could_not_be_started_is_a_failure() {
        let session = after([
            Message::Start,
            Message::Line(Line::Failed("no vinux".into())),
            Message::Line(Line::Ended),
        ]);

        assert_eq!((session.phase, session.failure.as_deref()), (Phase::Idle, Some("no vinux")));
    }

    #[test]
    fn a_session_that_just_ends_says_that_it_did() {
        let session = after([Message::Start, event(&READY), Message::Line(Line::Ended)]);

        assert_eq!(session.phase, Phase::Idle);
        assert_eq!(session.failure.as_deref(), Some("The session ended without saying why."));
    }

    #[test]
    fn the_mode_is_the_one_picked_or_else_the_headsets_first() {
        let modes = [mode("rotation-only"), mode("room-scale")];

        assert_eq!(Session::default().chosen(&modes), Some(&modes[0]));
        assert_eq!(after([Message::Choose("room-scale".into())]).chosen(&modes), Some(&modes[1]));
        assert_eq!(after([Message::Choose("gone".into())]).chosen(&modes), Some(&modes[0]));
        assert_eq!(Session::default().chosen(&[]), None);
    }

    #[test]
    fn a_mode_can_be_picked_at_any_time_and_is_what_the_next_session_starts_in() {
        let mut session =
            after([Message::Choose("room-scale".into()), Message::Start, Message::Choose("other".into())]);
        assert_eq!(session.mode.as_deref(), Some("other"));
        assert_eq!(session.phase, Phase::Starting, "picking leaves the session that runs alone");

        session.update(Message::Line(Line::Ended));
        session.update(Message::Start);

        assert_eq!(session.mode.as_deref(), Some("other"));
        assert_eq!(session.arguments(), ["run", "--json", "--mode", "other"]);
    }

    fn running_in(mode: &str) -> run::State {
        run::State {
            owner: 1,
            headset: "HP".into(),
            runtime: "Monado".into(),
            mode: mode.into(),
            selected: "/m.json".into(),
            previous: run::Previous::Absent,
        }
    }

    #[test]
    fn a_mode_picked_while_vr_runs_in_another_takes_a_restart() {
        let modes = [mode("rotation-only"), mode("room-scale")];
        // A session's record names its mode, it does not give the id.
        let (rotation, room) = (running_in("ROTATION-ONLY"), running_in("ROOM-SCALE"));
        let picked = after([Message::Choose("room-scale".into())]);

        assert_eq!(picked.pending(&modes, Some(&rotation)), Some(&modes[1]));
        assert_eq!(picked.pending(&modes, Some(&room)), None, "it runs in that one");
        assert_eq!(picked.pending(&modes, None), None, "nothing runs");
        assert_eq!(Session::default().pending(&modes, Some(&rotation)), None);
        assert_eq!(Session::default().pending(&modes, Some(&room)), Some(&modes[0]));
        assert_eq!(Session::default().pending(&[], Some(&room)), None);
    }

    #[test]
    fn a_restart_is_offered_once() {
        let modes = [mode("rotation-only"), mode("room-scale")];
        let rotation = running_in("ROTATION-ONLY");
        let pick = || Message::Choose("room-scale".into());

        // This window's own session is on its way out; one started elsewhere has been asked.
        let own = after([pick(), Message::Start, event(&READY), Message::Restart]);
        let elsewhere = after([pick(), Message::Restart]);
        let stopping = after([Message::Start, event(&READY), pick(), Message::Stop]);

        assert_eq!(own.pending(&modes, Some(&rotation)), None);
        assert_eq!(elsewhere.pending(&modes, Some(&rotation)), None);
        assert_eq!(stopping.pending(&modes, Some(&rotation)), None, "it is stopping, and stays stopped");
    }

    #[test]
    fn restarting_stops_the_session_and_keeps_in_mind_to_start_again() {
        let mut session =
            after([Message::Start, event(&READY), Message::Choose("room-scale".into()), Message::Restart]);
        assert_eq!((session.phase, session.restart), (Phase::Stopping, true));

        session.update(Message::Line(Line::Ended));
        assert_eq!((session.phase, session.restart, session.failure.as_deref()), (Phase::Idle, true, None));

        session.update(Message::Start);
        assert_eq!((session.phase, session.restart, session.attempt), (Phase::Starting, false, 2));
        assert_eq!(session.arguments(), ["run", "--json", "--mode", "room-scale"]);
    }

    #[test]
    fn a_session_started_elsewhere_can_be_restarted_too() {
        let session = after([Message::Restart]);

        assert_eq!((session.phase, session.restart), (Phase::Idle, true));
    }

    #[test]
    fn stopping_is_not_restarting() {
        assert!(!after([Message::Start, Message::Restart, Message::Stop]).restart);
        assert!(!after([Message::Restart, Message::Stop]).restart);
        assert!(!after([Message::Start, Message::Stop]).restart);
    }

    #[test]
    fn the_status_puts_this_windows_session_first_then_others_then_obstacles() {
        let elsewhere = run::State {
            owner: 1,
            headset: "HP".into(),
            runtime: "Monado".into(),
            mode: "Rotation only".into(),
            selected: "/m.json".into(),
            previous: run::Previous::Absent,
        };
        let failed = after([
            Message::Start,
            event(&Event::Failed { reason: "it fell".into() }),
            Message::Line(Line::Ended),
        ]);
        let idle = Session::default();

        assert_eq!(idle.status(None, None), Status::Off);
        assert_eq!(idle.status(None, Some("no headset")), Status::Blocked("no headset"));
        assert_eq!(
            idle.status(Some(&elsewhere), Some("a runtime runs")),
            Status::RunningElsewhere(&elsewhere)
        );
        assert_eq!(failed.status(None, None), Status::Failed("it fell"));
        assert_eq!(failed.status(None, Some("unplugged")), Status::Blocked("unplugged"));
        assert_eq!(after([Message::Start]).status(Some(&elsewhere), Some("x")), Status::Starting);
        assert_eq!(after([Message::Start, event(&READY)]).status(None, None), Status::Running);
        assert_eq!(after([Message::Start, Message::Stop]).status(None, None), Status::Stopping);
    }

    #[test]
    fn what_can_be_done_follows_from_the_status() {
        let startable = [Status::Off, Status::Failed("x")];
        let stoppable = [Status::Starting, Status::Running];

        assert!(startable.iter().all(|status| status.can_start() && !status.can_stop()));
        assert!(stoppable.iter().all(|status| status.can_stop() && !status.can_start()));
        assert!(!Status::Blocked("x").can_start() && !Status::Blocked("x").can_stop());
        assert!(!Status::Stopping.can_start() && !Status::Stopping.can_stop());
    }

    #[test]
    fn only_a_running_session_can_be_recentred() {
        let elsewhere = run::State {
            owner: 1,
            headset: String::new(),
            runtime: String::new(),
            mode: String::new(),
            selected: "/m.json".into(),
            previous: run::Previous::Absent,
        };

        assert!(Status::Running.can_recenter());
        assert!(Status::RunningElsewhere(&elsewhere).can_recenter());
        assert!(!Status::Off.can_recenter());
        assert!(!Status::Starting.can_recenter());
        assert!(!Status::Stopping.can_recenter());
        assert!(!Status::Failed("x").can_recenter());
    }

    #[test]
    fn the_command_is_told_which_mode_to_run() {
        assert_eq!(Session::default().arguments(), ["run", "--json"]);
        assert_eq!(
            after([Message::Choose("room-scale".into())]).arguments(),
            ["run", "--json", "--mode", "room-scale"]
        );
    }
}
