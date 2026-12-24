//! Application state and how it changes.

use std::path::PathBuf;
use std::time::Duration;

use iced::{Element, Subscription, Task, Theme};
use vinux_core::doctor::{self, Report};
use vinux_core::fix::{self, Applied, Outcome, Plan, Prompt, Request};
use vinux_core::{Host, render};

use crate::{live, style, view};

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
}

impl Scan {
    pub fn of(host: &Host) -> Self {
        Self { report: doctor::run(host), plan: fix::plan(host), applied: fix::journal(host) }
    }
}

/// What the window opens on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Start {
    /// The doctor's report.
    #[default]
    Report,
    /// The live view, already watching.
    Live,
}

impl Start {
    /// What has to happen before the window shows what it was opened for.
    const fn opening(self) -> Option<Message> {
        match self {
            Self::Report => None,
            Self::Live => Some(Message::OpenLive),
        }
    }
}

/// What the window is showing.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Screen {
    Report,
    /// The changes about to be made. The plan is the one the user is reading:
    /// later scans do not alter it.
    ReviewFix {
        plan: Plan,
        include_optional: bool,
    },
    /// The changes about to be undone.
    ReviewUndo {
        applied: Vec<Applied>,
    },
    /// Waiting for the password prompt and the changes behind it.
    Working(Job),
    /// The room as the runtime sees it, while it runs.
    Live,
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
    /// The vinux binary, which the live view runs to get its stream. `None`
    /// leaves the stream to whoever sends [`Message::Live`].
    live_program: Option<PathBuf>,
    /// How many times the live view has asked for its stream.
    live_attempt: u32,
}

#[derive(Debug, Clone)]
pub enum Message {
    /// Time to look at the machine again.
    Rescan,
    /// A scan finished.
    Scanned(Scan),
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
}

/// Looks at the machine off the UI thread.
fn scan(host: &Host) -> Task<Message> {
    let host = host.clone();
    Task::perform(async move { Scan::of(&host) }, Message::Scanned)
}

/// Runs a job off the UI thread. This is where the password prompt appears.
fn carry_out(host: &Host, job: Job, request: Request) -> Task<Message> {
    let host = host.clone();
    let run =
        async move { fix::perform(&host, &request, Prompt::Desktop).map_err(|error| error.to_string()) };
    Task::perform(run, move |result| Message::Finished(job, result))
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
        let mut app = Self { live_program: std::env::current_exe().ok(), ..Self::on(Host::live()) };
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
            live_program: None,
            live_attempt: 0,
        }
    }

    /// An app already showing `scan`, for tests and previews.
    pub fn showing(scan: Scan) -> Self {
        Self { scan: Some(scan), ..Self::on(Host::live()) }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Rescan => scan(&self.host),
            Message::Scanned(scan) => self.show(scan),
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
        }
    }

    /// Takes a fresh scan. An identical one changes nothing, so the view
    /// stays still between scans.
    fn show(&mut self, scan: Scan) -> Task<Message> {
        if self.scan.as_ref() != Some(&scan) {
            self.scan = Some(scan);
            self.copied = false;
        }
        Task::none()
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

    pub fn view(&self) -> Element<'_, Message> {
        view::view(self)
    }

    pub fn theme(&self) -> Theme {
        style::theme()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let rescan = iced::time::every(RESCAN_EVERY).map(|_| Message::Rescan);
        let stream = self
            .live_source()
            .map(|source| Subscription::run_with(source, live::Feed::start).map(Message::Live));
        Subscription::batch(std::iter::once(rescan).chain(stream))
    }

    /// The stream the live view should be reading right now: its own, for
    /// as long as it is open. Leaving the view drops the stream, which stops
    /// the process behind it.
    pub(crate) fn live_source(&self) -> Option<live::Source> {
        let program = self.live_program.clone().filter(|_| self.screen == Screen::Live)?;
        Some(live::Source { program, attempt: self.live_attempt })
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
        let (app, _scan) = App::boot(Start::Report);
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

        let _ = app.update(Message::Scanned(fresh));
        assert!(app.copied, "an identical scan keeps the acknowledgement");

        let _ = app.update(Message::Scanned(scan_of(fixture::hp_vr1000_ready)));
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
            [Message::ReviewFix, Message::Scanned(scan_of(fixture::hp_vr1000_ready))],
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
    fn the_report_leads_to_the_live_view_and_back() {
        let mut app = App::showing(scan_of(fixture::hp_vr1000_ready));

        let mut ui = simulator(&app);
        ui.click("Live view").unwrap();
        let clicked: Vec<Message> = ui.into_messages().collect();
        assert!(matches!(clicked.as_slice(), [Message::OpenLive]), "{clicked:?}");

        let _ = app.update(Message::OpenLive);
        assert_eq!(app.screen, Screen::Live);
        let mut ui = window(&app);
        assert!(ui.find("Live view").is_err() && ui.find("Copy report").is_err());
        ui.click("Back to the report").unwrap();
        let clicked: Vec<Message> = ui.into_messages().collect();
        assert!(matches!(clicked.as_slice(), [Message::Cancel]), "{clicked:?}");

        let _ = app.update(Message::Cancel);
        assert_eq!(app.screen, Screen::Report);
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
            App { live_program: Some(program.clone()), ..App::showing(scan_of(fixture::hp_vr1000_ready)) };
        assert_eq!(app.live_source(), None);

        let _ = app.update(Message::OpenLive);
        let first = app.live_source().expect("a stream while the view is open");
        assert_eq!(first.program, program);

        let _ = app.update(Message::Cancel);
        assert_eq!(app.live_source(), None);

        let _ = app.update(Message::OpenLive);
        assert_ne!(app.live_source(), Some(first), "a new visit is a new stream");
    }

    #[test]
    fn the_app_can_open_straight_into_the_live_view() {
        let (on_the_report, _scan) = App::boot(Start::Report);
        let (watching, _scan) = App::boot(Start::Live);

        assert_eq!(on_the_report.screen, Screen::Report);
        assert_eq!(on_the_report.live_source(), None);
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

        let pages = states.into_iter().map(|(name, app)| (name, app, (980.0, 2400.0)));
        let windows = live_states.into_iter().map(|(name, app)| (name, app, WINDOW));
        for (name, app, size) in pages.chain(windows) {
            let mut ui = Simulator::with_size(Default::default(), size, app.view());
            let snapshot = ui.snapshot(&app.theme()).expect("snapshot");
            assert!(snapshot.matches_image(dir.join(format!("{name}.png"))).expect("write image"));
        }
    }
}
