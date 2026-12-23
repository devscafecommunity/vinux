//! Writes a fake machine tree to disk, to try vinux without the hardware:
//!
//! ```sh
//! cargo run -p vinux-core --features fixture --example fixture -- /tmp/vr fresh
//! VINUX_SYSROOT=/tmp/vr HOME=/home/vr PATH=/usr/bin vinux doctor
//! ```

use std::process::ExitCode;

use vinux_core::fixture::{self, Tree};

type Scenario = fn(&Tree);

/// The machines this example can write, by name.
const SCENARIOS: &[(&str, Scenario)] = &[
    ("ready", fixture::hp_vr1000_ready),
    ("unconfigured", fixture::hp_vr1000_unconfigured),
    ("fresh", fixture::hp_vr1000_fresh),
];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let scenario = args.get(1).and_then(|name| SCENARIOS.iter().find(|(known, _)| known == name));
    let (Some(root), Some((name, build))) = (args.first(), scenario) else {
        let names: Vec<&str> = SCENARIOS.iter().map(|(name, _)| *name).collect();
        eprintln!("usage: fixture <empty directory> <{}>", names.join("|"));
        return ExitCode::FAILURE;
    };

    build(&Tree::new(root));
    let env: Vec<String> = fixture::ENV.iter().map(|(key, value)| format!("{key}={value}")).collect();
    println!("Wrote the `{name}` machine to {root}. Point vinux at it with:");
    println!("  env VINUX_SYSROOT={root} {} vinux doctor", env.join(" "));
    ExitCode::SUCCESS
}
