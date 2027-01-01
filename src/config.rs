use std::{
    env, fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use http::Uri;

pub const NAME: &str = "grokbot-headless-rs";
pub const SERVICE: &str = "grokbot-headless-rs.service";
pub const REFERENCE_VERSION: &str = "0.30.0";

pub struct Config {
    pub runtime: PathBuf,
    pub script: PathBuf,
    pub package_json: PathBuf,
    pub config_dir: PathBuf,
    pub data_root: PathBuf,
    pub backend: String,
    pub website: String,
    pub client_id: String,
    pub version_override: Option<String>,
}

impl Config {
    pub fn load() -> Result<Self> {
        Self::from_vars(
            |key| env::var(key).ok().filter(|s| !s.is_empty()),
            Path::new("/usr/lib"),
        )
    }

    fn from_vars(get: impl Fn(&str) -> Option<String>, lib: &Path) -> Result<Self> {
        let home = PathBuf::from(get("HOME").context("HOME is unset")?);
        let path = |key, default| get(key).map(PathBuf::from).unwrap_or(default);
        let custom = get("GROK_BOT_BINARY").map(PathBuf::from);
        let binary = custom
            .as_deref()
            .unwrap_or(Path::new("/opt/Grok Bot/grok-bot"));
        let archive = binary
            .parent()
            .context("invalid GROK_BOT_BINARY")?
            .join("resources/app.asar");
        let script = path(
            "GROK_BOT_DAEMON_SCRIPT",
            archive.join("dist/local-exec-daemon/main.cjs"),
        );
        let package_json = path("GROK_BOT_PACKAGE_JSON", archive.join("package.json"));
        // Recent Grok Bot launchers start the GUI even in Node mode. Keep
        // their archive in place and run it with Arch's ASAR-aware Electron.
        // An explicit binary retains its original meaning for custom installs.
        let runtime = get("GROK_BOT_RUNTIME")
            .map(PathBuf::from)
            .or_else(|| custom.clone())
            .or_else(|| system_electron(lib))
            .unwrap_or_else(|| binary.to_owned());
        let config_dir = path(
            "GROK_BOT_HEADLESS_CONFIG_DIR",
            home.join(".config").join(NAME),
        );
        let data_root = path("SAND_DATA_ROOT", home.join(".local/share").join(NAME));
        for p in [
            binary,
            &runtime,
            &script,
            &package_json,
            &config_dir,
            &data_root,
        ] {
            ensure!(
                p.is_absolute()
                    && !p
                        .as_os_str()
                        .as_encoded_bytes()
                        .iter()
                        .any(u8::is_ascii_control),
                "use absolute paths without control characters"
            );
        }
        let backend = service_url(
            get("SAND_BACKEND_URL")
                .or_else(|| get("CURSOR_API_BASE_URL"))
                .as_deref()
                .unwrap_or("https://api2.cursor.sh"),
            "backend",
        )?;
        let backend = backend.to_string().trim_end_matches('/').to_owned();
        let website = service_url(
            get("SAND_CURSOR_WEBSITE_URL")
                .or_else(|| get("CURSOR_WEBSITE_URL"))
                .as_deref()
                .unwrap_or("https://cursor.com"),
            "website",
        )?;
        // The reference resolves /loginDeepControl relative to the origin.
        let website = format!(
            "https://{}",
            website.authority().context("missing website host")?
        );
        let client_id =
            get("SAND_AUTH_CLIENT_ID").unwrap_or_else(|| "KbZUR41cY7W6zRSdpSUJ7I7mLYBKOCmB".into());
        let version_override = get("SAND_CLIENT_APP_VERSION");
        if let Some(ref version) = version_override {
            ensure!(
                semver::Version::parse(version).is_ok(),
                "invalid SAND_CLIENT_APP_VERSION"
            );
        }
        Ok(Self {
            runtime,
            script,
            package_json,
            config_dir,
            data_root,
            backend,
            website,
            client_id,
            version_override,
        })
    }

    pub fn client_version<'a>(&'a self, installed: &'a str) -> &'a str {
        self.version_override.as_deref().unwrap_or(installed)
    }
}

// Arch installs /usr/lib/electron<major>/electron. Skip desktop wrappers
// that inject user flags and avoid relying on a login shell's PATH at boot.
fn system_electron(lib: &Path) -> Option<PathBuf> {
    fs::read_dir(lib)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let major = entry
                .file_name()
                .to_str()?
                .strip_prefix("electron")?
                .parse::<u32>()
                .ok()?;
            let runtime = entry.path().join("electron");
            runtime.is_file().then_some((major, runtime))
        })
        .max_by_key(|(major, _)| *major)
        .map(|(_, path)| path)
}

