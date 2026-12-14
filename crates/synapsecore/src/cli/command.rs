use crate::cli::Outcome;
use crate::vault::{ScopeKind, VaultStatusResponse, VaultStore};
use anyhow::{Context, Result};
use std::ffi::OsString;
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};

const HELP: &str = "Synapse · local memory and scoped credentials

Usage: synapse [command]

Commands:
  app                              Open the desktop application
  backend <summary|events|runs|changes|review|comment|artifact|runner|preview|policy|api>
                                   Inspect and drive the local agent runtime
  mcp                              Run the MCP stdio server
  mcp list [--json]                List the MCP servers in your library
  mcp show <name>                  Print one server's description
  mcp add <name> [--description <text>] -- <command> [args...]
                                   Describe a server for the library
  mcp edit <name>                  Edit a server in $EDITOR
  mcp delete <name> --confirm      Remove a server, from every tool and the vault too
  mcp secret <name> <VARIABLE>     Store a server's secret in the vault (prompted)
  mcp install [name] [--tool <tool>] [--replace]
                                   Give library servers to your connected tools
  mcp uninstall <name> [--tool <tool>]
                                   Take a server back out of your tools
  mcp status [name] [--json]       Show which tools have which servers
  mcp adopt <name> [--tool <tool>] Move a tool's own server into the library
  mcp search <words> [--json]      Search every source that holds MCP servers
  mcp get <source:id> [--name <name>]
                                   Add a found server to the library
  mcp run <name>                   Start a library server (what tools run)
  devcontainer setup [--project <folder>] [--host <name>] [--port <n>] [--host-key <file>]
                                   Grant one devcontainer SSH access to project memory
  devcontainer revoke [--project <folder> | --id <id>]
                                   Revoke a devcontainer grant
  container setup [--volume <name>] [--path <dir>] [--format <devcontainer|compose|run>]
                                   Print config that keeps the store on a Docker volume
  container status [--json]        Show what the data folder sits on and who shares it
  launch <tool> [-- <flags>]       Start a tool wired into memory and the vault
  run -- <command> [arguments]     Run with resolved vault variables
  mux [--as <name>] [--team <team>]
                                   Drive a team of agents from this terminal
  hook <zsh|bash|fish>             Print automatic shell activation setup
  allow [folder]                   Approve the closest .synapse.yaml digest
  deny [folder]                    Revoke approval for the closest scope
  status [folder] [--json]         Show names, scope trust, and ambient readiness
  vault list                       List vaults
  vault create <name>              Create a vault
  vault delete <name>              Delete an empty vault
  vault backend [<keychain|encrypted>]
                                   Show or choose where values are stored
  vault migrate <keychain|encrypted> [--keep]
                                   Move every value into the other store
  secret list <vault>              List secret names without values
  secret set <vault> <name> <env> [--global]
                                   Read a value securely and save it
  secret copy <vault.name>         Copy a value to the clipboard
  secret forget <vault.name>       Remove a stored value and its label
  secret global <vault.name> <on|off>
                                   Change global availability
  scope init [folder] [--folder]   Create .synapse.yaml
  scope trust [folder]             Approve the current YAML digest
  scope status [folder]            Show resolved scope status
  data check [--json]              Verify database integrity and version
  data export <file>               Export a consistent database backup
  data restore <file>              Restore a backup while Synapse is closed
  memory list [query] [--json] [--explain]
                                   Search or list recent memories
  memory grep <text> [--json]      Find memories containing an exact string
  memory eval <cases.toml> [--limit <n>] [--budget <b>] [--fail-under <0-1>] [--json]
                                   Score recall against labeled questions
  memory drift [folder] [--json] [--strict]
                                   Find stale, conflicting, and repeated memories
  memory show <id> [--json]        Inspect one memory
  memory add [source] [--global|--project <folder>]
                                   Store content read from stdin
  memory edit <id> [source]        Replace content read from stdin
  memory supersede <old> <new>     Stop recalling one memory in favour of another
  memory restore <id>              Recall a superseded memory again
  memory import <claude|codex|markdown> [path]
                                   Preview an existing memory store
  memory import <source> [path] --confirm
                                   Import safe entries after preview
  memory imports [--json]          Show reversible import batches
  memory undo <batch> --confirm    Undo one import batch
  memory delete <id> --confirm     Delete one memory
  memory wipe --confirm            Delete every memory
  learn report --session <id>      Record JSON feedback from stdin
  learn list [--json]              List this project's outcome evidence
  learn show <id> [--json]         Inspect one feedback record
  learn check <id> [--timeout <seconds>] -- <command> [args...]
                                   Observe a verification check without storing output
  learn confirm <id> --confirm     Confirm a feedback claim explicitly
  learn reject <id> --confirm      Reject a feedback claim
  learn proposals [--json]         Review suggested skills and revisions
  learn proposal <id> [--json]     Inspect the replacement, current content, and evidence
  learn approve <id> --confirm [--global]
                                   Approve one exact proposed skill or revision
  learn dismiss <id> --confirm     Dismiss a suggestion without changing any tool
  learn cases [--json]             List proposed and reviewed regression cases
  learn review <id> <--accept|--reject> --confirm
                                   Review the expected answer for a regression case
  learn eval [--limit <n>] [--budget <b>] [--fail-under <0-1>] [--json]
                                   Replay this project's reviewed learning cases
  learn resolve --confirm          Resolve a drift finding from JSON stdin
  learn resolutions [--json]       List this project's drift resolutions
  learn restore <id> --confirm     Restore a dismissed drift warning
  guidance show [--json]           Show SOUL.md and pointer status
  guidance sync                    Create SOUL.md and refresh both pointers
  guidance adopt --confirm         Move global guidance into SOUL.md
  relay status [--json]            Show mesh state, roster, and workers
  relay agents [--json]            List agents on the mesh
  relay channels [--json]          List channels and subscriber counts
  relay feed [--follow] [--since <id>]
                                   Print cross-agent messages
  relay launch <name> [--role <role>] [--tool <tool>] [--task <text>]
                                   Open one agent wired into the mesh
  relay team open <name>           Open a whole roster, lead in this terminal
  relay role <list|show|create|edit|delete> [name] [--user]
                                   Manage reusable agent roles
  relay role allow <name>          Approve this project's role as it is written
  relay team <list|show|create|edit|delete> [name] [--user]
                                   Manage team rosters
  relay team allow <name>          Approve this project's team as it is written
  relay ps [--json]                List background workers
  relay kill <name>                Stop a background worker
  skill list [--json]              List the skills in your library
  skill show <name>                Print one skill
  skill create <name>              Start a new skill from a template
  skill edit <name>                Edit a skill in $EDITOR
  skill delete <name> --confirm    Remove a skill from the library
  skill install [name] [--tool <tool>] [--replace]
                                   Copy skills into your connected tools
  skill remove <name> [--tool <tool>] [--force]
                                   Take a skill back out of a tool
  skill status [name] [--json]     Show where each skill is installed
  skill adopt <name> [--tool <tool>]
                                   Copy a tool's own skill into the library
  skill proposed [--json]          List skills agents wrote, awaiting review
  skill approve <name> [--tool <tool>]
                                   Install a proposed skill and stop proposing it
  skill reject <name> --confirm    Turn down a proposed skill
  skill history <name> [--json]    Show what a skill used to say
  skill revert <name> [<id>]       Put an earlier version of a skill back
  skill search <words> [--json]    Search every source that holds skills
  skill get <source:id>            Bring a published skill into the library for review
  source list [--json]             List where skill and MCP searches look
  source add <name> <owner/repo | address> [--kind <kind>] [--token <vault.name>]
                                   Add a skills index, MCP registry, or GitHub repo
  source remove <name>             Stop searching a source
  source allow                     Approve this project's .synapse/sources.toml
  source refresh [name]            Re-read a repository source now
  tool list [--json]               List the tools Synapse can connect to
  tool show <name>                 Print one tool's descriptor
  tool create <name> [--user]      Describe a tool Synapse does not ship
  tool edit <name> [--user]        Edit a tool descriptor in $EDITOR
  tool delete <name> [--user]      Remove a descriptor you added
  tool allow <name>                Approve this project's descriptor as it is written
                                   --user saves beside the data directory
                                   rather than in this project
  session [--json]                 Report this session's Synapse connection
  statusline                       Print one status line for a connected tool
  compact                          Answer a tool's pre-compaction hook
  doctor [--json]                  Report everything a bug report needs
  settings show                    Show recall, routing, mesh, and shell settings
  settings optimize <full|balanced|lean>
                                   Set the MCP recall response budget
  settings mesh <on|off>           Turn the agent mesh tools on or off
  settings adaptive <on|off>       Let local outcomes improve route and runner choices
  settings knowledge <on|off>      Share repository guides with connected agents
  settings learn <on|off>          Let agents write and correct skills
  settings workers <count>         Most background workers one session may run
  settings price <dollars>         Price savings at this many dollars per million tokens
  sync connect <https-endpoint>     Set up an encrypted sync log
  sync join <https-endpoint>        Pair using an existing recovery key
  sync now                          Push and pull memory and corrections
  sync status                       Show the configured endpoint
  sync key                          Copy the recovery key
  sync disconnect --confirm         Forget the current sync credentials
  install                          Install the synapse CLI for this user
  connect [tool]                   Wire a tool into memory, or every one found
  connect <tool> --refresh         Re-apply this release's descriptor to it
  connect <tool> --reset           Disconnect it and connect it again
  disconnect [tool]                Undo one tool's connection, or every tool's
  uninstall [--data] [--confirm]   Remove everything Synapse installed
  tokens [--json]                  What Synapse costs a session in context
  savings [--days <n>|--all] [--json]
                                   What Synapse saved, in tokens and dollars
  path                             Print the local data and CLI paths
  version                          Print the version
  help                             Show this help

