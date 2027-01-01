mod app;
mod backend;
mod config;
mod protocol;
mod state;
mod supervisor;

use std::{
    fmt,
    process::{ExitCode, Stdio},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{process::Command, time::timeout};

use backend::Backend;
use config::{Config, NAME, REFERENCE_VERSION, SERVICE};
use state::{Machine, Policy, State};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Show a private browser sign-in link on this terminal.
    Login,
    /// Supervise the installed local-computer daemon in the foreground.
    Run,
    /// Report machine, daemon, policy, credential expiry and service state as JSON.
    Status,
    /// Verify the installed app and both remote credential calls.
    Check {
        /// Check only local files and the daemon entry point. No account or network needed.
        #[arg(long)]
        local: bool,
    },
    /// Register this computer and synchronize its execution policy (default ask).
    Policy {
        #[arg(value_enum)]
        policy: Policy,
    },
    /// Stop the user service and delete local credentials, preserving identity and policy.
    Logout,
}

/// Restarting the same installation or retrying a rejected protocol cannot
/// fix these failures. Match RestartPreventExitStatus in the service.
#[derive(Debug)]
struct NeedsAttention(&'static str);
impl std::error::Error for NeedsAttention {}

impl fmt::Display for NeedsAttention {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

async fn compatible_version(config: &Config) -> Result<String> {
    app::check(config)
        .await
        .context(NeedsAttention("Grok Bot compatibility check failed"))
}

async fn systemctl(action: &str, seconds: u64) -> Option<String> {
    let mut command = Command::new("systemctl");
    command
        .args(["--user", action, SERVICE])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let output = timeout(Duration::from_secs(seconds), command.output())
        .await
        .ok()?
        .ok()?;
    Some(String::from_utf8(output.stdout).ok()?.trim().to_string())
}

async fn status(config: &Config, state: &State) -> Result<Value> {
    #[derive(Default, Deserialize)]
    struct Settings {
        #[serde(default, rename = "localToolPermission")]
        policy: Policy,
    }
    let machine = state::read::<Machine>(&state.machine)?;
    let pid = state.daemon_pid()?;
    let settings = state::read::<Settings>(&state.settings)?.unwrap_or_default();
    let descriptor = state::read::<Value>(&state.descriptor)?.unwrap_or_default();
    let computer_expiry = protocol::number(&descriptor["userComputer"]["expiresAtMs"]);
    let daemon_expiry = protocol::number(&descriptor["expiresAtMs"]);
    let service = systemctl("is-active", 3).await;
    let service = service
        .as_deref()
        .filter(|s| {
            matches!(
                *s,
                "active"
                    | "reloading"
                    | "refreshing"
                    | "inactive"
                    | "failed"
                    | "activating"
                    | "deactivating"
                    | "maintenance"
            )
        })
        .unwrap_or("unknown");
    Ok(json!({
        "label": machine.as_ref().map(|m| m.label.clone()).unwrap_or(state::hostname()?),
        "machineId": machine.as_ref().map(|m| &m.machine_id),
        "daemonPid": pid,
        "daemonAlive": pid.is_some_and(state::alive),
        "localToolPermission": settings.policy,
        "credentialExpiresAtMs": computer_expiry.or(daemon_expiry),
        "daemonCredentialExpiresAtMs": daemon_expiry,
        "dataRoot": config.data_root,
        "serviceState": service,
    }))
}

async fn logout(state: &State) -> Result<()> {
    // A direct run or absent user manager may not be visible to systemctl.
    systemctl("stop", 20).await;
    let _supervisor = state.lock_supervisor()?;
    let _account = state.lock_account()?;
    ensure!(
        !state.daemon_pid()?.is_some_and(state::alive),
        "daemon is still active, stop it before logout"
    );
    for file in [
        &state.credentials,
        &state.descriptor,
        &state.discovery,
        &state.heartbeat,
    ] {
        state::remove(file)?;
    }
    println!("Local credentials removed. Machine identity and policy retained.");
    Ok(())
}

async fn execute(action: Action) -> Result<()> {
    let config = Config::load()?;
    let state = State::new(&config);
    match action {
        Action::Login => Backend::new(&config, &state)?.login().await?,
        Action::Run => supervisor::run(&config, &state).await?,
        Action::Status => println!("{:#}", status(&config, &state).await?),
        Action::Check { local } => {
            let installed = compatible_version(&config).await?;
            if !local {
                Backend::new(&config, &state)?
                    .renew(config.client_version(&installed))
                    .await?;
            }
            let report = json!({
                "compatible": true,
                "installedVersion": installed,
                "testedVersion": installed == REFERENCE_VERSION,
                "daemonEntryPoint": "verified",
                "authentication": if local { "skipped" } else { "verified" },
            });
            println!("{report:#}");
        }
        Action::Policy { policy } => {
            let installed = compatible_version(&config).await?;
            Backend::new(&config, &state)?
                .policy(config.client_version(&installed), policy)
                .await?;
            println!(
                "Local and backend execution policy set to {policy}. Restart the service to apply it."
            );
        }
        Action::Logout => logout(&state).await?,
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match execute(Cli::parse().command).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{NAME}: {error:#}");
            if error.is::<NeedsAttention>() {
                ExitCode::from(78)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}