fn service_url(value: &str, label: &str) -> Result<Uri> {
    let Ok(uri) = value.parse::<Uri>() else {
        bail!("invalid {label} URL");
    };
    ensure!(
        uri.scheme_str() == Some("https"),
        "{label} URL must use HTTPS"
    );
    let Some(authority) = uri.authority() else {
        bail!("missing {label} host");
    };
    ensure!(
        !authority.host().is_empty()
            && !authority.as_str().contains('@')
            && !value.contains(['?', '#', '\\'])
            && value.is_ascii(),
        "{label} URL must not contain credentials, a query or a fragment"
    );
    ensure!(
        authority.as_str() == authority.host() || authority.port_u16().is_some(),
        "invalid {label} port"
    );
    Ok(uri)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_https_even_for_loopback_and_redact_details() {
        assert_eq!(
            service_url("https://[::1]:8080/api", "backend").unwrap(),
            "https://[::1]:8080/api"
        );
        for url in [
            "http://127.0.0.1:1234",
            "http://[::1]",
            "https://user:secret@test",
            "https://test?secret",
            "https://test#secret",
            "https://test:bad",
            "https://test:65536",
            "https://test\\@secret",
            "invalid-secret",
        ] {
            let err = service_url(url, "backend").unwrap_err();
            assert!(!err.to_string().contains("secret"));
        }
    }

    #[test]
    fn defaults_and_custom_installation() {
        let lib = tempfile::tempdir().unwrap();
        let defaults = |k: &str| (k == "HOME").then(|| "/home/test".into());
        let config = Config::from_vars(defaults, lib.path()).unwrap();
        assert_eq!(config.runtime, Path::new("/opt/Grok Bot/grok-bot"));
        assert_eq!(
            config.script.to_str().unwrap(),
            "/opt/Grok Bot/resources/app.asar/dist/local-exec-daemon/main.cjs"
        );
        assert_eq!(
            config.config_dir.to_str().unwrap(),
            "/home/test/.config/grokbot-headless-rs"
        );
        assert_eq!(config.backend, "https://api2.cursor.sh");
        for name in ["electron9", "electron43", "electron-beta"] {
            let dir = lib.path().join(name);
            fs::create_dir(&dir).unwrap();
            fs::File::create(dir.join("electron")).unwrap();
        }
        let system = Config::from_vars(defaults, lib.path()).unwrap();
        assert_eq!(system.runtime, lib.path().join("electron43/electron"));
        assert_eq!(system.script, config.script);
        assert_eq!(system.package_json, config.package_json);
        let config = Config::from_vars(
            |key| {
                Some(
                    match key {
                        "HOME" => "/home/test",
                        "GROK_BOT_BINARY" => "/opt/custom/client",
                        "GROK_BOT_DAEMON_SCRIPT" => "/opt/daemon.cjs",
                        "CURSOR_API_BASE_URL" => "https://fallback.test",
                        "SAND_BACKEND_URL" => "https://preferred.test/",
                        "CURSOR_WEBSITE_URL" => "https://website.test/some/path",
                        _ => return None,
                    }
                    .to_string(),
                )
            },
            lib.path(),
        )
        .unwrap();
        assert_eq!(config.runtime, Path::new("/opt/custom/client"));
        assert_eq!(config.backend, "https://preferred.test");
        assert_eq!(config.website, "https://website.test");
        assert_eq!(
            config.package_json.to_str().unwrap(),
            "/opt/custom/resources/app.asar/package.json"
        );
        assert_eq!(config.script.to_str().unwrap(), "/opt/daemon.cjs");
    }
}
