//! A view of one machine.
//!
//! Every probe reads through a [`Host`] instead of touching `/sys`, `/dev` or
//! the environment directly, and every fix writes through it. Paths are written as they appear on a real system
//! (`/sys/bus/usb/devices`) and resolved under the host root, so tests point the
//! same code at a temporary tree.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use crate::elf;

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

/// The dynamic linker's configuration: the directories it searches besides
/// its defaults, one a line, and `include` lines naming more such files.
const LINKER_CONFIG: &str = "/etc/ld.so.conf";

/// How many files deep `include` lines are followed: the usual layout is
/// one, and a file that includes itself has to end somewhere.
const LINKER_INCLUDES: u8 = 3;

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
    /// The same machine as seen without one environment variable.
    pub fn without_env(&self, key: &str) -> Self {
        let mut copy = self.clone();
        copy.env.remove(key);
        copy
    }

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

    /// Where programs keep state that should survive a restart.
    pub fn state_home(&self) -> Option<PathBuf> {
        self.xdg_dir("XDG_STATE_HOME", ".local/state")
    }

    /// Where programs put their sockets for as long as the user is logged in.
    pub fn runtime_dir(&self) -> Option<PathBuf> {
        self.env("XDG_RUNTIME_DIR").map(PathBuf::from)
    }

    /// Where a symlink points, exactly as it is written.
    pub fn link_target(&self, logical: impl AsRef<Path>) -> Option<PathBuf> {
        std::fs::read_link(self.resolve(logical)).ok()
    }

    /// Ids of the running processes called `name`.
    /// Whether process `pid` exists, on the real machine regardless of
    /// where this host's files are. Sessions are owned by real processes
    /// even when vinux looks at a captured machine.
    pub fn process_alive(pid: u32) -> bool {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
    }

    pub fn processes_named(&self, name: &str) -> Vec<u32> {
        let ids = self.list("/proc").into_iter().filter_map(|entry| entry.parse::<u32>().ok());
        ids.filter(|id| self.read(format!("/proc/{id}/comm")).is_some_and(|comm| comm.trim() == name))
            .collect()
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
        self.library_dirs().into_iter().find_map(|dir| {
            let name = self.list(&dir).into_iter().find(|n| n == soname || n.starts_with(&versioned))?;
            Some(dir.join(name))
        })
    }

    /// Where libraries are installed: the system's directories, then Envision's.
    fn library_dirs(&self) -> Vec<PathBuf> {
        let multiarch = format!("/usr/lib/{}-linux-gnu", std::env::consts::ARCH);
        let system_dirs = LIB_DIRS.iter().map(PathBuf::from).chain([PathBuf::from(multiarch)]);
        let prefix_dirs = self.envision_prefixes().into_iter().flat_map(|p| [p.join("lib"), p.join("lib64")]);
        system_dirs.chain(prefix_dirs).collect()
    }

    /// The directories the dynamic linker searches besides its own defaults:
    /// those `LD_LIBRARY_PATH` names, then those its configuration adds.
    pub fn linker_dirs(&self) -> Vec<PathBuf> {
        let asked = self.env("LD_LIBRARY_PATH").into_iter().flat_map(|dirs| dirs.split(':'));
        let asked = asked.filter(|dir| !dir.is_empty()).map(PathBuf::from);
        asked.chain(self.linker_config(Path::new(LINKER_CONFIG), LINKER_INCLUDES)).collect()
    }

    /// The directories one linker configuration file adds, in its own order.
    /// `includes` is how many more files deep its `include` lines are followed.
    fn linker_config(&self, file: &Path, includes: u8) -> Vec<PathBuf> {
        let text = self.read(file).unwrap_or_default();
        let here = file.parent().unwrap_or(Path::new("/"));
        let lines = text.lines().map(|line| line.split('#').next().unwrap_or_default().trim());
        lines
            .filter(|line| !line.is_empty())
            .flat_map(|line| match (line.strip_prefix("include "), includes.checked_sub(1)) {
                (None, _) => vec![PathBuf::from(line)],
                (Some(_), None) => Vec::new(),
                (Some(pattern), Some(left)) => {
                    let files = self.files_matching(&here.join(pattern.trim()));
                    files.iter().flat_map(|file| self.linker_config(file, left)).collect()
                }
            })
            .collect()
    }

    /// The files a pattern names, sorted. A `*` in the file name stands for
    /// any part of it, which is all the linker's configuration ever uses.
    fn files_matching(&self, pattern: &Path) -> Vec<PathBuf> {
        let name = pattern.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        let (Some(dir), Some((start, end))) = (pattern.parent(), name.split_once('*')) else {
            return vec![pattern.to_owned()];
        };
        let fits = |name: &String| name.strip_prefix(start).is_some_and(|rest| rest.ends_with(end));
        self.list(dir).iter().filter(|name| fits(name)).map(|name| dir.join(name)).collect()
    }

    /// The libraries `library` needs in order to load that the dynamic linker
    /// would not find, by soname. Empty when it has all it needs, and when it
    /// is not something [`elf::needs`] can read: that is not judged.
    pub fn missing_needs(&self, library: &Path) -> Vec<String> {
        let opened = std::fs::File::open(self.resolve(library)).ok();
        let Some(needs) = opened.and_then(|mut file| elf::needs(&mut file)) else { return Vec::new() };

        // `$ORIGIN` is the directory the library itself is in.
        let origin = library.parent().unwrap_or(Path::new("/")).to_string_lossy();
        let its_own =
            needs.search.iter().map(|dir| dir.replace("${ORIGIN}", &origin).replace("$ORIGIN", &origin));
        let dirs: Vec<PathBuf> =
            its_own.map(PathBuf::from).chain(self.linker_dirs()).chain(self.library_dirs()).collect();

        let found = |soname: &String| dirs.iter().any(|dir| self.is_file(dir.join(soname)));
        needs.libraries.into_iter().filter(|soname| !found(soname)).collect()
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
            return std::fs::read(sidecar(path, name)).ok();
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

/// Where a captured tree keeps an extended attribute of `path`.
fn sidecar(path: PathBuf, name: &str) -> PathBuf {
    let mut sidecar = path.into_os_string();
    sidecar.push(format!(".xattr.{name}"));
    sidecar.into()
}

/// A missing file is what a removal wants, not a failure.
fn ignore_missing(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// The write half. The doctor never calls these; only `fix` does, and on the
/// live machine only from the process that was given administrator rights.
impl Host {
    /// File contents exactly as stored; `None` if unreadable.
    pub fn read_raw(&self, logical: impl AsRef<Path>) -> Option<String> {
        std::fs::read_to_string(self.resolve(logical)).ok()
    }

    /// Whether the file's owner may write to it, going by its permission bits.
    pub fn is_owner_writable(&self, logical: impl AsRef<Path>) -> bool {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(self.resolve(logical)).is_ok_and(|meta| meta.permissions().mode() & 0o200 != 0)
    }

    /// Whether the file and the directory holding it belong to the user this
    /// process runs as, and nobody else may write to either.
    pub fn is_private(&self, logical: impl AsRef<Path>) -> bool {
        use std::os::unix::fs::MetadataExt;
        let me = rustix::process::geteuid().as_raw();
        let mine_alone = |path: &Path| {
            std::fs::metadata(path).is_ok_and(|meta| meta.uid() == me && meta.mode() & 0o022 == 0)
        };
        let path = self.resolve(logical);
        mine_alone(&path) && path.parent().is_some_and(mine_alone)
    }

    /// Creates or replaces a configuration file (mode 644), creating its
    /// directory if needed. The new contents appear in one step.
    pub fn write_file(&self, logical: impl AsRef<Path>, contents: &str) -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let path = self.resolve(logical);
        let mut staging = path.clone().into_os_string();
        staging.push(".vinux-new");
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&staging, contents)?;
        std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o644))?;
        std::fs::rename(&staging, &path)
    }

    /// Like [`Host::write_file`], for a file nobody else may tamper with: its
    /// directory ends up writable by the owner only (mode 755), whatever the
    /// umask says.
    pub fn write_private_file(&self, logical: impl AsRef<Path>, contents: &str) -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        if let Some(parent) = self.resolve(&logical).parent() {
            std::fs::create_dir_all(parent)?;
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o755))?;
        }
        self.write_file(logical, contents)
    }

    /// Creates or replaces a symlink that points at `target`, which is written
    /// into it as given, creating its directory if needed.
    pub fn write_link(&self, logical: impl AsRef<Path>, target: impl AsRef<Path>) -> io::Result<()> {
        let path = self.resolve(logical);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        ignore_missing(std::fs::remove_file(&path))?;
        std::os::unix::fs::symlink(target, path)
    }

    pub fn remove_file(&self, logical: impl AsRef<Path>) -> io::Result<()> {
        ignore_missing(std::fs::remove_file(self.resolve(logical)))
    }

    /// Writes a value into an existing kernel attribute, such as a file under
    /// `/sys`. Never creates the file.
    pub fn write_value(&self, logical: impl AsRef<Path>, value: &str) -> io::Result<()> {
        use std::io::Write;
        let mut attribute =
            std::fs::OpenOptions::new().write(true).truncate(true).open(self.resolve(logical))?;
        attribute.write_all(value.as_bytes())
    }

    pub fn set_xattr(&self, logical: impl AsRef<Path>, name: &str, value: &[u8]) -> io::Result<()> {
        let path = self.resolve(logical);
        if self.is_captured() {
            return std::fs::write(sidecar(path, name), value);
        }
        Ok(rustix::fs::setxattr(path, name, value, rustix::fs::XattrFlags::empty())?)
    }

    pub fn remove_xattr(&self, logical: impl AsRef<Path>, name: &str) -> io::Result<()> {
        let path = self.resolve(logical);
        if self.is_captured() {
            return ignore_missing(std::fs::remove_file(sidecar(path, name)));
        }
        match rustix::fs::removexattr(path, name) {
            Err(rustix::io::Errno::NODATA) => Ok(()),
            other => Ok(other?),
        }
    }

    /// Runs `program` (a path on this host) with `args`, without input, and
    /// returns what it wrote. In a captured tree the program is the tree's
    /// own, so a test can put a stand-in there.
    pub fn output(&self, program: impl AsRef<Path>, args: &[&str]) -> io::Result<std::process::Output> {
        std::process::Command::new(self.resolve(program))
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
    }

    /// Runs a command to completion. A captured tree has no system to run
    /// commands against, so there it does nothing.
    pub fn run(&self, program: &str, args: &[String]) -> io::Result<()> {
        if self.is_captured() {
            return Ok(());
        }
        let status = std::process::Command::new(program).args(args).status()?;
        if status.success() {
            return Ok(());
        }
        Err(io::Error::other(format!("`{program}` failed: {status}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{SharedLibrary, Tree, shared_library};
    use std::fs;

    fn host(root: &Path, env: &[(&str, &str)]) -> Host {
        Host::at(root, env.iter().map(|(k, v)| (k.to_string(), v.to_string())))
    }

    #[test]
    fn processes_are_found_by_name_among_everything_in_proc() {
        let dir = tempfile::tempdir().unwrap();
        for (entry, comm) in
            [("77", "bash\n"), ("4242", "monado-service\n"), ("9000", "monado-service\n"), ("self", "x")]
        {
            fs::create_dir_all(dir.path().join("proc").join(entry)).unwrap();
            fs::write(dir.path().join("proc").join(entry).join("comm"), comm).unwrap();
        }
        fs::write(dir.path().join("proc/uptime"), "1.0").unwrap();
        let machine = host(dir.path(), &[]);

        let mut found = machine.processes_named("monado-service");
        found.sort_unstable();

        assert_eq!(found, [4242, 9000]);
        assert_eq!(machine.processes_named("envision"), Vec::<u32>::new());
    }

    #[test]
    fn links_are_written_as_given_and_read_back_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let machine = host(dir.path(), &[]);

        machine.write_link("/etc/a/link.json", "../target.json").unwrap();
        machine.write_link("/etc/a/link.json", "/abs/target.json").unwrap();

        assert_eq!(machine.link_target("/etc/a/link.json"), Some(PathBuf::from("/abs/target.json")));
        assert_eq!(machine.link_target("/etc/a/missing"), None);
    }

    #[test]
    fn a_variable_can_be_left_out_of_a_copy_of_the_host() {
        let original = host(Path::new("/"), &[("HOME", "/home/vr"), ("XR_RUNTIME_JSON", "/x.json")]);

        let copy = original.without_env("XR_RUNTIME_JSON");

        assert_eq!(copy.env("XR_RUNTIME_JSON"), None);
        assert_eq!(copy.env("HOME"), Some("/home/vr"));
        assert_eq!(original.env("XR_RUNTIME_JSON"), Some("/x.json"), "the original is untouched");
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

    /// A library in a tree, with the other files the test needs around it.
    fn library_in(tree: &Tree, path: &str, library: &SharedLibrary<'_>) {
        tree.bytes(path, &shared_library(library));
    }

    #[test]
    fn the_linker_also_searches_what_the_environment_and_its_configuration_name() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        tree.file(
            "/etc/ld.so.conf",
            "# Dynamic linker/loader configuration.\n\ninclude /etc/ld.so.conf.d/*.conf\n  /opt/plain/lib  # said why\ninclude local.conf\ninclude /etc/nothing/*.conf\ninclude more/lib*.conf\n",
        )
        .file("/etc/more/lib32.conf", "/opt/lib32\n")
        .file("/etc/more/other.conf", "/opt/not/asked/for\n")
        .file("/etc/more/lib", "/opt/not/a/conf/at/all\n")
        .file("/etc/ld.so.conf.d/rocm.conf", "/opt/rocm/lib\n/opt/rocm/lib64\n")
        .file("/etc/ld.so.conf.d/intel.conf", "/opt/intel/lib\n")
        .file("/etc/ld.so.conf.d/notes.txt", "/opt/not/a/conf\n")
        .file("/etc/ld.so.conf.d/old.conf.bak", "/opt/not/a/conf/either\n")
        .file("/etc/local.conf", "/opt/local/lib\n");

        let asked = tree.host(&[("LD_LIBRARY_PATH", "/home/vr/lib::/srv/lib")]);
        let configured: Vec<PathBuf> = [
            "/opt/intel/lib",
            "/opt/rocm/lib",
            "/opt/rocm/lib64",
            "/opt/plain/lib",
            "/opt/local/lib",
            "/opt/lib32",
        ]
        .map(PathBuf::from)
        .into();

        assert_eq!(tree.host(&[]).linker_dirs(), configured);
        assert_eq!(
            asked.linker_dirs(),
            [vec!["/home/vr/lib".into(), "/srv/lib".into()], configured].concat()
        );
    }

    #[test]
    fn a_machine_without_linker_configuration_adds_no_directories() {
        let dir = tempfile::tempdir().unwrap();

        assert_eq!(host(dir.path(), &[]).linker_dirs(), Vec::<PathBuf>::new());
    }

    #[test]
    fn linker_configuration_that_includes_itself_is_read_to_an_end() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        tree.file("/etc/ld.so.conf", "/opt/once/lib\ninclude /etc/ld.so.conf\n");

        let dirs = tree.host(&[]).linker_dirs();

        assert!(dirs.contains(&PathBuf::from("/opt/once/lib")));
        assert!(dirs.len() <= 8, "{dirs:?}");
    }

    #[test]
    fn a_library_is_missing_what_the_linker_would_not_find() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        let needs = [
            "libdefault.so.1",
            "libgone.so.500",
            "libconfigured.so.2",
            "libasked.so.3",
            "libprivate.so.4",
            "libbraced.so.5",
            "libold.so.6",
            "libenvision.so.7",
            "libalso_gone.so.1",
        ];
        let library = SharedLibrary {
            needs: &needs,
            runpath: Some("$ORIGIN/../private:${ORIGIN}/braced"),
            rpath: Some("/opt/old/lib"),
        };
        library_in(&tree, "/usr/lib/vr/libthing.so.2", &library);
        tree.file("/usr/lib/libdefault.so.1", "")
            .file("/etc/ld.so.conf", "/opt/rocm/lib\n")
            .file("/opt/rocm/lib/libconfigured.so.2", "")
            .file("/srv/lib/libasked.so.3", "")
            .file("/usr/lib/private/libprivate.so.4", "")
            .file("/usr/lib/vr/braced/libbraced.so.5", "")
            .file("/opt/old/lib/libold.so.6", "")
            .file("/home/vr/.local/share/envision/prefixes/wmr/lib/libenvision.so.7", "")
            // Neither another version nor a directory of that name is the library.
            .file("/usr/lib/libgone.so.501", "")
            .file("/usr/lib/libalso_gone.so.1/README", "")
            // Nor is one in a directory nothing said to search.
            .file("/opt/elsewhere/lib/libgone.so.500", "");
        let host = tree.host(&[("HOME", "/home/vr"), ("LD_LIBRARY_PATH", "/srv/lib")]);

        let missing = host.missing_needs(Path::new("/usr/lib/vr/libthing.so.2"));

        assert_eq!(missing, ["libgone.so.500", "libalso_gone.so.1"]);
    }

    #[test]
    fn a_library_that_has_all_it_needs_is_missing_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        library_in(
            &tree,
            "/usr/lib/libthing.so",
            &SharedLibrary { needs: &["libc.so.6"], ..Default::default() },
        );
        library_in(&tree, "/usr/lib/libalone.so", &SharedLibrary::default());
        // A link to the library is the library.
        tree.file("/usr/lib/libc-2.44.so", "").symlink("/usr/lib/libc.so.6", "libc-2.44.so");
        let host = tree.host(&[]);

        assert_eq!(host.missing_needs(Path::new("/usr/lib/libthing.so")), Vec::<String>::new());
        assert_eq!(host.missing_needs(Path::new("/usr/lib/libalone.so")), Vec::<String>::new());
    }

    #[test]
    fn what_cannot_be_read_as_a_library_is_not_judged() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        tree.file("/usr/lib/libempty.so", "").file("/usr/lib/libscript.so", "INPUT(-lthing)\n");
        let host = tree.host(&[]);

        for library in
            ["/usr/lib/libempty.so", "/usr/lib/libscript.so", "/usr/lib/libnot_there.so", "/usr/lib"]
        {
            assert_eq!(host.missing_needs(Path::new(library)), Vec::<String>::new(), "{library}");
        }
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
    fn write_file_creates_parents_and_replaces_contents_exactly() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let host = host(dir.path(), &[]);

        host.write_file("/etc/udev/rules.d/70-vinux.rules", "first\n").unwrap();
        host.write_file("/etc/udev/rules.d/70-vinux.rules", "second\n").unwrap();

        assert_eq!(host.read_raw("/etc/udev/rules.d/70-vinux.rules").as_deref(), Some("second\n"));
        assert_eq!(host.list("/etc/udev/rules.d"), ["70-vinux.rules"], "no temporary file is left behind");
        let mode =
            fs::metadata(dir.path().join("etc/udev/rules.d/70-vinux.rules")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o644);
    }

    #[test]
    fn remove_file_is_fine_with_a_file_that_is_already_gone() {
        let dir = tempfile::tempdir().unwrap();
        let host = host(dir.path(), &[]);
        host.write_file("/etc/vinux.conf", "x").unwrap();

        host.remove_file("/etc/vinux.conf").unwrap();
        host.remove_file("/etc/vinux.conf").unwrap();

        assert_eq!(host.read_raw("/etc/vinux.conf"), None);
    }

    #[test]
    fn write_value_sets_an_existing_attribute_and_never_creates_one() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("sys/module/usbcore/parameters")).unwrap();
        fs::write(dir.path().join("sys/module/usbcore/parameters/autosuspend"), "2000\n").unwrap();
        let host = host(dir.path(), &[]);

        host.write_value("/sys/module/usbcore/parameters/autosuspend", "-1").unwrap();

        assert_eq!(host.read("/sys/module/usbcore/parameters/autosuspend").as_deref(), Some("-1"));
        assert!(host.write_value("/sys/module/usbcore/parameters/missing", "1").is_err());
        assert!(!host.is_file("/sys/module/usbcore/parameters/missing"));
    }

    #[test]
    fn extended_attributes_can_be_set_and_removed_in_a_captured_tree() {
        let dir = tempfile::tempdir().unwrap();
        let host = host(dir.path(), &[]);
        host.write_file("/usr/bin/monado-service", "").unwrap();

        host.set_xattr("/usr/bin/monado-service", "security.capability", &[1, 2]).unwrap();
        assert_eq!(host.xattr("/usr/bin/monado-service", "security.capability"), Some(vec![1, 2]));

        host.remove_xattr("/usr/bin/monado-service", "security.capability").unwrap();
        host.remove_xattr("/usr/bin/monado-service", "security.capability").unwrap();
        assert_eq!(host.xattr("/usr/bin/monado-service", "security.capability"), None);
    }

    #[test]
    fn commands_run_on_the_live_machine_only() {
        let dir = tempfile::tempdir().unwrap();
        let captured = host(dir.path(), &[]);
        let live = Host::at("/", [("PATH".to_owned(), "/usr/bin:/bin".to_owned())]);

        assert!(captured.run("false", &[]).is_ok(), "a captured tree has nothing to run commands against");
        assert!(live.run("true", &[]).is_ok());
        assert_eq!(live.run("false", &[]).unwrap_err().to_string(), "`false` failed: exit status: 1");
        assert!(live.run("vinux-no-such-command", &[]).is_err());
    }

    #[test]
    fn owner_writable_reads_the_permission_bits() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let host = host(dir.path(), &[]);
        host.write_file("/sys/rw", "").unwrap();
        host.write_file("/sys/ro", "").unwrap();
        fs::set_permissions(dir.path().join("sys/ro"), fs::Permissions::from_mode(0o444)).unwrap();

        assert!(host.is_owner_writable("/sys/rw"));
        assert!(!host.is_owner_writable("/sys/ro"));
        assert!(!host.is_owner_writable("/sys/missing"));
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
