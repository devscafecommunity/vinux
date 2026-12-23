//! The window contents, drawn from the current report.

use std::cmp::Reverse;

use iced::font::Weight;
use iced::widget::text::Span;
use iced::widget::{button, column, container, rich_text, row, scrollable, space, span, text};
use iced::{Alignment, Border, Color, Element, Fill, Font};
use vinux_core::check::{Finding, Status};
use vinux_core::doctor::{HeadsetReport, Report, Verdict};
use vinux_core::recipe::KnownIssue;

use crate::app::{App, Message};
use crate::style;

type El<'a> = Element<'a, Message>;

const BOLD: Font = Font { weight: Weight::Bold, ..Font::DEFAULT };
const SEMIBOLD: Font = Font { weight: Weight::Semibold, ..Font::DEFAULT };

/// The app rescans on its own, so there is nothing to run again.
const NO_HEADSET_NOTE: &str = "Plug the headset in and power it. vinux looks again every few seconds.";

/// Width the report is laid out in, so lines stay readable on wide windows.
const CONTENT_WIDTH: f32 = 860.0;

pub fn view(app: &App) -> El<'_> {
    let body = match &app.report {
        Some(report) => report_view(report),
        None => hero_card(style::TEXT_FAINT, "Checking this machine…", Vec::new(), Vec::new()),
    };
    let page = container(container(body).max_width(CONTENT_WIDTH)).center_x(Fill).padding([8, 24]);

    container(column![header(app), scrollable(column![page, space().height(24)]).height(Fill)])
        .style(style::window)
        .width(Fill)
        .height(Fill)
        .into()
}

fn header(app: &App) -> El<'_> {
    let copy_label = if app.copied { "Copied" } else { "Copy report" };
    let copy = button(text(copy_label).size(13))
        .padding([7, 14])
        .style(style::tool)
        .on_press_maybe(app.report.as_ref().map(|_| Message::CopyReport));

    container(
        row![
            text("vinux").size(20).font(BOLD),
            text("VR on Linux, old headsets included").size(13).color(style::TEXT_DIM),
            space::horizontal(),
            copy,
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .padding([14, 24])
    .into()
}

fn report_view(report: &Report) -> El<'_> {
    let headsets = report.headsets.iter().map(headset_card);
    let cards =
        [system_card(&report.system), skipped_recipes_card(&report.catalog_errors)].into_iter().flatten();

    column![hero(report)].extend(headsets).extend(cards).spacing(16).into()
}

// ---- hero ----------------------------------------------------------------

/// What each verdict means for the person reading it.
fn verdict_note(report: &Report) -> String {
    let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    match report.verdict() {
        Verdict::NoHeadset => NO_HEADSET_NOTE.to_owned(),
        Verdict::Ready => "Everything this headset needs is in place.".to_owned(),
        Verdict::NeedsAttention => {
            format!(
                "It should run. {} to look at below.",
                plural(report.count(Status::Warn), "warning", "warnings")
            )
        }
        Verdict::NotReady => {
            format!(
                "{} to fix first, listed below.",
                plural(report.count(Status::Fail), "problem", "problems")
            )
        }
    }
}

fn hero(report: &Report) -> El<'_> {
    let verdict = report.verdict();
    let counts = [(Status::Fail, "failed"), (Status::Warn, "warnings"), (Status::Pass, "passed")]
        .into_iter()
        .map(|(status, noun)| (report.count(status), noun, style::status(status).1))
        .filter(|(count, ..)| *count > 0)
        .map(|(count, noun, color)| chip(format!("{count} {noun}"), color))
        .collect();
    let note = text(verdict_note(report)).size(14).color(style::TEXT_DIM).into();
    let known = (verdict == Verdict::NoHeadset).then(|| known_headsets(&report.known_headsets));
    let below = std::iter::once(note).chain(known).collect();

    hero_card(style::verdict(verdict), verdict.headline(), below, counts)
}

/// The verdict card: a light, the headline with `below` under it, and chips.
fn hero_card<'a>(tint: Color, headline: &'a str, below: Vec<El<'a>>, chips: Vec<El<'a>>) -> El<'a> {
    let light = container(space().width(18).height(18)).style(style::dot(tint));
    let words = column![text(headline).size(26).font(BOLD)].extend(below).spacing(6);

    container(row![light, words.width(Fill), row(chips).spacing(8)].spacing(18).align_y(Alignment::Center))
        .padding(22)
        .width(Fill)
        .style(style::tinted_card(tint))
        .into()
}

fn known_headsets(names: &[String]) -> El<'_> {
    let label = text("vinux knows").size(12).color(style::TEXT_FAINT);
    let names = names.iter().map(|name| text(name).size(14).into());
    column![space().height(6), label].extend(names).spacing(4).into()
}

// ---- cards ---------------------------------------------------------------

fn headset_card(headset: &HeadsetReport) -> El<'_> {
    let title = column![
        text(&headset.name).size(18).font(SEMIBOLD),
        text(format!("{} · {}", headset.vendor, headset.family)).size(13).color(style::TEXT_DIM),
    ]
    .spacing(4);
    let chips = row![
        chip(headset.runtime.clone(), style::ACCENT),
        chip(format!("{} driver", headset.driver), style::TEXT_DIM)
    ]
    .spacing(8);
    let heading = row![title.width(Fill), chips].align_y(Alignment::Center);

    card(column![heading, findings(&headset.findings)].push(known_issues(&headset.known_issues)).spacing(18))
}

