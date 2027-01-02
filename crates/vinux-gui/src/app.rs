//! Application state and how it changes.

use std::path::PathBuf;
use std::time::Duration;

use iced::{Element, Subscription, Task, Theme};
use vinux_core::controllers::{self, Seen, Want};
use vinux_core::doctor::{self, Report};
use vinux_core::fix::{self, Applied, Outcome, Plan, Prompt, Request};
use vinux_core::recipe::{Hand, Mode};
use vinux_core::tools::{self, Tool, Tools};
use vinux_core::{Catalog, Host, render, run};

use crate::feed::{Feed, Source};
use crate::{live, session, style, view, wayvr};

/// How often the machine is checked again, so plugging a headset in or fixing
/// a problem shows up without pressing anything.
const RESCAN_EVERY: Duration = Duration::from_secs(3);

/// What one look at the machine found.
#[derive(Debug, Clone, PartialEq)]
pub struct Scan {
    pub report: Report,
    /// What vinux could change to satisfy the report.
    pub plan: Plan,
    /// What vinux has changed here and not undone.
    pub applied: Vec<Applied>,
    /// The VR session that is running, whoever started it.
    pub session: Option<run::State>,
    /// The ways the plugged-in headset can be run, the default first.
    pub modes: Vec<Mode>,
    /// Why a session could not start right now.
    pub blocked: Option<String>,
    /// The program of a runtime running outside any vinux session, which
    /// is what stands in the way. vinux can stop it.
    pub stray: Option<String>,
    /// WayVR vinux opened, whoever started it.
    pub wayvr: Option<vinux_core::wayvr::State>,
    /// Why WayVR could not be opened right now.
    pub wayvr_blocked: Option<String>,
    /// The tools the user keeps for the plugged-in headset.
    pub tools: Vec<Tool>,
    /// Tools in the user's file that were skipped, with the reason.
    pub tool_errors: Vec<String>,
    /// The plugged-in headset's controllers, as the PC's Bluetooth sees them.
    pub controllers: Vec<Seen>,
    /// Why the controllers could not be seen.
    pub controllers_error: Option<String>,
}

impl Scan {
    pub fn of(host: &Host) -> Self {
        let report = doctor::run(host);
        let declared_tools = Tools::load(host);
        let headset = report.headsets.first().map(|headset| headset.id.as_str());
        let tools =
            headset.map_or_else(Vec::new, |id| declared_tools.for_device(id).into_iter().cloned().collect());
        let declared = headset
            .and_then(|id| Catalog::load(host).get(id).map(|recipe| recipe.controllers.clone()))
            .unwrap_or_default();
        let (seen, controllers_error) = match controllers::look(host, &declared) {
            Ok(seen) => (seen, None),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        let blocked = run::plan(host, None).err();
        let stray = match &blocked {
            Some(run::Blocked::RuntimeRunning { program, .. }) => Some(program.clone()),
            _ => None,
        };
        Self {
            report,
            plan: fix::plan(host),
            applied: fix::journal(host),
            session: run::running(host),
            modes: run::available_modes(host),
            blocked: blocked.map(|blocked| blocked.to_string()),
            stray,
            wayvr: vinux_core::wayvr::running(host),
            wayvr_blocked: vinux_core::wayvr::check(host, run::running(host).is_some())
                .err()
                .map(|blocked| blocked.to_string()),
            tools,
            tool_errors: declared_tools.errors,
            controllers: seen,
            controllers_error,
        }
    }
}

/// What the window opens on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Start {
    /// The overview.
    #[default]
    Home,
    /// The live view, already watching.
    Live,
}

impl Start {
    /// What has to happen before the window shows what it was opened for.
    const fn opening(self) -> Option<Message> {
        match self {
            Self::Home => Some(Message::Go(Page::Home)),
            Self::Live => Some(Message::OpenLive),
        }
    }
}

/// What the window is showing.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Screen {
    /// The overview: the headset, whether VR runs, and the way to the rest.
    Home,
    /// The doctor's report.
    Report,
    /// The changes about to be made. The plan is the one the user is reading:
    /// later scans do not alter it.
    ReviewFix { plan: Plan, include_optional: bool },
    /// The changes about to be undone.
    ReviewUndo { applied: Vec<Applied> },
    /// Waiting for the password prompt and the changes behind it.
    Working(Job),
    /// The room as the runtime sees it, while it runs.
    Live,
    /// The VR session: its state, the modes and what the runtime writes.
    Session,
    /// The headset's motion controllers.
    Controllers,
}

/// The pages the sidebar leads to that need nothing done on the way in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    Doctor,
    Session,
    Controllers,
}

/// The two things vinux does with administrator rights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Fix,
    Undo,
}

/// How the last job went, shown above the report until dismissed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Notice {
    pub good: bool,
    pub title: String,
    pub details: Vec<String>,
}

pub struct App {
    /// The machine this app looks at and changes.
    host: Host,
    /// The latest look at the machine; `None` until the first scan returns.
    pub(crate) scan: Option<Scan>,
    pub(crate) screen: Screen,
    pub(crate) notice: Option<Notice>,
    /// Whether the report shown has been copied to the clipboard.
    pub(crate) copied: bool,
    /// What the live view shows.
    pub(crate) live: live::Session,
    /// The VR session this window started.
    pub(crate) session: session::Session,
    /// The WayVR this window opened.
    pub(crate) wayvr: wayvr::Session,
    /// The vinux binary, which the live view and the session run to do
    /// their work. `None` leaves both to whoever sends their messages.
    program: Option<PathBuf>,
    /// How many times the live view has asked for its stream.
    live_attempt: u32,
    /// The controller being connected or disconnected, and which of the two.
    pub(crate) controller_busy: Option<(Hand, Want)>,
}

#[derive(Debug, Clone)]
pub enum Message {
    /// Time to look at the machine again.
    Rescan,
    /// A scan finished.
    Scanned(Box<Scan>),
    /// Put the report on the clipboard as text.
    CopyReport,
    /// Show the changes vinux would make.
    ReviewFix,
    /// Whether optional changes are part of what gets applied.
    IncludeOptional(bool),
    /// Show the changes vinux would undo.
    ReviewUndo,
    /// Leave a review without changing anything.
    Cancel,
    /// Apply the changes under review.
    Apply,
    /// Undo the changes under review.
    Undo,
    /// A job came back, with its outcomes or the reason it never ran.
    Finished(Job, Result<Vec<Outcome>, String>),
    DismissNotice,
    /// Open the live view and start watching the runtime.
    OpenLive,
    /// Something for the live view: the stream, or the pointer.
    Live(live::Message),
    /// Show one of the plain pages.
    Go(Page),
    /// Something for the VR session.
    Session(session::Message),
    /// Recentre the running session's view on the headset's position now.
    Recenter,
    /// The running session was asked to stop, or could not be.
    StopAsked(Result<(), String>),
    /// The running session was asked to recentre, or could not be.
    RecenterAsked(Result<(), String>),
    /// Something for WayVR: the stream, or the status.
    Wayvr(wayvr::Message),
    /// WayVR was asked to close, or could not be.
    WayvrCloseAsked(Result<(), String>),
    /// Stop the runtime that runs outside any vinux session.
    StopStray,
    /// The stray runtime, by its program, was stopped, or could not be.
    StrayStopped(String, Result<usize, String>),
    /// Start one of the plugged-in headset's tools, by its id.
    OpenTool(String),
    /// A tool, by its name, was started or could not be.
    ToolOpened(String, Result<(), String>),
    /// Connect or disconnect one of the plugged-in headset's controllers.
    Controller(Hand, Want),
    /// A controller was connected or disconnected, or could not be.
    ControllerChanged(Hand, Want, Result<(), String>),
}

/// Looks at the machine off the UI thread.
fn scan(host: &Host) -> Task<Message> {
    let host = host.clone();
    Task::perform(async move { Box::new(Scan::of(&host)) }, Message::Scanned)
}

/// Runs a job off the UI thread. This is where the password prompt appears.
fn carry_out(host: &Host, job: Job, request: Request) -> Task<Message> {
    let host = host.clone();
    let run =
        async move { fix::perform(&host, &request, Prompt::Desktop).map_err(|error| error.to_string()) };
    Task::perform(run, move |result| Message::Finished(job, result))
}

/// `Connected`.
fn capitalised(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// `1 change`, `2 changes`.
pub(crate) fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

impl Job {
    /// `(what happened to the changes, what to say when there were none)`.
    const fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Fix => ("applied", "Nothing needed changing."),
            Self::Undo => ("undone", "There was nothing to undo."),
        }
    }

    /// Sums up how the job went.
    fn notice(self, result: Result<Vec<Outcome>, String>) -> Notice {
        let outcomes = match result {
            Ok(outcomes) => outcomes,
            Err(reason) => return Notice { good: false, title: reason, details: Vec::new() },
        };
        let failures: Vec<String> = outcomes
            .iter()
            .filter_map(|outcome| match outcome {
                Outcome::Failed { description, reason } => Some(format!("{description}: {reason}")),
                Outcome::Done { .. } | Outcome::Unchanged { .. } => None,
            })
            .collect();
        let done = outcomes.iter().filter(|outcome| matches!(outcome, Outcome::Done { .. })).count();
        let (happened, nothing) = self.words();

        let title = match (failures.len(), done) {
            (0, 0) => nothing.to_owned(),
            (0, done) => format!("{} {happened}.", counted(done, "change", "changes")),
            (failed, _) => {
                format!(
                    "{failed} of {} could not be {happened}.",
                    counted(outcomes.len(), "change", "changes")
                )
            }
        };
        Notice { good: failures.is_empty(), title, details: failures }
    }
}

impl App {
    pub fn boot(start: Start) -> (Self, Task<Message>) {
        let mut app = Self { program: std::env::current_exe().ok(), ..Self::on(Host::live()) };
        let opened = start.opening().map_or_else(Task::none, |message| app.update(message));
        let first_scan = scan(&app.host);
        (app, Task::batch([first_scan, opened]))
    }

    /// An app for `host` that has not looked at it yet.
    pub fn on(host: Host) -> Self {
        Self {
            host,
            scan: None,
            screen: Screen::Report,
            notice: None,
            copied: false,
            live: live::Session::default(),
            session: session::Session::default(),
            wayvr: wayvr::Session::default(),
            program: None,
            live_attempt: 0,
            controller_busy: None,
        }
    }