Secret values are never accepted as command arguments, written to YAML or SQLite,
or returned by MCP.";

pub fn run(arguments: Vec<OsString>) -> Result<Outcome> {
    let Some(command) = arguments.first().and_then(|value| value.to_str()) else {
        return Ok(Outcome::App);
    };
    let rest = &arguments[1..];
    if let Some(topic) = asked(command, rest) {
        return output(&topic);
    }
    match command {
        "app" => Ok(Outcome::App),
        "help" | "--help" | "-h" => match rest.first().and_then(|value| value.to_str()) {
            Some(topic) => output(&usage(&words(topic, rest)).unwrap_or_else(|| HELP.to_owned())),
            None => output(HELP),
        },
        "version" | "--version" | "-V" => output(&format!("synapse {}", env!("CARGO_PKG_VERSION"))),
        // Bare, it is Synapse's own server — what every tool's registration
        // runs, so that meaning cannot move. Anything after it is the library.
        "mcp" if rest.is_empty() => {
            // Two workers, not one per core. This process sits beside a session
            // for as long as it is open, answering one call at a time, and there
            // is one of it for every session on the machine. Two rather than one
            // because a handler that reads the checkout must not hold up the
            // call behind it.
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?
                .block_on(crate::mcp::run())?;
            Ok(Outcome::Exit(0))
        }
        "mcp" => super::servers::run(rest),
        "devcontainer" => {
            #[cfg(unix)]
            return super::devcontainer::run(rest);
            #[cfg(not(unix))]
            anyhow::bail!("devcontainer SSH setup requires a macOS or Linux host")
        }
        "container" => super::container::run(rest),
        "run" => {
            let status = runtime()?.block_on(crate::vault::run(rest.to_vec()))?;
            Ok(Outcome::Exit(status.code().unwrap_or(1)))
        }
        "hook" => super::shell::hook(rest),
        "export" => super::shell::environment(rest),
        "allow" => super::shell::allow(rest),
        "deny" => super::shell::deny(rest),
        "status" => status(rest),
        "vault" => vault(rest),
        "secret" => secret(rest),
        "scope" => scope(rest),
        "data" => data(rest),
        "memory" => super::memory::run(rest),
        "backend" => super::backend::run(rest),
        "learn" => super::learning::run(rest),
        "guidance" => super::guidance::run(rest),
        "launch" => super::wrap::run(rest),
        "mux" => super::mux::run(rest),
        "relay" => super::relay::run(rest),
        "skill" => super::skills::run(rest),
        "source" => super::sources::run(rest),
        "tool" => super::layers::tool(rest),
        "session" => super::session::session(rest),
        "prompt" => super::prompt::run(),
        "statusline" => super::session::statusline(rest),
        "compact" => super::session::compact(rest),
        "doctor" => super::doctor::doctor(rest),
        "settings" => settings(rest),
        "sync" => super::syncing::run(rest),
        "install" => install(),
        "tokens" => super::tokens::tokens(rest),
        "savings" => super::savings::savings(rest),
        "connect" => super::connect::connect(rest),
        "disconnect" => super::remove::disconnect(rest),
        "uninstall" => super::remove::uninstall(rest),
        "path" => paths(),
        unknown => anyhow::bail!("unknown command `{unknown}`\n\n{HELP}"),
    }
}

