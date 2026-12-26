//! vinux: get old and new VR headsets running on Linux.
//!
//! With no arguments it opens the desktop app. The subcommands do the same
//! work in the terminal.

mod controllers;
mod fix;
mod live;
mod output;
mod recenter;
mod run;
mod tool;
mod wayvr;

use std::io::IsTerminal;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use vinux_core::controllers::Want;
use vinux_core::doctor::{self, Verdict};
use vinux_core::{Host, render};
use vinux_gui::Start;

#[derive(Parser)]
#[command(name = "vinux", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Check that this machine is ready for the headset plugged into it.
    ///
    /// Read-only: nothing on the machine is changed. Exits with 0 when the
    /// headset should work, 1 when something required is missing and 3 when no
    /// known headset is plugged in.
    Doctor {
        /// Print the report as JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Change what the plugged-in headset needs: udev rules, capabilities,
    /// kernel parameters.
    ///
    /// Shows every change first and asks before making any. Asks for your
    /// administrator password when it applies them. `vinux revert` undoes it
    /// all. Exits like `vinux doctor`, judged after the changes, and with 1
    /// when a change could not be made.
    Fix {
        /// Show what would change and stop.
        #[arg(long)]
        dry_run: bool,
        /// Apply without asking.
        #[arg(long, short)]
        yes: bool,
        /// Also apply optional suggestions.
        #[arg(long)]
        optional: bool,
    },
    /// Undo everything `vinux fix` changed on this machine.
    Revert {
        /// Undo without asking.
        #[arg(long, short)]
        yes: bool,
    },
    /// Watch where the runtime says the headset and controllers are, while
    /// it runs.
    ///
    /// Connects next to whatever is running in the headset, without taking
    /// the display or the input from it, and prints every device once a
    /// second plus anything odd the moment it happens: tracking lost, a
    /// device that jumps. Waits for the runtime to start and to come back.
    /// Set VINUX_REPLAY to a file saved from `vinux live --json` to play that
    /// recording instead.
    Live {
        /// Print the stream as JSON Lines, 30 samples a second. Saved to a
        /// file, it is a recording.
        #[arg(long)]
        json: bool,
        /// Also show what the runtime's own client library logs. Use it when
        /// the runtime is running and this still says it is waiting.
        #[arg(long)]
        verbose: bool,
        /// Open the app on its live view instead: the room in 3D, every
        /// device in it and a log of what went wrong.
        #[arg(long, conflicts_with_all = ["json", "verbose"])]
        window: bool,
    },
    /// Start a VR session: the runtime, the way the headset's recipe says.
    ///
    /// Starts the runtime in one of the headset's modes, selects it as the
    /// OpenXR runtime so applications find it, and stays until you press
    /// Ctrl+C or run `vinux stop`. Stopping puts the runtime selection back
    /// as it was. Exits with 1 when the session could not start or ended by
    /// itself, and with 3 when no known headset is plugged in.
    Run {
        /// One of the headset's modes, by id. Without it, the first one.
        #[arg(long)]
        mode: Option<String>,
        /// Print what happens as JSON Lines.
        #[arg(long)]
        json: bool,
    },
    /// Stop the session `vinux run` or the app started.
    Stop,
    /// Move the runtime's local spaces to where the headset is right now.
    ///
    /// For when the view has drifted: taking the headset off and putting it
    /// back on, or lying down, loses the original centre. Needs a VR session
    /// already running and Monado's libmonado alongside it; SteamVR games
    /// and other runtimes have no equivalent through vinux yet.
    Recenter,
    /// Open WayVR with the layout you locked in, on top of the VR session
    /// that is running.
    ///
    /// WayVR itself is not installed by vinux; put a release AppImage in
    /// ~/Applications and lock a layout in it once, with it open.
    Wayvr {
        /// Close WayVR instead of opening it.
        #[arg(long)]
        close: bool,
    },
    /// List the tools you keep for the plugged-in headset, or open one.
    ///
    /// Tools are programs on this machine, like a tuner or a calibration
    /// app, declared in ~/.config/vinux/tools.toml for a headset's recipe
    /// id. Without an id this lists the ones for the headset plugged in.
    Tool {
        /// The tool to open.
        id: Option<String>,
    },
    /// List the plugged-in headset's motion controllers, or connect or
    /// disconnect one.
    ///
    /// The controllers are the ones the headset's recipe lists, paired with
    /// this PC's own Bluetooth. vinux asks BlueZ, as the desktop's Bluetooth
    /// settings do; pairing one for the first time stays in those settings.
    Controllers {
        #[command(subcommand)]
        request: Option<ControllerRequest>,
    },
    /// Serves one request with administrator rights. Started by `fix` and
    /// `revert`; not meant to be run by hand.
    #[command(hide = true)]
    Privileged { request: String },
}

/// What to ask of one controller.
#[derive(Subcommand)]
enum ControllerRequest {
    /// Connect a paired controller that is switched on.
    Connect {
        /// Which one: `left` or `right`.
        hand: String,
    },
    /// Disconnect a controller, which switches it off.
    Disconnect {
        /// Which one: `left` or `right`.
        hand: String,
    },
}

impl ControllerRequest {
    fn split(&self) -> (Want, &str) {
        match self {
            Self::Connect { hand } => (Want::Connect, hand),
            Self::Disconnect { hand } => (Want::Disconnect, hand),
        }
    }
}

fn main() -> ExitCode {
    match Cli::parse().command {
        None => app(Start::Home),
        Some(Command::Doctor { json }) => doctor(json),
        Some(Command::Fix { dry_run, yes, optional }) => fix::fix(fix::Options { dry_run, yes, optional }),
        Some(Command::Revert { yes }) => fix::revert(yes),
        Some(Command::Live { window: true, .. }) => app(Start::Live),
        Some(Command::Live { json, verbose, window: false }) => live::live(live::Options { json, verbose }),
        Some(Command::Run { mode, json }) => run::run(&run::Options { mode, json }),
        Some(Command::Stop) => run::stop(),
        Some(Command::Recenter) => recenter::recenter(),
        Some(Command::Wayvr { close: false }) => wayvr::open(),
        Some(Command::Wayvr { close: true }) => wayvr::close(),
        Some(Command::Tool { id }) => tool::tool(id.as_deref()),
        Some(Command::Controllers { request }) => {
            controllers::controllers(request.as_ref().map(ControllerRequest::split))
        }
        Some(Command::Privileged { request }) => fix::privileged(&request),
    }
}

fn app(start: Start) -> ExitCode {
    let Err(error) = vinux_gui::run(start) else { return ExitCode::SUCCESS };
    eprintln!("vinux could not open its window: {error}\n`vinux doctor` prints the same report here.");
    ExitCode::FAILURE
}

/// Whether to colour what goes to standard output.
fn color(host: &Host) -> bool {
    std::io::stdout().is_terminal() && host.env("NO_COLOR").is_none()
}

fn doctor(json: bool) -> ExitCode {
    let host = Host::live();
    let report = doctor::run(&host);
    let output = if json { render::json(&report) + "\n" } else { render::text(&report, color(&host)) };
    print!("{output}");
    exit_code(report.verdict())
}

fn exit_code(verdict: Verdict) -> ExitCode {
    ExitCode::from(match verdict {
        Verdict::Ready | Verdict::NeedsAttention => 0,
        Verdict::NotReady => 1,
        Verdict::NoHeadset => 3,
    })
}