    /// An app already showing `scan`, for tests and previews.
    pub fn showing(scan: Scan) -> Self {
        Self { scan: Some(scan), ..Self::on(Host::live()) }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Rescan => scan(&self.host),
            Message::Scanned(scan) => self.show(*scan),
            Message::CopyReport => self.copy_report(),
            Message::ReviewFix => {
                self.review(|scan| Screen::ReviewFix { plan: scan.plan.clone(), include_optional: false })
            }
            Message::ReviewUndo => self.review(|scan| Screen::ReviewUndo { applied: scan.applied.clone() }),
            Message::IncludeOptional(include) => self.include_optional(include),
            Message::Cancel => self.go_to(Screen::Report),
            Message::Apply => self.apply(),
            Message::Undo => self.undo(),
            Message::Finished(job, result) => self.finish(job, result),
            Message::DismissNotice => self.dismiss_notice(),
            Message::OpenLive => self.open_live(),
            Message::Live(message) => self.watch(message),
            Message::Go(page) => self.go_to(page.screen()),
            Message::Session(message) => self.run_session(message),
            Message::Recenter => self.recenter(),
            Message::StopAsked(asked) => self.stop_asked(asked),
            Message::RecenterAsked(asked) => self.recenter_asked(asked),
            Message::StopStray => self.stop_stray(),
            Message::StrayStopped(program, stopped) => self.stray_stopped(program, stopped),
            Message::OpenTool(id) => self.open_tool(&id),
            Message::ToolOpened(name, opened) => self.tool_opened(name, opened),
            Message::Controller(hand, want) => self.change_controller(hand, want),
            Message::ControllerChanged(hand, want, changed) => self.controller_changed(hand, want, changed),
            Message::Wayvr(message) => self.open_wayvr(message),
            Message::WayvrCloseAsked(asked) => self.wayvr_close_asked(asked),
        }
    }

    /// Takes a fresh scan. An identical one changes nothing, so the view
    /// stays still between scans.
    fn show(&mut self, scan: Scan) -> Task<Message> {
        if self.scan.as_ref() != Some(&scan) {
            self.scan = Some(scan);
            self.copied = false;
        }
        self.resume()
    }

    /// A restart that was asked for goes ahead once the old session is gone.
    /// If something stands in the way by then, it is dropped: VR does not
    /// start by itself when that clears up later.
    fn resume(&mut self) -> Task<Message> {
        let blocked = matches!(self.vr_status(), session::Status::Blocked(_));
        self.session.restart &= !blocked;
        if !self.session.restart {
            return Task::none();
        }
        // Refused, and asked again at the next look, while the old session is still there.
        self.run_session(session::Message::Start)
    }

    fn copy_report(&mut self) -> Task<Message> {
        let Some(scan) = &self.scan else { return Task::none() };
        self.copied = true;
        iced::clipboard::write(render::text(&scan.report, false))
    }

    fn go_to(&mut self, screen: Screen) -> Task<Message> {
        self.screen = screen;
        Task::none()
    }

    /// Opens a review of what the latest scan found.
    fn review(&mut self, screen: impl Fn(&Scan) -> Screen) -> Task<Message> {
        let Some(scan) = &self.scan else { return Task::none() };
        self.notice = None;
        self.go_to(screen(scan))
    }

    fn include_optional(&mut self, include: bool) -> Task<Message> {
        if let Screen::ReviewFix { include_optional, .. } = &mut self.screen {
            *include_optional = include;
        }
        Task::none()
    }

    /// Applies exactly the changes on screen.
    fn apply(&mut self) -> Task<Message> {
        let Screen::ReviewFix { plan, include_optional } = &self.screen else { return Task::none() };
        let request = Request::Apply { actions: plan.actions(*include_optional) };
        self.screen = Screen::Working(Job::Fix);
        carry_out(&self.host, Job::Fix, request)
    }

    fn undo(&mut self) -> Task<Message> {
        let Screen::ReviewUndo { .. } = &self.screen else { return Task::none() };
        self.screen = Screen::Working(Job::Undo);
        carry_out(&self.host, Job::Undo, Request::Revert)
    }

    /// Reports how a job went and looks at the machine again right away.
    fn finish(&mut self, job: Job, result: Result<Vec<Outcome>, String>) -> Task<Message> {
        self.notice = Some(job.notice(result));
        self.screen = Screen::Report;
        scan(&self.host)
    }

    fn dismiss_notice(&mut self) -> Task<Message> {
        self.notice = None;
        Task::none()
    }

    /// Opens the live view on a stream of its own. Whatever an earlier visit
    /// saw is gone, except where the camera was left.
    fn open_live(&mut self) -> Task<Message> {
        self.live = self.live.fresh();
        self.live_attempt += 1;
        self.go_to(Screen::Live)
    }

    fn watch(&mut self, message: live::Message) -> Task<Message> {
        self.live.update(message);
        Task::none()
    }

    /// What VR is doing on this machine, as far as the last scan and this
    /// window's own session know.
    pub(crate) fn vr_status(&self) -> session::Status<'_> {
        let scan = self.scan.as_ref();
        let running = scan.and_then(|scan| scan.session.as_ref());
        self.session.status(running, scan.and_then(|scan| scan.blocked.as_deref()))
    }

    pub(crate) fn wayvr_status(&self) -> wayvr::Status<'_> {
        let scan = self.scan.as_ref();
        let elsewhere = scan.is_some_and(|scan| scan.wayvr.is_some());
        self.wayvr.status(elsewhere, scan.and_then(|scan| scan.wayvr_blocked.as_deref()))
    }

    fn run_session(&mut self, message: session::Message) -> Task<Message> {
        use session::Message as Session;
        let status = self.vr_status();
        let (allowed, follow_up): (bool, fn(&mut Self) -> Task<Message>) = match &message {
            Session::Start => (status.can_start(), |app| app.go_to(Screen::Session)),
            Session::Stop | Session::Restart => (status.can_stop(), Self::ask_to_stop),
            // The session is over: see what it left behind right away.
            Session::Line(crate::feed::Line::Ended) => (true, |app| scan(&app.host)),
            Session::Choose(_) | Session::Line(_) => (true, |_| Task::none()),
        };
        if !allowed {
            return Task::none();
        }
        self.session.update(message);
        follow_up(self)
    }

    /// Asks the session to stop, whoever started it. Its owner cleans up.
    fn ask_to_stop(&mut self) -> Task<Message> {
        let host = self.host.clone();
        let ask = async move { run::stop(&host).map(drop).map_err(|error| error.to_string()) };
        Task::perform(ask, Message::StopAsked)
    }

    fn stop_asked(&mut self, asked: Result<(), String>) -> Task<Message> {
        if let Err(why) = asked {
            self.session.restart = false;
            self.notice = Some(Notice {
                good: false,
                title: "The session could not be stopped.".to_owned(),
                details: vec![why],
            });
        }
        scan(&self.host)
    }

    /// Recentres the local spaces of whatever VR session is running, so
    /// taking the headset off and putting it back on, or lying down, does
    /// not leave the view turned away.
    fn recenter(&mut self) -> Task<Message> {
        if self.vr_status().can_recenter() { self.ask_to_recenter() } else { Task::none() }
    }

    fn ask_to_recenter(&mut self) -> Task<Message> {
        let host = self.host.clone();
        let ask = async move {
            let library = vinux_core::live::libmonado(&host);
            vinux_xr::recenter(&library).map_err(|error| error.to_string())
        };
        Task::perform(ask, Message::RecenterAsked)
    }

    fn recenter_asked(&mut self, asked: Result<(), String>) -> Task<Message> {
        self.notice = Some(match asked {
            Ok(()) => Notice { good: true, title: "Recentred.".to_owned(), details: Vec::new() },
            Err(why) => Notice { good: false, title: "Could not recentre.".to_owned(), details: vec![why] },
        });
        Task::none()
    }

    /// Stops the runtime that keeps a session from starting, when one runs
    /// outside any vinux session. Nothing else is stopped from here.
    fn stop_stray(&mut self) -> Task<Message> {
        let Some(program) = self.scan.as_ref().and_then(|scan| scan.stray.clone()) else {
            return Task::none();
        };
        let host = self.host.clone();
        let named = program.clone();
        let stop = async move {
            run::stop_strays(&host, &named, run::GRACE)
                .map(|stopped| stopped.len())
                .map_err(|error| error.to_string())
        };
        Task::perform(stop, move |stopped| Message::StrayStopped(program.clone(), stopped))
    }

    fn stray_stopped(&mut self, program: String, stopped: Result<usize, String>) -> Task<Message> {
        self.notice = Some(match stopped {
            Ok(count) => Notice {
                good: true,
                title: format!("Stopped {program}."),
                details: vec![format!("{} stopped.", counted(count, "process", "processes"))],
            },
            Err(why) => {
                Notice { good: false, title: format!("Could not stop {program}."), details: vec![why] }
            }
        });
        scan(&self.host)
    }

    /// Starts one of the plugged-in headset's tools. Anything else, like a
    /// tool for another headset, is ignored.
    fn open_tool(&mut self, id: &str) -> Task<Message> {
        let tool = self.scan.as_ref().and_then(|scan| scan.tools.iter().find(|tool| tool.id == id));
        let Some(tool) = tool.cloned() else { return Task::none() };
        let host = self.host.clone();
        let name = tool.name.clone();
        let open = async move { tools::open(&host, &tool).map_err(|error| error.to_string()) };
        Task::perform(open, move |opened| Message::ToolOpened(name.clone(), opened))
    }

    fn tool_opened(&mut self, name: String, opened: Result<(), String>) -> Task<Message> {
        self.notice = Some(match opened {
            Ok(()) => Notice { good: true, title: format!("Opened {name}."), details: Vec::new() },
            Err(why) => Notice { good: false, title: format!("Could not open {name}."), details: vec![why] },
        });
        Task::none()
    }

    /// Connects or disconnects one controller, if it can take that request
    /// now and no other is under way. Anything else is ignored.
    fn change_controller(&mut self, hand: Hand, want: Want) -> Task<Message> {
        let seen = self.scan.as_ref().and_then(|scan| scan.controllers.iter().find(|seen| seen.hand == hand));
        let Some(seen) = seen.filter(|seen| seen.can(want) && self.controller_busy.is_none()).cloned() else {
            return Task::none();
        };
        self.controller_busy = Some((hand, want));
        let host = self.host.clone();
        let change =
            async move { controllers::change(&host, &seen, want).map_err(|error| error.to_string()) };
        Task::perform(change, move |changed| Message::ControllerChanged(hand, want, changed))
    }

    fn controller_changed(&mut self, hand: Hand, want: Want, changed: Result<(), String>) -> Task<Message> {
        self.controller_busy = None;
        let what = format!("the {} controller", hand.name().to_lowercase());
        self.notice = Some(match changed {
            Ok(()) => Notice {
                good: true,
                title: format!("{} {what}.", capitalised(want.done())),
                details: Vec::new(),
            },
            Err(why) => {
                Notice { good: false, title: format!("Could not {} {what}.", want.id()), details: vec![why] }
            }
        });
        scan(&self.host)
    }

    /// Whether WayVR could be opened or closed from here right now: its own
    /// attempt, or the one this scan found, whoever started it.
    fn wayvr_active(&self) -> bool {
        self.wayvr.is_active() || self.scan.as_ref().is_some_and(|scan| scan.wayvr.is_some())
    }

    fn open_wayvr(&mut self, message: wayvr::Message) -> Task<Message> {
        let openable = self.scan.as_ref().is_some_and(|scan| scan.wayvr_blocked.is_none());
        let (allowed, follow_up): (bool, fn(&mut Self) -> Task<Message>) = match &message {
            wayvr::Message::Open => (!self.wayvr_active() && openable, |_| Task::none()),
            wayvr::Message::Close => (self.wayvr_active(), Self::ask_to_close_wayvr),
            wayvr::Message::Line(crate::feed::Line::Ended) => (true, |app| scan(&app.host)),
            wayvr::Message::Line(_) => (true, |_| Task::none()),
        };
        if !allowed {
            return Task::none();
        }
        self.wayvr.update(message);
        follow_up(self)
    }

    /// Asks WayVR to close, whoever opened it. Closing it this way, rather
    /// than only dropping the feed, also closes one opened elsewhere.
    fn ask_to_close_wayvr(&mut self) -> Task<Message> {
        let host = self.host.clone();
        let ask = async move { vinux_core::wayvr::stop(&host).map(drop).map_err(|error| error.to_string()) };
        Task::perform(ask, Message::WayvrCloseAsked)
    }

    fn wayvr_close_asked(&mut self, asked: Result<(), String>) -> Task<Message> {
        if let Err(why) = asked {
            self.notice = Some(Notice {
                good: false,
                title: "WayVR could not be closed.".to_owned(),
                details: vec![why],
            });
        }
        scan(&self.host)
    }

    pub fn view(&self) -> Element<'_, Message> {
        view::view(self)
    }

    pub fn theme(&self) -> Theme {
        style::theme()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let rescan = iced::time::every(RESCAN_EVERY).map(|_| Message::Rescan);
        let live = self.live_source().map(|source| {
            Subscription::run_with(source, Feed::start).map(|line| Message::Live(live::Message::Line(line)))
        });
        let session = self.session_source().map(|source| {
            Subscription::run_with(source, Feed::start)
                .map(|line| Message::Session(session::Message::Line(line)))
        });
        let wayvr = self.wayvr_source().map(|source| {
            Subscription::run_with(source, Feed::start).map(|line| Message::Wayvr(wayvr::Message::Line(line)))
        });
        Subscription::batch(std::iter::once(rescan).chain(live).chain(session).chain(wayvr))
    }

    /// The stream the live view should be reading right now: its own, for
    /// as long as it is open. Leaving the view drops the stream, which stops
    /// the process behind it.
    pub(crate) fn live_source(&self) -> Option<Source> {
        let program = self.program.clone().filter(|_| self.screen == Screen::Live)?;
        Some(Source { program, arguments: vec!["live".into(), "--json".into()], attempt: self.live_attempt })
    }

    /// The `vinux run` behind this window's session, for as long as it has
    /// one. It goes on while other pages are shown; closing the window drops
    /// it, which stops the session.
    pub(crate) fn session_source(&self) -> Option<Source> {
        let program = self.program.clone().filter(|_| self.session.is_active())?;
        Some(Source { program, arguments: self.session.arguments(), attempt: self.session.attempt })
    }

    /// The `vinux wayvr` behind this window's own attempt to open it, for as
    /// long as it is opening or open.
    pub(crate) fn wayvr_source(&self) -> Option<Source> {
        let program = self.program.clone().filter(|_| self.wayvr.is_active())?;
        Some(Source { program, arguments: vec!["wayvr".into()], attempt: self.wayvr.attempt })
    }
}

