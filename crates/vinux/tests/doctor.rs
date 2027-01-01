//! `vinux doctor` end to end: the real binary against captured machine trees.

use std::process::{Command, Output};

use vinux_core::fixture::{self, ENV, SharedLibrary, Tree, shared_library};

/// Runs `vinux doctor` on a fixture machine built by `setup`.
fn doctor(setup: fn(&Tree), args: &[&str]) -> Output {
    let dir = tempfile::tempdir().unwrap();
    setup(&Tree::new(dir.path()));
    Command::new(env!("CARGO_BIN_EXE_vinux"))
        .arg("doctor")
        .args(args)
        .env_clear()
        .envs(ENV.iter().copied())
        .env("VINUX_SYSROOT", dir.path())
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

#[test]
fn a_ready_machine_exits_0_with_a_ready_summary() {
    let output = doctor(fixture::hp_vr1000_ready, &[]);

    assert_eq!(output.status.code(), Some(0));
    let text = stdout(&output);
    assert!(text.starts_with("HP Windows Mixed Reality Headset (VR1000)\n"), "{text}");
    assert!(text.ends_with("Ready: 0 failed, 0 warnings, 9 passed\n"), "{text}");
}

#[test]
fn a_fresh_install_exits_1_and_says_how_to_fix_it() {
    let output = doctor(fixture::hp_vr1000_fresh, &[]);

    assert_eq!(output.status.code(), Some(1));
    let text = stdout(&output);
    assert!(text.contains("  FAIL  Monado is installed: `monado-service` is not on PATH"), "{text}");
    assert!(text.contains("        fix: Install Monado from your distro"), "{text}");
    assert!(text.ends_with("Not ready: 2 failed, 5 warnings, 3 passed\n"), "{text}");
}

#[test]
fn a_tracker_a_system_update_left_unable_to_load_is_a_warning_that_says_what_it_needs() {
    let output = doctor(
        |tree| {
            fixture::hp_vr1000_ready(tree);
            let basalt = SharedLibrary { needs: &["libopencv_core.so.500"], ..SharedLibrary::default() };
            tree.bytes("/usr/lib/libbasalt.so.2", &shared_library(&basalt))
                .file("/usr/lib/libopencv_core.so.501", "");
        },
        &[],
    );

    assert_eq!(output.status.code(), Some(0));
    let text = stdout(&output);
    assert!(
        text.contains(
            "  WARN  Basalt is installed for positional tracking: /usr/lib/libbasalt.so.2 cannot be loaded: it \
             needs libopencv_core.so.500, which is not installed\n"
        ),
        "{text}"
    );
    assert!(text.contains("build Basalt again"), "{text}");
    assert!(text.ends_with("Works with warnings: 0 failed, 1 warnings, 8 passed\n"), "{text}");
}

#[test]
fn no_headset_exits_3_and_lists_known_headsets() {
    let output = doctor(|_| {}, &[]);

    assert_eq!(output.status.code(), Some(3));
    assert!(stdout(&output).contains("vinux knows: HP Windows Mixed Reality Headset (VR1000)"));
}

#[test]
fn piped_output_is_plain_text() {
    let text = stdout(&doctor(fixture::hp_vr1000_fresh, &[]));

    assert!(text.contains("FAIL"), "{text}");
    assert!(!text.contains('\u{1b}'), "{text}");
}

#[test]
fn json_output_is_machine_readable_and_keeps_the_exit_code() {
    let output = doctor(fixture::hp_vr1000_fresh, &["--json"]);

    assert_eq!(output.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["verdict"], "not-ready");
    assert_eq!(report["headsets"][0]["id"], "hp-vr1000");
}
