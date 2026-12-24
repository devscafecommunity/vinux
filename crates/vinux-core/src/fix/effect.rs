//! The primitive changes every action is made of.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Host;

/// One primitive change to the machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "effect", rename_all = "kebab-case")]
pub enum Effect {
    /// Create or replace a configuration file.
    WriteFile {
        path: PathBuf,
        contents: String,
    },
    RemoveFile {
        path: PathBuf,
    },
    /// Write a value into an existing kernel attribute under `/sys`.
    WriteValue {
        path: PathBuf,
        value: String,
    },
    SetXattr {
        path: PathBuf,
        name: String,
        value: Vec<u8>,
    },
    RemoveXattr {
        path: PathBuf,
        name: String,
    },
    /// Run a command so the system picks up what was written.
    Run {
        program: String,
        args: Vec<String>,
    },
}

/// What performing a list of effects left behind.
#[derive(Debug, Default)]
pub(crate) struct Executed {
    /// What undoes each change that was made, in the order they were made.
    inverses: Vec<Effect>,
    /// The commands that ran.
    commands: Vec<Effect>,
    /// Why execution stopped early, if it did.
    pub error: Option<String>,
}

impl Effect {
    /// A few words for error messages.
    pub fn describe(&self) -> String {
        match self {
            Self::WriteFile { path, .. } => format!("write {}", path.display()),
            Self::RemoveFile { path } => format!("remove {}", path.display()),
            Self::WriteValue { path, value } => format!("write {value} to {}", path.display()),
            Self::SetXattr { path, name, .. } => format!("set {name} on {}", path.display()),
            Self::RemoveXattr { path, name } => format!("remove {name} from {}", path.display()),
            Self::Run { program, args } => format!("run {program} {}", args.join(" ")),
        }
    }

    /// Whether the machine is already in the state this effect produces.
    /// Commands leave no state behind, so they are always in place.
    pub(crate) fn is_in_place(&self, host: &Host) -> bool {
        match self {
            Self::WriteFile { path, contents } => host.read_raw(path).as_deref() == Some(contents),
            Self::RemoveFile { path } => host.read_raw(path).is_none(),
            Self::WriteValue { path, value } => host.read(path).as_deref() == Some(value),
            Self::SetXattr { path, name, value } => host.xattr(path, name).as_deref() == Some(value),
            Self::RemoveXattr { path, name } => host.xattr(path, name).is_none(),
            Self::Run { .. } => true,
        }
    }

    /// Makes the change. Returns the effect that undoes it, or `None` when the
    /// machine was already in the wanted state and nothing was touched.
    pub(crate) fn perform(&self, host: &Host) -> io::Result<Option<Effect>> {
        match self {
            Self::WriteFile { path, contents } => write_file(host, path, contents),
            Self::RemoveFile { path } => remove_file(host, path),
            Self::WriteValue { path, value } => write_value(host, path, value),
            Self::SetXattr { path, name, value } => set_xattr(host, path, name, value),
            Self::RemoveXattr { path, name } => remove_xattr(host, path, name),
            Self::Run { program, args } => host.run(program, args).map(|()| None),
        }
    }
}

fn write_file(host: &Host, path: &Path, contents: &str) -> io::Result<Option<Effect>> {
    let previous = host.read_raw(path);
    if previous.as_deref() == Some(contents) {
        return Ok(None);
    }
    host.write_file(path, contents)?;
    let path = path.to_owned();
    Ok(Some(match previous {
        Some(contents) => Effect::WriteFile { path, contents },
        None => Effect::RemoveFile { path },
    }))
}

fn remove_file(host: &Host, path: &Path) -> io::Result<Option<Effect>> {
    let Some(contents) = host.read_raw(path) else { return Ok(None) };
    host.remove_file(path)?;
    Ok(Some(Effect::WriteFile { path: path.to_owned(), contents }))
}

fn write_value(host: &Host, path: &Path, value: &str) -> io::Result<Option<Effect>> {
    let previous = host.read(path);
    if previous.as_deref() == Some(value) {
        return Ok(None);
    }
    host.write_value(path, value)?;
    Ok(previous.map(|value| Effect::WriteValue { path: path.to_owned(), value }))
}

