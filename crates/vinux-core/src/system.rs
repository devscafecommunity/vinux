//! Facts about the machine itself, whatever headset is plugged in.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::Host;
use crate::check::{Finding, Status};

type Check = fn(&Host) -> Finding;

/// The system section of a report: one finding per entry, in this order.
const CHECKS: &[Check] = &[session, gpu, openxr_runtime, openvr_runtime];

pub fn findings(host: &Host) -> Vec<Finding> {
    CHECKS.iter().map(|check| check(host)).collect()
}

const DRM: &str = "/sys/class/drm";

const SESSION_NAMES: &[(&str, &str)] = &[("wayland", "Wayland"), ("x11", "X11"), ("tty", "Text console")];

/// PCI vendor ids of the GPUs VR runs on.
const GPU_VENDORS: &[(&str, &str)] = &[("0x10de", "NVIDIA"), ("0x1002", "AMD"), ("0x8086", "Intel")];

/// OpenVR implementations, recognised by a fragment of their install path.
const OPENVR_RUNTIMES: &[(&str, &str)] =
    &[("xrizer", "xrizer"), ("opencomposite", "OpenComposite"), ("steamvr", "SteamVR")];

const SELECT_RUNTIME_FIX: &str = "Select a runtime: start it from a launcher that does so (Envision, WiVRn), or link its manifest to ~/.config/openxr/1/active_runtime.json.";

/// Looks a key up in one of the name tables above.
fn lookup(table: &'static [(&str, &str)], key: &str) -> Option<&'static str> {
    table.iter().find(|(known, _)| *known == key).map(|(_, name)| *name)
}

fn session(host: &Host) -> Finding {
    let name = |kind: &str| lookup(SESSION_NAMES, kind).map_or_else(|| kind.to_owned(), str::to_owned);
    let detail = match (host.env("XDG_SESSION_TYPE"), host.env("XDG_CURRENT_DESKTOP")) {
        (Some(kind), Some(desktop)) => format!("{} session on {desktop}", name(kind)),
        (Some(kind), None) => format!("{} session", name(kind)),
        (None, _) => "unknown, XDG_SESSION_TYPE is not set".to_owned(),
    };
    Finding::new("session", "Desktop session", Status::Info, detail)
}

struct Gpu {
    vendor: String,
    driver: Option<String>,
    version: Option<String>,
}

impl Gpu {
    fn describe(&self) -> String {
        match (&self.driver, &self.version) {
            (Some(driver), Some(version)) => format!("{} with the {driver} driver {version}", self.vendor),
            (Some(driver), None) => format!("{} with the {driver} driver", self.vendor),
            (None, _) => format!("{} with no kernel driver bound", self.vendor),
        }
    }
}

/// `card0` is a GPU; `card0-HDMI-A-1` is one of its connectors.
fn is_card(name: &str) -> bool {
    name.strip_prefix("card")
        .is_some_and(|index| !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()))
}

fn gpus(host: &Host) -> Vec<Gpu> {
    let read_gpu = |card: String| {
        let device = Path::new(DRM).join(card).join("device");
        let vendor_id = host.read(device.join("vendor"))?;
        let driver = host.link_name(device.join("driver"));
        let version = driver.as_ref().and_then(|driver| host.read(format!("/sys/module/{driver}/version")));
        let vendor =
            lookup(GPU_VENDORS, &vendor_id).map_or_else(|| format!("vendor {vendor_id}"), str::to_owned);
        Some(Gpu { vendor, driver, version })
    };
    host.list(DRM).into_iter().filter(|name| is_card(name)).filter_map(read_gpu).collect()
}

fn gpu(host: &Host) -> Finding {
    let gpus = gpus(host);
    let detail = gpus.iter().map(Gpu::describe).collect::<Vec<_>>().join("; ");
    let finding = |status, detail: String| Finding::new("gpu", "Graphics", status, detail);

    match (gpus.is_empty(), gpus.iter().any(|gpu| gpu.driver.is_none())) {
        (true, _) => finding(Status::Warn, "no GPU found in /sys/class/drm".to_owned()),
        (false, true) => finding(Status::Warn, detail)
            .with_fix("Install the driver for this GPU. VR needs hardware-accelerated Vulkan."),
        (false, false) => finding(Status::Info, detail),
    }
}

#[derive(Deserialize)]
struct RuntimeManifest {
    runtime: RuntimeEntry,
}

#[derive(Deserialize)]
struct RuntimeEntry {
    name: Option<String>,
    library_path: PathBuf,
}

/// Where the OpenXR loader looks for the active runtime, most specific first.
fn openxr_manifest_candidates(host: &Host) -> Vec<PathBuf> {
    let per_arch = format!("openxr/1/active_runtime.{}.json", std::env::consts::ARCH);
    let system_dirs = host.env("XDG_CONFIG_DIRS").unwrap_or("/etc/xdg").split(':').map(PathBuf::from);
    let dirs = host.config_home().into_iter().chain(system_dirs).chain([PathBuf::from("/etc")]);
    let manifests = dirs.flat_map(|dir| [dir.join(&per_arch), dir.join("openxr/1/active_runtime.json")]);
    host.env("XR_RUNTIME_JSON").map(PathBuf::from).into_iter().chain(manifests).collect()
}