/// The help a subcommand was asked for, if it was asked for one.
///
/// Every subcommand dispatches on its own first word, so `--help` used to reach
/// whatever that dispatcher does with a word it does not know: `vault` and
/// `secret` called it an unknown command, and `run` tried to execute it as a
/// program and reported `No such file or directory`. Asking for help is not an
/// error, and it must not read like the machine is broken.
///
/// Only words before a `--` count. `synapse run -- something --help` is asking
/// the child for its help, and the child is the one that should answer.
fn asked(command: &str, rest: &[OsString]) -> Option<String> {
    let before = rest.iter().take_while(|value| *value != "--");
    let wanted = before
        .clone()
        .any(|value| value == "--help" || value == "-h");
    if !wanted {
        return None;
    }
    let named = before
        .filter(|value| !value.to_string_lossy().starts_with('-'))
        .filter_map(|value| value.to_str())
        .collect::<Vec<_>>();
    // Narrow to the exact entry when one was named — `secret set --help` is a
    // question about `secret set` — and widen to the whole family otherwise.
    named
        .iter()
        .rev()
        .find_map(|word| usage(&format!("{command} {word}")))
        .or_else(|| usage(command))
        .or_else(|| Some(HELP.to_owned()))
}

/// The subcommand word `synapse help <topic>` was given, joined to the topic so
/// `help secret set` narrows the same way `secret set --help` does.
fn words(topic: &str, rest: &[OsString]) -> String {
    match rest.get(1).and_then(|value| value.to_str()) {
        Some(second) if usage(&format!("{topic} {second}")).is_some() => {
            format!("{topic} {second}")
        }
        _ => topic.to_owned(),
    }
}

