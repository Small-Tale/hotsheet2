//! A third-party `claim_backend` package sample that is the backend itself (HS2-SC7B2V,
//! docs/38 §38.10.1).
//!
//! Claims live in one JSON file per backend configuration in the plugin's data directory
//! (`HOTSHEET_PLUGIN_DATA_DIR`), behind an exclusive file lock. Every Hot Sheet process
//! (the server, and each CLI or MCP command) runs its own copy, and the lock keeps acquire
//! atomic across all of them. The plugin owns what a backend owns: atomic acquire, the
//! fencing counter (kept across release and expiry) and its clock. It never sees a renewal
//! token, only its SHA-256 digest, and it stores nothing from a request's settings.
//!
//! It answers `Describe` with `exclusive_with_fencing` and wait mechanism `none`, so the
//! host never parks on it. `redaction_probe = "on"` writes the configured token to the
//! plugin log to show that the host redacts it (docs/38 §38.7); a real backend never logs
//! a credential.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use hotsheet_plugin_protocol::claim_backend::{self, method};
use hotsheet_plugin_protocol::serve::{CallContext, Handler, ServeOptions, serve};
use hotsheet_plugin_protocol::{Payload, PluginError, Transport, code, v1};
use serde_json::{Value, json};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn failure(code: &str, message: &str) -> v1::ClaimBackendFailure {
    v1::ClaimBackendFailure {
        code: code.to_owned(),
        message: message.to_owned(),
        holder: None,
    }
}

fn claim(stored: &Value) -> v1::ClaimBackendClaim {
    v1::ClaimBackendClaim {
        claim_id: stored["claim_id"].as_str().unwrap_or_default().to_owned(),
        fencing_token: stored["fencing"].as_u64().unwrap_or_default(),
        acquired_at_ms: stored["acquired"].as_u64().unwrap_or_default(),
        expires_at_ms: stored["expires"].as_u64().unwrap_or_default(),
        metadata: stored["metadata"]
            .as_object()
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default(),
    }
}

fn live(slot: &Value, now: u64) -> bool {
    slot["claim"]["expires"].as_u64().is_some_and(|e| e > now)
}

fn claim_reply(stored: &Value) -> v1::ClaimBackendClaimReply {
    v1::ClaimBackendClaimReply {
        claim: Some(claim(stored)),
        ..Default::default()
    }
}

fn refused(failure: v1::ClaimBackendFailure) -> v1::ClaimBackendClaimReply {
    v1::ClaimBackendClaimReply {
        failure: Some(failure),
        ..Default::default()
    }
}

/// One configuration's claim file, locked for one operation.
struct Store {
    file: File,
    state: Value,
}

impl Store {
    fn open(context: Option<&v1::ClaimBackendContext>) -> Result<Store, PluginError> {
        let context = context
            .filter(|c| !c.configuration_id.is_empty())
            .ok_or_else(|| PluginError::invalid_argument("no backend configuration"))?;
        let id = &context.configuration_id;
        if !id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        {
            return Err(PluginError::invalid_argument("invalid configuration id"));
        }
        let dir = std::env::var_os("HOTSHEET_PLUGIN_DATA_DIR")
            .map(PathBuf::from)
            .ok_or_else(|| PluginError::internal("no plugin data directory"))?;
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join(format!("claims-{id}.json")))
            .map_err(|_| PluginError::internal("could not open the claim file"))?;
        file.lock()
            .map_err(|_| PluginError::internal("could not lock the claim file"))?;
        let mut text = String::new();
        file.read_to_string(&mut text)
            .map_err(|_| PluginError::internal("could not read the claim file"))?;
        let state = serde_json::from_str(&text).unwrap_or_else(|_| json!({}));
        Ok(Store { file, state })
    }

    fn save(&mut self) -> Result<(), PluginError> {
        let text = self.state.to_string();
        self.file
            .seek(SeekFrom::Start(0))
            .and_then(|_| self.file.set_len(0))
            .and_then(|()| self.file.write_all(text.as_bytes()))
            .and_then(|()| self.file.sync_data())
            .map_err(|_| PluginError::internal("could not write the claim file"))
    }
}

#[derive(Default)]
struct ExampleBackend;

