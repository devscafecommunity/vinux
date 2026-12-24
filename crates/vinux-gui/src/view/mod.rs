//! The window contents, drawn from the app's state.

mod live;
mod report;
mod review;
mod widgets;

use iced::widget::{column, container, row, scrollable, space, text};
use iced::{Alignment, Fill};

#[cfg(test)]
pub(crate) use report::{by_severity, fix_offer, vinux_can_fix};
#[cfg(test)]
pub(crate) use widgets::code_spans;
use widgets::{BOLD, El, action, hero_card};

use crate::app::{App, Message, Screen};
use crate::style;

/// Width the content is laid out in, so lines stay readable on wide windows.
const CONTENT_WIDTH: f32 = 860.0;

pub fn view(app: &App) -> El<'_> {
    let body = match (&app.screen, &app.scan) {
        (Screen::Live, _) => live::view(&app.live),
        (_, None) => page(hero_card(style::TEXT_FAINT, "Checking this machine…", Vec::new(), Vec::new())),
        (Screen::Report, Some(scan)) => page(report::view(scan, app.notice.as_ref())),
        (Screen::ReviewFix { plan, include_optional }, _) => page(review::fix(plan, *include_optional)),
        (Screen::ReviewUndo { applied }, _) => page(review::undo(applied)),
        (Screen::Working(_), _) => page(review::working()),
    };

    container(column![header(app), body]).style(style::window).width(Fill).height(Fill).into()
}

/// A screen that reads from top to bottom: a column of readable width that
/// scrolls. The live view is the one screen that fills the window instead.
fn page(body: El<'_>) -> El<'_> {
    let column_of_text = container(container(body).max_width(CONTENT_WIDTH)).center_x(Fill).padding([8, 24]);
    scrollable(column![column_of_text, space().height(24)]).height(Fill).into()
}

/// The bar above every screen. Its buttons belong to the screen below it.
fn header(app: &App) -> El<'_> {
    let scan = app.scan.as_ref().filter(|_| app.screen == Screen::Report);
    let undo = scan
        .filter(|scan| !scan.applied.is_empty())
        .map(|_| action("Undo changes", style::tool, Some(Message::ReviewUndo)));
    let copy_label = if app.copied { "Copied" } else { "Copy report" };
    let copy = scan.map(|_| action(copy_label, style::tool, Some(Message::CopyReport)));
    let live = scan.map(|_| action("Live view", style::tool, Some(Message::OpenLive)));
    let back = (app.screen == Screen::Live)
        .then(|| action("Back to the report", style::tool, Some(Message::Cancel)));

    container(
        row![
            text("vinux").size(20).font(BOLD),
            text("VR on Linux, old headsets included").size(13).color(style::TEXT_DIM),
            space::horizontal(),
        ]
        .push(undo)
        .push(copy)
        .push(live)
        .push(back)
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .padding([14, 24])
    .height(60)
    .into()
}
