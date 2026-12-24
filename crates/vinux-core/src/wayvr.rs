//! Integrating WayVR: a window manager that puts the desktop's windows into
//! the headset, so you do not need every app to speak OpenXR itself.
//!
//! vinux does not install WayVR: that means fetching and trusting a binary
//! from the network, which is for the user to decide. What vinux does is
//! notice it, carry its saved layout into a live session, open it and close
//! it, so it works the same whichever VR session it rides on top of.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::Host;

/// Where WayVR looks for the layout the user locked in, and where it reads
/// the layout for the session that is starting now.
const CONFIG_DIR: &str = "wayvr";
const LOCKED_LAYOUT: &str = "headlock.json5";
const LIVE_LAYOUT: &str = "conf.d/zz-saved-state.json5";

/// Record of the WayVR vinux opened, under the XDG state directory.
const STATE: &str = "vinux/wayvr.json";

/// Names an installed WayVR release is found under, in `~/Applications` and
/// on `PATH`. Picking by name works because releases sort the way their
/// version numbers do: `WayVR-v26.8.0-x86_64.AppImage` before `v26.9.0`.
const APPIMAGE_PREFIX: &str = "WayVR-";
const APPIMAGE_SUFFIX: &str = ".AppImage";

/// `major.minor.patch` out of a name like `WayVR-v26.8.0-x86_64.AppImage`,
/// so releases sort the way their version numbers do and not the way their
/// digits do (`v9` is older than `v26`, even though `'9' > '2'`).
fn version(name: &str) -> Option<[u32; 3]> {
    let middle = name.strip_prefix(APPIMAGE_PREFIX)?.strip_suffix(APPIMAGE_SUFFIX)?;
    let version = middle.split('-').next()?.strip_prefix('v')?;
    let mut parts = version.split('.').map(|part| part.parse().ok());
    Some([parts.next()??, parts.next()??, parts.next()??])
}

/// The newest WayVR release this machine has, if any.
pub fn locate(host: &Host) -> Option<PathBuf> {
    let in_applications = host.home().map(|home| home.join("Applications")).into_iter();
    let newest = in_applications.flat_map(|dir| {
        let named = host.list(&dir).into_iter().filter_map(|name| Some((version(&name)?, name)));
        named.max_by_key(|(version, _)| *version).map(|(_, name)| dir.join(name))
    });
    newest.last()
}

/// Why WayVR cannot be opened right now, worth saying in that order.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Blocked {
    #[error(
        "WayVR is not installed. Get it from https://github.com/olekolek1000/wayvr-dashboard and put it in ~/Applications."
    )]
    NotInstalled,
    #[error(
        "WayVR has no saved layout yet. Open it once, lay your windows out and lock the layout, then close it."
    )]
    NoLayout,
    #[error("WayVR needs a VR session to put its windows into. Start one first.")]
    NoSession,
}

/// What stands in the way of opening WayVR, most telling first.
type Gate = fn(&Host, bool) -> Option<Blocked>;
const GATES: &[Gate] = &[
    |host, _| locate(host).is_none().then_some(Blocked::NotInstalled),
    |host, _| locked_layout(host).is_none_or(|layout| !host.is_file(layout)).then_some(Blocked::NoLayout),
    |_, session_running| (!session_running).then_some(Blocked::NoSession),
];

/// What WayVR would open with right now, or why it cannot.
pub fn check(host: &Host, session_running: bool) -> Result<PathBuf, Blocked> {
    match GATES.iter().find_map(|gate| gate(host, session_running)) {
        Some(blocked) => Err(blocked),
        None => Ok(locate(host).expect("the gates already checked it is installed")),
    }
}

fn locked_layout(host: &Host) -> Option<PathBuf> {
    host.config_home().map(|config| config.join(CONFIG_DIR).join(LOCKED_LAYOUT))
}

fn live_layout(host: &Host) -> Option<PathBuf> {
    host.config_home().map(|config| config.join(CONFIG_DIR).join(LIVE_LAYOUT))
}

