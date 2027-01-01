//! Browser authorization and the authenticated HTTP/Connect calls.
//! Never propagate HTTP errors verbatim. Request URLs can contain the PKCE
//! verifier, and a server error body can echo arbitrary secrets.
use std::{
    io::{self, IsTerminal, Write},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use reqwest::{Client, RequestBuilder, Response, StatusCode, Url, redirect};
use serde_json::{Value, json};
use tokio::time::sleep;
use uuid::Uuid;

use crate::{
    NeedsAttention,
    config::Config,
    protocol::{self, Credentials, number},
    state::{self, Machine, Policy, State, now_ms},
};

pub struct Backend<'a> {
    client: Client,
    config: &'a Config,
    state: &'a State,
}

async fn send(request: RequestBuilder, action: &str) -> Result<Response> {
    request.send().await.map_err(|error| {
        let cause = if error.is_timeout() {
            "timed out"
        } else if error.is_connect() {
            "connection or TLS failed"
        } else {
            "request failed"
        };
        anyhow!("{action} {cause}")
    })
}

async fn response_json(mut response: Response, action: &str) -> Result<Value> {
    let status = response.status();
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
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| anyhow!("cannot read {action} response"))?
    {
        ensure!(
            bytes.len() + chunk.len() <= 1024 * 1024,
            "{action} response is too large"
        );
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| anyhow!("{action} returned invalid JSON"))
        .context(NeedsAttention(
            "unexpected backend response, check app compatibility",
        ))
}

