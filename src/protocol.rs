//! Wire-format helpers for the internal protocol used by the Node controller.

use anyhow::{Result, ensure};
use aws_lc_rs::digest::{SHA256, digest};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub fn pkce() -> Result<(String, String)> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)?;
    let verifier = URL_SAFE_NO_PAD.encode(bytes);
    let challenge = URL_SAFE_NO_PAD.encode(digest(&SHA256, verifier.as_bytes()));
    Ok((verifier, challenge))
}

pub fn checksum(machine_id: &str, now_ms: u64) -> String {
    // JavaScript masks shift counts to 5 bits. Shifts by 40 and 32 repeat
    // the low two bytes, followed by the full big-endian 32-bit value.
    let [a, b, c, d] = ((now_ms / 1_000_000) as u32).to_be_bytes();
    let mut bytes = [c, d, a, b, c, d];
    let mut previous = 165;
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = (*byte ^ previous).wrapping_add(i as u8);
        previous = *byte;
    }
    URL_SAFE_NO_PAD.encode(bytes) + machine_id
}

pub fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

// JWT payloads are hints for scheduling and account scope only. Authentication
// and authorization are decided by the service.
fn claims(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?.trim_end_matches('=');
    let bytes = URL_SAFE_NO_PAD.decode(payload).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn expires_soon(token: &str, now_ms: u64) -> bool {
    let exp = claims(token).and_then(|payload| number(&payload["exp"]));
    exp.is_none_or(|s| s.saturating_mul(1000) <= now_ms.saturating_add(300_000))
}

pub fn account_scope(token: &str) -> String {
    let payload = claims(token).unwrap_or_default();
    let id = payload["sub"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(token);
    use std::fmt::Write;
    let mut hex = String::with_capacity(64);
    for byte in digest(&SHA256, id.as_bytes()).as_ref() {
        write!(hex, "{byte:02x}").expect("writing to String");
    }
    hex
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Credentials {
    #[serde(alias = "access_token")]
    pub access_token: String,
    #[serde(alias = "refresh_token")]
    pub refresh_token: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub selected_team_id: Value,
    #[serde(default)]
    pub saved_at_ms: u64,
    #[serde(default)]
    pub backend_url: String,
}

impl Credentials {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.access_token.trim().is_empty() && !self.refresh_token.trim().is_empty(),
            "missing access or refresh token, run grokbot-headless-rs login"
        );
        ensure!(
            matches!(
                self.selected_team_id,
                Value::Null | Value::Number(_) | Value::String(_)
            ),
            "invalid account team ID"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn js_shift_and_overflow_semantics() {
        assert_eq!(
            checksum("machine-123", 1_788_370_000_000),
            "7D9BXRjPmachine-123"
        );
    }

    #[test]
    fn verifier_and_challenge_are_unpadded_base64url() {
        let (verifier, challenge) = pkce().unwrap();
        assert_eq!(verifier.len(), 43);
        assert_eq!(URL_SAFE_NO_PAD.decode(&verifier).unwrap().len(), 32);
        assert_eq!(
            challenge,
            URL_SAFE_NO_PAD.encode(digest(&SHA256, verifier.as_bytes()))
        );
    }

    #[test]
    fn jwt_subject_and_renewal_margin() {
        let payload = URL_SAFE_NO_PAD.encode(br#"{"sub":"user-123","exp":1000}"#);
        let token = format!("header.{payload}.signature");
        assert_eq!(
            account_scope(&token),
            "fcdec6df4d44dbc637c7c5b58efface52a7f8a88535423430255be0bb89bedd8"
        );
        assert!(!expires_soon(&token, 699_000));
        assert!(expires_soon(&token, 701_000));
        assert!(expires_soon(&token, 1_001_000));
        assert!(expires_soon("opaque", 0));
        assert!(expires_soon("x.e30.x", 0));
        assert_eq!(
            account_scope("opaque"),
            "6d229884c1268bb0ab32d8da315d0fe52f9147228bd830a37bc9fb28a954940d"
        );
    }

    #[test]
    fn oauth_requires_both_tokens_and_accepts_both_spellings() {
        for body in [
            json!({"accessToken":"a","refreshToken":"b"}),
            json!({"access_token":"a","refresh_token":"b"}),
        ] {
            assert!(
                serde_json::from_value::<Credentials>(body)
                    .unwrap()
                    .validate()
                    .is_ok()
            );
        }
        let empty = json!({"accessToken":"a","refreshToken":""});
        assert!(
            serde_json::from_value::<Credentials>(empty)
                .unwrap()
                .validate()
                .is_err()
        );
        assert!(serde_json::from_str::<Credentials>("{}").is_err());
    }
}
