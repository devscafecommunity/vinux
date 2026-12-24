//! The report as text, for the terminal and for pasting into an issue.

use std::fmt::Write;

use crate::check::{Finding, Status};
use crate::doctor::{HeadsetReport, Report, Verdict};
use crate::fix::{Applied, Outcome, Plan, Step};

/// How each status is written: `(label, ANSI colour)`.
const fn style(status: Status) -> (&'static str, &'static str) {
    match status {
        Status::Pass => ("ok", "32"),
        Status::Info => ("info", "36"),
        Status::Warn => ("WARN", "33"),
        Status::Fail => ("FAIL", "31"),
    }
}

/// Width of the status column, so titles line up.
const LABEL_WIDTH: usize = 4;

/// Renders the report. `color` adds ANSI colours for a terminal.
pub fn text(report: &Report, color: bool) -> String {
    let mut out = String::new();
    for headset in &report.headsets {
        write_headset(&mut out, headset, color);
    }
    write_system(&mut out, &report.system, color);
    write_skipped_recipes(&mut out, &report.catalog_errors);
    out + &summary(report)
}

/// A status label padded to `width`, coloured when asked. The padding stays
/// outside the colour codes so columns line up either way.
fn label(text: &str, ansi: &str, width: usize, color: bool) -> String {
    let padding = " ".repeat(width.saturating_sub(text.len()));
    if color { format!("\u{1b}[{ansi}m{text}\u{1b}[0m{padding}") } else { format!("{text}{padding}") }
}

fn write_finding(out: &mut String, finding: &Finding, color: bool) {
    let (text, ansi) = style(finding.status);
    let label = label(text, ansi, LABEL_WIDTH, color);
    let _ = writeln!(out, "  {label}  {}: {}", finding.title, finding.detail);

    // The reason only matters once something needs doing.
    let why = finding.why.as_ref().filter(|_| finding.status != Status::Pass);
    let notes = [("why", why), ("fix", finding.fix.as_ref())];
    for (name, note) in notes.into_iter().filter_map(|(name, note)| Some((name, note?))) {
        let _ = writeln!(out, "        {name}: {note}");
    }
}

fn write_findings(out: &mut String, findings: &[Finding], color: bool) {
    for finding in findings {
        write_finding(out, finding, color);
    }
    out.push('\n');
}

fn write_headset(out: &mut String, headset: &HeadsetReport, color: bool) {
    let HeadsetReport { name, vendor, family, runtime, driver, .. } = headset;
    let _ = writeln!(out, "{name}\n{vendor} · {family} · {runtime} ({driver} driver)\n");
    write_findings(out, &headset.findings, color);

    if headset.known_issues.is_empty() {
        return;
    }
    out.push_str("  Known issues\n");
    for issue in &headset.known_issues {
        let _ = writeln!(out, "  - {}\n    {}", issue.title, issue.detail);
        let extras = [("Workaround", &issue.workaround), ("Seen on", &issue.seen_on)];
        for (name, extra) in extras.into_iter().filter_map(|(name, extra)| Some((name, extra.as_ref()?))) {
            let _ = writeln!(out, "    {name}: {extra}");
        }
    }
    out.push('\n');
}

fn write_system(out: &mut String, findings: &[Finding], color: bool) {
    if findings.is_empty() {
        return;
    }
    out.push_str("System\n\n");
    write_findings(out, findings, color);
}

fn write_skipped_recipes(out: &mut String, errors: &[String]) {
    if errors.is_empty() {
        return;
    }
    out.push_str("Skipped recipes\n");
    for error in errors {
        let _ = writeln!(out, "  - {error}");
    }
    out.push('\n');
}

/// The last lines of a report: the verdict, with the counts behind it or,
/// when no headset is plugged in, what to do about that.
pub fn summary(report: &Report) -> String {
    let verdict = report.verdict();
    if verdict == Verdict::NoHeadset {
        let known = report.known_headsets.join(", ");
        return format!("{}.\nvinux knows: {known}\n{NO_HEADSET_HINT}\n", verdict.headline());
    }
    let count = |status| report.count(status);
    format!(
        "{}: {} failed, {} warnings, {} passed\n",
        verdict.headline(),
        count(Status::Fail),
        count(Status::Warn),
        count(Status::Pass)
    )
}

