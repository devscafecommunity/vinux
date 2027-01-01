//! Turning a recipe's requirements into findings.

use serde::Serialize;

use crate::Host;
use crate::caps;
use crate::recipe::{Probe, Requirement, Severity, UsbMatch};
use crate::usb::UsbDevice;

/// Outcome of one check, ordered from best to worst.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pass,
    Info,
    Warn,
    Fail,
}

/// One line of a doctor report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub id: String,
    pub title: String,
    pub status: Status,
    /// What was observed on this machine.
    pub detail: String,
    /// Why the check matters.
    pub why: Option<String>,
    /// What to do about it; only set when the check did not pass.
    pub fix: Option<String>,
}

impl Finding {
    pub fn new(id: &str, title: &str, status: Status, detail: impl Into<String>) -> Self {
        Self {
            id: id.to_owned(),
            title: title.to_owned(),
            status,
            detail: detail.into(),
            why: None,
            fix: None,
        }
    }

    pub fn with_fix(mut self, fix: &str) -> Self {
        self.fix = Some(fix.to_owned());
        self
    }
}

/// A recipe's USB entry paired with the enumerated device that matches it.
#[derive(Debug, Clone, Copy)]
pub struct Present<'a> {
    pub spec: &'a UsbMatch,
    pub device: &'a UsbDevice,
}

/// What a probe can look at.
pub struct ProbeContext<'a> {
    pub host: &'a Host,
    /// The headset's devices that are plugged in right now.
    pub present: &'a [Present<'a>],
}

/// What a probe saw: whether the requirement holds, and the evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub met: bool,
    pub detail: String,
}

impl Observation {
    pub fn met(detail: impl Into<String>) -> Self {
        Self { met: true, detail: detail.into() }
    }

    pub fn unmet(detail: impl Into<String>) -> Self {
        Self { met: false, detail: detail.into() }
    }
}

/// `Ok` is the evidence a requirement holds, `Err` the evidence it does not.
impl From<Result<String, String>> for Observation {
    fn from(result: Result<String, String>) -> Self {
        result.map_or_else(Self::unmet, Self::met)
    }
}

impl From<Severity> for Status {
    fn from(severity: Severity) -> Self {
        match severity {
            Severity::Fail => Self::Fail,
            Severity::Warn => Self::Warn,
            Severity::Info => Self::Info,
        }
    }
}

impl Requirement {
    /// Checks the requirement on this machine.
    pub fn check(&self, ctx: &ProbeContext<'_>) -> Finding {
        let Observation { met, detail } = self.probe.observe(ctx);
        Finding {
            id: self.id.clone(),
            title: self.title.clone(),
            status: if met { Status::Pass } else { self.severity.into() },
            detail,
            why: Some(self.why.clone()),
            fix: (!met).then(|| self.fix.clone()),
        }
    }
}

impl Probe {
    /// Runs the probe. Each recipe `kind` dispatches to one function below.
    pub fn observe(&self, ctx: &ProbeContext<'_>) -> Observation {
        match self {
            Self::DeviceAccess => device_access(ctx),
            Self::UsbPowerOn => usb_power_on(ctx),
            Self::KernelParam { module, param, expect } => kernel_param(ctx.host, module, param, expect),
            Self::Command { name } => command(ctx.host, name),
            Self::FileCapability { command, capability } => {
                file_capability(ctx.host, command, capability).into()
            }
            Self::Library { soname } => library(ctx.host, soname),
        }
    }
}

fn device_access(ctx: &ProbeContext<'_>) -> Observation {
    let nodes: Vec<&std::path::PathBuf> = ctx
        .present
        .iter()
        .filter(|present| present.spec.role.opened_by_runtime())
        .flat_map(|present| &present.device.nodes)
        .collect();
    let blocked: Vec<String> = nodes
        .iter()
        .filter(|node| !ctx.host.can_read_write(node))
        .map(|node| node.display().to_string())
        .collect();

    match (nodes.len(), blocked.is_empty()) {
        (0, _) => Observation::unmet("the headset has no device nodes to open yet"),
        (count, true) => Observation::met(format!("read/write access to all {count} device nodes")),
        (_, false) => Observation::unmet(format!("no read/write access to {}", blocked.join(", "))),
    }
}

