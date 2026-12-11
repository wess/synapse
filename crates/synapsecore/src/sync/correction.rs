//! Replicate the explicit supersession relation independently of either body.

use super::{BATCH, Config, post};
use crate::brain::Brain;
use anyhow::{Result, ensure};
use sqlx::{SqliteConnection, SqlitePool};
use synapsesync::correction::Correction;
use synapsesync::{Op, PROTOCOL, PushRequest, PushResponse};

// The previous format could have advanced past these opaque operations. Replay
// only the new record type up to its cursor, then use the same cursor normally.
pub(super) const REPLAYED: &str = "sync.corrections.v2";

// Normal pushes send both bodies first. Keep a small buffer for peers that saw
// a relation before its source. Known sources have one state row each.
const ORPHANS: i64 = 512;

pub(super) async fn prepare(brain: &Brain) -> Result<()> {
    let _writer = brain.writing().await;
    loop {
        let mut tx = brain.pool().begin_with("BEGIN IMMEDIATE").await?;
        let rows = sqlx::query_as::<_, (i64, String, Option<String>, i64)>(
            "SELECT dirty.memoryid, src.opid, dst.opid, COALESCE(latest.revision, 0) \
             FROM memorysyncdirty dirty JOIN memorymeta meta USING (memoryid) \
             JOIN memorysync src USING(memoryid) \
             LEFT JOIN memorysync dst ON dst.memoryid = meta.superseded \
             LEFT JOIN memorysynccorrection latest ON latest.source = src.opid \
             WHERE meta.superseded = 0 OR dst.opid IS NOT NULL \
             ORDER BY dirty.memoryid LIMIT ?",
        )
        .bind(i64::from(BATCH))
        .fetch_all(&mut *tx)
        .await?;
        if rows.is_empty() {
            break;
        }
        for (id, source, replacement, latest) in rows {
            ensure!(latest < i64::MAX - 1, "correction revision is exhausted");
            let correction = Correction {
                source,
                replacement,
                revision: latest + 1,
            };
            save(&mut tx, &correction, &correction.id(), false).await?;
            sqlx::query("DELETE FROM memorysyncdirty WHERE memoryid = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
    }
    Ok(())
}

pub(super) async fn push(
    brain: &Brain,
    config: &Config,
    client: &reqwest::Client,
) -> Result<usize> {
    let mut sent = 0;
    loop {
        // Both endpoints must have been uploaded. A concurrent local write
        // can appear after the memory batch and will go on the next sync.
        let rows = sqlx::query_as::<_, (String, Option<String>, i64, String)>(
            "SELECT rel.source, rel.replacement, rel.revision, rel.changeid \
             FROM memorysynccorrection rel \
             JOIN memorysync src ON src.opid = rel.source AND src.pushed = 1 \
             LEFT JOIN memorysync dst ON dst.opid = rel.replacement AND dst.pushed = 1 \
             WHERE rel.pushed = 0 AND (rel.replacement IS NULL OR dst.opid IS NOT NULL) \
             ORDER BY rel.source LIMIT ?",
        )
        .bind(i64::from(BATCH))
        .fetch_all(brain.pool())
        .await?;
        if rows.is_empty() {
            return Ok(sent);
        }
        let ops = rows
            .iter()
            .map(|(source, replacement, revision, id)| {
                let envelope = Correction {
                    source: source.clone(),
                    replacement: replacement.clone(),
                    revision: *revision,
                }
                .seal(&config.key)?;
                Ok(Op {
                    opid: id.clone(),
                    envelope,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let response: PushResponse = post(
            client,
            config,
            "/push",
            &PushRequest {
                protocol: PROTOCOL,
                ops,
            },
        )
        .await?;
        sent += response.accepted;
        for (source, _, _, id) in rows {
            sqlx::query(
                "UPDATE memorysynccorrection SET pushed = 1 WHERE source = ? AND changeid = ?",
            )
            .bind(source)
            .bind(id)
            .execute(brain.pool())
            .await?;
        }
    }
}

pub(super) async fn apply(brain: &Brain, id: &str, correction: &Correction) -> Result<bool> {
    let _writer = brain.writing().await;
    let mut tx = brain.pool().begin_with("BEGIN IMMEDIATE").await?;
    let changed = save(&mut tx, correction, id, true).await?;
    if changed {
        project(&mut tx, &correction.source).await?;
    }
    tx.commit().await?;
    Ok(changed)
}

async fn save(
    db: &mut SqliteConnection,
    correction: &Correction,
    id: &str,
    pushed: bool,
) -> Result<bool> {
    let rows = sqlx::query(
        "INSERT INTO memorysynccorrection(source, replacement, revision, changeid, pushed, orphan) \
         VALUES (?1, ?2, ?3, ?4, ?5, NOT EXISTS(SELECT 1 FROM memorysync WHERE opid = ?1)) \
         ON CONFLICT(source) DO UPDATE SET \
           replacement = excluded.replacement, revision = excluded.revision, \
           changeid = excluded.changeid, pushed = excluded.pushed, orphan = excluded.orphan \
         WHERE (excluded.revision, excluded.changeid) > \
               (memorysynccorrection.revision, memorysynccorrection.changeid)",
    )
    .bind(&correction.source)
    .bind(&correction.replacement)
    .bind(correction.revision)
    .bind(id)
    .bind(pushed)
    .execute(db)
    .await?;
    Ok(rows.rows_affected() > 0)
}

pub(super) async fn project(db: &mut SqliteConnection, opid: &str) -> Result<()> {
    let related: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM memorysynccorrection WHERE source = ? OR replacement = ?)",
    )
    .bind(opid)
    .bind(opid)
    .fetch_one(&mut *db)
    .await?;
    if !related {
        return Ok(());
    }
    sqlx::query(
        "UPDATE memorysynccorrection SET orphan = 0 WHERE source = ? AND orphan = 1 \
         AND EXISTS(SELECT 1 FROM memorysync WHERE opid = ?)",
    )
    .bind(opid)
    .bind(opid)
    .execute(&mut *db)
    .await?;
    // If either endpoint just arrived, project its relations from stable
    // identifiers to local rowids. Leave an unsent local edit alone.
    sqlx::query("INSERT INTO memorysyncapplying VALUES (1)")
        .execute(&mut *db)
        .await?;
    sqlx::query(
        "UPDATE memorymeta AS meta SET superseded = IFNULL(rel.target, 0) FROM (\
           SELECT src.memoryid, dst.memoryid AS target FROM memorysynccorrection state \
           JOIN memorysync src ON src.opid = state.source \
           LEFT JOIN memorysync dst ON dst.opid = state.replacement \
           WHERE state.source = ? OR state.replacement = ?\
         ) rel WHERE meta.memoryid = rel.memoryid \
           AND meta.superseded != IFNULL(rel.target, 0) \
           AND NOT EXISTS (SELECT 1 FROM memorysyncdirty dirty WHERE dirty.memoryid = meta.memoryid)",
    )
    .bind(opid)
    .bind(opid)
    .execute(&mut *db)
    .await?;
    sqlx::query("DELETE FROM memorysyncapplying WHERE slot = 1")
        .execute(db)
        .await?;
    Ok(())
}

pub(super) async fn prune(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        "DELETE FROM memorysynccorrection WHERE rowid IN (\
           SELECT rowid FROM memorysynccorrection WHERE orphan = 1 \
           ORDER BY rowid DESC LIMIT -1 OFFSET ?\
         )",
    )
    .bind(ORPHANS)
    .execute(pool)
    .await?;
    Ok(())
}
