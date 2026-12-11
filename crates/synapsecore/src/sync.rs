//! Optional opaque sync between local stores.
//!
//! The server sees sealed operations and sequence numbers only; clients resolve
//! contents. Credentials are kept in the encrypted vault. No sync
//! configuration means fully local operation.

use crate::brain::{Brain, MemoryScope};
use anyhow::{Context, Result};
use synapsesync::correction::Operation;
use synapsesync::{
    Key, Op, PROTOCOL, PullRequest, PullResponse, PushRequest, PushResponse, Record, Scope, opid,
    seal,
};

mod correction;
mod pairing;
pub(crate) use pairing::{connect, copykey, disconnect};

pub const SERVER: &str = "sync.server";
// Legacy library configuration. New pairings put only an opaque account name
// in settings and never write these fields.
pub const TOKEN: &str = "sync.token";
pub const KEY: &str = "sync.key";
pub const CURSOR: &str = "sync.cursor";

/// How many operations to move in one request. The server's own ceiling is
/// higher; this keeps a first sync from building one enormous body.
const BATCH: u32 = 20;

const SHAREABLE: &str = "((meta.scope = 'global' AND meta.project = '') OR (meta.scope = 'project' AND meta.project != '' \
                         AND meta.project NOT GLOB '/*' AND meta.project NOT GLOB '?:*' \
                         AND substr(meta.project, 1, 1) != char(92)))";

pub struct Config {
    pub server: String,
    pub token: String,
    pub key: Key,
}

/// What a sync did, for a caller that wants to say so.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub pushed: usize,
    pub pulled: usize,
    pub applied: usize,
    /// Pulled operations that could not be opened, which is not an error —
    /// see `apply`.
    pub unreadable: usize,
}

/// Reads the configuration, or `None` when this machine syncs nowhere.
pub async fn configured(brain: &Brain) -> Result<Option<Config>> {
    if let Some(config) = pairing::configured(brain).await? {
        return Ok(Some(config));
    }
    let (Some(server), Some(token), Some(key)) = (
        brain.preference(SERVER).await?,
        brain.preference(TOKEN).await?,
        brain.preference(KEY).await?,
    ) else {
        return Ok(None);
    };
    let bytes = hex(&key).context("the sync key is not 32 bytes of hex")?;
    Ok(Some(Config {
        server: server.trim_end_matches('/').to_string(),
        token,
        key: Key::new(bytes),
    }))
}

