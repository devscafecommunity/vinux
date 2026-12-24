//! Working out what to change.

use serde::Serialize;

use super::action::Action;
use super::udev;
use crate::check::{Finding, ProbeContext, Status};
use crate::doctor::{self, Detected};
use crate::recipe::{Probe, Recipe};
use crate::{Catalog, Host, usb};

/// What it would take to satisfy the headsets plugged in right now.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Plan {
    /// Changes vinux can make itself.
    pub steps: Vec<Step>,
    /// Problems only the user can solve.
    pub manual: Vec<ManualStep>,
}

/// One change, and the checks it is expected to turn green.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Step {
    pub action: Action,
    /// Titles of the requirements this step is for.
    pub fixes: Vec<String>,
    /// Only suggestions depend on this step.
    pub optional: bool,
}

/// Something vinux found wrong and cannot change itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ManualStep {
    pub title: String,
    /// What the doctor observed.
    pub detail: String,
    pub instructions: String,
}

/// Plans for every recipe known on this machine.
pub fn plan(host: &Host) -> Plan {
    plan_with(host, &Catalog::load(host))
}

pub fn plan_with(host: &Host, catalog: &Catalog) -> Plan {
    let devices = usb::scan(host);
    let mut plan = Plan::default();
    for detected in doctor::detect(catalog, &devices) {
        plan.cover(host, &detected);
    }
    // What has to be done comes first; ties keep recipe order.
    plan.steps.sort_by_key(|step| step.optional);
    plan
}

/// The change that satisfies a requirement, if vinux can make it. Each probe
/// kind maps to at most one action.
fn remedy(host: &Host, recipe: &Recipe, probe: &Probe) -> Option<Action> {
    let action = match probe {
        Probe::DeviceAccess | Probe::UsbPowerOn => {
            Action::UdevRules { recipe: recipe.id.clone(), devices: udev::devices(recipe) }
        }
        Probe::KernelParam { module, param, expect } => module_param(host, module, param, expect)?,
        Probe::FileCapability { command, capability } => {
            Action::FileCapability { path: host.which(command)?, capability: capability.clone() }
        }
        // Installing software differs on every distro; that stays with the user.
        Probe::Command { .. } | Probe::Library { .. } => return None,
    };
    action.validate().is_ok().then_some(action)
}

/// A parameter can be handled when the kernel lets it be changed while
/// running and systemd-tmpfiles is there to set it again at boot.
fn module_param(host: &Host, module: &str, param: &str, value: &str) -> Option<Action> {
    let live = format!("/sys/module/{module}/parameters/{param}");
    let settable = host.is_owner_writable(live) && host.which("systemd-tmpfiles").is_some();
    settable.then(|| Action::ModuleParam {
        module: module.to_owned(),
        param: param.to_owned(),
        value: value.to_owned(),
    })
}

impl Plan {
    /// Adds what one plugged-in headset needs.
    fn cover(&mut self, host: &Host, detected: &Detected<'_>) {
        let ctx = ProbeContext { host, present: &detected.present };
        for finding in detected.usb_findings() {
            self.leave_to_user(finding);
        }
        let unmet = detected
            .recipe
            .requirements
            .iter()
            .map(|requirement| (requirement, requirement.check(&ctx)))
            .filter(|(_, finding)| finding.status != Status::Pass);
        for (requirement, finding) in unmet {
            match remedy(host, detected.recipe, &requirement.probe) {
                // Applying it again would change nothing: say what else to try.
                Some(action) if action.is_in_place(host) => {
                    self.leave_to_user(finding.with_fix(action.when_it_did_not_help()));
                }
                Some(action) => self.add_step(action, finding),
                None => self.leave_to_user(finding),
            }
        }
    }

    /// Adds an action, or joins the step that already carries the same one.
    fn add_step(&mut self, action: Action, finding: Finding) {
        let optional = finding.status == Status::Info;
        match self.steps.iter_mut().find(|step| step.action == action) {
            Some(step) => {
                step.fixes.push(finding.title);
                step.optional &= optional;
            }
            None => self.steps.push(Step { action, fixes: vec![finding.title], optional }),
        }
    }

