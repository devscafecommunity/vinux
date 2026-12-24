//! What a running session has changed, kept on disk so it can be put back
//! even when the session did not get to do it itself.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::Plan;
use crate::Host;

/// Where the OpenXR loader looks for the user's choice of runtime, under the
/// XDG config directory.
const ACTIVE_RUNTIME: &str = "openxr/1/active_runtime.json";
/// The session's record, under the XDG state directory.
const STATE: &str = "vinux/session.json";

/// What was at the user's runtime selection before the session replaced it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "was", rename_all = "kebab-case")]
pub enum Previous {
    Absent,
    /// A symlink, with its target as it was written.
    Link {
        target: PathBuf,
    },
    File {
        contents: String,
    },
}

/// A session that is running, or that ended without cleaning up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    /// The `vinux run` process that owns the session.
    pub owner: u32,
    pub headset: String,
    pub runtime: String,
    /// Name of the mode it runs in.
    pub mode: String,
    /// What the runtime selection was made to point at.
    pub selected: PathBuf,
    pub previous: Previous,
}

/// What asking a session to stop came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// There was no session.
    NotRunning,
    /// The session's owner was told to stop; it cleans up by itself.
    Asked(u32),
    /// The session had died; what it left behind was put back.
    Recovered,
}

fn state_path(host: &Host) -> Option<PathBuf> {
    host.state_home().map(|state| state.join(STATE))
}

fn selection_path(host: &Host) -> Option<PathBuf> {
    host.config_home().map(|config| config.join(ACTIVE_RUNTIME))
}

fn no_home() -> std::io::Error {
    std::io::Error::other("HOME is not set, so there is nowhere to keep the session's record")
}

/// Whether process `pid` exists. Sessions are owned by real processes even
/// when vinux looks at a captured machine, so this asks the real kernel.
fn is_alive(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists()
}

fn load(host: &Host) -> Option<State> {
    serde_json::from_str(&host.read_raw(state_path(host)?)?).ok()
}

/// The session that is running right now, if there is one.
pub fn running(host: &Host) -> Option<State> {
    load(host).filter(|state| is_alive(state.owner))
}

/// Selects the plan's runtime for a session owned by process `owner`. What
/// was selected before is written down first, so it can always be put back.
pub fn begin(host: &Host, plan: &Plan, owner: u32) -> std::io::Result<State> {
    let (record, selection) = state_path(host).zip(selection_path(host)).ok_or_else(no_home)?;
    let previous = match (host.link_target(&selection), host.read_raw(&selection)) {
        (Some(target), _) => Previous::Link { target },
        (None, Some(contents)) => Previous::File { contents },
        (None, None) => Previous::Absent,
    };
    let state = State {
        owner,
        headset: plan.headset.clone(),
        runtime: plan.runtime.clone(),
        mode: plan.mode.name.clone(),
        selected: host.resolve(&plan.manifest),
        previous,
    };
    host.write_file(&record, &serde_json::to_string_pretty(&state).expect("a state is plain data"))?;
    host.write_link(&selection, &state.selected)?;
    Ok(state)
}

/// Puts the runtime selection back and forgets the session. A selection
/// that something else changed in the meantime is left as it is.
pub fn end(host: &Host) -> std::io::Result<()> {
    let (record, selection) = state_path(host).zip(selection_path(host)).ok_or_else(no_home)?;
    let Some(state) = load(host) else { return Ok(()) };
    if host.link_target(&selection).as_ref() == Some(&state.selected) {
        match &state.previous {
            Previous::Absent => host.remove_file(&selection)?,
            Previous::Link { target } => host.write_link(&selection, target)?,
            Previous::File { contents } => {
                host.remove_file(&selection)?;
                host.write_file(&selection, contents)?;
            }
        }
    }
    host.remove_file(&record)
}

/// Cleans up after a session whose owner is gone. Returns whether there was
/// one.
pub fn recover(host: &Host) -> std::io::Result<bool> {
    let abandoned = load(host).is_some_and(|state| !is_alive(state.owner));
    if abandoned {
        end(host)?;
    }
    Ok(abandoned)
}

/// Asks the running session to stop. Its owner puts everything back.
pub fn stop(host: &Host) -> std::io::Result<Stop> {
    let Some(state) = load(host) else { return Ok(Stop::NotRunning) };
    if !is_alive(state.owner) {
        end(host)?;
        return Ok(Stop::Recovered);
    }
    let owner = i32::try_from(state.owner).ok().and_then(rustix::process::Pid::from_raw);
    let owner = owner.ok_or_else(|| std::io::Error::other("the session's record names no process"))?;
    rustix::process::kill_process(owner, rustix::process::Signal::TERM)?;
    Ok(Stop::Asked(state.owner))
}

