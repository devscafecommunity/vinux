//! Getting the rights to change the machine.
//!
//! vinux runs as the user. When a change needs administrator rights it starts
//! itself again through `sudo` or `pkexec` and hands that process a
//! [`Request`]. The request names actions, never file contents or commands,
//! and the privileged side validates each one before acting.

use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use super::action::Action;
use super::journal::{Outcome, apply, revert};
use crate::Host;

/// The hidden subcommand of the `vinux` binary that serves a request.
pub const SUBCOMMAND: &str = "privileged";

/// What the privileged process is asked to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "request", rename_all = "kebab-case")]
pub enum Request {
    Apply { actions: Vec<Action> },
    Revert,
}

/// Where the user can be asked for their password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prompt {
    /// vinux was started from a terminal the user is typing in.
    Terminal,
    /// There is no terminal: only a graphical prompt can reach the user.
    Desktop,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EscalationError {
    #[error("There is no way to ask for administrator rights here. Install polkit (pkexec) or sudo.")]
    NoTool,
    #[error("Could not start {0}: {1}")]
    Spawn(String, String),
    #[error("Administrator rights were not granted. Nothing was changed.")]
    Refused,
    #[error("vinux ran with administrator rights but its reply could not be read: {0}")]
    Garbled(String),
}

/// Programs that run a command as administrator: `(name, needs a terminal)`.
/// Earlier entries are preferred.
const ESCALATORS: &[(&str, bool)] = &[("sudo", true), ("doas", true), ("pkexec", false)];

impl Request {
    /// Reads a request as [`command_line`] wrote it.
    pub fn parse(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }
}

/// Whether this process may change the live machine.
pub fn is_administrator() -> bool {
    rustix::process::geteuid().is_root()
}

/// What the privileged process prints for [`perform`] to read back.
pub fn reply(outcomes: &[Outcome]) -> String {
    serde_json::to_string(outcomes).expect("outcomes are plain data")
}

/// Carries out a request. Call this from the process that holds the rights.
pub fn serve(host: &Host, request: &Request) -> Vec<Outcome> {
    match request {
        Request::Apply { actions } => apply(host, actions),
        Request::Revert => revert(host),
    }
}

/// The installed program that can ask for the password where the user is.
fn escalator(host: &Host, prompt: Prompt) -> Option<&'static str> {
    ESCALATORS
        .iter()
        .filter(|(_, needs_terminal)| prompt == Prompt::Terminal || !needs_terminal)
        .find(|(name, _)| host.which(name).is_some())
        .map(|(name, _)| *name)
}

/// The command that serves `request` with administrator rights.
pub fn command_line(escalator: &str, vinux: &Path, request: &Request) -> Vec<OsString> {
    let request = serde_json::to_string(request).expect("a request is plain data");
    vec![escalator.into(), vinux.into(), SUBCOMMAND.into(), request.into()]
}

/// Reads what the privileged process printed. Outcomes count whatever the
/// exit status; without them, a failed exit means the rights were not given.
fn parse_reply(stdout: &[u8], succeeded: bool) -> Result<Vec<Outcome>, EscalationError> {
    match (serde_json::from_slice(stdout), succeeded) {
        (Ok(outcomes), _) => Ok(outcomes),
        (Err(_), false) => Err(EscalationError::Refused),
        (Err(error), true) => Err(EscalationError::Garbled(error.to_string())),
    }
}