    /// Records a problem the user has to solve. Checks that pass and mere
    /// suggestions are not problems.
    fn leave_to_user(&mut self, finding: Finding) {
        let needs_doing = matches!(finding.status, Status::Warn | Status::Fail);
        let Some(instructions) = finding.fix.filter(|_| needs_doing) else { return };
        self.manual.push(ManualStep { title: finding.title, detail: finding.detail, instructions });
    }

    /// The actions to apply: the required ones, plus the optional ones on request.
    pub fn actions(&self, include_optional: bool) -> Vec<Action> {
        let wanted = |step: &&Step| include_optional || !step.optional;
        self.steps.iter().filter(wanted).map(|step| step.action.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{self, ENV, Tree};

    const MONADO: &str = "/usr/bin/monado-service";

    fn tree() -> (tempfile::TempDir, Tree) {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        (dir, tree)
    }

    fn summary(plan: &Plan) -> Vec<(String, bool)> {
        plan.steps.iter().map(|step| (step.action.describe(), step.optional)).collect()
    }

    fn manual_titles(plan: &Plan) -> Vec<&str> {
        plan.manual.iter().map(|step| step.title.as_str()).collect()
    }

    #[test]
    fn nothing_is_planned_without_a_headset() {
        let (_dir, tree) = tree();

        assert_eq!(plan(&tree.host(ENV)), Plan::default());
    }

    #[test]
    fn a_fresh_install_gets_udev_rules_and_is_told_what_is_left() {
        let (_dir, tree) = tree();
        fixture::hp_vr1000_fresh(&tree);

        let plan = plan(&tree.host(ENV));

        assert_eq!(
            summary(&plan),
            [
                ("Write /etc/udev/rules.d/70-vinux-hp-vr1000.rules and reload udev".to_owned(), false),
                ("Set usbcore.autosuspend to -1, now and at every boot".to_owned(), true),
            ]
        );
        assert_eq!(
            manual_titles(&plan),
            [
                "HoloLens Sensors (IMU and tracking cameras)",
                "Monado is installed",
                "Monado may raise its own priority",
                "Basalt is installed for positional tracking",
            ]
        );
        assert_eq!(plan.manual[1].detail, "`monado-service` is not on PATH or in an Envision prefix");
        assert!(plan.manual[1].instructions.starts_with("Install Monado from your distro"));
    }

    #[test]
    fn one_step_can_serve_several_requirements() {
        let (_dir, tree) = tree();
        fixture::hp_vr1000_fresh(&tree);

        let plan = plan(&tree.host(ENV));

        assert_eq!(
            plan.steps[0].fixes,
            ["You can open the headset's devices", "USB autosuspend is off for the headset"]
        );
    }

    #[test]
    fn a_step_is_optional_only_when_every_check_it_serves_is_a_suggestion() {
        let (_dir, tree) = tree();
        fixture::hp_vr1000_fresh(&tree);
        let builtin = Catalog::builtin().get("hp-vr1000").unwrap().clone();
        // Opening the devices becomes a suggestion, keeping them awake stays a
        // warning, and both are served by the udev rules.
        let relaxed =
            toml::to_string(&builtin).unwrap().replacen("severity = \"fail\"", "severity = \"info\"", 1);
        tree.file("/home/vr/.config/vinux/devices/hp-vr1000.toml", &relaxed);

        let plan = plan(&tree.host(ENV));

        assert_eq!(
            plan.steps[0].fixes,
            ["You can open the headset's devices", "USB autosuspend is off for the headset"]
        );
        assert!(!plan.steps[0].optional);
    }

    #[test]
    fn an_installed_runtime_gets_its_capability() {
        let (_dir, tree) = tree();
        fixture::hp_vr1000_fresh(&tree);
        tree.file(MONADO, "");

        let plan = plan(&tree.host(ENV));

        assert_eq!(
            plan.steps[1].action,
            Action::FileCapability { path: MONADO.into(), capability: "cap_sys_nice".into() }
        );
        assert!(!manual_titles(&plan).contains(&"Monado may raise its own priority"));
    }

    #[test]
    fn required_steps_come_before_optional_ones() {
        let (_dir, tree) = tree();
        fixture::hp_vr1000_fresh(&tree);
        tree.file(MONADO, "");

        let optional: Vec<bool> = plan(&tree.host(ENV)).steps.iter().map(|step| step.optional).collect();

        assert_eq!(optional, [false, false, true]);
    }

    #[test]
    fn a_machine_that_is_ready_only_has_the_optional_step_left() {
        let (_dir, tree) = tree();
        fixture::hp_vr1000_ready(&tree);

        let plan = plan(&tree.host(ENV));

        assert_eq!(
            summary(&plan),
            [("Set usbcore.autosuspend to -1, now and at every boot".to_owned(), true)]
        );
        assert_eq!(plan.manual, []);
        assert_eq!(plan.actions(false), []);
        assert_eq!(plan.actions(true).len(), 1);
    }

    #[test]
    fn a_parameter_is_left_alone_when_it_cannot_be_set_or_persisted() {
        use std::os::unix::fs::PermissionsExt;
        let read_only = |tree: &Tree| {
            let param = tree.root().join("sys/module/usbcore/parameters/autosuspend");
            std::fs::set_permissions(param, std::fs::Permissions::from_mode(0o444)).unwrap();
        };
        let no_tmpfiles =
            |tree: &Tree| std::fs::remove_file(tree.root().join("usr/bin/systemd-tmpfiles")).unwrap();

        for limit in [read_only as fn(&Tree), no_tmpfiles] {
            let (_dir, tree) = tree();
            fixture::hp_vr1000_ready(&tree);
            limit(&tree);

            assert_eq!(plan(&tree.host(ENV)), Plan::default(), "a suggestion vinux cannot apply is dropped");
        }
    }

    #[test]
    fn a_capability_vinux_does_not_hand_out_is_left_to_the_user() {
        let (_dir, tree) = tree();
        fixture::hp_vr1000_ready(&tree);
        let builtin = Catalog::builtin().get("hp-vr1000").unwrap().clone();
        let greedy = toml::to_string(&builtin).unwrap().replace("cap_sys_nice", "cap_sys_admin");
        tree.file("/home/vr/.config/vinux/devices/hp-vr1000.toml", &greedy);

        let plan = plan(&tree.host(ENV));

        assert_eq!(manual_titles(&plan), ["Monado may raise its own priority"]);
        assert!(plan.steps.iter().all(|step| !matches!(step.action, Action::FileCapability { .. })));
    }

    #[test]
    fn a_change_that_is_in_place_but_did_not_help_is_not_offered_again() {
        let (_dir, tree) = tree();
        fixture::hp_vr1000_fresh(&tree);
        let host = tree.host(ENV);
        // A captured tree has no udev, so the rules land but the devices stay as they were.
        crate::fix::apply(&host, &plan(&host).actions(false));

        let again = plan(&host);

        assert_eq!(
            summary(&again),
            [("Set usbcore.autosuspend to -1, now and at every boot".to_owned(), true)]
        );
        let stuck =
            again.manual.iter().find(|step| step.title == "You can open the headset's devices").unwrap();
        assert_eq!(
            stuck.instructions,
            "The udev rules are installed but have not reached the headset. Unplug it and plug it back in. \
             If that does not help, restart the computer."
        );
    }

    #[test]
    fn applying_the_plan_leaves_nothing_more_to_apply() {
        let (_dir, tree) = tree();
        fixture::hp_vr1000_ready(&tree);
        std::fs::remove_file(tree.root().join("usr/bin/monado-service.xattr.security.capability")).unwrap();
        let host = tree.host(ENV);
        let first = plan(&host);
        assert_eq!(first.actions(true).len(), 2);

        let outcomes = crate::fix::apply(&host, &first.actions(true));

        assert!(outcomes.iter().all(|outcome| !outcome.failed()));
        assert_eq!(plan(&host), Plan::default());
    }
}
