//! Probe and start the installed daemon with the same ASAR-aware Node runtime.

use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde_json::json;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::time::timeout;

use crate::config::Config;

fn app(config: &Config) -> Command {
    let mut command = Command::new(&config.runtime);
    // Never forward untrusted app diagnostics or daemon output to the journal.
    command
        .env("ELECTRON_RUN_AS_NODE", "1")
        .env_remove("ELECTRON_NO_ASAR")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("NODE_OPTIONS")
        .env_remove("NODE_CHANNEL_FD")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command
}

// Only the outer archive is a file on disk. Node resolves the path inside it.
fn container(path: &Path) -> &Path {
    path.ancestors()
        .filter(|part| part.extension().is_some_and(|ext| ext == "asar"))
        .last()
        .unwrap_or(path)
}

async fn probe(config: &Config) -> Result<Vec<u8>> {
    const PROBE: &str = "require.resolve(process.argv[1]); \
                         process.stdout.write(require(process.argv[2]).version)";
    let mut child = app(config)
        .args(["-e", PROBE])
        .arg(&config.script)
        .arg(&config.package_json)
        .stdout(Stdio::piped())
        .spawn()
        .context("cannot launch the Grok Bot runtime in Node mode")?;
    let mut output = Vec::new();
    child
        .stdout
        .take()
        .context("missing probe stdout")?
        .take(257)
        .read_to_end(&mut output)
        .await?;
    ensure!(output.len() <= 256, "unexpected response from Grok Bot");
    ensure!(child.wait().await?.success(), "Grok Bot probe failed");
    Ok(output)
}

async fn check_installation(config: &Config) -> Result<String> {
    let binary = config
        .runtime
        .metadata()
        .context("cannot access the runtime, install Electron or set GROK_BOT_RUNTIME")?;
    ensure!(
        binary.is_file() && binary.permissions().mode() & 0o111 != 0,
        "Grok Bot runtime is not executable"
    );
    container(&config.script)
        .metadata()
        .context("cannot access the Grok Bot daemon archive or script")?;

    let output = probe(config).await.context(
        "cannot resolve the daemon or read the app version, check the installation and GROK_BOT_RUNTIME",
    )?;
    let version = std::str::from_utf8(&output)
        .ok()
        .map(str::trim)
        .filter(|value| semver::Version::parse(value).is_ok())
        .context("invalid installed Grok Bot version, check the runtime's Node mode")?;
    Ok(version.to_owned())
}

pub async fn check(config: &Config) -> Result<String> {
    timeout(Duration::from_secs(20), check_installation(config))
        .await
        .context("Grok Bot compatibility check timed out")?
}

pub struct Daemon {
    child: Child,
    channel: Option<tokio::net::UnixStream>,
}

pub fn spawn(config: &Config, version: &str, machine_id: &str) -> Result<Daemon> {
    // Node's JSON fork protocol uses a full-duplex socket and one object per line.
    // Queue the small bootstrap before spawning so a failed write leaves no child.
    let (mut parent, node) = UnixStream::pair()?;
    parent.set_nonblocking(true)?;
    let bootstrap = json!({
        "type": "sand-local-exec-file-key",
        "key": null,
        "computerId": machine_id,
    });
    writeln!(parent, "{bootstrap}").context("cannot queue daemon IPC bootstrap")?;
    let channel = tokio::net::UnixStream::from_std(parent)?;

    let mut command = app(config);
    command
        .arg(&config.script)
        .env("SAND_PACKAGED", "1")
        .env("SAND_DATA_ROOT", &config.data_root)
        .env("SAND_CLIENT_APP_VERSION", version)
        .env("NODE_CHANNEL_FD", node.as_raw_fd().to_string())
        .env("NODE_CHANNEL_SERIALIZATION_MODE", "json");

    // SAFETY: the closure owns the socket. Clear CLOEXEC only for that endpoint
    // in the forked child using async-signal-safe fcntl, with no allocations.
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(node.as_raw_fd(), libc::F_SETFD, 0) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(Daemon {
        child: command
            .spawn()
            .context("cannot start the Grok Bot daemon")?,
        channel: Some(channel),
    })
}

impl Daemon {
    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        // Drain any unsolicited messages to prevent backpressure in the daemon.
        // A disconnected IPC socket alone doesn't imply process exit.
        if let Some(channel) = &mut self.channel {
            let mut sink = tokio::io::sink();
            tokio::select! {
                status = self.child.wait() => return status,
                _ = tokio::io::copy(channel, &mut sink) => self.channel = None,
            }
        }
        self.child.wait().await
    }

    pub async fn stop(&mut self) -> Result<()> {
        self.channel = None;
        let Some(pid) = self.child.id() else {
            return Ok(());
        };
        // SAFETY: the PID belongs to our unreaped child and cannot be reused.
        if unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) } == -1 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                return Err(error).context("cannot terminate the Grok Bot daemon");
            }
        }
        match timeout(Duration::from_secs(5), self.child.wait()).await {
            Ok(status) => {
                status?;
            }
            Err(_) => {
                timeout(Duration::from_secs(1), self.child.kill())
                    .await
                    .context("timed out killing the Grok Bot daemon")??;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    #[ignore = "requires the installed Grok Bot app and an isolated test home"]
    async fn installed_daemon_startup() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut config = Config::load()?;
        config.data_root = root.path().to_path_buf();
        let state = crate::state::State::new(&config);
        let version = check(&config).await?;
        state.heartbeat()?;
        let mut daemon = spawn(&config, &version, &uuid::Uuid::new_v4().to_string())?;
        let pid = daemon.pid().context("missing daemon PID")?;
        let discovered = async {
            while state.daemon_pid()? != Some(pid) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            ensure!(
                crate::state::daemon_alive(Some(pid), &config.script)?,
                "unexpected daemon process"
            );
            Ok(())
        };
        let result = tokio::select! {
            status = daemon.wait() => anyhow::bail!("daemon exited before discovery: {}", status?),
            ready = timeout(Duration::from_secs(10), discovered) =>
                ready.context("timed out waiting for the installed daemon")?,
        };
        daemon.stop().await?;
        result
    }

    #[test]
    fn finds_the_archive_on_disk_or_accepts_an_unpacked_script() {
        assert_eq!(
            container(Path::new("/opt/Grok Bot/resources/app.asar/dist/main.cjs")),
            Path::new("/opt/Grok Bot/resources/app.asar")
        );
        let unpacked = Path::new("/opt/app.asar.unpacked/main.cjs");
        assert_eq!(container(unpacked), unpacked);
    }
}
