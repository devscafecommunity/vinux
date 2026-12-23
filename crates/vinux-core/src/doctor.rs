//! The doctor: what is plugged in, and is this machine ready for it?

use serde::Serialize;

use crate::check::{Finding, Present, ProbeContext, Status};
use crate::recipe::{KnownIssue, Recipe, UsbMatch};
use crate::usb::{self, UsbDevice};
use crate::{Catalog, Host, system};

/// Everything the doctor found on one machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    /// Known headsets that are plugged in.
    pub headsets: Vec<HeadsetReport>,
    /// Facts about the machine itself.
    pub system: Vec<Finding>,
    /// Every headset this vinux has a recipe for.
    pub known_headsets: Vec<String>,
    /// Recipes that could not be loaded.
    pub catalog_errors: Vec<String>,
}

/// The checks for one plugged-in headset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HeadsetReport {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub family: String,
    pub runtime: String,
    pub driver: String,
    pub findings: Vec<Finding>,
    pub known_issues: Vec<KnownIssue>,
}

/// The one-line answer a report boils down to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    /// No headset vinux knows is plugged in.
    NoHeadset,
    /// Nothing stands in the way.
    Ready,
    /// It should work, with caveats.
    NeedsAttention,
    /// Something required is missing.
    NotReady,
}

const REPLUG_FIX: &str = "Check the cable at both ends and the headset's power supply, then try another USB 3 port on the PC itself.";
const USB3_FIX: &str = "Move the headset to a USB 3 port on the PC itself, not a hub or a front-panel port.";

/// Runs the doctor with every recipe known on this machine.
pub fn run(host: &Host) -> Report {
    run_with(host, &Catalog::load(host))
}

pub fn run_with(host: &Host, catalog: &Catalog) -> Report {
    let devices = usb::scan(host);
    Report {
        headsets: detect(catalog, &devices).iter().map(|detected| examine(host, detected)).collect(),
        system: system::findings(host),
        known_headsets: catalog.recipes().iter().map(|recipe| recipe.name.clone()).collect(),
        catalog_errors: catalog.errors.clone(),
    }
}

/// A recipe whose headset is plugged in.
pub(crate) struct Detected<'a> {
    pub recipe: &'a Recipe,
    /// The recipe's USB devices that are enumerated right now.
    pub present: Vec<Present<'a>>,
}

/// The recipes whose headset is plugged in: those with an identifying USB
/// device among `devices`.
pub(crate) fn detect<'a>(catalog: &'a Catalog, devices: &'a [UsbDevice]) -> Vec<Detected<'a>> {
    let enumerated = |spec: &UsbMatch| devices.iter().find(|device| device.id == spec.id);
    let present = |recipe: &'a Recipe| {
        recipe.usb.iter().filter_map(|spec| Some(Present { spec, device: enumerated(spec)? }))
    };
    catalog
        .recipes()
        .iter()
        .map(|recipe| Detected { recipe, present: present(recipe).collect() })
        .filter(|detected| detected.present.iter().any(|present| present.spec.identifies))
        .collect()
}

impl Detected<'_> {
    /// How each of the recipe's USB devices is connected.
    pub(crate) fn usb_findings(&self) -> impl Iterator<Item = Finding> {
        let device = |spec: &UsbMatch| {
            self.present.iter().find(|present| std::ptr::eq(present.spec, spec)).map(|present| present.device)
        };
        self.recipe.usb.iter().filter_map(move |spec| usb_finding(spec, device(spec)))
    }
}

/// Checks everything a plugged-in headset's recipe asks for.
fn examine(host: &Host, detected: &Detected<'_>) -> HeadsetReport {
    let recipe = detected.recipe;
    let ctx = ProbeContext { host, present: &detected.present };
    let requirement_findings = recipe.requirements.iter().map(|requirement| requirement.check(&ctx));

    HeadsetReport {
        id: recipe.id.clone(),
        name: recipe.name.clone(),
        vendor: recipe.vendor.clone(),
        family: recipe.family.clone(),
        runtime: recipe.runtime.clone(),
        driver: recipe.driver.clone(),
        findings: detected.usb_findings().chain(requirement_findings).collect(),
        known_issues: recipe.known_issues.clone(),
    }
}

