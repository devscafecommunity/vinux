//! Application state and how it changes.

use std::time::Duration;

use iced::{Element, Subscription, Task, Theme};
use vinux_core::doctor::{self, Report};
use vinux_core::{Host, render};

use crate::{style, view};

/// How often the machine is checked again, so plugging a headset in or fixing
/// a problem shows up without pressing anything.
const RESCAN_EVERY: Duration = Duration::from_secs(3);

pub struct App {
    /// The latest report; `None` until the first scan returns.
    pub(crate) report: Option<Report>,
    /// Whether the report shown has been copied to the clipboard.
    pub(crate) copied: bool,
}

#[derive(Debug, Clone)]
pub enum Message {
    /// Time to look at the machine again.
    Rescan,
    /// A scan finished.
    Scanned(Report),
    /// Put the report on the clipboard as text.
    CopyReport,
}

/// Runs the doctor off the UI thread.
fn scan() -> Task<Message> {
    Task::perform(async { doctor::run(&Host::live()) }, Message::Scanned)
}

impl App {
    pub fn boot() -> (Self, Task<Message>) {
        (Self { report: None, copied: false }, scan())
    }

    /// An app already showing `report`, for tests and previews.
    pub fn showing(report: Report) -> Self {
        Self { report: Some(report), copied: false }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Rescan => scan(),
            Message::Scanned(report) => self.show(report),
            Message::CopyReport => self.copy_report(),
        }
    }

    /// Takes a fresh report. An identical one changes nothing, so the view
    /// stays still between scans.
    fn show(&mut self, report: Report) -> Task<Message> {
        if self.report.as_ref() != Some(&report) {
            self.report = Some(report);
            self.copied = false;
        }
        Task::none()
    }

    fn copy_report(&mut self) -> Task<Message> {
        let Some(report) = &self.report else { return Task::none() };
        self.copied = true;
        iced::clipboard::write(render::text(report, false))
    }

    pub fn view(&self) -> Element<'_, Message> {
        view::view(self)
    }

    pub fn theme(&self) -> Theme {
        style::theme()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        iced::time::every(RESCAN_EVERY).map(|_| Message::Rescan)
    }
}

#[cfg(test)]
mod tests {
    use iced_test::simulator::Simulator;
    use vinux_core::fixture::{self, ENV, Tree};

    use super::*;

    /// Builds a fixture machine.
    type Setup = fn(&Tree);

    /// The report for a fixture machine built by `setup`.
    fn report(setup: Setup) -> Report {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        setup(&tree);
        doctor::run(&tree.host(ENV))
    }

    fn simulator(app: &App) -> Simulator<'_, Message> {
        Simulator::with_size(Default::default(), (980.0, 2400.0), app.view())
    }

    #[test]
    fn shows_the_verdict_and_how_to_fix_what_is_broken() {
        let app = App::showing(report(fixture::hp_vr1000_fresh));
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
        let app = App::showing(report(fixture::hp_vr1000_ready));
        let mut ui = simulator(&app);

        assert!(ui.find("Ready").is_ok());
        assert!(
            ui.find("Monado is the OpenXR runtime that carries the WMR driver for this headset.").is_err()
        );
    }

    #[test]
    fn a_suggestion_is_labelled_optional_not_as_something_to_fix() {
        let app = App::showing(report(fixture::hp_vr1000_ready));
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
        let app = App::showing(report(fixture::hp_vr1000_ready));
        let mut ui = simulator(&app);

        assert!(ui.find("Controllers are rotation-only").is_ok());
        assert!(ui.find("Run rotation-only by starting Monado with WMR_SLAM=0.").is_ok());
    }

    #[test]
    fn without_a_headset_it_says_what_to_do_and_what_it_knows() {
        let app = App::showing(report(|_| {}));
        let mut ui = simulator(&app);

        assert!(ui.find("No known headset is plugged in").is_ok());
        assert!(ui.find("Plug the headset in and power it. vinux looks again every few seconds.").is_ok());
        assert!(ui.find("HP Windows Mixed Reality Headset (VR1000)").is_ok());
    }

    #[test]
    fn before_the_first_scan_it_says_it_is_checking() {
        let (app, _scan) = App::boot();
        let mut ui = simulator(&app);

        assert!(ui.find("Checking this machine…").is_ok());
    }

    #[test]
    fn the_copy_button_asks_for_the_report_to_be_copied() {
        let app = App::showing(report(fixture::hp_vr1000_fresh));
        let mut ui = simulator(&app);

        ui.click("Copy report").unwrap();

        assert!(ui.into_messages().any(|message| matches!(message, Message::CopyReport)));
    }

    #[test]
    fn copying_is_acknowledged_until_the_report_changes() {
        let fresh = report(fixture::hp_vr1000_fresh);
        let mut app = App::showing(fresh.clone());

        let _ = app.update(Message::CopyReport);
        assert!(simulator(&app).find("Copied").is_ok());

        let _ = app.update(Message::Scanned(fresh));
        assert!(app.copied, "an identical scan keeps the acknowledgement");

        let _ = app.update(Message::Scanned(report(fixture::hp_vr1000_ready)));
        assert!(!app.copied);
        assert!(simulator(&app).find("Ready").is_ok());
    }

    #[test]
    fn problems_are_listed_before_checks_that_pass() {
        let fresh = report(fixture::hp_vr1000_fresh);

        let order: Vec<_> = view::by_severity(&fresh.headsets[0].findings).iter().map(|f| f.status).collect();

        let mut sorted = order.clone();
        sorted.sort_by(|a, b| b.cmp(a));
        assert_eq!(order, sorted);
        assert_eq!(order.first(), Some(&vinux_core::check::Status::Fail));
    }

    /// Renders the main states to PNG for a visual check:
    /// `cargo test -p vinux-gui -- --ignored snapshots`, then look in `$TMPDIR/vinux-snapshots`.
    #[test]
    #[ignore = "writes images for a human to look at"]
    fn snapshots() {
        let dir = std::env::temp_dir().join("vinux-snapshots");
        let _ = std::fs::remove_dir_all(&dir);
        let states: [(&str, Setup); 3] = [
            ("no-headset", |_| {}),
            ("fresh", fixture::hp_vr1000_fresh),
            ("ready", fixture::hp_vr1000_ready),
        ];

        for (name, setup) in states {
            let app = App::showing(report(setup));
            let mut ui = simulator(&app);
            let snapshot = ui.snapshot(&app.theme()).expect("snapshot");
            assert!(snapshot.matches_image(dir.join(format!("{name}.png"))).expect("write image"));
        }
    }
}
