//! HS2-DRMG92: claim operations through the shared plugin supervisor (`docs/38` §38.10.1).
//!
//! [`Supervised`] sends each operation as a typed `claim_backend` call to a long-lived
//! plugin process under [`PluginHost`]. Today that process is the first-party bridge
//! (`hs-claim-backend`), which runs the v1 directory's command for the host; the request's
//! `legacy` field names that approved command. The reply comes back in the v1 answer shape,
//! so [`super::ExternalBackend`] validates it exactly as it validates a one-shot answer.
//!
//! A protocol error (the process crashed or stopped, the deadline passed, the stream broke)
//! is "no answer", never a refusal, so an acquire that may have landed is still withdrawn.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Map, Value, json};

use hotsheet_plugin_host::PluginHost;
use hotsheet_plugin_protocol::claim_backend::method;
use hotsheet_plugin_protocol::{PluginError, v1};

use super::exchange::{Context, Exchange, NoAnswer, Operation, Reply, WireClaim, WireError};

/// How much longer than the v1 run the host waits for the bridge's own answer, so a v1
/// timeout is reported by the bridge (which stopped the run) rather than by the deadline.
pub const BRIDGE_GRACE: Duration = Duration::from_secs(5);

/// Carries operations to one registered `claim_backend` plugin.
pub(crate) struct Supervised {
    pub(crate) host: Arc<PluginHost>,
    /// The registered plugin id.
    pub(crate) package: String,
    /// The v1 command the bridge runs; `None` for a plugin that is the backend itself.
    pub(crate) legacy: Option<(String, Vec<String>)>,
    /// Resolved secret setting values, redacted from the plugin's log (docs/38 §38.5).
    pub(crate) secrets: Vec<String>,
}

