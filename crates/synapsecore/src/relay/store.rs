use crate::backend::{EventDraft, Level};
use crate::relay::{AgentView, ChannelView, Message, MessageKind, Registration, WorkerView};
use anyhow::{Context, Result};
use sqlx::SqlitePool;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// An agent heard from within this many seconds counts as reachable. A parked
/// `wait` refreshes its own timestamp while it blocks, so a live agent never
/// ages out and a dead one leaves the roster inside the window.
const LIVEWINDOW: i64 = 90;

/// Delivered history kept for the feed once every reader has consumed it.
const RETENTION: i64 = 10_000;

/// Absolute backlog bound. A lagging reader's unread messages are preserved past
/// [`RETENTION`], but never beyond this.
const MAXBACKLOG: i64 = 50_000;

/// The longest message the mesh carries. History is bounded by row count, so
/// without a bound on the row the bound on the table means nothing: one agent
/// pasting a build log into a broadcast is delivered into every reader's
/// context and kept for ten thousand messages.
const MAXMESSAGE: usize = 256 * 1024;

/// How long a roster row survives with nobody answering to it. A session that
/// closes forgets its own row; one that was killed cannot, and a name somebody
/// messaged once and nobody ever took is a row with no session to forget it.
/// Each also holds a read cursor, and the slowest cursor is what keeps delivered
/// messages from being pruned.
const GONE: i64 = 30 * 86400;

/// One roster row as the query returns it: name, role, status, progress note,
/// project, tool, whether it is a person, whether it registered, how many
/// channels it is in, and when it was last seen.
type AgentRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    i64,
    i64,
    i64,
    i64,
);

/// One worker row: name, role, status, process id, directory, log path,
/// restarts, whether it is kept alive, and the session supervising it.
type WorkerRow = (
    String,
    String,
    String,
    i64,
    String,
    String,
    i64,
    i64,
    i64,
    String,
);

#[derive(Clone)]
pub struct Mesh {
    pool: SqlitePool,
    _lock: Arc<File>,
}

impl Mesh {
    /// How many workers one session may run at once, as the machine has it.
    /// Lives here rather than being passed in so that every path that starts a
    /// worker — the `spawn` tool, `mux --team`, `relay team open` — is bounded
    /// by the same number without any of them having to remember to be.
    pub async fn maxworkers(&self) -> Result<usize> {
        crate::brain::settings::maxworkers(&self.pool).await
    }

