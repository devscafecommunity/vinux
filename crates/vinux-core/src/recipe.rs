//! Device recipes: one TOML file per headset.
//!
//! A recipe says how to recognise a headset over USB and what must be true on
//! the machine for it to work. The doctor verifies those requirements today;
//! later steps apply and revert them from the same data.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::Host;
use crate::caps;
use crate::usb::UsbId;

/// The recipe format this build reads.
pub const SCHEMA: u32 = 1;

/// Where users drop their own recipes, relative to the XDG config dir.
pub const USER_RECIPES: &str = "vinux/devices";

include!(concat!(env!("OUT_DIR"), "/builtin_recipes.rs"));

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub schema: u32,
    /// Stable identifier, also the file name without `.toml`.
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub family: String,
    #[serde(default)]
    pub released: Option<u16>,
    /// The OpenXR runtime that drives the headset.
    pub runtime: String,
    /// The driver inside that runtime.
    pub driver: String,
    pub usb: Vec<UsbMatch>,
    #[serde(default, rename = "require")]
    pub requirements: Vec<Requirement>,
    #[serde(default, rename = "known_issue")]
    pub known_issues: Vec<KnownIssue>,
    /// Ways to run the headset, the default first. A recipe without any runs
    /// the runtime as it comes.
    #[serde(default, rename = "mode")]
    pub modes: Vec<Mode>,
    /// Motion controllers that pair with the PC over Bluetooth.
    #[serde(default, rename = "controller")]
    pub controllers: Vec<Controller>,
}

/// A motion controller the headset uses, paired with the PC's own Bluetooth.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Controller {
    pub hand: Hand,
    /// The name it announces over Bluetooth, which tells it apart from the
    /// other hand's.
    pub bluetooth_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Hand {
    Left,
    Right,
}

/// Every hand: its id in recipes and on the command line, and its name.
const HANDS: &[(Hand, &str, &str)] = &[(Hand::Left, "left", "Left"), (Hand::Right, "right", "Right")];

impl Hand {
    fn entry(self) -> (Hand, &'static str, &'static str) {
        *HANDS.iter().find(|(hand, ..)| *hand == self).expect("every hand is in HANDS")
    }

    /// `left`, as recipes and the command line write it.
    pub fn id(self) -> &'static str {
        self.entry().1
    }

    /// `Left`, for people.
    pub fn name(self) -> &'static str {
        self.entry().2
    }

    pub fn from_id(id: &str) -> Option<Self> {
        HANDS.iter().find(|(_, known, _)| *known == id).map(|(hand, ..)| *hand)
    }
}

/// One way to run a headset: a name for a set of environment variables the
/// runtime is started with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mode {
    pub id: String,
    pub name: String,
    /// What the user gets and gives up, in a sentence or two.
    pub description: String,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Ids of the recipe's requirements this mode cannot work without, even
    /// those that are only a warning for the headset as a whole.
    #[serde(default)]
    pub needs: Vec<String>,
}

/// One USB device the headset exposes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsbMatch {
    pub id: UsbId,
    pub name: String,
    pub role: UsbRole,
    /// Seeing this device is enough to say the headset is plugged in. Leave it
    /// off for parts shared between models (hubs, the WMR sensor board).
    #[serde(default)]
    pub identifies: bool,
    /// The headset cannot work while this device is missing.
    #[serde(default)]
    pub required: bool,
    /// Slowest link the device works on, in Mb/s.
    #[serde(default)]
    pub min_speed_mbps: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UsbRole {
    Hmd,
    Sensors,
    Controller,
    Audio,
    Hub,
}

impl UsbRole {
    /// Whether the runtime opens this device itself, so the user needs access.
    pub fn opened_by_runtime(self) -> bool {
        matches!(self, Self::Hmd | Self::Sensors | Self::Controller)
    }
}

/// Something that must hold on the machine, and how to check it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Requirement {
    pub id: String,
    pub title: String,
    /// How bad it is when the requirement is not met.
    pub severity: Severity,
    pub why: String,
    pub fix: String,
    #[serde(flatten)]
    pub probe: Probe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Severity {
    /// The headset will not work.
    Fail,
    /// It works, but badly or unreliably.
    Warn,
    /// A suggestion.
    Info,
}

