//! Applying actions, remembering how to undo them, and undoing them.

use serde::{Deserialize, Serialize};

use super::action::Action;
use super::effect::{Effect, execute, perform_all};
use crate::Host;

/// Where vinux records what it changed, so `vinux revert` can put it back.
pub const JOURNAL: &str = "/var/lib/vinux/journal.json";

/// One applied action and the effects that undo it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Applied {
    pub description: String,
    pub undo: Vec<Effect>,
}

/// What became of one action, or of undoing one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "kebab-case")]
pub enum Outcome {
    Done {
        description: String,
    },
    /// The machine was already in the wanted state.
    Unchanged {
        description: String,
    },
    Failed {
        description: String,
        reason: String,
    },
}

impl Outcome {
    pub fn description(&self) -> &str {
        match self {
            Self::Done { description }
            | Self::Unchanged { description }
            | Self::Failed { description, .. } => description,
        }
    }

    pub fn failed(&self) -> bool {
        matches!(self, Self::Failed { .. })
    }
}

/// Reads the journal. A missing file is an empty journal; a file that cannot
/// be understood is an error, because overwriting it would lose the way back.
fn load(host: &Host) -> Result<Vec<Applied>, String> {
    let Some(text) = host.read_raw(JOURNAL) else { return Ok(Vec::new()) };
    serde_json::from_str(&text).map_err(|error| format!("{JOURNAL} cannot be read: {error}"))
}

/// Reads the journal in order to act on it. What it says is carried out with
/// administrator rights, so it has to be a file only the administrator could
/// have written.
fn load_trusted(host: &Host) -> Result<Vec<Applied>, String> {
    if host.is_file(JOURNAL) && !host.is_private(JOURNAL) {
        return Err(format!(
            "{JOURNAL} can be written by someone other than the administrator, so vinux will not act on \
             it. Restore its owner and permissions, or remove it."
        ));
    }
    load(host)
}

/// Writes the journal as it stands, even when empty.
fn store(host: &Host, entries: &[Applied]) -> Result<(), String> {
    let text = serde_json::to_string_pretty(entries).expect("the journal is plain data");
    host.write_private_file(JOURNAL, &(text + "\n"))
        .map_err(|error| format!("could not record the change in {JOURNAL}: {error}"))
}

/// Writes the journal, or removes it once there is nothing left to undo.
fn save(host: &Host, entries: &[Applied]) -> Result<(), String> {
    if entries.is_empty() {
        return host.remove_file(JOURNAL).map_err(|error| format!("could not remove {JOURNAL}: {error}"));
    }
    store(host, entries)
}

/// Everything vinux has applied on this machine and not reverted, oldest first.
pub fn journal(host: &Host) -> Vec<Applied> {
    load(host).unwrap_or_default()
}

/// Applies actions one by one. Each is independent: a failure is reported and
/// the rest still run. The journal is saved after every action, so an
/// interrupted run can still be reverted.
pub fn apply(host: &Host, actions: &[Action]) -> Vec<Outcome> {
    let fail_all = |reason: String| -> Vec<Outcome> {
        let failed =
            |action: &Action| Outcome::Failed { description: action.describe(), reason: reason.clone() };
        actions.iter().map(failed).collect()
    };
    // Nothing is changed unless the way back can be written down.
    let mut entries = match load_trusted(host).and_then(|entries| store(host, &entries).map(|()| entries)) {
        Ok(entries) => entries,
        Err(reason) => return fail_all(reason),
    };

    actions
        .iter()
        .map(|action| {
            let outcome = apply_one(host, action, &mut entries);
            match save(host, &entries) {
                Ok(()) => outcome,
                Err(reason) => Outcome::Failed { description: action.describe(), reason },
            }
        })
        .collect()
}

