//! Private, replace-on-write state shared with the official daemon.
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::config::Config;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn hostname() -> Result<String> {
    Ok(fs::read_to_string("/proc/sys/kernel/hostname")
        .context("cannot read Linux hostname")?
        .trim()
        .to_owned())
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Machine {
    pub machine_id: String,
    pub label: String,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Policy {
    Always,
    #[default]
    Ask,
    Never,
}

impl std::fmt::Display for Policy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Always => "always",
            Self::Ask => "ask",
            Self::Never => "never",
        })
    }
}

pub struct State {
    pub credentials: PathBuf,
    pub machine: PathBuf,
    pub descriptor: PathBuf,
    pub settings: PathBuf,
    pub heartbeat: PathBuf,
    pub discovery: PathBuf,
    supervisor_lock: PathBuf,
    account_lock: PathBuf,
}

impl State {
    pub fn new(cfg: &Config) -> Self {
        Self {
            credentials: cfg.config_dir.join("credentials.json"),
            machine: cfg.config_dir.join("machine.json"),
            descriptor: cfg.data_root.join("local-exec-daemon-credential.json"),
            settings: cfg.data_root.join("settings.json"),
            heartbeat: cfg.data_root.join("local-exec-supervisor.json"),
            discovery: cfg.data_root.join("local-exec-daemon.json"),
            supervisor_lock: cfg.data_root.join("supervisor.lock"),
            account_lock: cfg.config_dir.join("account.lock"),
        }
    }

    pub fn lock_supervisor(&self) -> Result<File> {
        lock(
            &self.supervisor_lock,
            "supervisor is already running, stop it first",
        )
    }

    // Serialize token rotation and descriptor replacement across run, policy, check and logout.
    pub fn lock_account(&self) -> Result<File> {
        lock(
            &self.account_lock,
            "another account operation is in progress, retry shortly",
        )
    }

    pub fn identity(&self) -> Result<Machine> {
        if let Some(machine) = read::<Machine>(&self.machine)? {
            ensure!(
                !machine.machine_id.is_empty() && !machine.label.is_empty(),
                "invalid machine.json"
            );
            return Ok(machine);
        }
        let machine = Machine {
            machine_id: Uuid::new_v4().to_string(),
            label: hostname()?,
        };
        save(&self.machine, &machine)?;
        Ok(machine)
    }

    pub fn heartbeat(&self) -> Result<()> {
        // Ephemeral liveness data needs atomic visibility, but forcing the
        // disk and directory to sync every 20 seconds buys no durability.
        replace_json(
            &self.heartbeat,
            &json!({"pid": std::process::id(), "at": now_ms()}),
            false,
        )
    }

    pub fn daemon_pid(&self) -> Result<Option<u32>> {
        #[derive(Deserialize)]
        struct Discovery {
            pid: Option<u32>,
        }
        Ok(read::<Discovery>(&self.discovery)?
            .and_then(|d| d.pid)
            .filter(|pid| *pid > 0))
    }

    // A crashed daemon may leave a stale PID behind. Only clean up our own
    // child's entry, and only after confirming that the process exited.
    pub fn clear_discovery(&self, pid: Option<u32>) -> Result<()> {
        if pid.is_some() && self.daemon_pid()? == pid {
            remove(&self.discovery)?;
        }
        Ok(())
    }

    pub fn set_policy(&self, policy: Policy) -> Result<()> {
        let mut settings = read::<Value>(&self.settings)?.unwrap_or_else(|| json!({}));
        ensure!(settings.is_object(), "invalid settings.json");
        settings["version"] = json!(1);
        settings["localToolPermission"] = json!(policy);
        save(&self.settings, &settings)
    }
}

fn prepare_dir(path: &Path) -> Result<&Path> {
    let dir = path.parent().context("invalid state path")?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let metadata = dir.symlink_metadata()?;
    // SAFETY: geteuid takes no arguments and has no preconditions.
    ensure!(
        metadata.is_dir()
            && metadata.uid() == unsafe { libc::geteuid() }
            && metadata.mode() & 0o022 == 0,
        "state directory must be owned by this user and not writable by others: {}",
        dir.display()
    );
    Ok(dir)
}

fn lock(path: &Path, busy: &'static str) -> Result<File> {
    prepare_dir(path)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    file.try_lock().map_err(|e| match e {
        fs::TryLockError::WouldBlock => anyhow!(busy),
        fs::TryLockError::Error(err) => err.into(),
    })?;
    Ok(file)
}

pub fn save(path: &Path, value: &impl Serialize) -> Result<()> {
    replace_json(path, value, true)
}

fn replace_json(path: &Path, value: &impl Serialize, durable: bool) -> Result<()> {
    let dir = prepare_dir(path)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    // Serialize these small records in memory to issue a single write.
    temp.write_all(&serde_json::to_vec(value)?)?;
    if durable {
        temp.as_file().sync_all()?;
    }
    temp.persist(path).map_err(|e| e.error)?;
    if durable {
        File::open(dir)?.sync_all()?;
    }
    Ok(())
}

pub fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        result => result.with_context(|| format!("cannot open {}", path.display()))?,
    };
    let meta = file.metadata()?;
    ensure!(
        meta.is_file(),
        "expected a regular file at {}",
        path.display()
    );
    if path.ends_with("credentials.json") || path.ends_with("local-exec-daemon-credential.json") {
        ensure!(
            meta.mode() & 0o077 == 0,
            "credentials must be private, use chmod 600 on {}",
            path.display()
        );
    }
    // serde diagnostics can quote untrusted fields, including secret values.
    serde_json::from_reader(std::io::BufReader::new(file))
        .map(Some)
        .map_err(|_| anyhow!("invalid JSON or unexpected format in {}", path.display()))
}

pub fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        result => result.with_context(|| format!("cannot remove {}", path.display())),
    }
}

pub fn daemon_alive(pid: Option<u32>, script: &Path) -> Result<bool> {
    let Some(pid) = pid else { return Ok(false) };
    // A stale discovery file can point to an unrelated process after reboot.
    // Match the script passed to app::spawn. Zombies have an empty cmdline.
    match fs::read(format!("/proc/{pid}/cmdline")) {
        Ok(args) => {
            Ok(args.split(|b| *b == 0).nth(1) == Some(script.as_os_str().as_encoded_bytes()))
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err).context("cannot verify the discovered daemon process"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn atomic_replace_is_private_and_rejects_insecure_input() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("private/credentials.json");
        save(&file, &json!({"value": 1})).unwrap();
        save(&file, &json!({"value": 2})).unwrap();
        assert_eq!(read::<Value>(&file).unwrap().unwrap()["value"], 2);
        assert_eq!(file.metadata().unwrap().mode() & 0o777, 0o600);
        assert_eq!(
            file.parent().unwrap().metadata().unwrap().mode() & 0o777,
            0o700
        );
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read::<Value>(&file).is_err());
        let link = dir.path().join("link");
        symlink(&file, &link).unwrap();
        assert!(read::<Value>(&link).is_err());
    }

    #[test]
    fn concurrent_writers_are_excluded_until_unlock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.lock");
        let guard = lock(&path, "busy").unwrap();
        assert!(lock(&path, "busy").is_err());
        drop(guard);
        assert!(lock(&path, "busy").is_ok());
    }
}
