//! The controllers page: the headset's motion controllers, how each stands
//! with the PC's Bluetooth, and connecting or disconnecting them.

use iced::widget::{column, container, row, space, text};
use iced::{Alignment, Color, Fill};
use vinux_core::controllers::{Link, Seen, Want};
use vinux_core::recipe::Hand;

use super::widgets::{BOLD, El, SEMIBOLD, action, card, dim};
use crate::app::{Message, Notice, Scan};
use crate::style;

/// What to do about a controller the PC does not know yet.
pub(crate) const NOT_PAIRED_HINT: &str =
    "Pair it once in your desktop's Bluetooth settings; vinux can connect it from then on.";

/// Width of a full battery gauge.
const GAUGE_WIDTH: f32 = 160.0;

/// The colour of each link, and the request it leads to, if any.
const LINK_LOOKS: &[(Link, Color, Option<Want>)] = &[
    (Link::NotPaired, style::WARN, None),
    (Link::Paired, style::TEXT_FAINT, Some(Want::Connect)),
    (Link::Connected, style::OK, Some(Want::Disconnect)),
];

/// The label of each request's button, at rest and while it is under way.
const WANT_LABELS: &[(Want, &str, &str)] =
    &[(Want::Connect, "Connect", "Connecting…"), (Want::Disconnect, "Disconnect", "Disconnecting…")];

/// The gauge's colour from the lowest charge it stands for, highest first.
const CHARGE_TINTS: &[(u8, Color)] = &[(50, style::OK), (20, style::WARN), (0, style::FAIL)];

fn link_look(link: Link) -> (Color, Option<Want>) {
    LINK_LOOKS
        .iter()
        .find(|(known, ..)| *known == link)
        .map(|(_, tint, want)| (*tint, *want))
        .expect("every link has a look")
}

fn want_label(want: Want, under_way: bool) -> &'static str {
    let (_, rest, working) =
        WANT_LABELS.iter().find(|(known, ..)| *known == want).expect("every request has a label");
    if under_way { working } else { rest }
}

fn charge_tint(percent: u8) -> Color {
    CHARGE_TINTS.iter().find(|(from, _)| percent >= *from).map_or(style::FAIL, |(_, tint)| *tint)
}

/// A light in a colour.
fn light<'a>(tint: Color, size: f32) -> El<'a> {
    container(space().width(size).height(size)).style(style::swatch(tint)).into()
}

/// How much charge is left, as a bar and a number.
fn gauge<'a>(percent: u8) -> El<'a> {
    let tint = charge_tint(percent);
    let filled = GAUGE_WIDTH * f32::from(percent.min(100)) / 100.0;
    let bar = container(container(space().width(filled).height(6)).style(style::swatch(tint)))
        .width(GAUGE_WIDTH)
        .style(style::swatch(style::BORDER));
    row![bar, text(format!("{percent}%")).size(13).color(style::TEXT_DIM)]
        .spacing(10)
        .align_y(Alignment::Center)
        .into()
}

/// One controller: how it stands, its charge, and the button that changes it.
/// While a request is under way no button can be pressed.
fn controller_card<'a>(seen: &Seen, busy: Option<(Hand, Want)>) -> El<'a> {
    let (tint, want) = link_look(seen.link);
    let words = column![
        text(format!("{} controller", seen.hand.name())).size(18).font(SEMIBOLD),
        text(seen.link.describe()).size(13).color(tint),
    ]
    .push(seen.battery.map(gauge))
    .push((seen.link == Link::NotPaired).then(|| dim(NOT_PAIRED_HINT)))
    .spacing(8);
    let button = want.map(|want| {
        let under_way = busy == Some((seen.hand, want));
        let press = busy.is_none().then_some(Message::Controller(seen.hand, want));
        action(want_label(want, under_way), style::tool, press)
    });

    card(row![light(tint, 14.0), words.width(Fill)].push(button).spacing(16).align_y(Alignment::Center))
}

/// The top of the page: one line on how the controllers stand, in a colour,
/// and the line under it.
fn headline(scan: &Scan) -> (Color, String, String) {
    let Some(headset) = scan.report.headsets.first() else {
        return (
            style::TEXT_FAINT,
            "No headset plugged in".into(),
            "Plug in a headset vinux knows to see its controllers.".into(),
        );
    };
    if let Some(error) = &scan.controllers_error {
        return (style::WARN, "Cannot see the controllers".into(), error.clone());
    }
    if scan.controllers.is_empty() {
        let why = format!("The {} has no controllers vinux knows how to manage.", headset.name);
        return (style::TEXT_FAINT, "No controllers to manage".into(), why);
    }
    let total = scan.controllers.len();
    let connected = scan.controllers.iter().filter(|seen| seen.link == Link::Connected).count();
    let tint = if connected == total { style::OK } else { style::INFO };
    (tint, format!("{connected} of {total} connected"), headset.name.clone())
}

fn hero<'a>(scan: &Scan) -> El<'a> {
    let (tint, headline, under) = headline(scan);
    let words =
        column![text(headline).size(26).font(BOLD), text(under).size(13).color(style::TEXT_DIM)].spacing(6);
    let check = action("Check again", style::tool, Some(Message::Rescan));

    container(row![light(tint, 18.0), words.width(Fill), check].spacing(18).align_y(Alignment::Center))
        .padding(22)
        .width(Fill)
        .style(style::tinted_card(tint))
        .into()
}

pub fn view<'a>(scan: &'a Scan, busy: Option<(Hand, Want)>, notice: Option<&'a Notice>) -> El<'a> {
    column![hero(scan)]
        .push(notice.map(super::report::notice_card))
        .extend(scan.controllers.iter().map(|seen| controller_card(seen, busy)))
        .spacing(16)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gauge_colour_follows_the_charge() {
        assert_eq!(charge_tint(100), style::OK);
        assert_eq!(charge_tint(50), style::OK);
        assert_eq!(charge_tint(49), style::WARN);
        assert_eq!(charge_tint(20), style::WARN);
        assert_eq!(charge_tint(19), style::FAIL);
        assert_eq!(charge_tint(0), style::FAIL);
    }
}
