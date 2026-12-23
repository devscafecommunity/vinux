//! A read-only view of one machine.
//!
//! Every probe reads through a [`Host`] instead of touching `/sys`, `/dev` or
//! the environment directly. Paths are written as they appear on a real system
//! (`/sys/bus/usb/devices`) and resolved under the host root, so tests point the
//! same code at a temporary tree.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Environment variable that points the live host at a captured tree.
pub const SYSROOT_ENV: &str = "VINUX_SYSROOT";

#[derive(Debug, Clone)]
pub struct Host {
    root: PathBuf,
    env: BTreeMap<String, String>,
}

/// Library directories searched on every distro, before the per-arch and
/// Envision ones.
const LIB_DIRS: &[&str] = &["/usr/lib", "/usr/lib64", "/usr/local/lib", "/usr/local/lib64", "/lib", "/lib64"];

/// Where Envision installs the runtimes it builds, relative to the XDG data dir.
const ENVISION_PREFIXES: &str = "envision/prefixes";

impl Host {
    /// The machine vinux is running on. `VINUX_SYSROOT` swaps the root for a
    /// captured tree while keeping the real environment.
    pub fn live() -> Self {
        let env: BTreeMap<String, String> = std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .collect();
        let root = env.get(SYSROOT_ENV).map_or_else(|| PathBuf::from("/"), PathBuf::from);
        Self { root, env }
    }

    /// A host rooted at `root` with an explicit environment.
    pub fn at(root: impl Into<PathBuf>, env: impl IntoIterator<Item = (String, String)>) -> Self {
        Self { root: root.into(), env: env.into_iter().collect() }
    }

    /// Maps a path as written on a real system to its place under the root.
    pub fn resolve(&self, logical: impl AsRef<Path>) -> PathBuf {
        let logical = logical.as_ref();
        self.root.join(logical.strip_prefix("/").unwrap_or(logical))
    }

    /// File contents with surrounding whitespace removed; `None` if unreadable.
    pub fn read(&self, logical: impl AsRef<Path>) -> Option<String> {
        std::fs::read_to_string(self.resolve(logical)).ok().map(|s| s.trim().to_owned())
    }