/// The checks a recipe can ask for. Each `kind` maps to one probe function.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Probe {
    /// The user can open the devices the runtime talks to.
    DeviceAccess,
    /// The headset's USB devices are exempt from autosuspend.
    UsbPowerOn,
    /// `/sys/module/<module>/parameters/<param>` holds `expect`.
    KernelParam { module: String, param: String, expect: String },
    /// A command is installed.
    Command { name: String },
    /// An installed command carries a file capability.
    FileCapability { command: String, capability: String },
    /// A shared library is installed.
    Library { soname: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnownIssue {
    pub title: String,
    pub detail: String,
    #[serde(default)]
    pub workaround: Option<String>,
    /// The setup the issue was observed on.
    #[serde(default)]
    pub seen_on: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum RecipeError {
    #[error("{file}: {source}")]
    Parse { file: String, source: Box<toml::de::Error> },
    #[error("{file}: schema {found} is not supported, this vinux reads schema {SCHEMA}")]
    Schema { file: String, found: u32 },
    #[error("{file}: id `{id}` must be lowercase letters, digits and dashes, like `hp-vr1000`")]
    BadId { file: String, id: String },
    #[error("{file}: no [[usb]] entry has `identifies = true`, so the headset could never be detected")]
    NoIdentity { file: String },
    #[error("{file}: requirement id `{id}` is used more than once")]
    DuplicateRequirement { file: String, id: String },
    #[error("{file}: requirement `{id}` asks for `{capability}`, which is not a Linux capability")]
    UnknownCapability { file: String, id: String, capability: String },
    #[error("{file}: mode `{mode}`: {problem}")]
    BadMode { file: String, mode: String, problem: String },
    #[error("{file}: controller `{hand}`: {problem}")]
    BadController { file: String, hand: &'static str, problem: &'static str },
}

/// Every recipe vinux knows on this machine.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    recipes: Vec<Recipe>,
    /// Recipes that were skipped, with the reason.
    pub errors: Vec<String>,
}

/// Just enough of a recipe to tell which format it is written in.
#[derive(Deserialize)]
struct Header {
    schema: u32,
}

type Rule = fn(&str, &Recipe) -> Option<RecipeError>;

/// Checks a parsed recipe must pass before it enters the catalog.
const RULES: &[Rule] =
    &[file_name_id, detectable, unique_requirement_ids, known_capabilities, sound_modes, sound_controllers];

/// Whether `id` is safe to build file names and udev labels from.
pub fn is_valid_id(id: &str) -> bool {
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    id.starts_with(|c: char| c.is_ascii_alphanumeric()) && id.chars().all(allowed)
}

fn file_name_id(file: &str, recipe: &Recipe) -> Option<RecipeError> {
    (!is_valid_id(&recipe.id)).then(|| RecipeError::BadId { file: file.to_owned(), id: recipe.id.clone() })
}

fn detectable(file: &str, recipe: &Recipe) -> Option<RecipeError> {
    let detectable = recipe.usb.iter().any(|usb| usb.identifies);
    (!detectable).then(|| RecipeError::NoIdentity { file: file.to_owned() })
}

fn unique_requirement_ids(file: &str, recipe: &Recipe) -> Option<RecipeError> {
    let mut seen = BTreeSet::new();
    let duplicate = recipe.requirements.iter().find(|req| !seen.insert(req.id.as_str()))?;
    Some(RecipeError::DuplicateRequirement { file: file.to_owned(), id: duplicate.id.clone() })
}

fn known_capabilities(file: &str, recipe: &Recipe) -> Option<RecipeError> {
    recipe.requirements.iter().find_map(|req| {
        let Probe::FileCapability { capability, .. } = &req.probe else { return None };
        caps::number(capability).is_none().then(|| RecipeError::UnknownCapability {
            file: file.to_owned(),
            id: req.id.clone(),
            capability: capability.clone(),
        })
    })
}

/// Whether `name` can name an environment variable: `WMR_SLAM`, not `a=b`.
fn is_variable_name(name: &str) -> bool {
    let allowed = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
    name.starts_with(|c: char| c.is_ascii_uppercase()) && name.chars().all(allowed)
}

/// Variables that decide what gets loaded into the runtime. A mode tunes the
/// runtime; it does not get to replace its code.
const FORBIDDEN_VARIABLES: &[&str] = &["PATH", "HOME", "LD_PRELOAD", "LD_LIBRARY_PATH", "LD_AUDIT"];

/// What can be wrong with one mode, each as a sentence about it.
const MODE_RULES: &[fn(&Mode, &Recipe) -> Option<String>] = &[
    |mode, _| {
        (!is_valid_id(&mode.id)).then(|| "its id must be lowercase letters, digits and dashes".to_owned())
    },
    |mode, _| {
        let unusable =
            |name: &&String| !is_variable_name(name) || FORBIDDEN_VARIABLES.contains(&name.as_str());
        mode.env.keys().find(unusable).map(|name| format!("it may not set the variable `{name}`"))
    },
    |mode, _| {
        let multiline = mode.env.iter().find(|(_, value)| value.contains(['\0', '\n']));
        multiline.map(|(name, _)| format!("it gives `{name}` a value that is not one line"))
    },
    |mode, recipe| {
        let required = |id: &&String| recipe.requirements.iter().any(|requirement| &requirement.id == *id);
        let unknown = mode.needs.iter().find(|id| !required(id));
        unknown.map(|id| format!("it needs `{id}`, which is not one of this recipe's requirements"))
    },
];

fn sound_modes(file: &str, recipe: &Recipe) -> Option<RecipeError> {
    let bad = |mode: &Mode, problem: String| RecipeError::BadMode {
        file: file.to_owned(),
        mode: mode.id.clone(),
        problem,
    };
    let mut seen = BTreeSet::new();
    let repeated = recipe.modes.iter().find(|mode| !seen.insert(mode.id.as_str()));
    let broken = recipe.modes.iter().find_map(|mode| {
        MODE_RULES.iter().find_map(|rule| rule(mode, recipe)).map(|problem| bad(mode, problem))
    });
    broken.or_else(|| repeated.map(|mode| bad(mode, "its id is used more than once".to_owned())))
}

/// What can be wrong with one controller, each as a sentence about it.
const CONTROLLER_RULES: &[fn(&Controller) -> Option<&'static str>] = &[
    |controller| controller.bluetooth_name.is_empty().then_some("it has no Bluetooth name"),
    |controller| {
        let multiline = controller.bluetooth_name.contains(['\0', '\n']);
        multiline.then_some("its Bluetooth name is not one line")
    },
];

fn sound_controllers(file: &str, recipe: &Recipe) -> Option<RecipeError> {
    let bad = |controller: &Controller, problem| RecipeError::BadController {
        file: file.to_owned(),
        hand: controller.hand.id(),
        problem,
    };
    let mut seen = BTreeSet::new();
    let repeated = recipe.controllers.iter().find(|controller| !seen.insert(controller.hand));
    let broken = recipe.controllers.iter().find_map(|controller| {
        CONTROLLER_RULES.iter().find_map(|rule| rule(controller)).map(|problem| bad(controller, problem))
    });
    broken.or_else(|| repeated.map(|controller| bad(controller, "its hand is used more than once")))
}

impl Recipe {
    /// Parses and validates one recipe. `file` only labels the errors.
    pub fn parse(file: &str, text: &str) -> Result<Self, RecipeError> {
        let parse_error = |source| RecipeError::Parse { file: file.to_owned(), source: Box::new(source) };

        // The schema is read on its own first, so a recipe written for a newer
        // vinux says so instead of failing on a field this build does not know.
        let header: Header = toml::from_str(text).map_err(parse_error)?;
        if header.schema != SCHEMA {
            return Err(RecipeError::Schema { file: file.to_owned(), found: header.schema });
        }
        let recipe: Recipe = toml::from_str(text).map_err(parse_error)?;

        let violation = RULES.iter().find_map(|rule| rule(file, &recipe));
        violation.map_or(Ok(recipe), Err)
    }
}

impl Catalog {
    /// The recipes compiled into this build.
    pub fn builtin() -> Self {
        Self::default().with(BUILTIN.iter().map(|(file, text)| (file.to_string(), text.to_string())))
    }

    /// Built-in recipes plus the user's own, which win when ids collide.
    pub fn load(host: &Host) -> Self {
        Self::builtin().with(user_files(host))
    }

    fn with(mut self, files: impl IntoIterator<Item = (String, String)>) -> Self {
        for (file, text) in files {
            match Recipe::parse(&file, &text) {
                Ok(recipe) => self.insert(recipe),
                Err(error) => self.errors.push(error.to_string()),
            }
        }
        self
    }

    fn insert(&mut self, recipe: Recipe) {
        match self.recipes.iter_mut().find(|known| known.id == recipe.id) {
            Some(slot) => *slot = recipe,
            None => self.recipes.push(recipe),
        }
    }

    pub fn recipes(&self) -> &[Recipe] {
        &self.recipes
    }

    pub fn get(&self, id: &str) -> Option<&Recipe> {
        self.recipes.iter().find(|recipe| recipe.id == id)
    }
}

/// `(path, contents)` of each recipe in the user's config directory.
fn user_files(host: &Host) -> Vec<(String, String)> {
    let Some(dir) = host.config_home().map(|config| config.join(USER_RECIPES)) else { return Vec::new() };
    host.list(&dir)
        .into_iter()
        .filter(|name| name.ends_with(".toml"))
        .filter_map(|name| {
            let path = dir.join(name);
            Some((path.display().to_string(), host.read(&path)?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::Tree;

    const MINIMAL: &str = r#"
        schema = 1
        id = "test-hmd"
        name = "Test HMD"
        vendor = "ACME"
        family = "Test"
        runtime = "Monado"
        driver = "test"

        [[usb]]
        id = "1234:abcd"
        name = "Headset"
        role = "hmd"
        identifies = true
    "#;

    fn error_for(text: &str) -> String {
        Recipe::parse("test.toml", text).unwrap_err().to_string()
    }

    #[test]
    fn builtin_catalog_loads_cleanly_and_knows_the_hp_vr1000() {
        let catalog = Catalog::builtin();

        assert_eq!(catalog.errors, Vec::<String>::new());
        let recipe = catalog.get("hp-vr1000").expect("hp-vr1000 is built in");
        assert_eq!(recipe.name, "HP Windows Mixed Reality Headset (VR1000)");
        assert!(recipe.usb.iter().any(|u| u.identifies && u.id.to_string() == "03f0:0367"));
    }

    #[test]
    fn builtin_recipes_are_named_after_their_id() {
        for (file, text) in BUILTIN {
            let recipe = Recipe::parse(file, text).unwrap();
            assert_eq!(*file, format!("{}.toml", recipe.id));
        }
    }

    #[test]
    fn parses_every_probe_kind() {
        let text = format!(
            r#"{MINIMAL}
            [[require]]
            id = "a"
            kind = "kernel-param"
            module = "usbcore"
            param = "autosuspend"
            expect = "-1"
            severity = "info"
            title = "t"
            why = "w"
            fix = "f"

            [[require]]
            id = "b"
            kind = "usb-power-on"
            severity = "warn"
            title = "t"
            why = "w"
            fix = "f"
            "#
        );

        let recipe = Recipe::parse("test.toml", &text).unwrap();

        assert_eq!(
            recipe.requirements[0].probe,
            Probe::KernelParam { module: "usbcore".into(), param: "autosuspend".into(), expect: "-1".into() }
        );
        assert_eq!(recipe.requirements[1].probe, Probe::UsbPowerOn);
        assert_eq!(recipe.requirements[1].severity, Severity::Warn);
    }

    #[test]
    fn rejects_an_unsupported_schema() {
        let error = error_for(&MINIMAL.replace("schema = 1", "schema = 2"));

        assert_eq!(error, "test.toml: schema 2 is not supported, this vinux reads schema 1");
    }

    #[test]
    fn rejects_a_recipe_that_could_never_be_detected() {
        let error = error_for(&MINIMAL.replace("identifies = true", ""));

        assert!(error.contains("could never be detected"), "{error}");
    }

    #[test]
    fn rejects_an_id_that_could_not_be_a_file_name() {
        for bad in ["HP VR1000", "../etc", "-leading", ""] {
            let error = error_for(&MINIMAL.replace("id = \"test-hmd\"", &format!("id = \"{bad}\"")));

            assert_eq!(
                error,
                format!(
                    "test.toml: id `{bad}` must be lowercase letters, digits and dashes, like `hp-vr1000`"
                )
            );
        }
    }

    #[test]
    fn rejects_duplicate_requirement_ids() {
        let requirement = r#"
            [[require]]
            id = "same"
            kind = "usb-power-on"
            severity = "warn"
            title = "t"
            why = "w"
            fix = "f"
        "#;

        let error = error_for(&format!("{MINIMAL}{requirement}{requirement}"));

        assert_eq!(error, "test.toml: requirement id `same` is used more than once");
    }

    #[test]
    fn rejects_a_capability_the_kernel_does_not_have() {
        let requirement = r#"
            [[require]]
            id = "caps"
            kind = "file-capability"
            command = "monado-service"
            capability = "cap_telepathy"
            severity = "warn"
            title = "t"
            why = "w"
            fix = "f"
        "#;

        let error = error_for(&format!("{MINIMAL}{requirement}"));

        assert_eq!(
            error,
            "test.toml: requirement `caps` asks for `cap_telepathy`, which is not a Linux capability"
        );
    }

    const MODES: &str = r#"
        [[mode]]
        id = "rotation-only"
        name = "Rotation only"
        description = "Follows where you look."
        env = { WMR_SLAM = "0" }

        [[mode]]
        id = "room-scale"
        name = "Room scale"
        description = "Follows you through the room."
    "#;

    #[test]
    fn modes_name_the_environment_a_headset_can_be_run_with() {
        let recipe = Recipe::parse("test.toml", &format!("{MINIMAL}{MODES}")).unwrap();

        let ids: Vec<&str> = recipe.modes.iter().map(|mode| mode.id.as_str()).collect();
        assert_eq!(ids, ["rotation-only", "room-scale"]);
        assert_eq!(recipe.modes[0].env.get("WMR_SLAM").map(String::as_str), Some("0"));
        assert!(recipe.modes[1].env.is_empty());
        assert!(Recipe::parse("test.toml", MINIMAL).unwrap().modes.is_empty());
    }

    #[test]
    fn the_builtin_vr1000_can_run_rotation_only_or_room_scale() {
        let catalog = Catalog::builtin();
        let modes = &catalog.get("hp-vr1000").unwrap().modes;

        assert_eq!(modes[0].id, "rotation-only", "the mode that works comes first");
        assert_eq!(modes[0].env.get("WMR_SLAM").map(String::as_str), Some("0"));
        assert_eq!(modes[1].id, "room-scale");
        assert_eq!(modes[1].env.get("WMR_SLAM").map(String::as_str), Some("1"));
        assert_eq!(modes[1].needs, ["basalt"], "following the room is what Basalt is for");
        assert!(modes[0].needs.is_empty());
    }

    const TRACKER: &str = r#"
        [[require]]
        id = "tracker"
        kind = "library"
        soname = "libtracker.so"
        severity = "warn"
        title = "t"
        why = "w"
        fix = "f"
    "#;

    #[test]
    fn a_mode_can_name_the_requirements_it_cannot_work_without() {
        let modes =
            MODES.replace("through the room.\"", "through the room.\"\n        needs = [\"tracker\"]");

        let recipe = Recipe::parse("test.toml", &format!("{MINIMAL}{TRACKER}{modes}")).unwrap();

        assert_eq!(recipe.modes[1].needs, ["tracker"]);
        assert!(recipe.modes[0].needs.is_empty());
        assert_eq!(
            error_for(&format!("{MINIMAL}{modes}")),
            "test.toml: mode `room-scale`: it needs `tracker`, which is not one of this recipe's requirements"
        );
    }

    #[test]
    fn rejects_modes_that_could_not_be_told_apart_or_run() {
        let cases = [
            (
                MODES.replace("room-scale", "rotation-only"),
                "mode `rotation-only`: its id is used more than once",
            ),
            (
                MODES.replace("room-scale", "Room Scale"),
                "mode `Room Scale`: its id must be lowercase letters, digits and dashes",
            ),
            (
                MODES.replace("WMR_SLAM = ", "\"wmr slam\" = "),
                "mode `rotation-only`: it may not set the variable `wmr slam`",
            ),
            (
                MODES.replace("WMR_SLAM", "LD_PRELOAD"),
                "mode `rotation-only`: it may not set the variable `LD_PRELOAD`",
            ),
            (
                MODES.replace("\"0\"", "\"0\\nX=1\""),
                "mode `rotation-only`: it gives `WMR_SLAM` a value that is not one line",
            ),
        ];

        for (modes, problem) in cases {
            assert_eq!(error_for(&format!("{MINIMAL}{modes}")), format!("test.toml: {problem}"));
        }
    }

    const CONTROLLERS: &str = r#"
        [[controller]]
        hand = "left"
        bluetooth_name = "Motion controller - Left"

        [[controller]]
        hand = "right"
        bluetooth_name = "Motion controller - Right"
    "#;

    #[test]
    fn controllers_are_known_by_hand_and_bluetooth_name() {
        let recipe = Recipe::parse("test.toml", &format!("{MINIMAL}{CONTROLLERS}")).unwrap();

        let hands: Vec<Hand> = recipe.controllers.iter().map(|controller| controller.hand).collect();
        assert_eq!(hands, [Hand::Left, Hand::Right]);
        assert_eq!(recipe.controllers[1].bluetooth_name, "Motion controller - Right");
        assert!(Recipe::parse("test.toml", MINIMAL).unwrap().controllers.is_empty());
    }

    #[test]
    fn the_builtin_vr1000_has_its_two_motion_controllers() {
        let catalog = Catalog::builtin();
        let controllers = &catalog.get("hp-vr1000").unwrap().controllers;

        let named: Vec<(Hand, &str)> = controllers
            .iter()
            .map(|controller| (controller.hand, controller.bluetooth_name.as_str()))
            .collect();
        assert_eq!(
            named,
            [(Hand::Left, "Motion controller - Left"), (Hand::Right, "Motion controller - Right")]
        );
    }

    #[test]
    fn rejects_controllers_that_could_not_be_told_apart() {
        let cases = [
            (
                CONTROLLERS.replace("\"right\"", "\"left\""),
                "controller `left`: its hand is used more than once",
            ),
            (
                CONTROLLERS.replace("\"Motion controller - Right\"", "\"\""),
                "controller `right`: it has no Bluetooth name",
            ),
            (
                CONTROLLERS.replace("Motion controller - Left", "Motion\\ncontroller"),
                "controller `left`: its Bluetooth name is not one line",
            ),
        ];

        for (controllers, problem) in cases {
            assert_eq!(error_for(&format!("{MINIMAL}{controllers}")), format!("test.toml: {problem}"));
        }
    }

    #[test]
    fn a_hand_has_a_name_and_an_id() {
        assert_eq!((Hand::Left.id(), Hand::Left.name()), ("left", "Left"));
        assert_eq!((Hand::Right.id(), Hand::Right.name()), ("right", "Right"));
        assert_eq!(Hand::from_id("right"), Some(Hand::Right));
        assert_eq!(Hand::from_id("left"), Some(Hand::Left));
        assert_eq!(Hand::from_id("middle"), None);
    }

    #[test]
    fn unknown_probe_kinds_and_fields_are_parse_errors_naming_the_file() {
        let unknown_kind = format!(
            "{MINIMAL}\n[[require]]\nid = \"x\"\nkind = \"telepathy\"\nseverity = \"warn\"\ntitle = \"t\"\nwhy = \"w\"\nfix = \"f\"\n"
        );
        let unknown_field = MINIMAL.replace("vendor = \"ACME\"", "vendor = \"ACME\"\nvendr = \"typo\"");

        assert!(error_for(&unknown_kind).starts_with("test.toml: "));
        assert!(error_for(&unknown_kind).contains("telepathy"));
        assert!(error_for(&unknown_field).contains("vendr"));
    }

    #[test]
    fn user_recipes_are_added_and_override_builtin_ones_by_id() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        tree.file("/cfg/vinux/devices/test-hmd.toml", MINIMAL).file(
            "/cfg/vinux/devices/hp-vr1000.toml",
            &MINIMAL.replace("test-hmd", "hp-vr1000").replace("Test HMD", "My patched VR1000"),
        );

        let catalog = Catalog::load(&tree.host(&[("XDG_CONFIG_HOME", "/cfg")]));

        assert_eq!(catalog.errors, Vec::<String>::new());
        assert_eq!(catalog.get("test-hmd").unwrap().vendor, "ACME");
        assert_eq!(catalog.get("hp-vr1000").unwrap().name, "My patched VR1000");
        assert_eq!(catalog.recipes().len(), Catalog::builtin().recipes().len() + 1);
    }

    #[test]
    fn a_broken_user_recipe_is_reported_and_the_rest_still_load() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::new(dir.path());
        tree.file("/cfg/vinux/devices/broken.toml", "schema = ")
            .file("/cfg/vinux/devices/notes.txt", "ignored");

        let catalog = Catalog::load(&tree.host(&[("XDG_CONFIG_HOME", "/cfg")]));

        assert_eq!(catalog.errors.len(), 1);
        assert!(catalog.errors[0].starts_with("/cfg/vinux/devices/broken.toml: "), "{}", catalog.errors[0]);
        assert!(catalog.get("hp-vr1000").is_some());
    }
}
