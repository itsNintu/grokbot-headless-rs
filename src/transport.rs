//! Bounded JSON requests over HTTPS. Neither transport diagnostics nor server
//! error bodies are safe to log, as either can contain account credentials.
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use bytes::Bytes;
use http::{Request, StatusCode, request::Builder};
use http_body_util::{BodyExt, Full, Limited};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::{
    client::legacy::{Client, connect::HttpConnector},
    rt::TokioExecutor,
};
use serde_json::{Value, json};
use tokio::time::timeout;

use crate::NeedsAttention;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_RESPONSE: usize = 1024 * 1024;

pub struct Transport(Client<HttpsConnector<HttpConnector>, Full<Bytes>>);

impl Transport {
    pub fn new() -> Result<Self> {
        let connector = HttpsConnectorBuilder::new()
            .with_provider_and_native_roots(rustls::crypto::aws_lc_rs::default_provider())
            .map_err(|_| anyhow!("cannot load system CA certificates"))?
            .https_only()
            .enable_http1()
            .build();
        // Hyper does not follow redirects. Keep at most the two connections
        // used by concurrent credential mints.
        Ok(Self(
            Client::builder(TokioExecutor::new())
                .pool_max_idle_per_host(2)
                .build(connector),
        ))
    }

    pub async fn poll(&self, uri: &str) -> Result<Option<Value>> {
        let request = Request::get(uri).body(Full::default());
        let (status, bytes) = self.send(request, "OAuth poll").await?;
        if status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        decode(status, &bytes, "OAuth poll").map(Some)
    }

    pub async fn post(&self, request: Builder, body: &Value, action: &str) -> Result<Value> {
        let request = request
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(serde_json::to_vec(body)?)));
        let (status, bytes) = self.send(request, action).await?;
        decode(status, &bytes, action)
    }

    async fn send(
        &self,
        request: http::Result<Request<Full<Bytes>>>,
        action: &str,
    ) -> Result<(StatusCode, Bytes)> {
        let mut request = request.map_err(|_| anyhow!("invalid {action} request"))?;
        if let Some(header) = request.headers_mut().get_mut(http::header::AUTHORIZATION) {
            header.set_sensitive(true);
        }
        // Apply one deadline to DNS, TLS, headers and the entire response.
        timeout(REQUEST_TIMEOUT, async {
            let response = self.0.request(request).await.map_err(|err| {
                if err.is_connect() {
                    anyhow!("{action} connection or TLS failed")
                } else {
                    anyhow!("{action} request failed")
                }
            })?;
            let status = response.status();
            if !status.is_success() {
                return Ok((status, Bytes::new()));
            }
            let bytes = Limited::new(response.into_body(), MAX_RESPONSE)
                .collect()
                .await
                .map_err(|_| anyhow!("incomplete or oversized {action} response"))?
                .to_bytes();
            Ok((status, bytes))
        })
        .await
        .map_err(|_| anyhow!("{action} timed out"))?
    }
}

fn decode(status: StatusCode, bytes: &[u8], action: &str) -> Result<Value> {
    if !status.is_success() {
        let err = anyhow!("{action} returned HTTP {}", status.as_u16());
        return Err(match status.as_u16() {
            401 | 403 => err.context(NeedsAttention("check account access and sign in again")),
            300..=399 | 400 | 404 | 405 | 410 | 415 | 422 | 426 => err.context(NeedsAttention(
                "backend rejected the protocol, check the service URL and app compatibility",
            )),
            _ => err,
        });
    }
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice(bytes)
        .map_err(|_| anyhow!("{action} returned invalid JSON"))
        .context(NeedsAttention(
            "unexpected backend response, check app compatibility",
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_and_transient_responses_are_redacted() {
        for (code, permanent) in [
            (302, true),
            (401, true),
            (429, false),
            (503, false),
            (200, true),
        ] {
            let status = StatusCode::from_u16(code).unwrap();
            let err = decode(status, b"secret", "test").unwrap_err();
            assert_eq!(err.is::<NeedsAttention>(), permanent);
            assert!(!format!("{err:#}").contains("secret"));
        }
    }
}
