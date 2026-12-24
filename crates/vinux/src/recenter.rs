//! `vinux recenter`: moves the runtime's local spaces to where the headset
//! is right now.

use std::process::ExitCode;

use vinux_core::Host;
use vinux_core::live::libmonado;

/// Recentres whatever runtime is running. Prints why it could not, and
/// returns 1, when there is nothing to recentre, libmonado is missing, or
/// the runtime refuses.
pub fn recenter() -> ExitCode {
    let host = Host::live();
    let library = libmonado(&host);
    match vinux_xr::recenter(&library) {
        Ok(()) => {
            println!("Recentred.");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
