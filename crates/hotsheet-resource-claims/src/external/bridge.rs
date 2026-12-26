//! HS2-DRMG92: the plugin side of `claim_backend` for v1 claim-backend directories
//! (`docs/36` §36.16, `docs/38` §38.10.1).
//!
//! The first-party `hs-claim-backend` executable serves [`LegacyBridge`]. Each call names
//! the approved v1 command in its `legacy` context, and the bridge runs it once with the
//! same [`one_shot`] code the host uses in process, so the v1 plugin sees the identical
//! envelope. The answer goes back typed. A run with no answer is a protocol error
//! (`unavailable`), never a refusal, so the host still treats it as possibly applied.
//! A `$/cancel` stops a running `wait` process the way a cancel in process does.
//!
//! The bridge keeps nothing between calls and applies no rule of its own: the host
//! approves the directory before every call, mints tokens and validates every claim.

use std::time::Duration;

use serde_json::{Map, Value, json};

use hotsheet_plugin_protocol::claim_backend::{self, method};
use hotsheet_plugin_protocol::serve::{CallContext, Handler};
use hotsheet_plugin_protocol::{Payload, PluginError, code, v1};

use super::exchange::{Context, NoAnswer, Operation, Reply, WireClaim, WireListed, one_shot};
use super::runner::{CommandRunner, LiveRunner};
use crate::cancel::WaitCancel;

/// Serves v1 claim-backend directories over the plugin protocol.
pub struct LegacyBridge {
    runner: Box<dyn CommandRunner>,
    /// Where a warning line goes. The executable writes it to stderr, which the host logs
    /// under the bridge's plugin id (docs/38 §38.5); this library never prints (HS2-74JG7Z).
    warn: Box<dyn Fn(&str) + Send + Sync>,
}

impl Default for LegacyBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for LegacyBridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LegacyBridge").finish_non_exhaustive()
    }
}

fn typed_claim(claim: WireClaim) -> v1::ClaimBackendClaim {
    v1::ClaimBackendClaim {
        claim_id: claim.claim_id,
        fencing_token: claim.fencing_token,
        acquired_at_ms: claim.acquired_at_ms,
        expires_at_ms: claim.expires_at_ms,
        metadata: claim.metadata.into_iter().collect(),
    }
}

fn failure(reply: Reply) -> v1::ClaimBackendFailure {
    let error = reply.error.unwrap_or(super::exchange::WireError {
        code: "unknown".into(),
        message: "the plugin reported a failure".into(),
        holder: None,
    });
    v1::ClaimBackendFailure {
        code: error.code,
        message: error.message,
        holder: error.holder.map(typed_claim),
    }
}