    pub async fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::from(crate::database::open(path.as_ref()).await?)
    }

    /// Open only to report on the mesh. See [`crate::database::glance`].
    pub async fn glance(path: impl AsRef<Path>) -> Result<Self> {
        Self::from(crate::database::glance(path.as_ref()).await?)
    }

    /// The mesh over a store that is already open. One process asking for
    /// memory, the mesh, the vault, and skill receipts is asking about one file,
    /// and a pool apiece is four sets of connections, checks, and threads to
    /// reach the same tables.
    pub(crate) fn sharing(brain: &crate::brain::Brain) -> Result<Self> {
        Self::from(brain.handle())
    }

    fn from(opened: crate::database::Opened) -> Result<Self> {
        Ok(Self {
            pool: opened.pool,
            _lock: opened.lock,
        })
    }

    /// Join the mesh under a name, keeping the read cursor of an agent that is
    /// re-registering so it does not lose its backlog.
    pub async fn register(&self, registration: &Registration) -> Result<()> {
        let name = validname(&registration.name)?;
        let tip = self.tip().await?;
        sqlx::query(
            "INSERT INTO meshagent(name, role, capabilities, project, tool, human, cursor, registered, seen) \
             VALUES (?, ?, ?, ?, ?, ?, ?, 1, ?) \
             ON CONFLICT(name) DO UPDATE SET \
             role = excluded.role, capabilities = excluded.capabilities, \
             project = excluded.project, tool = excluded.tool, human = excluded.human, \
             registered = 1, seen = excluded.seen",
        )
        .bind(&name)
        .bind(&registration.role)
        .bind(&registration.capabilities)
        .bind(&registration.project)
        .bind(&registration.tool)
        .bind(i64::from(registration.human))
        .bind(tip)
        .bind(now()?)
        .execute(&self.pool)
        .await
        .context("could not join the mesh")?;
        logevent(
            &self.pool,
            EventDraft {
                source: "mesh".into(),
                project: registration.project.clone(),
                agent: name,
                kind: "agent.join".into(),
                message: format!("{} joined the mesh", registration.name),
                fields: serde_json::json!({
                    "role": registration.role,
                    "tool": registration.tool,
                    "human": registration.human,
                }),
                ..Default::default()
            },
        )
        .await;
        Ok(())
    }

    /// Create a placeholder row so a direct message addressed to an agent that
    /// has not registered yet is still delivered once it does. The cursor is
    /// seeded to the current tip, captured before the triggering message is
    /// written, and `register` preserves it on conflict.
    pub async fn placeholder(&self, name: &str) -> Result<()> {
        let tip = self.tip().await?;
        sqlx::query(
            "INSERT OR IGNORE INTO meshagent(name, cursor, registered, seen) VALUES (?, ?, 0, ?)",
        )
        .bind(name)
        .bind(tip)
        .bind(now()?)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Prove this agent's process is alive and looping. Every tool call does
    /// this, as does a parked `wait` while it blocks.
    pub async fn touch(&self, name: &str) -> Result<()> {
        sqlx::query("UPDATE meshagent SET seen = ? WHERE name = ?")
            .bind(now()?)
            .bind(name)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Record a work state, and what the agent is doing in it. `None` leaves any
    /// existing note alone: an agent that reports `working` twice without saying
    /// more has not stopped doing the thing it described the first time, and
    /// blanking the note there would lose the only detail on the roster.
    pub async fn setstatus(&self, name: &str, status: &str, note: Option<&str>) -> Result<()> {
        self.placeholder(name).await?;
        sqlx::query(
            "UPDATE meshagent SET status = ?, note = COALESCE(?, note), seen = ? WHERE name = ?",
        )
        .bind(status)
        .bind(note)
        .bind(now()?)
        .bind(name)
        .execute(&self.pool)
        .await?;
        let project =
            sqlx::query_scalar::<_, String>("SELECT project FROM meshagent WHERE name = ?")
                .bind(name)
                .fetch_optional(&self.pool)
                .await
                .ok()
                .flatten()
                .unwrap_or_default();
        let level = if matches!(status, "failed" | "blocked" | "error" | "crashed") {
            Level::Error
        } else {
            Level::Info
        };
        logevent(
            &self.pool,
            EventDraft {
                source: "mesh".into(),
                project,
                agent: name.into(),
                level,
                kind: "agent.status".into(),
                message: format!("{name} is {status}"),
                fields: serde_json::json!({ "status": status, "note": note }),
                ..Default::default()
            },
        )
        .await;
        Ok(())
    }

    /// The state an agent last reported and the note it gave with it.
    pub async fn statusof(&self, name: &str) -> Result<(String, String)> {
        Ok(sqlx::query_as::<_, (String, String)>(
            "SELECT status, note FROM meshagent WHERE name = ?",
        )
        .bind(name)
        .fetch_optional(&self.pool)
        .await?
        .unwrap_or_default())
    }

    pub async fn insert(
        &self,
        sender: &str,
        kind: MessageKind,
        target: Option<&str>,
        body: &str,
    ) -> Result<i64> {
        anyhow::ensure!(!body.trim().is_empty(), "a message cannot be empty");
        anyhow::ensure!(
            body.len() <= MAXMESSAGE,
            "a message cannot be longer than {} KB; write the result to a file and send its path",
            MAXMESSAGE / 1024
        );
        let id = sqlx::query(
            "INSERT INTO meshmessage(sender, kind, target, body, created) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(sender)
        .bind(kind.value())
        .bind(target)
        .bind(body)
        .bind(now()?)
        .execute(&self.pool)
        .await
        .context("could not post to the mesh")?
        .last_insert_rowid();
        self.prune().await?;
        let project =
            sqlx::query_scalar::<_, String>("SELECT project FROM meshagent WHERE name = ?")
                .bind(sender)
                .fetch_optional(&self.pool)
                .await
                .ok()
                .flatten()
                .unwrap_or_default();
        logevent(
            &self.pool,
            EventDraft {
                source: "mesh".into(),
                project,
                agent: sender.into(),
                kind: "mesh.message".into(),
                message: format!("{sender} sent a {} message", kind.value()),
                fields: serde_json::json!({
                    "message": id,
                    "kind": kind.value(),
                    "target": target,
                }),
                ..Default::default()
            },
        )
        .await;
        Ok(id)
    }

    /// Messages addressed to `name` beyond its read cursor. Reading the cursor
    /// and scanning happen in one statement, so a concurrent acknowledgement
    /// cannot interleave between them.
    pub async fn pending(&self, name: &str) -> Result<Vec<Message>> {
        sqlx::query_as::<_, Message>(
            "SELECT id, sender, kind, target, body, created FROM meshmessage \
             WHERE id > COALESCE((SELECT cursor FROM meshagent WHERE name = ?1), 0) \
             AND sender != ?1 AND (\
             (kind = 'direct' AND target = ?1) OR kind = 'broadcast' OR \
             (kind = 'channel' AND target IN (SELECT channel FROM meshsub WHERE agent = ?1))) \
             ORDER BY id ASC",
        )
        .bind(name)
        .fetch_all(&self.pool)
        .await
        .context("could not read the mesh inbox")
    }

    /// Confirm delivery up to `id`, advancing the read cursor monotonically so a
    /// stale acknowledgement can never rewind it and replay consumed history.
    pub async fn ack(&self, name: &str, id: i64) -> Result<()> {
        sqlx::query("UPDATE meshagent SET cursor = MAX(cursor, ?), seen = ? WHERE name = ?")
            .bind(id)
            .bind(now()?)
            .bind(name)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn subscribe(&self, agent: &str, channel: &str) -> Result<()> {
        let channel = validname(channel)?;
        sqlx::query("INSERT OR IGNORE INTO meshsub(agent, channel) VALUES (?, ?)")
            .bind(agent)
            .bind(&channel)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn unsubscribe(&self, agent: &str, channel: &str) -> Result<()> {
        sqlx::query("DELETE FROM meshsub WHERE agent = ? AND channel = ?")
            .bind(agent)
            .bind(channel)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn subscriptions(&self, agent: &str) -> Result<Vec<String>> {
        sqlx::query_scalar("SELECT channel FROM meshsub WHERE agent = ? ORDER BY channel")
            .bind(agent)
            .fetch_all(&self.pool)
            .await
            .map_err(Into::into)
    }

    pub async fn channels(&self) -> Result<Vec<ChannelView>> {
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT channel, COUNT(*) FROM meshsub GROUP BY channel ORDER BY channel",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(channel, subscribers)| ChannelView {
                channel,
                subscribers,
            })
            .collect())
    }

    pub async fn agents(&self) -> Result<Vec<AgentView>> {
        let horizon = now()? - LIVEWINDOW;
        // People first: an agent reading the roster to find someone to ask
        // should not have to scan past a dozen workers to find them.
        let rows: Vec<AgentRow> = sqlx::query_as(
            "SELECT a.name, a.role, a.status, a.note, a.project, a.tool, a.human, a.registered, \
             (SELECT COUNT(*) FROM meshsub s WHERE s.agent = a.name), a.seen \
             FROM meshagent a ORDER BY a.human DESC, a.registered DESC, a.name ASC",
        )
        .fetch_all(&self.pool)
        .await
        .context("could not read the mesh roster")?;
        Ok(rows
            .into_iter()
            .map(
                |(name, role, status, note, project, tool, human, registered, channels, seen)| {
                    AgentView {
                        name,
                        role,
                        status,
                        note,
                        project,
                        tool,
                        human: human != 0,
                        registered: registered != 0,
                        // A placeholder is stamped with the moment it was
                        // created, so recency alone would report a name nobody
                        // has ever answered to as reachable. Never report a
                        // connection that is not there.
                        online: registered != 0 && seen > horizon,
                        channels,
                        seen,
                    }
                },
            )
            .collect())
    }

    /// Forget every agent nobody has answered to in [`GONE`], returning how
    /// many went. Their subscriptions go with them; their messages stay.
    pub async fn retire(&self) -> Result<u64> {
        let before = now()? - GONE;
        sqlx::query(
            "DELETE FROM meshsub WHERE agent IN (SELECT name FROM meshagent WHERE seen < ?)",
        )
        .bind(before)
        .execute(&self.pool)
        .await?;
        Ok(sqlx::query("DELETE FROM meshagent WHERE seen < ?")
            .bind(before)
            .execute(&self.pool)
            .await?
            .rows_affected())
    }

    /// Forget an agent that has left, so a session that ended stops appearing on
    /// the roster. Its subscriptions go with it; its messages stay in the feed.
    pub async fn forget(&self, name: &str) -> Result<()> {
        sqlx::query("DELETE FROM meshsub WHERE agent = ?")
            .bind(name)
            .execute(&self.pool)
            .await?;
        sqlx::query("DELETE FROM meshagent WHERE name = ?")
            .bind(name)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Messages after `id` in ascending order; the most recent `limit` when `id`
    /// is zero or negative.
    pub async fn feed(&self, id: i64, limit: i64) -> Result<Vec<Message>> {
        if id <= 0 {
            return sqlx::query_as::<_, Message>(
                "SELECT id, sender, kind, target, body, created FROM meshmessage \
                 WHERE id > (SELECT COALESCE(MAX(id), 0) - ? FROM meshmessage) ORDER BY id ASC",
            )
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(Into::into);
        }
        sqlx::query_as::<_, Message>(
            "SELECT id, sender, kind, target, body, created FROM meshmessage \
             WHERE id > ? ORDER BY id ASC LIMIT ?",
        )
        .bind(id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(Into::into)
    }

    pub async fn saveworker(&self, worker: &WorkerRecord) -> Result<()> {
        sqlx::query(
            "INSERT INTO meshworker(name, role, program, arguments, directory, keepalive, \
             session, supervisor, host, process, log, status, restarts, created) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?, 'starting', 0, ?) \
             ON CONFLICT(name) DO UPDATE SET \
             role = excluded.role, program = excluded.program, arguments = excluded.arguments, \
             directory = excluded.directory, keepalive = excluded.keepalive, \
             session = excluded.session, supervisor = excluded.supervisor, host = excluded.host, \
             log = excluded.log",
        )
        .bind(&worker.name)
        .bind(&worker.role)
        .bind(&worker.program)
        .bind(serde_json::to_string(&worker.arguments)?)
        .bind(&worker.directory)
        .bind(worker.keepalive as i64)
        .bind(&worker.session)
        .bind(worker.supervisor as i64)
        .bind(&worker.host)
        .bind(&worker.log)
        .bind(now()?)
        .execute(&self.pool)
        .await
        .context("could not record the worker")?;
        logevent(
            &self.pool,
            EventDraft {
                source: "worker".into(),
                agent: worker.name.clone(),
                session: worker.session.clone().unwrap_or_default(),
                kind: "worker.start".into(),
                message: format!("{} started", worker.name),
                fields: serde_json::json!({
                    "role": worker.role,
                    "keepalive": worker.keepalive,
                    "supervisor": worker.supervisor,
                }),
                ..Default::default()
            },
        )
        .await;
        Ok(())
    }

    pub async fn workerstate(
        &self,
        name: &str,
        status: &str,
        process: u32,
        restarts: i64,
    ) -> Result<()> {
        sqlx::query("UPDATE meshworker SET status = ?, process = ?, restarts = ? WHERE name = ?")
            .bind(status)
            .bind(process as i64)
            .bind(restarts)
            .bind(name)
            .execute(&self.pool)
            .await?;
        let level = if matches!(status, "failed" | "error" | "crashed") {
            Level::Error
        } else {
            Level::Info
        };
        logevent(
            &self.pool,
            EventDraft {
                source: "worker".into(),
                agent: name.into(),
                level,
                kind: "worker.status".into(),
                message: format!("{name} is {status}"),
                fields: serde_json::json!({
                    "status": status,
                    "process": process,
                    "restarts": restarts,
                }),
                ..Default::default()
            },
        )
        .await;
        Ok(())
    }

    pub async fn deleteworker(&self, name: &str) -> Result<()> {
        let deleted = sqlx::query("DELETE FROM meshworker WHERE name = ?")
            .bind(name)
            .execute(&self.pool)
            .await?
            .rows_affected();
        if deleted > 0 {
            logevent(
                &self.pool,
                EventDraft {
                    source: "worker".into(),
                    agent: name.into(),
                    kind: "worker.stop".into(),
                    message: format!("{name} stopped"),
                    ..Default::default()
                },
            )
            .await;
        }
        Ok(())
    }

    pub async fn workers(&self) -> Result<Vec<WorkerView>> {
        let rows: Vec<WorkerRow> = sqlx::query_as(
            "SELECT name, role, status, process, directory, log, restarts, keepalive, \
             supervisor, host FROM meshworker ORDER BY name",
        )
        .fetch_all(&self.pool)
        .await
        .context("could not read the worker list")?;
        Ok(rows
            .into_iter()
            .map(
                |(
                    name,
                    role,
                    status,
                    process,
                    directory,
                    log,
                    restarts,
                    keepalive,
                    supervisor,
                    host,
                )| {
                    WorkerView {
                        name,
                        role,
                        status,
                        process: process as u32,
                        restarts,
                        keepalive: keepalive != 0,
                        directory,
                        log,
                        supervisor: supervisor as u32,
                        host,
                    }
                },
            )
            .collect())
    }

    pub async fn worker(&self, name: &str) -> Result<Option<WorkerView>> {
        Ok(self
            .workers()
            .await?
            .into_iter()
            .find(|worker| worker.name == name))
    }

    async fn tip(&self) -> Result<i64> {
        sqlx::query_scalar("SELECT COALESCE(MAX(id), 0) FROM meshmessage")
            .fetch_one(&self.pool)
            .await
            .map_err(Into::into)
    }

    /// Trim delivered history. Nothing above the slowest reader's cursor is
    /// touched, so unread messages survive past the feed retention, except that
    /// [`MAXBACKLOG`] is a hard bound: when it forces the floor past a cursor,
    /// that cursor moves up with it so the next drain is consistent.
    async fn prune(&self) -> Result<()> {
        let tip = self.tip().await?;
        if tip <= RETENTION {
            return Ok(());
        }
        let slowest: Option<i64> =
            sqlx::query_scalar("SELECT MIN(cursor) FROM meshagent WHERE registered = 1")
                .fetch_one(&self.pool)
                .await?;
        let floor = prunefloor(tip, slowest);
        if floor <= 0 {
            return Ok(());
        }
        sqlx::query("UPDATE meshagent SET cursor = ? WHERE cursor < ?")
            .bind(floor)
            .bind(floor)
            .execute(&self.pool)
            .await?;
        sqlx::query("DELETE FROM meshmessage WHERE id <= ?")
            .bind(floor)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

async fn logevent(pool: &SqlitePool, draft: EventDraft) {
    let _ = crate::backend::recordpool(pool, draft).await;
}

/// A background worker as persisted, so the roster survives the session that
/// started it and `synapse relay ps` can report on it.
pub struct WorkerRecord {
    pub name: String,
    pub role: String,
    pub program: String,
    pub arguments: Vec<String>,
    pub directory: String,
    pub keepalive: bool,
    pub session: Option<String>,
    pub supervisor: u32,
    /// [`crate::relay::process::host`] of the supervisor.
    pub host: String,
    pub log: String,
}

/// Highest message id safe to delete: everything the slowest reader has
/// consumed, keeping at least [`RETENTION`] rows for the feed, but never letting
/// the backlog exceed [`MAXBACKLOG`].
fn prunefloor(tip: i64, slowest: Option<i64>) -> i64 {
    let retention = tip - RETENTION;
    let soft = slowest.map_or(retention, |cursor| retention.min(cursor));
    soft.max(tip - MAXBACKLOG)
}

/// Agent, channel, and worker names address rows, appear in prompts, and become
/// the name of a log file, so they stay short, printable, free of the
/// whitespace that would break a roster line, and free of anything a path could
/// read as a separator.
pub(crate) fn validname(value: &str) -> Result<String> {
    let value = value.trim();
    anyhow::ensure!(!value.is_empty(), "a name cannot be empty");
    anyhow::ensure!(
        value.len() <= 64,
        "a name cannot be longer than 64 characters"
    );
    anyhow::ensure!(
        value
            .chars()
            .all(|item| item.is_ascii_alphanumeric() || matches!(item, '-' | '.' | '_')),
        "a name may only contain letters, digits, dashes, dots, and underscores"
    );
    // Which also rules out `.` and `..`, names a filesystem already means
    // something by, and leaves every name something a person can read aloud.
    anyhow::ensure!(
        value.starts_with(|item: char| item.is_ascii_alphanumeric()),
        "a name has to start with a letter or a digit"
    );
    Ok(value.to_owned())
}

fn now() -> Result<i64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("system clock is before the Unix epoch")?
        .as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn mesh() -> (Mesh, tempfile::TempDir) {
        let directory = tempfile::tempdir().unwrap();
        let mesh = Mesh::open(directory.path().join("brain.db")).await.unwrap();
        (mesh, directory)
    }

    fn registration(name: &str) -> Registration {
        Registration {
            name: name.to_owned(),
            role: "worker".to_owned(),
            ..Registration::default()
        }
    }

    #[tokio::test]
    async fn a_message_the_size_of_a_log_is_refused() {
        let (mesh, _directory) = mesh().await;
        let fits = "x".repeat(MAXMESSAGE);
        mesh.insert("lead", MessageKind::Broadcast, None, &fits)
            .await
            .unwrap();
        let error = mesh
            .insert("lead", MessageKind::Broadcast, None, &format!("{fits}x"))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("cannot be longer"), "{error}");
    }

    #[tokio::test]
    async fn a_roster_row_nobody_has_answered_to_in_a_month_is_retired() {
        let (mesh, _directory) = mesh().await;
        for name in ["killed", "current"] {
            mesh.register(&registration(name)).await.unwrap();
            mesh.subscribe(name, "build").await.unwrap();
        }
        mesh.placeholder("nobody").await.unwrap();
        mesh.placeholder("expected").await.unwrap();
        sqlx::query("UPDATE meshagent SET seen = ? WHERE name IN ('killed', 'nobody')")
            .bind(now().unwrap() - GONE - 1)
            .execute(&mesh.pool)
            .await
            .unwrap();

        assert_eq!(mesh.retire().await.unwrap(), 2);

        let names: Vec<String> = sqlx::query_scalar("SELECT name FROM meshagent ORDER BY name")
            .fetch_all(&mesh.pool)
            .await
            .unwrap();
        assert_eq!(names, ["current", "expected"]);
        let subscribed: Vec<String> = sqlx::query_scalar("SELECT agent FROM meshsub")
            .fetch_all(&mesh.pool)
            .await
            .unwrap();
        assert_eq!(
            subscribed,
            ["current"],
            "a retired agent's seats go with it"
        );
    }

    #[tokio::test]
    async fn a_direct_message_sent_before_registration_still_arrives() {
        let (mesh, _directory) = mesh().await;
        mesh.placeholder("backend").await.unwrap();
        mesh.insert(
            "lead",
            MessageKind::Direct,
            Some("backend"),
            "build the api",
        )
        .await
        .unwrap();

        mesh.register(&registration("backend")).await.unwrap();

        let pending = mesh.pending("backend").await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].body, "build the api");
    }

    #[tokio::test]
    async fn a_newcomer_does_not_replay_earlier_broadcasts() {
        let (mesh, _directory) = mesh().await;
        mesh.insert("lead", MessageKind::Broadcast, None, "standup")
            .await
            .unwrap();

        mesh.register(&registration("late")).await.unwrap();

        assert!(mesh.pending("late").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_unacknowledged_drain_is_redelivered_until_it_is_acknowledged() {
        let (mesh, _directory) = mesh().await;
        mesh.register(&registration("backend")).await.unwrap();
        mesh.insert("lead", MessageKind::Direct, Some("backend"), "ship it")
            .await
            .unwrap();

        let first = mesh.pending("backend").await.unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(mesh.pending("backend").await.unwrap().len(), 1);

        mesh.ack("backend", first[0].id).await.unwrap();
        assert!(mesh.pending("backend").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_stale_acknowledgement_never_replays_consumed_history() {
        let (mesh, _directory) = mesh().await;
        mesh.register(&registration("backend")).await.unwrap();
        mesh.insert("lead", MessageKind::Direct, Some("backend"), "one")
            .await
            .unwrap();
        let second = mesh
            .insert("lead", MessageKind::Direct, Some("backend"), "two")
            .await
            .unwrap();

        mesh.ack("backend", second).await.unwrap();
        mesh.ack("backend", 1).await.unwrap();

        assert!(mesh.pending("backend").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn channel_posts_only_reach_subscribers() {
        let (mesh, _directory) = mesh().await;
        mesh.register(&registration("backend")).await.unwrap();
        mesh.register(&registration("frontend")).await.unwrap();
        mesh.subscribe("backend", "devops").await.unwrap();
        mesh.insert("lead", MessageKind::Channel, Some("devops"), "deploy")
            .await
            .unwrap();

        assert_eq!(mesh.pending("backend").await.unwrap().len(), 1);
        assert!(mesh.pending("frontend").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn re_registering_keeps_the_read_cursor() {
        let (mesh, _directory) = mesh().await;
        mesh.register(&registration("backend")).await.unwrap();
        let id = mesh
            .insert("lead", MessageKind::Direct, Some("backend"), "queued")
            .await
            .unwrap();

        mesh.register(&registration("backend")).await.unwrap();

        let pending = mesh.pending("backend").await.unwrap();
        assert_eq!(pending.len(), 1, "a reconnect must not skip unread work");
        assert_eq!(pending[0].id, id);
    }

    #[tokio::test]
    async fn leaving_the_mesh_clears_the_roster_row_and_its_channels() {
        let (mesh, _directory) = mesh().await;
        mesh.register(&registration("backend")).await.unwrap();
        mesh.subscribe("backend", "devops").await.unwrap();

        mesh.forget("backend").await.unwrap();

        assert!(mesh.agents().await.unwrap().is_empty());
        assert!(mesh.channels().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_sender_never_receives_its_own_broadcast() {
        let (mesh, _directory) = mesh().await;
        mesh.register(&registration("lead")).await.unwrap();
        mesh.insert("lead", MessageKind::Broadcast, None, "standup")
            .await
            .unwrap();

        assert!(mesh.pending("lead").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn agent_activity_is_written_to_the_event_ledger() {
        let (mesh, _directory) = mesh().await;
        mesh.register(&registration("lead")).await.unwrap();
        mesh.setstatus("lead", "working", Some("shipping"))
            .await
            .unwrap();
        mesh.insert("lead", MessageKind::Broadcast, None, "standup")
            .await
            .unwrap();

        let kinds: Vec<String> =
            sqlx::query_scalar("SELECT kind FROM event WHERE source = 'mesh' ORDER BY id")
                .fetch_all(&mesh.pool)
                .await
                .unwrap();
        assert_eq!(kinds, ["agent.join", "agent.status", "mesh.message"]);
    }

    #[tokio::test]
    async fn a_person_is_listed_before_the_agents_and_marked_as_one() {
        let (mesh, _directory) = mesh().await;
        mesh.register(&registration("zulu")).await.unwrap();
        mesh.register(&Registration {
            name: "wess".to_owned(),
            role: "human".to_owned(),
            human: true,
            ..Registration::default()
        })
        .await
        .unwrap();

        let roster = mesh.agents().await.unwrap();

        assert_eq!(
            roster[0].name, "wess",
            "an agent scanning for someone to ask should find them first"
        );
        assert!(roster[0].human);
        assert!(!roster[1].human, "a tool that registers is never a person");
    }

    /// A placeholder is stamped with the moment it was created, so recency
    /// alone would report a name nobody has ever answered to as reachable.
    #[tokio::test]
    async fn a_name_nobody_has_answered_to_is_never_reported_as_online() {
        let (mesh, _directory) = mesh().await;
        mesh.placeholder("typo").await.unwrap();

        let roster = mesh.agents().await.unwrap();

        assert_eq!(roster.len(), 1);
        assert!(!roster[0].registered);
        assert!(
            !roster[0].online,
            "never report a connection that is not there"
        );
    }

    #[test]
    fn the_prune_floor_respects_cursors_up_to_the_hard_cap() {
        assert_eq!(prunefloor(20_000, Some(20_000)), 20_000 - RETENTION);
        assert_eq!(prunefloor(20_000, None), 20_000 - RETENTION);
        assert_eq!(prunefloor(20_000, Some(5)), 5);
        assert_eq!(prunefloor(100_000, Some(5)), 100_000 - MAXBACKLOG);
    }

    #[test]
    fn names_that_would_break_a_roster_line_are_refused() {
        assert!(validname("frontend").is_ok());
        assert!(validname("build-2.a_b").is_ok());
        assert!(validname("  ").is_err());
        assert!(validname("two words").is_err());
        assert!(validname(&"x".repeat(65)).is_err());
    }

    /// The same name becomes a log file and a config file, so anything a path
    /// would read as a separator, or already means something by, is refused
    /// before it is written rather than after.
    #[test]
    fn names_that_would_reach_outside_the_workers_folder_are_refused() {
        for bad in ["../escape", "a/b", "..", ".", "./x", ".hidden", "a\\b"] {
            assert!(validname(bad).is_err(), "`{bad}` should be refused");
        }
    }
}