/// What to do when the doctor finds no headset.
pub const NO_HEADSET_HINT: &str = "Plug the headset in and power it, then run the doctor again.";

/// `1 change`, `2 changes`.
fn counted(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

fn step_lines(marker: &str, step: &Step, note: &str) -> String {
    let indent = " ".repeat(marker.len() + 1);
    format!("  {marker} {}{note}\n  {indent}for: {}\n", step.action.describe(), step.fixes.join("; "))
}

/// Renders what `vinux fix` would do. Optional steps are numbered with the
/// rest when they are included, and listed apart when they are not.
pub fn plan(plan: &Plan, include_optional: bool) -> String {
    let (selected, held_back): (Vec<&Step>, Vec<&Step>) =
        plan.steps.iter().partition(|step| include_optional || !step.optional);
    if selected.is_empty() && held_back.is_empty() && plan.manual.is_empty() {
        return "Nothing to fix.\n".to_owned();
    }

    let numbered = selected.iter().enumerate().map(|(index, step)| {
        step_lines(&format!("{}.", index + 1), step, if step.optional { " (optional)" } else { "" })
    });
    let changes = match selected.len() {
        0 => "Nothing vinux can change itself.\n".to_owned(),
        count => format!("vinux can make {}:\n\n{}", counted(count, "change"), numbered.collect::<String>()),
    };
    let optional = held_back.iter().map(|step| step_lines("-", step, "")).collect::<String>();
    let manual = plan
        .manual
        .iter()
        .map(|step| format!("  - {}: {}\n    {}\n", step.title, step.detail, step.instructions))
        .collect::<String>();

    let sections = [
        (true, changes),
        (!held_back.is_empty(), format!("Optional, included with --optional:\n\n{optional}")),
        (!plan.manual.is_empty(), format!("You need to do these yourself:\n\n{manual}")),
    ];
    let shown: Vec<String> = sections.into_iter().filter(|(shown, _)| *shown).map(|(_, text)| text).collect();
    shown.join("\n")
}

/// How each outcome is written: `(label, ANSI colour)`.
const fn outcome_style(outcome: &Outcome) -> (&'static str, &'static str) {
    match outcome {
        Outcome::Done { .. } => ("done", "32"),
        Outcome::Unchanged { .. } => ("unchanged", "36"),
        Outcome::Failed { .. } => ("FAILED", "31"),
    }
}

const OUTCOME_WIDTH: usize = "unchanged".len();

/// Renders what became of each change.
pub fn outcomes(outcomes: &[Outcome], color: bool) -> String {
    let mut out = String::new();
    for outcome in outcomes {
        let (text, ansi) = outcome_style(outcome);
        let _ = writeln!(out, "  {}  {}", label(text, ansi, OUTCOME_WIDTH, color), outcome.description());
        if let Outcome::Failed { reason, .. } = outcome {
            let _ = writeln!(out, "  {}  {reason}", " ".repeat(OUTCOME_WIDTH));
        }
    }
    out
}

/// Renders what `vinux revert` would undo.
pub fn undo_list(entries: &[Applied]) -> String {
    let lines = entries
        .iter()
        .rev()
        .enumerate()
        .map(|(index, applied)| format!("  {}. {}\n", index + 1, applied.description));
    format!(
        "vinux will undo {}, latest first:\n\n{}",
        counted(entries.len(), "change"),
        lines.collect::<String>()
    )
}

/// Renders the report as JSON, with the verdict alongside its fields.
pub fn json(report: &Report) -> String {
    #[derive(serde::Serialize)]
    struct WithVerdict<'a> {
        verdict: Verdict,
        #[serde(flatten)]
        report: &'a Report,
    }
    let document = WithVerdict { verdict: report.verdict(), report };
    serde_json::to_string_pretty(&document).expect("a report is plain data")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fix::{Action, ManualStep};
    use crate::recipe::KnownIssue;

    fn finding(status: Status, title: &str, detail: &str) -> Finding {
        Finding::new("id", title, status, detail)
    }

    fn headset(findings: Vec<Finding>, known_issues: Vec<KnownIssue>) -> HeadsetReport {
        HeadsetReport {
            id: "test-hmd".into(),
            name: "Test HMD".into(),
            vendor: "ACME".into(),
            family: "Test family".into(),
            runtime: "Monado".into(),
            driver: "test".into(),
            findings,
            known_issues,
        }
    }

    fn report(headsets: Vec<HeadsetReport>, system: Vec<Finding>) -> Report {
        Report { headsets, system, known_headsets: vec!["Test HMD".into()], catalog_errors: Vec::new() }
    }

    #[test]
    fn renders_a_whole_report_as_plain_text() {
        let mut broken = finding(Status::Fail, "Monado is installed", "`monado-service` is not on PATH");
        broken.why = Some("Monado drives the headset.".into());
        broken.fix = Some("Install Monado.".into());
        let mut passing = finding(Status::Pass, "Headset control", "connected at 480 Mb/s on 3-4");
        passing.why = Some("Not shown for checks that pass.".into());
        let issue = KnownIssue {
            title: "Controllers are rotation-only".into(),
            detail: "Position does not follow your hands.".into(),
            workaround: Some("None yet.".into()),
            seen_on: Some("Monado 25.1.0".into()),
        };
        let report = report(
            vec![headset(vec![passing, broken], vec![issue])],
            vec![finding(Status::Info, "Desktop session", "Wayland session on KDE")],
        );

        let expected = "\
Test HMD
ACME · Test family · Monado (test driver)

  ok    Headset control: connected at 480 Mb/s on 3-4
  FAIL  Monado is installed: `monado-service` is not on PATH
        why: Monado drives the headset.
        fix: Install Monado.

  Known issues
  - Controllers are rotation-only
    Position does not follow your hands.
    Workaround: None yet.
    Seen on: Monado 25.1.0

System

  info  Desktop session: Wayland session on KDE

Not ready: 1 failed, 0 warnings, 1 passed
";
        assert_eq!(text(&report, false), expected);
    }

    #[test]
    fn plain_text_has_no_escape_codes_and_colour_wraps_the_status() {
        let report = report(vec![headset(vec![finding(Status::Warn, "T", "d")], Vec::new())], Vec::new());

        assert!(!text(&report, false).contains('\u{1b}'));
        assert!(text(&report, true).contains("\u{1b}[33mWARN\u{1b}[0m  T: d"));
    }

    #[test]
    fn without_a_headset_it_lists_what_vinux_knows_and_what_to_do() {
        let expected = "\
System

  info  Desktop session: X11 session

No known headset is plugged in.
vinux knows: Test HMD
Plug the headset in and power it, then run the doctor again.
";

        let report = report(Vec::new(), vec![finding(Status::Info, "Desktop session", "X11 session")]);

        assert_eq!(text(&report, false), expected);
    }

    #[test]
    fn every_verdict_has_its_own_summary_line() {
        let summary_for = |status| {
            let report = report(vec![headset(vec![finding(status, "T", "d")], Vec::new())], Vec::new());
            text(&report, false).lines().last().unwrap().to_owned()
        };

        assert_eq!(summary_for(Status::Pass), "Ready: 0 failed, 0 warnings, 1 passed");
        assert_eq!(summary_for(Status::Warn), "Works with warnings: 0 failed, 1 warnings, 0 passed");
        assert_eq!(summary_for(Status::Fail), "Not ready: 1 failed, 0 warnings, 0 passed");
    }

    #[test]
    fn json_carries_the_verdict_next_to_the_report() {
        let report = report(vec![headset(vec![finding(Status::Fail, "T", "d")], Vec::new())], Vec::new());

        let value: serde_json::Value = serde_json::from_str(&json(&report)).unwrap();

        assert_eq!(value["verdict"], "not-ready");
        assert_eq!(value["headsets"][0]["id"], "test-hmd");
        assert_eq!(value["headsets"][0]["findings"][0]["status"], "fail");
        assert_eq!(value["known_headsets"][0], "Test HMD");
    }

    fn step(action: Action, fixes: &[&str], optional: bool) -> Step {
        Step { action, fixes: fixes.iter().map(|title| title.to_string()).collect(), optional }
    }

    fn sample_plan() -> Plan {
        let capability = Action::FileCapability {
            path: "/usr/bin/monado-service".into(),
            capability: "cap_sys_nice".into(),
        };
        let param =
            Action::ModuleParam { module: "usbcore".into(), param: "autosuspend".into(), value: "-1".into() };
        Plan {
            steps: vec![
                step(capability, &["Monado may raise its own priority", "Another check"], false),
                step(param, &["USB autosuspend is off system-wide"], true),
            ],
            manual: vec![ManualStep {
                title: "Basalt is installed".into(),
                detail: "`libbasalt.so` is not installed".into(),
                instructions: "Install Basalt.".into(),
            }],
        }
    }

    #[test]
    fn a_plan_lists_changes_then_optional_ones_then_what_is_left_to_the_user() {
        let expected = "\
vinux can make 1 change:

  1. Give /usr/bin/monado-service the cap_sys_nice capability
     for: Monado may raise its own priority; Another check

Optional, included with --optional:

  - Set usbcore.autosuspend to -1, now and at every boot
    for: USB autosuspend is off system-wide

You need to do these yourself:

  - Basalt is installed: `libbasalt.so` is not installed
    Install Basalt.
";

        assert_eq!(plan(&sample_plan(), false), expected);
    }

    #[test]
    fn optional_changes_are_numbered_with_the_rest_when_included() {
        let text = plan(&sample_plan(), true);

        assert!(text.starts_with("vinux can make 2 changes:\n"), "{text}");
        assert!(
            text.contains("  2. Set usbcore.autosuspend to -1, now and at every boot (optional)\n"),
            "{text}"
        );
        assert!(!text.contains("--optional"), "{text}");
    }

    #[test]
    fn a_plan_without_changes_says_so() {
        let mut only_manual = sample_plan();
        only_manual.steps.clear();

        assert_eq!(plan(&Plan::default(), false), "Nothing to fix.\n");
        assert!(
            plan(&only_manual, false)
                .starts_with("Nothing vinux can change itself.\n\nYou need to do these yourself:\n")
        );
    }

    #[test]
    fn outcomes_line_up_and_failures_give_the_reason() {
        let results = [
            Outcome::Done { description: "Write the rules".into() },
            Outcome::Unchanged { description: "Give the capability".into() },
            Outcome::Failed { description: "Set the parameter".into(), reason: "it is read-only".into() },
        ];

        let expected = concat!(
            "  done       Write the rules\n",
            "  unchanged  Give the capability\n",
            "  FAILED     Set the parameter\n",
            "             it is read-only\n",
        );
        assert_eq!(outcomes(&results, false), expected);
        assert!(outcomes(&results, true).contains("\u{1b}[31mFAILED\u{1b}[0m     Set the parameter"));
    }

    #[test]
    fn the_undo_list_shows_the_latest_change_first() {
        let entries = [
            Applied { description: "First".into(), undo: Vec::new() },
            Applied { description: "Second".into(), undo: Vec::new() },
        ];

        assert_eq!(
            undo_list(&entries),
            "vinux will undo 2 changes, latest first:\n\n  1. Second\n  2. First\n"
        );
    }

    #[test]
    fn skipped_recipes_are_listed() {
        let mut report = report(Vec::new(), Vec::new());
        report.catalog_errors = vec!["broken.toml: missing field `id`".into()];

        assert!(text(&report, false).contains("Skipped recipes\n  - broken.toml: missing field `id`\n"));
    }
}