pub(super) fn claim_reply(reply: Reply) -> v1::ClaimBackendClaimReply {
    if !reply.ok {
        return v1::ClaimBackendClaimReply {
            failure: Some(failure(reply)),
            ..Default::default()
        };
    }
    match reply.result.get("claim") {
        None | Some(Value::Null) => v1::ClaimBackendClaimReply::default(),
        Some(raw) => match serde_json::from_value::<WireClaim>(raw.clone()) {
            Ok(claim) => v1::ClaimBackendClaimReply {
                claim: Some(typed_claim(claim)),
                ..Default::default()
            },
            Err(_) => v1::ClaimBackendClaimReply {
                malformed: true,
                reported_claim_id: raw
                    .get("claim_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                ..Default::default()
            },
        },
    }
}

pub(super) fn list_reply(reply: Reply) -> v1::ClaimBackendListReply {
    if !reply.ok {
        return v1::ClaimBackendListReply {
            failure: Some(failure(reply)),
            ..Default::default()
        };
    }
    let raw = reply.result.get("claims").cloned().unwrap_or(Value::Null);
    match serde_json::from_value::<Vec<WireListed>>(raw) {
        Ok(listed) => v1::ClaimBackendListReply {
            claims: listed
                .into_iter()
                .map(|entry| v1::ClaimBackendListed {
                    resource: entry.resource,
                    claim: Some(typed_claim(entry.claim)),
                })
                .collect(),
            ..Default::default()
        },
        Err(_) => v1::ClaimBackendListReply {
            malformed: true,
            ..Default::default()
        },
    }
}

pub(super) fn namespaces_reply(reply: Reply) -> v1::ClaimBackendNamespacesReply {
    if !reply.ok {
        return v1::ClaimBackendNamespacesReply {
            failure: Some(failure(reply)),
            ..Default::default()
        };
    }
    let raw = reply
        .result
        .get("namespaces")
        .cloned()
        .unwrap_or(Value::Null);
    match serde_json::from_value::<Vec<String>>(raw) {
        Ok(namespaces) => v1::ClaimBackendNamespacesReply {
            namespaces,
            ..Default::default()
        },
        Err(_) => v1::ClaimBackendNamespacesReply {
            malformed: true,
            ..Default::default()
        },
    }
}

pub(super) fn wait_outcome(reply: Reply) -> v1::ClaimBackendWaitOutcome {
    if !reply.ok {
        return v1::ClaimBackendWaitOutcome {
            failure: Some(failure(reply)),
            ..Default::default()
        };
    }
    if reply.result.get("free").and_then(Value::as_bool) == Some(true) {
        return v1::ClaimBackendWaitOutcome {
            free: true,
            ..Default::default()
        };
    }
    let raw = reply.result.get("holder").cloned().unwrap_or(Value::Null);
    match serde_json::from_value::<WireClaim>(raw) {
        Ok(holder) => v1::ClaimBackendWaitOutcome {
            holder: Some(typed_claim(holder)),
            ..Default::default()
        },
        Err(_) => v1::ClaimBackendWaitOutcome {
            malformed: true,
            ..Default::default()
        },
    }
}

pub(super) fn verify_reply(reply: Reply) -> v1::ClaimBackendVerifyFencingReply {
    v1::ClaimBackendVerifyFencingReply {
        failure: (!reply.ok).then(|| failure(reply)),
    }
}

fn strings<'a>(map: impl IntoIterator<Item = (&'a String, &'a String)>) -> Value {
    let mut object: Vec<(&String, &String)> = map.into_iter().collect();
    object.sort();
    Value::Object(
        object
            .into_iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect::<Map<String, Value>>(),
    )
}

impl LegacyBridge {
    /// Serves with real processes; warnings are dropped until [`Self::warning_sink`].
    pub fn new() -> Self {
        Self::with_runner(Box::new(LiveRunner))
    }

    /// Serves with an injected runner (unit tests start no process).
    pub fn with_runner(runner: Box<dyn CommandRunner>) -> Self {
        Self {
            runner,
            warn: Box::new(|_| {}),
        }
    }

    /// Sends warning lines (identifiers only, never settings or output) to `warn`.
    #[must_use]
    pub fn warning_sink(mut self, warn: impl Fn(&str) + Send + Sync + 'static) -> Self {
        self.warn = Box::new(warn);
        self
    }

    /// Runs one v1 operation for `context`, ended early by the host's `$/cancel`.
    fn run(
        &self,
        context: Option<&v1::ClaimBackendContext>,
        op: &str,
        request: Value,
        ctx: &CallContext,
    ) -> Result<Reply, PluginError> {
        let context = context.ok_or_else(|| PluginError::invalid_argument("missing context"))?;
        let legacy = context.legacy.as_ref().ok_or_else(|| {
            PluginError::invalid_argument(
                "hs-claim-backend serves only v1 claim-backend directories; the request names none",
            )
        })?;
        let settings = strings(&context.settings);
        let cancel = WaitCancel::new();
        let stop = cancel.clone();
        ctx.on_cancel(move || stop.cancel());
        let backend = context.backend.clone();
        let configuration = context.configuration_id.clone();
        let reply = one_shot(
            self.runner.as_ref(),
            &legacy.program,
            &legacy.args,
            &Context {
                backend: &backend,
                configuration: &configuration,
                settings: &settings,
            },
            Operation {
                op,
                request,
                timeout: Duration::from_millis(legacy.timeout_ms),
                cancel: Some(&cancel),
            },
            // HS2-BR14FM: identifiers only.
            &|| {
                (self.warn)(&format!(
                    "warning: claim plugin '{backend}' (configuration '{configuration}', op {op}) exited but left a process running that held its output; that process was stopped"
                ));
            },
        );
        match reply {
            Ok(reply) => Ok(reply),
            Err(NoAnswer::Interrupted) => Err(PluginError::cancelled()),
            Err(NoAnswer::Unreachable(message)) => Err(PluginError::unavailable(message)),
        }
    }

