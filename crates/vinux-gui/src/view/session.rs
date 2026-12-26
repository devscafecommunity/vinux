//! The session page: whether VR runs, the modes, and what the runtime writes.

use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Alignment, Color, Fill, Font};
use vinux_core::controllers::{Link, Seen, Want};
use vinux_core::recipe::{Hand, Mode};
use vinux_core::tools::Tool;

use super::widgets::{BOLD, El, SEMIBOLD, action, card, dim, section_title};
use crate::app::{Message, Notice, Scan};
use crate::session::{self, Session, Status};
use crate::style;
use crate::wayvr::{self, Status as WayvrStatus};

/// Height of the runtime's output before it scrolls.
const LOG_HEIGHT: f32 = 320.0;
const NO_OUTPUT: &str = "Nothing yet. What the runtime writes appears here once a session starts.";

/// A status in a colour, a headline and the lines under it.
pub struct Summary {
    pub tint: Color,
    pub headline: &'static str,
    pub lines: Vec<String>,
}

/// What there is to say about VR right now.
pub fn summary(status: &Status<'_>, session: &Session) -> Summary {
    let (tint, headline, lines) = match status {
        Status::Off => (style::TEXT_FAINT, "VR is off", Vec::new()),
        Status::Blocked(why) => (style::WARN, "VR cannot start yet", vec![(*why).to_owned()]),
        Status::Starting => (style::INFO, "Starting…", Vec::new()),
        Status::Running => {
            let ready =
                session.ready_after.map(|seconds| format!("The runtime was ready after {seconds:.1} s."));
            (style::OK, "VR is running", ready.into_iter().collect())
        }
        Status::RunningElsewhere(state) => (
            style::OK,
            "VR is running",
            vec![format!("Started outside this window, in the mode {}.", state.mode)],
        ),
        Status::Stopping => (style::INFO, "Stopping…", Vec::new()),
        Status::Failed(why) => (style::FAIL, "The session ended", vec![(*why).to_owned()]),
    };
    Summary { tint, headline, lines }
}

/// The one thing to do about VR: start it or stop it, or stop the runtime
/// that runs outside vinux and keeps it from starting. Disabled while none
/// is possible.
pub fn control<'a>(status: &Status<'_>, stray: Option<&str>) -> El<'a> {
    let send = |message| Some(Message::Session(message));
    if status.can_stop() {
        return action("Stop VR", style::tool, send(session::Message::Stop));
    }
    if let (Status::Blocked(_), Some(program)) = (status, stray) {
        return action(format!("Stop {program}"), style::primary, Some(Message::StopStray));
    }
    action("Start VR", style::primary, status.can_start().then(|| send(session::Message::Start)).flatten())
}

/// The card that says what VR is doing, with the button to change it.
pub fn status_card<'a>(
    status: &Status<'_>,
    session: &Session,
    title: Option<&'a str>,
    stray: Option<&str>,
) -> El<'a> {
    let summary = summary(status, session);
    let light = container(space().width(14).height(14)).style(style::swatch(summary.tint));
    let title = title.map(|title| text(title).size(13).color(style::TEXT_DIM).into());
    let lines = summary.lines.into_iter().map(|line| text(line).size(13).color(style::TEXT_DIM).into());
    let words = column(title).push(text(summary.headline).size(22).font(BOLD)).extend(lines).spacing(5);
    let buttons: El<'a> = if status.can_recenter() {
        row![action("Recentre", style::tool, Some(Message::Recenter)), control(status, stray)]
            .spacing(10)
            .into()
    } else {
        control(status, stray)
    };

    container(row![light, words.width(Fill), buttons].spacing(16).align_y(Alignment::Center))
        .padding(22)
        .width(Fill)
        .style(style::tinted_card(summary.tint))
        .into()
}

fn mode_row<'a>(mode: &'a Mode, chosen: bool, changeable: bool) -> El<'a> {
    let mark = container(space().width(10).height(10)).style(style::swatch(if chosen {
        style::ACCENT
    } else {
        style::BORDER
    }));
    let words = column![text(&mode.name).size(14).font(SEMIBOLD), dim(&mode.description)].spacing(4);
    let pick = Message::Session(session::Message::Choose(mode.id.clone()));

    button(row![mark, words.width(Fill)].spacing(12).align_y(Alignment::Center))
        .width(Fill)
        .padding([12, 14])
        .style(if chosen { style::choice_taken } else { style::choice })
        .on_press_maybe(changeable.then_some(pick))
        .into()
}

fn modes<'a>(scan: &'a Scan, session: &Session) -> Option<El<'a>> {
    let chosen = session.chosen(&scan.modes)?;
    let changeable = !session.is_active() && scan.session.is_none();
    let rows = scan.modes.iter().map(|mode| mode_row(mode, mode.id == chosen.id, changeable));
    Some(card(column![section_title("Mode")].extend(rows).spacing(10)))
}

fn output(session: &Session) -> El<'_> {
    let line =
        |line: &String| text(line.clone()).size(12).font(Font::MONOSPACE).color(style::TEXT_DIM).into();
    let nothing = session.log.is_empty().then(|| dim(NO_OUTPUT));
    let lines = column(session.log.iter().map(line)).push(nothing).spacing(3).width(Fill);
    let log = scrollable(lines).height(LOG_HEIGHT).anchor_bottom();
    card(column![section_title("Runtime output"), log].spacing(12))
}