fn usb_power_on(ctx: &ProbeContext<'_>) -> Observation {
    let suspendable: Vec<String> = ctx
        .present
        .iter()
        .filter(|present| present.device.power_control.as_deref() != Some("on"))
        .map(|present| format!("{} ({})", present.spec.id, present.device.sysname))
        .collect();

    if suspendable.is_empty() {
        return Observation::met(format!("autosuspend is off for all {} headset devices", ctx.present.len()));
    }
    Observation::unmet(format!("the kernel may still suspend {}", suspendable.join(", ")))
}

fn kernel_param(host: &Host, module: &str, param: &str, expect: &str) -> Observation {
    match host.read(format!("/sys/module/{module}/parameters/{param}")) {
        Some(value) if value == expect => Observation::met(format!("{module}.{param} = {value}")),
        Some(value) => Observation::unmet(format!("{module}.{param} = {value}, expected {expect}")),
        None => Observation::unmet(format!("{module}.{param} cannot be read")),
    }
}

fn command(host: &Host, name: &str) -> Observation {
    match host.which(name) {
        Some(path) => Observation::met(format!("found {}", path.display())),
        None => Observation::unmet(format!("`{name}` is not on PATH or in an Envision prefix")),
    }
}

fn file_capability(host: &Host, command: &str, capability: &str) -> Result<String, String> {
    let path = host.which(command).ok_or_else(|| format!("`{command}` is not installed"))?;
    let number =
        caps::number(capability).ok_or_else(|| format!("`{capability}` is not a known capability"))?;
    let granted = host
        .xattr(&path, caps::XATTR)
        .and_then(|raw| caps::parse(&raw))
        .is_some_and(|caps| caps.grants(number));

    let path = path.display();
    if granted {
        Ok(format!("{path} has {capability}"))
    } else {
        Err(format!("{path} does not have {capability}"))
    }
}