impl<'a> Backend<'a> {
    pub fn new(config: &'a Config, state: &'a State) -> Result<Self> {
        let client = Client::builder()
            .https_only(true)
            .redirect(redirect::Policy::none())
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|_| anyhow!("cannot initialize HTTPS client"))?;
        Ok(Self {
            client,
            config,
            state,
        })
    }

    pub async fn login(&self) -> Result<()> {
        ensure!(
            io::stdout().is_terminal(),
            "login requires an interactive terminal to protect the one-time link"
        );
        let _supervisor = self.state.lock_supervisor()?;
        let _account = self.state.lock_account()?;
        let (verifier, challenge) = protocol::pkce()?;
        let uuid = Uuid::new_v4().to_string();
        let mut link = Url::parse(&self.config.website)?.join("/loginDeepControl")?;
        link.query_pairs_mut()
            .append_pair("challenge", &challenge)
            .append_pair("uuid", &uuid)
            .append_pair("mode", "login")
            .append_pair("redirectTarget", "sand")
            .append_pair("supportsSelectedTeamLogin", "true");
        let mut poll = Url::parse(&format!("{}/auth/poll", self.config.backend))?;
        poll.query_pairs_mut()
            .append_pair("uuid", &uuid)
            .append_pair("verifier", &verifier);
        writeln!(
            io::stdout(),
            "Open this private, one-time link in a browser to sign in.\n\n{link}\n\nWaiting for authorization…"
        )?;
        let mut delay_ms = 1000;
        for _ in 0..150 {
            let response = send(self.client.get(poll.clone()), "OAuth poll").await?;
            if response.status() == StatusCode::NOT_FOUND {
                sleep(Duration::from_millis(delay_ms)).await;
                delay_ms = (delay_ms * 6 / 5).min(10_000);
                continue;
            }
            let body = response_json(response, "OAuth poll").await?;
            let mut account: Credentials = serde_json::from_value(body)
                .map_err(|_| anyhow!("OAuth poll returned incomplete credentials"))?;
            account.backend_url.clone_from(&self.config.backend);
            self.save_credentials(&mut account)?;
            println!(
                "Account authorized. Register this computer with grokbot-headless-rs policy ask."
            );
            return Ok(());
        }
        bail!("OAuth sign-in timed out")
    }

    fn save_credentials(&self, account: &mut Credentials) -> Result<()> {
        account.validate()?;
        account.saved_at_ms = now_ms();
        state::save(&self.state.credentials, account)
    }

    async fn account(&self) -> Result<Credentials> {
        let mut account = state::read::<Credentials>(&self.state.credentials)
            .context(NeedsAttention("cannot load account credentials"))?
            .context(NeedsAttention(
                "no account credentials, run grokbot-headless-rs login",
            ))?;
        account
            .validate()
            .context(NeedsAttention("invalid account credentials"))?;
        ensure!(
            account.backend_url == self.config.backend,
            NeedsAttention(
                "saved credentials belong to a different backend, check the URL or log in again"
            )
        );
        if protocol::expires_soon(&account.access_token, now_ms()) {
            let request = self
                .client
                .post(format!("{}/oauth/token", self.config.backend))
                .json(&json!({
                    "client_id": self.config.client_id,
                    "grant_type": "refresh_token",
                    "refresh_token": account.refresh_token,
                }));
            let response = send(request, "OAuth refresh").await?;
            let body = response_json(response, "OAuth refresh").await?;
            ensure!(
                body["shouldLogout"] != true,
                NeedsAttention(
                    "OAuth refresh rejected, sign in again with grokbot-headless-rs login"
                )
            );
            let token = |camel: &str, snake: &str| {
                body[camel]
                    .as_str()
                    .or_else(|| body[snake].as_str())
                    .filter(|s| !s.is_empty())
            };
            account.access_token = token("accessToken", "access_token")
                .context(NeedsAttention("OAuth refresh returned no access token"))?
                .to_owned();
            if let Some(rotated) = token("refreshToken", "refresh_token") {
                account.refresh_token = rotated.to_owned();
            }
            self.save_credentials(&mut account)?;
        }
        Ok(account)
    }

    fn authenticated(
        &self,
        path: &str,
        version: &str,
        machine: &Machine,
        account: &Credentials,
    ) -> RequestBuilder {
        let mut request = self
            .client
            .post(format!("{}/{}", self.config.backend, path))
            .bearer_auth(&account.access_token)
            .header(
                "x-cursor-checksum",
                protocol::checksum(&machine.machine_id, now_ms()),
            )
            .header("x-cursor-client-type", "sand")
            .header("x-cursor-client-version", version)
            .header("x-sand-box-namespace", "prod")
            .header("x-ghost-mode", "true")
            .header("x-request-id", Uuid::new_v4().to_string());
        if path.starts_with("aiserver.") {
            request = request.header("connect-protocol-version", "1");
        }
        match &account.selected_team_id {
            Value::String(s) if !s.is_empty() => request.header("x-cursor-team-id", s),
            Value::Number(n) => request.header("x-cursor-team-id", n.to_string()),
            _ => request,
        }
    }

    pub async fn policy(&self, version: &str, policy: Policy) -> Result<()> {
        let _guard = self.state.lock_account()?;
        let account = self.account().await?;
        let machine = self.state.identity()?;
        let call = |path| self.authenticated(path, version, &machine, &account);
        let register = call("aiserver.v1.DashboardService/RegisterSandMachine")
            .json(&json!({"label": machine.label, "localToolPermission": policy}));
        let response = send(register, "RegisterSandMachine").await?;
        response_json(response, "RegisterSandMachine").await?;
        let update = call("aiserver.v1.DashboardService/UpdateSandMachineLocalToolPermission")
            .json(&json!({"machineId": machine.machine_id, "localToolPermission": policy}));
        let response = send(update, "UpdateSandMachineLocalToolPermission").await?;
        let body = response_json(response, "UpdateSandMachineLocalToolPermission").await?;
        ensure!(
            body["machine"]["machineId"] == machine.machine_id,
            "backend returned a different machine ID"
        );
        ensure!(
            body["machine"]["localToolPermission"] == json!(policy),
            "backend did not grant policy {policy}, local policy unchanged"
        );
        self.state.set_policy(policy)
    }

    /// Returns the machine and the earliest expiry of the two runtime credentials.
    pub async fn renew(&self, version: &str) -> Result<(Machine, u64)> {
        let _guard = self.state.lock_account()?;
        let account = self.account().await?;
        let machine = self.state.identity()?;
        let call = |path| self.authenticated(path, version, &machine, &account);
        let daemon = call("sand-box/local-exec-daemon-credential").json(&json!({}));
        let computer = call("aiserver.v1.GrokBotService/IssueGrokBotUserComputerCredential")
            .json(&json!({"machineId": machine.machine_id}));
        let mint =
            async |request, action| response_json(send(request, action).await?, action).await;
        let (daemon, computer) = tokio::try_join!(
            mint(daemon, "local daemon credential mint"),
            mint(computer, "IssueGrokBotUserComputerCredential")
        )?;
        for reply in [&daemon, &computer] {
            reply["credential"]
                .as_str()
                .filter(|s| !s.is_empty())
                .context(NeedsAttention(
                    "backend returned an empty runtime credential",
                ))?;
        }
        let mut expiry = number(&computer["expiresAtMs"])
            .context(NeedsAttention("missing user-computer credential expiry"))?;
        let mut descriptor = json!({
            "credential": daemon["credential"],
            "backendUrl": self.config.backend,
            "userComputer": {
                "credential": computer["credential"],
                "machineId": machine.machine_id,
                "expiresAtMs": expiry,
                "accountScope": protocol::account_scope(&account.access_token),
                "serverAuthoritative": computer["serverAuthoritative"] == true,
            }
        });
        if let Some(daemon_expiry) = number(&daemon["expiresAtMs"]) {
            expiry = expiry.min(daemon_expiry);
            descriptor["expiresAtMs"] = json!(daemon_expiry);
        }
        ensure!(
            expiry > now_ms(),
            "backend returned expired credentials, check the system clock"
        );
        state::save(&self.state.descriptor, &descriptor)?;
        Ok((machine, expiry))
    }
}
