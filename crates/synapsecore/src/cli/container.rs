//! `synapse container`: Synapse installed inside containers, keeping its store
//! on a Docker volume they share.
//!
//! This is the other half of `synapse devcontainer`. That one leaves the store
//! on the host and lends one project to a container over SSH; this one keeps
//! nothing outside the containers at all. Nothing here talks to Docker: setup
//! prints configuration for the person to merge, and status reads the folder.

use crate::cli::Outcome;
use crate::files::storage::{self, Kind};
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::ffi::OsString;
use std::path::Path;

const VOLUME: &str = "synapse";
const TARGET: &str = "/synapse";
const INSTALLER: &str = "https://raw.githubusercontent.com/wess/synapse";

pub(super) fn run(arguments: &[OsString]) -> Result<Outcome> {
    match arguments.split_first() {
        Some((verb, rest)) if verb == "setup" => setup(rest),
        Some((verb, rest)) if verb == "status" => status(rest),
        _ => bail!("use synapse container setup or synapse container status"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Devcontainer,
    Compose,
    Run,
}

fn setup(arguments: &[OsString]) -> Result<Outcome> {
    let mut volume = VOLUME.to_owned();
    let mut target = TARGET.to_owned();
    let mut format = Format::Devcontainer;
    let mut pairs = arguments.iter();
    while let Some(flag) = pairs.next() {
        let value = pairs
            .next()
            .and_then(|value| value.to_str())
            .with_context(|| format!("{} needs a value", flag.to_string_lossy()))?;
        match flag.to_str() {
            Some("--volume") => volume = value.to_owned(),
            Some("--path") => target = value.to_owned(),
            Some("--format") => {
                format = match value {
                    "devcontainer" => Format::Devcontainer,
                    "compose" => Format::Compose,
                    "run" => Format::Run,
                    _ => bail!("use --format devcontainer, compose, or run"),
                }
            }
            _ => bail!("unknown setup option {}", flag.to_string_lossy()),
        }
    }
    ensure!(
        validvolume(&volume),
        "a volume name is letters, digits, and _ . - and starts with a letter or digit"
    );
    ensure!(
        validtarget(&target),
        "the path must be absolute and made of letters, digits, and / _ . -"
    );
    print!(
        "{}",
        render(format, &volume, &target, env!("CARGO_PKG_VERSION"))
    );
    Ok(Outcome::Exit(0))
}

fn validvolume(name: &str) -> bool {
    name.len() <= 128
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

/// Interpolated into JSON, YAML, and a shell command line, so it is held to
/// characters that mean nothing in any of them.
fn validtarget(path: &str) -> bool {
    path.len() <= 256
        && path.starts_with('/')
        && path != "/"
        && !path.split('/').any(|part| part == "..")
        && path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/_.-".contains(&c))
}

fn install(version: &str, target: &str) -> String {
    format!(
        "curl -fsSL {INSTALLER}/v{version}/scripts/install.sh | sh -s -- --version {version} --data {target} --connect"
    )
}

fn render(format: Format, volume: &str, target: &str, version: &str) -> String {
    let install = install(version, target);
    match format {
        Format::Devcontainer => format!(
            r#"Merge into .devcontainer/devcontainer.json. Every container that mounts the
`{volume}` volume shares one Synapse store; keep them on one Synapse version.
Append to any existing "mounts". If you already have a postCreateCommand, turn
it into an object and keep yours under its own key.

{{
  "mounts": ["source={volume},target={target},type=volume"],
  "containerEnv": {{ "SYNAPSE_DATA": "{target}" }},
  "postCreateCommand": {{
    "synapse": "{install}"
  }}
}}

The image needs curl and sh. Then rebuild the container and run
`synapse container status` inside it to check the store.
"#
        ),
        Format::Compose => format!(
            r#"Merge into your compose file. The fixed volume name is what lets two compose
projects share one store; without it, compose prefixes the project name.

services:
  dev:
    environment:
      SYNAPSE_DATA: {target}
    volumes:
      - {volume}:{target}

volumes:
  {volume}:
    name: {volume}

Install inside the service, in its Dockerfile or once it is up:

  {install}
"#
        ),
        Format::Run => format!(
            r#"docker run -v {volume}:{target} -e SYNAPSE_DATA={target} ...

Install inside the container, in its Dockerfile or once it is up:

  {install}
"#
        ),
    }
}

#[derive(Serialize)]
struct Report {
    #[serde(flatten)]
    storage: storage::Storage,
    host: &'static str,
    /// Open sessions and workers recorded by other containers or machines.
    elsewhere: Elsewhere,
    advice: Option<&'static str>,
}

#[derive(Default, Serialize)]
struct Elsewhere {
    sessions: i64,
    workers: i64,
}

fn status(arguments: &[OsString]) -> Result<Outcome> {
    let folder = crate::files::data()?;
    let storage = storage::probe(&folder);
    let elsewhere = elsewhere(&folder).unwrap_or_default();
    let report = Report {
        advice: storage.advice(),
        storage,
        host: crate::relay::process::host(),
        elsewhere,
    };
    if arguments.iter().any(|value| value == "--json") {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(Outcome::Exit(0));
    }
    let kind = match report.storage.kind {
        Kind::Local => "local disk",
        Kind::Layer => "container layer",
        Kind::Memory => "memory",
        Kind::Shared => "shared with another machine",
        Kind::Unknown => "not recognised",
    };
    let filesystem = if report.storage.filesystem.is_empty() {
        "unknown"
    } else {
        &report.storage.filesystem
    };
    println!("Storage");
    println!("  Folder       {}", report.storage.folder.display());
    println!("  Filesystem   {filesystem} ({kind})");
    println!(
        "  Container    {}",
        if report.storage.container {
            "yes"
        } else {
            "no"
        }
    );
    println!("  This host    {}", report.host);
    println!(
        "  Elsewhere    {} open sessions, {} workers from other containers or machines",
        report.elsewhere.sessions, report.elsewhere.workers
    );
    if let Some(advice) = report.advice {
        println!();
        println!("Warning: {advice}.");
    }
    Ok(Outcome::Exit(0))
}

/// Counted, not listed: what another container is doing is its own business,
/// and the count is enough to say the store is shared.
///
/// Read-only and outside `Brain`: opening through it migrates, and a report
/// must never move a store shared with containers still running an older
/// Synapse past what they can read.
fn elsewhere(folder: &Path) -> Option<Elsewhere> {
    use sqlx::Connection;
    use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
    let database = folder.join("brain.db");
    if !database.exists() {
        return None;
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    runtime.block_on(async {
        let options = SqliteConnectOptions::new()
            .filename(&database)
            .read_only(true);
        let mut connection = SqliteConnection::connect_with(&options).await.ok()?;
        let host = crate::relay::process::host();
        let sessions = sqlx::query_scalar(
            "SELECT COUNT(*) FROM presence WHERE ended = 0 AND host != '' AND host != ?",
        )
        .bind(host)
        .fetch_one(&mut connection)
        .await
        .ok()?;
        let workers =
            sqlx::query_scalar("SELECT COUNT(*) FROM meshworker WHERE host != '' AND host != ?")
                .bind(host)
                .fetch_one(&mut connection)
                .await
                .ok()?;
        Some(Elsewhere { sessions, workers })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_would_break_out_of_json_yaml_or_a_shell_are_refused() {
        assert!(validvolume("synapse"));
        assert!(validvolume("team.memory-2"));
        assert!(!validvolume("-rm"));
        assert!(!validvolume("a b"));
        assert!(!validvolume("a\"b"));
        assert!(validtarget("/synapse"));
        assert!(validtarget("/home/vscode/.synapse"));
        assert!(!validtarget("synapse"));
        assert!(!validtarget("/"));
        assert!(!validtarget("/a/../etc"));
        assert!(!validtarget("/a;rm -rf"));
        assert!(!validtarget("/a,type=bind"));
    }

    #[test]
    fn every_format_mounts_the_volume_and_points_the_data_folder_at_it() {
        for format in [Format::Devcontainer, Format::Compose, Format::Run] {
            let text = render(format, "team", "/data", "9.9.9");
            assert!(text.contains("SYNAPSE_DATA"), "{text}");
            assert!(text.contains("/v9.9.9/scripts/install.sh"), "{text}");
            assert!(
                text.contains("--version 9.9.9 --data /data --connect"),
                "{text}"
            );
        }
        let json = render(Format::Devcontainer, "team", "/data", "9.9.9");
        let start = json.find('{').unwrap();
        let end = json.rfind('}').unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json[start..=end]).unwrap();
        assert_eq!(parsed["mounts"][0], "source=team,target=/data,type=volume");
        assert_eq!(parsed["containerEnv"]["SYNAPSE_DATA"], "/data");
        assert!(render(Format::Compose, "team", "/data", "9.9.9").contains("name: team"));
    }
}