/// The manifest of the runtime that is selected right now, if any.
pub fn selected_openxr_manifest(host: &Host) -> Option<PathBuf> {
    openxr_manifest_candidates(host).into_iter().find(|path| host.is_file(path))
}

/// A library path with a directory part is relative to the manifest's real
/// location; a bare file name is left for the dynamic linker to find.
fn library_is_missing(host: &Host, manifest: &Path, library: &Path) -> bool {
    if library.components().count() == 1 {
        return false;
    }
    let Some(real_manifest) = host.canonical(manifest) else { return true };
    !host.is_file(real_manifest.with_file_name("").join(library))
}

/// The runtime's name, or what is wrong with its manifest.
fn read_runtime(host: &Host, manifest: &Path) -> Result<String, String> {
    let text = host.read(manifest).ok_or("cannot be read")?;
    let RuntimeManifest { runtime } = serde_json::from_str(&text).map_err(|_| "is not a runtime manifest")?;
    if library_is_missing(host, manifest, &runtime.library_path) {
        return Err(format!("points at {}, which does not exist", runtime.library_path.display()));
    }
    let file_name = runtime.library_path.file_name().map(|name| name.to_string_lossy().into_owned());
    Ok(runtime.name.or(file_name).unwrap_or_default())
}

fn openxr_runtime(host: &Host) -> Finding {
    let finding = |status, detail: String| Finding::new("openxr-runtime", "OpenXR runtime", status, detail);
    let Some(manifest) = selected_openxr_manifest(host) else {
        return no_openxr_runtime(host, finding);
    };

    match read_runtime(host, &manifest) {
        Ok(name) => finding(Status::Info, format!("{name}, selected by {}", manifest.display())),
        Err(problem) => {
            finding(Status::Warn, format!("{} {problem}", manifest.display())).with_fix(SELECT_RUNTIME_FIX)
        }
    }
}

/// Launchers such as Envision select the runtime only while a session runs, so
/// having none selected is normal on machines that use one.
fn no_openxr_runtime(host: &Host, finding: impl Fn(Status, String) -> Finding) -> Finding {
    match host.which("envision") {
        Some(_) => finding(
            Status::Info,
            "none selected right now; Envision selects one when it starts a session".to_owned(),
        ),
        None => finding(Status::Warn, "none selected, so OpenXR apps cannot find a runtime".to_owned())
            .with_fix(SELECT_RUNTIME_FIX),
    }
}

#[derive(Deserialize)]
struct VrPaths {
    #[serde(default)]
    runtime: Vec<String>,
}

fn registered_openvr_runtime(host: &Host) -> Option<String> {
    let text = host.read(host.config_home()?.join("openvr/openvrpaths.vrpath"))?;
    serde_json::from_str::<VrPaths>(&text).ok()?.runtime.into_iter().next()
}

fn describe_openvr_runtime(path: String) -> String {
    let lowercase = path.to_lowercase();
    match OPENVR_RUNTIMES.iter().find(|(fragment, _)| lowercase.contains(fragment)) {
        Some((_, name)) => format!("{name}, at {path}"),
        None => path,
    }
}

