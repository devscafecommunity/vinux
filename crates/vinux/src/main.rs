//! vinux: get old and new VR headsets running on Linux.
//!
//! With no arguments it opens the desktop app. `vinux doctor` prints the same
//! report in the terminal.

use std::io::IsTerminal;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use vinux_core::doctor::{self, Verdict};
use vinux_core::{Host, render};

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
}

fn main() -> ExitCode {
    match Cli::parse().command {
        None => app(),
        Some(Command::Doctor { json }) => doctor(json),
    }
}

fn app() -> ExitCode {
    let Err(error) = vinux_gui::run() else { return ExitCode::SUCCESS };
    eprintln!("vinux could not open its window: {error}\n`vinux doctor` prints the same report here.");
    ExitCode::FAILURE
}

fn doctor(json: bool) -> ExitCode {
    let host = Host::live();
    let report = doctor::run(&host);
    let color = std::io::stdout().is_terminal() && host.env("NO_COLOR").is_none();
    let output = if json { render::json(&report) + "\n" } else { render::text(&report, color) };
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