impl Page {
    const fn screen(self) -> Screen {
        match self {
            Self::Home => Screen::Home,
            Self::Doctor => Screen::Report,
            Self::Session => Screen::Session,
            Self::Controllers => Screen::Controllers,
        }
    }
}

#[cfg(test)]
mod tests {
    use iced_test::simulator::Simulator;
    use vinux_core::fixture::{self, ENV, Tree};

    use super::*;

    /// Builds a fixture machine.
    type Setup = fn(&Tree);

    const RULES: &str = "etc/udev/rules.d/70-vinux-hp-vr1000.rules";
    const CAPABILITY: &str = "usr/bin/monado-service.xattr.security.capability";
    const TMPFILES: &str = "etc/tmpfiles.d/vinux-usbcore-autosuspend.conf";

    /// Monado installed and nothing set up: two changes vinux can make, an
    /// optional one, and things left to the user.
    const FIXABLE: Setup = fixture::hp_vr1000_unconfigured;

    /// What a scan of the fixture machine built by `setup` finds.
    fn scan_of(setup: Setup) -> Scan {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        setup(&tree);
        Scan::of(&tree.host(ENV))
    }

    /// The same machine after `vinux fix --optional`.
    fn scan_after_fixing(setup: Setup) -> Scan {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        setup(&tree);
        let host = tree.host(ENV);
        fix::apply(&host, &fix::plan(&host).actions(true));
        Scan::of(&host)
    }