/// Carries out a request, asking for administrator rights when the machine is
/// the live one. A captured tree belongs to the user and is changed directly.
pub fn perform(host: &Host, request: &Request, prompt: Prompt) -> Result<Vec<Outcome>, EscalationError> {
    if host.is_captured() {
        return Ok(serve(host, request));
    }
    let escalator = escalator(host, prompt).ok_or(EscalationError::NoTool)?;
    let spawn_error = |error: std::io::Error| EscalationError::Spawn(escalator.to_owned(), error.to_string());
    let vinux = std::env::current_exe().map_err(spawn_error)?;
    let argv = command_line(escalator, &vinux, request);

    // The password prompt needs the terminal; only the reply is captured.
    let output = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(Stdio::inherit())
        .stderr(Stdio::inherit())
        .output()
        .map_err(spawn_error)?;
    parse_reply(&output.stdout, output.status.success())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fix::journal;
    use crate::fixture::{self, ENV, Tree};

    fn tree() -> (tempfile::TempDir, Tree) {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        (dir, tree)
    }

    fn module_param() -> Action {
        Action::ModuleParam { module: "usbcore".into(), param: "autosuspend".into(), value: "-1".into() }
    }

    #[test]
    fn requests_travel_as_tagged_json() {
        let apply = Request::Apply { actions: vec![module_param()] };

        assert_eq!(serde_json::to_string(&Request::Revert).unwrap(), r#"{"request":"revert"}"#);
        assert_eq!(
            serde_json::to_string(&apply).unwrap(),
            r#"{"request":"apply","actions":[{"action":"module-param","module":"usbcore","param":"autosuspend","value":"-1"}]}"#
        );
        assert_eq!(serde_json::from_str::<Request>(&serde_json::to_string(&apply).unwrap()).unwrap(), apply);
    }

    #[test]
    fn the_privileged_command_is_vinux_itself_with_the_request_as_its_argument() {
        let argv = command_line("pkexec", Path::new("/usr/bin/vinux"), &Request::Revert);

        assert_eq!(argv, ["pkexec", "/usr/bin/vinux", "privileged", r#"{"request":"revert"}"#]);
    }

    #[test]
    fn a_terminal_gets_sudo_and_a_desktop_gets_the_graphical_prompt() {
        let (_dir, tree) = tree();
        tree.file("/usr/bin/sudo", "").file("/usr/bin/pkexec", "");
        let host = tree.host(ENV);

        assert_eq!(escalator(&host, Prompt::Terminal), Some("sudo"));
        assert_eq!(escalator(&host, Prompt::Desktop), Some("pkexec"));
    }

    #[test]
    fn a_terminal_falls_back_to_the_graphical_prompt_and_a_desktop_never_uses_sudo() {
        let (_dir, only_pkexec) = tree();
        only_pkexec.file("/usr/bin/pkexec", "");
        let (_dir2, only_sudo) = tree();
        only_sudo.file("/usr/bin/sudo", "");

        assert_eq!(escalator(&only_pkexec.host(ENV), Prompt::Terminal), Some("pkexec"));
        assert_eq!(escalator(&only_sudo.host(ENV), Prompt::Desktop), None);
    }

    #[test]
    fn a_captured_tree_is_changed_directly() {
        let (_dir, tree) = tree();
        fixture::hp_vr1000_fresh(&tree);
        let host = tree.host(ENV);

        let outcomes =
            perform(&host, &Request::Apply { actions: vec![module_param()] }, Prompt::Desktop).unwrap();

        assert_eq!(outcomes.len(), 1);
        assert!(!outcomes[0].failed());
        assert_eq!(journal(&host).len(), 1);

        perform(&host, &Request::Revert, Prompt::Desktop).unwrap();
        assert_eq!(journal(&host), []);
    }

    #[test]
    fn a_reply_is_read_whatever_the_exit_status() {
        let reply = br#"[{"result":"failed","description":"d","reason":"r"}]"#;

        let outcomes = parse_reply(reply, false).unwrap();

        assert_eq!(outcomes, [Outcome::Failed { description: "d".into(), reason: "r".into() }]);
    }

    #[test]
    fn no_reply_means_refused_or_garbled_depending_on_the_exit_status() {
        assert_eq!(parse_reply(b"", false), Err(EscalationError::Refused));
        assert!(matches!(parse_reply(b"hello", true), Err(EscalationError::Garbled(_))));
    }
}