/// The lines of [`HELP`] describing one command, with the continuation lines
/// that belong to them.
///
/// Read out of the single help text rather than written again beside it: two
/// copies of the same usage is how one of them ends up describing a flag that
/// was renamed a year ago.
fn usage(prefix: &str) -> Option<String> {
    let wanted = prefix.split_whitespace().collect::<Vec<_>>();
    let mut lines = Vec::new();
    let mut taking = false;
    for line in HELP.lines() {
        // An entry starts at column two; anything indented further is the
        // continuation of the entry above it.
        if let Some(entry) = line
            .strip_prefix("  ")
            .filter(|rest| !rest.starts_with(' '))
        {
            taking = entry
                .split_whitespace()
                .collect::<Vec<_>>()
                .starts_with(&wanted);
        } else if !line.is_empty() && !line.starts_with(' ') {
            taking = false;
        }
        if taking {
            lines.push(line);
        }
    }
    match lines.is_empty() {
        true => None,
        false => Some(format!("Usage: synapse {prefix}\n\n{}", lines.join("\n"))),
    }
}

fn status(arguments: &[OsString]) -> Result<Outcome> {
    let json = arguments.iter().any(|value| value == "--json");
    let path = arguments
        .iter()
        .find(|value| *value != "--json")
        .map(PathBuf::from)
        .unwrap_or(std::env::current_dir()?);
    let response = runtime()?.block_on(statusresponse(&path))?;
    if json {
        println!("{}", serde_json::to_string_pretty(&response)?);
    } else {
        println!("Folder: {}", response.path);
        println!("Backend: {}", response.backend);
        if response.available.is_empty() {
            println!("Available: none");
        } else {
            println!("Available: {}", response.available.join(", "));
        }
        if !response.unavailable.is_empty() {
            println!("Unavailable here: {}", response.unavailable.join(", "));
        }
        if response.elsewhere > 0 {
            println!(
                "Held for other folders: {} (use `synapse secret list` to see your own)",
                response.elsewhere
            );
        }
        println!(
            "Ambient: {}{}",
            response.ambient,
            response
                .shell
                .as_deref()
                .map(|shell| format!(" · {shell} hook detected"))
                .unwrap_or_default()
        );
        for scope in response.scopes {
            let state = if scope.trusted {
                "approved"
            } else if scope.changed {
                "changed"
            } else {
                "pending"
            };
            println!("{} [{} · {}]", scope.path, scope.scope, state);
        }
        for warning in response.warnings {
            eprintln!("warning: {warning}");
        }
    }
    Ok(Outcome::Exit(0))
}