fn system_card(system: &[Finding]) -> Option<El<'_>> {
    (!system.is_empty()).then(|| card(column![section_title("This machine"), findings(system)].spacing(14)))
}

fn skipped_recipes_card(errors: &[String]) -> Option<El<'_>> {
    let lines = errors.iter().map(|error| text(error).size(13).color(style::TEXT_DIM).into());
    (!errors.is_empty()).then(|| card(column![section_title("Skipped recipes")].extend(lines).spacing(8)))
}

fn card<'a>(content: impl Into<El<'a>>) -> El<'a> {
    container(content).padding(22).width(Fill).style(style::card).into()
}

fn section_title(title: &str) -> El<'_> {
    text(title).size(15).font(SEMIBOLD).into()
}

fn chip<'a>(label: String, tint: Color) -> El<'a> {
    container(text(label).size(12).font(SEMIBOLD)).padding([4, 10]).style(style::pill(tint, 999.0)).into()
}

// ---- findings ------------------------------------------------------------

/// Worst first, so what needs doing is at the top; ties keep recipe order.
pub(crate) fn by_severity(findings: &[Finding]) -> Vec<&Finding> {
    let mut ordered: Vec<&Finding> = findings.iter().collect();
    ordered.sort_by_key(|finding| Reverse(finding.status));
    ordered
}

fn findings(findings: &[Finding]) -> El<'_> {
    let divider = || -> El<'_> { container(space().height(1)).width(Fill).style(style::divider).into() };
    let rows = by_severity(findings).into_iter().map(finding_row);
    let mut list = column![].spacing(12);
    for (index, row) in rows.enumerate() {
        list = list.push((index > 0).then(divider)).push(row);
    }
    list.into()
}

fn finding_row(finding: &Finding) -> El<'_> {
    let (label, tint) = style::status(finding.status);
    let badge =
        container(text(label).size(11).font(BOLD)).center_x(48).padding([4, 0]).style(style::pill(tint, 6.0));

    // The reason only matters once something needs doing.
    let why = finding.why.as_ref().filter(|_| finding.status != Status::Pass);
    let words =
        column![text(&finding.title).size(15).font(SEMIBOLD), prose(&finding.detail, style::TEXT_DIM),]
            .push(why.map(|why| prose(why, style::TEXT)))
            .push(finding.fix.as_ref().map(|fix| note(fix_label(finding.status), fix)))
            .spacing(6);

    row![badge, words.width(Fill)].spacing(14).into()
}

/// A suggestion is not something broken, so it is not offered as a fix.
const fn fix_label(status: Status) -> &'static str {
    match status {
        Status::Info => "Optional",
        Status::Pass | Status::Warn | Status::Fail => "How to fix",
    }
}

/// Splits a sentence into `(is code, text)` runs at its backticks.
pub(crate) fn code_spans(sentence: &str) -> Vec<(bool, &str)> {
    let runs = sentence.split('`').enumerate().map(|(index, run)| (index % 2 == 1, run));
    runs.filter(|(_, run)| !run.is_empty()).collect()
}

/// Body text. Runs between backticks are set as code.
fn prose(sentence: &str, color: Color) -> El<'_> {
    if !sentence.contains('`') {
        return text(sentence).size(13).color(color).into();
    }
    let code = |run| {
        span(run)
            .font(Font::MONOSPACE)
            .color(style::TEXT)
            .background(style::BG3)
            .border(Border::default().rounded(4))
            .padding([0, 4])
    };
    let spans: Vec<Span<'_, ()>> = code_spans(sentence)
        .into_iter()
        .map(|(is_code, run)| if is_code { code(run) } else { span(run) })
        .collect();
    rich_text(spans).size(13).color(color).into()
}

/// A labelled block of advice.
fn note<'a>(label: &'a str, body: &'a str) -> El<'a> {
    container(
        column![text(label).size(11).font(BOLD).color(style::TEXT_FAINT), prose(body, style::TEXT)]
            .spacing(4),
    )
    .padding([10, 12])
    .width(Fill)
    .style(style::inset)
    .into()
}

fn known_issues(issues: &[KnownIssue]) -> Option<El<'_>> {
    let heading = column![
        section_title("Known issues"),
        text("These can bite even when every check passes.").size(13).color(style::TEXT_DIM),
    ]
    .spacing(4);
    (!issues.is_empty()).then(|| column![heading].extend(issues.iter().map(known_issue)).spacing(12).into())
}

fn known_issue(issue: &KnownIssue) -> El<'_> {
    let seen_on = issue
        .seen_on
        .as_ref()
        .map(|setup| text(format!("Seen on {setup}")).size(12).color(style::TEXT_FAINT));
    container(
        column![text(&issue.title).size(14).font(SEMIBOLD), prose(&issue.detail, style::TEXT_DIM),]
            .push(issue.workaround.as_ref().map(|workaround| note("Workaround", workaround)))
            .push(seen_on)
            .spacing(6),
    )
    .padding([12, 14])
    .width(Fill)
    .style(style::tinted_card(style::BORDER))
    .into()
}
