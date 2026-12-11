use crate::brain::Brain;
use crate::cli::Outcome;
use crate::sync;
use anyhow::{Context, Result, ensure};
use std::ffi::OsString;
use std::io::{self, IsTerminal, Read};

const USAGE: &str = "usage: synapse sync <connect|join|now|status|key|disconnect>";

pub(super) fn run(arguments: &[OsString]) -> Result<Outcome> {
    let action = arguments
        .first()
        .and_then(|value| value.to_str())
        .context(USAGE)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let brain = Brain::open(crate::files::database()?).await?;
        match action {
            "connect" | "join" => {
                ensure!(
                    arguments.len() == 2,
                    "usage: synapse sync {action} <https-endpoint>"
                );
                let endpoint = arguments[1].to_str().context("invalid sync endpoint")?;
                let (token, key) = credentials(action == "join")?;
                sync::connect(&brain, endpoint, &token, key.as_deref()).await?;
                println!("Sync connected. Run synapse sync now to push and pull memories.");
            }
            "now" => {
                let summary = sync::once(&brain).await?.context("sync is not connected")?;
                println!(
                    "Pushed {}, pulled {}, applied {}, unreadable {}.",
                    summary.pushed, summary.pulled, summary.applied, summary.unreadable
                );
            }
            "status" => match sync::configured(&brain).await? {
                Some(config) => println!("Sync connected to {}", config.server),
                None => println!("Sync is not connected"),
            },
            "key" => {
                sync::copykey(&brain).await?;
                println!("Recovery key copied to the clipboard.");
            }
            "disconnect" => {
                ensure!(
                    arguments.get(1).is_some_and(|value| value == "--confirm"),
                    "disconnecting requires --confirm"
                );
                sync::disconnect(&brain).await?;
                println!("Sync disconnected.");
            }
            _ => anyhow::bail!("{USAGE}"),
        }
        Ok(Outcome::Exit(0))
    })
}

fn credentials(join: bool) -> Result<(String, Option<String>)> {
    if io::stdin().is_terminal() {
        let token = rpassword::prompt_password("Sync access token: ")?;
        let key = join
            .then(|| rpassword::prompt_password("Sync recovery key: "))
            .transpose()?;
        return Ok((token, key));
    }
    let mut input = String::new();
    io::stdin().take(1025).read_to_string(&mut input)?;
    ensure!(input.len() <= 1024, "sync credential input is too large");
    let mut lines = input.lines();
    let token = lines
        .next()
        .context("supply the sync token on stdin")?
        .to_owned();
    let key = if join {
        Some(
            lines
                .next()
                .context("supply the recovery key on the second line")?
                .to_owned(),
        )
    } else {
        None
    };
    ensure!(
        lines.next().is_none(),
        "unexpected extra sync credential input"
    );
    Ok((token, key))
}