impl ExampleBackend {
    fn describe() -> v1::ClaimBackendDescribeReply {
        v1::ClaimBackendDescribeReply {
            display_name: "Example file claims".to_owned(),
            description: "Keeps claims in a locked file in the plugin's data directory.".to_owned(),
            guarantee: "exclusive_with_fencing".to_owned(),
            wait: "none".to_owned(),
            max_metadata_entries: Some(16),
            max_metadata_bytes: Some(4096),
            max_lease_seconds: Some(3600),
            settings: vec![
                v1::ClaimBackendSettingField {
                    key: "token".to_owned(),
                    label: "Access token".to_owned(),
                    kind: "secret".to_owned(),
                    ..Default::default()
                },
                v1::ClaimBackendSettingField {
                    key: "redaction_probe".to_owned(),
                    label: "Log the token (redaction demo)".to_owned(),
                    kind: "choice".to_owned(),
                    choices: vec!["off".to_owned(), "on".to_owned()],
                    default: Some("off".to_owned()),
                    ..Default::default()
                },
            ],
        }
    }

    fn probe(context: Option<&v1::ClaimBackendContext>, ctx: &CallContext) {
        if let Some(context) = context
            && context.settings.get("redaction_probe").map(String::as_str) == Some("on")
        {
            let token = context.settings.get("token").cloned().unwrap_or_default();
            let _ = ctx.log("warn", format!("redaction probe token={token}")); // host log is best-effort
            eprintln!("redaction probe token={token}");
        }
    }

    fn acquire(
        request: &v1::ClaimBackendAcquireRequest,
    ) -> Result<v1::ClaimBackendClaimReply, PluginError> {
        let mut store = Store::open(request.context.as_ref())?;
        let now = now_ms();
        let slot = store.state[&request.target].clone();
        if live(&slot, now) {
            let mut held = failure("held_by", "the resource is held");
            held.holder = Some(claim(&slot["claim"]));
            return Ok(refused(held));
        }
        let fence = slot["fence"].as_u64().unwrap_or(0) + 1;
        let stored = json!({
            "claim_id": request.claim_id,
            "fencing": fence,
            "acquired": now,
            "expires": now.saturating_add(request.duration_ms),
            "metadata": request.metadata,
            "digest": request.token_digest,
        });
        store.state[&request.target] = json!({ "fence": fence, "claim": stored });
        store.save()?;
        Ok(claim_reply(&store.state[&request.target]["claim"]))
    }

    /// Renew (`duration_ms` set) or release the claim `claim_id` holds with `digest`.
    fn holder_op(
        context: Option<&v1::ClaimBackendContext>,
        target: &str,
        claim_id: &str,
        digest: &str,
        renew: Option<u64>,
    ) -> Result<v1::ClaimBackendClaimReply, PluginError> {
        let mut store = Store::open(context)?;
        let now = now_ms();
        let slot = store.state[target].clone();
        let held = &slot["claim"];
        let reply = if held.is_null() {
            refused(failure("token_invalid", "no claim"))
        } else if held["claim_id"] != claim_id {
            refused(failure("not_holder", "another claim holds the resource"))
        } else if held["digest"] != digest {
            refused(failure("token_invalid", "the token does not match"))
        } else if !live(&slot, now) {
            if renew.is_none() {
                store.state[target]["claim"] = Value::Null;
            }
            refused(failure("expired", "the claim lapsed"))
        } else if let Some(duration) = renew {
            store.state[target]["claim"]["expires"] = json!(now.saturating_add(duration));
            claim_reply(&store.state[target]["claim"])
        } else {
            let ended = claim_reply(held);
            store.state[target]["claim"] = Value::Null;
            ended
        };
        store.save()?;
        Ok(reply)
    }

    fn get(
        request: &v1::ClaimBackendGetRequest,
    ) -> Result<v1::ClaimBackendClaimReply, PluginError> {
        let store = Store::open(request.context.as_ref())?;
        let slot = &store.state[&request.target];
        Ok(if live(slot, now_ms()) {
            claim_reply(&slot["claim"])
        } else {
            v1::ClaimBackendClaimReply::default()
        })
    }