fn text(request: &Value, key: &str) -> String {
    request
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn number(request: &Value, key: &str) -> u64 {
    request.get(key).and_then(Value::as_u64).unwrap_or_default()
}

fn strings(value: &Value) -> HashMap<String, String> {
    value
        .as_object()
        .map(|object| {
            object
                .iter()
                .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default()
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// A typed claim in the v1 answer shape.
fn claim_json(claim: &v1::ClaimBackendClaim) -> Value {
    serde_json::to_value(WireClaim {
        claim_id: claim.claim_id.clone(),
        fencing_token: claim.fencing_token,
        acquired_at_ms: claim.acquired_at_ms,
        expires_at_ms: claim.expires_at_ms,
        metadata: claim
            .metadata
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    })
    .unwrap_or(Value::Null)
}

fn wire_claim(claim: &v1::ClaimBackendClaim) -> Option<WireClaim> {
    serde_json::from_value(claim_json(claim)).ok()
}

fn refused(failure: v1::ClaimBackendFailure) -> Reply {
    Reply {
        ok: false,
        result: Value::Null,
        error: Some(WireError {
            code: failure.code,
            message: failure.message,
            holder: failure.holder.as_ref().and_then(wire_claim),
        }),
    }
}

fn answered(result: Value) -> Reply {
    Reply {
        ok: true,
        result,
        error: None,
    }
}

/// A claim reply in the v1 shape. A malformed claim keeps only the claim id the plugin
/// reported, so the host refuses it and withdraws that id as well (HS2-Q9HWQC).
pub(super) fn claim_reply(reply: v1::ClaimBackendClaimReply) -> Reply {
    if let Some(failure) = reply.failure {
        return refused(failure);
    }
    let claim = if reply.malformed {
        reply
            .reported_claim_id
            .map_or(Value::Bool(false), |id| json!({ "claim_id": id }))
    } else {
        reply.claim.as_ref().map_or(Value::Null, claim_json)
    };
    answered(json!({ "claim": claim }))
}

pub(super) fn list_reply(reply: v1::ClaimBackendListReply) -> Reply {
    if let Some(failure) = reply.failure {
        return refused(failure);
    }
    if reply.malformed {
        return answered(json!({ "claims": false }));
    }
    let claims: Vec<Value> = reply
        .claims
        .iter()
        .map(|listed| {
            let mut entry = listed
                .claim
                .as_ref()
                .map_or(Value::Null, claim_json)
                .as_object()
                .cloned()
                .unwrap_or_else(Map::new);
            entry.insert("resource".into(), Value::String(listed.resource.clone()));
            Value::Object(entry)
        })
        .collect();
    answered(json!({ "claims": claims }))
}

pub(super) fn namespaces_reply(reply: v1::ClaimBackendNamespacesReply) -> Reply {
    if let Some(failure) = reply.failure {
        return refused(failure);
    }
    if reply.malformed {
        return answered(json!({ "namespaces": false }));
    }
    answered(json!({ "namespaces": reply.namespaces }))
}

pub(super) fn wait_reply(outcome: v1::ClaimBackendWaitOutcome) -> Reply {
    if let Some(failure) = outcome.failure {
        return refused(failure);
    }
    if outcome.free {
        return answered(json!({ "free": true }));
    }
    let holder = if outcome.malformed {
        Value::Null
    } else {
        outcome.holder.as_ref().map_or(Value::Null, claim_json)
    };
    answered(json!({ "free": false, "holder": holder }))
}

pub(super) fn verify_reply(reply: v1::ClaimBackendVerifyFencingReply) -> Reply {
    match reply.failure {
        Some(failure) => refused(failure),
        None => answered(json!({})),
    }
}

fn no_answer(error: &PluginError) -> NoAnswer {
    NoAnswer::Unreachable(error.message.clone())
}

impl Supervised {
    fn context(&self, context: &Context<'_>, timeout: Duration) -> v1::ClaimBackendContext {
        v1::ClaimBackendContext {
            backend: context.backend.to_owned(),
            configuration_id: context.configuration.to_owned(),
            settings: strings(context.settings),
            legacy: self
                .legacy
                .as_ref()
                .map(|(program, args)| v1::ClaimBackendLegacyCommand {
                    program: program.clone(),
                    args: args.clone(),
                    timeout_ms: millis(timeout),
                }),
        }
    }

    /// The host's deadline for one call: the bridge stops its own run first.
    fn deadline(&self, timeout: Duration) -> Duration {
        if self.legacy.is_some() {
            timeout + BRIDGE_GRACE
        } else {
            timeout
        }
    }

    fn unary<Req, Resp>(
        &self,
        method: &str,
        request: &Req,
        timeout: Duration,
    ) -> Result<Resp, NoAnswer>
    where
        Req: prost::Message + serde::Serialize,
        Resp: prost::Message + Default + serde::de::DeserializeOwned,
    {
        let secrets: Vec<&str> = self.secrets.iter().map(String::as_str).collect();
        self.host
            .call_with_secrets(
                &self.package,
                method,
                request,
                &secrets,
                Some(self.deadline(timeout)),
            )
            .map_err(|error| no_answer(&error))
    }

    /// One `Wait` stream. A cancel from another thread ends the call at once (`$/cancel`
    /// reaches the plugin, which stops waiting) and is reported as interrupted.
    fn wait(
        &self,
        request: &v1::ClaimBackendWaitRequest,
        timeout: Duration,
        cancel: Option<&crate::cancel::WaitCancel>,
    ) -> Result<Reply, NoAnswer> {
        let secrets: Vec<&str> = self.secrets.iter().map(String::as_str).collect();
        let stream = self
            .host
            .stream_with_secrets::<_, v1::ClaimBackendWaitItem, v1::Empty>(
                &self.package,
                method::WAIT.name(),
                request,
                &secrets,
                Some(self.deadline(timeout)),
            )
            .map_err(|error| no_answer(&error))?;
        let canceller = stream.canceller();
        let _registration = cancel.map(|cancel| cancel.register(move || canceller.cancel()));
        let cancelled = || cancel.is_some_and(crate::cancel::WaitCancel::is_cancelled);
        if cancelled() {
            return Err(NoAnswer::Interrupted);
        }
        let mut outcome = None;
        let mut stream = stream;
        for item in stream.by_ref() {
            match item {
                Ok(v1::ClaimBackendWaitItem {
                    event: Some(v1::claim_backend_wait_item::Event::Outcome(found)),
                }) => outcome = Some(found),
                Ok(_) => {}
                Err(_) if cancelled() => return Err(NoAnswer::Interrupted),
                Err(error) => return Err(no_answer(&error)),
            }
        }
        let finished = stream.finish();
        if cancelled() {
            return Err(NoAnswer::Interrupted);
        }
        finished.map_err(|error| no_answer(&error))?;
        outcome.map(wait_reply).ok_or_else(|| {
            NoAnswer::Unreachable("the claim plugin ended a wait without an outcome".into())
        })
    }
}

impl Exchange for Supervised {
    fn exchange(&self, context: &Context<'_>, operation: Operation<'_>) -> Result<Reply, NoAnswer> {
        let request = &operation.request;
        let timeout = operation.timeout;
        let ctx = Some(self.context(context, timeout));
        let target = text(request, "target");
        match operation.op {
            "acquire" => self
                .unary(
                    method::ACQUIRE.name(),
                    &v1::ClaimBackendAcquireRequest {
                        context: ctx,
                        target,
                        claim_id: text(request, "claim_id"),
                        token_digest: text(request, "token_digest"),
                        duration_ms: number(request, "duration_ms"),
                        metadata: strings(request.get("metadata").unwrap_or(&Value::Null)),
                    },
                    timeout,
                )
                .map(claim_reply),
            "renew" => self
                .unary(
                    method::RENEW.name(),
                    &v1::ClaimBackendRenewRequest {
                        context: ctx,
                        target,
                        claim_id: text(request, "claim_id"),
                        token_digest: text(request, "token_digest"),
                        duration_ms: number(request, "duration_ms"),
                    },
                    timeout,
                )
                .map(claim_reply),
            "release" => self
                .unary(
                    method::RELEASE.name(),
                    &v1::ClaimBackendReleaseRequest {
                        context: ctx,
                        target,
                        claim_id: text(request, "claim_id"),
                        token_digest: text(request, "token_digest"),
                    },
                    timeout,
                )
                .map(claim_reply),
            "get" => self
                .unary(
                    method::GET.name(),
                    &v1::ClaimBackendGetRequest {
                        context: ctx,
                        target,
                    },
                    timeout,
                )
                .map(claim_reply),
            "list" => self
                .unary(
                    method::LIST.name(),
                    &v1::ClaimBackendListRequest {
                        context: ctx,
                        namespace: text(request, "namespace"),
                    },
                    timeout,
                )
                .map(list_reply),
            "namespaces" => self
                .unary(
                    method::NAMESPACES.name(),
                    &v1::ClaimBackendNamespacesRequest { context: ctx },
                    timeout,
                )
                .map(namespaces_reply),
            "verify_fencing" => self
                .unary(
                    method::VERIFY_FENCING.name(),
                    &v1::ClaimBackendVerifyFencingRequest {
                        context: ctx,
                        target,
                        fencing_token: number(request, "fencing_token"),
                    },
                    timeout,
                )
                .map(verify_reply),
            "wait" => self.wait(
                &v1::ClaimBackendWaitRequest {
                    context: ctx,
                    target,
                    timeout_ms: number(request, "timeout_ms"),
                },
                timeout,
                operation.cancel,
            ),
            other => Err(NoAnswer::Unreachable(format!(
                "no claim_backend method for operation '{other}'"
            ))),
        }
    }
}
