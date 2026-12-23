//! `vinux fix`, `vinux revert` and the privileged side of both.

use std::io::{IsTerminal, Write};
use std::process::ExitCode;

use vinux_core::doctor::{self, Verdict};
use vinux_core::fix::{self, Prompt, Request};
use vinux_core::{Host, render};

use crate::{color, exit_code};

/// Exit status for a command that was used wrongly.
const MISUSE: u8 = 2;

pub struct Options {
    pub dry_run: bool,
    pub yes: bool,
    pub optional: bool,
}

/// The machine to work on, unless vinux was started as root. Whether the
/// user can open the headset is judged from the user's own account, and root
/// can open everything.
fn host_for_the_user() -> Result<Host, ExitCode> {
    let host = Host::live();
    if host.is_captured() || !fix::is_administrator() {
        return Ok(host);
    }
    eprintln!(
        "Run this as yourself, not as root. vinux asks for administrator rights when it needs them,\n\
         and it has to check the headset from the account that will use it."
    );
    Err(ExitCode::from(MISUSE))
}

/// Asks a yes/no question on standard output, set off from what came before.
/// Anything but yes is no.
fn confirmed(question: &str) -> bool {
    print!("\n{question} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    let _ = std::io::stdin().read_line(&mut answer);
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

/// Carries out a request and prints what became of it. Returns whether all of
/// it worked.
fn carry_out(host: &Host, request: &Request) -> bool {
    let prompt = if std::io::stdin().is_terminal() { Prompt::Terminal } else { Prompt::Desktop };
    match fix::perform(host, request, prompt) {
        Ok(outcomes) => {
            print!("\n{}", render::outcomes(&outcomes, color(host)));
            outcomes.iter().all(|outcome| !outcome.failed())
        }
        Err(error) => {
            eprintln!("\n{error}");
            false
        }
    }
}

pub fn fix(options: Options) -> ExitCode {
    let host = match host_for_the_user() {
        Ok(host) => host,
        Err(refusal) => return refusal,
    };
    let before = doctor::run(&host);
    if before.verdict() == Verdict::NoHeadset {
        print!("{}", render::summary(&before));
        return exit_code(Verdict::NoHeadset);
    }

    let plan = fix::plan(&host);
    let actions = plan.actions(options.optional);
    print!("{}", render::plan(&plan, options.optional));
    if actions.is_empty() || options.dry_run {
        return exit_code(before.verdict());
    }
    if !(options.yes || confirmed("Apply?")) {
        println!("Nothing was changed.");
        return exit_code(before.verdict());
    }

    let worked = carry_out(&host, &Request::Apply { actions });
    let after = doctor::run(&host);
    print!("\n{}", render::summary(&after));
    if worked { exit_code(after.verdict()) } else { ExitCode::FAILURE }
}

pub fn revert(yes: bool) -> ExitCode {
    let host = match host_for_the_user() {
        Ok(host) => host,
        Err(refusal) => return refusal,
    };
    let entries = fix::journal(&host);
    if entries.is_empty() {
        println!("vinux has not changed anything on this machine.");
        return ExitCode::SUCCESS;
    }

    print!("{}", render::undo_list(&entries));
    if !(yes || confirmed("Undo?")) {
        println!("Nothing was changed.");
        return ExitCode::SUCCESS;
    }
    if carry_out(&host, &Request::Revert) { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// The privileged side: serves one request and prints the outcomes as JSON
/// for the process that started it.
pub fn privileged(request: &str) -> ExitCode {
    let host = Host::live();
    if !(host.is_captured() || fix::is_administrator()) {
        eprintln!(
            "`vinux privileged` needs administrator rights. `vinux fix` and `vinux revert` start it; \
             it is not meant to be run by hand."
        );
        return ExitCode::from(MISUSE);
    }
    let Some(request) = Request::parse(request) else {
        eprintln!("This is not a request vinux understands.");
        return ExitCode::from(MISUSE);
    };

    let outcomes = fix::serve(&host, &request);
    println!("{}", fix::reply(&outcomes));
    if outcomes.iter().any(|outcome| outcome.failed()) { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}