fn apply_one(host: &Host, action: &Action, entries: &mut Vec<Applied>) -> Outcome {
    let description = action.describe();
    if let Err(reason) = action.validate() {
        return Outcome::Failed { description, reason };
    }

    let mut executed = execute(host, &action.effects(host));
    let (error, changed) = (executed.error.take(), executed.changed());
    if changed {
        entries.push(Applied { description: description.clone(), undo: executed.undo() });
    }
    match (error, changed) {
        (Some(reason), _) => Outcome::Failed { description, reason },
        (None, true) => Outcome::Done { description },
        (None, false) => Outcome::Unchanged { description },
    }
}

/// Undoes everything in the journal, latest first. An undo that fails stays
/// in the journal so it can be tried again.
pub fn revert(host: &Host) -> Vec<Outcome> {
    let failed = |description: &str, reason| Outcome::Failed { description: description.to_owned(), reason };
    let entries = match load_trusted(host) {
        Ok(entries) => entries,
        Err(reason) => return vec![failed("Undo what vinux changed", reason)],
    };

    let mut kept = Vec::new();
    let mut outcomes = Vec::new();
    for applied in entries.into_iter().rev() {
        let description = format!("Undo: {}", applied.description);
        match perform_all(host, &applied.undo) {
            Ok(()) => outcomes.push(Outcome::Done { description }),
            Err(reason) => {
                outcomes.push(Outcome::Failed { description, reason });
                kept.insert(0, applied);
            }
        }
    }
    outcomes.extend(save(host, &kept).err().map(|reason| failed("Update the journal", reason)));
    outcomes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fix::udev::UdevDevice;
    use crate::fixture::{self, ENV, Tree};
    use crate::{caps, doctor};

    const RULES: &str = "/etc/udev/rules.d/70-vinux-hp-vr1000.rules";
    const TMPFILES: &str = "/etc/tmpfiles.d/vinux-usbcore-autosuspend.conf";
    const AUTOSUSPEND: &str = "/sys/module/usbcore/parameters/autosuspend";
    const MONADO: &str = "/usr/bin/monado-service";

    /// The headset plugged into a machine with Monado installed and nothing set up.
    fn machine() -> (tempfile::TempDir, Tree) {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        fixture::hp_vr1000_unconfigured(&tree);
        (dir, tree)
    }

    fn udev_rules(keep_awake: bool) -> Action {
        Action::UdevRules {
            recipe: "hp-vr1000".into(),
            devices: vec![UdevDevice { id: "03f0:0367".parse().unwrap(), uaccess: true, keep_awake }],
        }
    }

    fn everything() -> Vec<Action> {
        vec![
            udev_rules(true),
            Action::FileCapability { path: MONADO.into(), capability: "cap_sys_nice".into() },
            Action::ModuleParam { module: "usbcore".into(), param: "autosuspend".into(), value: "-1".into() },
        ]
    }

    fn results(outcomes: &[Outcome]) -> Vec<&str> {
        outcomes
            .iter()
            .map(|outcome| match outcome {
                Outcome::Done { .. } => "done",
                Outcome::Unchanged { .. } => "unchanged",
                Outcome::Failed { .. } => "failed",
            })
            .collect()
    }

    #[test]
    fn applying_changes_the_machine_and_journals_every_action() {
        let (_dir, tree) = machine();
        let host = tree.host(ENV);

        let outcomes = apply(&host, &everything());

        assert_eq!(results(&outcomes), ["done", "done", "done"]);
        assert!(host.read_raw(RULES).unwrap().contains(r#"TAG+="uaccess""#));
        assert!(caps::parse(&host.xattr(MONADO, caps::XATTR).unwrap()).unwrap().grants(23));
        assert_eq!(host.read(AUTOSUSPEND).as_deref(), Some("-1"));
        assert!(host.read_raw(TMPFILES).unwrap().ends_with("- - - - -1\n"));
        let descriptions: Vec<String> =
            journal(&host).into_iter().map(|applied| applied.description).collect();
        assert_eq!(
            descriptions,
            [
                "Write /etc/udev/rules.d/70-vinux-hp-vr1000.rules and reload udev",
                "Give /usr/bin/monado-service the cap_sys_nice capability",
                "Set usbcore.autosuspend to -1, now and at every boot",
            ]
        );
    }

    #[test]
    fn the_doctor_sees_what_was_applied() {
        let (_dir, tree) = machine();
        let host = tree.host(ENV);

        apply(&host, &everything());

        let report = doctor::run(&host);
        let status = |id: &str| report.headsets[0].findings.iter().find(|f| f.id == id).unwrap().status;
        assert_eq!(status("monado-priority"), crate::check::Status::Pass);
        assert_eq!(status("usb-autosuspend-global"), crate::check::Status::Pass);
    }

    #[test]
    fn applying_again_changes_nothing_and_journals_nothing_new() {
        let (_dir, tree) = machine();
        let host = tree.host(ENV);
        apply(&host, &everything());

        let outcomes = apply(&host, &everything());

        assert_eq!(results(&outcomes), ["unchanged", "unchanged", "unchanged"]);
        assert_eq!(journal(&host).len(), 3);
    }

    #[test]
    fn reverting_puts_the_machine_back_and_clears_the_journal() {
        let (_dir, tree) = machine();
        let host = tree.host(ENV);
        apply(&host, &everything());

        let outcomes = revert(&host);

        assert_eq!(results(&outcomes), ["done", "done", "done"]);
        assert_eq!(outcomes[0].description(), "Undo: Set usbcore.autosuspend to -1, now and at every boot");
        assert_eq!(host.read_raw(RULES), None);
        assert_eq!(host.read_raw(TMPFILES), None);
        assert_eq!(host.xattr(MONADO, caps::XATTR), None);
        assert_eq!(host.read(AUTOSUSPEND).as_deref(), Some("2"));
        assert_eq!(journal(&host), []);
        assert!(!host.is_file(JOURNAL));
    }

    #[test]
    fn reverting_after_two_rounds_restores_the_state_before_the_first() {
        let (_dir, tree) = machine();
        let host = tree.host(ENV);
        apply(&host, &[udev_rules(true)]);
        apply(&host, &[udev_rules(false)]);
        assert!(!host.read_raw(RULES).unwrap().contains("power/control"));

        revert(&host);

        assert_eq!(host.read_raw(RULES), None);
        assert_eq!(journal(&host), []);
    }

    #[test]
    fn reverting_gives_a_file_back_the_capabilities_it_had_before() {
        let (_dir, tree) = machine();
        let net_admin = caps::FileCaps::default().with(12).encode();
        tree.xattr(MONADO, caps::XATTR, &net_admin);
        let host = tree.host(ENV);
        apply(&host, &everything());

        revert(&host);

        assert_eq!(host.xattr(MONADO, caps::XATTR), Some(net_admin));
    }

    #[test]
    fn an_action_that_is_refused_touches_nothing() {
        let (_dir, tree) = machine();
        let host = tree.host(ENV);
        let greedy = Action::FileCapability { path: MONADO.into(), capability: "cap_sys_admin".into() };

        let outcomes = apply(&host, &[greedy]);

        assert_eq!(
            outcomes,
            [Outcome::Failed {
                description: "Give /usr/bin/monado-service the cap_sys_admin capability".into(),
                reason: "vinux does not hand out `cap_sys_admin`, only cap_sys_nice".into(),
            }]
        );
        assert_eq!(host.xattr(MONADO, caps::XATTR), None);
        assert!(!host.is_file(JOURNAL));
    }

    #[test]
    fn a_failure_is_reported_the_rest_still_runs_and_partial_work_can_be_reverted() {
        let (_dir, tree) = machine();
        let host = tree.host(ENV);
        let no_such_param =
            Action::ModuleParam { module: "usbcore".into(), param: "nope".into(), value: "1".into() };

        let outcomes = apply(&host, &[no_such_param, udev_rules(true)]);

        assert_eq!(results(&outcomes), ["failed", "done"]);
        let Outcome::Failed { reason, .. } = &outcomes[0] else { panic!("first action fails") };
        assert!(reason.starts_with("could not write 1 to /sys/module/usbcore/parameters/nope: "), "{reason}");
        assert!(
            host.is_file("/etc/tmpfiles.d/vinux-usbcore-nope.conf"),
            "the file was written before the failure"
        );

        revert(&host);

        assert!(!host.is_file("/etc/tmpfiles.d/vinux-usbcore-nope.conf"));
        assert_eq!(host.read_raw(RULES), None);
    }

    #[test]
    fn nothing_is_applied_when_the_journal_cannot_be_written() {
        let (_dir, tree) = machine();
        tree.file("/var/lib", "a file where the journal's directory should go");
        let host = tree.host(ENV);

        let outcomes = apply(&host, &everything());

        assert_eq!(results(&outcomes), ["failed", "failed", "failed"]);
        let Outcome::Failed { reason, .. } = &outcomes[0] else { panic!("every action fails") };
        assert!(
            reason.starts_with("could not record the change in /var/lib/vinux/journal.json: "),
            "{reason}"
        );
        assert_eq!(host.read_raw(RULES), None);
    }

    #[test]
    fn a_journal_that_cannot_be_understood_is_never_overwritten() {
        let (_dir, tree) = machine();
        tree.file(JOURNAL, "not json");
        let host = tree.host(ENV);

        let applied = apply(&host, &everything());
        let reverted = revert(&host);

        assert_eq!(results(&applied), ["failed", "failed", "failed"]);
        assert_eq!(results(&reverted), ["failed"]);
        assert_eq!(host.read_raw(JOURNAL).as_deref(), Some("not json"));
        assert_eq!(host.read_raw(RULES), None);
    }

    #[test]
    fn a_journal_someone_else_could_have_written_is_not_acted_on() {
        use std::os::unix::fs::PermissionsExt;
        // The file itself, then the directory that would let it be swapped.
        for (path, mode) in [("var/lib/vinux/journal.json", 0o666), ("var/lib/vinux", 0o777)] {
            let (_dir, tree) = machine();
            let host = tree.host(ENV);
            apply(&host, &[udev_rules(true)]);
            std::fs::set_permissions(tree.root().join(path), std::fs::Permissions::from_mode(mode)).unwrap();

            let reverted = revert(&host);
            let applied = apply(&host, &everything());

            assert_eq!(
                reverted,
                [Outcome::Failed {
                    description: "Undo what vinux changed".into(),
                    reason: "/var/lib/vinux/journal.json can be written by someone other than the \
                             administrator, so vinux will not act on it. Restore its owner and permissions, \
                             or remove it."
                        .into(),
                }]
            );
            assert_eq!(results(&applied), ["failed", "failed", "failed"]);
            assert!(host.is_file(RULES), "nothing was undone");
            assert_eq!(host.xattr(MONADO, caps::XATTR), None, "nothing was applied");
        }
    }

    #[test]
    fn the_journal_is_private_whatever_the_umask_says() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, tree) = machine();
        let host = tree.host(ENV);
        // What a permissive umask would have left behind.
        std::fs::create_dir_all(tree.root().join("var/lib/vinux")).unwrap();
        std::fs::set_permissions(tree.root().join("var/lib/vinux"), std::fs::Permissions::from_mode(0o777))
            .unwrap();

        apply(&host, &[udev_rules(true)]);

        assert!(host.is_private(JOURNAL));
        assert_eq!(results(&revert(&host)), ["done"]);
    }

    #[test]
    fn reverting_with_nothing_applied_does_nothing() {
        let (_dir, tree) = machine();

        assert_eq!(revert(&tree.host(ENV)), []);
    }

    #[test]
    fn an_undo_that_fails_stays_in_the_journal_for_another_try() {
        let (_dir, tree) = machine();
        let host = tree.host(ENV);
        apply(&host, &everything());
        std::fs::remove_file(tree.root().join(AUTOSUSPEND.trim_start_matches('/'))).unwrap();

        let outcomes = revert(&host);

        assert_eq!(results(&outcomes), ["failed", "done", "done"]);
        let left: Vec<String> = journal(&host).into_iter().map(|applied| applied.description).collect();
        assert_eq!(left, ["Set usbcore.autosuspend to -1, now and at every boot"]);
    }
}
