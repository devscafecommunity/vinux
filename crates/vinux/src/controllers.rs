//! `vinux controllers`: the plugged-in headset's motion controllers, and
//! connecting or disconnecting them over the PC's Bluetooth.

use std::process::ExitCode;

use vinux_core::Host;
use vinux_core::controllers::{self, Seen, Want};
use vinux_core::recipe::{Controller, Hand};

/// Exit code when no known headset is plugged in, as for `vinux doctor`.
const NO_HEADSET: u8 = 3;

/// Lists the controllers, or asks for one to be connected or disconnected.
pub fn controllers(request: Option<(Want, &str)>) -> ExitCode {
    let host = Host::live();
    let Some((headset, declared)) = controllers::declared(&host) else {
        eprintln!("No known headset is plugged in.");
        return ExitCode::from(NO_HEADSET);
    };
    if declared.is_empty() {
        println!("The {headset} has no controllers vinux knows how to manage.");
        return ExitCode::SUCCESS;
    }
    let outcome = match request {
        None => list(&host, &headset, &declared),
        Some((want, hand)) => change(&host, &headset, &declared, want, hand),
    };
    outcome.map_or_else(
        |message| {
            eprintln!("{message}");
            ExitCode::FAILURE
        },
        |()| ExitCode::SUCCESS,
    )
}

/// `connected, battery 85%`.
fn standing(seen: &Seen) -> String {
    let battery = seen.battery.map(|percent| format!(", battery {percent}%")).unwrap_or_default();
    format!("{}{battery}", seen.link.describe())
}

fn list(host: &Host, headset: &str, declared: &[Controller]) -> Result<(), String> {
    let seen = controllers::look(host, declared).map_err(|error| error.to_string())?;
    println!("Controllers of the {headset}:\n");
    for controller in &seen {
        println!("  {:<6} {}", controller.hand.id(), standing(controller));
    }
    println!(
        "\nConnect one with `vinux controllers connect <hand>`, \
         or disconnect it with `vinux controllers disconnect <hand>`."
    );
    Ok(())
}

fn change(host: &Host, headset: &str, declared: &[Controller], want: Want, hand: &str) -> Result<(), String> {
    let known = Hand::from_id(hand).filter(|hand| declared.iter().any(|controller| controller.hand == *hand));
    let Some(hand) = known else {
        let hands: Vec<&str> = declared.iter().map(|controller| controller.hand.id()).collect();
        return Err(format!("The {headset} has no `{hand}` controller: say {}.", hands.join(" or ")));
    };
    let seen = controllers::look(host, declared).map_err(|error| error.to_string())?;
    let controller = seen.iter().find(|seen| seen.hand == hand).expect("every declared hand is seen");
    let what = format!("the {} controller", hand.name().to_lowercase());
    controllers::change(host, controller, want)
        .map_err(|error| format!("Could not {} {what}: {error}", want.id()))?;
    println!("{} {what}.", capitalised(want.done()));
    Ok(())
}

/// `Connected`.
fn capitalised(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}
