use std::io::{self, Write};
use std::num::NonZeroU32;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use dvm_run::api::{Sandbox, SandboxId};
use dvm_run::{Client, login, save_key};

mod build;
mod session;
mod terminal;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Parser)]
#[command(name = "dvm", version, about = "Manage computers on dvm.run")]
struct Cli {
    /// Controller URL (defaults to DVM_API_URL or https://api.dvm.run).
    #[arg(long, global = true)]
    api_url: Option<String>,
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Sign in for the CLI and SDKs.
    Login {
        /// Print the approval link without opening a browser.
        #[arg(long)]
        no_browser: bool,
    },
    /// List your recent dvms, whichever product they belong to.
    Ls,
    /// Start a new recorded terminal. Even hidden input is recorded.
    Shell(Computer),
    /// List the boots of a computer's machine, oldest first.
    Boots {
        #[arg(value_parser = computer_id)]
        id: SandboxId,
    },
    /// Reboot a running session from its saved files on the same release.
    /// Prints the new recording ID. Running processes end.
    Reboot {
        #[arg(value_parser = computer_id)]
        id: SandboxId,
    },
    /// Reboot a running session from its saved files on a newer release,
    /// the one `dvm boots` offers. Prints the new recording ID. Running
    /// processes end.
    Upgrade {
        #[arg(value_parser = computer_id)]
        id: SandboxId,
        /// The offered release, such as dvm-2026-12-20-1.
        #[arg(
            long = "to",
            value_name = "RELEASE",
            value_parser = clap::builder::NonEmptyStringValueParser::new()
        )]
        release: String,
    },
    /// Build a flake's package on dvm.run, recorded and without a network.
    /// Prints where it was put; the log goes to stderr.
    Build(build::Options),
    /// Run a program and return its exit code.
    Exec {
        #[command(flatten)]
        computer: Computer,
        /// The most cores to use while the program runs (defaults to all).
        #[arg(long)]
        cpus: Option<NonZeroU32>,
        /// Program and arguments, passed directly to the guest.
        #[arg(last = true, required = true, num_args = 1..)]
        argv: Vec<String>,
    },
}

#[derive(clap::Args)]
struct Computer {
    /// Computer number shown in the dashboard.
    #[arg(value_parser = computer_id)]
    id: SandboxId,
    /// Guest account (defaults to the one the image made for you, else root).
    #[arg(long, short, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    user: Option<String>,
}

fn computer_id(s: &str) -> std::result::Result<SandboxId, &'static str> {
    if !s.starts_with('0')
        && s.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n @ 1..=9_007_199_254_740_991) = s.parse()
    {
        return Ok(SandboxId::new(n));
    }
    Err("expected a positive computer number")
}

/// Whether a release dvm.run names can be suggested as a command to paste.
fn pastable(release: &str) -> bool {
    release.strip_prefix("dvm-").is_some_and(|rest| {
        !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

fn requested(what: &str, id: SandboxId, next: &Sandbox) {
    let state = next.run.state.kind();
    println!(
        "{what} requested for {id}. Recording {} is {state}.",
        next.id
    );
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match execute(cli) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("dvm: {e}");
            ExitCode::FAILURE
        }
    }
}

fn execute(cli: Cli) -> Result<u8> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(run(cli));
    // A console read may still be blocked when the remote shell exits.
    runtime.shutdown_background();
    result
}

async fn run(cli: Cli) -> Result<u8> {
    let url = cli.api_url.as_deref();
    let client = || Client::from_env_at(url);
    match cli.command {
        Action::Login { no_browser } => {
            let user = login(url, !no_browser, |line| println!("{line}")).await?;
            let path = save_key(&user.api_url, &user.key)?;
            println!(
                "Logged in to {} as {}, with the key {}.",
                user.api_url, user.login, user.key_name
            );
            println!("It's saved in {}.", path.display());
        }
        Action::Ls => {
            let page = client()?.sandboxes(None, None).await?;
            let mut out = io::stdout().lock();
            writeln!(out, "ID\tSTATE\tNAME\tIMAGE\tPRODUCT")?;
            for (id, state, name, image, product) in page.summaries() {
                let name = name.replace(char::is_control, " ");
                writeln!(out, "{id}\t{state}\t{name}\t{image}\t{product}")?;
            }
        }
        Action::Boots { id } => {
            let machine = client()?.sandbox_boots(id).await?;
            let mut out = io::stdout().lock();
            writeln!(out, "ID\tRELEASE\tBOOT")?;
            for boot in machine.boots {
                let release = boot.release.as_deref().unwrap_or("-");
                let release = release.replace(char::is_control, " ");
                let role = if boot.sandbox == machine.current {
                    "current"
                } else {
                    "earlier"
                };
                writeln!(out, "{}\t{release}\t{role}", boot.sandbox)?;
            }
            if let Some(release) = machine.upgrade_to {
                if pastable(&release) {
                    eprintln!("Release {release} is offered: dvm upgrade {id} --to {release}");
                } else {
                    eprintln!("Release {release:?} is offered.");
                }
            }
        }
        Action::Reboot { id } => {
            let next = client()?.reboot_sandbox(id).await?;
            requested("Reboot", id, &next);
        }
        Action::Upgrade { id, release } => {
            let next = client()?.upgrade_sandbox(id, &release).await?;
            requested(&format!("Upgrade to {release}"), id, &next);
        }
        Action::Shell(computer) => {
            let size = terminal::size()?;
            return session::shell(&client()?, computer, size).await;
        }
        Action::Build(options) => return build::build(client, options).await,
        Action::Exec {
            computer,
            cpus,
            argv,
        } => return session::exec(&client()?, computer, cpus, argv).await,
    }
    Ok(0)
}
