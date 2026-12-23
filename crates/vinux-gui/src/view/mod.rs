//! The window contents, drawn from the app's state.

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
        (_, None) => hero_card(style::TEXT_FAINT, "Checking this machine…", Vec::new(), Vec::new()),
        (Screen::Report, Some(scan)) => report::view(scan, app.notice.as_ref()),
        (Screen::ReviewFix { plan, include_optional }, _) => review::fix(plan, *include_optional),
        (Screen::ReviewUndo { applied }, _) => review::undo(applied),
        (Screen::Working(_), _) => review::working(),
    };
    let page = container(container(body).max_width(CONTENT_WIDTH)).center_x(Fill).padding([8, 24]);

    container(column![header(app), scrollable(column![page, space().height(24)]).height(Fill)])
        .style(style::window)
        .width(Fill)
        .height(Fill)
        .into()
}

/// The bar above every screen. Its buttons act on the report, so they are
/// only there while the report is.
fn header(app: &App) -> El<'_> {
    let scan = app.scan.as_ref().filter(|_| app.screen == Screen::Report);
    let undo = scan
        .filter(|scan| !scan.applied.is_empty())
        .map(|_| action("Undo changes", style::tool, Some(Message::ReviewUndo)));
    let copy_label = if app.copied { "Copied" } else { "Copy report" };
    let copy = scan.map(|_| action(copy_label, style::tool, Some(Message::CopyReport)));

    container(
        row![
            text("vinux").size(20).font(BOLD),
            text("VR on Linux, old headsets included").size(13).color(style::TEXT_DIM),
            space::horizontal(),
        ]
        .push(undo)
        .push(copy)
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .padding([14, 24])
    .height(60)
    .into()
}