/// Removes the socket a runtime left behind when it was killed. The runtime
/// refuses to start while the file is there. Only call this when no runtime
/// is running.
pub fn clear_stale_socket(host: &Host, plan: &Plan) -> std::io::Result<()> {
    host.remove_file(&plan.socket)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{self, ENV, Tree};
    use crate::run::plan;

    const SELECTION: &str = "home/vr/.config/openxr/1/active_runtime.json";
    const RECORD: &str = "home/vr/.local/state/vinux/session.json";
    /// A process id the kernel never hands out.
    const NOBODY: u32 = 0x7fff_fff0;

    fn me() -> u32 {
        std::process::id()
    }

    fn machine() -> (tempfile::TempDir, Tree, Host, Plan) {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        fixture::hp_vr1000_ready(&tree);
        let host = tree.host(&[ENV, &[("XDG_RUNTIME_DIR", "/run/user/1000")]].concat());
        let plan = plan(&host, None).unwrap();
        (dir, tree, host, plan)
    }

    fn selection(tree: &Tree) -> Option<PathBuf> {
        std::fs::read_link(tree.root().join(SELECTION)).ok()
    }

    #[test]
    fn a_session_selects_its_runtime_and_writes_down_what_was_there() {
        let (_dir, tree, host, plan) = machine();
        let before = selection(&tree).unwrap();

        let state = begin(&host, &plan, me()).unwrap();

        let manifest = tree.root().join("usr/share/openxr/1/openxr_monado.json");
        assert_eq!(selection(&tree), Some(manifest.clone()));
        assert_eq!(state.selected, manifest);
        assert_eq!(state.previous, Previous::Link { target: before });
        assert_eq!((state.mode.as_str(), state.runtime.as_str()), ("Rotation only", "Monado"));
        assert_eq!(running(&host), Some(state));
        assert!(tree.root().join(RECORD).is_file());
    }

    #[test]
    fn ending_puts_the_selection_back_whatever_it_was() {
        type Arrange = fn(&Tree);
        let cases: [(Arrange, Previous); 3] = [
            (
                |_| {},
                Previous::Link { target: "../../../../../usr/share/openxr/1/openxr_monado.json".into() },
            ),
            (|tree| std::fs::remove_file(tree.root().join(SELECTION)).unwrap(), Previous::Absent),
            (
                |tree| {
                    std::fs::remove_file(tree.root().join(SELECTION)).unwrap();
                    tree.file("/home/vr/.config/openxr/1/active_runtime.json", "{\"mine\": true}");
                },
                Previous::File { contents: "{\"mine\": true}".into() },
            ),
        ];

        for (arrange, previous) in cases {
            let (_dir, tree, host, plan) = machine();
            arrange(&tree);
            let at = tree.root().join(SELECTION);
            let before = (std::fs::read_link(&at).ok(), std::fs::read_to_string(&at).ok());

            assert_eq!(begin(&host, &plan, me()).unwrap().previous, previous);
            end(&host).unwrap();

            let after = (std::fs::read_link(&at).ok(), std::fs::read_to_string(&at).ok());
            assert_eq!(after, before, "{previous:?}");
            assert!(std::fs::symlink_metadata(&at).is_ok() == (previous != Previous::Absent));
            assert_eq!(running(&host), None);
            assert!(!tree.root().join(RECORD).exists());
        }
    }

    #[test]
    fn a_selection_someone_else_changed_meanwhile_is_left_alone() {
        let (_dir, tree, host, plan) = machine();
        begin(&host, &plan, me()).unwrap();
        host.write_link("/home/vr/.config/openxr/1/active_runtime.json", "/opt/other/runtime.json").unwrap();

        end(&host).unwrap();

        assert_eq!(selection(&tree), Some(PathBuf::from("/opt/other/runtime.json")));
        assert!(!tree.root().join(RECORD).exists());
    }

    #[test]
    fn ending_without_a_session_changes_nothing() {
        let (_dir, tree, host, _plan) = machine();
        let before = selection(&tree);

        end(&host).unwrap();

        assert_eq!(selection(&tree), before);
    }

    #[test]
    fn a_session_whose_owner_died_is_not_running_and_gets_cleaned_up() {
        let (_dir, tree, host, plan) = machine();
        let before = selection(&tree);
        begin(&host, &plan, NOBODY).unwrap();

        assert_eq!(running(&host), None);
        assert!(recover(&host).unwrap());

        assert_eq!(selection(&tree), before);
        assert!(!tree.root().join(RECORD).exists());
        assert!(!recover(&host).unwrap(), "nothing left to recover");
    }

    #[test]
    fn a_live_session_is_not_recovered_from_under_its_owner() {
        let (_dir, tree, host, plan) = machine();
        begin(&host, &plan, me()).unwrap();

        assert!(!recover(&host).unwrap());

        assert!(tree.root().join(RECORD).is_file());
    }

    #[test]
    fn stopping_asks_the_owner_and_cleans_up_after_a_dead_one() {
        let (_dir, tree, host, plan) = machine();
        assert_eq!(stop(&host).unwrap(), Stop::NotRunning);

        let mut owner = std::process::Command::new("sleep")
            .arg("600")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        begin(&host, &plan, owner.id()).unwrap();
        assert_eq!(stop(&host).unwrap(), Stop::Asked(owner.id()));
        let status = owner.wait().unwrap();
        assert_eq!(std::os::unix::process::ExitStatusExt::signal(&status), Some(15), "it was sent SIGTERM");

        assert_eq!(stop(&host).unwrap(), Stop::Recovered);
        assert!(!tree.root().join(RECORD).exists());
    }

    #[test]
    fn a_socket_left_by_a_killed_runtime_is_removed() {
        let (_dir, tree, host, plan) = machine();
        tree.file("/run/user/1000/monado_comp_ipc", "");

        clear_stale_socket(&host, &plan).unwrap();
        clear_stale_socket(&host, &plan).unwrap();

        assert!(!tree.root().join("run/user/1000/monado_comp_ipc").exists());
    }
}
