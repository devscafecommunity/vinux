//! Finding the runtime to watch.

use std::path::PathBuf;

use crate::{Host, system};

/// Where distro packages install runtime manifests.
const MANIFEST_DIRS: &[&str] = &["/usr/share/openxr/1", "/usr/local/share/openxr/1"];

/// Manifests of runtimes that can be watched from outside, in order of
/// preference. They are tried when no runtime is selected: launchers such as
/// Envision only select one while a session runs.
const WATCHABLE: &[&str] = &["openxr_monado.json", "openxr_wivrn.json"];

/// Variables that stop the OpenXR loader and Monado's client library from
/// logging to stderr. Without them a runtime that is not there yet costs
/// several lines of errors on every attempt to reach it.
const QUIET: &[(&str, &str)] = &[("OXR_NO_PRINTING", "1"), ("XR_LOADER_DEBUG", "none")];

/// Environment variable the OpenXR loader reads the runtime's manifest from.
pub const RUNTIME_ENV: &str = "XR_RUNTIME_JSON";

/// Environment variable in which `vinux live` notes the manifest it chose
/// itself, to tell its own choice from one the user made.
pub const CHOSEN_ENV: &str = "VINUX_LIVE_RUNTIME";

/// Whether the OpenXR loader, as this process's environment stands, would
/// load the runtime that should be watched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// It would. Connect.
    Ready,
    /// It would not. Start again with [`RUNTIME_ENV`] and [`CHOSEN_ENV`]
    /// both set to this manifest.
    Restart(PathBuf),
}

/// Decides which runtime to watch. A runtime the user chose through
/// [`RUNTIME_ENV`] is final; otherwise the choice follows whatever gets
/// selected or installed, also after vinux made a choice of its own.
pub fn choose(host: &Host) -> Choice {
    let loading = host.env(RUNTIME_ENV).map(PathBuf::from);
    let own_choice = host.env(CHOSEN_ENV).map(PathBuf::from);
    let chosen_by_user = loading.is_some() && loading != own_choice;
    if chosen_by_user {
        return Choice::Ready;
    }
    match manifest(&host.without_env(RUNTIME_ENV)) {
        Some(wanted) if Some(&wanted) != loading.as_ref() => Choice::Restart(wanted),
        _ => Choice::Ready,
    }
}

/// What the environment lacks before the OpenXR loader can be used: the
/// runtime to load, when vinux has to choose it, and, when `quiet`, the
/// variables that keep the client library from logging. Empty when the process can go ahead as it is.
///
/// The loader and the runtime read the environment directly, so it can only
/// be completed by starting the process again.
pub fn missing_environment(host: &Host, quiet: bool) -> Vec<(String, String)> {
    let runtime = match choose(host) {
        Choice::Restart(manifest) => {
            let manifest = manifest.to_string_lossy().into_owned();
            vec![(RUNTIME_ENV.to_owned(), manifest.clone()), (CHOSEN_ENV.to_owned(), manifest)]
        }
        Choice::Ready => Vec::new(),
    };
    let unset = QUIET.iter().filter(|(key, _)| quiet && host.env(key).is_none());
    runtime.into_iter().chain(unset.map(|(key, value)| (key.to_string(), value.to_string()))).collect()
}

/// The manifest of the runtime `vinux live` should connect to: the selected
/// one, or else an installed one that can be watched.
pub fn manifest(host: &Host) -> Option<PathBuf> {
    let installed =
        WATCHABLE.iter().flat_map(|name| MANIFEST_DIRS.iter().map(move |dir| PathBuf::from(dir).join(name)));
    system::selected_openxr_manifest(host).or_else(|| installed.into_iter().find(|path| host.is_file(path)))
}

/// The manifest's declared `MND_libmonado_path`, for the few runtimes
/// (Monado) that ship a management library next to their OpenXR one.
#[derive(serde::Deserialize)]
struct LibmonadoManifest {
    runtime: LibmonadoEntry,
}

