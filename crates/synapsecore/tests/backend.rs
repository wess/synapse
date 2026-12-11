use serde_json::json;
use std::path::Path;
use std::process::Command;
use synapsecore::backend::{
    Backend, Decision, EventDraft, EventFilter, Level, RunStatus, StepStatus,
};

async fn backend() -> (tempfile::TempDir, Backend) {
    let folder = tempfile::tempdir().unwrap();
    let backend = Backend::open(folder.path().join("brain.db")).await.unwrap();
    (folder, backend)
}

#[tokio::test]
async fn events_are_redacted_filtered_and_cursor_readable() {
    let (_folder, backend) = backend().await;
    let first = backend
        .record(EventDraft {
            source: "harness".to_owned(),
            project: "/work".to_owned(),
            agent: "builder".to_owned(),
            level: Level::Info,
            kind: "tool.start".to_owned(),
            message: "starting TOKEN=secret-value".to_owned(),
            fields: json!({"authorization": "Bearer abcdefghijklmnopqrstuvwxyz"}),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(first.message.contains("[redacted]"));
    assert!(!first.fields.contains("abcdefghijklmnopqrstuvwxyz"));

    let second = backend
        .record(EventDraft {
            source: "worker".to_owned(),
            project: "/work".to_owned(),
            agent: "reviewer".to_owned(),
            level: Level::Error,
            kind: "worker.exit".to_owned(),
            message: "process failed".to_owned(),
            ..Default::default()
        })
        .await
        .unwrap();
    let rows = backend
        .events(&EventFilter {
            after: first.id,
            project: Some("/work".to_owned()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(rows, [second]);
}

#[tokio::test]
async fn runs_steps_artifacts_replay_and_evaluations_share_identity() {
    let (folder, backend) = backend().await;
    let run = backend
        .createrun("/work", "test", json!({"task": "build"}))
        .await
        .unwrap();
    let step = backend
        .addstep(&run.id, "compile", json!({}))
        .await
        .unwrap();
    backend
        .updatestep(step.id, StepStatus::Running, "", "")
        .await
        .unwrap();
    backend
        .updatestep(step.id, StepStatus::Succeeded, "clean", "")
        .await
        .unwrap();
    backend
        .updaterun(&run.id, RunStatus::Succeeded, "done", "")
        .await
        .unwrap();

    let artifact = backend
        .putartifact("TOKEN=secret-value", "report", "text/plain", b"result")
        .await
        .unwrap();
    assert!(artifact.name.contains("[redacted]"));
    assert!(
        backend
            .putartifact("secret", "report", "text/plain", b"TOKEN=secret-value")
            .await
            .is_err()
    );
    backend
        .attach(&run.id, &artifact.digest, "output")
        .await
        .unwrap();
    assert!(
        folder
            .path()
            .join("artifacts")
            .join(&artifact.digest[..2])
            .join(&artifact.digest)
            .is_file()
    );

    let replay = backend.replay(&run.id).await.unwrap();
    assert_eq!(replay.replayof, run.id);
    assert_ne!(replay.id, replay.replayof);
    let evaluation = backend
        .evaluate(&replay.replayof, "done", "done", 1.0, "matches")
        .await
        .unwrap();
    assert_eq!(evaluation.score, 1.0);
}

#[tokio::test]
async fn changes_forks_reviews_and_comments_keep_the_run_context() {
    let (_folder, backend) = backend().await;
    let run = backend
        .createrun("/work", "test", json!({"task": "build"}))
        .await
        .unwrap();
    let step = backend.addstep(&run.id, "edit", json!({})).await.unwrap();
    let change = backend
        .recordchange(
            &run.id,
            Some(step.id),
            "src/main.rs",
            "modify",
            "",
            "before",
            "after",
            "Handle the empty state",
        )
        .await
        .unwrap();
    assert_eq!(
        backend.changes(&run.id).await.unwrap(),
        std::slice::from_ref(&change)
    );

    let review = backend
        .submitreview(
            &run.id,
            "reviewer",
            "changes",
            "One issue remains",
            json!([{"name": "cargo test", "status": "passed"}]),
            "The empty branch is not covered.",
            json!(["Add a regression test"]),
        )
        .await
        .unwrap();
    let comment = backend
        .comment(
            &run.id,
            Some(review.id),
            "wess",
            "change",
            &change.id.to_string(),
            12,
            "Cover this branch.",
            None,
        )
        .await
        .unwrap();
    assert!(!comment.resolved);
    assert!(
        backend
            .resolvecomment(comment.id, true)
            .await
            .unwrap()
            .resolved
    );
    let other = backend.createrun("/work", "test", json!({})).await.unwrap();
    assert!(
        backend
            .comment(
                &other.id,
                Some(review.id),
                "reviewer",
                "run",
                "",
                0,
                "This review belongs elsewhere.",
                None,
            )
            .await
            .is_err()
    );
    assert!(
        backend
            .comment(
                &other.id,
                None,
                "reviewer",
                "run",
                "",
                0,
                "This parent belongs elsewhere.",
                Some(comment.id),
            )
            .await
            .is_err()
    );

    let fork = backend
        .forkrun(&run.id, "Try the smaller fix")
        .await
        .unwrap();
    assert_eq!(fork.parent, run.id);
    assert_eq!(fork.title, "Try the smaller fix");
    assert_eq!(fork.input, run.input);
}

#[tokio::test]
async fn a_run_bundle_round_trips_history_reviews_and_artifacts() {
    let (_folder, backend) = backend().await;
    let run = backend
        .createrun("project-one", "test", json!({"task": "build"}))
        .await
        .unwrap();
    backend
        .recordchange(
            &run.id,
            None,
            "src/main.rs",
            "modify",
            "",
            "before",
            "after",
            "Changed the entry point",
        )
        .await
        .unwrap();
    let review = backend
        .submitreview(
            &run.id,
            "reviewer",
            "approved",
            "Ready",
            json!([{"name": "test", "status": "passed"}]),
            "The change is bounded.",
            json!([]),
        )
        .await
        .unwrap();
    backend
        .comment(
            &run.id,
            Some(review.id),
            "wess",
            "file",
            "src/main.rs",
            1,
            "Keep this small.",
            None,
        )
        .await
        .unwrap();
    let artifact = backend
        .putartifact("report", "report", "text/plain", b"portable")
        .await
        .unwrap();
    backend
        .attach(&run.id, &artifact.digest, "output")
        .await
        .unwrap();

    let bundle = backend.exportbundle(&run.id).await.unwrap();
    let mut invalid = bundle.clone();
    invalid.changes[0].stepid = Some(999_999);
    let before = backend.runs(100).await.unwrap().len();
    assert!(backend.importbundle(invalid, None).await.is_err());
    assert_eq!(backend.runs(100).await.unwrap().len(), before);
    let imported = backend
        .importbundle(bundle, Some("project-two"))
        .await
        .unwrap();
    assert_eq!(imported.project, "project-two");
    assert_eq!(imported.replayof, run.id);
    assert_eq!(backend.changes(&imported.id).await.unwrap().len(), 1);
    assert_eq!(backend.reviews(&imported.id).await.unwrap().len(), 1);
    assert_eq!(backend.comments(&imported.id).await.unwrap().len(), 1);
    assert_eq!(
        backend.artifacts(&imported.id).await.unwrap()[0].digest,
        artifact.digest
    );
}

#[tokio::test]
async fn runners_and_previews_are_explicit_local_runtime_records() {
    let (_folder, backend) = backend().await;
    let run = backend
        .createrun("/work", "test", json!({"task": "preview"}))
        .await
        .unwrap();
    let runner = backend
        .putrunner(
            "studio-mac",
            "Studio Mac",
            "",
            json!(["shell", "preview"]),
            true,
        )
        .await
        .unwrap();
    assert_eq!(runner.status, "online");
    assert_eq!(
        backend.heartbeat(&runner.id, "busy").await.unwrap().status,
        "busy"
    );
    let preview = backend
        .putpreview(
            "preview-one",
            &run.id,
            &runner.id,
            "http://127.0.0.1:4000",
            "ready",
            0,
        )
        .await
        .unwrap();
    assert_eq!(backend.previews(&run.id).await.unwrap(), [preview]);
    assert!(
        backend
            .putpreview("bad", &run.id, &runner.id, "file:///tmp/site", "ready", 0,)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn runner_policy_never_crosses_capability_or_locality_filters() {
    let (_folder, backend) = backend().await;
    let run = backend
        .createrun("/work", "build", json!({"capabilities":["shell"]}))
        .await
        .unwrap();
    backend
        .putrunner("shell-local", "Shell local", "", json!(["shell"]), true)
        .await
        .unwrap();
    backend
        .putrunner(
            "preview-local",
            "Preview local",
            "",
            json!(["preview"]),
            true,
        )
        .await
        .unwrap();
    backend
        .putrunner(
            "shell-remote",
            "Shell remote",
            "https://runner.example.test",
            json!(["shell"]),
            false,
        )
        .await
        .unwrap();

    let selected = backend
        .selectrunner(&run.id, Some(true))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(selected.id, "shell-local");
    let decision = &backend.policydecisions(10).await.unwrap()[0];
    assert_eq!(decision.kind, "runner");
    assert_eq!(decision.context, "code");
    assert_eq!(decision.selected, "shell-local");
    assert_eq!(decision.mode, "baseline");

    let malformed = backend
        .createrun("/work", "build", json!({"capabilities":"shell"}))
        .await
        .unwrap();
    assert!(backend.selectrunner(&malformed.id, None).await.is_err());
}

#[tokio::test]
async fn checkpoints_restore_files_and_run_state_without_accepting_secrets() {
    let (folder, backend) = backend().await;
    let project = folder.path().join("project");
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(project.join("src/main.rs"), "fn main() {}\n").unwrap();
    let run = backend
        .createrun(project.to_str().unwrap(), "test", json!({}))
        .await
        .unwrap();
    backend
        .updaterun(&run.id, RunStatus::Running, "working", "")
        .await
        .unwrap();
    let checkpoint = backend
        .checkpoint(
            &run.id,
            &project,
            &["src/main.rs".into(), "src/new.rs".into()],
            "before edit",
            json!({"cursor": 3, "note": "TOKEN=secret-value"}),
        )
        .await
        .unwrap();
    assert!(!checkpoint.state.contains("secret-value"));

    std::fs::write(project.join("src/main.rs"), "broken\n").unwrap();
    std::fs::write(project.join("src/new.rs"), "also broken\n").unwrap();
    backend
        .updaterun(&run.id, RunStatus::Failed, "", "broken")
        .await
        .unwrap();
    let restored = backend.restorecheckpoint(&checkpoint.id).await.unwrap();
    assert!(restored.restored > 0);
    assert_eq!(
        std::fs::read_to_string(project.join("src/main.rs")).unwrap(),
        "fn main() {}\n"
    );
    assert!(!project.join("src/new.rs").exists());
    assert_eq!(
        backend.run(&run.id).await.unwrap().unwrap().status,
        RunStatus::Running
    );

    std::fs::write(project.join(".env"), "TOKEN=secret-value\n").unwrap();
    assert!(
        backend
            .checkpoint(&run.id, &project, &[".env".into()], "bad", json!({}))
            .await
            .is_err()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn checkpoint_restore_refuses_a_symlinked_output_parent() {
    use std::os::unix::fs::symlink;

    let (folder, backend) = backend().await;
    let project = folder.path().join("project");
    let outside = folder.path().join("outside");
    std::fs::create_dir_all(project.join("safe")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(project.join("safe/value.txt"), "before\n").unwrap();
    std::fs::write(outside.join("value.txt"), "outside\n").unwrap();
    let run = backend
        .createrun(project.to_str().unwrap(), "test", json!({}))
        .await
        .unwrap();
    let checkpoint = backend
        .checkpoint(
            &run.id,
            &project,
            &["safe/value.txt".into()],
            "safe",
            json!({}),
        )
        .await
        .unwrap();
    std::fs::remove_file(project.join("safe/value.txt")).unwrap();
    std::fs::remove_dir(project.join("safe")).unwrap();
    symlink(&outside, project.join("safe")).unwrap();

    assert!(backend.restorecheckpoint(&checkpoint.id).await.is_err());
    assert_eq!(
        std::fs::read_to_string(outside.join("value.txt")).unwrap(),
        "outside\n"
    );
}

#[tokio::test]
async fn a_run_can_receive_an_isolated_git_worktree() {
    let (folder, backend) = backend().await;
    let project = folder.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    git(&project, &["init"]);
    git(&project, &["config", "core.autocrlf", "false"]);
    git(&project, &["config", "user.email", "test@example.test"]);
    git(&project, &["config", "user.name", "Test"]);
    std::fs::write(project.join("README.md"), "root\n").unwrap();
    git(&project, &["add", "README.md"]);
    git(&project, &["commit", "-m", "Initial"]);
    let run = backend
        .createrun(project.to_str().unwrap(), "test", json!({}))
        .await
        .unwrap();
    let workspace = backend
        .createworkspace(&run.id, &project, None)
        .await
        .unwrap();
    assert_eq!(workspace.status, "ready");
    assert_eq!(
        std::fs::read_to_string(Path::new(&workspace.path).join("README.md")).unwrap(),
        "root\n"
    );
    std::fs::write(Path::new(&workspace.path).join("README.md"), "worker\n").unwrap();
    assert_eq!(
        std::fs::read_to_string(project.join("README.md")).unwrap(),
        "root\n"
    );
    let merged = backend.mergeworkspace(&run.id).await.unwrap();
    assert_eq!(merged.status, "merged");
    assert_eq!(
        std::fs::read_to_string(project.join("README.md")).unwrap(),
        "worker\n"
    );
    assert_eq!(backend.checkpoints(&run.id).await.unwrap().len(), 1);
    assert_eq!(
        backend.changes(&run.id).await.unwrap()[0].operation,
        "modify"
    );
}

fn git(root: &Path, arguments: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(arguments)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
async fn capabilities_default_deny_and_digest_bind_approval() {
    let (_folder, backend) = backend().await;
    assert!(
        !backend
            .allowed("agent", "command", "cargo test", "v1")
            .await
            .unwrap()
    );
    backend
        .decide("agent", "command", "cargo test", Decision::Allow, "v1")
        .await
        .unwrap();
    assert!(
        backend
            .allowed("agent", "command", "cargo test", "v1")
            .await
            .unwrap()
    );
    assert!(
        !backend
            .allowed("agent", "command", "cargo test", "v2")
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn triggers_routes_and_selection_are_persisted() {
    let (_folder, backend) = backend().await;
    backend
        .puttrigger("nightly", "schedule", json!({"every": 86400}), 10)
        .await
        .unwrap();
    assert_eq!(backend.due(10).await.unwrap()[0].name, "nightly");
    backend.marktrigger("nightly", 20).await.unwrap();
    assert!(backend.due(10).await.unwrap().is_empty());

    backend
        .putroute("local", "http://127.0.0.1:11434", "default", 10, true)
        .await
        .unwrap();
    backend
        .putroute(
            "remote",
            "https://models.example.test",
            "fallback",
            20,
            false,
        )
        .await
        .unwrap();
    assert_eq!(
        backend.selectroute(Some(true)).await.unwrap().unwrap().name,
        "local"
    );
    assert!(
        backend
            .putroute("bad", "http://example.test", "", 0, false)
            .await
            .is_err()
    );
    assert!(
        backend
            .putroute("secret", "https://user:secret@example.test", "", 0, false)
            .await
            .is_err()
    );
    assert!(
        backend
            .putroute("fragment", "https://example.test/#token", "", 0, false)
            .await
            .is_err()
    );
    assert!(
        backend
            .putroute("query", "https://example.test/?token=secret", "", 0, false)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn runs_can_be_claimed_renewed_retried_and_cancelled() {
    let (_folder, backend) = backend().await;
    let run = backend
        .createrun("/work", "worker", json!({}))
        .await
        .unwrap();
    let claimed = backend.claim("worker-1", 30).await.unwrap().unwrap();
    assert_eq!(claimed.id, run.id);
    assert_eq!(claimed.status, RunStatus::Running);
    assert_eq!(claimed.attempts, 1);
    assert!(backend.renew(&run.id, "worker-1", 30).await.unwrap());
    backend
        .updaterun(&run.id, RunStatus::Failed, "", "failed")
        .await
        .unwrap();
    assert_eq!(
        backend.retry(&run.id).await.unwrap().status,
        RunStatus::Queued
    );
    assert_eq!(
        backend.cancel(&run.id).await.unwrap().status,
        RunStatus::Cancelled
    );
}

#[tokio::test]
async fn tick_creates_runs_and_artifacts_verify_on_read() {
    let (_folder, backend) = backend().await;
    backend
        .puttrigger(
            "scheduled",
            "schedule",
            json!({"project":"/work","harness":"test","input":{"task":"check"},"every":60}),
            100,
        )
        .await
        .unwrap();
    let runs = backend.tick(100).await.unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(
        backend.trigger("scheduled").await.unwrap().unwrap().next,
        160
    );
    let artifact = backend
        .putartifact("output", "result", "application/octet-stream", b"verified")
        .await
        .unwrap();
    backend
        .attach(&runs[0].id, &artifact.digest, "output")
        .await
        .unwrap();
    assert_eq!(
        backend.readartifact(&artifact.digest).await.unwrap(),
        b"verified"
    );
    assert_eq!(backend.artifacts(&runs[0].id).await.unwrap(), [artifact]);
}

#[tokio::test]
async fn artifact_reads_reject_files_that_grow_past_the_limit() {
    let (_folder, backend) = backend().await;
    let artifact = backend
        .putartifact("output", "result", "application/octet-stream", b"small")
        .await
        .unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&artifact.path)
        .unwrap()
        .set_len(128 * 1024 * 1024 + 1)
        .unwrap();

    let error = backend.readartifact(&artifact.digest).await.unwrap_err();
    assert!(error.to_string().contains("too large"));
}

#[tokio::test]
async fn artifact_reads_refuse_a_database_path_redirect() {
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

    let (folder, backend) = backend().await;
    let artifact = backend
        .putartifact("output", "result", "application/octet-stream", b"small")
        .await
        .unwrap();
    let outside = folder.path().join("outside");
    std::fs::write(&outside, "small").unwrap();
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(SqliteConnectOptions::new().filename(folder.path().join("brain.db")))
        .await
        .unwrap();
    sqlx::query("UPDATE artifact SET path=? WHERE digest=?")
        .bind(outside.display().to_string())
        .bind(&artifact.digest)
        .execute(&pool)
        .await
        .unwrap();

    assert!(backend.readartifact(&artifact.digest).await.is_err());
}

#[tokio::test]
async fn event_and_dependency_triggers_dispatch_once() {
    let (_folder, backend) = backend().await;
    backend
        .puttrigger(
            "on-failure",
            "event",
            json!({"eventkind":"worker.failed","project":"/work","harness":"repair"}),
            0,
        )
        .await
        .unwrap();
    backend
        .record(EventDraft {
            source: "worker".to_owned(),
            project: "/work".to_owned(),
            kind: "worker.failed".to_owned(),
            message: "failed".to_owned(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(backend.tick(100).await.unwrap().len(), 1);
    assert!(backend.tick(101).await.unwrap().is_empty());

    let parent = backend
        .createrun("/work", "build", json!({}))
        .await
        .unwrap();
    backend
        .updaterun(&parent.id, RunStatus::Succeeded, "done", "")
        .await
        .unwrap();
    backend
        .puttrigger(
            "after-build",
            "dependency",
            json!({"run":parent.id,"status":"succeeded","project":"/work","harness":"publish"}),
            0,
        )
        .await
        .unwrap();
    assert_eq!(backend.tick(102).await.unwrap().len(), 1);
    assert!(backend.tick(103).await.unwrap().is_empty());
}

#[tokio::test]
async fn concurrent_ticks_claim_one_trigger_once() {
    let (_folder, backend) = backend().await;
    backend
        .puttrigger("once", "schedule", json!({"harness":"test"}), 100)
        .await
        .unwrap();
    let left = backend.clone();
    let right = backend.clone();
    let (left, right) = tokio::join!(left.tick(100), right.tick(100));
    assert_eq!(left.unwrap().len() + right.unwrap().len(), 1);
    assert_eq!(backend.runs(10).await.unwrap().len(), 1);
}

#[tokio::test]
async fn routes_apply_the_configured_model_and_bound_chunked_responses() {
    let (_folder, routed) = backend().await;
    routed
        .putroute("adapter", "unix:///tmp/synapse-test.sock", "", 0, true)
        .await
        .unwrap();
    assert_eq!(
        routed.selectroute(Some(true)).await.unwrap().unwrap().name,
        "adapter"
    );
    let error = routed.callroute(Some(true), json!({})).await.unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Unix routes require a harness adapter")
    );
    assert!(routed.policydecisions(1).await.unwrap().is_empty());

    let (endpoint, received) = jsonserver();
    routed
        .putroute("local", &endpoint, "configured", 1, true)
        .await
        .unwrap();
    assert_eq!(
        routed
            .callroute(Some(true), json!({"prompt":"hello"}))
            .await
            .unwrap(),
        json!({"ok":true})
    );
    let request = received.recv().unwrap();
    assert!(request.contains("\"model\":\"configured\""));
    let decision = &routed.policydecisions(1).await.unwrap()[0];
    assert_eq!(decision.kind, "route");
    assert_eq!(decision.context, "default");
    assert_eq!(decision.baseline, "local");
    assert_eq!(decision.selected, "local");
    assert_eq!(decision.reward, Some(1.0));
    let error = routed.callroute(Some(false), json!({})).await.unwrap_err();
    assert!(error.to_string().contains("no route is available"));

    let (_folder, routed) = backend().await;
    let endpoint = oversizedserver();
    routed
        .putroute("large", &endpoint, "", 1, true)
        .await
        .unwrap();
    let error = routed.callroute(Some(true), json!({})).await.unwrap_err();
    assert!(error.to_string().contains("response is too large"));
    assert_eq!(
        routed.policydecisions(1).await.unwrap()[0].reward,
        Some(0.0)
    );
}

#[tokio::test]
async fn policy_learns_quietly_and_rolls_back_a_regression() {
    let (_folder, backend) = backend().await;
    let choices = vec!["baseline".to_owned(), "better".to_owned()];

    let first = backend.choose("route", "code", &choices, "").await.unwrap();
    assert_eq!(first.action, "baseline");
    let decision = first.decision.as_ref().unwrap();
    assert_eq!(decision.mode, "baseline");
    backend.rewarddecision(decision.id, 0.5, 10).await.unwrap();

    let mut learned = None;
    for _ in 0..120 {
        let choice = backend.choose("route", "code", &choices, "").await.unwrap();
        let reward = if choice.action == "better" { 1.0 } else { 0.5 };
        let decision = choice.decision.as_ref().unwrap();
        backend
            .rewarddecision(decision.id, reward, 10)
            .await
            .unwrap();
        if decision.mode == "learned" {
            learned = Some(choice);
            break;
        }
    }
    let learned = learned.expect("policy never gathered enough evidence");
    assert_eq!(learned.action, "better");

    for _ in 0..3 {
        let choice = backend.choose("route", "code", &choices, "").await.unwrap();
        let decision = choice.decision.as_ref().unwrap();
        assert_eq!(decision.mode, "learned");
        backend.rewarddecision(decision.id, 0.0, 10).await.unwrap();
    }
    let state = backend.policystates().await.unwrap().remove(0);
    assert_eq!(state.regressions, 1);
    assert!(state.disableduntil > state.updated);
    let fallback = backend.choose("route", "code", &choices, "").await.unwrap();
    assert_eq!(fallback.action, "baseline");
    assert_eq!(fallback.decision.unwrap().mode, "shadow");
}

#[tokio::test]
async fn policy_explores_at_the_retention_cap_with_concurrent_calls() {
    let (folder, backend) = backend().await;
    let db = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new().filename(folder.path().join("brain.db")),
    )
    .await
    .unwrap();
    sqlx::query(
        "WITH RECURSIVE rows(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM rows WHERE n<50000)
         INSERT INTO policydecision(kind,context,baseline,selected,recommendation,mode,created,updated)
         SELECT 'route','code','baseline','baseline','baseline','shadow',unixepoch(),unixepoch()
         FROM rows",
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO policyarm(kind,context,action,trials,reward,updated)
         VALUES('route','code','baseline',20,20,unixepoch())",
    )
    .execute(&db)
    .await
    .unwrap();

    let peer = Backend::open(folder.path().join("brain.db")).await.unwrap();
    let choices = ["baseline".to_owned(), "new".to_owned()];
    let (first, second) = tokio::join!(
        backend.choose("route", "code", &choices, ""),
        peer.choose("route", "code", &choices, ""),
    );
    let mut decisions = [
        first.unwrap().decision.unwrap(),
        second.unwrap().decision.unwrap(),
    ];
    decisions.sort_by_key(|decision| decision.id);
    assert_eq!(decisions[0].mode, "explore");
    assert_eq!(decisions[0].selected, "new");
    assert_eq!(decisions[1].mode, "shadow");
    assert_eq!(decisions[1].selected, "baseline");

    for _ in 0..18 {
        let choice = backend.choose("route", "code", &choices, "").await.unwrap();
        assert_eq!(choice.decision.unwrap().mode, "shadow");
    }
    let choice = backend.choose("route", "code", &choices, "").await.unwrap();
    assert_eq!(choice.decision.unwrap().mode, "explore");
    let retained: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM policydecision")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(retained, 50_000);
}

#[tokio::test]
async fn policy_context_is_bounded_classification_not_task_text() {
    let (_folder, backend) = backend().await;
    let secret = "TOKEN=never-store-this-value";
    let choice = backend
        .choose("route", secret, &["local".to_owned()], "")
        .await
        .unwrap();
    let decision = choice.decision.unwrap();
    assert_eq!(decision.context, "default");
    assert!(!serde_json::to_string(&decision).unwrap().contains(secret));
}

#[tokio::test]
async fn the_master_switch_restores_fallback_and_stops_outcome_collection() {
    let (_folder, backend) = backend().await;
    let choices = vec!["baseline".to_owned(), "other".to_owned()];
    backend.setadaptive(false).await.unwrap();

    let fallback = backend.choose("route", "code", &choices, "").await.unwrap();
    assert_eq!(fallback.action, "baseline");
    assert!(fallback.decision.is_none());
    assert!(backend.policydecisions(10).await.unwrap().is_empty());

    backend.setadaptive(true).await.unwrap();
    let observed = backend.choose("route", "code", &choices, "").await.unwrap();
    let id = observed.decision.unwrap().id;
    backend.rewarddecision(id, 0.5, 10).await.unwrap();

    backend.setadaptive(false).await.unwrap();
    let unchanged = backend.rewarddecision(id, 1.0, 20).await.unwrap();
    assert_eq!(unchanged.reward, Some(0.5));
    let arm = backend.policyarms().await.unwrap().remove(0);
    assert_eq!(arm.trials, 1);
    assert_eq!(arm.reward, 0.5);
}

#[tokio::test]
async fn a_late_revision_after_reset_updates_only_the_audit_trail() {
    let (_folder, backend) = backend().await;
    let choice = backend
        .choose("route", "code", &["local".to_owned()], "")
        .await
        .unwrap();
    let decision = choice.decision.unwrap();
    backend.rewarddecision(decision.id, 0.5, 10).await.unwrap();
    backend.resetpolicy("route", "code").await.unwrap();

    let revised = backend.rewarddecision(decision.id, 1.0, 20).await.unwrap();
    assert_eq!(revised.reward, Some(1.0));
    assert!(backend.policyarms().await.unwrap().is_empty());
    assert!(backend.policystates().await.unwrap().is_empty());
}

#[tokio::test]
async fn run_outcomes_train_observed_workers_without_a_prompt() {
    let (_folder, backend) = backend().await;
    let run = backend.createrun("/work", "test", json!({})).await.unwrap();
    backend.claim("worker-1", 30).await.unwrap().unwrap();
    backend
        .updaterun(&run.id, RunStatus::Succeeded, "done", "")
        .await
        .unwrap();
    let decision = &backend.policydecisions(1).await.unwrap()[0];
    assert_eq!(decision.mode, "observed");
    assert_eq!(decision.selected, "worker-1");
    assert_eq!(decision.reward, Some(0.75));

    backend
        .evaluate(&run.id, "done", "done", 1.0, "matched")
        .await
        .unwrap();
    let decision = &backend.policydecisions(1).await.unwrap()[0];
    assert_eq!(decision.reward, Some(1.0));
    let arm = &backend.policyarms().await.unwrap()[0];
    assert_eq!(arm.trials, 1);
    assert_eq!(arm.reward, 1.0);
}

#[tokio::test]
async fn a_late_terminal_update_keeps_the_evaluated_reward() {
    let (_folder, backend) = backend().await;
    let run = backend.createrun("/work", "test", json!({})).await.unwrap();
    backend.claim("worker-1", 30).await.unwrap().unwrap();
    backend
        .evaluate(&run.id, "done", "done", 1.0, "matched")
        .await
        .unwrap();
    backend
        .updaterun(&run.id, RunStatus::Succeeded, "done", "")
        .await
        .unwrap();
    assert_eq!(
        backend.policydecisions(1).await.unwrap()[0].reward,
        Some(1.0)
    );
}

fn jsonserver() -> (String, std::sync::mpsc::Receiver<String>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            let read = stream.read(&mut buffer).unwrap();
            request.extend_from_slice(&buffer[..read]);
            let Some(headers) = request.windows(4).position(|part| part == b"\r\n\r\n") else {
                continue;
            };
            let header = String::from_utf8_lossy(&request[..headers]);
            let length = header
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length: ")
                        .map(str::to_owned)
                })
                .and_then(|value| value.parse::<usize>().ok())
                .unwrap_or(0);
            if request.len() >= headers + 4 + length {
                break;
            }
        }
        send.send(String::from_utf8_lossy(&request).into_owned())
            .unwrap();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nContent-Type: application/json\r\n\r\n{\"ok\":true}")
            .unwrap();
    });
    (endpoint, receive)
}

fn oversizedserver() -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 4096];
        let _ = stream.read(&mut request);
        if stream
            .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: application/json\r\n\r\n")
            .is_err()
        {
            return;
        }
        let chunk = vec![b' '; 64 * 1024];
        for _ in 0..257 {
            if write!(stream, "{:x}\r\n", chunk.len()).is_err()
                || stream.write_all(&chunk).is_err()
                || stream.write_all(b"\r\n").is_err()
            {
                return;
            }
        }
        let _ = stream.write_all(b"0\r\n\r\n");
    });
    endpoint
}
