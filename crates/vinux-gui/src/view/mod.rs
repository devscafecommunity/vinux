//! The window contents, drawn from the app's state.

pub(crate) mod controllers;
mod home;
mod live;
mod report;
mod review;
pub(crate) mod session;
mod widgets;

use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Alignment, Fill};

#[cfg(test)]
pub(crate) use report::{by_severity, fix_offer, vinux_can_fix};
#[cfg(test)]
pub(crate) use widgets::code_spans;
use widgets::{BOLD, El, action, hero_card};

use crate::app::{App, Message, Page, Scan, Screen};
use crate::session::Status;
use crate::style;

/// Width the content is laid out in, so lines stay readable on wide windows.
const CONTENT_WIDTH: f32 = 860.0;

/// Width of the bar that leads to every page.
const SIDEBAR_WIDTH: f32 = 196.0;

pub fn view(app: &App) -> El<'_> {
    let status = app.vr_status();
    let body = match (&app.screen, &app.scan) {
        (Screen::Live, _) => live::view(&app.live),
        (_, None) => page(hero_card(style::TEXT_FAINT, "Checking this machine…", Vec::new(), Vec::new())),
        (Screen::Home, Some(scan)) => page(home::view(scan, &app.session, &status)),
        (Screen::Session, Some(scan)) => {
            page(session::view(scan, &app.session, &status, &app.wayvr_status(), app.notice.as_ref()))
        }
        (Screen::Controllers, Some(scan)) => {
            page(controllers::view(scan, app.controller_busy, app.notice.as_ref()))
        }
        (Screen::Report, Some(scan)) => {
            page(column![report_tools(app, scan), report::view(scan, app.notice.as_ref())].spacing(12).into())
        }
        (Screen::ReviewFix { plan, include_optional }, _) => page(review::fix(plan, *include_optional)),
        (Screen::ReviewUndo { applied }, _) => page(review::undo(applied)),
        (Screen::Working(_), _) => page(review::working()),
    };

    container(row![sidebar(app, &status), body]).style(style::window).width(Fill).height(Fill).into()
}

/// A screen that reads from top to bottom: a column of readable width that
/// scrolls. The live view is the one screen that fills the window instead.
fn page(body: El<'_>) -> El<'_> {
    let column_of_text = container(container(body).max_width(CONTENT_WIDTH)).center_x(Fill).padding([24, 24]);
    scrollable(column![column_of_text, space().height(24)]).height(Fill).into()
}

/// The places the sidebar leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Home,
    Doctor,
    Live,
    Session,
    Controllers,
}

impl Place {
    const ALL: [(Self, &'static str); 5] = [
        (Self::Home, "Home"),
        (Self::Doctor, "Doctor"),
        (Self::Live, "Live"),
        (Self::Session, "Session"),
        (Self::Controllers, "Controllers"),
    ];

    /// Where a screen belongs. Reviewing and applying fixes is the doctor's.
    const fn of(screen: &Screen) -> Self {
        match screen {
            Screen::Home => Self::Home,
            Screen::Live => Self::Live,
            Screen::Session => Self::Session,
            Screen::Controllers => Self::Controllers,
            Screen::Report | Screen::ReviewFix { .. } | Screen::ReviewUndo { .. } | Screen::Working(_) => {
                Self::Doctor
            }
        }
    }

    const fn go(self) -> Message {
        match self {
            Self::Home => Message::Go(Page::Home),
            Self::Doctor => Message::Go(Page::Doctor),
            Self::Live => Message::OpenLive,
            Self::Session => Message::Go(Page::Session),
            Self::Controllers => Message::Go(Page::Controllers),
        }
    }
}

/// Whether VR is on, in two words, for the foot of the sidebar.
const fn vr_in_short(status: &Status<'_>) -> (&'static str, iced::Color) {
    match status {
        Status::Off | Status::Blocked(_) | Status::Failed(_) => ("VR off", style::TEXT_FAINT),
        Status::Starting => ("VR starting", style::INFO),
        Status::Running | Status::RunningElsewhere(_) => ("VR on", style::OK),
        Status::Stopping => ("VR stopping", style::INFO),
    }
}

/// The bar that leads to every page. The page shown is marked and is not a
/// place to go.
fn sidebar<'a>(app: &App, status: &Status<'_>) -> El<'a> {
    let here = Place::of(&app.screen);
    let places = Place::ALL.map(|(place, label)| {
        let (look, go): (fn(&iced::Theme, button::Status) -> button::Style, _) =
            if place == here { (style::place_here, None) } else { (style::place, Some(place.go())) };
        button(text(label).size(14)).width(Fill).padding([9, 14]).style(look).on_press_maybe(go).into()
    });
    let brand = column![
        text("vinux").size(22).font(BOLD),
        text("VR on Linux, old headsets included").size(12).color(style::TEXT_DIM),
    ]
    .spacing(4);
    let (vr, tint) = vr_in_short(status);
    let foot =
        row![container(space().width(8).height(8)).style(style::swatch(tint)), text(vr).size(12).color(tint)]
            .spacing(8)
            .align_y(Alignment::Center);

    container(
        column![brand, space().height(18)]
            .extend(places)
            .push(space::vertical())
            .push(foot)
            .spacing(4)
            .padding([20, 12]),
    )
    .width(SIDEBAR_WIDTH)
    .height(Fill)
    .style(style::sidebar)
    .into()
}

/// What can be done with the report: undo what vinux changed, and copy it.
fn report_tools<'a>(app: &App, scan: &Scan) -> El<'a> {
    let undo =
        (!scan.applied.is_empty()).then(|| action("Undo changes", style::tool, Some(Message::ReviewUndo)));
    let copy_label = if app.copied { "Copied" } else { "Copy report" };
    let copy = action(copy_label, style::tool, Some(Message::CopyReport));

    row![space::horizontal()].push(undo).push(copy).spacing(12).align_y(Alignment::Center).into()
}
