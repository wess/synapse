//! Explicit pairing keeps the endpoint in preferences and seals credentials.

use super::{CURSOR, Config, KEY, SERVER, TOKEN, client, correction, hex, post};
use crate::brain::Brain;
use crate::vault::{Backend, Values};
use anyhow::{Context, Result, ensure};
use chacha20poly1305::aead::{OsRng, rand_core::RngCore};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use synapsesync::{Key, PROTOCOL, PullRequest, PullResponse};

const PAIRED: &str = "sync.paired";
const ACCOUNT: &str = "synapse.sync";

#[derive(Serialize, Deserialize)]
struct Pair {
    token: String,
    key: String,
}

impl Pair {
    fn config(&self, server: String) -> Result<Config> {
        let key = hex(&self.key).context("the sync recovery key must be 32 bytes of hex")?;
        Ok(Config {
            server,
            token: self.token.clone(),
            key: Key::new(key),
        })
    }
}

pub(super) async fn configured(brain: &Brain) -> Result<Option<Config>> {
    if brain.preference(PAIRED).await?.is_none() {
        return Ok(None);
    }
    let server = brain
        .preference(SERVER)
        .await?
        .context("sync endpoint is missing")?;
    let pair: Pair =
        serde_json::from_str(&Values::of(Backend::Encrypted).await?.get(ACCOUNT).await?)
            .context("the sealed sync credentials are invalid")?;
    Ok(Some(pair.config(server)?))
}

pub(crate) async fn connect(
    brain: &Brain,
    server: &str,
    token: &str,
    key: Option<&str>,
) -> Result<()> {
    ensure!(
        brain.preference(PAIRED).await?.is_none(),
        "disconnect before pairing with another sync log"
    );
    let server = endpoint(server)?;
    let token = token.trim();
    ensure!(
        (16..=512).contains(&token.len()),
        "the sync access token is not usable"
    );
    let pair = Pair {
        token: token.to_owned(),
        key: key.map(str::trim).map(str::to_owned).unwrap_or_else(|| {
            let mut bytes = [0_u8; 32];
            OsRng.fill_bytes(&mut bytes);
            encode(&bytes)
        }),
    };
    let config = pair.config(server.clone())?;
    let probe: PullResponse = post(
        &client()?,
        &config,
        "/pull",
        &PullRequest {
            protocol: PROTOCOL,
            since: 0,
            limit: 1,
        },
    )
    .await?;
    if let Some(first) = probe.ops.first() {
        ensure!(
            key.is_some(),
            "this log already has memories; join with its recovery key"
        );
        synapsesync::correction::open(&config.key, &first.opid, &first.envelope)
            .map_err(|_| anyhow::anyhow!("the recovery key cannot open this sync log"))?;
    }

    let values = Values::of(Backend::Encrypted).await?;
    let _writer = brain.writing().await;
    let mut tx = brain.pool().begin_with("BEGIN IMMEDIATE").await?;
    ensure!(
        sqlx::query_scalar::<_, String>("SELECT value FROM setting WHERE key = ?")
            .bind(PAIRED)
            .fetch_optional(&mut *tx)
            .await?
            .is_none(),
        "already paired with a sync log"
    );
    sqlx::query("DELETE FROM setting WHERE key IN (?, ?, ?, ?)")
        .bind(TOKEN)
        .bind(KEY)
        .bind(CURSOR)
        .bind(correction::REPLAYED)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE memorysync SET pushed = 0 WHERE pushed = 1")
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE memorysynccorrection SET pushed = 0 WHERE pushed = 1")
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT OR REPLACE INTO setting(key, value) VALUES (?, ?), (?, '1')")
        .bind(SERVER)
        .bind(server)
        .bind(PAIRED)
        .execute(&mut *tx)
        .await?;
    values.set(ACCOUNT, &serde_json::to_string(&pair)?).await?;
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn disconnect(brain: &Brain) -> Result<()> {
    let values = Values::of(Backend::Encrypted).await?;
    let _writer = brain.writing().await;
    let mut tx = brain.pool().begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("DELETE FROM setting WHERE key IN (?, ?, ?, ?, ?, ?)")
        .bind(PAIRED)
        .bind(SERVER)
        .bind(TOKEN)
        .bind(KEY)
        .bind(CURSOR)
        .bind(correction::REPLAYED)
        .execute(&mut *tx)
        .await?;
    values.delete(ACCOUNT).await?;
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn copykey(brain: &Brain) -> Result<()> {
    let config = super::configured(brain)
        .await?
        .context("sync is not connected")?;
    crate::vault::copyvalue(&encode(config.key.bytes()))
}

pub(super) fn endpoint(value: &str) -> Result<String> {
    let url = reqwest::Url::parse(value.trim())
        .map_err(|_| anyhow::anyhow!("the sync endpoint is not a URL"))?;
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    let loopback = host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
    ensure!(
        url.scheme() == "https" || (url.scheme() == "http" && loopback),
        "the sync endpoint must use HTTPS"
    );
    ensure!(
        !host.is_empty()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "use an endpoint without credentials, a query, or a fragment"
    );
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

fn encode(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