    fn handle(
        &self,
        name: &str,
        payload: &Payload,
        ctx: &CallContext,
    ) -> Result<Payload, PluginError> {
        if name == method::ACQUIRE.name() {
            let r: v1::ClaimBackendAcquireRequest = claim_backend::decode(payload)?;
            let metadata = strings(&r.metadata);
            let request = json!({
                "target": r.target,
                "claim_id": r.claim_id,
                "token_digest": r.token_digest,
                "duration_ms": r.duration_ms,
                "metadata": metadata,
            });
            let reply = self.run(r.context.as_ref(), "acquire", request, ctx)?;
            Ok(ctx.reply(&claim_reply(reply)))
        } else if name == method::RENEW.name() {
            let r: v1::ClaimBackendRenewRequest = claim_backend::decode(payload)?;
            let request = json!({
                "target": r.target,
                "claim_id": r.claim_id,
                "token_digest": r.token_digest,
                "duration_ms": r.duration_ms,
            });
            let reply = self.run(r.context.as_ref(), "renew", request, ctx)?;
            Ok(ctx.reply(&claim_reply(reply)))
        } else if name == method::RELEASE.name() {
            let r: v1::ClaimBackendReleaseRequest = claim_backend::decode(payload)?;
            let request = json!({
                "target": r.target,
                "claim_id": r.claim_id,
                "token_digest": r.token_digest,
            });
            let reply = self.run(r.context.as_ref(), "release", request, ctx)?;
            Ok(ctx.reply(&claim_reply(reply)))
        } else if name == method::GET.name() {
            let r: v1::ClaimBackendGetRequest = claim_backend::decode(payload)?;
            let reply = self.run(
                r.context.as_ref(),
                "get",
                json!({ "target": r.target }),
                ctx,
            )?;
            Ok(ctx.reply(&claim_reply(reply)))
        } else if name == method::LIST.name() {
            let r: v1::ClaimBackendListRequest = claim_backend::decode(payload)?;
            let request = json!({ "namespace": r.namespace });
            let reply = self.run(r.context.as_ref(), "list", request, ctx)?;
            Ok(ctx.reply(&list_reply(reply)))
        } else if name == method::NAMESPACES.name() {
            let r: v1::ClaimBackendNamespacesRequest = claim_backend::decode(payload)?;
            let reply = self.run(r.context.as_ref(), "namespaces", json!({}), ctx)?;
            Ok(ctx.reply(&namespaces_reply(reply)))
        } else if name == method::VERIFY_FENCING.name() {
            let r: v1::ClaimBackendVerifyFencingRequest = claim_backend::decode(payload)?;
            let request = json!({ "target": r.target, "fencing_token": r.fencing_token });
            let reply = self.run(r.context.as_ref(), "verify_fencing", request, ctx)?;
            Ok(ctx.reply(&verify_reply(reply)))
        } else if name == method::WAIT.name() {
            let r: v1::ClaimBackendWaitRequest = claim_backend::decode(payload)?;
            let request = json!({ "target": r.target, "timeout_ms": r.timeout_ms });
            let reply = self.run(r.context.as_ref(), "wait", request, ctx)?;
            let item = v1::ClaimBackendWaitItem {
                event: Some(v1::claim_backend_wait_item::Event::Outcome(wait_outcome(
                    reply,
                ))),
            };
            ctx.send_item(&item)
                .map_err(|e| PluginError::unavailable(format!("the host went away: {e}")))?;
            Ok(ctx.reply(&v1::Empty {}))
        } else {
            Err(PluginError::new(code::UNSUPPORTED, name.to_owned()))
        }
    }
}

impl Handler for LegacyBridge {
    fn call(
        &self,
        name: &str,
        request: Payload,
        ctx: &CallContext,
    ) -> Result<Payload, PluginError> {
        self.handle(name, &request, ctx)
    }
}
