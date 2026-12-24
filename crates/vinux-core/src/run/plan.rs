//! Deciding what a session would start, and whether it may.

use std::path::PathBuf;

use crate::doctor::{self, HeadsetReport, Report, Verdict};
use crate::recipe::Mode;
use crate::{Catalog, Host};

/// A runtime vinux knows how to start.
struct Runtime {
    /// As recipes name it.
    name: &'static str,
    program: &'static str,
    /// Its OpenXR manifest, in `share/openxr/1` of the prefix it is installed in.
    manifest: &'static str,
    /// The socket it listens on once it accepts applications, in the user's
    /// runtime directory.
    socket: &'static str,
}

const RUNTIMES: &[Runtime] = &[Runtime {
    name: "Monado",
    program: "monado-service",
    manifest: "openxr_monado.json",
    socket: "monado_comp_ipc",
}];

/// Everything needed to start a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Id of the headset's recipe.
    pub recipe: String,
    pub headset: String,
    pub runtime: String,
    pub mode: Mode,
    pub program: PathBuf,
    /// The runtime's OpenXR manifest, selected while the session runs.
    pub manifest: PathBuf,
    /// Appears when the runtime accepts applications.
    pub socket: PathBuf,
}

/// Why a session cannot start.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Blocked {
    #[error("No headset vinux knows is plugged in.")]
    NoHeadset,
    #[error("This headset has no mode `{mode}`. It has: {}.", known.join(", "))]
    UnknownMode { mode: String, known: Vec<String> },
    #[error("vinux cannot start {runtime} yet. It starts Monado.")]
    Unsupported { runtime: String },
    #[error("{program} is not installed.")]
    NotInstalled { program: String },
    #[error("{program} is installed without its OpenXR manifest, {}.", manifest.display())]
    NoManifest { program: String, manifest: PathBuf },
    #[error("{0} to fix first. `vinux doctor` lists them, and `vinux fix` can make some of them go away.")]
    NotReady(String),
    #[error("A VR runtime is already running ({program}, process {pid}). Stop it where it was started.")]
    RuntimeRunning { program: String, pid: u32 },
    #[error("XDG_RUNTIME_DIR is not set, so there is nowhere for the runtime's socket.")]
    NoRuntimeDir,
}

/// The ways `recipe` can be run, the default first. A recipe that names none
/// has one: the runtime as it comes.
pub fn modes(modes: &[Mode]) -> Vec<Mode> {
    let plain = Mode {
        id: "default".to_owned(),
        name: "Default".to_owned(),
        description: "The runtime as it comes.".to_owned(),
        env: Default::default(),
    };
    if modes.is_empty() { vec![plain] } else { modes.to_vec() }
}

/// The modes of the headset that is plugged in. Empty without a headset.
pub fn available_modes(host: &Host) -> Vec<Mode> {
    let catalog = Catalog::load(host);
    let report = doctor::run_with(host, &catalog);
    let recipe = report.headsets.first().and_then(|headset| catalog.get(&headset.id));
    recipe.map_or_else(Vec::new, |recipe| modes(&recipe.modes))
}

/// What `vinux run` would start for the headset that is plugged in, in
/// `mode` or else in the headset's default mode.
pub fn plan(host: &Host, mode: Option<&str>) -> Result<Plan, Blocked> {
    let catalog = Catalog::load(host);
    let report = doctor::run_with(host, &catalog);
    let headset = report.headsets.first().ok_or(Blocked::NoHeadset)?;
    let known = modes(catalog.get(&headset.id).map_or(&[], |recipe| &recipe.modes));
    let mode = match mode {
        None => known[0].clone(),
        Some(wanted) => {
            known.iter().find(|mode| mode.id == wanted).cloned().ok_or_else(|| Blocked::UnknownMode {
                mode: wanted.to_owned(),
                known: known.iter().map(|mode| mode.id.clone()).collect(),
            })?
        }
    };
    let runtime = RUNTIMES
        .iter()
        .find(|runtime| runtime.name == headset.runtime)
        .ok_or_else(|| Blocked::Unsupported { runtime: headset.runtime.clone() })?;
    let program = host
        .which(runtime.program)
        .ok_or_else(|| Blocked::NotInstalled { program: runtime.program.to_owned() })?;
    let manifest = manifest_of(&program, runtime);
    let draft = Plan {
        recipe: headset.id.clone(),
        headset: headset.name.clone(),
        runtime: runtime.name.to_owned(),
        mode,
        program,
        manifest,
        socket: host.runtime_dir().ok_or(Blocked::NoRuntimeDir)?.join(runtime.socket),
    };
    let obstacle = GATES.iter().find_map(|gate| gate(host, &report, headset, runtime, &draft));
    obstacle.map_or(Ok(draft), Err)
}