    fn simulator(app: &App) -> Simulator<'_, Message> {
        Simulator::with_size(Default::default(), (980.0, 2400.0), app.view())
    }

    /// An app that has received `messages` in order.
    fn app_after(scan: Scan, messages: impl IntoIterator<Item = Message>) -> App {
        let mut app = App::showing(scan);
        for message in messages {
            let _ = app.update(message);
        }
        app
    }

    fn done(description: &str) -> Outcome {
        Outcome::Done { description: description.into() }
    }

    /// Runs a task to its end and returns the messages it produced.
    fn run(task: Task<Message>) -> Vec<Message> {
        use iced::futures::StreamExt;
        use iced_test::runtime::{Action, task};

        let Some(stream) = task::into_stream(task) else { return Vec::new() };
        let actions: Vec<Action<Message>> = iced::futures::executor::block_on(stream.collect());
        let output = |action| match action {
            Action::Output(message) => Some(message),
            _ => None,
        };
        actions.into_iter().filter_map(output).collect()
    }

    /// Sends `message` and everything it leads to, the way the runtime does.
    fn drive(app: &mut App, message: Message) {
        let mut pending = std::collections::VecDeque::from([message]);
        while let Some(message) = pending.pop_front() {
            pending.extend(run(app.update(message)));
        }
    }

    /// An app looking at the fixture machine built by `setup`, after its
    /// first scan. The machine lives as long as the directory.
    fn app_on(setup: Setup) -> (tempfile::TempDir, App) {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        setup(&tree);
        let mut app = App::on(tree.host(ENV));
        drive(&mut app, Message::Rescan);
        (dir, app)
    }

    fn notice_title(app: &App) -> Option<&str> {
        app.notice.as_ref().map(|notice| notice.title.as_str())
    }

    // ---- the report ------------------------------------------------------

    #[test]
    fn shows_the_verdict_and_how_to_fix_what_is_broken() {
        let app = App::showing(scan_of(fixture::hp_vr1000_fresh));
        let mut ui = simulator(&app);

        assert!(ui.find("Not ready").is_ok());
        assert!(ui.find("HP Windows Mixed Reality Headset (VR1000)").is_ok());
        assert!(ui.find("Monado is installed").is_ok());
        assert!(
            ui.find("Install Monado from your distro, or let Envision build it with its WMR profile.")
                .is_ok()
        );
    }

    #[test]
    fn a_ready_machine_says_so_and_hides_the_explanations() {
        let app = App::showing(scan_of(fixture::hp_vr1000_ready));
        let mut ui = simulator(&app);

        assert!(ui.find("Ready").is_ok());
        assert!(
            ui.find("Monado is the OpenXR runtime that carries the WMR driver for this headset.").is_err()
        );
    }

    #[test]
    fn a_suggestion_is_labelled_optional_not_as_something_to_fix() {
        let app = App::showing(scan_of(fixture::hp_vr1000_ready));
        let mut ui = simulator(&app);

        assert!(ui.find("Optional").is_ok());
        assert!(ui.find("How to fix").is_err());
    }

    #[test]
    fn backticks_mark_the_code_in_a_sentence() {
        assert_eq!(
            view::code_spans("Run `sudo setcap` on it."),
            [(false, "Run "), (true, "sudo setcap"), (false, " on it.")]
        );
        assert_eq!(view::code_spans("`first` and last"), [(true, "first"), (false, " and last")]);
        assert_eq!(view::code_spans("no code here"), [(false, "no code here")]);
    }

    #[test]
    fn known_issues_are_shown_with_their_workaround() {
        let app = App::showing(scan_of(fixture::hp_vr1000_ready));
        let mut ui = simulator(&app);

        assert!(ui.find("Controllers are rotation-only").is_ok());
        assert!(ui.find("Run rotation-only by starting Monado with WMR_SLAM=0.").is_ok());
    }

    #[test]
    fn without_a_headset_it_says_what_to_do_and_what_it_knows() {
        let app = App::showing(scan_of(|_| {}));
        let mut ui = simulator(&app);

        assert!(ui.find("No known headset is plugged in").is_ok());
        assert!(ui.find("Plug the headset in and power it. vinux looks again every few seconds.").is_ok());
        assert!(ui.find("HP Windows Mixed Reality Headset (VR1000)").is_ok());
    }

    #[test]
    fn before_the_first_scan_it_says_it_is_checking() {
        let (app, _scan) = App::boot(Start::Home);
        let mut ui = simulator(&app);

        assert!(ui.find("Checking this machine…").is_ok());
    }

    #[test]
    fn the_copy_button_asks_for_the_report_to_be_copied() {
        let app = App::showing(scan_of(fixture::hp_vr1000_fresh));
        let mut ui = simulator(&app);

        ui.click("Copy report").unwrap();

        assert!(ui.into_messages().any(|message| matches!(message, Message::CopyReport)));
    }

    #[test]
    fn copying_is_acknowledged_until_the_report_changes() {
        let fresh = scan_of(fixture::hp_vr1000_fresh);
        let mut app = App::showing(fresh.clone());

        let _ = app.update(Message::CopyReport);
        assert!(simulator(&app).find("Copied").is_ok());

        let _ = app.update(Message::Scanned(Box::new(fresh)));
        assert!(app.copied, "an identical scan keeps the acknowledgement");

        let _ = app.update(Message::Scanned(Box::new(scan_of(fixture::hp_vr1000_ready))));
        assert!(!app.copied);
        assert!(simulator(&app).find("Ready").is_ok());
    }

    #[test]
    fn problems_are_listed_before_checks_that_pass() {
        let fresh = scan_of(fixture::hp_vr1000_fresh).report;

        let order: Vec<_> = view::by_severity(&fresh.headsets[0].findings).iter().map(|f| f.status).collect();

        let mut sorted = order.clone();
        sorted.sort_by(|a, b| b.cmp(a));
        assert_eq!(order, sorted);
        assert_eq!(order.first(), Some(&vinux_core::check::Status::Fail));
    }

    // ---- fixing ----------------------------------------------------------

    #[test]
    fn what_vinux_can_fix_is_marked_on_the_report() {
        let scan = scan_of(FIXABLE);
        let marked: Vec<&str> = scan.report.headsets[0]
            .findings
            .iter()
            .filter(|finding| view::vinux_can_fix(&scan.plan, finding))
            .map(|finding| finding.id.as_str())
            .collect();

        assert_eq!(marked, ["device-access", "usb-power", "usb-autosuspend-global", "monado-priority"]);
        assert!(simulator(&App::showing(scan)).find("vinux can fix this").is_ok());
        assert!(simulator(&App::showing(scan_of(|_| {}))).find("vinux can fix this").is_err());
    }

    #[test]
    fn the_recipe_instructions_become_the_alternative_when_vinux_can_fix_it() {
        let fixable_app = App::showing(scan_of(FIXABLE));
        let ready_app = App::showing(scan_of(fixture::hp_vr1000_ready));

        // Left to the user: the USB 3 port and Basalt. Fixable: the udev rules and the capability.
        assert!(simulator(&fixable_app).find("How to fix").is_ok());
        assert!(simulator(&fixable_app).find("Or by hand").is_ok());
        // Only a suggestion is left, and it keeps its own label.
        assert!(simulator(&ready_app).find("Or by hand").is_err());
    }

    #[test]
    fn a_check_that_passes_is_never_marked() {
        use vinux_core::check::{Finding, Status};
        use vinux_core::fix::{Action, Step};

        let action = Action::FileCapability { path: "/usr/bin/x".into(), capability: "cap_sys_nice".into() };
        let plan = Plan {
            steps: vec![Step { action, fixes: vec!["X may do it".into()], optional: false }],
            manual: Vec::new(),
        };
        let finding = |status| Finding::new("x", "X may do it", status, "");

        assert!(view::vinux_can_fix(&plan, &finding(Status::Fail)));
        assert!(!view::vinux_can_fix(&plan, &finding(Status::Pass)));
    }

    #[test]
    fn once_a_change_is_in_place_the_report_says_what_else_to_try() {
        // A captured tree has no udev: the rules are written and the devices stay closed.
        let app = App::showing(scan_after_fixing(FIXABLE));
        let mut ui = simulator(&app);

        assert!(
            ui.find(
                "The udev rules are installed but have not reached the headset. Unplug it and plug it back \
                 in. If that does not help, restart the computer."
            )
            .is_ok()
        );
        assert!(ui.find("vinux can fix this").is_err());
    }

    #[test]
    fn applying_changes_the_machine_and_the_report_follows() {
        let (dir, mut app) = app_on(FIXABLE);
        let written = |file: &str| dir.path().join(file).exists();

        drive(&mut app, Message::ReviewFix);
        drive(&mut app, Message::Apply);

        assert_eq!(app.screen, Screen::Report);
        assert_eq!(notice_title(&app), Some("2 changes applied."));
        assert!(written(RULES));
        assert!(written(CAPABILITY));
        assert!(!written(TMPFILES), "the optional change was not ticked");
        assert_eq!(app.scan.as_ref().unwrap().applied.len(), 2, "the report shown is the one after the fix");
        assert!(simulator(&app).find("Undo changes").is_ok());
    }

    #[test]
    fn ticking_the_box_applies_the_optional_change_too() {
        let (dir, mut app) = app_on(FIXABLE);

        drive(&mut app, Message::ReviewFix);
        drive(&mut app, Message::IncludeOptional(true));
        drive(&mut app, Message::Apply);

        assert_eq!(notice_title(&app), Some("3 changes applied."));
        assert!(dir.path().join(TMPFILES).exists());
    }

    #[test]
    fn undoing_puts_the_machine_back() {
        let (dir, mut app) = app_on(FIXABLE);
        drive(&mut app, Message::ReviewFix);
        drive(&mut app, Message::Apply);

        drive(&mut app, Message::ReviewUndo);
        drive(&mut app, Message::Undo);

        assert_eq!(notice_title(&app), Some("2 changes undone."));
        assert!(!dir.path().join(RULES).exists());
        assert!(!dir.path().join(CAPABILITY).exists());
        assert!(simulator(&app).find("Undo changes").is_err());
        assert!(simulator(&app).find("Review 2 fixes").is_ok());
    }

    #[test]
    fn the_report_offers_to_review_what_vinux_can_fix() {
        let app = App::showing(scan_of(FIXABLE));
        let mut ui = simulator(&app);

        ui.click("Review 2 fixes").unwrap();

        assert!(ui.into_messages().any(|message| matches!(message, Message::ReviewFix)));
    }

    #[test]
    fn the_offer_matches_what_there_is_to_change() {
        let label = |setup: Setup| view::fix_offer(&scan_of(setup).plan);

        assert_eq!(label(FIXABLE).as_deref(), Some("Review 2 fixes"));
        assert_eq!(label(fixture::hp_vr1000_fresh).as_deref(), Some("Review 1 fix"));
        assert_eq!(label(fixture::hp_vr1000_ready).as_deref(), Some("Review optional changes"));
        assert_eq!(label(|_| {}), None);
    }

    #[test]
    fn the_review_shows_every_change_what_it_is_for_and_what_it_writes() {
        let app = app_after(scan_of(FIXABLE), [Message::ReviewFix]);
        let mut ui = simulator(&app);

        assert!(ui.find("Review changes").is_ok());
        assert!(ui.find("Write /etc/udev/rules.d/70-vinux-hp-vr1000.rules and reload udev").is_ok());
        assert!(
            ui.find("For: You can open the headset's devices; USB autosuspend is off for the headset")
                .is_ok()
        );
        assert!(ui.find("/etc/udev/rules.d/70-vinux-hp-vr1000.rules").is_ok());
        assert!(ui.find("Give /usr/bin/monado-service the cap_sys_nice capability").is_ok());
        assert!(ui.find("Apply 2 changes").is_ok());
        assert!(ui.find("Not ready").is_err(), "the report is not shown during a review");
        assert!(ui.find("Copy report").is_err(), "the header buttons act on the report");
    }

    #[test]
    fn the_review_lists_what_is_left_for_the_user() {
        let app = app_after(scan_of(FIXABLE), [Message::ReviewFix]);
        let mut ui = simulator(&app);

        assert!(ui.find("Left for you").is_ok());
        assert!(ui.find("Basalt is installed for positional tracking").is_ok());
    }

    #[test]
    fn optional_changes_are_applied_only_when_ticked() {
        let mut app = app_after(scan_of(FIXABLE), [Message::ReviewFix]);
        let mut ui = simulator(&app);
        ui.click("Include 1 optional change").unwrap();
        let ticked: Vec<Message> = ui.into_messages().collect();
        assert!(matches!(ticked.as_slice(), [Message::IncludeOptional(true)]), "{ticked:?}");

        let _ = app.update(Message::IncludeOptional(true));

        assert!(simulator(&app).find("Apply 3 changes").is_ok());
    }

    #[test]
    fn cancel_goes_back_to_the_report_without_a_job() {
        let app = app_after(scan_of(FIXABLE), [Message::ReviewFix, Message::Cancel]);

        assert_eq!(app.screen, Screen::Report);
        assert!(simulator(&app).find("Not ready").is_ok());
    }

    #[test]
    fn a_scan_arriving_during_a_review_does_not_change_what_is_reviewed() {
        let app = app_after(
            scan_of(FIXABLE),
            [Message::ReviewFix, Message::Scanned(Box::new(scan_of(fixture::hp_vr1000_ready)))],
        );

        assert!(simulator(&app).find("Apply 2 changes").is_ok());
    }

    #[test]
    fn applying_waits_for_the_password_prompt() {
        let app = app_after(scan_of(FIXABLE), [Message::ReviewFix, Message::Apply]);
        let mut ui = simulator(&app);

        assert_eq!(app.screen, Screen::Working(Job::Fix));
        assert!(ui.find("Waiting for your password…").is_ok());
        assert!(ui.find("Apply 2 changes").is_err());
    }

    #[test]
    fn opening_a_review_clears_the_last_notice() {
        let refused = Message::Finished(Job::Fix, Err("Administrator rights were not granted.".into()));

        let app = app_after(scan_of(FIXABLE), [refused, Message::ReviewFix, Message::Cancel]);

        assert_eq!(app.notice, None);
    }

    #[test]
    fn apply_does_nothing_outside_a_review() {
        let app = app_after(scan_of(FIXABLE), [Message::Apply, Message::Undo]);

        assert_eq!(app.screen, Screen::Report);
    }

    #[test]
    fn a_finished_job_returns_to_the_report_and_says_how_it_went() {
        let finished = Message::Finished(Job::Fix, Ok(vec![done("a"), done("b")]));
        let app = app_after(scan_of(FIXABLE), [Message::ReviewFix, Message::Apply, finished]);
        let mut ui = simulator(&app);

        assert_eq!(app.screen, Screen::Report);
        assert!(ui.find("2 changes applied.").is_ok());
        assert!(ui.find("Not ready").is_ok());
    }

    #[test]
    fn each_way_a_job_can_end_has_its_own_words() {
        let failed = Outcome::Failed { description: "Write the rules".into(), reason: "disk full".into() };
        let unchanged = Outcome::Unchanged { description: "c".into() };
        let refused = "Administrator rights were not granted. Nothing was changed.".to_owned();
        let title = |job: Job, result| job.notice(result).title;

        assert_eq!(title(Job::Fix, Ok(vec![done("a")])), "1 change applied.");
        assert_eq!(title(Job::Undo, Ok(vec![done("a"), done("b"), done("c")])), "3 changes undone.");
        assert_eq!(title(Job::Fix, Ok(vec![unchanged])), "Nothing needed changing.");
        assert_eq!(title(Job::Undo, Ok(Vec::new())), "There was nothing to undo.");
        assert_eq!(title(Job::Fix, Err(refused.clone())), refused);

        let partly = Job::Fix.notice(Ok(vec![done("a"), failed]));
        assert_eq!(partly.title, "1 of 2 changes could not be applied.");
        assert_eq!(partly.details, ["Write the rules: disk full"]);
        assert!(!partly.good);
    }

    #[test]
    fn a_failure_shows_its_reason_and_can_be_dismissed() {
        let failed = Outcome::Failed { description: "Write the rules".into(), reason: "disk full".into() };
        let mut app = app_after(scan_of(FIXABLE), [Message::Finished(Job::Fix, Ok(vec![failed]))]);
        assert!(simulator(&app).find("Write the rules: disk full").is_ok());

        let mut ui = simulator(&app);
        ui.click("Dismiss").unwrap();
        let clicked: Vec<Message> = ui.into_messages().collect();
        assert!(matches!(clicked.as_slice(), [Message::DismissNotice]), "{clicked:?}");

        let _ = app.update(Message::DismissNotice);
        assert!(simulator(&app).find("Write the rules: disk full").is_err());
    }

    // ---- undoing ---------------------------------------------------------

    #[test]
    fn undo_is_offered_only_when_vinux_has_changed_something() {
        let untouched = App::showing(scan_of(FIXABLE));
        let changed = App::showing(scan_after_fixing(FIXABLE));

        assert!(simulator(&untouched).find("Undo changes").is_err());
        assert!(simulator(&changed).find("Undo changes").is_ok());
    }

    #[test]
    fn the_undo_review_lists_the_changes_latest_first() {
        let app = app_after(scan_after_fixing(FIXABLE), [Message::ReviewUndo]);
        let mut ui = simulator(&app);

        assert!(ui.find("Undo 3 changes").is_ok());
        let mut position = |text: &str| ui.find(text).unwrap().bounds().y;
        let latest = position("Set usbcore.autosuspend to -1, now and at every boot");
        let earliest = position("Write /etc/udev/rules.d/70-vinux-hp-vr1000.rules and reload udev");
        assert!(latest < earliest, "the latest change is listed first");
    }

    #[test]
    fn undoing_waits_for_the_password_and_then_reports() {
        let mut app = app_after(scan_after_fixing(FIXABLE), [Message::ReviewUndo, Message::Undo]);
        assert_eq!(app.screen, Screen::Working(Job::Undo));

        let _ = app.update(Message::Finished(Job::Undo, Ok(vec![done("a"), done("b"), done("c")])));

        assert!(simulator(&app).find("3 changes undone.").is_ok());
    }

    // ---- the overview and the session ------------------------------------

    use crate::feed::Line;
    use crate::session::Phase;
    use vinux_core::fixture::FakeRuntime;
    use vinux_core::run::Event;

    fn vr(message: session::Message) -> Message {
        Message::Session(message)
    }

    fn said(event: &Event) -> Message {
        vr(session::Message::Line(Line::Text(run::encode(event))))
    }

    const ENDED: Message = Message::Session(session::Message::Line(Line::Ended));

    /// A ready machine with a runtime that can be started, and the
    /// environment a session needs.
    fn runnable(tree: &Tree) -> Host {
        fixture::hp_vr1000_ready(tree);
        fixture::fake_runtime(tree, FakeRuntime::Works);
        tree.host(&[ENV, &[fixture::RUNTIME_DIR]].concat())
    }

    fn runnable_scan() -> Scan {
        let dir = tempfile::tempdir().unwrap();
        Scan::of(&runnable(&Tree::new(dir.path())))
    }

    /// An app on the overview of a machine that can run VR, after `messages`.
    fn home_after(messages: impl IntoIterator<Item = Message>) -> App {
        app_after(runnable_scan(), std::iter::once(Message::Go(Page::Home)).chain(messages))
    }

    fn clicked(app: &App, label: &str) -> Vec<Message> {
        let mut ui = window(app);
        ui.click(label).unwrap();
        ui.into_messages().collect()
    }

    #[test]
    fn the_overview_names_the_headset_and_offers_to_start_vr() {
        let app = home_after([]);
        let mut ui = window(&app);

        assert!(ui.find("HP Windows Mixed Reality Headset (VR1000)").is_ok());
        assert!(ui.find("VR is off").is_ok());
        assert!(ui.find("Rotation only").is_ok(), "the mode it would start in");
        assert!(matches!(clicked(&app, "Start VR").as_slice(), [Message::Session(session::Message::Start)]));
    }

    #[test]
    fn the_overview_leads_to_the_report_the_live_view_and_the_session() {
        let app = home_after([]);

        assert!(matches!(clicked(&app, "See the report").as_slice(), [Message::Go(Page::Doctor)]));
        assert!(matches!(clicked(&app, "Watch the runtime").as_slice(), [Message::OpenLive]));
        assert!(matches!(clicked(&app, "Session details").as_slice(), [Message::Go(Page::Session)]));
        assert!(window(&app).find("Ready").is_ok(), "the doctor's verdict");
    }

    #[test]
    fn a_machine_that_cannot_run_vr_says_why_instead_of_offering_to() {
        let app = app_after(scan_of(fixture::hp_vr1000_fresh), [Message::Go(Page::Home)]);
        let mut ui = window(&app);

        assert!(ui.find("VR cannot start yet").is_ok());
        assert!(ui.find("monado-service is not installed.").is_ok());
        assert!(clicked(&app, "Start VR").is_empty());
    }

    #[test]
    fn starting_is_refused_while_something_stands_in_the_way() {
        let mut app = app_after(scan_of(fixture::hp_vr1000_fresh), [Message::Go(Page::Home)]);

        let _ = app.update(vr(session::Message::Start));

        assert_eq!((app.session.phase, &app.screen), (Phase::Idle, &Screen::Home));
        assert_eq!(app.session_source(), None);
    }

    #[test]
    fn without_a_headset_the_overview_says_so() {
        let app = app_after(scan_of(|_| {}), [Message::Go(Page::Home)]);
        let mut ui = window(&app);

        assert!(ui.find("No known headset is plugged in").is_ok());
        assert!(ui.find("No headset vinux knows is plugged in.").is_ok());
    }

    #[test]
    fn starting_vr_opens_the_session_page_and_runs_vinux_for_it() {
        let mut app = App { program: Some("/usr/bin/vinux".into()), ..home_after([]) };
        assert_eq!(app.session_source(), None);

        let _ = app.update(vr(session::Message::Start));

        assert_eq!((app.session.phase, &app.screen), (Phase::Starting, &Screen::Session));
        let source = app.session_source().expect("a command while the session lasts");
        assert_eq!(source.arguments, ["run", "--json"]);
        assert!(window(&app).find("Starting…").is_ok());

        let _ = app.update(Message::Go(Page::Home));
        assert_eq!(app.session_source(), Some(source), "the session goes on while other pages are shown");
    }

    #[test]
    fn a_running_session_shows_what_the_runtime_writes_and_can_be_stopped() {
        let ready = [
            said(&Event::Log { line: "INFO [wmr] headset found".into() }),
            said(&Event::Ready { seconds: 0.9 }),
        ];
        let app = home_after(std::iter::once(vr(session::Message::Start)).chain(ready));
        let mut ui = window(&app);

        assert!(ui.find("VR is running").is_ok());
        assert!(ui.find("The runtime was ready after 0.9 s.").is_ok());
        assert!(ui.find("INFO [wmr] headset found").is_ok());
        assert!(ui.find("Start VR").is_err());
        assert!(matches!(clicked(&app, "Stop VR").as_slice(), [Message::Session(session::Message::Stop)]));
    }

    #[test]
    fn only_a_running_session_can_be_recentred_from_the_button() {
        let ready = [
            said(&Event::Log { line: "INFO [wmr] headset found".into() }),
            said(&Event::Ready { seconds: 0.9 }),
        ];
        let off = home_after([]);
        let on = home_after(std::iter::once(vr(session::Message::Start)).chain(ready));

        assert!(window(&off).find("Recentre").is_err());
        assert!(matches!(clicked(&on, "Recentre").as_slice(), [Message::Recenter]));
    }

    #[test]
    fn the_sidebar_says_whether_vr_is_on_from_every_page() {
        let off = home_after([]);
        let on = home_after([
            vr(session::Message::Start),
            said(&Event::Ready { seconds: 0.9 }),
            Message::OpenLive,
        ]);

        assert!(window(&off).find("VR off").is_ok());
        assert!(window(&on).find("VR on").is_ok());
    }

    #[test]
    fn a_session_that_failed_says_why_keeps_its_log_and_can_be_tried_again() {
        let failed = Event::Failed { reason: "monado-service stopped by itself before it was ready.".into() };
        let app = home_after([
            vr(session::Message::Start),
            said(&Event::Log { line: "ERROR [wmr] controller did not answer".into() }),
            said(&failed),
            ENDED,
        ]);
        let mut ui = window(&app);

        assert!(ui.find("The session ended").is_ok());
        assert!(ui.find("monado-service stopped by itself before it was ready.").is_ok());
        assert!(ui.find("ERROR [wmr] controller did not answer").is_ok());
        assert!(matches!(clicked(&app, "Start VR").as_slice(), [Message::Session(session::Message::Start)]));
    }

    #[test]
    fn the_session_page_lists_the_modes_and_lets_one_be_picked() {
        let mut app = home_after([Message::Go(Page::Session)]);

        assert!(
            window(&app).find(
                "Follows where you look, not where you walk. Steady, and what works on this headset today."
            )
            .is_ok()
        );
        assert!(
            window(&app)
                .find("Nothing yet. What the runtime writes appears here once a session starts.")
                .is_ok()
        );
        let picked = clicked(&app, "Room scale");
        assert!(
            matches!(picked.as_slice(), [Message::Session(session::Message::Choose(mode))] if mode == "room-scale")
        );

        let _ = app.update(vr(session::Message::Choose("room-scale".into())));
        let _ = app.update(vr(session::Message::Start));
        assert_eq!(app.session_source().map(|source| source.arguments), None, "no program in a test app");
        assert_eq!(app.session.arguments(), ["run", "--json", "--mode", "room-scale"]);
        let picked = clicked(&app, "Rotation only");
        assert!(
            matches!(picked.as_slice(), [Message::Session(session::Message::Choose(mode))] if mode == "rotation-only"),
            "a mode can be picked while a session runs too"
        );
    }

    /// Whatever owns a session that this window did not start. It is gone
    /// with the test, whichever way the test ends.
    struct Owner(std::process::Child);

    impl Owner {
        /// The signal that ended it, waiting a while for it to end.
        fn ended_by(&mut self) -> Option<i32> {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while matches!(self.0.try_wait(), Ok(None)) && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            let status = self.0.try_wait().ok().flatten()?;
            std::os::unix::process::ExitStatusExt::signal(&status)
        }
    }

    impl Drop for Owner {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// An app on the session page of a machine where VR runs in Rotation
    /// only, started by something else.
    fn watching_a_session_started_elsewhere() -> (tempfile::TempDir, Owner, App) {
        let dir = tempfile::tempdir().unwrap();
        let host = runnable(&Tree::new(dir.path()));
        // Its output goes nowhere: a child holding the test's own would keep the run waiting for it.
        let owner = std::process::Command::new("sleep")
            .arg("600")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        run::begin(&host, &run::plan(&host, None).unwrap(), owner.id()).unwrap();
        let mut app = App::on(host);
        drive(&mut app, Message::Go(Page::Session));
        drive(&mut app, Message::Rescan);
        (dir, Owner(owner), app)
    }

    fn pick(mode: &str) -> Message {
        vr(session::Message::Choose(mode.into()))
    }

    #[test]
    fn a_mode_picked_while_vr_runs_in_another_offers_a_restart_into_it() {
        let (_dir, _owner, mut app) = watching_a_session_started_elsewhere();
        assert!(window(&app).find("Restart VR in Room scale").is_err(), "it runs in the mode that is picked");

        drive(&mut app, pick("room-scale"));
        assert!(matches!(
            clicked(&app, "Restart VR in Room scale").as_slice(),
            [Message::Session(session::Message::Restart)]
        ));

        drive(&mut app, pick("rotation-only"));
        assert!(window(&app).find("Restart VR in Room scale").is_err());
        assert!(window(&app).find("Restart VR in Rotation only").is_err(), "it runs in that one");
    }

    #[test]
    fn no_restart_is_offered_while_vr_is_off() {
        let app = home_after([Message::Go(Page::Session), pick("room-scale")]);

        assert!(window(&app).find("Restart VR in Room scale").is_err());
        assert!(window(&app).find("Start VR").is_ok());
    }

    #[test]
    fn restarting_stops_vr_and_starts_it_again_in_the_mode_that_was_picked() {
        let (_dir, mut owner, mut app) = watching_a_session_started_elsewhere();
        drive(&mut app, pick("room-scale"));

        drive(&mut app, vr(session::Message::Restart));

        // Its owner was asked, and is not gone until that is known here.
        assert_eq!((app.session.phase, app.session.restart), (Phase::Idle, true));
        assert!(window(&app).find("Restart VR in Room scale").is_err(), "it was asked for");
        assert_eq!(owner.ended_by(), Some(15), "the session's owner was asked to stop");

        drive(&mut app, Message::Rescan);

        assert_eq!((app.session.phase, app.session.restart), (Phase::Starting, false));
        assert_eq!(app.session.arguments(), ["run", "--json", "--mode", "room-scale"]);
        assert_eq!(app.screen, Screen::Session);
    }

    #[test]
    fn a_session_of_this_window_is_restarted_when_its_command_has_ended() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::on(runnable(&Tree::new(dir.path())));
        let running = [Message::Rescan, vr(session::Message::Start), said(&Event::Ready { seconds: 0.9 })];
        running.into_iter().chain([pick("room-scale")]).for_each(|message| drive(&mut app, message));

        drive(&mut app, vr(session::Message::Restart));
        // Looking at the machine meanwhile starts nothing: the command is still going.
        assert_eq!((app.session.phase, app.session.restart, app.session.attempt), (Phase::Stopping, true, 1));

        drive(&mut app, ENDED);
        assert_eq!(
            (app.session.phase, app.session.restart, app.session.attempt),
            (Phase::Starting, false, 2)
        );
        assert_eq!(app.session.arguments(), ["run", "--json", "--mode", "room-scale"]);
    }

    #[test]
    fn a_restart_is_refused_while_there_is_no_session_to_stop() {
        let mut app = home_after([pick("room-scale")]);

        drive(&mut app, vr(session::Message::Restart));

        assert_eq!((app.session.phase, app.session.restart), (Phase::Idle, false));
    }

    #[test]
    fn vr_does_not_start_by_itself_without_a_restart_asked_for() {
        let mut app = home_after([pick("room-scale")]);

        let _ = app.update(Message::Scanned(Box::new(runnable_scan())));

        assert_eq!(app.session.phase, Phase::Idle);
    }

    #[test]
    fn a_restart_is_dropped_when_something_stands_in_the_way_once_the_session_is_gone() {
        let mut app = home_after([]);
        app.session.restart = true;

        let _ = app.update(Message::Scanned(Box::new(scan_of(fixture::hp_vr1000_fresh))));
        assert_eq!((app.session.phase, app.session.restart), (Phase::Idle, false));

        // What stood in the way is gone later: VR stays off.
        let _ = app.update(Message::Scanned(Box::new(runnable_scan())));
        assert_eq!(app.session.phase, Phase::Idle);
    }

    #[test]
    fn a_restart_is_dropped_when_the_session_could_not_be_stopped() {
        let mut app = home_after([]);
        app.session.restart = true;

        let _ = app.update(Message::StopAsked(Err("no such process".into())));

        assert!(!app.session.restart);
        assert_eq!(notice_title(&app), Some("The session could not be stopped."));
    }

    #[test]
    fn a_session_started_elsewhere_is_shown_and_can_be_stopped_from_here() {
        let dir = tempfile::tempdir().unwrap();
        let host = runnable(&Tree::new(dir.path()));
        // Its output goes nowhere: a child holding the test's own would keep the run waiting for it.
        let mut owner = std::process::Command::new("sleep")
            .arg("600")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        run::begin(&host, &run::plan(&host, None).unwrap(), owner.id()).unwrap();
        let mut app = App::on(host);
        drive(&mut app, Message::Go(Page::Session));
        drive(&mut app, Message::Rescan);

        assert!(window(&app).find("VR is running").is_ok());
        assert!(window(&app).find("Started outside this window, in the mode Rotation only.").is_ok());
        assert!(window(&app).find("Start VR").is_err());

        drive(&mut app, vr(session::Message::Stop));

        // Give up after a while instead of waiting ten minutes for the sleep.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while matches!(owner.try_wait(), Ok(None)) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let asked = owner
            .try_wait()
            .unwrap()
            .and_then(|status| std::os::unix::process::ExitStatusExt::signal(&status));
        let _ = owner.kill();
        assert_eq!(asked, Some(15), "its owner was asked to stop");
    }

    #[test]
    fn when_the_session_ends_the_machine_is_looked_at_again() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        let mut app = App::on(runnable(&tree));
        drive(&mut app, Message::Rescan);
        drive(&mut app, vr(session::Message::Start));
        std::fs::remove_file(dir.path().join("usr/bin/monado-service")).unwrap();

        drive(&mut app, ENDED);

        assert_eq!(app.scan.as_ref().unwrap().blocked.as_deref(), Some("monado-service is not installed."));
    }

    #[test]
    fn a_stop_that_could_not_be_asked_is_reported() {
        let mut app = home_after([]);

        let _ = app.update(Message::StopAsked(Err("no such process".into())));

        assert_eq!(notice_title(&app), Some("The session could not be stopped."));
    }

    #[test]
    fn recentring_is_refused_without_a_running_session() {
        let mut app = home_after([]);

        let task = app.update(Message::Recenter);

        assert!(run(task).is_empty(), "nothing is running, so there is nothing to recentre");
    }

    #[test]
    fn a_recentre_that_could_not_be_asked_is_reported() {
        let mut app = home_after([]);

        let _ = app.update(Message::RecenterAsked(Err("not connected".into())));

        assert_eq!(notice_title(&app), Some("Could not recentre."));
    }

    #[test]
    fn a_successful_recentre_says_so() {
        let mut app = home_after([]);

        let _ = app.update(Message::RecenterAsked(Ok(())));

        assert_eq!(
            app.notice.as_ref().map(|notice| (notice.good, notice.title.as_str())),
            Some((true, "Recentred."))
        );
    }

    // ---- Tools -------------------------------------------------------------

    const TOOLS: &str = r#"
        [[tool]]
        id = "wmr-tuner"
        device = "hp-vr1000"
        name = "WMR tuner"
        description = "Recalibrate the gyros and line the controllers up with the headset."
        command = ["~/wmr-vr-tuner/start-preview.sh", "--calibrate"]

        [[tool]]
        id = "index-tool"
        device = "valve-index"
        name = "Index tool"
        description = "For another headset."
        command = ["/usr/bin/true"]
    "#;

    const TUNER: &str = "/home/vr/wmr-vr-tuner/start-preview.sh";

    /// A machine that can run VR, whose user keeps a tuner for the headset.
    fn with_tuner(tree: &Tree) {
        fixture::hp_vr1000_ready(tree);
        tree.file("/home/vr/.config/vinux/tools.toml", TOOLS);
        tree.executable(TUNER, "#!/bin/sh\necho \"$@\" > \"$0.tmp\" && mv \"$0.tmp\" \"$0.ran\"\n");
    }

    #[test]
    fn the_tools_card_offers_the_headsets_own_tools() {
        let app = app_after(scan_of(with_tuner), [Message::Go(Page::Session)]);
        let mut ui = window(&app);

        assert!(ui.find("Tools").is_ok());
        assert!(ui.find("Recalibrate the gyros and line the controllers up with the headset.").is_ok());
        assert!(ui.find("Open Index tool").is_err(), "a tool for another headset is not offered");
        assert!(matches!(
            clicked(&app, "Open WMR tuner").as_slice(),
            [Message::OpenTool(id)] if id == "wmr-tuner"
        ));
    }

    #[test]
    fn without_tools_there_is_no_tools_card() {
        let app = app_after(runnable_scan(), [Message::Go(Page::Session)]);

        assert!(window(&app).find("Tools").is_err());
    }

    #[test]
    fn a_tool_that_was_skipped_is_shown_with_the_reason() {
        let broken = |tree: &Tree| {
            fixture::hp_vr1000_ready(tree);
            tree.file(
                "/home/vr/.config/vinux/tools.toml",
                &TOOLS.replace("~/wmr-vr-tuner/start-preview.sh", "start-preview.sh"),
            );
        };
        let app = app_after(scan_of(broken), [Message::Go(Page::Session)]);
        let mut ui = window(&app);

        assert!(ui.find("Tools").is_ok());
        assert!(
            ui.find(
                "Skipped: /home/vr/.config/vinux/tools.toml: tool `wmr-tuner`: its program must be a full path, \
                 like `/usr/bin/tuner` or `~/bin/tuner`"
            )
            .is_ok()
        );
        assert!(ui.find("Open WMR tuner").is_err());
    }

    #[test]
    fn opening_a_tool_starts_it_and_says_so() {
        let (dir, mut app) = app_on(with_tuner);

        drive(&mut app, Message::OpenTool("wmr-tuner".into()));

        assert_eq!(
            app.notice.as_ref().map(|notice| (notice.good, notice.title.as_str())),
            Some((true, "Opened WMR tuner."))
        );
        let ran = dir.path().join("home/vr/wmr-vr-tuner/start-preview.sh.ran");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !ran.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(std::fs::read_to_string(ran).unwrap(), "--calibrate\n");
    }

    #[test]
    fn a_tool_that_could_not_be_started_is_reported() {
        let missing = |tree: &Tree| {
            fixture::hp_vr1000_ready(tree);
            tree.file("/home/vr/.config/vinux/tools.toml", TOOLS);
        };
        let (_dir, mut app) = app_on(missing);

        drive(&mut app, Message::OpenTool("wmr-tuner".into()));

        let notice = app.notice.as_ref().expect("a notice");
        assert_eq!((notice.good, notice.title.as_str()), (false, "Could not open WMR tuner."));
        assert!(notice.details[0].contains("start-preview.sh could not be started"), "{:?}", notice.details);
    }

    #[test]
    fn only_the_plugged_in_headsets_tools_can_be_opened() {
        let (_dir, mut app) = app_on(with_tuner);

        assert!(run(app.update(Message::OpenTool("index-tool".into()))).is_empty());
        assert!(run(app.update(Message::OpenTool("nothing".into()))).is_empty());
        assert!(app.notice.is_none());
    }

    // ---- The headset's controllers ------------------------------------------

    use crate::view::controllers::NOT_PAIRED_HINT;
    use vinux_core::controllers::Link;
    use vinux_core::fixture::FakeController;

    /// A machine that can run VR, with the left controller paired but off and
    /// the right one connected and reporting its charge.
    fn left_controller_off(tree: &Tree) {
        fixture::hp_vr1000_ready(tree);
        fixture::bluetooth(
            tree,
            &[
                FakeController { connected: false, ..fixture::WMR_LEFT },
                FakeController { battery: Some(85), ..fixture::WMR_RIGHT },
            ],
        );
    }

    fn left_controller_unpaired(tree: &Tree) {
        fixture::hp_vr1000_ready(tree);
        fixture::bluetooth(
            tree,
            &[FakeController { paired: false, ..fixture::WMR_LEFT }, fixture::WMR_RIGHT],
        );
    }

    #[test]
    fn the_controllers_card_shows_each_controller_and_offers_what_fits() {
        let app = app_after(scan_of(left_controller_off), [Message::Go(Page::Controllers)]);
        let mut ui = window(&app);

        assert!(ui.find("1 of 2 connected").is_ok());
        assert!(ui.find("HP Windows Mixed Reality Headset (VR1000)").is_ok());
        assert!(ui.find("Left controller").is_ok());
        assert!(ui.find("Right controller").is_ok());
        assert!(ui.find("paired, not connected").is_ok());
        assert!(ui.find("85%").is_ok(), "the right one shows its charge");
        assert!(matches!(
            clicked(&app, "Connect").as_slice(),
            [Message::Controller(Hand::Left, Want::Connect)]
        ));
        assert!(matches!(
            clicked(&app, "Disconnect").as_slice(),
            [Message::Controller(Hand::Right, Want::Disconnect)]
        ));
    }

    #[test]
    fn a_controller_that_is_not_paired_says_where_to_pair_it() {
        let app = app_after(scan_of(left_controller_unpaired), [Message::Go(Page::Controllers)]);
        let mut ui = window(&app);

        assert!(ui.find("not paired with this PC").is_ok());
        assert!(ui.find(NOT_PAIRED_HINT).is_ok());
        assert!(ui.find("Connect").is_err(), "an unpaired controller cannot be connected from here");
        assert!(ui.find("Disconnect").is_ok(), "the right one, connected, still can be disconnected");
    }

    #[test]
    fn without_bluetoothctl_the_card_says_why_it_cannot_see_the_controllers() {
        let app = app_after(scan_of(fixture::hp_vr1000_ready), [Message::Go(Page::Controllers)]);
        let mut ui = window(&app);

        assert!(ui.find("Cannot see the controllers").is_ok());
        assert!(
            ui.find(
                "bluetoothctl is not installed, so vinux cannot see the controllers (it comes with BlueZ)"
            )
            .is_ok()
        );
    }

    #[test]
    fn without_a_headset_the_page_says_to_plug_one_in() {
        let app = app_after(scan_of(|_| {}), [Message::Go(Page::Controllers)]);
        let mut ui = window(&app);

        assert!(ui.find("No headset plugged in").is_ok());
        assert!(ui.find("Plug in a headset vinux knows to see its controllers.").is_ok());
        assert!(ui.find("Left controller").is_err());
    }

    #[test]
    fn a_headset_whose_recipe_lists_no_controllers_says_so() {
        let without = |tree: &Tree| {
            left_controller_off(tree);
            let builtin = include_str!("../../../devices/hp-vr1000.toml");
            let listed = "[[controller]]\nhand = \"left\"\nbluetooth_name = \"Motion controller - Left\"\n\n\
                          [[controller]]\nhand = \"right\"\nbluetooth_name = \"Motion controller - Right\"\n";
            assert!(builtin.contains(listed));
            let trimmed = builtin.replace(listed, "");
            tree.file("/home/vr/.config/vinux/devices/hp-vr1000.toml", &trimmed);
        };
        let app = app_after(scan_of(without), [Message::Go(Page::Controllers)]);
        let mut ui = window(&app);

        assert!(ui.find("No controllers to manage").is_ok());
        assert!(
            ui.find(
                "The HP Windows Mixed Reality Headset (VR1000) has no controllers vinux knows how to manage."
            )
            .is_ok()
        );
    }

    #[test]
    fn the_controllers_page_can_check_again() {
        let app = app_after(scan_of(left_controller_off), [Message::Go(Page::Controllers)]);

        assert!(matches!(clicked(&app, "Check again").as_slice(), [Message::Rescan]));
    }

    #[test]
    fn the_session_page_leaves_the_controllers_to_their_own_page() {
        let app = app_after(scan_of(left_controller_off), [Message::Go(Page::Session)]);

        assert!(window(&app).find("Left controller").is_err());
    }

    #[test]
    fn connecting_a_controller_connects_it_and_says_so() {
        let (dir, mut app) = app_on(left_controller_off);

        drive(&mut app, Message::Controller(Hand::Left, Want::Connect));

        assert_eq!(
            app.notice.as_ref().map(|notice| (notice.good, notice.title.as_str())),
            Some((true, "Connected the left controller."))
        );
        assert_eq!(
            fixture::bluetooth_asked(&Tree::new(dir.path())),
            format!("--timeout 15 connect {}\n", fixture::WMR_LEFT.address)
        );
        let links: Vec<Link> = app.scan.as_ref().unwrap().controllers.iter().map(|seen| seen.link).collect();
        assert_eq!(links, [Link::Connected, Link::Connected], "scanned again afterwards");
        assert_eq!(app.controller_busy, None);
        let _ = app.update(Message::Go(Page::Controllers));
        assert!(
            window(&app).find("Connected the left controller.").is_ok(),
            "said on the page it was asked on"
        );
    }

    #[test]
    fn a_connection_bluetooth_refuses_is_reported_with_its_answer() {
        let refusing = |tree: &Tree| {
            left_controller_off(tree);
            fixture::bluetooth_refuses(
                tree,
                "Failed to connect: org.bluez.Error.Failed br-connection-page-timeout",
            );
        };
        let (_dir, mut app) = app_on(refusing);

        drive(&mut app, Message::Controller(Hand::Left, Want::Connect));

        let notice = app.notice.as_ref().expect("a notice");
        assert_eq!((notice.good, notice.title.as_str()), (false, "Could not connect the left controller."));
        assert_eq!(
            notice.details,
            [
                "bluetoothctl connect failed: Failed to connect: org.bluez.Error.Failed br-connection-page-timeout"
            ]
        );
        assert_eq!(app.controller_busy, None);
    }

    #[test]
    fn while_a_controller_is_being_connected_its_button_waits_and_no_other_starts() {
        let (_dir, mut app) = app_on(left_controller_off);
        let _ = app.update(Message::Go(Page::Controllers));

        let started = app.update(Message::Controller(Hand::Left, Want::Connect));

        assert!(window(&app).find("Connecting…").is_ok());
        assert!(clicked(&app, "Connecting…").is_empty());
        assert!(clicked(&app, "Disconnect").is_empty(), "one request at a time");
        assert!(run(app.update(Message::Controller(Hand::Right, Want::Disconnect))).is_empty());
        drop(started);
    }

    #[test]
    fn a_request_a_controller_cannot_take_is_ignored() {
        let (dir, mut app) = app_on(left_controller_off);

        assert!(run(app.update(Message::Controller(Hand::Right, Want::Connect))).is_empty());
        assert!(run(app.update(Message::Controller(Hand::Left, Want::Disconnect))).is_empty());
        assert!(app.notice.is_none());
        assert_eq!(app.controller_busy, None);
        assert_eq!(fixture::bluetooth_asked(&Tree::new(dir.path())), "");
    }

    // ---- A runtime left running outside vinux -------------------------------

    /// A machine that could run VR but for a `monado-service` with id `pid`.
    fn with_stray(dir: &std::path::Path, pid: u32) -> Host {
        let tree = Tree::new(dir);
        let host = runnable(&tree);
        tree.file(&format!("/proc/{pid}/comm"), "monado-service\n");
        host
    }

    #[test]
    fn a_runtime_running_outside_vinux_can_be_stopped_from_the_overview() {
        let dir = tempfile::tempdir().unwrap();
        let app = app_after(Scan::of(&with_stray(dir.path(), 4242)), [Message::Go(Page::Home)]);
        let mut ui = window(&app);

        assert!(ui.find("VR cannot start yet").is_ok());
        assert!(
            ui.find("A VR runtime is already running outside vinux (monado-service, process 4242).").is_ok()
        );
        assert!(matches!(clicked(&app, "Stop monado-service").as_slice(), [Message::StopStray]));
        assert!(ui.find("Start VR").is_err(), "stopping it is the one thing to do");
    }

    #[test]
    fn nothing_is_offered_to_stop_when_something_else_stands_in_the_way() {
        let app = app_after(scan_of(fixture::hp_vr1000_fresh), [Message::Go(Page::Home)]);

        assert_eq!(app.scan.as_ref().unwrap().stray, None);
        assert!(window(&app).find("Stop monado-service").is_err());
        let mut idle = home_after([]);
        assert!(run(idle.update(Message::StopStray)).is_empty(), "nothing stray, nothing to stop");
    }

    #[test]
    fn stopping_the_stray_runtime_says_so_and_looks_again() {
        let mut runtime = std::process::Command::new("sh")
            .args(["-c", "trap 'exit 0' TERM; for _ in $(seq 400); do sleep 0.05; done"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let pid = runtime.id();
        let reaper = std::thread::spawn(move || runtime.wait().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::on(with_stray(dir.path(), pid));
        drive(&mut app, Message::Rescan);

        let task = app.update(Message::StopStray);

        let after = run(task);
        assert!(
            matches!(after.as_slice(), [Message::StrayStopped(program, Ok(1))] if program == "monado-service")
        );
        assert_eq!(reaper.join().unwrap().code(), Some(0), "it was asked to stop, and did");
        let next = run(app.update(after.into_iter().next().unwrap()));
        assert_eq!(
            app.notice.as_ref().map(|notice| (notice.good, notice.title.as_str(), notice.details.clone())),
            Some((true, "Stopped monado-service.", vec!["1 process stopped.".to_owned()]))
        );
        assert!(next.iter().any(|message| matches!(message, Message::Scanned(_))), "it looks again");
    }

    #[test]
    fn the_runtime_of_a_session_that_is_stopping_is_not_offered_as_stray() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App { program: Some("/usr/bin/vinux".into()), ..home_after([]) };
        let _ = app.update(vr(session::Message::Start));
        let _ = app.update(said(&Event::Ready { seconds: 0.9 }));
        let _ = app.update(vr(session::Message::Stop));
        assert_eq!(app.session.phase, Phase::Stopping);

        // While it shuts down, its runtime is still there for a scan to find.
        let _ = app.update(Message::Scanned(Box::new(Scan::of(&with_stray(dir.path(), 4242)))));

        assert!(window(&app).find("Stop monado-service").is_err(), "its own runtime is not a stray");
    }

    #[test]
    fn a_stray_that_could_not_be_stopped_is_reported() {
        let mut app = home_after([]);

        let _ =
            app.update(Message::StrayStopped("monado-service".into(), Err("Operation not permitted".into())));

        assert_eq!(notice_title(&app), Some("Could not stop monado-service."));
    }

    // ---- WayVR -------------------------------------------------------------

    fn wayvr_ready_scan() -> Scan {
        let mut scan = runnable_scan();
        scan.wayvr_blocked = None;
        scan
    }

    fn wayvr(message: wayvr::Message) -> Message {
        Message::Wayvr(message)
    }

    const WAYVR_ENDED: Message = Message::Wayvr(wayvr::Message::Line(Line::Ended));

    #[test]
    fn the_windows_card_says_whether_wayvr_can_be_opened() {
        let blocked = app_after(scan_of(fixture::hp_vr1000_fresh), [Message::Go(Page::Session)]);
        let mut ui = window(&blocked);

        assert!(ui.find("WayVR").is_ok());
        assert!(clicked(&blocked, "Open WayVR").is_empty(), "nothing stands in for a working session here");
    }

    #[test]
    fn opening_wayvr_runs_vinux_wayvr_and_can_be_closed() {
        let mut app = App { program: Some("/usr/bin/vinux".into()), ..app_after(wayvr_ready_scan(), []) };
        drive(&mut app, Message::Go(Page::Session));
        assert_eq!(app.wayvr_source(), None);

        assert!(matches!(clicked(&app, "Open WayVR").as_slice(), [Message::Wayvr(wayvr::Message::Open)]));
        drive(&mut app, wayvr(wayvr::Message::Open));

        let source = app.wayvr_source().expect("a command while it opens");
        assert_eq!(source.arguments, ["wayvr"]);
        assert!(window(&app).find("Opening…").is_ok());

        drive(&mut app, wayvr(wayvr::Message::Line(Line::Text("anything".into()))));
        assert!(window(&app).find("Open").is_ok());
        assert!(matches!(clicked(&app, "Close WayVR").as_slice(), [Message::Wayvr(wayvr::Message::Close)]));
    }

    #[test]
    fn closing_asks_whoever_opened_it() {
        let mut app = app_after(wayvr_ready_scan(), [wayvr(wayvr::Message::Open)]);

        let _ = app.update(wayvr(wayvr::Message::Close));

        assert_eq!(app.wayvr.phase, crate::wayvr::Phase::Closing);
    }

    #[test]
    fn when_wayvr_ends_the_machine_is_looked_at_again() {
        let mut app = app_after(wayvr_ready_scan(), [wayvr(wayvr::Message::Open)]);

        let task = app.update(WAYVR_ENDED);

        assert!(run(task).iter().any(|message| matches!(message, Message::Scanned(_))), "it rescans");
    }

    #[test]
    fn a_wayvr_that_could_not_be_closed_is_reported() {
        let mut app = home_after([]);

        let _ = app.update(Message::WayvrCloseAsked(Err("no such process".into())));

        assert_eq!(notice_title(&app), Some("WayVR could not be closed."));
    }

    #[test]
    fn opening_is_refused_while_blocked_and_closing_is_refused_while_closed() {
        let mut blocked = app_after(scan_of(fixture::hp_vr1000_fresh), []);
        let _ = blocked.update(wayvr(wayvr::Message::Open));
        assert_eq!(blocked.wayvr.phase, crate::wayvr::Phase::Closed);

        let mut idle = app_after(wayvr_ready_scan(), []);
        let task = idle.update(wayvr(wayvr::Message::Close));
        assert_eq!(idle.wayvr_source(), None);
        assert!(run(task).is_empty(), "idle, there is nothing to ask to close");
    }

    // ---- the live view ---------------------------------------------------

    use vinux_core::live::{FORMAT, Hello, Record, Space, State, Status};

    fn live(message: live::Message) -> Message {
        Message::Live(message)
    }

    fn hello(tracks_position: bool) -> Message {
        live(live::Message::Record(Record::Hello(Hello {
            format: FORMAT,
            runtime: "Monado(XRT)".into(),
            runtime_version: "25.1.0".into(),
            space: Space::Stage,
            tracks_position,
        })))
    }

    fn status(state: State, detail: &str) -> Message {
        live(live::Message::Record(Record::Status(Status { state, detail: detail.into() })))
    }

    /// The demo session, as the messages its stream would deliver.
    fn demo_session() -> impl Iterator<Item = Message> {
        fixture::live_session().into_iter().map(|record| live(live::Message::Record(record)))
    }

    /// An app with the live view open that has then received `messages`.
    fn live_after(messages: impl IntoIterator<Item = Message>) -> App {
        app_after(scan_of(fixture::hp_vr1000_ready), std::iter::once(Message::OpenLive).chain(messages))
    }

    /// The live view fills the window, so it is tried in one of the size
    /// the app opens with.
    const WINDOW: (f32, f32) = (1100.0, 800.0);

    fn window(app: &App) -> Simulator<'_, Message> {
        Simulator::with_size(Default::default(), WINDOW, app.view())
    }

    #[test]
    fn the_sidebar_leads_to_every_page_and_marks_the_one_shown() {
        let mut app = App::showing(scan_of(fixture::hp_vr1000_ready));
        let click = |app: &App, label: &str| {
            let mut ui = window(app);
            ui.click(label).unwrap();
            ui.into_messages().collect::<Vec<Message>>()
        };

        assert!(matches!(click(&app, "Home").as_slice(), [Message::Go(Page::Home)]));
        assert!(matches!(click(&app, "Session").as_slice(), [Message::Go(Page::Session)]));
        assert!(matches!(click(&app, "Controllers").as_slice(), [Message::Go(Page::Controllers)]));
        assert!(matches!(click(&app, "Live").as_slice(), [Message::OpenLive]));
        assert!(click(&app, "Doctor").is_empty(), "the page shown is not a place to go");

        let _ = app.update(Message::OpenLive);
        assert_eq!(app.screen, Screen::Live);
        assert!(click(&app, "Live").is_empty());
        assert!(matches!(click(&app, "Doctor").as_slice(), [Message::Go(Page::Doctor)]));

        let _ = app.update(Message::Go(Page::Doctor));
        assert_eq!(app.screen, Screen::Report);
        assert!(window(&app).find("Copy report").is_ok());
    }

    #[test]
    fn a_review_belongs_to_the_doctor_page() {
        let app = app_after(scan_of(FIXABLE), [Message::ReviewFix]);
        let mut ui = window(&app);

        ui.click("Doctor").unwrap();

        assert_eq!(ui.into_messages().count(), 0, "Doctor is where the review already is");
    }

    #[test]
    fn the_live_view_says_what_it_is_connected_to() {
        let connecting = live_after([]);
        assert!(window(&connecting).find("Connecting…").is_ok());

        let watching = live_after([hello(true)]);
        let mut ui = window(&watching);
        assert!(ui.find("Watching Monado(XRT) 25.1.0").is_ok());
        assert!(ui.find("Positions are in metres from the middle of the floor.").is_ok());
        assert!(ui.find(vinux_core::live::ROTATION_ONLY).is_err());
    }

    #[test]
    fn while_no_runtime_runs_it_says_it_is_waiting_and_for_what() {
        let app = live_after([status(State::Waiting, "No VR runtime is running. Start a VR session.")]);
        let mut ui = window(&app);

        assert!(ui.find("Waiting for a runtime").is_ok());
        assert!(ui.find("No VR runtime is running. Start a VR session.").is_ok());
        assert!(ui.find("Watch again").is_err(), "it is still trying by itself");
    }

    #[test]
    fn a_stream_that_stopped_says_why_and_can_be_started_again() {
        let mut app = live_after([
            status(State::Unsupported, "SteamVR cannot be watched from outside."),
            live(live::Message::Ended),
        ]);
        let before = app.live_attempt;
        let mut ui = window(&app);

        assert!(ui.find("Not watching").is_ok());
        assert!(ui.find("SteamVR cannot be watched from outside.").is_ok());
        ui.click("Watch again").unwrap();
        let clicked: Vec<Message> = ui.into_messages().collect();
        assert!(matches!(clicked.as_slice(), [Message::OpenLive]), "{clicked:?}");

        let _ = app.update(Message::OpenLive);
        assert_eq!(app.live_attempt, before + 1);
        assert!(window(&app).find("Connecting…").is_ok());
    }

    #[test]
    fn a_stream_that_ended_leaves_its_last_picture_as_it_was() {
        let app = live_after(demo_session().chain([live(live::Message::Ended)]));
        let mut ui = window(&app);

        assert!(ui.find("Not watching").is_ok());
        assert!(ui.find("The stream ended.").is_ok());
        assert!(ui.find("x +0.60   y +1.65   z +0.00 m").is_ok());
        assert!(ui.find("Tracked").is_ok());
        assert!(ui.find("Rotation only").is_err(), "positions that were tracked still read as tracked");
    }

    #[test]
    fn a_runtime_that_tracks_rotation_only_is_called_that() {
        let frame = fixture::live_session().swap_remove(1);
        let app = live_after([hello(false), live(live::Message::Record(frame))]);
        let mut ui = window(&app);

        assert!(ui.find(vinux_core::live::ROTATION_ONLY).is_ok());
        assert!(ui.find("Rotation only").is_ok());
        assert!(ui.find("Tracked").is_err());
    }

    #[test]
    fn every_device_is_listed_with_where_it_is_and_how_it_is_turned() {
        let app = live_after(demo_session());
        let mut ui = window(&app);

        for name in ["HP Windows Mixed Reality Headset", "WMR Left Controller", "WMR Right Controller"] {
            assert!(ui.find(name).is_ok(), "{name}");
        }
        // The walk ends where it began: 0.6 m to the right, facing forward.
        assert!(ui.find("x +0.60   y +1.65   z +0.00 m").is_ok());
        assert!(ui.find("yaw +0.0°   pitch +0.0°   roll +0.0°").is_ok());
        assert!(ui.find("Tracked").is_ok());
    }

    #[test]
    fn a_device_that_lost_its_position_is_flagged() {
        let until_the_loss = demo_session().take(1 + 70);
        let app = live_after(until_the_loss);
        let mut ui = window(&app);

        assert!(ui.find("Position lost").is_ok());
        assert!(ui.find("WMR Left Controller lost position tracking").is_ok());
    }

    #[test]
    fn what_happened_is_logged_with_its_time_newest_at_the_top() {
        let app = live_after(demo_session());
        let mut ui = window(&app);

        let mut position = |text: &str| ui.find(text).unwrap().bounds().y;
        let lost = position("WMR Left Controller lost position tracking");
        let regained = position("WMR Left Controller has position tracking again");
        let appeared = position("WMR Right Controller appeared");
        assert!(regained < lost && lost < appeared, "{regained} {lost} {appeared}");
        assert!(ui.find("2.0 s").is_ok(), "when the position was lost");
    }

    #[test]
    fn before_anything_happens_the_lists_say_so() {
        let app = live_after([]);
        let mut ui = window(&app);

        assert!(ui.find("No devices yet.").is_ok());
        assert!(ui.find("Nothing has happened yet.").is_ok());
    }

    #[test]
    fn the_view_can_be_paused_and_resumed() {
        let mut app = live_after([hello(true)]);

        let mut ui = window(&app);
        ui.click("Pause").unwrap();
        let clicked: Vec<Message> = ui.into_messages().collect();
        assert!(matches!(clicked.as_slice(), [Message::Live(live::Message::Pause(true))]), "{clicked:?}");

        let _ = app.update(live(live::Message::Pause(true)));
        let mut ui = window(&app);
        assert!(ui.find("Pause").is_err());
        ui.click("Resume").unwrap();
        let clicked: Vec<Message> = ui.into_messages().collect();
        assert!(matches!(clicked.as_slice(), [Message::Live(live::Message::Pause(false))]), "{clicked:?}");
    }

    #[test]
    fn a_paused_view_says_that_the_picture_is_held() {
        let running = live_after([hello(true)]);
        let paused = live_after([hello(true), live(live::Message::Pause(true))]);
        let held = "Paused. The picture holds still; the log goes on.";

        assert!(window(&running).find(held).is_err());
        assert!(window(&paused).find(held).is_ok());
    }

    #[test]
    fn the_view_buttons_point_the_camera() {
        let mut app = live_after([hello(true)]);
        let buttons =
            [("Room", live::Preset::Room), ("Top", live::Preset::Top), ("Side", live::Preset::Side)];

        for (label, preset) in buttons {
            let mut ui = window(&app);
            ui.click(label).unwrap();
            let clicked: Vec<Message> = ui.into_messages().collect();
            assert!(
                matches!(clicked.as_slice(), [Message::Live(live::Message::Look(looked))] if *looked == preset),
                "{label}: {clicked:?}"
            );
        }

        let _ = app.update(live(live::Message::Look(live::Preset::Top)));
        assert_eq!(app.live.camera, live::Preset::Top.camera());
    }

    #[test]
    fn opening_the_live_view_again_starts_a_new_stream_and_keeps_the_camera() {
        let mut app = live_after(demo_session().chain([live(live::Message::Look(live::Preset::Side))]));
        let first = app.live_attempt;

        let _ = app.update(Message::Cancel);
        let _ = app.update(Message::OpenLive);

        assert_eq!(app.live_attempt, first + 1);
        assert_eq!(app.live.link, live::Link::Connecting);
        assert!(app.live.frame.is_none() && app.live.events.is_empty());
        assert_eq!(app.live.camera, live::Preset::Side.camera());
    }

    #[test]
    fn the_stream_is_read_only_while_the_live_view_is_open() {
        let program = PathBuf::from("/usr/bin/vinux");
        let mut app =
            App { program: Some(program.clone()), ..App::showing(scan_of(fixture::hp_vr1000_ready)) };
        assert_eq!(app.live_source(), None);

        let _ = app.update(Message::OpenLive);
        let first = app.live_source().expect("a stream while the view is open");
        assert_eq!(
            (first.program.clone(), first.arguments.clone()),
            (program, vec!["live".into(), "--json".into()])
        );

        let _ = app.update(Message::Go(Page::Home));
        assert_eq!(app.live_source(), None);

        let _ = app.update(Message::OpenLive);
        assert_ne!(app.live_source(), Some(first), "a new visit is a new stream");
    }

    #[test]
    fn the_app_opens_on_the_overview_or_straight_into_the_live_view() {
        let (at_home, _scan) = App::boot(Start::Home);
        let (watching, _scan) = App::boot(Start::Live);

        assert_eq!(at_home.screen, Screen::Home);
        assert_eq!(at_home.live_source(), None);
        assert_eq!(watching.screen, Screen::Live);
        assert!(watching.live_source().is_some(), "it runs itself to get the stream");
    }

    #[test]
    fn without_a_program_to_run_there_is_no_stream_to_read() {
        let app = live_after([]);

        assert_eq!(app.live_source(), None);
    }

    /// Renders the main states to PNG for a visual check:
    /// `cargo test -p vinux-gui -- --ignored snapshots`, then look in `$TMPDIR/vinux-snapshots`.
    #[test]
    #[ignore = "writes images for a human to look at"]
    fn snapshots() {
        let dir = std::env::temp_dir().join("vinux-snapshots");
        let _ = std::fs::remove_dir_all(&dir);
        let refused = Err("Administrator rights were not granted. Nothing was changed.".to_owned());
        let states = [
            ("no-headset", app_after(scan_of(|_| {}), [])),
            ("fresh", app_after(scan_of(fixture::hp_vr1000_fresh), [])),
            ("ready", app_after(scan_of(fixture::hp_vr1000_ready), [])),
            ("unconfigured", app_after(scan_of(FIXABLE), [])),
            ("review-fix", app_after(scan_of(FIXABLE), [Message::ReviewFix, Message::IncludeOptional(true)])),
            ("working", app_after(scan_of(FIXABLE), [Message::ReviewFix, Message::Apply])),
            (
                "applied",
                app_after(
                    scan_after_fixing(FIXABLE),
                    [Message::Finished(Job::Fix, Ok(vec![done("a"), done("b"), done("c")]))],
                ),
            ),
            ("refused", app_after(scan_of(FIXABLE), [Message::Finished(Job::Fix, refused)])),
            ("review-undo", app_after(scan_after_fixing(FIXABLE), [Message::ReviewUndo])),
        ];

        let look = |preset| live(live::Message::Look(preset));
        let waiting =
            status(State::Waiting, "No VR runtime is running. Start a VR session and this picks it up.");
        let stopped = status(State::Unsupported, "This runtime cannot be watched from outside.");
        let live_states = [
            ("live-connecting", live_after([])),
            ("live-watching", live_after(demo_session().take(1 + 100))),
            ("live-position-lost", live_after(demo_session().take(1 + 70))),
            ("live-jumped", live_after(demo_session().take(1 + 124))),
            ("live-top", live_after(demo_session().take(1 + 100).chain([look(live::Preset::Top)]))),
            ("live-side", live_after(demo_session().take(1 + 100).chain([look(live::Preset::Side)]))),
            (
                "live-rotation-only",
                live_after([hello(false)].into_iter().chain(demo_session().skip(1).take(30))),
            ),
            (
                "live-paused",
                live_after(demo_session().take(1 + 100).chain([live(live::Message::Pause(true))])),
            ),
            ("live-waiting", live_after([waiting])),
            ("live-stopped", live_after([stopped, live(live::Message::Ended)])),
        ];

        let running = [
            said(&Event::Log { line: "INFO [wmr] headset found".into() }),
            said(&Event::Ready { seconds: 0.9 }),
        ];
        let crashed = [
            said(&Event::Log { line: "ERROR [wmr] controller did not answer".into() }),
            said(&Event::Failed {
                reason: "monado-service stopped by itself before it was ready (exit status: 1).".into(),
            }),
            ENDED,
        ];
        let start = || std::iter::once(vr(session::Message::Start));
        let dashboard = [
            ("home", home_after([])),
            ("home-running", home_after(start().chain(running.clone()).chain([Message::Go(Page::Home)]))),
            ("home-blocked", app_after(scan_of(fixture::hp_vr1000_fresh), [Message::Go(Page::Home)])),
            ("home-no-headset", app_after(scan_of(|_| {}), [Message::Go(Page::Home)])),
            ("session-off", home_after([Message::Go(Page::Session)])),
            ("session-running", home_after(start().chain(running.clone()))),
            ("session-failed", home_after(start().chain(crashed))),
            ("session-restart-pending", {
                let (_dir, _owner, mut app) = watching_a_session_started_elsewhere();
                drive(&mut app, pick("room-scale"));
                app
            }),
            ("session-wayvr-open", {
                let mut app = app_after(wayvr_ready_scan(), start().chain(running.clone()));
                let _ = app.update(wayvr(wayvr::Message::Open));
                let _ = app.update(wayvr(wayvr::Message::Line(Line::Text("anything".into()))));
                app
            }),
            ("controllers", app_after(scan_of(left_controller_off), [Message::Go(Page::Controllers)])),
            (
                "controllers-no-bluetoothctl",
                app_after(scan_of(fixture::hp_vr1000_ready), [Message::Go(Page::Controllers)]),
            ),
            ("doctor", app_after(scan_of(FIXABLE), [])),
            ("review", app_after(scan_of(FIXABLE), [Message::ReviewFix, Message::IncludeOptional(true)])),
        ];
        let live_states = live_states.into_iter().chain(dashboard);

        let pages = states.into_iter().map(|(name, app)| (name, app, (980.0, 2400.0)));
        let windows = live_states.into_iter().map(|(name, app)| (name, app, WINDOW));
        for (name, app, size) in pages.chain(windows) {
            let mut ui = Simulator::with_size(Default::default(), size, app.view());
            let snapshot = ui.snapshot(&app.theme()).expect("snapshot");
            assert!(snapshot.matches_image(dir.join(format!("{name}.png"))).expect("write image"));
        }
    }
}
