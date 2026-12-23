//! The changes vinux knows how to make.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::effect::Effect;
use super::udev::{self, UdevDevice};
use crate::recipe::is_valid_id;
use crate::{Host, caps};

/// The file capabilities vinux is willing to hand out. Anything else would
/// turn a recipe into a way to get more rights than a VR runtime needs.
pub const GRANTABLE: &[&str] = &["cap_sys_nice"];

const TMPFILES_DIR: &str = "/etc/tmpfiles.d";

/// One change to the machine, described by what it achieves. The process with
/// administrator rights receives these and works out the details itself, so
/// it never writes text or runs commands that someone else composed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "kebab-case")]
pub enum Action {
    /// Install the udev rules for a headset: device access and no autosuspend.
    UdevRules { recipe: String, devices: Vec<UdevDevice> },
    /// Give an executable a file capability, like `setcap <name>+eip`.
    FileCapability { path: PathBuf, capability: String },
    /// Set a kernel module parameter now and again at every boot.
    ModuleParam { module: String, param: String, value: String },
}

/// Letters, digits and underscores: what kernel module and parameter names
/// are made of.
fn is_identifier(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A short value that cannot break out of a tmpfiles.d line.
fn is_plain_value(text: &str) -> bool {
    let allowed = |c: char| c.is_ascii_alphanumeric() || "_.,:+-".contains(c);
    (1..=64).contains(&text.len()) && text.chars().all(allowed)
}

fn module_param_path(module: &str, param: &str) -> PathBuf {
    PathBuf::from(format!("/sys/module/{module}/parameters/{param}"))
}

fn run(program: &str, args: &[&str]) -> Effect {
    Effect::Run { program: program.to_owned(), args: args.iter().map(|arg| arg.to_string()).collect() }
}

impl Action {
    /// What the action does, in one line.
    pub fn describe(&self) -> String {
        match self {
            Self::UdevRules { recipe, .. } => {
                format!("Write {} and reload udev", udev::path(recipe).display())
            }
            Self::FileCapability { path, capability } => {
                format!("Give {} the {capability} capability", path.display())
            }
            Self::ModuleParam { module, param, value } => {
                format!("Set {module}.{param} to {value}, now and at every boot")
            }
        }
    }

    /// The configuration file the action writes, for showing before applying.
    pub fn preview(&self) -> Option<(PathBuf, String)> {
        match self {
            Self::UdevRules { recipe, devices } => Some((udev::path(recipe), udev::render(recipe, devices))),
            Self::ModuleParam { module, param, value } => {
                let file = PathBuf::from(TMPFILES_DIR).join(format!("vinux-{module}-{param}.conf"));
                let target = module_param_path(module, param);
                let line = format!("w {} - - - - {value}", target.display());
                Some((file, format!("# Written by vinux. `vinux revert` removes it.\n{line}\n")))
            }
            Self::FileCapability { .. } => None,
        }
    }

    /// Refuses anything outside what vinux is meant to change. The planner
    /// only builds valid actions; this is for the process that applies them.
    pub fn validate(&self) -> Result<(), String> {
        let checks = match self {
            Self::UdevRules { recipe, devices } => vec![
                (is_valid_id(recipe), format!("`{recipe}` is not a recipe id")),
                (!devices.is_empty(), "there are no devices to write rules for".to_owned()),
            ],
            Self::FileCapability { path, capability } => vec![
                (
                    GRANTABLE.contains(&capability.to_ascii_lowercase().as_str()),
                    format!("vinux does not hand out `{capability}`, only {}", GRANTABLE.join(", ")),
                ),
                (path.is_absolute(), format!("`{}` is not an absolute path", path.display())),
            ],
            Self::ModuleParam { module, param, value } => vec![
                (is_identifier(module), format!("`{module}` is not a kernel module name")),
                (is_identifier(param), format!("`{param}` is not a parameter name")),
                (is_plain_value(value), format!("`{value}` is not a plain parameter value")),
            ],
        };
        checks.into_iter().find(|(holds, _)| !holds).map_or(Ok(()), |(_, problem)| Err(problem))
    }

    /// Whether the action has been applied already. When its requirement is
    /// still unmet then, applying it again would change nothing.
    pub fn is_in_place(&self, host: &Host) -> bool {
        self.effects(host).iter().all(|effect| effect.is_in_place(host))
    }

    /// What to tell the user when the action is in place and did not help.
    pub fn when_it_did_not_help(&self) -> &'static str {
        match self {
            Self::UdevRules { .. } => {
                "The udev rules are installed but have not reached the headset. Unplug it and plug it back in. \
                 If that does not help, restart the computer."
            }
            Self::FileCapability { .. } | Self::ModuleParam { .. } => {
                "vinux already made this change and the check still fails. Run the doctor again; \
                 if it stays like this, please report it."
            }
        }
    }

    /// The primitive changes that carry the action out, in order.
    pub(crate) fn effects(&self, host: &Host) -> Vec<Effect> {
        let config = self.preview().map(|(path, contents)| Effect::WriteFile { path, contents });
        match self {
            Self::UdevRules { .. } => config
                .into_iter()
                .chain([
                    run("udevadm", &["control", "--reload"]),
                    run(
                        "udevadm",
                        &["trigger", "--action=change", "--subsystem-match=usb", "--subsystem-match=hidraw"],
                    ),
                    run("udevadm", &["settle", "--timeout=5"]),
                ])
                .collect(),
            Self::FileCapability { path, capability } => caps::number(capability)
                .map(|number| Effect::SetXattr {
                    path: path.clone(),
                    name: caps::XATTR.to_owned(),
                    value: caps::grant(host.xattr(path, caps::XATTR).as_deref(), number),
                })
                .into_iter()
                .collect(),
            Self::ModuleParam { module, param, value } => config
                .into_iter()
                .chain([Effect::WriteValue { path: module_param_path(module, param), value: value.clone() }])
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::Tree;

    fn udev_rules() -> Action {
        Action::UdevRules {
            recipe: "hp-vr1000".into(),
            devices: vec![UdevDevice { id: "03f0:0367".parse().unwrap(), uaccess: true, keep_awake: true }],
        }
    }

    fn capability(path: &str, capability: &str) -> Action {
        Action::FileCapability { path: path.into(), capability: capability.into() }
    }

    fn module_param(module: &str, param: &str, value: &str) -> Action {
        Action::ModuleParam { module: module.into(), param: param.into(), value: value.into() }
    }

    #[test]
    fn describes_each_action_in_one_line() {
        assert_eq!(
            udev_rules().describe(),
            "Write /etc/udev/rules.d/70-vinux-hp-vr1000.rules and reload udev"
        );
        assert_eq!(
            capability("/usr/bin/monado-service", "cap_sys_nice").describe(),
            "Give /usr/bin/monado-service the cap_sys_nice capability"
        );
        assert_eq!(
            module_param("usbcore", "autosuspend", "-1").describe(),
            "Set usbcore.autosuspend to -1, now and at every boot"
        );
    }

    #[test]
    fn accepts_what_the_hp_vr1000_needs() {
        let needed = [
            udev_rules(),
            capability("/usr/bin/monado-service", "cap_sys_nice"),
            module_param("usbcore", "autosuspend", "-1"),
        ];

        for action in needed {
            assert_eq!(action.validate(), Ok(()), "{}", action.describe());
        }
    }

    #[test]
    fn refuses_capabilities_that_would_give_away_the_machine() {
        let error = capability("/bin/bash", "cap_sys_admin").validate().unwrap_err();

        assert_eq!(error, "vinux does not hand out `cap_sys_admin`, only cap_sys_nice");
    }

    #[test]
    fn refuses_anything_that_could_escape_its_file() {
        let escapes = [
            capability("monado-service", "cap_sys_nice"),
            module_param("../../etc", "autosuspend", "-1"),
            module_param("usbcore", "auto suspend", "-1"),
            module_param("usbcore", "autosuspend", "-1\nw /etc/shadow - - - - x"),
            module_param("usbcore", "autosuspend", ""),
            Action::UdevRules { recipe: "../x".into(), devices: Vec::new() },
            Action::UdevRules { recipe: "hp-vr1000".into(), devices: Vec::new() },
        ];

        for action in escapes {
            assert!(action.validate().is_err(), "{action:?} should be refused");
        }
    }

    #[test]
    fn udev_rules_are_written_then_udev_is_told_to_apply_them() {
        let dir = tempfile::tempdir().unwrap();
        let effects = udev_rules().effects(&Tree::new(dir.path()).host(&[]));

        let Effect::WriteFile { path, contents } = &effects[0] else {
            panic!("first effect writes the rules")
        };
        assert_eq!(path, &PathBuf::from("/etc/udev/rules.d/70-vinux-hp-vr1000.rules"));
        assert!(contents.contains(r#"ATTRS{idVendor}=="03f0", ATTRS{idProduct}=="0367", TAG+="uaccess""#));
        let commands: Vec<String> = effects[1..].iter().map(Effect::describe).collect();
        assert_eq!(
            commands,
            [
                "run udevadm control --reload",
                "run udevadm trigger --action=change --subsystem-match=usb --subsystem-match=hidraw",
                "run udevadm settle --timeout=5",
            ]
        );
    }

    #[test]
    fn a_module_parameter_is_persisted_with_tmpfiles_and_set_right_away() {
        let dir = tempfile::tempdir().unwrap();
        let effects = module_param("usbcore", "autosuspend", "-1").effects(&Tree::new(dir.path()).host(&[]));

        assert_eq!(
            effects,
            [
                Effect::WriteFile {
                    path: "/etc/tmpfiles.d/vinux-usbcore-autosuspend.conf".into(),
                    contents: "# Written by vinux. `vinux revert` removes it.\n\
                               w /sys/module/usbcore/parameters/autosuspend - - - - -1\n"
                        .into(),
                },
                Effect::WriteValue {
                    path: "/sys/module/usbcore/parameters/autosuspend".into(),
                    value: "-1".into()
                },
            ]
        );
    }

    #[test]
    fn a_capability_is_added_to_the_ones_the_file_already_has() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        let net_admin = caps::FileCaps::default().with(12).encode();
        tree.file("/usr/bin/monado-service", "").xattr("/usr/bin/monado-service", caps::XATTR, &net_admin);

        let effects = capability("/usr/bin/monado-service", "cap_sys_nice").effects(&tree.host(&[]));

        let [Effect::SetXattr { name, value, .. }] = effects.as_slice() else { panic!("one xattr effect") };
        assert_eq!(name, "security.capability");
        let granted = caps::parse(value).unwrap();
        assert!(granted.grants(12) && granted.grants(23));
    }

    #[test]
    fn actions_travel_as_tagged_json() {
        let json = serde_json::to_string(&udev_rules()).unwrap();

        assert_eq!(
            json,
            r#"{"action":"udev-rules","recipe":"hp-vr1000","devices":[{"id":"03f0:0367","uaccess":true,"keep_awake":true}]}"#
        );
        assert_eq!(serde_json::from_str::<Action>(&json).unwrap(), udev_rules());
    }
}