async fn statusresponse(path: &Path) -> Result<VaultStatusResponse> {
    let store = VaultStore::open(crate::files::database()?).await?;
    let mut resolved = crate::vault::resolve(&store, path).await?;
    let ambient = if resolved.scopes.is_empty() {
        "inactive"
    } else if resolved.warnings.is_empty() {
        "ready"
    } else {
        "blocked"
    };
    let (unavailable, elsewhere) = crate::vault::unavailable(&store, &resolved).await?;
    if let Some(advice) = crate::vault::advice(&resolved, &unavailable, elsewhere) {
        resolved.warnings.push(advice);
    }
    let backend = crate::vault::backend().await?;
    Ok(VaultStatusResponse {
        path: path.display().to_string(),
        backend: backend.name().to_owned(),
        available: resolved.env.keys().cloned().collect(),
        unavailable,
        elsewhere,
        scopes: resolved.scopes.into_iter().map(Into::into).collect(),
        warnings: resolved.warnings,
        ambient: ambient.to_owned(),
        shell: std::env::var("SYNAPSE_SHELL_ACTIVE").ok(),
        note: match backend {
            crate::vault::Backend::Keychain => "Values remain in Keychain.".to_owned(),
            crate::vault::Backend::Encrypted => {
                "Values remain sealed in vault.db, under a key this account owns.".to_owned()
            }
        },
    })
}

fn vault(arguments: &[OsString]) -> Result<Outcome> {
    let action = textarg(
        arguments,
        0,
        "usage: synapse vault <list|create|delete|backend|migrate>",
    )?;
    let runtime = runtime()?;
    let store = runtime.block_on(VaultStore::open(crate::files::database()?))?;
    match action.as_str() {
        "list" => {
            for vault in runtime.block_on(store.vaults())? {
                println!("{}", vault.name);
            }
        }
        "create" => {
            let name = textarg(arguments, 1, "usage: synapse vault create <name>")?;
            let vault = runtime.block_on(store.createvault(&name))?;
            println!("Created vault {}", vault.name);
        }
        "delete" => {
            let name = textarg(arguments, 1, "usage: synapse vault delete <name>")?;
            let vaults = runtime.block_on(store.vaults())?;
            let vault = vaults
                .into_iter()
                .find(|vault| vault.name == name)
                .context("vault not found")?;
            runtime.block_on(store.deletevault(vault.id))?;
            println!("Deleted vault {}", vault.name);
        }
        "backend" => backend(&runtime, &store, arguments)?,
        "migrate" => {
            let name = textarg(
                arguments,
                1,
                "usage: synapse vault migrate <keychain|encrypted> [--keep]",
            )?;
            let target = crate::vault::Backend::parse(&name)?;
            let keep = arguments.iter().any(|value| value == "--keep");
            let migration = runtime.block_on(crate::vault::migrate(target, keep))?;
            for (secret, moved) in &migration.moved {
                println!(
                    "{}.{}\t{}",
                    secret.vault,
                    secret.name,
                    match moved {
                        crate::vault::Moved::Copied => "moved",
                        crate::vault::Moved::Already => "already there",
                        crate::vault::Moved::Absent => "no value found",
                    }
                );
            }
            println!(
                "Values now live in the {} vault{}",
                migration.target.name(),
                if migration.removed {
                    " and were removed from the other one"
                } else {
                    "; the other one still holds its copies"
                }
            );
        }
        _ => anyhow::bail!("unknown vault command `{action}`"),
    }
    Ok(Outcome::Exit(0))
}

/// Show or choose where values are stored.
///
/// Choosing moves nothing, so it refuses to leave secrets behind in a store
/// this machine would stop reading: `vault migrate` is the way across, and it
/// carries the values with it.
fn backend(
    runtime: &tokio::runtime::Runtime,
    store: &VaultStore,
    arguments: &[OsString],
) -> Result<()> {
    let current = runtime.block_on(crate::vault::backend())?;
    let Some(name) = arguments.get(1).and_then(|value| value.to_str()) else {
        println!("{}", current.name());
        return Ok(());
    };
    let target = crate::vault::Backend::parse(name)?;
    if target != current {
        anyhow::ensure!(
            runtime.block_on(store.allsecrets())?.is_empty(),
            "this machine already holds secrets; move them with `synapse vault migrate {}`",
            target.name()
        );
        runtime.block_on(crate::vault::setbackend(target))?;
    }
    println!("Values are stored in the {} vault", target.name());
    Ok(())
}

