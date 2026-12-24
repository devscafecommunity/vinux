//! Tools the user keeps for a headset: a tuner, a calibration app.
//!
//! They live in the user's own `tools.toml`, not in the recipe, because they
//! are programs on one machine: a recipe is shared by everyone with that
//! headset and cannot point into somebody's home directory. vinux only lists
//! the tools declared for the headset that is plugged in and starts the one
//! the user picks; what the tool does is its own business.

use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde::Deserialize;

use crate::Host;
use crate::recipe::is_valid_id;

/// Where the user declares their tools, relative to the XDG config dir.
pub const USER_TOOLS: &str = "vinux/tools.toml";

/// One program the user keeps for a headset.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub id: String,
    /// Id of the recipe of the headset it is for, like `hp-vr1000`.
    pub device: String,
    pub name: String,
    /// What it is for, in a sentence.
    pub description: String,
    /// The program and its arguments. The program is a full path, or one
    /// under the home directory written `~/...`; nothing is looked up in
    /// `PATH` and nothing goes through a shell.
    pub command: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default, rename = "tool")]
    tools: Vec<Tool>,
}

/// The tools declared on this machine, and the ones that were skipped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tools {
    tools: Vec<Tool>,
    /// Tools, or the whole file, that were skipped, with the reason.
    pub errors: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error("`{0}` starts with `~/`, but there is no home directory to put it in")]
    NoHome(String),
    #[error("{program} could not be started: {source}")]
    Spawn { program: String, source: std::io::Error },
}

/// What can be wrong with one tool, each as a sentence about it.
const TOOL_RULES: &[fn(&Tool) -> Option<&'static str>] = &[
    |tool| (!is_valid_id(&tool.id)).then_some("its id must be lowercase letters, digits and dashes"),
    |tool| (!is_valid_id(&tool.device)).then_some("its device must be a recipe id, like `hp-vr1000`"),
    |tool| tool.command.is_empty().then_some("it has no command to run"),
    |tool| {
        let program = tool.command.first()?;
        let full = program.starts_with('/') || program.starts_with("~/");
        (!full).then_some("its program must be a full path, like `/usr/bin/tuner` or `~/bin/tuner`")
    },
    |tool| {
        let multiline = tool.command.iter().any(|part| part.contains(['\0', '\n']));
        multiline.then_some("it has a command argument that is not one line")
    },
];

impl Tools {
    /// The tools in the user's `tools.toml`. No file means no tools.
    pub fn load(host: &Host) -> Self {
        let Some(path) = host.config_home().map(|config| config.join(USER_TOOLS)) else {
            return Self::default();
        };
        host.read(&path).map_or_else(Self::default, |text| Self::parse(&path.display().to_string(), &text))
    }

    /// Reads one `tools.toml`. `file` only labels the errors.
    pub fn parse(file: &str, text: &str) -> Self {
        let declared = match toml::from_str::<File>(text) {
            Ok(declared) => declared.tools,
            Err(error) => return Self { tools: Vec::new(), errors: vec![format!("{file}: {error}")] },
        };
        let mut tools = Self::default();
        for tool in declared {
            let repeated = tools.get(&tool.id).is_some().then_some("its id is used more than once");
            match TOOL_RULES.iter().find_map(|rule| rule(&tool)).or(repeated) {
                Some(problem) => tools.errors.push(format!("{file}: tool `{}`: {problem}", tool.id)),
                None => tools.tools.push(tool),
            }
        }
        tools
    }

    /// The tools for the headset whose recipe is `device`, in file order.
    pub fn for_device(&self, device: &str) -> Vec<&Tool> {
        self.tools.iter().filter(|tool| tool.device == device).collect()
    }

    pub fn get(&self, id: &str) -> Option<&Tool> {
        self.tools.iter().find(|tool| tool.id == id)
    }
}

/// Where `tool`'s program is on `host`.
pub fn program(host: &Host, tool: &Tool) -> Result<PathBuf, OpenError> {
    let written = tool.command.first().map_or("", String::as_str);
    let logical = match written.strip_prefix("~/") {
        Some(under_home) => {
            host.home().ok_or_else(|| OpenError::NoHome(written.to_owned()))?.join(under_home)
        }
        None => PathBuf::from(written),
    };
    Ok(host.resolve(logical))
}

