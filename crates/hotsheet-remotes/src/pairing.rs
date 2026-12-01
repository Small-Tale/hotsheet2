//! HS2-GQNA1G: host-approved pairing without a browser. The existing remote
//! registry verifies the authenticated identity before storing either credential.

use super::{
    RemoteRuntime, bounded_remote_agent, client_config, connection_failed, read_remote_json, send,
};
use anyhow::{Context, Result, bail, ensure};
use hotsheet_sync::secret::SecretString;
use hotsheet_ticketing::remote_servers::{
    RegisterRemote, RemoteCredentials, RemoteDiscovery, RemoteError, RemoteFailure,
    normalize_remote_origin,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs::File,
    io::Read,
    path::Path,
    time::{Duration, Instant},
};
use ureq::http::{StatusCode, header};

const WAIT_MS: u64 = 8_000;
const APPROVAL_WINDOW: Duration = Duration::from_secs(15 * 60);
const MAX_REPLY_BYTES: usize = 64 * 1024;
const MAX_CA_BYTES: u64 = 1024 * 1024;

#[derive(Deserialize)]
struct PendingPairing {
    id: String,
    challenge: SecretString,
    server_id: String,
}

#[derive(Deserialize)]
struct PairedDevice {
    server_id: String,
}

impl RemoteRuntime {
    pub fn pair(
        &self,
        origin: &str,
        label: &str,
        ca_path: Option<&Path>,
        report_approval: impl FnOnce(&str),
    ) -> Result<RemoteDiscovery> {
        let origin = normalize_remote_origin(origin)?;
        ensure!(
            ca_path.is_none() || origin.starts_with("https://"),
            "--ca-file requires HTTPS"
        );
        if let Some(existing) = self
            .list()?
            .into_iter()
            .find(|remote| !remote.revoked && remote.origin == origin)
        {
            let discovery = self.discover(&existing.id)?;
            if let Some(failure) = discovery.failure {
                return Err(RemoteError::Verification(failure)).context(
                    "This origin already has a binding. Renew or review it before pairing again",
                );
            }
            return Ok(discovery);
        }

        let ca_pem = ca_path.map(read_ca).transpose()?;
        let tls = if origin.starts_with("https://") {
            Some(client_config(ca_pem.as_deref(), None).map_err(RemoteError::Verification)?)
        } else {
            None
        };
        let agent = bounded_remote_agent(tls);
        let pending = pairing_request(
            &agent,
            &origin,
            "/remote-auth/pair",
            &json!({ "label": label }),
        )?;
        ensure!(
            pending.status() == StatusCode::CREATED,
            "The host refused the pairing request"
        );
        let pending: PendingPairing =
            read_remote_json(pending, MAX_REPLY_BYTES).map_err(RemoteError::Verification)?;
        ensure!(
            canonical_id(&pending.id)
                && canonical_id(&pending.server_id)
                && !pending.challenge.is_empty(),
            "The host sent an invalid pairing challenge"
        );
        report_approval(&pending.id);
        let mut credentials = redeem(&agent, &origin, &pending)?;
        credentials.ca_pem = ca_pem;
        Ok(self.register(RegisterRemote {
            id: ulid::Ulid::new().to_string(),
            label: label.to_owned(),
            origin,
            expected_server_id: pending.server_id,
            credentials,
        })?)
    }
}

fn canonical_id(id: &str) -> bool {
    id.parse::<ulid::Ulid>()
        .is_ok_and(|ulid| ulid.to_string() == id)
}

fn read_ca(path: &Path) -> Result<String> {
    let mut ca = String::new();
    File::open(path)
        .and_then(|file| file.take(MAX_CA_BYTES + 1).read_to_string(&mut ca))
        .context("Could not read the pairing CA file")?;
    ensure!(
        ca.len() as u64 <= MAX_CA_BYTES,
        "The pairing CA exceeds its size limit"
    );
    Ok(ca)
}

fn pairing_request(
    agent: &ureq::Agent,
    origin: &str,
    path: &str,
    body: &Value,
) -> Result<ureq::http::Response<ureq::Body>> {
    let body = serde_json::to_vec(body)?;
    let response = send(
        agent,
        "POST",
        &format!("{origin}{path}"),
        &[
            ("Origin", origin.to_owned()),
            ("Content-Type", "application/json".to_owned()),
        ],
        Some(&body),
    )
    .map_err(|error| {
        RemoteError::Verification(if connection_failed(&error) {
            RemoteFailure::Unreachable
        } else {
            RemoteFailure::TrustFailed
        })
    })?;
    ensure!(
        !response.status().is_redirection(),
        RemoteError::Verification(RemoteFailure::Redirect)
    );
    Ok(response)
}

fn redeem(
    agent: &ureq::Agent,
    origin: &str,
    pending: &PendingPairing,
) -> Result<RemoteCredentials> {
    let deadline = Instant::now() + APPROVAL_WINDOW;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        ensure!(!remaining.is_zero(), "Pairing approval expired");
        let wait_ms = (remaining.as_millis() as u64).clamp(1, WAIT_MS);
        let sent = Instant::now();
        let response = pairing_request(
            agent,
            origin,
            "/remote-auth/redeem",
            &json!({ "id": pending.id, "challenge": pending.challenge.expose(), "wait_ms": wait_ms }),
        )?;
        match response.status() {
            StatusCode::OK => return credentials(response, origin, &pending.server_id),
            StatusCode::ACCEPTED => ensure!(
                sent.elapsed() >= Duration::from_millis(wait_ms.saturating_sub(100)),
                "The host returned a pending reply before the approval wait elapsed"
            ),
            StatusCode::CONFLICT => bail!(
                "This host does not support waiting for approval in the CLI. Update the host or pair in the desktop app."
            ),
            StatusCode::GONE => bail!("Pairing approval expired"),
            StatusCode::UNAUTHORIZED => {
                bail!("Pairing was rejected or the challenge is no longer valid")
            }
            status => bail!("The host refused pairing redemption ({status})"),
        }
    }
}

fn credentials(
    response: ureq::http::Response<ureq::Body>,
    origin: &str,
    server_id: &str,
) -> Result<RemoteCredentials> {
    let cookie = |name| {
        response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .find_map(|value| {
                let (key, value) = value.to_str().ok()?.split(';').next()?.split_once('=')?;
                (key == name).then(|| value.to_owned())
            })
    };
    let token = cookie("hs2_remote_session").context("The host did not issue a pairing session")?;
    let csrf = cookie("hs2_remote_csrf").context("The host did not issue the write proof")?;
    let device: PairedDevice =
        read_remote_json(response, MAX_REPLY_BYTES).map_err(RemoteError::Verification)?;
    ensure!(
        device.server_id == server_id,
        RemoteError::Verification(RemoteFailure::IdentityChanged)
    );
    Ok(RemoteCredentials {
        bearer_secret: format!("session:{token}").into(),
        session_origin: Some(origin.to_owned()),
        session_csrf: Some(csrf.into()),
        ca_pem: None,
        client_certificate_pem: None,
        client_key_pem: None,
    })
}