/// How one of the headset's USB devices is connected. Optional devices that
/// are absent are left out of the report.
fn usb_finding(spec: &UsbMatch, device: Option<&UsbDevice>) -> Option<Finding> {
    let finding =
        |status, detail: String| Finding::new(&format!("usb-{}", spec.id), &spec.name, status, detail);
    let Some(device) = device else {
        let missing = finding(Status::Fail, format!("{} is not connected", spec.id)).with_fix(REPLUG_FIX);
        return spec.required.then_some(missing);
    };

    let port = &device.sysname;
    Some(match (device.speed_mbps, spec.min_speed_mbps) {
        (Some(speed), Some(needed)) if speed < needed as f32 => {
            finding(Status::Warn, format!("connected at {speed} Mb/s on {port}, needs {needed} Mb/s"))
                .with_fix(USB3_FIX)
        }
        (Some(speed), _) => finding(Status::Pass, format!("connected at {speed} Mb/s on {port}")),
        (None, _) => finding(Status::Pass, format!("connected on {port}")),
    })
}

impl Verdict {
    /// The verdict in a few words.
    pub fn headline(self) -> &'static str {
        match self {
            Self::NoHeadset => "No known headset is plugged in",
            Self::Ready => "Ready",
            Self::NeedsAttention => "Works with warnings",
            Self::NotReady => "Not ready",
        }
    }
}

impl Report {
    /// Every finding in the report, headsets first.
    pub fn findings(&self) -> impl Iterator<Item = &Finding> {
        self.headsets.iter().flat_map(|headset| &headset.findings).chain(&self.system)
    }

    pub fn count(&self, status: Status) -> usize {
        self.findings().filter(|finding| finding.status == status).count()
    }

