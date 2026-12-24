//! Pieces every screen is built from.

use iced::font::Weight;
use iced::widget::text::Span;
use iced::widget::{button, column, container, rich_text, row, space, span, text};
use iced::{Alignment, Border, Color, Element, Fill, Font, Theme};

use crate::app::Message;
use crate::style;

pub type El<'a> = Element<'a, Message>;

pub const BOLD: Font = Font { weight: Weight::Bold, ..Font::DEFAULT };
pub const SEMIBOLD: Font = Font { weight: Weight::Semibold, ..Font::DEFAULT };

/// The card that leads a screen: a light, a headline with `below` under it,
/// and `trailing` on the right.
pub fn hero_card<'a>(tint: Color, headline: &'a str, below: Vec<El<'a>>, trailing: Vec<El<'a>>) -> El<'a> {
    let light = container(space().width(18).height(18)).style(style::dot(tint));
    let words = column![text(headline).size(26).font(BOLD)].extend(below).spacing(6);
    let trailing = column(trailing).spacing(12).align_x(Alignment::End);

    container(row![light, words.width(Fill), trailing].spacing(18).align_y(Alignment::Center))
        .padding(22)
        .width(Fill)
        .style(style::tinted_card(tint))
        .into()
}

pub fn card<'a>(content: impl Into<El<'a>>) -> El<'a> {
    container(content).padding(22).width(Fill).style(style::card).into()
}

pub fn section_title(title: &str) -> El<'_> {
    text(title).size(15).font(SEMIBOLD).into()
}

/// Secondary text under a title.
pub fn dim(body: &str) -> El<'_> {
    text(body).size(13).color(style::TEXT_DIM).into()
}

pub fn chip<'a>(label: String, tint: Color) -> El<'a> {
    container(text(label).size(12).font(SEMIBOLD)).padding([4, 10]).style(style::pill(tint, 999.0)).into()
}

pub fn divider<'a>() -> El<'a> {
    container(space().height(1)).width(Fill).style(style::divider).into()
}

/// Stacks rows with a divider between each pair.
pub fn separated<'a>(rows: impl Iterator<Item = El<'a>>) -> El<'a> {
    let mut list = column![].spacing(12);
    for (index, row) in rows.enumerate() {
        list = list.push((index > 0).then(divider)).push(row);
    }
    list.into()
}

/// A button; `None` for the message leaves it disabled.
pub fn action<'a>(
    label: impl text::IntoFragment<'a>,
    look: fn(&Theme, button::Status) -> button::Style,
    message: Option<Message>,
) -> El<'a> {
    button(text(label).size(13)).padding([7, 14]).style(look).on_press_maybe(message).into()
}

/// Splits a sentence into `(is code, text)` runs at its backticks.
pub(crate) fn code_spans(sentence: &str) -> Vec<(bool, &str)> {
    let runs = sentence.split('`').enumerate().map(|(index, run)| (index % 2 == 1, run));
    runs.filter(|(_, run)| !run.is_empty()).collect()
}

/// Body text. Runs between backticks are set as code.
pub fn prose(sentence: &str, color: Color) -> El<'_> {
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
pub fn note<'a>(label: &'a str, body: &'a str) -> El<'a> {
    inset(
        column![text(label).size(11).font(BOLD).color(style::TEXT_FAINT), prose(body, style::TEXT)]
            .spacing(4),
    )
}

/// A recessed block inside a card.
pub fn inset<'a>(content: impl Into<El<'a>>) -> El<'a> {
    container(content).padding([10, 12]).width(Fill).style(style::inset).into()
}