/// Carries the locked layout into the file WayVR reads when it starts, so
/// every session opens the same way the user set it up.
pub fn prepare(host: &Host) -> std::io::Result<()> {
    let missing = || std::io::Error::other("WayVR has no saved layout to carry into the session");
    let (locked, live) = locked_layout(host).zip(live_layout(host)).ok_or_else(missing)?;
    let layout = host.read_raw(&locked).ok_or_else(missing)?;
    host.write_file(&live, &layout)
}

/// WayVR opened by vinux, or left open after vinux stopped tracking it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub owner: u32,
}

fn state_path(host: &Host) -> Option<PathBuf> {
    host.state_home().map(|state| state.join(STATE))
}

fn load(host: &Host) -> Option<State> {
    serde_json::from_str(&host.read_raw(state_path(host)?)?).ok()
}

/// WayVR vinux opened and has not stopped tracking, if it is still running.
pub fn running(host: &Host) -> Option<State> {
    load(host).filter(|state| Host::process_alive(state.owner))
}

/// Records that process `owner` is WayVR, opened by vinux.
pub fn begin(host: &Host, owner: u32) -> std::io::Result<()> {
    let record = state_path(host).ok_or_else(no_home)?;
    host.write_file(&record, &serde_json::to_string_pretty(&State { owner }).expect("a state is plain data"))
}

/// Forgets WayVR. Nothing it changed is undone: `vinux run` put the runtime
/// selection back, and the layout stays where WayVR itself keeps it.
pub fn end(host: &Host) -> std::io::Result<()> {
    host.remove_file(state_path(host).ok_or_else(no_home)?)
}

fn no_home() -> std::io::Error {
    std::io::Error::other("HOME is not set, so there is nowhere to keep WayVR's record")
}

/// Cleans up after a WayVR vinux lost track of. Returns whether there was one.
pub fn recover(host: &Host) -> std::io::Result<bool> {
    let abandoned = load(host).is_some_and(|state| !Host::process_alive(state.owner));
    if abandoned {
        end(host)?;
    }
    Ok(abandoned)
}

/// Whether WayVR was asked to stop, had already died, or was not running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    NotRunning,
    Asked(u32),
    Recovered,
}

