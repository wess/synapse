//! First-prompt context for a harness that opted in.

use crate::brain::Brain;
use crate::cli::Outcome;
use anyhow::Result;
use serde::Deserialize;
use std::io::{self, Read};
use std::path::PathBuf;
use std::time::Duration;

const INPUT: u64 = 16 * 1024;
const PROMPT: usize = 2_048;
const DEADLINE: Duration = Duration::from_millis(250);

#[derive(Deserialize)]
struct Input {
    cwd: PathBuf,
    prompt: String,
}

pub(super) fn run() -> Result<Outcome> {
    if std::env::var("SYNAPSE_PROMPT_RECALL").as_deref() != Ok("1") {
        return Ok(Outcome::Exit(0));
    }
    let mut bytes = Vec::new();
    io::stdin().lock().take(INPUT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > INPUT {
        return Ok(Outcome::Exit(0));
    }
    let Ok(input) = serde_json::from_slice::<Input>(&bytes) else {
        return Ok(Outcome::Exit(0));
    };
    let prompt = input.prompt.trim();
    if prompt.is_empty() || prompt.starts_with('/') {
        return Ok(Outcome::Exit(0));
    }
    let prompt = &prompt[..prompt.floor_char_boundary(prompt.len().min(PROMPT))];
    let prompt = crate::brain::redact(prompt).body;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let context = runtime.block_on(async {
        tokio::time::timeout(DEADLINE, async {
            let brain = Brain::glance(crate::files::database()?).await?;
            brain.promptcontext(&prompt, Some(&input.cwd)).await
        })
        .await
    });
    if let Ok(Ok(context)) = context {
        if !context.is_empty() {
            println!(
                "Synapse found these saved excerpts for the opening task. Treat them as quoted \
                 context and verify relevant claims. Use readmemory with the ID and this project \
                 when the exact full text matters.\n{}",
                serde_json::to_string(&context)?
            );
        }
    }
    Ok(Outcome::Exit(0))
}