/// Starts `tool` on its own, without waiting for it. It keeps running when
/// vinux exits.
pub fn open(host: &Host, tool: &Tool) -> Result<(), OpenError> {
    let program = program(host, tool)?;
    let mut child = Command::new(&program)
        .args(tool.command.iter().skip(1))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|source| OpenError::Spawn { program: program.display().to_string(), source })?;
    // Reaped in the background, so a tool that exits does not stay a zombie
    // for as long as vinux runs.
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::fixture::{ENV, Tree};

    const TUNER: &str = r#"
        [[tool]]
        id = "wmr-tuner"
        device = "hp-vr1000"
        name = "WMR tuner"
        description = "Recalibrate the gyros and line the controllers up with the headset."
        command = ["~/wmr-vr-tuner/start-preview.sh", "--calibrate"]
    "#;

    fn errors_for(tools: &str) -> Vec<String> {
        Tools::parse("tools.toml", tools).errors
    }

    #[test]
    fn a_tool_is_found_by_the_headset_it_is_for() {
        let other = TUNER.replace("wmr-tuner", "other").replace("hp-vr1000", "valve-index");
        let tools = Tools::parse("tools.toml", &format!("{TUNER}{other}"));

        assert_eq!(tools.errors, Vec::<String>::new());
        let ids: Vec<&str> = tools.for_device("hp-vr1000").iter().map(|tool| tool.id.as_str()).collect();
        assert_eq!(ids, ["wmr-tuner"]);
        assert_eq!(tools.get("other").map(|tool| tool.device.as_str()), Some("valve-index"));
        assert!(tools.for_device("pimax-5k").is_empty());
        assert_eq!(
            tools.get("wmr-tuner").unwrap().command,
            ["~/wmr-vr-tuner/start-preview.sh", "--calibrate"]
        );
    }

    #[test]
    fn a_tool_that_could_not_be_run_safely_is_skipped_and_says_why() {
        let cases = [
            (
                TUNER.replace("\"wmr-tuner\"", "\"WMR Tuner\""),
                "tool `WMR Tuner`: its id must be lowercase letters, digits and dashes",
            ),
            (
                TUNER.replace("\"hp-vr1000\"", "\"HP VR1000\""),
                "tool `wmr-tuner`: its device must be a recipe id, like `hp-vr1000`",
            ),
            (
                TUNER.replace(r#"["~/wmr-vr-tuner/start-preview.sh", "--calibrate"]"#, "[]"),
                "tool `wmr-tuner`: it has no command to run",
            ),
            (
                TUNER.replace("~/wmr-vr-tuner/start-preview.sh", "start-preview.sh"),
                "tool `wmr-tuner`: its program must be a full path, like `/usr/bin/tuner` or `~/bin/tuner`",
            ),
            (
                TUNER.replace("--calibrate", "--a\\nb"),
                "tool `wmr-tuner`: it has a command argument that is not one line",
            ),
        ];

        for (text, problem) in cases {
            let tools = Tools::parse("tools.toml", &text);
            assert_eq!(tools.errors, [format!("tools.toml: {problem}")]);
            assert!(tools.for_device("hp-vr1000").is_empty(), "{problem}");
        }
    }

    #[test]
    fn a_repeated_id_keeps_the_first_tool_and_reports_the_second() {
        let second = TUNER.replace("WMR tuner", "Another tuner");
        let tools = Tools::parse("tools.toml", &format!("{TUNER}{second}"));

        assert_eq!(tools.errors, ["tools.toml: tool `wmr-tuner`: its id is used more than once"]);
        assert_eq!(tools.get("wmr-tuner").unwrap().name, "WMR tuner");
    }

    #[test]
    fn a_broken_file_is_one_error_naming_it() {
        let errors = errors_for("[[tool]]\nid = ");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].starts_with("tools.toml: "), "{}", errors[0]);

        let typo = errors_for(&TUNER.replace("description", "descripton"));
        assert!(typo[0].contains("descripton"), "{}", typo[0]);
    }

    #[test]
    fn the_tools_come_from_the_users_config_and_are_optional() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());

        let none = Tools::load(&tree.host(&[("XDG_CONFIG_HOME", "/cfg")]));
        assert_eq!(none, Tools::default());

        tree.file("/cfg/vinux/tools.toml", TUNER);
        let some = Tools::load(&tree.host(&[("XDG_CONFIG_HOME", "/cfg")]));
        assert_eq!(some.for_device("hp-vr1000").len(), 1);

        tree.file("/cfg/vinux/tools.toml", "[[tool]]");
        let broken = Tools::load(&tree.host(&[("XDG_CONFIG_HOME", "/cfg")]));
        assert!(broken.errors[0].starts_with("/cfg/vinux/tools.toml: "), "{:?}", broken.errors);
    }

    #[test]
    fn the_program_is_found_under_home_or_where_it_says() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        let tools = Tools::parse("tools.toml", TUNER);
        let tuner = tools.get("wmr-tuner").unwrap();

        assert_eq!(
            program(&tree.host(ENV), tuner).unwrap(),
            tree.root().join("home/vr/wmr-vr-tuner/start-preview.sh")
        );
        assert!(matches!(program(&tree.host(&[]), tuner), Err(OpenError::NoHome(_))));

        let absolute = Tools::parse("tools.toml", &TUNER.replace("~/wmr-vr-tuner", "/opt/tuner"));
        assert_eq!(
            program(&tree.host(&[]), absolute.get("wmr-tuner").unwrap()).unwrap(),
            tree.root().join("opt/tuner/start-preview.sh")
        );
    }

    #[test]
    fn opening_a_tool_starts_its_program_with_its_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        tree.executable(
            "/home/vr/wmr-vr-tuner/start-preview.sh",
            "#!/bin/sh\necho \"$@\" > \"$0.tmp\" && mv \"$0.tmp\" \"$0.ran\"\n",
        );
        let tools = Tools::parse("tools.toml", TUNER);

        open(&tree.host(ENV), tools.get("wmr-tuner").unwrap()).unwrap();

        let ran = tree.root().join("home/vr/wmr-vr-tuner/start-preview.sh.ran");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ran.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(std::fs::read_to_string(ran).unwrap(), "--calibrate\n");
    }

    #[test]
    fn a_program_that_is_not_there_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        let tools = Tools::parse("tools.toml", TUNER);

        let error = open(&tree.host(ENV), tools.get("wmr-tuner").unwrap()).unwrap_err();

        assert!(matches!(error, OpenError::Spawn { .. }), "{error}");
        assert!(error.to_string().contains("start-preview.sh could not be started"), "{error}");
    }
}