fn library(host: &Host, soname: &str) -> Observation {
    let Some(path) = host.find_library(soname) else {
        return Observation::unmet(format!(
            "`{soname}` is not in the system or Envision library directories"
        ));
    };
    let path_shown = path.display();
    // Being there is not enough: it also has to find what it was built against.
    match host.missing_needs(&path).as_slice() {
        [] => Observation::met(format!("found {path_shown}")),
        [one] => Observation::unmet(format!(
            "{path_shown} cannot be loaded: it needs {one}, which is not installed"
        )),
        [most @ .., last] => Observation::unmet(format!(
            "{path_shown} cannot be loaded: it needs {} and {last}, which are not installed",
            most.join(", ")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{SharedLibrary, Tree, UsbFixture, shared_library};
    use crate::recipe::UsbRole;
    use crate::usb;

    const HMD: UsbFixture<'static> = UsbFixture {
        sysname: "3-4",
        id: "03f0:0367",
        product: "HP VR1000",
        speed: "480",
        power_control: "on",
        bus: 3,
        dev: 7,
        hidraw: &["hidraw4"],
        accessible: true,
    };
    const HUB: UsbFixture<'static> = UsbFixture {
        sysname: "3-3",
        id: "04b4:6506",
        product: "USB2.0 Hub",
        speed: "480",
        power_control: "on",
        bus: 3,
        dev: 6,
        hidraw: &[],
        accessible: false,
    };

    fn spec(id: &str, role: UsbRole) -> UsbMatch {
        UsbMatch {
            id: id.parse().unwrap(),
            name: format!("{role:?}"),
            role,
            identifies: false,
            required: false,
            min_speed_mbps: None,
        }
    }

    /// Runs `probe` against a tree holding the given USB devices, all matched.
    fn observe(probe: &Probe, tree: &Tree, env: &[(&str, &str)]) -> Observation {
        let host = tree.host(env);
        let devices = usb::scan(&host);
        let specs = [spec("03f0:0367", UsbRole::Hmd), spec("04b4:6506", UsbRole::Hub)];
        let present: Vec<Present> = specs
            .iter()
            .filter_map(|spec| Some(Present { spec, device: devices.iter().find(|d| d.id == spec.id)? }))
            .collect();
        probe.observe(&ProbeContext { host: &host, present: &present })
    }

    fn tree() -> (tempfile::TempDir, Tree) {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        (dir, tree)
    }

    #[test]
    fn device_access_passes_when_runtime_devices_can_be_opened() {
        let (_dir, tree) = tree();
        tree.usb(&HMD).usb(&HUB); // the hub is locked, but the runtime never opens hubs

        let seen = observe(&Probe::DeviceAccess, &tree, &[]);

        assert_eq!(seen, Observation::met("read/write access to all 2 device nodes"));
    }

    #[test]
    fn device_access_names_every_node_the_user_cannot_open() {
        let (_dir, tree) = tree();
        tree.usb(&UsbFixture { accessible: false, ..HMD });

        let seen = observe(&Probe::DeviceAccess, &tree, &[]);

        assert_eq!(seen, Observation::unmet("no read/write access to /dev/bus/usb/003/007, /dev/hidraw4"));
    }

    #[test]
    fn usb_power_passes_when_every_headset_device_stays_on() {
        let (_dir, tree) = tree();
        tree.usb(&HMD).usb(&HUB);

        let seen = observe(&Probe::UsbPowerOn, &tree, &[]);

        assert_eq!(seen, Observation::met("autosuspend is off for all 2 headset devices"));
    }

    #[test]
    fn usb_power_names_devices_left_on_autosuspend() {
        let (_dir, tree) = tree();
        tree.usb(&HMD).usb(&UsbFixture { power_control: "auto", ..HUB });

        let seen = observe(&Probe::UsbPowerOn, &tree, &[]);

        assert_eq!(seen, Observation::unmet("the kernel may still suspend 04b4:6506 (3-3)"));
    }

    #[test]
    fn kernel_param_compares_the_live_value() {
        let (_dir, tree) = tree();
        tree.file("/sys/module/usbcore/parameters/autosuspend", "2\n");
        let probe = |expect: &str| Probe::KernelParam {
            module: "usbcore".into(),
            param: "autosuspend".into(),
            expect: expect.into(),
        };

        assert_eq!(observe(&probe("2"), &tree, &[]), Observation::met("usbcore.autosuspend = 2"));
        assert_eq!(
            observe(&probe("-1"), &tree, &[]),
            Observation::unmet("usbcore.autosuspend = 2, expected -1")
        );
    }

    #[test]
    fn kernel_param_reports_a_parameter_that_does_not_exist() {
        let (_dir, tree) = tree();
        let probe = Probe::KernelParam { module: "nope".into(), param: "x".into(), expect: "1".into() };

        assert_eq!(observe(&probe, &tree, &[]), Observation::unmet("nope.x cannot be read"));
    }

    #[test]
    fn command_reports_where_it_was_found() {
        let (_dir, tree) = tree();
        tree.file("/usr/bin/monado-service", "");
        let env = [("PATH", "/usr/bin")];

        assert_eq!(
            observe(&Probe::Command { name: "monado-service".into() }, &tree, &env),
            Observation::met("found /usr/bin/monado-service")
        );
        assert_eq!(
            observe(&Probe::Command { name: "wivrn-server".into() }, &tree, &env),
            Observation::unmet("`wivrn-server` is not on PATH or in an Envision prefix")
        );
    }

    #[test]
    fn file_capability_is_unmet_without_the_command_or_the_capability() {
        let (_dir, tree) = tree();
        tree.file("/usr/bin/monado-service", "");
        let env = [("PATH", "/usr/bin")];
        let probe = |command: &str| Probe::FileCapability {
            command: command.into(),
            capability: "cap_sys_nice".into(),
        };

        assert_eq!(
            observe(&probe("monado-service"), &tree, &env),
            Observation::unmet("/usr/bin/monado-service does not have cap_sys_nice")
        );
        assert_eq!(observe(&probe("missing"), &tree, &env), Observation::unmet("`missing` is not installed"));
    }

    #[test]
    fn library_reports_where_it_was_found() {
        let (_dir, tree) = tree();
        tree.file("/usr/lib/libbasalt.so.2", "");

        assert_eq!(
            observe(&Probe::Library { soname: "libbasalt.so".into() }, &tree, &[]),
            Observation::met("found /usr/lib/libbasalt.so.2")
        );
        assert_eq!(
            observe(&Probe::Library { soname: "libsurvive.so".into() }, &tree, &[]),
            Observation::unmet("`libsurvive.so` is not in the system or Envision library directories")
        );
    }

    #[test]
    fn a_library_that_is_there_but_cannot_load_says_what_it_is_missing() {
        let (_dir, tree) = tree();
        let basalt = Probe::Library { soname: "libbasalt.so".into() };
        let needs = ["libc.so.6", "libopencv_features.so.500", "libopencv_core.so.500", "libfmt.so.11"];
        tree.bytes(
            "/usr/lib/libbasalt.so.2",
            &shared_library(&SharedLibrary { needs: &needs, ..Default::default() }),
        )
        .file("/usr/lib/libc.so.6", "")
        .file("/usr/lib/libopencv_core.so.501", "");

        assert_eq!(
            observe(&basalt, &tree, &[]),
            Observation::unmet(
                "/usr/lib/libbasalt.so.2 cannot be loaded: it needs libopencv_features.so.500, \
                 libopencv_core.so.500 and libfmt.so.11, which are not installed"
            )
        );

        tree.file("/usr/lib/libopencv_features.so.500", "").file("/usr/lib/libfmt.so.11", "");
        assert_eq!(
            observe(&basalt, &tree, &[]),
            Observation::unmet(
                "/usr/lib/libbasalt.so.2 cannot be loaded: it needs libopencv_core.so.500, which is not installed"
            )
        );

        tree.file("/usr/lib/libopencv_core.so.500", "");
        assert_eq!(observe(&basalt, &tree, &[]), Observation::met("found /usr/lib/libbasalt.so.2"));
    }

    #[test]
    fn a_library_the_linker_finds_elsewhere_loads() {
        let (_dir, tree) = tree();
        let needs = ["libtbb.so.12"];
        tree.bytes(
            "/usr/lib/libbasalt.so.2",
            &shared_library(&SharedLibrary { needs: &needs, ..Default::default() }),
        )
        .file("/opt/intel/lib/libtbb.so.12", "");
        let basalt = Probe::Library { soname: "libbasalt.so".into() };

        assert!(!observe(&basalt, &tree, &[]).met);
        assert!(observe(&basalt, &tree, &[("LD_LIBRARY_PATH", "/opt/intel/lib")]).met);
    }

    fn requirement(severity: Severity, probe: Probe) -> Requirement {
        Requirement {
            id: "req".into(),
            title: "Title".into(),
            severity,
            why: "Because.".into(),
            fix: "Do this.".into(),
            probe,
        }
    }

    #[test]
    fn a_met_requirement_passes_and_offers_no_fix() {
        let (_dir, tree) = tree();
        tree.file("/usr/bin/monado-service", "");
        let host = tree.host(&[("PATH", "/usr/bin")]);

        let finding = requirement(Severity::Fail, Probe::Command { name: "monado-service".into() })
            .check(&ProbeContext { host: &host, present: &[] });

        assert_eq!(finding.status, Status::Pass);
        assert_eq!(finding.why.as_deref(), Some("Because."));
        assert_eq!(finding.fix, None);
    }

    #[test]
    fn an_unmet_requirement_takes_its_severity_and_carries_the_fix() {
        let (_dir, tree) = tree();
        let host = tree.host(&[]);
        let missing = Probe::Command { name: "monado-service".into() };
        let ctx = ProbeContext { host: &host, present: &[] };

        let by_severity = [Severity::Fail, Severity::Warn, Severity::Info]
            .map(|severity| requirement(severity, missing.clone()).check(&ctx).status);

        assert_eq!(by_severity, [Status::Fail, Status::Warn, Status::Info]);
        assert_eq!(requirement(Severity::Warn, missing).check(&ctx).fix.as_deref(), Some("Do this."));
    }
}
