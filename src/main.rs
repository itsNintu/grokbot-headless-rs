mod app;
mod backend;
mod cli;
mod config;
mod linger;
mod protocol;
mod state;
mod supervisor;
mod transport;

use std::{
    fmt,
    process::{ExitCode, Stdio},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use cli::Action;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{process::Command, time::timeout};

use backend::Backend;
use config::{Config, NAME, REFERENCE_VERSION, SERVICE};
use state::{Machine, Policy, State};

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

/// Whether the command succeeded, and its trimmed stdout. None if it can't run in time.
async fn capture(program: &str, args: &[&str], seconds: u64) -> Option<(bool, String)> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let output = timeout(Duration::from_secs(seconds), command.output())
        .await
        .ok()?
        .ok()?;
    let stdout = String::from_utf8(output.stdout).ok()?.trim().to_string();
    Some((output.status.success(), stdout))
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
    let service = capture("systemctl", &["--user", "is-active", SERVICE], 3).await;
    let service = service
        .as_ref()
        .map(|(_, state)| state.as_str())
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
        "daemonAlive": state::daemon_alive(pid, &config.script)?,
        "localToolPermission": settings.policy,
        "credentialExpiresAtMs": computer_expiry.or(daemon_expiry),
        "daemonCredentialExpiresAtMs": daemon_expiry,
        "dataRoot": config.data_root,
        "serviceState": service,
        "lingering": linger::enabled().await,
    }))
}

async fn logout(config: &Config, state: &State) -> Result<()> {
    // A direct run or absent user manager may not be visible to systemctl.
    capture("systemctl", &["--user", "stop", SERVICE], 20).await;
    let _supervisor = state.lock_supervisor()?;
    let _account = state.lock_account()?;
    ensure!(
        !state::daemon_alive(state.daemon_pid()?, &config.script)?,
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
        Action::Login => {
            Backend::new(&config, &state)?.login().await?;
            linger::advise().await;
        }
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
                "runtime": config.runtime,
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
        Action::Logout => logout(&config, &state).await?,
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let action = match cli::parse() {
        Ok(action) => action,
        Err(code) => return code,
    };
    match execute(action).await {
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