fn openvr_runtime(host: &Host) -> Finding {
    let detail = registered_openvr_runtime(host).map_or_else(
        || "none registered; OpenVR games need xrizer or OpenComposite to reach an OpenXR runtime".to_owned(),
        describe_openvr_runtime,
    );
    Finding::new("openvr-runtime", "OpenVR runtime", Status::Info, detail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{self, ENV, Tree};

    fn tree() -> (tempfile::TempDir, Tree) {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        (dir, tree)
    }

    fn status_and_detail(finding: Finding) -> (Status, String) {
        (finding.status, finding.detail)
    }

    #[test]
    fn reports_every_system_fact_in_order() {
        let (_dir, tree) = tree();

        let ids: Vec<String> = findings(&tree.host(&[])).into_iter().map(|f| f.id).collect();

        assert_eq!(ids, ["session", "gpu", "openxr-runtime", "openvr-runtime"]);
    }

    #[test]
    fn session_names_the_display_server_and_desktop() {
        let (_dir, tree) = tree();

        assert_eq!(session(&tree.host(ENV)).detail, "Wayland session on KDE");
        assert_eq!(session(&tree.host(&[("XDG_SESSION_TYPE", "x11")])).detail, "X11 session");
        assert_eq!(session(&tree.host(&[])).detail, "unknown, XDG_SESSION_TYPE is not set");
    }

    #[test]
    fn gpu_names_vendor_driver_and_version() {
        let (_dir, tree) = tree();
        fixture::hp_vr1000_fresh(&tree);

        let seen = status_and_detail(gpu(&tree.host(&[])));

        assert_eq!(seen, (Status::Info, "NVIDIA with the nvidia driver 620.85.02".to_owned()));
    }

    #[test]
    fn gpu_without_a_bound_driver_is_a_warning_with_a_fix() {
        let (_dir, tree) = tree();
        tree.file("/sys/class/drm/card0/device/vendor", "0x1002");

        let finding = gpu(&tree.host(&[]));

        assert_eq!(finding.status, Status::Warn);
        assert_eq!(finding.detail, "AMD with no kernel driver bound");
        assert!(finding.fix.is_some());
    }

    #[test]
    fn gpu_warns_when_no_card_exists_and_keeps_unknown_vendor_ids() {
        let (_dir, tree) = tree();
        assert_eq!(gpu(&tree.host(&[])).status, Status::Warn);

        tree.file("/sys/class/drm/card0/device/vendor", "0x1af4")
            .symlink("/sys/class/drm/card0/device/driver", "../../drivers/virtio-pci");
        assert_eq!(gpu(&tree.host(&[])).detail, "vendor 0x1af4 with the virtio-pci driver");
    }

    #[test]
    fn openxr_names_the_runtime_behind_a_symlinked_manifest() {
        let (_dir, tree) = tree();
        fixture::hp_vr1000_ready(&tree);

        let seen = status_and_detail(openxr_runtime(&tree.host(ENV)));

        assert_eq!(
            seen,
            (Status::Info, "Monado, selected by /home/vr/.config/openxr/1/active_runtime.json".to_owned())
        );
    }

    #[test]
    fn openxr_warns_when_the_manifest_points_at_a_missing_library() {
        let (_dir, tree) = tree();
        tree.file(
            "/home/vr/.config/openxr/1/active_runtime.json",
            r#"{"runtime": {"library_path": "/opt/gone/libopenxr_gone.so"}}"#,
        );

        let finding = openxr_runtime(&tree.host(ENV));

        assert_eq!(finding.status, Status::Warn);
        assert_eq!(
            finding.detail,
            "/home/vr/.config/openxr/1/active_runtime.json points at /opt/gone/libopenxr_gone.so, which does not exist"
        );
        assert!(finding.fix.is_some());
    }

    #[test]
    fn openxr_trusts_a_bare_library_name_and_falls_back_to_it_for_the_name() {
        let (_dir, tree) = tree();
        tree.file(
            "/etc/xdg/openxr/1/active_runtime.json",
            r#"{"runtime": {"library_path": "libopenxr_wivrn.so"}}"#,
        );

        let seen = status_and_detail(openxr_runtime(&tree.host(ENV)));

        assert_eq!(
            seen,
            (
                Status::Info,
                "libopenxr_wivrn.so, selected by /etc/xdg/openxr/1/active_runtime.json".to_owned()
            )
        );
    }

    #[test]
    fn openxr_prefers_the_environment_override() {
        let (_dir, tree) = tree();
        fixture::hp_vr1000_ready(&tree);
        tree.file("/tmp/other.json", r#"{"runtime": {"name": "Other", "library_path": "libother.so"}}"#);
        let env: Vec<(&str, &str)> =
            ENV.iter().copied().chain([("XR_RUNTIME_JSON", "/tmp/other.json")]).collect();

        assert_eq!(openxr_runtime(&tree.host(&env)).detail, "Other, selected by /tmp/other.json");
    }

    #[test]
    fn openxr_warns_about_a_manifest_that_is_not_one() {
        let (_dir, tree) = tree();
        tree.file("/home/vr/.config/openxr/1/active_runtime.json", "not json");

        let finding = openxr_runtime(&tree.host(ENV));

        assert_eq!(finding.status, Status::Warn);
        assert_eq!(finding.detail, "/home/vr/.config/openxr/1/active_runtime.json is not a runtime manifest");
    }

    #[test]
    fn no_openxr_runtime_is_a_warning_unless_a_launcher_selects_one() {
        let (_dir, tree) = tree();
        let bare = openxr_runtime(&tree.host(ENV));
        tree.file("/usr/bin/envision", "");
        let with_envision = openxr_runtime(&tree.host(ENV));

        assert_eq!(bare.status, Status::Warn);
        assert!(bare.fix.is_some());
        assert_eq!(with_envision.status, Status::Info);
        assert_eq!(with_envision.fix, None);
    }

    #[test]
    fn openvr_names_known_runtimes_by_their_path() {
        let (_dir, tree) = tree();
        let detail_for = |path: &str| {
            let manifest = format!(r#"{{"runtime": ["{path}"], "version": 1}}"#);
            tree.file("/home/vr/.config/openvr/openvrpaths.vrpath", &manifest);
            openvr_runtime(&tree.host(ENV)).detail
        };

        assert_eq!(detail_for("/usr/lib/xrizer"), "xrizer, at /usr/lib/xrizer");
        assert_eq!(
            detail_for("/home/vr/.local/share/Steam/steamapps/common/SteamVR"),
            "SteamVR, at /home/vr/.local/share/Steam/steamapps/common/SteamVR"
        );
        assert_eq!(detail_for("/opt/custom"), "/opt/custom");
    }

    #[test]
    fn openvr_says_when_nothing_is_registered() {
        let (_dir, tree) = tree();

        let finding = openvr_runtime(&tree.host(ENV));

        assert_eq!(finding.status, Status::Info);
        assert!(finding.detail.starts_with("none registered"), "{}", finding.detail);
    }
}
