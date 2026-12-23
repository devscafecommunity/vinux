//! The report as text, for the terminal and for pasting into an issue.

use std::fmt::Write;

use crate::check::{Finding, Status};
use crate::doctor::{HeadsetReport, Report, Verdict};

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
    write_summary(&mut out, report);
    out
}

fn write_finding(out: &mut String, finding: &Finding, color: bool) {
    let (label, ansi) = style(finding.status);
    let padding = " ".repeat(LABEL_WIDTH - label.len());
    let label = if color { format!("\u{1b}[{ansi}m{label}\u{1b}[0m") } else { label.to_owned() };
    let _ = writeln!(out, "  {label}{padding}  {}: {}", finding.title, finding.detail);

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

fn write_summary(out: &mut String, report: &Report) {
    let verdict = report.verdict();
    if verdict == Verdict::NoHeadset {
        let known = report.known_headsets.join(", ");
        let _ = writeln!(out, "{}.\nvinux knows: {known}\n{NO_HEADSET_HINT}", verdict.headline());
        return;
    }
    let count = |status| report.count(status);
    let _ = writeln!(
        out,
        "{}: {} failed, {} warnings, {} passed",
        verdict.headline(),
        count(Status::Fail),
        count(Status::Warn),
        count(Status::Pass)
    );
}

/// What to do when the doctor finds no headset.
pub const NO_HEADSET_HINT: &str = "Plug the headset in and power it, then run the doctor again.";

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

    #[test]
    fn skipped_recipes_are_listed() {
        let mut report = report(Vec::new(), Vec::new());
        report.catalog_errors = vec!["broken.toml: missing field `id`".into()];

        assert!(text(&report, false).contains("Skipped recipes\n  - broken.toml: missing field `id`\n"));
    }
}
