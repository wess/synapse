use super::{command, run, runfrom, success};
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::Stdio;

#[test]
fn eval_checks_required_evidence_and_unanswered_queries() {
    let root = tempfile::tempdir().unwrap();
    let at = root.path();
    for body in [
        "Orchard production deploys require a signed release tag before rollout.",
        "Orchard production rollback requires the previous artifact digest.",
        "Orchard invoice export has an approved design document for staging only.",
    ] {
        success(run(at, &["memory", "add", "--global"], Some(body)));
    }
    let cases = at.join("cases.toml");
    fs::write(
        &cases,
        r#"
        [[case]]
        query = "Orchard production deploy and rollback"
        [case.checks]
        require = [["signed release tag", "approved tag"], ["previous artifact digest"]]
        within = 2
        decoys = ["staging only"]
    "#,
    )
    .unwrap();
    let path = cases.to_str().unwrap();
    let full = success(run(
        at,
        &["memory", "eval", path, "--limit", "5", "--json"],
        None,
    ));
    let full: Value = serde_json::from_str(&full).unwrap();
    assert_eq!(full["found"], 1.0);
    assert_eq!(full["checks"][0]["failures"], json!([]));
    assert_eq!(full["checks"][0]["evidence"].as_array().unwrap().len(), 2);

    let narrow = run(
        at,
        &["memory", "eval", path, "--limit", "1", "--json"],
        None,
    );
    assert_eq!(narrow.status.code(), Some(1));
    let narrow: Value = serde_json::from_slice(&narrow.stdout).unwrap();
    assert_eq!(narrow["found"], 0.0);
    assert_eq!(narrow["checks"][0]["failures"].as_array().unwrap().len(), 1);

    fs::write(
        &cases,
        r#"
        [[case]]
        query = "Orchard production invoice export"
        [case.checks]
        max_noise = 0

        [[case]]
        query = "Orchard invoice export staging"
        expect = ["previous artifact digest"]
        [case.checks]
        decoys = ["staging only"]
    "#,
    )
    .unwrap();
    let trapped = run(
        at,
        &["memory", "eval", path, "--limit", "5", "--json"],
        None,
    );
    assert_eq!(trapped.status.code(), Some(1));
    let trapped: Value = serde_json::from_slice(&trapped.stdout).unwrap();
    assert!(
        trapped["checks"][0]["failures"][0]
            .as_str()
            .unwrap()
            .contains("irrelevant")
    );
    assert_eq!(trapped["checks"][1]["decoy_rank"], 1);
    assert!(
        trapped["checks"][1]["failures"]
            .to_string()
            .contains("precedes")
    );
}

fn opening(root: &Path, project: &Path, prompt: &str, enabled: bool) -> String {
    let mut process = command(root)
        .arg("prompt")
        .env("SYNAPSE_PROMPT_RECALL", if enabled { "1" } else { "0" })
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let input = json!({ "cwd": project, "prompt": prompt }).to_string();
    let _ = process.stdin.take().unwrap().write_all(input.as_bytes());
    success(process.wait_with_output().unwrap())
}

#[test]
fn first_prompt_context_is_opt_in_scoped_bounded_and_read_only() {
    let root = tempfile::tempdir().unwrap();
    let at = root.path();
    let project = at.join("orchard");
    let another = at.join("other");
    fs::create_dir(&project).unwrap();
    fs::create_dir(&another).unwrap();
    let body = "Orchard production release requires a signed tag.";
    success(runfrom(
        at,
        Some(&project),
        &["memory", "add", "--project"],
        Some(body),
    ));
    success(runfrom(
        at,
        Some(&another),
        &["memory", "add", "--project"],
        Some("Orchard production release ignores signatures."),
    ));
    let before = success(run(at, &["memory", "list", "--json"], None));

    assert_eq!(
        opening(at, &project, "Orchard production release", false),
        ""
    );
    assert_eq!(
        opening(at, &project, "Orchard accounting invoice export", true),
        ""
    );
    assert_eq!(opening(at, &project, "what is this", true), "");
    assert_eq!(opening(at, &project, "Orchard, Orchard", true), "");
    assert_eq!(
        opening(at, &project, "/deploy Orchard production release", true),
        ""
    );
    let result = opening(at, &project, "Orchard production release", true);
    let (_, payload) = result.trim().split_once('\n').expect(&result);
    let payload: Value = serde_json::from_str(payload).unwrap();
    assert_eq!(payload.as_array().unwrap().len(), 1);
    assert_eq!(payload[0]["id"], 1);
    assert_eq!(payload[0]["excerpt"], body);
    assert_eq!(payload[0]["abridged"], false);
    assert!(result.len() <= 1024);
    assert_eq!(
        success(run(at, &["memory", "list", "--json"], None)),
        before
    );
}
