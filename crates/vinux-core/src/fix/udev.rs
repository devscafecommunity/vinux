//! The udev rules vinux writes for a headset.

use std::fmt::Write;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::recipe::{Probe, Recipe};
use crate::usb::UsbId;

const RULES_DIR: &str = "/etc/udev/rules.d";

/// What the rules do for one USB device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UdevDevice {
    pub id: UsbId,
    /// Let the logged-in user open the device.
    pub uaccess: bool,
    /// Exempt the device from autosuspend.
    pub keep_awake: bool,
}

/// Where the rules for a recipe live. The `70-` prefix sorts the file before
/// `73-seat-late.rules`, which is what turns the `uaccess` tag into access.
pub fn path(recipe_id: &str) -> PathBuf {
    PathBuf::from(RULES_DIR).join(format!("70-vinux-{recipe_id}.rules"))
}

/// The rules a recipe asks for: access to the devices the runtime opens if it
/// has a `device-access` requirement, and no autosuspend for all of them if it
/// has a `usb-power-on` one.
pub fn devices(recipe: &Recipe) -> Vec<UdevDevice> {
    let asks_for = |probe: Probe| recipe.requirements.iter().any(|requirement| requirement.probe == probe);
    let (access, awake) = (asks_for(Probe::DeviceAccess), asks_for(Probe::UsbPowerOn));
    recipe
        .usb
        .iter()
        .map(|usb| UdevDevice {
            id: usb.id,
            uaccess: access && usb.role.opened_by_runtime(),
            keep_awake: awake,
        })
        .filter(|device| device.uaccess || device.keep_awake)
        .collect()
}

/// The text of the rules file. Only ids and flags go into it, so nothing a
/// recipe says can add a rule of its own.
pub fn render(recipe_id: &str, devices: &[UdevDevice]) -> String {
    let label = format!("vinux_{}_end", recipe_id.replace('-', "_"));
    let mut rules = format!(
        "# Written by vinux for the recipe `{recipe_id}`. `vinux revert` removes it.\n\
         # The file name must sort before 73-seat-late.rules for uaccess to apply.\n\n\
         ACTION==\"remove\", GOTO=\"{label}\"\n"
    );
    for device in devices {
        let (vid, pid) = (format!("{:04x}", device.id.vid), format!("{:04x}", device.id.pid));
        let lines = [
            (
                device.uaccess,
                format!(r#"ATTRS{{idVendor}}=="{vid}", ATTRS{{idProduct}}=="{pid}", TAG+="uaccess""#),
            ),
            (
                device.keep_awake,
                format!(
                    r#"SUBSYSTEM=="usb", ATTR{{idVendor}}=="{vid}", ATTR{{idProduct}}=="{pid}", ATTR{{power/control}}="on""#
                ),
            ),
        ];
        let _ = writeln!(rules, "\n# {}", device.id);
        for (_, line) in lines.into_iter().filter(|(wanted, _)| *wanted) {
            let _ = writeln!(rules, "{line}");
        }
    }
    let _ = writeln!(rules, "\nLABEL=\"{label}\"");
    rules
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Catalog;

    fn device(id: &str, uaccess: bool, keep_awake: bool) -> UdevDevice {
        UdevDevice { id: id.parse().unwrap(), uaccess, keep_awake }
    }

    #[test]
    fn the_rules_file_sorts_before_the_seat_rules_that_apply_uaccess() {
        assert_eq!(path("hp-vr1000"), PathBuf::from("/etc/udev/rules.d/70-vinux-hp-vr1000.rules"));
    }

    #[test]
    fn renders_access_and_power_rules_per_device() {
        let devices = [device("03f0:0367", true, true), device("04b4:6506", false, true)];

        let expected = r#"# Written by vinux for the recipe `hp-vr1000`. `vinux revert` removes it.
# The file name must sort before 73-seat-late.rules for uaccess to apply.

ACTION=="remove", GOTO="vinux_hp_vr1000_end"

# 03f0:0367
ATTRS{idVendor}=="03f0", ATTRS{idProduct}=="0367", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="03f0", ATTR{idProduct}=="0367", ATTR{power/control}="on"

# 04b4:6506
SUBSYSTEM=="usb", ATTR{idVendor}=="04b4", ATTR{idProduct}=="6506", ATTR{power/control}="on"

LABEL="vinux_hp_vr1000_end"
"#;
        assert_eq!(render("hp-vr1000", &devices), expected);
    }

    #[test]
    fn the_hp_vr1000_gets_access_to_what_the_runtime_opens_and_every_device_kept_awake() {
        let catalog = Catalog::builtin();

        let devices = devices(catalog.get("hp-vr1000").unwrap());

        assert_eq!(
            devices,
            [
                device("03f0:0367", true, true),
                device("045e:0659", true, true),
                device("04b4:6504", false, true),
                device("04b4:6506", false, true),
            ]
        );
    }

    #[test]
    fn a_recipe_only_gets_the_rules_it_asks_for() {
        let mut recipe = Catalog::builtin().get("hp-vr1000").unwrap().clone();
        recipe.requirements.retain(|requirement| requirement.probe != Probe::UsbPowerOn);

        let devices = devices(&recipe);

        assert_eq!(devices, [device("03f0:0367", true, false), device("045e:0659", true, false)]);
    }
}