fn set_xattr(host: &Host, path: &Path, name: &str, value: &[u8]) -> io::Result<Option<Effect>> {
    let previous = host.xattr(path, name);
    if previous.as_deref() == Some(value) {
        return Ok(None);
    }
    host.set_xattr(path, name, value)?;
    let (path, name) = (path.to_owned(), name.to_owned());
    Ok(Some(match previous {
        Some(value) => Effect::SetXattr { path, name, value },
        None => Effect::RemoveXattr { path, name },
    }))
}

fn remove_xattr(host: &Host, path: &Path, name: &str) -> io::Result<Option<Effect>> {
    let Some(value) = host.xattr(path, name) else { return Ok(None) };
    host.remove_xattr(path, name)?;
    Ok(Some(Effect::SetXattr { path: path.to_owned(), name: name.to_owned(), value }))
}

impl Executed {
    /// Performs one effect. Commands exist to make the system notice a change,
    /// so they are skipped while nothing has changed.
    fn step(&mut self, host: &Host, effect: &Effect) -> io::Result<()> {
        match effect {
            Effect::Run { .. } if self.inverses.is_empty() => Ok(()),
            Effect::Run { .. } => {
                effect.perform(host)?;
                self.commands.push(effect.clone());
                Ok(())
            }
            change => {
                self.inverses.extend(change.perform(host)?);
                Ok(())
            }
        }
    }

    pub fn changed(&self) -> bool {
        !self.inverses.is_empty()
    }

    /// The effects that put the machine back: every change undone, latest
    /// first, then the same commands so the system notices again.
    pub fn undo(self) -> Vec<Effect> {
        self.inverses.into_iter().rev().chain(self.commands).collect()
    }
}

/// Performs effects in order, stopping at the first that fails.
pub(crate) fn execute(host: &Host, effects: &[Effect]) -> Executed {
    let mut executed = Executed::default();
    for effect in effects {
        if let Err(error) = executed.step(host, effect) {
            executed.error = Some(format!("could not {}: {error}", effect.describe()));
            break;
        }
    }
    executed
}

