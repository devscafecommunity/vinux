//! `vinux fix` and `vinux revert` end to end, against captured machine trees.
//! A captured tree belongs to the user, so nothing here asks for a password.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use vinux_core::fixture::{self, ENV, Tree};

const RULES: &str = "etc/udev/rules.d/70-vinux-hp-vr1000.rules";
const CAPABILITY: &str = "usr/bin/monado-service.xattr.security.capability";
const JOURNAL: &str = "var/lib/vinux/journal.json";

/// A machine that is ready except for Monado's capability.
fn ready_without_capability(tree: &Tree) {
    fixture::hp_vr1000_ready(tree);
    std::fs::remove_file(tree.root().join(CAPABILITY)).unwrap();
}

/// Runs `vinux <args>` on the machine in `root`, typing `input` at its prompt.
fn vinux(root: &Path, args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vinux"))
        .args(args)
        .env_clear()
        .envs(ENV.iter().copied())
        .env("VINUX_SYSROOT", root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

fn machine(setup: fn(&Tree)) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    setup(&Tree::new(dir.path()));
    dir
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

/// Root ignores file permissions and may change the live machine, so a few
/// tests have nothing to show when run as root.
fn is_root() -> bool {
    let id = Command::new("id").arg("-u").output().unwrap();
    String::from_utf8_lossy(&id.stdout).trim() == "0"
}

#[test]
fn a_dry_run_shows_the_plan_and_changes_nothing() {
    let dir = machine(fixture::hp_vr1000_unconfigured);

    // Not even a yes changes anything, typed or passed as a flag.
    let output = vinux(dir.path(), &["fix", "--dry-run"], "y\n");
    let insisting = vinux(dir.path(), &["fix", "--dry-run", "--yes"], "");

    let text = stdout(&output);
    assert_eq!(stdout(&insisting), text);
    assert!(!text.contains("Apply?"), "{text}");
    assert!(text.starts_with("vinux can make 2 changes:\n"), "{text}");
    assert!(
        text.contains("  1. Write /etc/udev/rules.d/70-vinux-hp-vr1000.rules and reload udev\n"),
        "{text}"
    );
    assert!(text.contains("You need to do these yourself:"), "{text}");
    assert!(!dir.path().join(RULES).exists());
    assert_eq!(output.status.code(), Some(1), "the machine is still not ready");
}

#[test]
fn answering_no_changes_nothing() {
    let dir = machine(fixture::hp_vr1000_unconfigured);

    let output = vinux(dir.path(), &["fix"], "n\n");

    let text = stdout(&output);
    assert!(text.contains("Apply? [y/N] "), "{text}");
    assert!(text.ends_with("Nothing was changed.\n"), "{text}");
    assert!(!dir.path().join(RULES).exists());
    assert!(!dir.path().join(JOURNAL).exists());
}

#[test]
fn answering_yes_applies_the_plan_and_shows_the_new_verdict() {
    let dir = machine(ready_without_capability);

    let output = vinux(dir.path(), &["fix"], "y\n");

    let text = stdout(&output);
    assert!(
        text.contains("  done       Give /usr/bin/monado-service the cap_sys_nice capability\n"),
        "{text}"
    );
    assert!(text.ends_with("Ready: 0 failed, 0 warnings, 9 passed\n"), "{text}");
    assert!(!text.contains("\n\n\n"), "sections are one blank line apart:\n{text}");
    assert!(dir.path().join(CAPABILITY).exists());
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn yes_skips_the_question_and_optional_includes_the_suggestions() {
    let dir = machine(ready_without_capability);

    let output = vinux(dir.path(), &["fix", "--yes", "--optional"], "");

    let text = stdout(&output);
    assert!(!text.contains("Apply?"), "{text}");
    assert!(!text.contains("\n\n\n"), "sections are one blank line apart:\n{text}");
    assert!(text.contains("  done       Set usbcore.autosuspend to -1, now and at every boot\n"), "{text}");
    assert!(text.ends_with("Ready: 0 failed, 0 warnings, 10 passed\n"), "{text}");
    let live = std::fs::read_to_string(dir.path().join("sys/module/usbcore/parameters/autosuspend")).unwrap();
    assert_eq!(live, "-1");
}

#[test]
fn fixing_writes_udev_rules_and_exits_1_while_manual_steps_remain() {
    let dir = machine(fixture::hp_vr1000_unconfigured);

    let output = vinux(dir.path(), &["fix", "--yes"], "");

    let rules = std::fs::read_to_string(dir.path().join(RULES)).unwrap();
    assert!(
        rules.contains(r#"ATTRS{idVendor}=="045e", ATTRS{idProduct}=="0659", TAG+="uaccess""#),
        "{rules}"
    );
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn a_change_that_fails_exits_1_even_when_the_headset_is_ready() {
    let dir = machine(|tree| {
        fixture::hp_vr1000_ready(tree);
        tree.file("/etc/tmpfiles.d", "a file where the directory should be");
    });

    let output = vinux(dir.path(), &["fix", "--yes", "--optional"], "");

    let text = stdout(&output);
    assert!(text.contains("  FAILED     Set usbcore.autosuspend to -1, now and at every boot\n"), "{text}");
    assert!(text.ends_with("Ready: 0 failed, 0 warnings, 9 passed\n"), "{text}");
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn a_machine_with_nothing_to_fix_says_so() {
    let dir = machine(fixture::hp_vr1000_ready);

    let output = vinux(dir.path(), &["fix", "--yes"], "");

    let text = stdout(&output);
    assert!(
        text.starts_with("Nothing vinux can change itself.\n\nOptional, included with --optional:\n"),
        "{text}"
    );
    assert!(!dir.path().join(JOURNAL).exists());
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn without_a_headset_there_is_nothing_to_fix() {
    let dir = machine(|_| {});

    let output = vinux(dir.path(), &["fix", "--yes"], "");

    assert!(stdout(&output).starts_with("No known headset is plugged in.\n"));
    assert_eq!(output.status.code(), Some(3));
}

#[test]
fn revert_undoes_what_fix_applied() {
    let dir = machine(fixture::hp_vr1000_unconfigured);
    vinux(dir.path(), &["fix", "--yes", "--optional"], "");
    assert!(dir.path().join(RULES).exists());

    let output = vinux(dir.path(), &["revert"], "y\n");

    let text = stdout(&output);
    assert!(text.starts_with("vinux will undo 3 changes, latest first:\n"), "{text}");
    assert!(text.contains("Undo? [y/N] "), "{text}");
    assert!(!text.contains("\n\n\n"), "sections are one blank line apart:\n{text}");
    assert!(
        text.contains(
            "  done       Undo: Write /etc/udev/rules.d/70-vinux-hp-vr1000.rules and reload udev\n"
        ),
        "{text}"
    );
    assert!(!dir.path().join(RULES).exists());
    assert!(!dir.path().join(CAPABILITY).exists());
    assert!(!dir.path().join(JOURNAL).exists());
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn an_undo_that_fails_exits_1_and_can_be_tried_again() {
    use std::os::unix::fs::PermissionsExt;
    if is_root() {
        return;
    }
    let dir = machine(fixture::hp_vr1000_unconfigured);
    vinux(dir.path(), &["fix", "--yes"], "");
    let rules_dir = dir.path().join("etc/udev/rules.d");
    let set_mode =
        |mode| std::fs::set_permissions(&rules_dir, std::fs::Permissions::from_mode(mode)).unwrap();

    set_mode(0o555);
    let stuck = vinux(dir.path(), &["revert", "--yes"], "");
    set_mode(0o755);
    let retried = vinux(dir.path(), &["revert", "--yes"], "");

    let text = stdout(&stuck);
    assert!(
        text.contains(
            "  FAILED     Undo: Write /etc/udev/rules.d/70-vinux-hp-vr1000.rules and reload udev\n"
        ),
        "{text}"
    );
    assert_eq!(stuck.status.code(), Some(1));
    assert_eq!(retried.status.code(), Some(0));
    assert!(!dir.path().join(RULES).exists());
    assert!(!dir.path().join(JOURNAL).exists());
}

#[test]
fn revert_keeps_everything_when_the_answer_is_no() {
    let dir = machine(fixture::hp_vr1000_unconfigured);
    vinux(dir.path(), &["fix", "--yes"], "");

    let output = vinux(dir.path(), &["revert"], "");

    assert!(stdout(&output).ends_with("Nothing was changed.\n"));
    assert!(dir.path().join(RULES).exists());
}

#[test]
fn revert_with_nothing_applied_says_so() {
    let dir = machine(fixture::hp_vr1000_unconfigured);

    let output = vinux(dir.path(), &["revert", "--yes"], "");

    assert_eq!(stdout(&output), "vinux has not changed anything on this machine.\n");
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn the_privileged_side_serves_a_request_and_replies_in_json() {
    let dir = machine(fixture::hp_vr1000_unconfigured);
    let request = r#"{"request":"apply","actions":[{"action":"file-capability","path":"/usr/bin/monado-service","capability":"cap_sys_nice"}]}"#;

    let output = vinux(dir.path(), &["privileged", request], "");

    assert_eq!(
        stdout(&output),
        "[{\"result\":\"done\",\"description\":\"Give /usr/bin/monado-service the cap_sys_nice capability\"}]\n"
    );
    assert!(dir.path().join(CAPABILITY).exists());
}

#[test]
fn the_privileged_side_refuses_what_vinux_does_not_do() {
    let dir = machine(fixture::hp_vr1000_unconfigured);
    let greedy = r#"{"request":"apply","actions":[{"action":"file-capability","path":"/usr/bin/monado-service","capability":"cap_sys_admin"}]}"#;

    let refused = vinux(dir.path(), &["privileged", greedy], "");
    let nonsense = vinux(dir.path(), &["privileged", r#"{"request":"format-disk"}"#], "");

    assert!(stdout(&refused).contains("\"result\":\"failed\""));
    assert!(!dir.path().join(CAPABILITY).exists());
    assert_eq!(refused.status.code(), Some(1));
    assert_eq!(nonsense.status.code(), Some(2));
    assert_eq!(stdout(&nonsense), "");
}

#[test]
fn the_privileged_side_does_nothing_on_the_live_machine_without_the_rights() {
    // As root this would be a real revert of the machine running the tests.
    if is_root() {
        return;
    }

    let output = Command::new(env!("CARGO_BIN_EXE_vinux"))
        .args(["privileged", r#"{"request":"revert"}"#])
        .env_remove("VINUX_SYSROOT")
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stdout(&output), "");
    assert!(String::from_utf8_lossy(&output.stderr).contains("administrator rights"));
}
