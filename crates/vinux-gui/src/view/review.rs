//! The screens around a job: what will change, what will be undone, and
//! the wait for the password.

use iced::widget::{checkbox, column, row, space, text};
use iced::{Alignment, Font};
use vinux_core::fix::{Applied, ManualStep, Plan, Step};

use super::widgets::{
    BOLD, El, SEMIBOLD, action, card, chip, dim, hero_card, inset, note, prose, section_title, separated,
};
use crate::app::{Message, counted};
use crate::style;

/// The heading of a review screen.
fn title<'a>(heading: &'a str, explanation: &'a str) -> El<'a> {
    column![text(heading).size(26).font(BOLD), text(explanation).size(14).color(style::TEXT_DIM)]
        .spacing(6)
        .padding([8, 0])
        .into()
}

/// The buttons that end a review: leave, or go ahead.
fn decision<'a>(go_ahead: String, message: Option<Message>) -> El<'a> {
    row![
        space::horizontal(),
        action("Cancel", style::tool, Some(Message::Cancel)),
        action(go_ahead, style::primary, message),
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .into()
}

// ---- fixing --------------------------------------------------------------

/// What vinux is about to change, for the user to read before agreeing.
pub fn fix(plan: &Plan, include_optional: bool) -> El<'_> {
    let selected: Vec<&Step> = plan.steps.iter().filter(|step| include_optional || !step.optional).collect();
    let apply = (!selected.is_empty()).then_some(Message::Apply);
    let go_ahead = format!("Apply {}", counted(selected.len(), "change", "changes"));

    column![
        title(
            "Review changes",
            "vinux asks for your administrator password before it changes anything. Undo changes puts everything back.",
        ),
        changes_card(&selected),
    ]
    .push(optional_card(plan, include_optional))
    .push(manual_card(&plan.manual))
    .push(decision(go_ahead, apply))
    .spacing(16)
    .into()
}

fn changes_card<'a>(selected: &[&'a Step]) -> El<'a> {
    let nothing = selected
        .is_empty()
        .then(|| dim("Nothing is selected. Tick the box below to include the optional changes."));
    card(
        column![section_title("vinux will change"), separated(selected.iter().map(|step| change(step)))]
            .push(nothing)
            .spacing(14),
    )
}

/// One change: what it does, which checks it is for, and the file it writes.
fn change(step: &Step) -> El<'_> {
    let optional = step.optional.then(|| chip("optional".to_owned(), style::INFO));
    let heading = row![text(step.action.describe()).size(15).font(SEMIBOLD)]
        .push(optional)
        .spacing(10)
        .align_y(Alignment::Center);
    let preview = step.action.preview().map(|(path, contents)| {
        inset(
            column![
                text(path.display().to_string()).size(11).font(BOLD).color(style::TEXT_FAINT),
                text(contents.trim_end().to_owned()).size(12).font(Font::MONOSPACE),
            ]
            .spacing(6),
        )
    });

    column![heading, text(format!("For: {}", step.fixes.join("; "))).size(13).color(style::TEXT_DIM)]
        .push(preview)
        .spacing(8)
        .into()
}

/// The tick box for optional changes, with what they are while unticked.
fn optional_card(plan: &Plan, include_optional: bool) -> Option<El<'_>> {
    let optional: Vec<&Step> = plan.steps.iter().filter(|step| step.optional).collect();
    let label = format!("Include {}", counted(optional.len(), "optional change", "optional changes"));
    let tick = checkbox(include_optional).label(label).text_size(14).on_toggle(Message::IncludeOptional);
    let listed = optional
        .iter()
        .filter(|_| !include_optional)
        .map(|step| text(step.action.describe()).size(13).color(style::TEXT_DIM).into());

    (!optional.is_empty()).then(|| card(column![tick].extend(listed).spacing(8)))
}

fn manual_card(manual: &[ManualStep]) -> Option<El<'_>> {
    let heading = column![
        section_title("Left for you"),
        dim("vinux cannot do these. They stay on the report until they are done."),
    ]
    .spacing(4);
    let steps = manual.iter().map(|step| {
        column![
            text(&step.title).size(14).font(SEMIBOLD),
            prose(&step.detail, style::TEXT_DIM),
            note("What to do", &step.instructions)
        ]
        .spacing(6)
        .into()
    });

    (!manual.is_empty()).then(|| card(column![heading, separated(steps)].spacing(14)))
}

// ---- undoing -------------------------------------------------------------

/// What vinux is about to undo, latest first: the order it happens in.
pub fn undo(applied: &[Applied]) -> El<'_> {
    let changes = applied.iter().rev().map(|change| text(&change.description).size(15).font(SEMIBOLD).into());
    let go_ahead = format!("Undo {}", counted(applied.len(), "change", "changes"));

    column![
        title(
            "Undo changes",
            "This removes what vinux wrote and restores what was there before. It asks for your administrator password.",
        ),
        card(column![section_title("vinux will undo"), separated(changes)].spacing(14)),
        decision(go_ahead, Some(Message::Undo)),
    ]
    .spacing(16)
    .into()
}

// ---- working -------------------------------------------------------------

/// Shown while the password prompt is up and the changes are being made.
pub fn working<'a>() -> El<'a> {
    let explanation =
        text("Answer the system prompt. Nothing changes until you do.").size(14).color(style::TEXT_DIM);
    hero_card(style::ACCENT, "Waiting for your password…", vec![explanation.into()], Vec::new())
}
