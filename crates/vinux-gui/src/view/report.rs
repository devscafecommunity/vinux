//! The report screen: the verdict, each headset's checks and the machine.

use std::cmp::Reverse;

use iced::widget::{column, container, row, space, text};
use iced::{Alignment, Fill};
use vinux_core::check::{Finding, Status};
use vinux_core::doctor::{HeadsetReport, Report, Verdict};
use vinux_core::fix::Plan;
use vinux_core::recipe::KnownIssue;

use super::widgets::{
    BOLD, El, SEMIBOLD, action, card, chip, dim, hero_card, note, prose, section_title, separated,
};
use crate::app::{Message, Notice, Scan, counted};
use crate::style;

/// The app rescans on its own, so there is nothing to run again.
const NO_HEADSET_NOTE: &str = "Plug the headset in and power it. vinux looks again every few seconds.";

pub fn view<'a>(scan: &'a Scan, notice: Option<&'a Notice>) -> El<'a> {
    let (report, plan) = (&scan.report, &scan.plan);
    let headsets = report.headsets.iter().map(|headset| headset_card(headset, plan));
    let cards = [system_card(&report.system, plan), skipped_recipes_card(&report.catalog_errors)]
        .into_iter()
        .flatten();

    column![]
        .push(notice.map(notice_card))
        .push(hero(report, plan))
        .extend(headsets)
        .extend(cards)
        .spacing(16)
        .into()
}

// ---- notice --------------------------------------------------------------

/// How the last job went.
pub(super) fn notice_card(notice: &Notice) -> El<'_> {
    let tint = if notice.good { style::OK } else { style::FAIL };
    let details = notice.details.iter().map(|detail| dim(detail));
    let words = column![text(&notice.title).size(15).font(SEMIBOLD)].extend(details).spacing(4);

    container(
        row![words.width(Fill), action("Dismiss", style::tool, Some(Message::DismissNotice))]
            .spacing(16)
            .align_y(Alignment::Center),
    )
    .padding([14, 22])
    .width(Fill)
    .style(style::tinted_card(tint))
    .into()
}

// ---- hero ----------------------------------------------------------------

/// What each verdict means for the person reading it.
fn verdict_note(report: &Report) -> String {
    match report.verdict() {
        Verdict::NoHeadset => NO_HEADSET_NOTE.to_owned(),
        Verdict::Ready => "Everything this headset needs is in place.".to_owned(),
        Verdict::NeedsAttention => {
            format!(
                "It should run. {} to look at below.",
                counted(report.count(Status::Warn), "warning", "warnings")
            )
        }
        Verdict::NotReady => {
            format!(
                "{} to fix first, listed below.",
                counted(report.count(Status::Fail), "problem", "problems")
            )
        }
    }
}

/// The button that opens the review, labelled with what there is to review.
/// `None` when vinux has nothing it could change.
pub(crate) fn fix_offer(plan: &Plan) -> Option<String> {
    let required = plan.steps.iter().filter(|step| !step.optional).count();
    match (required, plan.steps.is_empty()) {
        (_, true) => None,
        (0, false) => Some("Review optional changes".to_owned()),
        (count, false) => Some(format!("Review {}", counted(count, "fix", "fixes"))),
    }
}

fn hero<'a>(report: &'a Report, plan: &Plan) -> El<'a> {
    let verdict = report.verdict();
    let counts = [(Status::Fail, "failed"), (Status::Warn, "warnings"), (Status::Pass, "passed")]
        .into_iter()
        .map(|(status, noun)| (report.count(status), noun, style::status(status).1))
        .filter(|(count, ..)| *count > 0)
        .map(|(count, noun, color)| chip(format!("{count} {noun}"), color));
    let note = text(verdict_note(report)).size(14).color(style::TEXT_DIM).into();
    let known = (verdict == Verdict::NoHeadset).then(|| known_headsets(&report.known_headsets));
    let below = std::iter::once(note).chain(known).collect();

    // Something that must be fixed gets the prominent button.
    let look = if plan.steps.iter().any(|step| !step.optional) { style::primary } else { style::tool };
    let offer = fix_offer(plan).map(|label| action(label, look, Some(Message::ReviewFix)));
    let trailing = std::iter::once(row(counts).spacing(8).into()).chain(offer).collect();

    hero_card(style::verdict(verdict), verdict.headline(), below, trailing)
}