/// Performs every effect of an undo list, commands included.
pub(crate) fn perform_all(host: &Host, effects: &[Effect]) -> Result<(), String> {
    effects.iter().try_for_each(|effect| {
        effect.perform(host).map(|_| ()).map_err(|error| format!("could not {}: {error}", effect.describe()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::Tree;

    fn tree() -> (tempfile::TempDir, Tree) {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        (dir, tree)
    }

    fn write(path: &str, contents: &str) -> Effect {
        Effect::WriteFile { path: path.into(), contents: contents.into() }
    }

    fn run(program: &str) -> Effect {
        Effect::Run { program: program.into(), args: vec!["--now".into()] }
    }

    #[test]
    fn writing_a_new_file_is_undone_by_removing_it() {
        let (_dir, tree) = tree();
        let host = tree.host(&[]);

        let inverse = write("/etc/a.conf", "new\n").perform(&host).unwrap();

        assert_eq!(inverse, Some(Effect::RemoveFile { path: "/etc/a.conf".into() }));
    }

    #[test]
    fn replacing_a_file_is_undone_by_writing_the_old_contents() {
        let (_dir, tree) = tree();
        tree.file("/etc/a.conf", "old\n");
        let host = tree.host(&[]);

        let inverse = write("/etc/a.conf", "new\n").perform(&host).unwrap();

        assert_eq!(inverse, Some(write("/etc/a.conf", "old\n")));
        assert_eq!(host.read_raw("/etc/a.conf").as_deref(), Some("new\n"));
    }

    #[test]
    fn effects_that_change_nothing_have_no_inverse() {
        let (_dir, tree) = tree();
        tree.file("/etc/a.conf", "same\n").file("/sys/p", "1\n").xattr("/etc/a.conf", "user.x", &[7]);
        let host = tree.host(&[]);
        let no_ops = [
            write("/etc/a.conf", "same\n"),
            Effect::RemoveFile { path: "/etc/gone.conf".into() },
            Effect::WriteValue { path: "/sys/p".into(), value: "1".into() },
            Effect::SetXattr { path: "/etc/a.conf".into(), name: "user.x".into(), value: vec![7] },
            Effect::RemoveXattr { path: "/etc/a.conf".into(), name: "user.y".into() },
        ];

        for effect in no_ops {
            assert_eq!(effect.perform(&host).unwrap(), None, "{}", effect.describe());
        }
    }

    #[test]
    fn an_effect_is_in_place_once_the_machine_matches_it() {
        let (_dir, tree) = tree();
        tree.file("/etc/a.conf", "same\n").file("/sys/p", "1\n").xattr("/etc/a.conf", "user.x", &[7]);
        let host = tree.host(&[]);
        let xattr = |value: u8| Effect::SetXattr {
            path: "/etc/a.conf".into(),
            name: "user.x".into(),
            value: vec![value],
        };
        let value = |value: &str| Effect::WriteValue { path: "/sys/p".into(), value: value.into() };

        let in_place = [write("/etc/a.conf", "same\n"), value("1"), xattr(7), run("udevadm")];
        let pending = [write("/etc/a.conf", "other\n"), write("/etc/new.conf", "x"), value("2"), xattr(8)];

        assert!(in_place.iter().all(|effect| effect.is_in_place(&host)));
        assert!(pending.iter().all(|effect| !effect.is_in_place(&host)));
    }

    #[test]
    fn every_change_round_trips_through_its_inverse() {
        let (_dir, tree) = tree();
        tree.file("/etc/a.conf", "old\n").file("/sys/p", "2\n").xattr("/etc/a.conf", "user.x", &[1]);
        let host = tree.host(&[]);
        let changes = [
            write("/etc/a.conf", "new\n"),
            write("/etc/b.conf", "created\n"),
            Effect::WriteValue { path: "/sys/p".into(), value: "-1".into() },
            Effect::SetXattr { path: "/etc/a.conf".into(), name: "user.x".into(), value: vec![9] },
            Effect::SetXattr { path: "/etc/a.conf".into(), name: "user.new".into(), value: vec![3] },
        ];

        let executed = execute(&host, &changes);
        assert_eq!(executed.error, None);
        perform_all(&host, &executed.undo()).unwrap();

        assert_eq!(host.read_raw("/etc/a.conf").as_deref(), Some("old\n"));
        assert_eq!(host.read_raw("/etc/b.conf"), None);
        assert_eq!(host.read("/sys/p").as_deref(), Some("2"));
        assert_eq!(host.xattr("/etc/a.conf", "user.x"), Some(vec![1]));
        assert_eq!(host.xattr("/etc/a.conf", "user.new"), None);
    }

    #[test]
    fn commands_are_skipped_when_nothing_changed() {
        let (_dir, tree) = tree();
        tree.file("/etc/a.conf", "same\n");
        let host = tree.host(&[]);

        let executed = execute(&host, &[write("/etc/a.conf", "same\n"), run("udevadm")]);

        assert!(!executed.changed());
        assert_eq!(executed.undo(), []);
    }

    #[test]
    fn undo_reverses_the_changes_then_repeats_the_commands() {
        let (_dir, tree) = tree();
        let host = tree.host(&[]);

        let executed =
            execute(&host, &[write("/etc/a.conf", "a"), write("/etc/b.conf", "b"), run("udevadm")]);

        assert_eq!(
            executed.undo(),
            [
                Effect::RemoveFile { path: "/etc/b.conf".into() },
                Effect::RemoveFile { path: "/etc/a.conf".into() },
                run("udevadm"),
            ]
        );
    }

    #[test]
    fn execution_stops_at_the_first_failure_and_keeps_what_it_did() {
        let (_dir, tree) = tree();
        let host = tree.host(&[]);
        let effects = [
            write("/etc/a.conf", "a"),
            Effect::WriteValue { path: "/sys/missing".into(), value: "1".into() },
            write("/etc/never.conf", "x"),
        ];

        let executed = execute(&host, &effects);

        assert!(executed.error.as_deref().unwrap().starts_with("could not write 1 to /sys/missing: "));
        assert_eq!(host.read_raw("/etc/never.conf"), None);
        assert_eq!(executed.undo(), [Effect::RemoveFile { path: "/etc/a.conf".into() }]);
    }
}