    fn list(
        request: &v1::ClaimBackendListRequest,
    ) -> Result<v1::ClaimBackendListReply, PluginError> {
        let store = Store::open(request.context.as_ref())?;
        let prefix = format!("{}/", request.namespace);
        let now = now_ms();
        let claims = store
            .state
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, slot)| key.starts_with(&prefix) && live(slot, now))
            .map(|(key, slot)| v1::ClaimBackendListed {
                resource: key[prefix.len()..].to_owned(),
                claim: Some(claim(&slot["claim"])),
            })
            .collect();
        Ok(v1::ClaimBackendListReply {
            claims,
            ..Default::default()
        })
    }

    fn namespaces(
        request: &v1::ClaimBackendNamespacesRequest,
    ) -> Result<v1::ClaimBackendNamespacesReply, PluginError> {
        let store = Store::open(request.context.as_ref())?;
        let mut namespaces: Vec<String> = store
            .state
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(key, _)| key.split('/').next().map(str::to_owned))
            .collect();
        namespaces.sort();
        namespaces.dedup();
        Ok(v1::ClaimBackendNamespacesReply {
            namespaces,
            ..Default::default()
        })
    }

    fn verify(
        request: &v1::ClaimBackendVerifyFencingRequest,
    ) -> Result<v1::ClaimBackendVerifyFencingReply, PluginError> {
        let store = Store::open(request.context.as_ref())?;
        let slot = &store.state[&request.target];
        let current = slot["fence"].as_u64().unwrap_or(0);
        let token = request.fencing_token;
        let failure = if token == 0 || token > current {
            Some(failure("invalid", "this fencing token was never issued"))
        } else if token < current {
            Some(failure("not_holder", "a later grant exists"))
        } else if live(slot, now_ms()) {
            None
        } else {
            Some(failure("expired", "the claim lapsed"))
        };
        Ok(v1::ClaimBackendVerifyFencingReply { failure })
    }
}

impl Handler for ExampleBackend {
    fn call(
        &self,
        name: &str,
        request: Payload,
        ctx: &CallContext,
    ) -> Result<Payload, PluginError> {
        if name == method::DESCRIBE.name() {
            let _: v1::Empty = claim_backend::decode(&request)?;
            return Ok(ctx.reply(&Self::describe()));
        }
        if name == method::ACQUIRE.name() {
            let request: v1::ClaimBackendAcquireRequest = claim_backend::decode(&request)?;
            Self::probe(request.context.as_ref(), ctx);
            return Ok(ctx.reply(&Self::acquire(&request)?));
        }
        if name == method::RENEW.name() {
            let r: v1::ClaimBackendRenewRequest = claim_backend::decode(&request)?;
            let reply = Self::holder_op(
                r.context.as_ref(),
                &r.target,
                &r.claim_id,
                &r.token_digest,
                Some(r.duration_ms),
            )?;
            return Ok(ctx.reply(&reply));
        }
        if name == method::RELEASE.name() {
            let r: v1::ClaimBackendReleaseRequest = claim_backend::decode(&request)?;
            let reply = Self::holder_op(
                r.context.as_ref(),
                &r.target,
                &r.claim_id,
                &r.token_digest,
                None,
            )?;
            return Ok(ctx.reply(&reply));
        }
        if name == method::GET.name() {
            let request: v1::ClaimBackendGetRequest = claim_backend::decode(&request)?;
            return Ok(ctx.reply(&Self::get(&request)?));
        }
        if name == method::LIST.name() {
            let request: v1::ClaimBackendListRequest = claim_backend::decode(&request)?;
            return Ok(ctx.reply(&Self::list(&request)?));
        }
        if name == method::NAMESPACES.name() {
            let request: v1::ClaimBackendNamespacesRequest = claim_backend::decode(&request)?;
            return Ok(ctx.reply(&Self::namespaces(&request)?));
        }
        if name == method::VERIFY_FENCING.name() {
            let request: v1::ClaimBackendVerifyFencingRequest = claim_backend::decode(&request)?;
            return Ok(ctx.reply(&Self::verify(&request)?));
        }
        if name == method::WAIT.name() {
            // Wait mechanism `none`: the host never waits on this backend. A wait without a
            // configuration is still refused as one.
            let request: v1::ClaimBackendWaitRequest = claim_backend::decode(&request)?;
            if request.context.is_none() {
                return Err(PluginError::invalid_argument("no backend configuration"));
            }
            return Err(PluginError::new(
                code::UNSUPPORTED,
                "this backend does not wait",
            ));
        }
        Err(PluginError::unsupported(name))
    }
}

fn main() {
    let options = ServeOptions {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        capabilities: vec![v1::Capability {
            name: claim_backend::CAPABILITY.to_owned(),
            features: Vec::new(),
        }],
        transports: vec![Transport::Protobuf, Transport::Json],
    };
    if let Err(error) = serve(
        std::io::stdin(),
        std::io::stdout(),
        &options,
        Arc::new(ExampleBackend),
    ) {
        eprintln!("hs-example-claim-backend: {error}");
        std::process::exit(1);
    }
}
