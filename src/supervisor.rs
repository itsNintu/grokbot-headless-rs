use std::{cell::RefCell, time::Duration};

use anyhow::{Context, Result};
use tokio::{
    signal::unix::{SignalKind, signal},
    time::{Instant, sleep},
};

use crate::{
    NeedsAttention,
    app::{self, Daemon},
    backend::Backend,
    compatible_version,
    config::Config,
    state::{self, State, now_ms},
};

const FIRST_RESTART: Duration = Duration::from_secs(2);
const MAX_RESTART: Duration = Duration::from_secs(60);

fn renewal_delay(expiry_ms: u64, now_ms: u64) -> Duration {
    // Renew halfway through short lifetimes. Retain the reference's upper
    // bound for long lifetimes and avoid tight loops on bad server clocks.
    Duration::from_millis((expiry_ms.saturating_sub(now_ms) / 2).clamp(250, 60_000))
}

async fn renewals(backend: &Backend<'_>, version: &RefCell<String>, mut expiry: u64) -> Result<()> {
    let mut delay = renewal_delay(expiry, now_ms());
    loop {
        sleep(delay).await;
        let version = version.borrow().clone();
        match backend.renew(&version).await {
            Ok((_, next)) => {
                expiry = next;
                delay = renewal_delay(expiry, now_ms());
            }
            Err(err) if err.is::<NeedsAttention>() => return Err(err),
            Err(err) => {
                let now = now_ms();
                delay = if expiry > now {
                    renewal_delay(expiry, now).min(Duration::from_secs(5))
                } else {
                    Duration::from_secs(5)
                };
                eprintln!("Credential renewal failed, retrying in {delay:?}: {err}");
            }
        }
    }
}

async fn heartbeats(state: &State) -> Result<()> {
    loop {
        sleep(Duration::from_secs(20)).await;
        state
            .heartbeat()
            .context("cannot update supervisor heartbeat")?;
    }
}

fn next_backoff(previous: Duration, uptime: Duration) -> Duration {
    if uptime >= MAX_RESTART {
        FIRST_RESTART
    } else {
        (previous * 2).clamp(FIRST_RESTART, MAX_RESTART)
    }
}

async fn monitor(
    config: &Config,
    state: &State,
    version: &RefCell<String>,
    machine_id: &str,
    daemon: &mut Option<Daemon>,
) -> Result<()> {
    let mut delay = Duration::ZERO;
    loop {
        let start = Instant::now();
        let child = daemon.insert(app::spawn(config, &version.borrow(), machine_id)?);
        let pid = child.pid();
        eprintln!("Grok Bot local-computer daemon started");
        let status = child.wait().await?;
        *daemon = None;
        if let Err(err) = state.clear_discovery(pid) {
            eprintln!("Could not clear daemon discovery file: {err}");
        }
        delay = next_backoff(delay, start.elapsed());
        eprintln!("Grok Bot daemon exited ({status}), restarting in {delay:?}");
        sleep(delay).await;
        // An app upgrade can replace the archive while the supervisor lives.
        let installed = compatible_version(config).await?;
        *version.borrow_mut() = config.client_version(&installed).to_owned();
    }
}

async fn serve(config: &Config, state: &State, daemon: &mut Option<Daemon>) -> Result<()> {
    let installed = compatible_version(config).await?;
    let backend = Backend::new(config, state)?;
    let version = config.client_version(&installed);
    let (machine, expiry) = backend.renew(version).await?;
    let version = RefCell::new(version.to_owned());
    state.heartbeat()?;
    // Keep heartbeats and process monitoring responsive during slow HTTP calls.
    tokio::select! {
        result = monitor(config, state, &version, &machine.machine_id, daemon) => result,
        result = renewals(&backend, &version, expiry) => result,
        result = heartbeats(state) => result,
    }
}

pub async fn run(config: &Config, state: &State) -> Result<()> {
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let _lock = state.lock_supervisor()?;
    let mut daemon = None;
    let result = tokio::select! {
        _ = term.recv() => Ok(()),
        _ = interrupt.recv() => Ok(()),
        result = serve(config, state, &mut daemon) => result,
    };
    let stop = match daemon {
        Some(mut daemon) => {
            let pid = daemon.pid();
            daemon.stop().await.and_then(|_| state.clear_discovery(pid))
        }
        None => Ok(()),
    };
    let cleanup = state::remove(&state.heartbeat);
    result.and(stop).and(cleanup)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renewal_is_early_and_bounded() {
        assert_eq!(renewal_delay(9_000, 1_000), Duration::from_secs(4));
        assert_eq!(renewal_delay(u64::MAX, 1_000), Duration::from_secs(60));
        assert_eq!(renewal_delay(0, 1_000), Duration::from_millis(250));
    }

    #[test]
    fn repeated_crashes_back_off_and_stable_runs_reset() {
        assert_eq!(next_backoff(Duration::ZERO, Duration::ZERO), FIRST_RESTART);
        assert_eq!(
            next_backoff(FIRST_RESTART, Duration::ZERO),
            Duration::from_secs(4)
        );
        assert_eq!(next_backoff(MAX_RESTART, Duration::ZERO), MAX_RESTART);
        assert_eq!(
            next_backoff(MAX_RESTART, Duration::from_secs(90)),
            FIRST_RESTART
        );
    }
}