    /// Entry names of a directory, sorted; empty if it cannot be listed.
    pub fn list(&self, logical: impl AsRef<Path>) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.resolve(logical)) else { return Vec::new() };
        let mut names: Vec<String> = entries.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect();
        names.sort();
        names
    }

    pub fn is_file(&self, logical: impl AsRef<Path>) -> bool {
        self.resolve(logical).is_file()
    }

    /// Last path component a symlink points at (`driver -> ../../nvidia`).
    pub fn link_name(&self, logical: impl AsRef<Path>) -> Option<String> {
        let target = std::fs::read_link(self.resolve(logical)).ok()?;
        Some(target.file_name()?.to_str()?.to_owned())
    }

    /// A non-empty environment variable.
    pub fn env(&self, key: &str) -> Option<&str> {
        self.env.get(key).map(String::as_str).filter(|v| !v.is_empty())
    }

    pub fn home(&self) -> Option<PathBuf> {
        self.env("HOME").map(PathBuf::from)
    }

    pub fn config_home(&self) -> Option<PathBuf> {
        self.xdg_dir("XDG_CONFIG_HOME", ".config")
    }

    pub fn data_home(&self) -> Option<PathBuf> {
        self.xdg_dir("XDG_DATA_HOME", ".local/share")
    }

    fn xdg_dir(&self, var: &str, home_fallback: &str) -> Option<PathBuf> {
        self.env(var).map(PathBuf::from).or_else(|| Some(self.home()?.join(home_fallback)))
    }

    /// Install prefixes of runtimes built by Envision.
    fn envision_prefixes(&self) -> Vec<PathBuf> {
        let Some(base) = self.data_home().map(|d| d.join(ENVISION_PREFIXES)) else { return Vec::new() };
        self.list(&base).into_iter().map(|name| base.join(name)).collect()
    }

    /// Locates a command on `PATH`, then in Envision prefixes.
    pub fn which(&self, name: &str) -> Option<PathBuf> {
        let path_dirs = self.env("PATH").into_iter().flat_map(|p| p.split(':')).map(PathBuf::from);
        let prefix_dirs = self.envision_prefixes().into_iter().map(|p| p.join("bin"));
        path_dirs.chain(prefix_dirs).map(|dir| dir.join(name)).find(|candidate| self.is_file(candidate))
    }

    /// Locates a shared library by soname (`libfoo.so` also matches
    /// `libfoo.so.2`) in the system and Envision library directories.
    pub fn find_library(&self, soname: &str) -> Option<PathBuf> {
        let versioned = format!("{soname}.");
        let multiarch = format!("/usr/lib/{}-linux-gnu", std::env::consts::ARCH);
        let system_dirs = LIB_DIRS.iter().map(PathBuf::from).chain([PathBuf::from(multiarch)]);
        let prefix_dirs = self.envision_prefixes().into_iter().flat_map(|p| [p.join("lib"), p.join("lib64")]);
        system_dirs.chain(prefix_dirs).find_map(|dir| {
            let name = self.list(&dir).into_iter().find(|n| n == soname || n.starts_with(&versioned))?;
            Some(dir.join(name))
        })
    }

    /// Whether the current user may open the path for reading and writing.
    /// Uses `access(2)`, so ACLs granted by udev's `uaccess` tag count.
    pub fn can_read_write(&self, logical: impl AsRef<Path>) -> bool {
        use rustix::fs::{Access, access};
        access(self.resolve(logical), Access::READ_OK | Access::WRITE_OK).is_ok()
    }

    /// Raw value of an extended attribute; `None` if absent or unreadable.
    ///
    /// A captured tree cannot hold `security.*` attributes (only root may set
    /// them), so it carries each one as a `<file>.xattr.<name>` sidecar file.
    pub fn xattr(&self, logical: impl AsRef<Path>, name: &str) -> Option<Vec<u8>> {
        let path = self.resolve(logical);
        if self.is_captured() {
            let mut sidecar = path.into_os_string();
            sidecar.push(format!(".xattr.{name}"));
            return std::fs::read(sidecar).ok();
        }
        let mut buf = [0u8; 256];
        let len = rustix::fs::getxattr(path, name, &mut buf[..]).ok()?;
        Some(buf[..len].to_vec())
    }

    /// Whether this host reads a captured tree instead of the live machine.
    pub fn is_captured(&self) -> bool {
        self.root != Path::new("/")
    }

    /// The path with every symlink resolved, still written as on the real
    /// system; `None` if it does not exist.
    pub fn canonical(&self, logical: impl AsRef<Path>) -> Option<PathBuf> {
        let physical = std::fs::canonicalize(self.resolve(logical)).ok()?;
        let root = std::fs::canonicalize(&self.root).ok()?;
        Some(Path::new("/").join(physical.strip_prefix(root).ok()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn host(root: &Path, env: &[(&str, &str)]) -> Host {
        Host::at(root, env.iter().map(|(k, v)| (k.to_string(), v.to_string())))
    }

    #[test]
    fn reads_files_under_the_root_trimmed() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("sys/module/usbcore/parameters")).unwrap();
        fs::write(dir.path().join("sys/module/usbcore/parameters/autosuspend"), "2\n").unwrap();
        let host = host(dir.path(), &[]);

        assert_eq!(host.read("/sys/module/usbcore/parameters/autosuspend").as_deref(), Some("2"));
        assert_eq!(host.read("/sys/module/usbcore/parameters/missing"), None);
    }

    #[test]
    fn lists_directory_entries_sorted_and_empty_when_missing() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("sys/b")).unwrap();
        fs::create_dir_all(dir.path().join("sys/a")).unwrap();
        let host = host(dir.path(), &[]);

        assert_eq!(host.list("/sys"), ["a", "b"]);
        assert!(host.list("/nope").is_empty());
    }

    #[test]
    fn config_home_prefers_xdg_then_home() {
        let dir = tempfile::tempdir().unwrap();
        let xdg = host(dir.path(), &[("XDG_CONFIG_HOME", "/cfg"), ("HOME", "/home/u")]);
        let home = host(dir.path(), &[("HOME", "/home/u")]);

        assert_eq!(xdg.config_home(), Some(PathBuf::from("/cfg")));
        assert_eq!(home.config_home(), Some(PathBuf::from("/home/u/.config")));
        assert_eq!(host(dir.path(), &[]).config_home(), None);
    }

    #[test]
    fn finds_commands_on_path_and_in_envision_prefixes() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("usr/bin")).unwrap();
        fs::write(dir.path().join("usr/bin/steam"), "").unwrap();
        let prefix = "home/u/.local/share/envision/prefixes/wmr_default/bin";
        fs::create_dir_all(dir.path().join(prefix)).unwrap();
        fs::write(dir.path().join(prefix).join("monado-service"), "").unwrap();
        let host = host(dir.path(), &[("PATH", "/usr/local/bin:/usr/bin"), ("HOME", "/home/u")]);

        assert_eq!(host.which("steam"), Some(PathBuf::from("/usr/bin/steam")));
        assert_eq!(
            host.which("monado-service"),
            Some(PathBuf::from("/home/u/.local/share/envision/prefixes/wmr_default/bin/monado-service"))
        );
        assert_eq!(host.which("wivrn-server"), None);
    }

    #[test]
    fn finds_libraries_by_soname_prefix() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("usr/lib")).unwrap();
        fs::write(dir.path().join("usr/lib/libbasalt.so.2"), "").unwrap();
        fs::write(dir.path().join("usr/lib/libbasalt_extra.so"), "").unwrap();
        let host = host(dir.path(), &[]);

        assert_eq!(host.find_library("libbasalt.so"), Some(PathBuf::from("/usr/lib/libbasalt.so.2")));
        assert_eq!(host.find_library("libsurvive.so"), None);
    }

    #[test]
    fn captured_trees_carry_extended_attributes_as_sidecar_files() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("usr/bin")).unwrap();
        fs::write(dir.path().join("usr/bin/monado-service"), "").unwrap();
        fs::write(dir.path().join("usr/bin/monado-service.xattr.security.capability"), [1, 0, 0, 2]).unwrap();
        let host = host(dir.path(), &[]);

        assert_eq!(host.xattr("/usr/bin/monado-service", "security.capability"), Some(vec![1, 0, 0, 2]));
        assert_eq!(host.xattr("/usr/bin/monado-service", "security.selinux"), None);
    }

    #[test]
    fn canonical_follows_symlinks_and_stays_logical() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("usr/share/openxr/1")).unwrap();
        fs::create_dir_all(dir.path().join("cfg")).unwrap();
        fs::write(dir.path().join("usr/share/openxr/1/openxr_monado.json"), "{}").unwrap();
        std::os::unix::fs::symlink(
            "../usr/share/openxr/1/openxr_monado.json",
            dir.path().join("cfg/active.json"),
        )
        .unwrap();
        let host = host(dir.path(), &[]);

        assert_eq!(
            host.canonical("/cfg/active.json"),
            Some(PathBuf::from("/usr/share/openxr/1/openxr_monado.json"))
        );
        assert_eq!(host.canonical("/cfg/missing.json"), None);
    }

    #[test]
    fn read_write_access_follows_file_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("dev")).unwrap();
        let open = dir.path().join("dev/hidraw0");
        let locked = dir.path().join("dev/hidraw1");
        fs::write(&open, "").unwrap();
        fs::write(&locked, "").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let host = host(dir.path(), &[]);

        assert!(host.can_read_write("/dev/hidraw0"));
        assert!(!host.can_read_write("/dev/hidraw1"));
        assert!(!host.can_read_write("/dev/hidraw9"));
    }
}