fn hex(value: &str) -> Option<[u8; 32]> {
    let value = value.trim();
    if value.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, pair) in value.as_bytes().chunks(2).enumerate() {
        out[i] = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

fn scope(scope: MemoryScope) -> Scope {
    match scope {
        MemoryScope::Project => Scope::Project,
        MemoryScope::Global => Scope::Global,
    }
}

fn localscope(scope: Scope) -> MemoryScope {
    match scope {
        Scope::Project => MemoryScope::Project,
        Scope::Global => MemoryScope::Global,
    }
}

/// The identity of a memory, as the log understands it.
pub fn identity(
    body: &str,
    source: &str,
    memoryscope: MemoryScope,
    project: &str,
    created: i64,
) -> (String, Record) {
    let record = Record::Put {
        body: body.to_string(),
        source: source.to_string(),
        scope: scope(memoryscope),
        project: project.to_string(),
        created,
    };
    (opid(&record), record)
}

// ---- push ------------------------------------------------------------------

/// Gives every memory an identity, for memories that predate sync.
///
/// Runs before a push rather than at write time, so turning sync on works on a
/// store that has been in use for months. Idempotent: a memory that already has
/// a row keeps it, including whether it has been sent.
pub async fn identify(brain: &Brain) -> Result<usize> {
    let mut done = 0;
    let mut after = 0;
    loop {
        let mut tx = brain.pool().begin_with("BEGIN IMMEDIATE").await?;
        let rows = sqlx::query_as::<_, (i64, String, String, String, String, i64)>(&format!(
            "SELECT meta.memoryid, memory.body, memory.source, meta.scope, meta.project, memory.created \
             FROM memorymeta meta JOIN memory ON memory.rowid = meta.memoryid \
             WHERE meta.memoryid > ? AND {SHAREABLE} AND NOT EXISTS (\
               SELECT 1 FROM memorysync sync WHERE sync.memoryid = meta.memoryid\
             ) ORDER BY meta.memoryid LIMIT ?"
        ))
        .bind(after)
        .bind(i64::from(BATCH))
        .fetch_all(&mut *tx)
        .await
        .context("could not read memories to identify")?;
        if rows.is_empty() {
            return Ok(done);
        }
        for (id, body, source, scopename, project, created) in rows {
            after = id;
            let memoryscope = if scopename == "project" {
                MemoryScope::Project
            } else {
                MemoryScope::Global
            };
            let (id_hex, _) = identity(&body, &source, memoryscope, &project, created);
            // Identical memories in the same scope share one identity.
            let result = sqlx::query(
                "INSERT OR IGNORE INTO memorysync(memoryid, opid, pushed) VALUES (?, ?, 0)",
            )
            .bind(id)
            .bind(&id_hex)
            .execute(&mut *tx)
            .await
            .context("could not record a memory's identity")?;
            if result.rows_affected() > 0 {
                done += 1;
                correction::project(&mut tx, &id_hex).await?;
            }
        }
        tx.commit().await?;
    }
}

/// Sends everything this machine has not sent.
pub async fn push(brain: &Brain, config: &Config) -> Result<usize> {
    identify(brain).await?;
    let client = client()?;

    let mut sent = 0;
    loop {
        let rows = sqlx::query_as::<_, (i64, String, String, String, String, String, i64)>(&format!(
            "SELECT sync.memoryid, sync.opid, memory.body, memory.source, meta.scope, meta.project, memory.created \
             FROM memorysync sync \
             JOIN memorymeta meta ON meta.memoryid = sync.memoryid \
             JOIN memory ON memory.rowid = sync.memoryid \
             WHERE sync.pushed = 0 AND {SHAREABLE} ORDER BY sync.memoryid LIMIT ?1"
        ))
        .bind(BATCH as i64)
        .fetch_all(brain.pool())
        .await
        .context("could not read memories to send")?;
        if rows.is_empty() {
            break;
        }

        let mut ops = Vec::with_capacity(rows.len());
        let mut ids = Vec::with_capacity(rows.len());
        for (memoryid, opid_hex, body, source, scopename, project, created) in &rows {
            let memoryscope = if scopename == "project" {
                MemoryScope::Project
            } else {
                MemoryScope::Global
            };
            let (_, record) = identity(body, source, memoryscope, project, *created);
            let envelope =
                seal(&config.key, opid_hex, &record).context("could not seal a memory")?;
            ops.push(Op {
                opid: opid_hex.clone(),
                envelope,
            });
            ids.push(*memoryid);
        }

        let response: PushResponse = post(
            &client,
            config,
            "/push",
            &PushRequest {
                protocol: PROTOCOL,
                ops,
            },
        )
        .await?;
        sent += response.accepted;

        // Marked after the server has it, never before. A push that fails is
        // sent again; a push marked early is a memory this machine believes it
        // has shared and never will.
        for id in ids {
            sqlx::query("UPDATE memorysync SET pushed = 1 WHERE memoryid = ?1")
                .bind(id)
                .execute(brain.pool())
                .await
                .context("could not mark a memory as sent")?;
        }
    }
    correction::prepare(brain).await?;
    Ok(sent + correction::push(brain, config, &client).await?)
}

// ---- pull ------------------------------------------------------------------

/// Takes everything the log has that this machine has not seen.
pub async fn pull(brain: &Brain, config: &Config) -> Result<(usize, usize, usize)> {
    identify(brain).await?;
    correction::prepare(brain).await?;
    let recorded: i64 = brain
        .preference(CURSOR)
        .await?
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let mut replaying = recorded > 0 && brain.preference(correction::REPLAYED).await?.is_none();
    let mut cursor = if replaying { 0 } else { recorded };
    let client = client()?;

    let (mut seen, mut applied, mut unreadable) = (0, 0, 0);
    loop {
        let response: PullResponse = post(
            &client,
            config,
            "/pull",
            &PullRequest {
                protocol: PROTOCOL,
                since: cursor,
                limit: BATCH,
            },
        )
        .await?;
        anyhow::ensure!(
            response.ops.len() <= BATCH as usize,
            "sync returned too many records"
        );
        let mut corrections_changed = false;
        for numbered in &response.ops {
            anyhow::ensure!(
                numbered.seq > cursor,
                "sync returned a non-advancing sequence"
            );
            let historical = replaying && numbered.seq <= recorded;
            if !historical {
                seen += 1;
            }
            match synapsesync::correction::open(&config.key, &numbered.opid, &numbered.envelope) {
                Ok(Operation::Memory(record)) if !historical => {
                    if apply(brain, &numbered.opid, &record).await? {
                        applied += 1;
                    }
                }
                Ok(Operation::Correction(record)) => {
                    if correction::apply(brain, &numbered.opid, &record).await? {
                        applied += 1;
                        corrections_changed = true;
                    }
                }
                // A record this key cannot open is not an error to stop on. It
                // is somebody else's log, or this machine's own from before a
                // key was rotated, and either way the cursor has to move past
                // it or every later sync stops here for good.
                Err(_) if !historical => unreadable += 1,
                _ => {}
            }
            cursor = cursor.max(numbered.seq);
        }
        let finished = !response.more || response.ops.is_empty();
        if corrections_changed || finished {
            correction::prune(brain.pool()).await?;
        }
        if finished {
            cursor = cursor.max(response.head);
        }
        if cursor >= recorded || finished {
            savecursor(brain, cursor).await?;
            if replaying || recorded == 0 {
                brain.setpreference(correction::REPLAYED, "1").await?;
                replaying = false;
            }
        }
        if finished {
            break;
        }
    }
    Ok((seen, applied, unreadable))
}

async fn savecursor(brain: &Brain, cursor: i64) -> Result<()> {
    sqlx::query(
        "INSERT INTO setting(key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET \
         value = excluded.value WHERE CAST(excluded.value AS INTEGER) > CAST(setting.value AS INTEGER)",
    )
    .bind(CURSOR)
    .bind(cursor.to_string())
    .execute(brain.pool())
    .await?;
    Ok(())
}

/// Puts one record into the local store. Returns whether anything changed.
async fn apply(brain: &Brain, opid_hex: &str, record: &Record) -> Result<bool> {
    match record {
        Record::Put {
            body,
            source,
            scope: recordscope,
            project,
            created,
        } => {
            let _writer = brain.writing().await;
            let mut tx = brain.pool().begin_with("BEGIN IMMEDIATE").await?;
            let existing =
                sqlx::query_scalar::<_, i64>("SELECT memoryid FROM memorysync WHERE opid = ?1")
                    .bind(opid_hex)
                    .fetch_optional(&mut *tx)
                    .await?;
            if existing.is_some() {
                return Ok(false);
            }

            let stored = Brain::storeforeignin(
                &mut tx,
                body,
                source,
                localscope(*recordscope),
                project,
                *created,
            )
            .await
            .context("could not store a memory from the log")?;

            // Marked pushed, because it came from the log: sending it back
            // would be accepted as a duplicate and cost a round trip to learn
            // what this row already knows.
            sqlx::query(
                "INSERT OR IGNORE INTO memorysync(memoryid, opid, pushed) VALUES (?1, ?2, 1)",
            )
            .bind(stored)
            .bind(opid_hex)
            .execute(&mut *tx)
            .await
            .context("could not record an arriving memory's identity")?;
            correction::project(&mut tx, opid_hex).await?;
            tx.commit().await?;
            Ok(true)
        }
        Record::Del { uid, .. } => {
            let Some(memoryid) =
                sqlx::query_scalar::<_, i64>("SELECT memoryid FROM memorysync WHERE opid = ?1")
                    .bind(uid)
                    .fetch_optional(brain.pool())
                    .await?
            else {
                // A deletion for something this machine never had. Not an
                // error: the log is shared and arrives in whatever order it
                // arrives in.
                return Ok(false);
            };
            brain
                .deletememory(memoryid)
                .await
                .context("could not remove a memory the log deleted")?;
            Ok(true)
        }
    }
}

/// Push then pull, which is the order that matters: a machine that pulls first
/// can be handed a deletion for a memory it has not yet shared, and the record
/// of it goes with it.
pub async fn once(brain: &Brain) -> Result<Option<Summary>> {
    let Some(config) = configured(brain).await? else {
        return Ok(None);
    };
    let pushed = push(brain, &config).await?;
    let (pulled, applied, unreadable) = pull(brain, &config).await?;
    Ok(Some(Summary {
        pushed,
        pulled,
        applied,
        unreadable,
    }))
}

/// How long one push or pull may take. A page is bounded by the protocol, so
/// this is generous for the slowest link and still an end.
const REQUESTTIME: std::time::Duration = std::time::Duration::from_secs(60);

fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(REQUESTTIME)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .context("could not prepare the sync request")
}

async fn post<B: serde::Serialize, R: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    config: &Config,
    path: &str,
    body: &B,
) -> Result<R> {
    // Bounded like every other request this crate makes. Sync runs beside
    // commands that have nothing to do with it, and a server that accepts the
    // connection and then says nothing would hold each of them open forever.
    let server = pairing::endpoint(&config.server)?;
    let mut response = client
        .post(format!("{server}{path}"))
        .bearer_auth(&config.token)
        .json(body)
        .send()
        .await
        .with_context(|| format!("could not reach the sync server at {server}"))?;
    let status = response.status();
    anyhow::ensure!(status.is_success(), "the sync server answered {status}");
    const MAXRESPONSE: usize = 4 * 1024 * 1024;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        anyhow::ensure!(
            bytes.len() + chunk.len() <= MAXRESPONSE,
            "sync response is too large"
        );
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).context("the sync server sent something this client cannot read")
}
