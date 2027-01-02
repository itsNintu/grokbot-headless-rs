//! Browser authorization and the authenticated HTTP/Connect calls.
//! Never propagate HTTP errors verbatim. Request URLs can contain the PKCE
//! verifier, and a server error body can echo arbitrary secrets.
use std::{
    io::{self, IsTerminal, Write},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use http::{Request, request::Builder};
use serde_json::{Value, json};
use tokio::time::sleep;
use uuid::Uuid;

use crate::{
    NeedsAttention,
    config::Config,
    protocol::{self, Credentials, number},
    state::{self, Machine, Policy, State, now_ms},
    transport::Transport,
};

pub struct Backend<'a> {
    client: Transport,
    config: &'a Config,
    state: &'a State,
}

impl<'a> Backend<'a> {
    pub fn new(config: &'a Config, state: &'a State) -> Result<Self> {
        let client = Transport::new()?;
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
        // PKCE values are unpadded base64url and the ID is a UUID. All
        // variable query values are already URL-safe.
        let link = format!(
            "{}/loginDeepControl?challenge={challenge}&uuid={uuid}&mode=login&redirectTarget=sand&supportsSelectedTeamLogin=true",
            self.config.website
        );
        let poll = format!(
            "{}/auth/poll?uuid={uuid}&verifier={verifier}",
            self.config.backend
        );
        writeln!(
            io::stdout(),
            "Open this private, one-time link in a browser to sign in.\n\n{link}\n\nWaiting for authorization…"
        )?;
        let mut delay_ms = 1000;
        for _ in 0..150 {
            let Some(body) = self.client.poll(&poll).await? else {
                sleep(Duration::from_millis(delay_ms)).await;
                delay_ms = (delay_ms * 6 / 5).min(10_000);
                continue;
            };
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
            let request = Request::post(format!("{}/oauth/token", self.config.backend));
            let payload = json!({
                "client_id": self.config.client_id,
                "grant_type": "refresh_token",
                "refresh_token": account.refresh_token,
            });
            let body = self.client.post(request, &payload, "OAuth refresh").await?;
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
    ) -> Builder {
        let mut request = Request::post(format!("{}/{}", self.config.backend, path))
            .header("authorization", format!("Bearer {}", account.access_token))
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
        self.client
            .post(
                call("aiserver.v1.DashboardService/RegisterSandMachine"),
                &json!({"label": machine.label, "localToolPermission": policy}),
                "RegisterSandMachine",
            )
            .await?;
        let body = self
            .client
            .post(
                call("aiserver.v1.DashboardService/UpdateSandMachineLocalToolPermission"),
                &json!({"machineId": machine.machine_id, "localToolPermission": policy}),
                "UpdateSandMachineLocalToolPermission",
            )
            .await?;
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
        let empty = json!({});
        let payload = json!({"machineId": machine.machine_id});
        let (daemon, computer) = tokio::try_join!(
            self.client.post(
                call("sand-box/local-exec-daemon-credential"),
                &empty,
                "local daemon credential mint"
            ),
            self.client.post(
                call("aiserver.v1.GrokBotService/IssueGrokBotUserComputerCredential"),
                &payload,
                "IssueGrokBotUserComputerCredential"
            )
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