    pub fn verdict(&self) -> Verdict {
        let worst = self.findings().map(|finding| finding.status).max();
        match (self.headsets.is_empty(), worst) {
            (true, _) => Verdict::NoHeadset,
            (false, Some(Status::Fail)) => Verdict::NotReady,
            (false, Some(Status::Warn)) => Verdict::NeedsAttention,
            (false, _) => Verdict::Ready,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{self, ENV, Tree, UsbFixture};

    fn tree() -> (tempfile::TempDir, Tree) {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        (dir, tree)
    }

    fn statuses(headset: &HeadsetReport) -> Vec<(&str, Status)> {
        headset.findings.iter().map(|f| (f.id.as_str(), f.status)).collect()
    }

    #[test]
    fn an_empty_machine_has_no_headset_but_lists_what_vinux_knows() {
        let (_dir, tree) = tree();

        let report = run(&tree.host(ENV));

        assert!(report.headsets.is_empty());
        assert_eq!(report.verdict(), Verdict::NoHeadset);
        assert_eq!(report.known_headsets, ["HP Windows Mixed Reality Headset (VR1000)"]);
        assert_eq!(report.system.len(), 4);
    }

    #[test]
    fn a_fully_set_up_hp_vr1000_is_ready() {
        let (_dir, tree) = tree();
        fixture::hp_vr1000_ready(&tree);

        let report = run(&tree.host(ENV));

        assert_eq!(report.verdict(), Verdict::Ready);
        let headset = &report.headsets[0];
        assert_eq!(
            (headset.id.as_str(), headset.runtime.as_str(), headset.driver.as_str()),
            ("hp-vr1000", "Monado", "wmr")
        );
        assert_eq!(
            statuses(headset),
            [
                ("usb-03f0:0367", Status::Pass),
                ("usb-045e:0659", Status::Pass),
                ("usb-04b4:6504", Status::Pass),
                ("usb-04b4:6506", Status::Pass),
                ("device-access", Status::Pass),
                ("usb-power", Status::Pass),
                ("usb-autosuspend-global", Status::Info),
                ("monado", Status::Pass),
                ("monado-priority", Status::Pass),
                ("basalt", Status::Pass),
            ]
        );
        assert_eq!(headset.known_issues.len(), 3);
    }

    #[test]
    fn a_fresh_install_reports_each_missing_piece_with_its_severity() {
        let (_dir, tree) = tree();
        fixture::hp_vr1000_fresh(&tree);

        let report = run(&tree.host(ENV));

        assert_eq!(report.verdict(), Verdict::NotReady);
        assert_eq!(
            statuses(&report.headsets[0]),
            [
                ("usb-03f0:0367", Status::Pass),
                ("usb-045e:0659", Status::Warn),
                ("usb-04b4:6504", Status::Pass),
                ("usb-04b4:6506", Status::Pass),
                ("device-access", Status::Fail),
                ("usb-power", Status::Warn),
                ("usb-autosuspend-global", Status::Info),
                ("monado", Status::Fail),
                ("monado-priority", Status::Warn),
                ("basalt", Status::Warn),
            ]
        );
        assert_eq!(report.count(Status::Fail), 2);
    }

    #[test]
    fn a_slow_link_says_which_speed_it_got_and_which_it_needs() {
        let (_dir, tree) = tree();
        fixture::hp_vr1000_fresh(&tree);

        let report = run(&tree.host(ENV));
        let sensors = report.headsets[0].findings.iter().find(|f| f.id == "usb-045e:0659").unwrap();

        assert_eq!(sensors.title, "HoloLens Sensors (IMU and tracking cameras)");
        assert_eq!(sensors.detail, "connected at 480 Mb/s on 4-4.1, needs 5000 Mb/s");
        assert!(sensors.fix.is_some());
    }

    #[test]
    fn a_missing_required_device_fails_and_a_missing_optional_one_is_left_out() {
        let (_dir, tree) = tree();
        tree.usb(&UsbFixture {
            sysname: "3-4",
            id: "03f0:0367",
            product: "HP VR1000",
            speed: "480",
            power_control: "on",
            bus: 3,
            dev: 7,
            hidraw: &[],
            accessible: true,
        });

        let report = run(&tree.host(ENV));

        let usb: Vec<(&str, Status)> =
            statuses(&report.headsets[0]).into_iter().filter(|(id, _)| id.starts_with("usb-0")).collect();
        assert_eq!(usb, [("usb-03f0:0367", Status::Pass), ("usb-045e:0659", Status::Fail)]);
        assert_eq!(report.verdict(), Verdict::NotReady);
    }

    #[test]
    fn shared_parts_alone_do_not_identify_a_headset() {
        let (_dir, tree) = tree();
        tree.usb(&UsbFixture {
            sysname: "4-4",
            id: "045e:0659",
            product: "HoloLens Sensors",
            speed: "5000",
            power_control: "on",
            bus: 4,
            dev: 2,
            hidraw: &[],
            accessible: true,
        });

        assert!(run(&tree.host(ENV)).headsets.is_empty());
    }

    #[test]
    fn warnings_without_failures_need_attention() {
        let (_dir, tree) = tree();
        fixture::hp_vr1000_ready(&tree);
        std::fs::remove_file(tree.root().join("usr/lib/libbasalt.so.2")).unwrap();

        let report = run(&tree.host(ENV));

        assert_eq!(report.verdict(), Verdict::NeedsAttention);
        assert_eq!((report.count(Status::Fail), report.count(Status::Warn)), (0, 1));
    }

    #[test]
    fn broken_user_recipes_surface_in_the_report() {
        let (_dir, tree) = tree();
        tree.file("/home/vr/.config/vinux/devices/broken.toml", "schema = 1");

        let report = run(&tree.host(ENV));

        assert_eq!(report.catalog_errors.len(), 1);
    }
}