#[derive(serde::Deserialize, Default)]
struct LibmonadoEntry {
    #[serde(rename = "MND_libmonado_path")]
    libmonado_path: Option<PathBuf>,
}

/// Where to load libmonado from, to recenter the runtime's local spaces: next
/// to the manifest `vinux live` would watch, read the same way as the
/// OpenXR loader reads `library_path`. A bare file name, or no manifest at
/// all, is left for the dynamic linker's own search path.
pub fn libmonado(host: &Host) -> PathBuf {
    const FALLBACK: &str = "libmonado.so";
    let found = || -> Option<PathBuf> {
        let manifest_path = manifest(host)?;
        let text = host.read(&manifest_path)?;
        let parsed: LibmonadoManifest = serde_json::from_str(&text).ok()?;
        let library = parsed.runtime.libmonado_path?;
        if library.components().count() == 1 {
            return Some(library);
        }
        let real_manifest = host.canonical(&manifest_path)?;
        Some(real_manifest.with_file_name("").join(library))
    };
    found().unwrap_or_else(|| FALLBACK.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{ENV, Tree};

    const MONADO: &str = "/usr/share/openxr/1/openxr_monado.json";

    fn tree() -> (tempfile::TempDir, Tree) {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        (dir, tree)
    }

    #[test]
    fn the_selected_runtime_is_the_one_to_watch() {
        let (_dir, tree) = tree();
        tree.file(MONADO, "{}").file("/home/vr/.config/openxr/1/active_runtime.json", "{}");

        assert_eq!(manifest(&tree.host(ENV)), Some("/home/vr/.config/openxr/1/active_runtime.json".into()));
    }

    #[test]
    fn the_environment_override_comes_first() {
        let (_dir, tree) = tree();
        tree.file(MONADO, "{}").file("/opt/xr/custom.json", "{}");
        let env = [ENV, &[("XR_RUNTIME_JSON", "/opt/xr/custom.json")]].concat();

        assert_eq!(manifest(&tree.host(&env)), Some("/opt/xr/custom.json".into()));
    }

    #[test]
    fn without_a_selection_an_installed_watchable_runtime_is_used() {
        let (_dir, tree) = tree();
        tree.file("/usr/share/openxr/1/openxr_wivrn.json", "{}")
            .file("/usr/local/share/openxr/1/openxr_monado.json", "{}")
            .file("/usr/share/openxr/1/steamxr_linux64.json", "{}");

        // Monado is preferred over WiVRn, wherever each is installed.
        assert_eq!(manifest(&tree.host(ENV)), Some("/usr/local/share/openxr/1/openxr_monado.json".into()));
    }

    #[test]
    fn a_runtime_the_user_chose_is_loaded_as_is() {
        let (_dir, tree) = tree();
        tree.file(MONADO, "{}");
        let chosen = [ENV, &[(RUNTIME_ENV, "/opt/xr/custom.json")]].concat();

        assert_eq!(choose(&tree.host(&chosen)), Choice::Ready, "even when that file does not exist");
    }

    #[test]
    fn without_a_choice_vinux_restarts_with_the_runtime_it_found() {
        let (_dir, tree) = tree();
        tree.file(MONADO, "{}");

        assert_eq!(choose(&tree.host(ENV)), Choice::Restart(MONADO.into()));
    }

    #[test]
    fn its_own_choice_stands_while_nothing_else_gets_selected() {
        let (_dir, tree) = tree();
        tree.file(MONADO, "{}");
        let restarted = [ENV, &[(RUNTIME_ENV, MONADO), (CHOSEN_ENV, MONADO)]].concat();

        assert_eq!(choose(&tree.host(&restarted)), Choice::Ready);
    }

    #[test]
    fn its_own_choice_gives_way_when_a_launcher_selects_a_runtime() {
        let (_dir, tree) = tree();
        let selected = "/home/vr/.config/openxr/1/active_runtime.json";
        tree.file(MONADO, "{}").file(selected, "{}");
        let restarted = [ENV, &[(RUNTIME_ENV, MONADO), (CHOSEN_ENV, MONADO)]].concat();

        assert_eq!(choose(&tree.host(&restarted)), Choice::Restart(selected.into()));
    }

    #[test]
    fn with_nothing_to_find_the_loader_is_left_to_say_so() {
        let (_dir, tree) = tree();

        assert_eq!(choose(&tree.host(ENV)), Choice::Ready);
    }

    fn pairs(environment: &[(String, String)]) -> Vec<(&str, &str)> {
        environment.iter().map(|(key, value)| (key.as_str(), value.as_str())).collect()
    }

    #[test]
    fn a_first_start_lacks_the_runtime_and_the_quiet() {
        let (_dir, tree) = tree();
        tree.file(MONADO, "{}");

        let missing = missing_environment(&tree.host(ENV), true);

        assert_eq!(
            pairs(&missing),
            [
                (RUNTIME_ENV, MONADO),
                (CHOSEN_ENV, MONADO),
                ("OXR_NO_PRINTING", "1"),
                ("XR_LOADER_DEBUG", "none")
            ]
        );
    }

    #[test]
    fn after_the_restart_nothing_is_missing() {
        let (_dir, tree) = tree();
        tree.file(MONADO, "{}");
        let first = missing_environment(&tree.host(ENV), true);
        let restarted = [ENV, &pairs(&first)].concat();

        assert_eq!(missing_environment(&tree.host(&restarted), true), []);
    }

    #[test]
    fn what_the_user_set_is_left_alone() {
        let (_dir, tree) = tree();
        tree.file(MONADO, "{}");
        let users = [ENV, &[(RUNTIME_ENV, "/opt/xr/custom.json"), ("OXR_NO_PRINTING", "0")]].concat();

        let missing = missing_environment(&tree.host(&users), true);

        assert_eq!(pairs(&missing), [("XR_LOADER_DEBUG", "none")]);
    }

    #[test]
    fn a_verbose_run_only_needs_its_runtime() {
        let (_dir, tree) = tree();
        tree.file(MONADO, "{}");

        let missing = missing_environment(&tree.host(ENV), false);

        assert_eq!(pairs(&missing), [(RUNTIME_ENV, MONADO), (CHOSEN_ENV, MONADO)]);
    }

    #[test]
    fn a_runtime_that_cannot_be_watched_is_not_picked_by_itself() {
        let (_dir, tree) = tree();
        tree.file("/usr/share/openxr/1/steamxr_linux64.json", "{}");

        assert_eq!(manifest(&tree.host(ENV)), None);
    }

    #[test]
    fn libmonado_is_read_next_to_the_manifest_the_same_way_as_the_openxr_loader() {
        let (_dir, tree) = tree();
        tree.file(MONADO, r#"{"runtime": {"MND_libmonado_path": "../../../lib/libmonado.so"}}"#)
            .file("/usr/lib/libmonado.so", "");

        assert_eq!(
            libmonado(&tree.host(ENV)),
            PathBuf::from("/usr/share/openxr/1/../../../lib/libmonado.so")
        );
    }

    #[test]
    fn a_bare_libmonado_name_is_left_for_the_dynamic_linker() {
        let (_dir, tree) = tree();
        tree.file(MONADO, r#"{"runtime": {"MND_libmonado_path": "libmonado.so"}}"#);

        assert_eq!(libmonado(&tree.host(ENV)), PathBuf::from("libmonado.so"));
    }

    #[test]
    fn without_a_declared_libmonado_the_dynamic_linker_is_left_to_find_it() {
        let (_dir, tree) = tree();
        tree.file(MONADO, "{}");

        assert_eq!(libmonado(&tree.host(ENV)), PathBuf::from("libmonado.so"));
    }

    #[test]
    fn with_no_runtime_at_all_libmonado_falls_back_the_same_way() {
        let (_dir, tree) = tree();

        assert_eq!(libmonado(&tree.host(ENV)), PathBuf::from("libmonado.so"));
    }
}