/// Asks the WayVR vinux opened to stop. It cleans up by itself; `end` is for
/// when it cannot.
pub fn stop(host: &Host) -> std::io::Result<Stop> {
    let Some(state) = load(host) else { return Ok(Stop::NotRunning) };
    if !Host::process_alive(state.owner) {
        end(host)?;
        return Ok(Stop::Recovered);
    }
    let owner = i32::try_from(state.owner).ok().and_then(rustix::process::Pid::from_raw);
    let owner = owner.ok_or_else(|| std::io::Error::other("the record names no process"))?;
    rustix::process::kill_process(owner, rustix::process::Signal::TERM)?;
    Ok(Stop::Asked(state.owner))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{ENV, Tree};

    fn machine() -> (tempfile::TempDir, Tree, Host) {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        let host = tree.host(ENV);
        (dir, tree, host)
    }

    fn appimage(tree: &Tree, name: &str) {
        tree.executable(&format!("/home/vr/Applications/{name}"), "");
    }

    #[test]
    fn the_newest_release_by_name_is_found_among_other_appimages() {
        let (_dir, tree, host) = machine();
        for name in [
            "anicraft-0.3.0-linux-x86_64.AppImage",
            "WayVR-v26.8.0-x86_64.AppImage",
            "WayVR-v9.0.0-x86_64.AppImage",
        ] {
            appimage(&tree, name);
        }

        assert_eq!(locate(&host), Some(PathBuf::from("/home/vr/Applications/WayVR-v26.8.0-x86_64.AppImage")));
    }

    #[test]
    fn version_reads_major_minor_patch_numerically() {
        assert_eq!(version("WayVR-v26.8.0-x86_64.AppImage"), Some([26, 8, 0]));
        assert_eq!(version("WayVR-v9.0.0-x86_64.AppImage"), Some([9, 0, 0]));
        assert_eq!(version("anicraft-0.3.0-linux-x86_64.AppImage"), None);
        assert_eq!(version("WayVR-x86_64.AppImage"), None, "no version at all");
        assert!(version("WayVR-v26.8.1-x86_64.AppImage") > version("WayVR-v26.8.0-x86_64.AppImage"));
    }

    #[test]
    fn without_wayvr_installed_there_is_nothing_to_find() {
        let (_dir, tree, host) = machine();
        appimage(&tree, "anicraft-0.3.0-linux-x86_64.AppImage");

        assert_eq!(locate(&host), None);
    }

    #[test]
    fn what_stands_in_the_way_is_said_most_telling_first() {
        let (_dir, tree, host) = machine();
        assert_eq!(check(&host, true), Err(Blocked::NotInstalled));

        appimage(&tree, "WayVR-v26.8.0-x86_64.AppImage");
        assert_eq!(check(&host, true), Err(Blocked::NoLayout));

        tree.file("/home/vr/.config/wayvr/headlock.json5", "{}");
        assert_eq!(check(&host, false), Err(Blocked::NoSession));

        assert_eq!(
            check(&host, true),
            Ok(PathBuf::from("/home/vr/Applications/WayVR-v26.8.0-x86_64.AppImage"))
        );
    }

    #[test]
    fn preparing_carries_the_locked_layout_into_the_live_one() {
        let (_dir, tree, host) = machine();
        tree.file("/home/vr/.config/wayvr/headlock.json5", r#"{"sets": []}"#);

        prepare(&host).unwrap();

        let live =
            std::fs::read_to_string(tree.root().join("home/vr/.config/wayvr/conf.d/zz-saved-state.json5"));
        assert_eq!(live.unwrap(), r#"{"sets": []}"#);
    }

    #[test]
    fn preparing_without_a_locked_layout_fails_clearly() {
        let (_dir, _tree, host) = machine();

        let error = prepare(&host).unwrap_err();

        assert_eq!(error.to_string(), "WayVR has no saved layout to carry into the session");
    }

    #[test]
    fn a_record_marks_wayvr_as_running_until_its_owner_is_gone() {
        let (_dir, tree, host) = machine();
        assert_eq!(running(&host), None);

        begin(&host, std::process::id()).unwrap();

        assert_eq!(running(&host), Some(State { owner: std::process::id() }));
        assert!(tree.root().join("home/vr/.local/state/vinux/wayvr.json").is_file());

        end(&host).unwrap();
        assert_eq!(running(&host), None);
        assert!(!tree.root().join("home/vr/.local/state/vinux/wayvr.json").exists());
    }

    /// A process id the kernel never hands out.
    const NOBODY: u32 = 0x7fff_fff0;

    #[test]
    fn a_dead_owner_is_not_running_and_gets_cleaned_up() {
        let (_dir, tree, host) = machine();
        begin(&host, NOBODY).unwrap();

        assert_eq!(running(&host), None);
        assert!(recover(&host).unwrap());

        assert!(!tree.root().join("home/vr/.local/state/vinux/wayvr.json").exists());
        assert!(!recover(&host).unwrap(), "nothing left to recover");
    }

    #[test]
    fn stopping_asks_the_owner_and_cleans_up_after_a_dead_one() {
        let (_dir, tree, host) = machine();
        assert_eq!(stop(&host).unwrap(), Stop::NotRunning);

        let mut owner = std::process::Command::new("sleep")
            .arg("600")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        begin(&host, owner.id()).unwrap();

        assert_eq!(stop(&host).unwrap(), Stop::Asked(owner.id()));
        let status = owner.wait().unwrap();
        assert_eq!(std::os::unix::process::ExitStatusExt::signal(&status), Some(15));

        assert_eq!(stop(&host).unwrap(), Stop::Recovered);
        assert!(!tree.root().join("home/vr/.local/state/vinux/wayvr.json").exists());
    }
}