fn secret(arguments: &[OsString]) -> Result<Outcome> {
    let action = textarg(
        arguments,
        0,
        "usage: synapse secret <list|set|copy|forget|global>",
    )?;
    let runtime = runtime()?;
    let store = runtime.block_on(VaultStore::open(crate::files::database()?))?;
    match action.as_str() {
        "list" => {
            let name = textarg(arguments, 1, "usage: synapse secret list <vault>")?;
            let vault = runtime
                .block_on(store.vaults())?
                .into_iter()
                .find(|vault| vault.name == name)
                .context("vault not found")?;
            for secret in runtime.block_on(store.secrets(vault.id))? {
                println!(
                    "{}.{}\t{}\t{}",
                    secret.vault,
                    secret.name,
                    secret.env,
                    if secret.global { "global" } else { "scoped" }
                );
            }
        }
        "set" => setsecret(&runtime, &store, arguments)?,
        "copy" => {
            let reference = textarg(arguments, 1, "usage: synapse secret copy <vault.name>")?;
            let secret = runtime
                .block_on(store.findsecret(&reference))?
                .context("secret not found")?;
            runtime.block_on(crate::vault::copysecret(&secret.account))?;
            println!("Copied {reference} to the clipboard");
        }
        "forget" => {
            let reference = textarg(arguments, 1, "usage: synapse secret forget <vault.name>")?;
            let secret = runtime
                .block_on(store.findsecret(&reference))?
                .context("secret not found")?;
            runtime.block_on(crate::vault::deletesecret(&secret.account))?;
            runtime.block_on(store.deletesecret(secret.id))?;
            println!("Forgot {reference}");
        }
        "global" => {
            let reference = textarg(
                arguments,
                1,
                "usage: synapse secret global <vault.name> <on|off>",
            )?;
            let enabled = match textarg(
                arguments,
                2,
                "usage: synapse secret global <vault.name> <on|off>",
            )?
            .as_str()
            {
                "on" => true,
                "off" => false,
                value => anyhow::bail!("expected `on` or `off`, got `{value}`"),
            };
            let secret = runtime
                .block_on(store.findsecret(&reference))?
                .context("secret not found")?;
            runtime.block_on(store.setglobal(secret.id, enabled))?;
            println!(
                "{reference} is now {}",
                if enabled { "global" } else { "scoped" }
            );
        }
        _ => anyhow::bail!("unknown secret command `{action}`"),
    }
    Ok(Outcome::Exit(0))
}

fn setsecret(
    runtime: &tokio::runtime::Runtime,
    store: &VaultStore,
    arguments: &[OsString],
) -> Result<()> {
    let vaultname = textarg(
        arguments,
        1,
        "usage: synapse secret set <vault> <name> <env> [--global]",
    )?;
    let name = textarg(
        arguments,
        2,
        "usage: synapse secret set <vault> <name> <env> [--global]",
    )?;
    let env = textarg(
        arguments,
        3,
        "usage: synapse secret set <vault> <name> <env> [--global]",
    )?;
    let global = arguments.iter().any(|value| value == "--global");
    let vault = runtime
        .block_on(store.vaults())?
        .into_iter()
        .find(|vault| vault.name == vaultname)
        .context("vault not found")?;
    let reference = format!("{vaultname}.{name}");
    // Three name-shaped arguments stand between the command and the one thing
    // that is not a name, so the value is checked against all three before it
    // can become a credential that fails somewhere else weeks from now.
    let entry = crate::vault::entered(&readsecret()?, &[&vaultname, &name, &env])?;
    let value = entry.value;
    if let Some(secret) = runtime.block_on(store.findsecret(&reference))? {
        anyhow::ensure!(
            secret.env == env.to_ascii_uppercase(),
            "existing secret uses environment name {}",
            secret.env
        );
        runtime.block_on(crate::vault::setsecret(&secret.account, &value))?;
        if global {
            runtime.block_on(store.setglobal(secret.id, true))?;
        }
    } else {
        let secret = runtime.block_on(store.createsecret(vault.id, &name, &env, global))?;
        if let Err(error) = runtime.block_on(crate::vault::setsecret(&secret.account, &value)) {
            let _ = runtime.block_on(store.deletesecret(secret.id));
            return Err(error);
        }
    }
    // The shape, not the value: length and punctuation are enough to see a
    // paste that came with an extra character, and are not worth reading over
    // somebody's shoulder.
    println!(
        "Saved {reference} in the {} vault · {}",
        runtime.block_on(crate::vault::backend())?.name(),
        crate::vault::shape(&value)
    );
    if entry.trimmed {
        println!("Whitespace around the value was removed before storing.");
    }
    Ok(())
}

