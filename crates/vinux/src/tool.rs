//! `vinux tool`: the tools the user keeps for the plugged-in headset.

use std::process::ExitCode;

use vinux_core::tools::{self, Tools, USER_TOOLS};
use vinux_core::{Host, doctor};

/// What `tools.toml` looks like, for someone who has none yet.
const EXAMPLE: &str = r#"[[tool]]
id = "wmr-tuner"
device = "hp-vr1000"
name = "WMR tuner"
description = "Recalibrate the gyros and line the controllers up with the headset."
command = ["~/wmr-vr-tuner/start-preview.sh"]"#;

/// Exit code when no known headset is plugged in, as for `vinux doctor`.
const NO_HEADSET: u8 = 3;

/// Lists the plugged-in headset's tools, or opens the one called `id`.
pub fn tool(id: Option<&str>) -> ExitCode {
    let host = Host::live();
    let tools = Tools::load(&host);
    for error in &tools.errors {
        eprintln!("Skipped: {error}");
    }
    match id {
        Some(id) => open(&host, &tools, id),
        None => list(&host, &tools),
    }
}

/// Where the user declares their tools, as they would type it.
fn tools_file(host: &Host) -> String {
    host.config_home().map_or_else(
        || format!("~/.config/{USER_TOOLS}"),
        |config| config.join(USER_TOOLS).display().to_string(),
    )
}

fn list(host: &Host, tools: &Tools) -> ExitCode {
    let report = doctor::run(host);
    let Some(headset) = report.headsets.first() else {
        eprintln!("No known headset is plugged in.");
        return ExitCode::from(NO_HEADSET);
    };
    let mine = tools.for_device(&headset.id);
    if mine.is_empty() {
        println!(
            "No tools for the {} yet. Declare them in {}, like:\n\n{EXAMPLE}",
            headset.name,
            tools_file(host)
        );
        return ExitCode::SUCCESS;
    }
    println!("Tools for the {}:\n", headset.name);
    for tool in mine {
        println!("  {}  {}\n      {}", tool.id, tool.name, tool.description);
    }
    println!("\nOpen one with `vinux tool <id>`.");
    ExitCode::SUCCESS
}

fn open(host: &Host, tools: &Tools, id: &str) -> ExitCode {
    let Some(tool) = tools.get(id) else {
        eprintln!("There is no tool `{id}` in {}.", tools_file(host));
        return ExitCode::FAILURE;
    };
    match tools::open(host, tool) {
        Ok(()) => {
            println!("Opened {}.", tool.name);
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