/// What WayVR is doing, in a colour and a sentence.
fn wayvr_summary(status: &WayvrStatus<'_>) -> (Color, String) {
    match status {
        WayvrStatus::Closed => (style::TEXT_FAINT, "Closed".to_owned()),
        WayvrStatus::Blocked(why) => (style::WARN, (*why).to_owned()),
        WayvrStatus::Opening => (style::INFO, "Opening…".to_owned()),
        WayvrStatus::Open | WayvrStatus::OpenElsewhere => (style::OK, "Open".to_owned()),
        WayvrStatus::Closing => (style::INFO, "Closing…".to_owned()),
        WayvrStatus::Failed(why) => (style::FAIL, (*why).to_owned()),
    }
}

fn wayvr_control<'a>(status: &WayvrStatus<'_>) -> El<'a> {
    let send = |message| Some(Message::Wayvr(message));
    if status.can_close() {
        return action("Close WayVR", style::tool, send(wayvr::Message::Close));
    }
    action("Open WayVR", style::primary, status.can_open().then(|| send(wayvr::Message::Open)).flatten())
}

/// The card for putting the desktop's windows into the headset.
fn windows_card<'a>(status: &WayvrStatus<'_>) -> El<'a> {
    let (tint, line) = wayvr_summary(status);
    let light = container(space().width(10).height(10)).style(style::swatch(tint));
    let words =
        row![light, text("WayVR").size(14).font(SEMIBOLD), text(line).size(13).color(style::TEXT_DIM)]
            .spacing(10)
            .align_y(Alignment::Center);

    card(row![words.width(Fill), wayvr_control(status)].spacing(16).align_y(Alignment::Center))
}

/// One tool the user keeps for the headset, with a button to open it.
fn tool_row(tool: &Tool) -> El<'_> {
    let words = column![text(&tool.name).size(14).font(SEMIBOLD), dim(&tool.description)].spacing(4);
    row![
        words.width(Fill),
        action(format!("Open {}", tool.name), style::primary, Some(Message::OpenTool(tool.id.clone())))
    ]
    .spacing(16)
    .align_y(Alignment::Center)
    .into()
}

/// The card for the user's own tools for this headset, like a tuner. It is
/// left out when there is nothing to show.
fn tools_card(scan: &Scan) -> Option<El<'_>> {
    if scan.tools.is_empty() && scan.tool_errors.is_empty() {
        return None;
    }
    let tools = scan.tools.iter().map(tool_row);
    let skipped = scan.tool_errors.iter().map(|error| warning(format!("Skipped: {error}")));
    Some(card(column![section_title("Tools")].extend(tools).extend(skipped).spacing(14)))
}

/// What to do about a controller the PC does not know yet.
pub(crate) const NOT_PAIRED_HINT: &str =
    "Pair it once in your desktop's Bluetooth settings; vinux can connect it from then on.";

/// The colour of each link, and the request it leads to, if any.
const LINK_LOOKS: &[(Link, Color, Option<Want>)] = &[
    (Link::NotPaired, style::WARN, None),
    (Link::Paired, style::TEXT_FAINT, Some(Want::Connect)),
    (Link::Connected, style::OK, Some(Want::Disconnect)),
];

/// The label of each request's button, at rest and while it is under way.
const WANT_LABELS: &[(Want, &str, &str)] =
    &[(Want::Connect, "Connect", "Connecting…"), (Want::Disconnect, "Disconnect", "Disconnecting…")];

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

/// One controller: how it stands, and the button that changes it. While a
/// request is under way no button can be pressed.
fn controller_row<'a>(seen: &Seen, busy: Option<(Hand, Want)>) -> El<'a> {
    let (tint, want) = link_look(seen.link);
    let light = container(space().width(10).height(10)).style(style::swatch(tint));
    let battery = seen.battery.map(|percent| format!(", battery {percent}%")).unwrap_or_default();
    let hint = (seen.link == Link::NotPaired).then(|| dim(NOT_PAIRED_HINT));
    let words = column![
        text(format!("{} controller", seen.hand.name())).size(14).font(SEMIBOLD),
        text(format!("{}{battery}", seen.link.describe())).size(13).color(style::TEXT_DIM)
    ]
    .push(hint)
    .spacing(4);
    let button = want.map(|want| {
        let under_way = busy == Some((seen.hand, want));
        let press = busy.is_none().then_some(Message::Controller(seen.hand, want));
        action(want_label(want, under_way), style::tool, press)
    });

    row![light, words.width(Fill)].push(button).spacing(12).align_y(Alignment::Center).into()
}

/// The card for the headset's motion controllers. It is left out when the
/// headset has none vinux knows of.
fn controllers_card(scan: &Scan, busy: Option<(Hand, Want)>) -> Option<El<'_>> {
    if scan.controllers.is_empty() && scan.controllers_error.is_none() {
        return None;
    }
    let rows = scan.controllers.iter().map(|seen| controller_row(seen, busy));
    let error = scan.controllers_error.clone().map(warning);
    Some(card(column![section_title("Controllers")].extend(rows).push(error).spacing(14)))
}

/// A line about something that went wrong, in the warning colour.
fn warning<'a>(body: String) -> El<'a> {
    text(body).size(13).color(style::WARN).into()
}

pub fn view<'a>(
    scan: &'a Scan,
    session: &'a Session,
    status: &Status<'_>,
    wayvr: &WayvrStatus<'_>,
    controller_busy: Option<(Hand, Want)>,
    notice: Option<&'a Notice>,
) -> El<'a> {
    column![status_card(status, session, None, scan.stray.as_deref())]
        .push(notice.map(super::report::notice_card))
        .push(windows_card(wayvr))
        .extend(controllers_card(scan, controller_busy))
        .extend(tools_card(scan))
        .push(modes(scan, session))
        .push(output(session))
        .spacing(16)
        .into()
}