fn scope(arguments: &[OsString]) -> Result<Outcome> {
    let action = textarg(arguments, 0, "usage: synapse scope <init|trust|status>")?;
    if action == "status" {
        return status(&arguments[1..]);
    }
    let folder = arguments
        .iter()
        .skip(1)
        .find(|value| *value != "--folder")
        .map(PathBuf::from)
        .unwrap_or(std::env::current_dir()?);
    let path = if folder.file_name().and_then(|name| name.to_str()) == Some(crate::vault::CONFIG) {
        folder
    } else {
        folder.join(crate::vault::CONFIG)
    };
    match action.as_str() {
        "init" => {
            anyhow::ensure!(!path.exists(), "{} already exists", path.display());
            let kind = if arguments.iter().any(|value| value == "--folder") {
                ScopeKind::Folder
            } else {
                ScopeKind::Project
            };
            crate::files::write(&path, crate::vault::templatefor(kind))?;
            println!("Created {}", path.display());
        }
        "trust" => {
            let (_, digest) = crate::vault::readscope(&path)?;
            let runtime = runtime()?;
            let store = runtime.block_on(VaultStore::open(crate::files::database()?))?;
            runtime.block_on(store.trust(&path, &digest))?;
            println!("Approved {}", path.display());
        }
        _ => anyhow::bail!("unknown scope command `{action}`"),
    }
    Ok(Outcome::Exit(0))
}

fn install() -> Result<Outcome> {
    let target = crate::cli::install()?;
    println!("Installed {}", target.display());
    let folder = target.parent().unwrap_or_else(|| Path::new("."));
    if !pathcontains(folder) {
        println!(
            "Add {} to PATH to use synapse from your shell.",
            folder.display()
        );
    }
    Ok(Outcome::Exit(0))
}

fn data(arguments: &[OsString]) -> Result<Outcome> {
    let action = textarg(arguments, 0, "usage: synapse data <check|export|restore>")?;
    let database = crate::files::database()?;
    let runtime = runtime()?;
    match action.as_str() {
        "check" => {
            let report = runtime.block_on(crate::database::check(&database))?;
            if arguments.iter().any(|value| value == "--json") {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("Database: {}", report.path);
                println!("Version: {}", report.version);
                println!("Integrity: {}", report.integrity);
            }
        }
        "export" => {
            let target = PathBuf::from(textarg(arguments, 1, "usage: synapse data export <file>")?);
            runtime.block_on(crate::database::export(&database, &target))?;
            println!("Exported {}", target.display());
        }
        "restore" => {
            let source =
                PathBuf::from(textarg(arguments, 1, "usage: synapse data restore <file>")?);
            let backup = runtime.block_on(crate::database::restore(&database, &source))?;
            println!("Restored {}", source.display());
            if let Some(backup) = backup {
                println!("Previous database: {}", backup.display());
            }
        }
        _ => anyhow::bail!("unknown data command `{action}`"),
    }
    Ok(Outcome::Exit(0))
}

