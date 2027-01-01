use std::{env, path::PathBuf};

use anyhow::{Context, Result, bail, ensure};
use reqwest::Url;

pub const NAME: &str = "grokbot-headless-rs";
pub const SERVICE: &str = "grokbot-headless-rs.service";
pub const REFERENCE_VERSION: &str = "0.30.0";

pub struct Config {
    pub binary: PathBuf,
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
        Self::from_vars(|key| env::var(key).ok().filter(|s| !s.is_empty()))
    }

    fn from_vars(get: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let home = PathBuf::from(get("HOME").context("HOME is unset")?);
        let path = |key, default| get(key).map(PathBuf::from).unwrap_or(default);
        let binary = path("GROK_BOT_BINARY", "/opt/Grok Bot/grok-bot".into());
        let archive = binary
            .parent()
            .context("invalid GROK_BOT_BINARY")?
            .join("resources/app.asar");
        let script = path(
            "GROK_BOT_DAEMON_SCRIPT",
            archive.join("dist/local-exec-daemon/main.cjs"),
        );
        let package_json = path("GROK_BOT_PACKAGE_JSON", archive.join("package.json"));
        let config_dir = path(
            "GROK_BOT_HEADLESS_CONFIG_DIR",
            home.join(".config").join(NAME),
        );
        let data_root = path("SAND_DATA_ROOT", home.join(".local/share").join(NAME));
        for p in [&binary, &script, &package_json, &config_dir, &data_root] {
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
        let website = service_url(
            get("SAND_CURSOR_WEBSITE_URL")
                .or_else(|| get("CURSOR_WEBSITE_URL"))
                .as_deref()
                .unwrap_or("https://cursor.com"),
            "website",
        )?;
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
            binary,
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

fn service_url(value: &str, label: &str) -> Result<String> {
    let Ok(url) = Url::parse(value) else {
        bail!("invalid {label} URL");
    };
    ensure!(
        url.scheme() == "https" && url.has_host(),
        "{label} URL must use HTTPS"
    );
    ensure!(
        url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "{label} URL must not contain credentials, a query or a fragment"
    );
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_https_even_for_loopback_and_redact_details() {
        assert_eq!(
            service_url("https://api.example.test///", "backend").unwrap(),
            "https://api.example.test"
        );
        for url in [
            "http://127.0.0.1:1234",
            "http://[::1]",
            "https://user:secret@test",
            "https://test?secret",
            "https://test#secret",
            "invalid-secret",
        ] {
            let err = service_url(url, "backend").unwrap_err();
            assert!(!err.to_string().contains("secret"));
        }
    }

    #[test]
    fn defaults_and_custom_installation() {
        let config = Config::from_vars(|k| (k == "HOME").then(|| "/home/test".into())).unwrap();
        assert_eq!(
            config.script.to_str().unwrap(),
            "/opt/Grok Bot/resources/app.asar/dist/local-exec-daemon/main.cjs"
        );
        assert_eq!(
            config.config_dir.to_str().unwrap(),
            "/home/test/.config/grokbot-headless-rs"
        );
        assert_eq!(config.backend, "https://api2.cursor.sh");
        let config = Config::from_vars(|key| {
            Some(
                match key {
                    "HOME" => "/home/test",
                    "GROK_BOT_BINARY" => "/opt/custom/client",
                    "GROK_BOT_DAEMON_SCRIPT" => "/opt/daemon.cjs",
                    "CURSOR_API_BASE_URL" => "https://fallback.test",
                    "SAND_BACKEND_URL" => "https://preferred.test/",
                    _ => return None,
                }
                .to_string(),
            )
        })
        .unwrap();
        assert_eq!(config.backend, "https://preferred.test");
        assert_eq!(
            config.package_json.to_str().unwrap(),
            "/opt/custom/resources/app.asar/package.json"
        );
        assert_eq!(config.script.to_str().unwrap(), "/opt/daemon.cjs");
    }
}