/// The manifest that belongs to an installed runtime: `bin/<program>` and
/// `share/openxr/1/<manifest>` share a prefix, in `/usr` and in a prefix
/// Envision built.
fn manifest_of(program: &std::path::Path, runtime: &Runtime) -> PathBuf {
    let prefix = program.parent().and_then(|bin| bin.parent()).unwrap_or(std::path::Path::new("/usr"));
    prefix.join("share/openxr/1").join(runtime.manifest)
}

type Gate = fn(&Host, &Report, &HeadsetReport, &Runtime, &Plan) -> Option<Blocked>;

/// What can stand in the way of an otherwise complete plan, most telling first.
const GATES: &[Gate] = &[
    |host, _, _, runtime, plan| {
        (!host.is_file(&plan.manifest)).then(|| Blocked::NoManifest {
            program: runtime.program.to_owned(),
            manifest: plan.manifest.clone(),
        })
    },
    |_, report, _, _, _| {
        let failed = report.count(crate::check::Status::Fail);
        let problems =
            if failed == 1 { "1 problem has".to_owned() } else { format!("{failed} problems have") };
        (report.verdict() == Verdict::NotReady).then_some(Blocked::NotReady(problems))
    },
    |host, _, _, runtime, _| {
        let pid = host.processes_named(runtime.program).into_iter().next()?;
        Some(Blocked::RuntimeRunning { program: runtime.program.to_owned(), pid })
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{self, ENV, Tree};

    const RUNTIME_DIR: (&str, &str) = ("XDG_RUNTIME_DIR", "/run/user/1000");

    fn machine(setup: fn(&Tree)) -> (tempfile::TempDir, Tree, Host) {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        setup(&tree);
        let host = tree.host(&[ENV, &[RUNTIME_DIR]].concat());
        (dir, tree, host)
    }

    #[test]
    fn a_ready_machine_starts_monado_in_the_headsets_default_mode() {
        let (_dir, _tree, host) = machine(fixture::hp_vr1000_ready);

        let plan = plan(&host, None).unwrap();

        assert_eq!(plan.recipe, "hp-vr1000");
        assert_eq!(plan.headset, "HP Windows Mixed Reality Headset (VR1000)");
        assert_eq!(plan.runtime, "Monado");
        assert_eq!(plan.mode.id, "rotation-only");
        assert_eq!(plan.mode.env.get("WMR_SLAM").map(String::as_str), Some("0"));
        assert_eq!(plan.program, PathBuf::from("/usr/bin/monado-service"));
        assert_eq!(plan.manifest, PathBuf::from("/usr/share/openxr/1/openxr_monado.json"));
        assert_eq!(plan.socket, PathBuf::from("/run/user/1000/monado_comp_ipc"));
    }

    #[test]
    fn another_mode_can_be_asked_for_by_id() {
        let (_dir, _tree, host) = machine(fixture::hp_vr1000_ready);

        let plan = plan(&host, Some("room-scale")).unwrap();

        assert_eq!(plan.mode.name, "Room scale");
        assert!(plan.mode.env.is_empty());
    }

    #[test]
    fn a_mode_the_headset_does_not_have_is_refused_with_the_ones_it_has() {
        let (_dir, _tree, host) = machine(fixture::hp_vr1000_ready);

        let blocked = plan(&host, Some("seated")).unwrap_err();

        assert_eq!(
            blocked.to_string(),
            "This headset has no mode `seated`. It has: rotation-only, room-scale."
        );
    }

    #[test]
    fn a_recipe_without_modes_runs_the_runtime_as_it_comes() {
        let none = modes(&[]);

        assert_eq!(none.len(), 1);
        assert_eq!((none[0].id.as_str(), none[0].name.as_str()), ("default", "Default"));
        assert!(none[0].env.is_empty());
    }

    #[test]
    fn the_modes_on_offer_are_those_of_the_headset_that_is_plugged_in() {
        let (_dir, _tree, with_headset) = machine(fixture::hp_vr1000_fresh);
        let (_dir, _tree, without) = machine(|_| {});

        let ids: Vec<String> = available_modes(&with_headset).into_iter().map(|mode| mode.id).collect();

        assert_eq!(ids, ["rotation-only", "room-scale"]);
        assert_eq!(available_modes(&without), []);
    }

    #[test]
    fn without_a_headset_there_is_nothing_to_start() {
        let (_dir, _tree, host) = machine(|_| {});

        assert_eq!(plan(&host, None), Err(Blocked::NoHeadset));
    }

    #[test]
    fn a_runtime_that_is_not_installed_is_named() {
        let (_dir, _tree, host) = machine(fixture::hp_vr1000_fresh);

        assert_eq!(plan(&host, None).unwrap_err().to_string(), "monado-service is not installed.");
    }

    #[test]
    fn a_machine_with_problems_is_sent_to_the_doctor_first() {
        let (_dir, tree, host) = machine(fixture::hp_vr1000_unconfigured);
        tree.file("/usr/share/openxr/1/openxr_monado.json", "{}");

        let blocked = plan(&host, None).unwrap_err();

        assert!(matches!(blocked, Blocked::NotReady(_)), "{blocked:?}");
        assert!(blocked.to_string().contains("problem"), "{blocked}");
        assert!(blocked.to_string().contains("`vinux doctor` lists them"), "{blocked}");
    }

    #[test]
    fn a_runtime_without_its_manifest_cannot_be_selected() {
        let (_dir, tree, host) = machine(fixture::hp_vr1000_ready);
        std::fs::remove_file(tree.root().join("usr/share/openxr/1/openxr_monado.json")).unwrap();

        assert_eq!(
            plan(&host, None).unwrap_err().to_string(),
            "monado-service is installed without its OpenXR manifest, /usr/share/openxr/1/openxr_monado.json."
        );
    }

    #[test]
    fn a_runtime_built_by_envision_brings_its_own_manifest() {
        let (_dir, tree, host) = machine(fixture::hp_vr1000_ready);
        let prefix = "/home/vr/.local/share/envision/prefixes/wmr";
        std::fs::remove_file(tree.root().join("usr/bin/monado-service")).unwrap();
        tree.file(&format!("{prefix}/bin/monado-service"), "")
            .xattr(&format!("{prefix}/bin/monado-service"), "security.capability", &fixture::CAP_SYS_NICE_EIP)
            .file(&format!("{prefix}/share/openxr/1/openxr_monado.json"), "{}");

        let plan = plan(&host, None).unwrap();

        assert_eq!(plan.program, PathBuf::from(format!("{prefix}/bin/monado-service")));
        assert_eq!(plan.manifest, PathBuf::from(format!("{prefix}/share/openxr/1/openxr_monado.json")));
    }

    #[test]
    fn a_runtime_someone_else_started_is_left_alone() {
        let (_dir, tree, host) = machine(fixture::hp_vr1000_ready);
        tree.file("/proc/4242/comm", "monado-service\n").file("/proc/77/comm", "bash\n");

        assert_eq!(
            plan(&host, None).unwrap_err().to_string(),
            "A VR runtime is already running (monado-service, process 4242). Stop it where it was started."
        );
    }

    #[test]
    fn without_a_runtime_directory_there_is_nowhere_for_the_socket() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        fixture::hp_vr1000_ready(&tree);

        assert_eq!(plan(&tree.host(ENV), None), Err(Blocked::NoRuntimeDir));
    }
}