fn settings(arguments: &[OsString]) -> Result<Outcome> {
    let action = textarg(
        arguments,
        0,
        "usage: synapse settings <show|optimize|adaptive|mesh|learn|knowledge|workers|price>",
    )?;
    let runtime = runtime()?;
    let brain = runtime.block_on(crate::brain::Brain::open(crate::files::database()?))?;
    match action.as_str() {
        "show" => {
            let settings = runtime.block_on(brain.settings())?;
            println!("optimization\t{}", settings.optimization.value());
            println!("result limit\t{}", settings.resultlimit);
            println!(
                "character budget\t{}",
                settings
                    .characterbudget
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "unlimited".to_owned())
            );
            println!(
                "adaptive routing\t{}",
                if runtime.block_on(brain.adaptive())? {
                    "on"
                } else {
                    "off"
                }
            );
            println!(
                "mesh\t{}",
                if runtime.block_on(brain.mesh())? {
                    "on"
                } else {
                    "off"
                }
            );
            println!(
                "learn\t{}",
                if runtime.block_on(brain.learn())? {
                    "on"
                } else {
                    "off"
                }
            );
            println!(
                "knowledge\t{}",
                if runtime.block_on(brain.knowledge())? {
                    "on"
                } else {
                    "off"
                }
            );
            println!("max workers\t{}", runtime.block_on(brain.maxworkers())?);
            println!(
                "price\t${:.2} per million input tokens",
                runtime.block_on(crate::usage::price(&brain))
            );
            println!("shell modes\tcommand-scoped, ambient directory");
            println!("zsh hook\teval \"$(synapse hook zsh)\"");
        }
        "adaptive" => {
            let enabled = match textarg(arguments, 1, "usage: synapse settings adaptive <on|off>")?
                .as_str()
            {
                "on" => true,
                "off" => false,
                value => anyhow::bail!("expected `on` or `off`, got `{value}`"),
            };
            runtime.block_on(brain.setadaptive(enabled))?;
            println!(
                "Adaptive routing {}. {}",
                if enabled { "on" } else { "off" },
                if enabled {
                    "Synapse will quietly resume learning from eligible choices."
                } else {
                    "Routes and runners now use deterministic order; existing history is retained."
                }
            );
        }
        "mesh" => {
            let enabled =
                match textarg(arguments, 1, "usage: synapse settings mesh <on|off>")?.as_str() {
                    "on" => true,
                    "off" => false,
                    value => anyhow::bail!("expected `on` or `off`, got `{value}`"),
                };
            runtime.block_on(brain.setmesh(enabled))?;
            println!(
                "Agent mesh {}. Connected tools pick this up the next time they start.",
                if enabled { "on" } else { "off" }
            );
        }
        "knowledge" => {
            let enabled = match textarg(arguments, 1, "usage: synapse settings knowledge <on|off>")?
                .as_str()
            {
                "on" => true,
                "off" => false,
                value => anyhow::bail!("expected `on` or `off`, got `{value}`"),
            };
            runtime.block_on(brain.setknowledge(enabled))?;
            println!(
                "Project Knowledge {}. Restart connected tools to update their tool list. Existing guides stay in the repository.",
                if enabled { "on" } else { "off" }
            );
        }
        "learn" => {
            let enabled =
                match textarg(arguments, 1, "usage: synapse settings learn <on|off>")?.as_str() {
                    "on" => true,
                    "off" => false,
                    value => anyhow::bail!("expected `on` or `off`, got `{value}`"),
                };
            runtime.block_on(brain.setlearn(enabled))?;
            match enabled {
                true => println!(
                    "Self-improvement on. Connected tools pick this up the next time they start; \
                     a skill an agent writes waits in `synapse skill proposed` until you approve it."
                ),
                false => println!(
                    "Self-improvement off. Skills already in the library stay where they are."
                ),
            }
        }
        "workers" => {
            let value = textarg(arguments, 1, "usage: synapse settings workers <count>")?;
            let workers: usize = value
                .parse()
                .with_context(|| format!("`{value}` is not a number of workers"))?;
            runtime.block_on(brain.setmaxworkers(workers))?;
            println!(
                "One session may now run {workers} background worker(s) at once. \
                 A running supervisor picks this up on its next spawn."
            );
        }
        "price" => {
            let value = textarg(arguments, 1, "usage: synapse settings price <dollars>")?;
            let dollars: f64 = value
                .trim_start_matches('$')
                .parse()
                .with_context(|| format!("`{value}` is not a price in dollars"))?;
            runtime.block_on(crate::usage::setprice(&brain, dollars))?;
            println!("Savings are now priced at ${dollars:.2} per million input tokens.");
        }
        "optimize" => {
            let value = textarg(
                arguments,
                1,
                "usage: synapse settings optimize <full|balanced|lean>",
            )?;
            let optimization = value.parse()?;
            runtime.block_on(brain.setoptimization(optimization))?;
            println!("Recall optimization set to {}", optimization.name());
        }
        _ => anyhow::bail!("unknown settings command `{action}`"),
    }
    Ok(Outcome::Exit(0))
}

fn paths() -> Result<Outcome> {
    println!("data\t{}", crate::files::data()?.display());
    println!("soul\t{}", crate::files::soul()?.display());
    println!("cli\t{}", crate::cli::destination()?.display());
    Ok(Outcome::Exit(0))
}

/// The value as it was entered, off a secure prompt or a pipe. What it is
/// allowed to be is [`crate::vault::entered`]'s question, not this one's.
fn readsecret() -> Result<String> {
    if std::io::stdin().is_terminal() {
        return Ok(rpassword::prompt_password("Secret value: ")?);
    }
    let mut value = String::new();
    std::io::stdin().read_to_string(&mut value)?;
    Ok(value)
}

fn textarg(arguments: &[OsString], index: usize, usage: &str) -> Result<String> {
    arguments
        .get(index)
        .and_then(|value| value.to_str())
        .map(ToOwned::to_owned)
        .with_context(|| usage.to_owned())
}

fn pathcontains(folder: &Path) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|item| item == folder))
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Runtime::new().map_err(Into::into)
}

fn output(value: &str) -> Result<Outcome> {
    println!("{value}");
    Ok(Outcome::Exit(0))
}