fn known_headsets(names: &[String]) -> El<'_> {
    let label = text("vinux knows").size(12).color(style::TEXT_FAINT);
    let names = names.iter().map(|name| text(name).size(14).into());
    column![space().height(6), label].extend(names).spacing(4).into()
}

// ---- cards ---------------------------------------------------------------

fn headset_card<'a>(headset: &'a HeadsetReport, plan: &'a Plan) -> El<'a> {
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

    card(
        column![heading, findings(&headset.findings, plan)]
            .push(known_issues(&headset.known_issues))
            .spacing(18),
    )
}

fn system_card<'a>(system: &'a [Finding], plan: &'a Plan) -> Option<El<'a>> {
    let checks = || column![section_title("This machine"), findings(system, plan)].spacing(14);
    (!system.is_empty()).then(|| card(checks()))
}

fn skipped_recipes_card(errors: &[String]) -> Option<El<'_>> {
    let lines = errors.iter().map(|error| text(error).size(13).color(style::TEXT_DIM).into());
    (!errors.is_empty()).then(|| card(column![section_title("Skipped recipes")].extend(lines).spacing(8)))
}

// ---- findings ------------------------------------------------------------

/// Whether the review button takes care of this finding.
pub(crate) fn vinux_can_fix(plan: &Plan, finding: &Finding) -> bool {
    finding.status != Status::Pass && plan.steps.iter().any(|step| step.fixes.contains(&finding.title))
}

/// What to do about a finding. Once vinux has made its change and the check
/// still fails, the plan knows better than the recipe what is left to try.
fn advice<'a>(plan: &'a Plan, finding: &'a Finding) -> Option<&'a str> {
    let left_to_user = plan.manual.iter().find(|step| step.title == finding.title);
    left_to_user.map(|step| step.instructions.as_str()).or(finding.fix.as_deref())
}

/// Worst first, so what needs doing is at the top; ties keep recipe order.
pub(crate) fn by_severity(findings: &[Finding]) -> Vec<&Finding> {
    let mut ordered: Vec<&Finding> = findings.iter().collect();
    ordered.sort_by_key(|finding| Reverse(finding.status));
    ordered
}

fn findings<'a>(findings: &'a [Finding], plan: &'a Plan) -> El<'a> {
    separated(by_severity(findings).into_iter().map(|finding| finding_row(finding, plan)))
}

fn finding_row<'a>(finding: &'a Finding, plan: &'a Plan) -> El<'a> {
    let (label, tint) = style::status(finding.status);
    let badge =
        container(text(label).size(11).font(BOLD)).center_x(48).padding([4, 0]).style(style::pill(tint, 6.0));

    let fixable = vinux_can_fix(plan, finding);
    let offer = fixable.then(|| chip("vinux can fix this".to_owned(), style::ACCENT));
    let title =
        row![text(&finding.title).size(15).font(SEMIBOLD)].push(offer).spacing(10).align_y(Alignment::Center);
    // The reason only matters once something needs doing.
    let why = finding.why.as_ref().filter(|_| finding.status != Status::Pass);
    let words = column![title, prose(&finding.detail, style::TEXT_DIM)]
        .push(why.map(|why| prose(why, style::TEXT)))
        .push(advice(plan, finding).map(|advice| note(advice_label(finding.status, fixable), advice)))
        .spacing(6);

    row![badge, words.width(Fill)].spacing(14).into()
}

/// How the advice under a finding is introduced.
const fn advice_label(status: Status, fixable: bool) -> &'static str {
    match (status, fixable) {
        // A suggestion is not something broken, so it is not offered as a fix.
        (Status::Info, _) => "Optional",
        // The review button does it; the recipe's instructions are the other way.
        (_, true) => "Or by hand",
        (_, false) => "How to fix",
    }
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
