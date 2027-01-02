//! The session page: whether VR runs, the modes, and what the runtime writes.

use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Alignment, Color, Fill, Font};
use vinux_core::recipe::Mode;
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

fn mode_row<'a>(mode: &'a Mode, chosen: bool) -> El<'a> {
    let mark = container(space().width(12).height(12)).style(style::radio(chosen));
    let words = column![text(&mode.name).size(14).font(SEMIBOLD), dim(&mode.description)].spacing(4);
    let pick = Message::Session(session::Message::Choose(mode.id.clone()));

    button(row![mark, words.width(Fill)].spacing(12).align_y(Alignment::Center))
        .width(Fill)
        .padding([12, 14])
        .style(if chosen { style::choice_taken } else { style::choice })
        .on_press(pick)
        .into()
}

/// The modes, which can be picked at any time, and the way into the one
/// picked while VR runs in another.
fn modes<'a>(scan: &'a Scan, session: &Session) -> Option<El<'a>> {
    let chosen = session.chosen(&scan.modes)?;
    let rows = scan.modes.iter().map(|mode| mode_row(mode, mode.id == chosen.id));
    let restart = session.pending(&scan.modes, scan.session.as_ref()).map(|mode| {
        let restart = Message::Session(session::Message::Restart);
        action(format!("Restart VR in {}", mode.name), style::primary, Some(restart))
    });
    let title = row![section_title("Mode"), space().width(Fill)].push(restart).align_y(Alignment::Center);
    Some(card(column![title].extend(rows).spacing(10)))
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

/// A line about something that went wrong, in the warning colour.
fn warning<'a>(body: String) -> El<'a> {
    text(body).size(13).color(style::WARN).into()
}

pub fn view<'a>(
    scan: &'a Scan,
    session: &'a Session,
    status: &Status<'_>,
    wayvr: &WayvrStatus<'_>,
    notice: Option<&'a Notice>,
) -> El<'a> {
    column![status_card(status, session, None, scan.stray.as_deref())]
        .push(notice.map(super::report::notice_card))
        .push(windows_card(wayvr))
        .extend(tools_card(scan))
        .push(modes(scan, session))
        .push(output(session))
        .spacing(16)
        .into()
}
