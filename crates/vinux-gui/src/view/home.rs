//! The overview: the headset, whether VR runs, and the way to everything else.

use iced::Fill;
use iced::widget::{column, container, row, text};
use vinux_core::check::Status as Check;
use vinux_core::doctor::Report;

use super::session::status_card;
use super::widgets::{El, SEMIBOLD, action, card, dim};
use crate::app::{Message, Page, Scan, counted};
use crate::session::{Session, Status};
use crate::style;

const WHAT_LIVE_IS: &str = "Where the runtime says the headset and the controllers are, as it happens.";
const WHAT_A_SESSION_HAS: &str = "The mode VR starts in, and what the runtime writes.";

/// Tiles are as tall as each other, whatever they have to say.
const TILE_HEIGHT: f32 = 178.0;

/// The headset this machine is about, or that there is none.
fn headset(report: &Report) -> &str {
    report.headsets.first().map_or(report.verdict().headline(), |headset| headset.name.as_str())
}

/// One way onward: what it is, how it stands, and the button that goes there.
fn tile<'a>(title: &'a str, state: Vec<El<'a>>, label: &'a str, go: Message) -> El<'a> {
    let title = text(title).size(11).font(SEMIBOLD).color(style::TEXT_FAINT).into();
    let button = action(label, style::tool, Some(go));
    let words = column(std::iter::once(title).chain(state)).spacing(10).height(Fill);
    container(card(column![words, button].width(Fill))).height(TILE_HEIGHT).into()
}

fn strong<'a>(line: &'a str, tint: iced::Color) -> El<'a> {
    text(line).size(15).font(SEMIBOLD).color(tint).into()
}

/// The doctor's counts on one line.
fn tally(failed: usize, warnings: usize, passed: usize) -> String {
    format!("{failed} failed · {} · {passed} passed", counted(warnings, "warning", "warnings"))
}

fn doctor_tile(report: &Report) -> El<'_> {
    let verdict = report.verdict();
    let counts = tally(report.count(Check::Fail), report.count(Check::Warn), report.count(Check::Pass));
    let state = vec![
        strong(verdict.headline(), style::verdict(verdict)),
        text(counts).size(13).color(style::TEXT_DIM).into(),
    ];
    tile("DOCTOR", state, "See the report", Message::Go(Page::Doctor))
}

pub fn view<'a>(scan: &'a Scan, session: &'a Session, status: &Status<'_>) -> El<'a> {
    let mode = session.chosen(&scan.modes).map_or("No mode", |mode| mode.name.as_str());
    let live = tile("LIVE", vec![dim(WHAT_LIVE_IS)], "Watch the runtime", Message::OpenLive);
    let session_tile = tile(
        "SESSION",
        vec![strong(mode, style::TEXT), dim(WHAT_A_SESSION_HAS)],
        "Session details",
        Message::Go(Page::Session),
    );

    column![
        status_card(status, session, Some(headset(&scan.report)), scan.stray.as_deref()),
        row![doctor_tile(&scan.report), live, session_tile].spacing(16),
    ]
    .spacing(16)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tally_counts_one_warning_as_one() {
        assert_eq!(tally(0, 1, 8), "0 failed · 1 warning · 8 passed");
        assert_eq!(tally(2, 5, 3), "2 failed · 5 warnings · 3 passed");
        assert_eq!(tally(0, 0, 9), "0 failed · 0 warnings · 9 passed");
    }
}
