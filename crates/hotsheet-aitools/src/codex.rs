//! The **real** [`AppServerClient`] — a live JSON-RPC client for the Codex app-server
//! (`docs/13` §13.5, HS2-112). It speaks the `codex 0.148` protocol
//! (`codex app-server generate-ts`): `initialize` → `initialized`, `thread/start` /
//! `thread/resume`, `turn/start` with text input, observing `turn/started` →
//! `turn/completed` notifications, and `turn/interrupt`.
//!
//! It drives a **persistent** codex the HS1 way — a turn on a running (or resumed)
//! thread, never a fresh process per play. The bytes go over an injected
//! [`RpcTransport`]: [`StdioTransport`] runs `codex app-server` direct (one persistent
//! process per connection — the live-verified default), while [`UdsWsTransport`] speaks the
//! **shared daemon**'s WebSocket control socket so many connections reuse one codex
//! instance (HS2-115). Tests inject a **scripted daemon** (both a loopback and a scripted
//! WebSocket over a temp socket), so the whole protocol engine ([`CodexRpc`],
//! [`CodexAppServer`], [`CodexTurn`]) is exercised with no live `codex` (`docs/05` §5.10,
//! the load-bearing testability rule).

use hotsheet_sync::{CondvarExt, LockExt};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::model_catalog::{RuntimeModelCatalog, RuntimeModelSpec};
use crate::permission::{Decision, SharedPermissionBridge};
use crate::ports::{
    AppServerClient, AppServerError, AppServerOutcome, AppServerTurn, RpcReader, RpcTransport,
    RpcWriter,
};
use crate::procio::StreamChild;

mod allowance;
mod turn_limit;
pub use allowance::{
    CodexAccountReadings, CodexAllowanceEvent, CodexAllowanceEventKind, CodexAllowanceReading,
    CodexAllowanceUpdates,
};

/// How a Codex approval ServerRequest is decided (`docs/05` §5.7, HS2-0QGW07 → HS2-Q1F6HV):
/// the shared [`SharedPermissionBridge`] answers from its allow-rules; anything it can't
/// auto-resolve **blocks the turn** for a human answering over the server's route-back
/// (`POST /permissions/{id}`), up to `timeout`, then falls back to `default` (typically
/// `Deny`) so an unattended run can't hang.
#[derive(Clone)]
pub struct PermissionPolicy {
    pub bridge: Arc<SharedPermissionBridge>,
    /// Stable project identity used to isolate remembered rules.
    pub project: String,
    /// The live connection id attributed on requests (so a client shows which running tool
    /// is asking).
    pub connection: String,
    /// The safe fallback applied when no human answers within `timeout`.
    pub default: Decision,
    /// How long to block for a human before falling back to `default`.
    pub timeout: Duration,
}

/// How long to wait for a single request's response before giving up.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a turn may run before we stop waiting for its `turn/completed`.
const TURN_TIMEOUT: Duration = Duration::from_secs(600);

// ---- the JSON-RPC engine ---------------------------------------------------------

/// Shared state behind the client: the write half plus the demultiplexed inbound
/// messages a background reader thread routes into.
struct Inner {
    writer: Mutex<Box<dyn RpcWriter>>,
    request_timeout: Duration,
    next_id: AtomicI64,
    /// In-flight requests awaiting a response, keyed by request id.
    pending: Mutex<HashMap<i64, Sender<RpcReply>>>,
    allowance_observations: allowance::ObserverState,
    /// The running notification log; turns scan it from their own cursor.
    notes: Mutex<Vec<Value>>,
    cvar: Condvar,
    closed: AtomicBool,
    /// Probe connections (HS2-7T7CS4) fail in-flight requests as soon as the connection
    /// closes instead of letting them run out their request timeout. Drive sessions keep
    /// waiting for the timeout.
    fail_pending_on_close: bool,
    /// How approval ServerRequests are decided; `None` = decline every approval (a bare
    /// headless run has nobody to ask, so it never grants one, HS2-0G1FP6).
    permission: Mutex<Option<PermissionPolicy>>,
    active_approval: AtomicU64,
}

struct RpcReply {
    body: Value,
    allowance_sequence: u64,
    allowance_observed_at_ms: u64,
}

impl Inner {
    fn send_raw(&self, msg: &str) -> Result<(), AppServerError> {
        self.writer
            .lock_or_recover()
            .send(msg)
            .map_err(|e| AppServerError::Unavailable(e.to_string()))
    }

    /// Send a request and block for its response (or a timeout / closed connection).
    fn request(&self, method: &str, params: Value) -> Result<Value, AppServerError> {
        self.request_reply(method, params).map(|reply| reply.body)
    }

    fn request_reply(&self, method: &str, params: Value) -> Result<RpcReply, AppServerError> {
        let mut reply = self.request_envelope(method, params)?;
        if let Some(err) = reply.body.get("error") {
            return Err(AppServerError::Protocol(format!("{method}: {err}")));
        }
        reply.body = reply
            .body
            .get_mut("result")
            .map(Value::take)
            .unwrap_or(Value::Null);
        Ok(reply)
    }

    fn request_envelope(&self, method: &str, params: Value) -> Result<RpcReply, AppServerError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(AppServerError::Unavailable("connection closed".into()));
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = channel();
        self.pending.lock_or_recover().insert(id, tx);
        // HS2-7T7CS4: a close that drained `pending` before this insert would leave the
        // request waiting for its timeout, so recheck after inserting.
        if self.fail_pending_on_close && self.closed.load(Ordering::SeqCst) {
            self.pending.lock_or_recover().remove(&id);
            return Err(AppServerError::Unavailable("connection closed".into()));
        }

        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        if let Err(e) = self.send_raw(&msg.to_string()) {
            self.pending.lock_or_recover().remove(&id);
            return Err(e);
        }

        match rx.recv_timeout(self.request_timeout) {
            Ok(reply) => Ok(reply),
            Err(_) => {
                self.pending.lock_or_recover().remove(&id);
                if self.closed.load(Ordering::SeqCst) {
                    Err(AppServerError::Unavailable("connection closed".into()))
                } else {
                    Err(AppServerError::Timeout(method.to_owned()))
                }
            }
        }
    }

    /// Send a notification (no response expected).
    fn notify(&self, method: &str, params: Value) -> Result<(), AppServerError> {
        let msg = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        self.send_raw(&msg.to_string())
    }

    fn notes_len(&self) -> usize {
        self.notes.lock_or_recover().len()
    }

    /// Route one inbound message: a response to a pending request, a server request
    /// (approval — auto-answered headless), or a notification (appended to the log).
    fn on_message(&self, line: &str) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return; // ignore unframed / non-JSON noise
        };
        let has_method = v.get("method").and_then(Value::as_str).is_some();
        let has_id = v.get("id").is_some();

        if has_method && has_id {
            self.auto_answer_server_request(&v);
        } else if has_method {
            if self.observe_allowance_message(&v) {
                return;
            }
            let mut notes = self.notes.lock_or_recover();
            notes.push(v);
            self.cvar.notify_all();
        } else if let Some(id) = v.get("id").and_then(Value::as_i64)
            && let Some(tx) = self.pending.lock_or_recover().remove(&id)
        {
            let _ = tx.send(RpcReply {
                body: v,
                allowance_sequence: self.next_allowance_sequence(),
                allowance_observed_at_ms: allowance::now_ms(),
            });
        }
    }

    /// Answer an approval ServerRequest at once so the turn can't hang: through the attached
    /// permission policy, or declined when none is attached (HS2-0G1FP6).
    fn auto_answer_server_request(&self, v: &Value) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        let Some(id) = v.get("id") else { return };
        let method = v.get("method").and_then(Value::as_str).unwrap_or("");
        let params = v.get("params").cloned().unwrap_or(Value::Null);
        let policy = self.permission.lock_or_recover().clone();
        let result = decide_approval_with_pending(policy.as_ref(), method, &params, |id| {
            self.active_approval.store(id, Ordering::Release);
            if self.closed.load(Ordering::Acquire)
                && let Some(policy) = policy.as_ref()
            {
                policy.bridge.cancel(id);
            }
        });
        self.active_approval.store(0, Ordering::Release);
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        let reply = json!({ "jsonrpc": "2.0", "id": id, "result": result });
        // A lost reply leaves Codex waiting on the approval; say so instead of hiding it.
        if let Err(error) = self.send_raw(&reply.to_string()) {
            tracing::warn!(
                "Hot Sheet could not send the Codex approval reply for request {id}: {error}"
            );
        }
    }

    fn cancel_active_approval(&self) {
        let id = self.active_approval.load(Ordering::Acquire);
        if id != 0
            && let Some(policy) = self.permission.lock_or_recover().as_ref()
        {
            policy.bridge.cancel(id);
        }
    }

    fn mark_closed(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.disconnect_allowance_observer();
        if self.fail_pending_on_close {
            // Dropping each sender wakes its waiting request with a closed connection.
            self.pending.lock_or_recover().clear();
        }
        self.cancel_active_approval();
        // Wake any turn blocked in `wait_for_completed` so it can observe the close.
        let _guard = self.notes.lock_or_recover();
        self.cvar.notify_all();
    }

    fn close(&self) {
        if !self.closed.swap(true, Ordering::SeqCst) {
            self.disconnect_allowance_observer();
            self.cancel_active_approval();
            {
                let mut writer = self.writer.lock_or_recover();
                writer.close();
            }
            let _guard = self.notes.lock_or_recover();
            self.cvar.notify_all();
        }
    }
}

/// Decide a Codex approval ServerRequest (`docs/05` §5.7). Without a policy, decline it:
/// a bare headless run has no human to ask, so it never grants (HS2-0G1FP6, matching the
/// ACP refusal of HS2-K6HH96). With one, the
/// [`PermissionBridge`] answers from its allow-rules and anything it can't auto-resolve
/// falls back to the policy `default`. An unknown request method → empty result (no-op).
#[cfg(test)]
fn decide_approval(policy: Option<&PermissionPolicy>, method: &str, params: &Value) -> Value {
    decide_approval_with_pending(policy, method, params, |_| {})
}

fn decide_approval_with_pending(
    policy: Option<&PermissionPolicy>,
    method: &str,
    params: &Value,
    on_pending: impl FnOnce(u64),
) -> Value {
    if approval_decision(method, Decision::Deny).is_none() {
        return json!({}); // not an approval we recognize → empty result
    }
    let decision = match policy {
        None => Decision::Deny,
        Some(p) => resolve_decision(p, method, params, on_pending),
    };
    json!({ "decision": approval_decision(method, decision) })
}

/// The reason a legacy `denied` decision carries back to the model.
const LEGACY_REJECTION: &str = "Hot Sheet declined this request.";

/// The native reply `decision` for an allow or deny on each known approval method, taken
/// from the Codex app-server schema (pinned by `hs2_nm6wxf_*` against
/// `tests/fixtures/codex-0.172.0-approval-decisions.json`). The v2 `item/...` methods deny
/// with `decline` (refused, the turn continues; `cancel` would also interrupt the turn).
/// The legacy `ReviewDecision` denies with `{"denied":{"rejection":…}}`, also continuing;
/// a bare `denied` string is not in its schema. Hot Sheet never answers an
/// allow-for-session value: a remembered grant is a Hot Sheet rule, never delegated to
/// Codex's own approval cache (HS2-NM6WXF).
fn approval_decision(method: &str, decision: Decision) -> Option<Value> {
    let allow = decision == Decision::Allow;
    match method {
        "execCommandApproval" | "applyPatchApproval" => Some(if allow {
            json!("approved")
        } else {
            json!({ "denied": { "rejection": LEGACY_REJECTION } })
        }),
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
            Some(json!(if allow { "accept" } else { "decline" }))
        }
        _ => None,
    }
}

/// Consult the bridge: an allow-rule auto-resolves; otherwise **block the turn** for a
/// human answering over the route-back (up to `timeout`, then the safe `default`). Runs on
/// the RPC reader thread, so the turn is paused exactly while approval is pending — the
/// route-back resolve arrives on a different (server HTTP) thread and wakes it.
fn resolve_decision(
    p: &PermissionPolicy,
    method: &str,
    params: &Value,
    on_pending: impl FnOnce(u64),
) -> Decision {
    let action = approval_action(params);
    p.bridge.request_blocking_timeout_with_pending(
        crate::permission::PermissionAsk {
            project: p.project.clone(),
            connection: p.connection.clone(),
            tool: method.into(),
            action,
            agent: Some("codex".into()),
        },
        p.timeout,
        p.default,
        on_pending,
        |_| {},
    )
}

/// A coarse action string for rule-matching: the command (joined), else a call id / path.
fn approval_action(params: &Value) -> String {
    if let Some(cmd) = params.get("command").and_then(Value::as_array) {
        return cmd
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" ");
    }
    for k in ["call_id", "path", "reason"] {
        if let Some(s) = params.get(k).and_then(Value::as_str) {
            return s.to_string();
        }
    }
    String::new()
}

/// Starts the reader thread over a split transport and returns the shared [`Inner`].
struct CodexRpc;

impl CodexRpc {
    fn start(
        transport: Box<dyn RpcTransport>,
        request_timeout: Duration,
        fail_pending_on_close: bool,
    ) -> Arc<Inner> {
        let (writer, mut reader) = transport.split();
        let inner = Arc::new(Inner {
            writer: Mutex::new(writer),
            request_timeout,
            next_id: AtomicI64::new(1),
            pending: Mutex::new(HashMap::new()),
            allowance_observations: Default::default(),
            notes: Mutex::new(Vec::new()),
            cvar: Condvar::new(),
            closed: AtomicBool::new(false),
            fail_pending_on_close,
            permission: Mutex::new(None),
            active_approval: AtomicU64::new(0),
        });
        let ri = inner.clone();
        std::thread::spawn(move || {
            loop {
                match reader.recv() {
                    Ok(Some(line)) => ri.on_message(&line),
                    Ok(None) | Err(_) => {
                        ri.mark_closed();
                        break;
                    }
                }
            }
        });
        inner
    }
}

// ---- the AppServerClient over the engine -----------------------------------------

/// A live connection to a Codex app-server, implementing [`AppServerClient`] by speaking
/// the `thread/*` + `turn/*` JSON-RPC over an [`RpcTransport`].
pub struct CodexAppServer {
    inner: Arc<Inner>,
    /// The most recently opened thread id — surfaced as the session id for cross-turn
    /// resume (HS2-3C1XK3).
    last_thread: Mutex<Option<String>>,
    /// The `approvalPolicy` threads open with (HS2-NHRDMW); `never` unless set.
    approval_policy: Mutex<&'static str>,
}

/// Codex `approvalPolicy` values a Hot Sheet chat may select (HS2-NHRDMW). The sandbox stays
/// `workspace-write` for all of them.
pub const CODEX_APPROVAL_POLICIES: [&str; 4] = ["untrusted", "on-request", "on-failure", "never"];

/// Map a selected permission mode to the Codex `approvalPolicy` sent on `thread/start` and
/// `thread/resume`: a known policy passes through; anything else (including a Claude-only mode
/// such as `acceptEdits`) keeps the headless default `never` rather than reaching codex.
pub fn codex_approval_policy(mode: Option<&str>) -> &'static str {
    mode.and_then(|mode| CODEX_APPROVAL_POLICIES.iter().find(|known| **known == mode))
        .copied()
        .unwrap_or("never")
}

impl Drop for CodexAppServer {
    fn drop(&mut self) {
        self.inner.close();
    }
}

impl CodexAppServer {
    /// Connect over `transport` and perform the `initialize` → `initialized` handshake.
    pub fn connect(transport: Box<dyn RpcTransport>) -> Result<Self, AppServerError> {
        Self::connect_with(transport, REQUEST_TIMEOUT, false, None)
    }

    /// Connect a short-lived capability probe with a bounded per-request timeout. Its
    /// in-flight requests fail as soon as the probe process exits (HS2-7T7CS4).
    pub(crate) fn connect_probe(
        transport: Box<dyn RpcTransport>,
        request_timeout: Duration,
    ) -> Result<Self, AppServerError> {
        Self::connect_with(transport, request_timeout, true, None)
    }

    fn connect_with(
        transport: Box<dyn RpcTransport>,
        request_timeout: Duration,
        fail_pending_on_close: bool,
        expected_home: Option<&Path>,
    ) -> Result<Self, AppServerError> {
        let client = Self {
            inner: CodexRpc::start(transport, request_timeout, fail_pending_on_close),
            last_thread: Mutex::new(None),
            approval_policy: Mutex::new("never"),
        };
        let initialized = client.inner.request(
            "initialize",
            json!({
                "clientInfo": {
                    "name": "hotsheet",
                    "title": "Hot Sheet",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "capabilities": null,
            }),
        )?;
        if let Some(expected) = expected_home {
            let reported = initialized.get("codexHome").and_then(Value::as_str);
            let verified = reported
                .map(Path::new)
                .filter(|path| path.is_absolute())
                .and_then(|path| hotsheet_sync::paths::canonicalize(path).ok())
                .is_some_and(|path| path == expected && path.is_dir());
            if !verified {
                return Err(AppServerError::Protocol(
                    "native Codex profile home could not be verified".into(),
                ));
            }
        }
        client.inner.notify("initialized", json!(null))?;
        Ok(client)
    }

    /// Select the `approvalPolicy` for threads opened from now on (HS2-NHRDMW); see
    /// [`codex_approval_policy`] for the mapping.
    pub fn set_approval_policy(&self, mode: Option<&str>) {
        *self.approval_policy.lock_or_recover() = codex_approval_policy(mode);
    }

    /// Route Codex approval ServerRequests through a permission policy (HS2-0QGW07 /
    /// §5.7). Set it before running a turn; without one, every approval is declined, never
    /// granted (HS2-0G1FP6).
    pub fn set_permission_policy(&self, policy: PermissionPolicy) {
        {
            let mut p = self.inner.permission.lock_or_recover();
            *p = Some(policy);
        }
    }

    /// Query the v2 `model/list` catalog, following opaque cursors until exhausted.
    /// Hidden entries stay hidden even if a future runtime ignores `includeHidden`.
    pub fn list_models(&self) -> Result<RuntimeModelCatalog, AppServerError> {
        let mut cursor: Option<String> = None;
        let mut seen_cursors = HashSet::new();
        let mut seen_models = HashSet::new();
        let mut models = Vec::new();
        for _ in 0..100 {
            let result = self.inner.request(
                "model/list",
                json!({ "cursor": cursor, "limit": null, "includeHidden": false }),
            )?;
            let data = result
                .get("data")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    AppServerError::Protocol("model/list response missing data".into())
                })?;
            for value in data {
                if value.get("hidden").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                let Some(id) = value
                    .get("model")
                    .and_then(Value::as_str)
                    .or_else(|| value.get("id").and_then(Value::as_str))
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                else {
                    continue;
                };
                if !seen_models.insert(id.to_string()) {
                    continue;
                }
                let label = value
                    .get("displayName")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|label| !label.is_empty())
                    .unwrap_or(id)
                    .to_string();
                let mut seen_efforts = HashSet::new();
                let effort_levels = value
                    .get("supportedReasoningEfforts")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|item| item.get("reasoningEffort").and_then(Value::as_str))
                    .map(str::trim)
                    .filter(|effort| !effort.is_empty() && seen_efforts.insert(*effort))
                    .map(str::to_string)
                    .collect();
                models.push(RuntimeModelSpec {
                    id: id.to_string(),
                    label,
                    effort_levels,
                    default_effort: value
                        .get("defaultReasoningEffort")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|effort| !effort.is_empty())
                        .map(str::to_string),
                    is_default: value
                        .get("isDefault")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                });
            }
            let next = match result.get("nextCursor") {
                None | Some(Value::Null) => None,
                Some(Value::String(value)) => Some(value.clone()),
                Some(_) => {
                    return Err(AppServerError::Protocol(
                        "model/list response has a non-string nextCursor".into(),
                    ));
                }
            };
            let Some(next) = next else {
                return Ok(RuntimeModelCatalog { models });
            };
            if !seen_cursors.insert(next.clone()) {
                return Err(AppServerError::Protocol(
                    "model/list repeated a pagination cursor".into(),
                ));
            }
            cursor = Some(next);
        }
        Err(AppServerError::Protocol(
            "model/list exceeded 100 pages".into(),
        ))
    }
}

/// Extract `result.thread.id` from a `thread/start` | `thread/resume` response.
fn thread_id_of(result: &Value) -> Result<String, AppServerError> {
    result
        .get("thread")
        .and_then(|t| t.get("id"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| AppServerError::Protocol("thread response missing thread.id".into()))
}

impl AppServerClient for CodexAppServer {
    fn open_thread(&self, resume: Option<&str>, cwd: &Path) -> Result<String, AppServerError> {
        let cwd = cwd.to_string_lossy().to_string();
        // The selected approval policy (default `never`: headless, no prompts); the agent
        // always writes only in its workspace sandbox.
        let policy = *self.approval_policy.lock_or_recover();
        let result = match resume {
            Some(thread_id) => self.inner.request(
                "thread/resume",
                json!({ "threadId": thread_id, "cwd": cwd,
                        "approvalPolicy": policy, "sandbox": "workspace-write" }),
            )?,
            None => self.inner.request(
                "thread/start",
                json!({ "cwd": cwd, "approvalPolicy": policy, "sandbox": "workspace-write" }),
            )?,
        };
        let id = thread_id_of(&result)?;
        *self.last_thread.lock_or_recover() = Some(id.clone());
        Ok(id)
    }

    fn session_id(&self) -> Option<String> {
        self.last_thread.lock_or_recover().clone()
    }

    fn start_turn(
        &self,
        thread_id: &str,
        content: &str,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Result<Box<dyn AppServerTurn>, AppServerError> {
        // Capture the notification cursor BEFORE sending, so a fast `turn/completed`
        // can't slip past between the response and our first scan.
        let cursor = self.inner.notes_len();
        let mut params = json!({
            "threadId": thread_id,
            "input": [{ "type": "text", "text": content, "text_elements": [] }],
        });
        if let Some(model) = model {
            params["model"] = json!(model);
        }
        if let Some(effort) = effort {
            params["effort"] = json!(effort);
        }
        let result = self.inner.request("turn/start", params)?;
        let turn_id = result
            .get("turn")
            .and_then(|t| t.get("id"))
            .and_then(Value::as_str)
            .map(str::to_string);
        Ok(Box::new(CodexTurn {
            inner: self.inner.clone(),
            thread_id: thread_id.to_string(),
            turn_id,
            cursor,
            done: None,
            usage: None,
            pending: std::collections::VecDeque::new(),
            streamed_agent_items: std::collections::HashSet::new(),
            done_emitted: false,
            last_error: None,
            limit: turn_limit::CodexTurnLimit::default(),
        }))
    }
}

// ---- one running turn ------------------------------------------------------------

/// Observes one `turn/start` via `turn/completed` notifications; `interrupt` sends
/// `turn/interrupt`.
struct CodexTurn {
    inner: Arc<Inner>,
    thread_id: String,
    turn_id: Option<String>,
    /// Where in the shared notification log this turn has scanned up to.
    cursor: usize,
    done: Option<AppServerOutcome>,
    /// Token usage captured from `turn/completed`, if the turn reported any (HS2-0WCRZY).
    usage: Option<crate::drive::Usage>,
    /// Rich, turn-scoped transcript items captured from `item/completed` in protocol
    /// order. `is_running` may poll ahead, so queue rather than dropping them.
    pending: std::collections::VecDeque<crate::drive::TurnEvent>,
    /// Agent-message item ids already emitted through delta notifications. Codex also
    /// repeats the complete text in `item/completed`; suppress that duplicate while
    /// retaining the completion fallback for versions/transports that omit deltas.
    streamed_agent_items: std::collections::HashSet<String>,
    done_emitted: bool,
    /// Scoped diagnostic; retryable errors do not finish the turn.
    last_error: Option<String>,
    /// HS2-1V5KRJ: the turn's work so far and its final error, to classify a limit.
    limit: turn_limit::CodexTurnLimit,
}

/// If `n` is this turn's `turn/completed`, map its status to an outcome.
fn completed_outcome(
    n: &Value,
    thread_id: &str,
    turn_id: Option<&str>,
    last_error: Option<&str>,
) -> Option<AppServerOutcome> {
    if n.get("method").and_then(Value::as_str) != Some("turn/completed") {
        return None;
    }
    let p = n.get("params")?;
    if p.get("threadId").and_then(Value::as_str) != Some(thread_id) {
        return None;
    }
    let turn = p.get("turn")?;
    if let Some(want) = turn_id
        && turn.get("id").and_then(Value::as_str) != Some(want)
    {
        return None; // a different turn on the same thread
    }
    Some(match turn.get("status").and_then(Value::as_str) {
        Some("completed") => AppServerOutcome::Completed,
        Some("interrupted") => AppServerOutcome::Interrupted,
        Some("failed") => {
            let msg = turn
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|message| !message.is_empty())
                .or(last_error)
                .unwrap_or("turn failed");
            AppServerOutcome::Failed(msg.to_string())
        }
        other => AppServerOutcome::Failed(format!("unexpected turn status: {other:?}")),
    })
}

/// Backward-compatible extraction for Codex versions that embedded usage in a
/// `turn/completed` notification's `turn` object. Current Codex reports the separate
/// camelCase event handled by [`token_usage_updated`]. This fallback is lenient about field names
/// (`input_tokens`/`prompt_tokens`, `output_tokens`/`completion_tokens`) so a protocol
/// tweak degrades to `None` rather than crashing.
pub fn turn_usage(turn: &Value) -> Option<crate::drive::Usage> {
    let usage = turn.get("usage")?;
    let pick = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| usage.get(*k).and_then(Value::as_u64))
    };
    let base_in = pick(&["input_tokens", "prompt_tokens", "tokens_in"])?;
    // Fold in cached-prompt tokens when codex reports them separately (HS2-CQ6B96), so the
    // input count is the total processed.
    let cached_in = pick(&["cached_input_tokens", "cache_read_input_tokens"]).unwrap_or(0);
    let tokens_in = base_in + cached_in;
    let tokens_out = pick(&["output_tokens", "completion_tokens", "tokens_out"]).unwrap_or(0);
    let model = turn
        .get("model")
        .and_then(Value::as_str)
        .map(str::to_string);
    let cost_usd = usage
        .get("cost_usd")
        .or_else(|| turn.get("cost_usd"))
        .and_then(Value::as_f64);
    Some(crate::drive::Usage {
        model,
        tokens_in,
        tokens_out,
        cache_read_in: cached_in,
        cost_usd,
        context: None,
    })
}

/// Extract this turn's usage from Codex 0.148+'s separate
/// `thread/tokenUsage/updated` notification. `inputTokens` already includes the cached
/// subset (`totalTokens == inputTokens + outputTokens`), so do not add
/// `cachedInputTokens` again.
fn token_usage_updated(
    notification: &Value,
    thread_id: &str,
    turn_id: Option<&str>,
) -> Option<crate::drive::Usage> {
    if notification.get("method").and_then(Value::as_str) != Some("thread/tokenUsage/updated") {
        return None;
    }
    let params = notification.get("params")?;
    if params.get("threadId").and_then(Value::as_str) != Some(thread_id) {
        return None;
    }
    if let Some(want) = turn_id
        && params.get("turnId").and_then(Value::as_str) != Some(want)
    {
        return None;
    }
    notification_usage(notification)
}

/// Parse the usage payload from a recorded/live Codex token-usage notification without
/// applying turn routing. Useful for protocol-contract replay; live turns use the routed
/// wrapper above so another thread's usage cannot bleed across connections.
pub fn notification_usage(notification: &Value) -> Option<crate::drive::Usage> {
    if notification.get("method").and_then(Value::as_str) != Some("thread/tokenUsage/updated") {
        return None;
    }
    let token_usage = notification.get("params")?.get("tokenUsage")?;
    let usage = token_usage.get("last")?;
    Some(crate::drive::Usage {
        model: None,
        tokens_in: usage.get("inputTokens")?.as_u64()?,
        tokens_out: usage
            .get("outputTokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        cache_read_in: usage
            .get("cachedInputTokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        cost_usd: None,
        context: conversation_context(token_usage),
    })
}

/// HS2-6ZBZ9V: `last.totalTokens` is the conversation's current context, `modelContextWindow`
/// its optional ceiling, and `total` the session's usage. A counter Codex does not report
/// stays absent; none is derived.
fn conversation_context(token_usage: &Value) -> Option<crate::drive::ConversationContext> {
    let count = |section: &str, key: &str| {
        token_usage
            .get(section)
            .and_then(|value| value.get(key))
            .and_then(Value::as_u64)
    };
    let context = crate::drive::ConversationContext {
        used_tokens: count("last", "totalTokens"),
        context_window_tokens: token_usage
            .get("modelContextWindow")
            .and_then(Value::as_u64),
        total_input_tokens: count("total", "inputTokens"),
        total_output_tokens: count("total", "outputTokens"),
    };
    (context != crate::drive::ConversationContext::default()).then_some(context)
}

/// Extract one completed transcript item belonging to this turn. Codex 0.152.1's
/// generated app-server schema defines the rich item vocabulary under this notification.
fn completed_item(notification: &Value, thread_id: &str, turn_id: Option<&str>) -> Option<Value> {
    turn_item(notification, "item/completed", thread_id, turn_id)
}

/// Extract one tool-like item of this turn that has started but not completed (HS2-90FMR2):
/// a command execution, MCP or dynamic tool call, web search, file change, sub-agent call, or
/// image generation. Message and reasoning items are not in-flight work and stay unreported.
fn started_tool_item(
    notification: &Value,
    thread_id: &str,
    turn_id: Option<&str>,
) -> Option<Value> {
    turn_item(notification, "item/started", thread_id, turn_id)
        .filter(|item| crate::tool_progress::codex_tool_name(item).is_some())
}

/// The `item` of a `method` notification routed to this thread and, when known, this turn.
fn turn_item(
    notification: &Value,
    method: &str,
    thread_id: &str,
    turn_id: Option<&str>,
) -> Option<Value> {
    if notification.get("method").and_then(Value::as_str) != Some(method) {
        return None;
    }
    let params = notification.get("params")?;
    if params.get("threadId").and_then(Value::as_str) != Some(thread_id) {
        return None;
    }
    if let Some(want) = turn_id
        && params.get("turnId").and_then(Value::as_str) != Some(want)
    {
        return None;
    }
    params.get("item").cloned()
}

/// Extract one user-visible assistant-text delta for this turn. Current Codex emits
/// these before the corresponding completed `agentMessage` transcript item.
fn agent_message_delta(
    notification: &Value,
    thread_id: &str,
    turn_id: Option<&str>,
) -> Option<(String, String)> {
    if notification.get("method").and_then(Value::as_str) != Some("item/agentMessage/delta") {
        return None;
    }
    let params = notification.get("params")?;
    if params.get("threadId").and_then(Value::as_str) != Some(thread_id) {
        return None;
    }
    if let Some(want) = turn_id
        && params.get("turnId").and_then(Value::as_str) != Some(want)
    {
        return None;
    }
    let item_id = params.get("itemId")?.as_str()?.to_owned();
    let delta = params.get("delta")?.as_str()?.to_owned();
    (!delta.is_empty()).then_some((item_id, delta))
}

/// Codex can retry an error notification internally; retain its diagnostic without
/// emitting Done. Completion or transport closure decides the terminal outcome.
fn turn_error(notification: &Value, thread_id: &str, turn_id: Option<&str>) -> Option<String> {
    if notification.get("method").and_then(Value::as_str) != Some("error") {
        return None;
    }
    let params = notification.get("params")?;
    if params.get("threadId").and_then(Value::as_str) != Some(thread_id) {
        return None;
    }
    if let Some(turn_id) = turn_id
        && params.get("turnId").and_then(Value::as_str) != Some(turn_id)
    {
        return None;
    }
    params.get("willRetry")?.as_bool()?;
    let message = params.get("error")?.get("message")?.as_str()?.trim();
    (!message.is_empty()).then(|| message.to_owned())
}

impl CodexTurn {
    /// Non-blocking scan of newly-arrived notifications for this turn's rich items,
    /// usage, and completion.
    fn poll(&mut self) {
        if self.done.is_some() {
            return;
        }
        let notes = self.inner.notes.lock_or_recover();
        while self.cursor < notes.len() {
            let n = &notes[self.cursor];
            self.cursor += 1;
            if let Some(message) = turn_error(n, &self.thread_id, self.turn_id.as_deref()) {
                self.last_error = Some(message);
            }
            self.limit
                .observe(n, &self.thread_id, self.turn_id.as_deref());
            if let Some(usage) = token_usage_updated(n, &self.thread_id, self.turn_id.as_deref()) {
                self.usage = Some(usage);
            }
            if let Some((item_id, delta)) =
                agent_message_delta(n, &self.thread_id, self.turn_id.as_deref())
            {
                self.streamed_agent_items.insert(item_id);
                self.pending
                    .push_back(crate::drive::TurnEvent::Output(delta));
            }
            if let Some(payload) = started_tool_item(n, &self.thread_id, self.turn_id.as_deref()) {
                self.pending
                    .push_back(crate::drive::TurnEvent::NativeActivity {
                        source: crate::tool_progress::CODEX_ITEM_STARTED_SOURCE.into(),
                        payload,
                    });
            }
            if let Some(payload) = completed_item(n, &self.thread_id, self.turn_id.as_deref()) {
                if payload.get("type").and_then(Value::as_str) == Some("agentMessage") {
                    let item_id = payload
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let text = payload
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if !text.is_empty() && !self.streamed_agent_items.contains(item_id) {
                        self.pending
                            .push_back(crate::drive::TurnEvent::Output(text.to_owned()));
                    }
                } else {
                    self.pending
                        .push_back(crate::drive::TurnEvent::NativeActivity {
                            source: "codex-transcript".into(),
                            payload,
                        });
                }
            }
            if let Some(o) = completed_outcome(
                n,
                &self.thread_id,
                self.turn_id.as_deref(),
                self.last_error.as_deref(),
            ) {
                self.usage = self.usage.clone().or_else(|| {
                    n.get("params")
                        .and_then(|p| p.get("turn"))
                        .and_then(turn_usage)
                });
                if matches!(
                    o,
                    AppServerOutcome::Completed | AppServerOutcome::Interrupted
                ) {
                    self.last_error = None;
                }
                let o = match o {
                    AppServerOutcome::Failed(message) => n
                        .pointer("/params/turn")
                        .and_then(|turn| self.limit.classify_failure(turn))
                        .map_or(AppServerOutcome::Failed(message.clone()), |failure| {
                            AppServerOutcome::Limited {
                                message,
                                error_type: failure.error_type.into(),
                                limit: failure.limit,
                            }
                        }),
                    other => other,
                };
                self.done = Some(o);
                return;
            }
        }
    }
}

impl AppServerTurn for CodexTurn {
    fn is_running(&mut self) -> bool {
        if self.done.is_some() {
            return false;
        }
        self.poll();
        self.done.is_none() && !self.inner.closed.load(Ordering::SeqCst)
    }

    fn wait(&mut self) -> AppServerOutcome {
        loop {
            match self.next_event() {
                Some(crate::drive::TurnEvent::Done(_)) | None => {
                    return self.done.clone().unwrap_or_else(|| {
                        AppServerOutcome::Failed("app-server event stream ended".into())
                    });
                }
                Some(_) => {}
            }
        }
    }

    fn interrupt(&mut self) {
        if self.done.is_some() {
            return;
        }
        if let Some(turn_id) = &self.turn_id {
            let _ = self.inner.request(
                "turn/interrupt",
                json!({ "threadId": self.thread_id, "turnId": turn_id }),
            );
        }
        // The drive's TurnHandle records `Interrupted`; keep our own state terminal so a
        // later `wait()` can't block on a `turn/completed` that may never arrive.
        self.done = Some(AppServerOutcome::Interrupted);
    }

    fn next_event(&mut self) -> Option<crate::drive::TurnEvent> {
        let deadline = Instant::now() + TURN_TIMEOUT;
        loop {
            self.poll();
            if let Some(event) = self.pending.pop_front() {
                return Some(event);
            }
            if let Some(outcome) = &self.done {
                if self.done_emitted {
                    return None;
                }
                self.done_emitted = true;
                return Some(crate::drive::TurnEvent::Done(outcome.done_reason()));
            }
            if self.inner.closed.load(Ordering::SeqCst) {
                self.done = Some(AppServerOutcome::Failed(
                    self.last_error
                        .clone()
                        .unwrap_or_else(|| "app-server connection closed".into()),
                ));
                continue;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.done = Some(AppServerOutcome::Failed(
                    self.last_error
                        .clone()
                        .unwrap_or_else(|| "timeout waiting for turn/completed".into()),
                ));
                continue;
            }
            let notes = self.inner.notes.lock_or_recover();
            if self.cursor < notes.len() {
                continue;
            }
            let _ = self.inner.cvar.wait_timeout_or_recover(notes, remaining);
        }
    }

    fn usage(&mut self) -> Option<crate::drive::Usage> {
        self.poll(); // ensure a just-arrived `turn/completed` has been scanned
        self.usage.clone()
    }
}

// ---- the real transport: a `codex app-server` child over stdio -------------------

/// A live [`RpcTransport`] backed by a `codex app-server …` child process speaking
/// newline-delimited JSON-RPC over its stdio (verified framing). Live-only; unit tests
/// inject a scripted fake instead. Two shapes:
///
/// - [`StdioTransport`] — `codex app-server` **direct**: one server per connection,
///   persistent for that connection's many turns (no process per play). This is the
///   shape the live turn uses today.
/// - [`ProxyTransport`] — `codex app-server proxy`: bridges the shared **daemon**
///   control socket so connections could reuse one instance across the machine. The child
///   spawns and its stdio pipes, but our client can't drive the daemon over it yet
///   (HS2-115). The blocker is now understood (codex 0.148 source, not an undocumented
///   protocol): the daemon control socket is a **plain WebSocket** endpoint — its server
///   does tungstenite `accept_async` on the UDS (`app-server-transport/.../unix_socket.rs`),
///   so the *local* socket needs **no** auth token (the `Authorization: Bearer` check is
///   only on the network `ws://IP:PORT` remote-control path), and the very same JSON-RPC
///   (`initialize` → `thread/*` → `turn/*`) rides as WebSocket **text frames** on
///   `ws://localhost/rpc`. The `proxy` subcommand is a *dumb byte relay* (`stdio_to_uds`:
///   `tokio::io::copy` stdin↔UDS), so writing raw newline JSON-RPC through it reaches a
///   server awaiting an HTTP/WebSocket upgrade → zero bytes back (the "no response" we
///   saw). The **WebSocket framing layer** this needs now exists as [`UdsWsTransport`]
///   (upgrade handshake, then text-frame each message) — but it connects **straight to the
///   UDS**, so the shared daemon is already drivable today (`live::connect_shared_daemon`).
///   Wiring the framing over the `proxy` child's stdio specifically is the only part left
///   open (HS2-115); the protocol engine above is unchanged.
///
/// `codex app-server` direct over stdio — the live-default transport.
pub struct StdioTransport(StreamChild);

impl StdioTransport {
    /// Spawn `program app-server` in `cwd` (with extra `env`, e.g. an isolated
    /// `CODEX_HOME`), piping stdio for JSON-RPC.
    pub fn spawn(
        program: &str,
        cwd: &Path,
        env: &[(String, String)],
    ) -> std::io::Result<Box<Self>> {
        Self::spawn_with_context(program, cwd, env, None)
    }

    pub(crate) fn spawn_with_context(
        program: &str,
        cwd: &Path,
        env: &[(String, String)],
        context: Option<crate::procio::ProcessContext>,
    ) -> std::io::Result<Box<Self>> {
        Ok(Box::new(Self(StreamChild::spawn_with_context(
            program,
            &["app-server"],
            cwd,
            env,
            false,
            context,
        )?)))
    }
}

impl StdioTransport {
    /// Spawn a short-lived `program app-server` for a capability probe (the model catalog,
    /// HS2-BJ7A59): it leads its own process group and is tracked as an in-flight probe, so
    /// the returned guard kills it at `deadline`, on drop, or when the process stops probing.
    /// Long-lived drive sessions keep using [`StdioTransport::spawn`].
    pub fn spawn_probe(
        program: &str,
        cwd: &Path,
        env: &[(String, String)],
        deadline: std::time::Duration,
    ) -> std::io::Result<(Box<Self>, crate::probe::ProbeGroup)> {
        // HS2-9820JG: the transport owns the leader's `Child`; the guard signals and reaps
        // it only through that handle.
        let (child, guard) = crate::probe::ProbeGroup::spawn(
            || StreamChild::spawn_with(program, &["app-server"], cwd, env, true),
            StreamChild::probe_leader,
            deadline,
        )?;
        Ok((Box::new(Self(child)), guard))
    }
}

impl RpcTransport for StdioTransport {
    fn split(self: Box<Self>) -> (Box<dyn RpcWriter>, Box<dyn RpcReader>) {
        self.0.into_halves()
    }
}

/// `codex app-server proxy` — relays stdio to the shared daemon control socket. The socket
/// speaks a **plain WebSocket** (text-frame JSON-RPC); the daemon is already driven today
/// via [`UdsWsTransport`] (straight to the UDS), so this raw byte-relay variant is unused —
/// wiring the WebSocket framing over *this* child's stdio is optional (HS2-115; see the
/// transport-family doc above).
pub struct ProxyTransport(StreamChild);

impl ProxyTransport {
    /// Spawn `program app-server proxy` in `cwd`, piping stdio for JSON-RPC.
    pub fn spawn(program: &str, cwd: &Path) -> std::io::Result<Box<Self>> {
        Ok(Box::new(Self(StreamChild::spawn(
            program,
            &["app-server", "proxy"],
            cwd,
            &[],
        )?)))
    }
}

impl RpcTransport for ProxyTransport {
    fn split(self: Box<Self>) -> (Box<dyn RpcWriter>, Box<dyn RpcReader>) {
        self.0.into_halves()
    }
}

// ---- the shared-daemon transport: a WebSocket over the control socket ------------

/// A live [`RpcTransport`] to the **shared** Codex app-server daemon (HS2-115). The daemon
/// control socket (`$CODEX_HOME/app-server-control/app-server-control.sock`) is a *plain*
/// WebSocket endpoint — its server does tungstenite `accept_async` on the UDS (no auth
/// token for the local socket) and carries the same `initialize`/`thread/*`/`turn/*`
/// JSON-RPC as WebSocket **text frames** on `ws://localhost/rpc`. So this connects the UDS
/// directly (the way codex's own client does), upgrades to a WebSocket, and adapts it to
/// the line-oriented [`RpcTransport`] the [`CodexAppServer`] engine expects.
///
/// One dedicated thread owns a current-thread Tokio runtime that drives a single `select!`
/// loop over the split sink/stream, bridged to the sync [`RpcWriter`]/[`RpcReader`] halves
/// by channels — so the [`tokio_tungstenite`] `WebSocketStream` (single-owner) never has to
/// be shared across threads. Multiple host connections can each open one of these against
/// the *same* daemon, reusing one codex instance across the machine.
pub struct UdsWsTransport {
    /// Outbound JSON-RPC lines → the ws task (which frames them as text messages).
    out_tx: tokio::sync::mpsc::UnboundedSender<String>,
    /// Inbound JSON-RPC lines the ws task decoded from text frames.
    in_rx: std::sync::mpsc::Receiver<String>,
}

/// Codex can expose its private control socket through a long alias in `CODEX_HOME`
/// (HS2-5A5SKV). The kernel needs a pathname that fits the Unix address itself;
/// resolving the alias after daemon startup avoids moving any durable home or credentials.
#[cfg(unix)]
fn control_socket_connect_path(socket_path: &Path, owner: u32) -> std::io::Result<PathBuf> {
    use std::io::{Error, ErrorKind};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    use std::os::unix::net::SocketAddr;

    // Keep literal valid addresses and let the existing connector handle non-pathname
    // addresses (including Linux abstract sockets) as before.
    if SocketAddr::from_pathname(socket_path).is_ok()
        || socket_path.as_os_str().as_bytes().contains(&0)
    {
        return Ok(socket_path.to_path_buf());
    }

    let resolving = |error: Error| {
        Error::new(
            error.kind(),
            format!(
                "Codex control socket path exceeds the Unix address limit; resolving its target: {error}"
            ),
        )
    };
    let alias = std::fs::symlink_metadata(socket_path).map_err(resolving)?;
    // Prefer a usable absolute link spelling (e.g. /tmp rather than /private/tmp on
    // macOS). Canonicalization also handles relative links and aliased parent directories.
    let target = std::fs::read_link(socket_path)
        .ok()
        .filter(|target| target.is_absolute() && SocketAddr::from_pathname(target).is_ok())
        .map_or_else(|| hotsheet_sync::paths::canonicalize(socket_path), Ok)
        .map_err(resolving)?;
    let metadata = std::fs::metadata(&target).map_err(resolving)?;
    if !metadata.file_type().is_socket() {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "resolved Codex control socket target is not a Unix socket",
        ));
    }
    if alias.uid() != owner || metadata.uid() != owner {
        return Err(Error::new(
            ErrorKind::PermissionDenied,
            "Codex control socket alias and target must be owned by this user",
        ));
    }
    SocketAddr::from_pathname(&target).map_err(|error| {
        Error::new(
            error.kind(),
            format!(
                "resolved Codex control socket path still exceeds the Unix address limit: {error}"
            ),
        )
    })?;
    Ok(target)
}

#[cfg(all(test, unix))]
mod control_socket_tests {
    use super::*;
    use std::io::ErrorKind;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;
    use std::os::unix::net::{SocketAddr, UnixListener};

    fn address_capacity() -> usize {
        std::mem::size_of::<libc::sockaddr_un>() - std::mem::offset_of!(libc::sockaddr_un, sun_path)
    }

    fn path_with_bytes(root: &Path, length: usize, prefix: &str) -> PathBuf {
        let remaining = length - root.as_os_str().as_bytes().len() - 1 - prefix.len();
        root.join(format!(
            "{prefix}{}{}",
            "é".repeat(remaining / 2),
            "x".repeat(remaining % 2)
        ))
    }

    fn owner() -> u32 {
        // SAFETY: geteuid has no preconditions.
        unsafe { libc::geteuid() }
    }

    #[test]
    fn hs2_5a5skv_control_socket_boundary_counts_bytes_and_keeps_short_spelling() {
        let root = tempfile::tempdir_in("/tmp").unwrap();
        let capacity = address_capacity();
        // An absolute /tmp spelling at the boundary can be usable even though
        // canonicalization expands that directory to /private/tmp on macOS.
        let target = path_with_bytes(root.path(), capacity - 1, "target-");
        let _listener = UnixListener::bind(&target).unwrap();
        for length in [capacity - 1, capacity, capacity + 2] {
            let alias = path_with_bytes(root.path(), length, "alias-");
            assert_eq!(alias.as_os_str().as_bytes().len(), length);
            symlink(&target, &alias).unwrap();
            assert_eq!(SocketAddr::from_pathname(&alias).is_ok(), length < capacity);
            let selected = control_socket_connect_path(&alias, owner()).unwrap();
            if length < capacity {
                assert_eq!(selected, alias, "keep a valid literal alias");
            } else {
                assert_eq!(selected, target, "use the short absolute socket spelling");
            }
        }
    }

    #[test]
    fn hs2_5a5skv_resolves_a_socket_through_a_long_parent_alias() {
        let root = tempfile::tempdir_in("/tmp").unwrap();
        let actual = root.path().join("actual");
        std::fs::create_dir(&actual).unwrap();
        let target = actual.join("control.sock");
        let _listener = UnixListener::bind(&target).unwrap();
        let parent = root.path().join("long-".repeat(30));
        symlink(&actual, &parent).unwrap();
        let socket = parent.join("control.sock");
        assert!(SocketAddr::from_pathname(&socket).is_err());
        assert_eq!(
            control_socket_connect_path(&socket, owner()).unwrap(),
            hotsheet_sync::paths::canonicalize(&target).unwrap()
        );
        symlink("control.sock", actual.join("alias.sock")).unwrap();
        assert_eq!(
            control_socket_connect_path(&parent.join("alias.sock"), owner()).unwrap(),
            hotsheet_sync::paths::canonicalize(&target).unwrap()
        );
    }

    #[test]
    fn hs2_5a5skv_rejects_missing_unsafe_and_unconnectable_targets() {
        let root = tempfile::tempdir_in("/tmp").unwrap();
        let alias = path_with_bytes(root.path(), address_capacity(), "alias-");
        assert_eq!(
            control_socket_connect_path(&alias, owner())
                .unwrap_err()
                .kind(),
            ErrorKind::NotFound
        );
        let target = root.path().join("target.sock");
        symlink(&target, &alias).unwrap();
        assert_eq!(
            control_socket_connect_path(&alias, owner())
                .unwrap_err()
                .kind(),
            ErrorKind::NotFound
        );
        std::fs::write(&target, b"synthetic non-socket").unwrap();
        let error = control_socket_connect_path(&alias, owner()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert!(error.to_string().contains("not a Unix socket"));
        std::fs::remove_file(&target).unwrap();
        let listener = UnixListener::bind(&target).unwrap();
        let error = control_socket_connect_path(&alias, owner().wrapping_add(1)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::PermissionDenied);
        assert!(error.to_string().contains("owned by this user"));
        drop(listener);
        // A stale alias to an owned socket is still a failed connection, not a
        // reason to find a different socket or try starting another session.
        let error = UdsWsTransport::connect(&alias).err().expect("no listener");
        assert_eq!(error.kind(), ErrorKind::ConnectionRefused);

        let long_parent = root.path().join("long-".repeat(30));
        std::fs::create_dir(&long_parent).unwrap();
        let short_parent = root.path().join("short");
        symlink(&long_parent, &short_parent).unwrap();
        let _listener = UnixListener::bind(short_parent.join("control.sock")).unwrap();
        let error =
            control_socket_connect_path(&long_parent.join("control.sock"), owner()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert!(
            error
                .to_string()
                .contains("still exceeds the Unix address limit")
        );
    }
}

impl UdsWsTransport {
    /// Connect to the daemon control socket at `socket_path`, performing the WebSocket
    /// upgrade before returning so a bad socket / failed handshake surfaces here (not as a
    /// later `initialize` timeout). Live-only; unit tests point it at a scripted WebSocket
    /// daemon over a temp UDS.
    #[cfg(unix)]
    pub fn connect(socket_path: &Path) -> std::io::Result<Box<Self>> {
        Self::connect_before(socket_path, REQUEST_TIMEOUT)
    }

    #[cfg(unix)]
    fn connect_before(socket_path: &Path, timeout: Duration) -> std::io::Result<Box<Self>> {
        use std::sync::mpsc::channel as std_channel;

        let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let (in_tx, in_rx) = std_channel::<String>();
        // Reports the handshake result back to this call before the loop takes over.
        let (ready_tx, ready_rx) = std_channel::<std::io::Result<()>>();
        // SAFETY: geteuid has no preconditions and returns this process's effective user.
        let path = control_socket_connect_path(socket_path, unsafe { libc::geteuid() })?;

        std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = ready_tx.send(Err(e)); // the receiver may be gone; nothing to tell
                    return;
                }
            };
            rt.block_on(async move {
                use futures_util::{SinkExt, StreamExt};
                use tokio_tungstenite::tungstenite::Message;

                // Plain WS upgrade; the local UDS server ignores host/path/origin.
                let ws = match tokio::time::timeout(timeout, async {
                    let stream = tokio::net::UnixStream::connect(&path).await?;
                    tokio_tungstenite::client_async("ws://localhost/rpc", stream)
                        .await
                        .map(|(ws, _)| ws)
                        .map_err(std::io::Error::other)
                })
                .await
                {
                    Ok(Ok(ws)) => ws,
                    Ok(Err(e)) => {
                        let _ = ready_tx.send(Err(e)); // the receiver may be gone; nothing to tell
                        return;
                    }
                    Err(e) => {
                        let _ = ready_tx
                            .send(Err(std::io::Error::new(std::io::ErrorKind::TimedOut, e)));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok(())); // the receiver may be gone; nothing to tell

                let (mut write, mut read) = ws.split();
                loop {
                    tokio::select! {
                        // Prefer draining outbound so a request is on the wire before we
                        // block again on the read.
                        biased;
                        outbound = out_rx.recv() => match outbound {
                            Some(line) => {
                                if write.send(Message::Text(line.into())).await.is_err() {
                                    break;
                                }
                            }
                            None => break, // all RpcWriters dropped → connection done
                        },
                        frame = read.next() => match frame {
                            Some(Ok(Message::Text(t))) => {
                                if in_tx.send(t.to_string()).is_err() {
                                    break; // reader gone
                                }
                            }
                            // Keep the connection healthy; ignore server data frames.
                            Some(Ok(Message::Ping(p))) => {
                                let _ = write.send(Message::Pong(p)).await;
                            }
                            Some(Ok(Message::Close(_))) | None => break,
                            Some(Ok(_)) => {}
                            Some(Err(_)) => break,
                        },
                    }
                }
            });
        });

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Box::new(Self { out_tx, in_rx })),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(std::io::Error::other(
                "websocket thread exited before the handshake completed",
            )),
        }
    }

    #[cfg(not(unix))]
    pub fn connect(_socket_path: &Path) -> std::io::Result<Box<Self>> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "Codex shared-daemon Unix sockets are unavailable on this platform",
        ))
    }

    #[cfg(not(unix))]
    fn connect_before(socket_path: &Path, _timeout: Duration) -> std::io::Result<Box<Self>> {
        Self::connect(socket_path)
    }
}

impl RpcTransport for UdsWsTransport {
    fn split(self: Box<Self>) -> (Box<dyn RpcWriter>, Box<dyn RpcReader>) {
        let Self { out_tx, in_rx } = *self;
        (
            Box::new(WsWriter {
                out_tx: Some(out_tx),
            }),
            Box::new(WsReader { in_rx }),
        )
    }
}

/// Write half: hand each JSON-RPC line to the ws task to be framed as a text message.
struct WsWriter {
    out_tx: Option<tokio::sync::mpsc::UnboundedSender<String>>,
}

impl RpcWriter for WsWriter {
    fn send(&mut self, msg: &str) -> std::io::Result<()> {
        self.out_tx
            .as_ref()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "writer closed"))?
            .send(msg.to_string())
            .map_err(|_| std::io::Error::other("websocket connection closed"))
    }

    fn close(&mut self) {
        self.out_tx.take();
    }
}

/// Read half: the ws task pushes each decoded text frame here; a closed channel is EOF.
struct WsReader {
    in_rx: std::sync::mpsc::Receiver<String>,
}

impl RpcReader for WsReader {
    fn recv(&mut self) -> std::io::Result<Option<String>> {
        Ok(self.in_rx.recv().ok())
    }
}

/// The shared daemon's control-socket path for a given `CODEX_HOME`, mirroring codex's own
/// `app_server_control_socket_path`: `<codex_home>/app-server-control/app-server-control.sock`.
/// Newer daemons may expose this as an alias to a shorter private socket. The Unix transport
/// resolves that alias when its literal pathname exceeds the address limit (HS2-5A5SKV).
pub fn codex_control_socket_path(codex_home: &Path) -> PathBuf {
    codex_home
        .join("app-server-control")
        .join("app-server-control.sock")
}

/// Ensure the shared Codex app-server daemon is running before connecting to it. The CLI's
/// `daemon start` is idempotent ("start … if it is not already running"). Uses the ambient
/// `CODEX_HOME`; see [`ensure_codex_daemon_in`] to target a specific home. Live-only
/// (BackingService, `docs/13` §13.5).
pub fn ensure_codex_daemon(program: &str) -> std::io::Result<()> {
    run_daemon_start(program, None, None)
}

/// Like [`ensure_codex_daemon`], but starts the daemon for a specific `CODEX_HOME` — so a
/// per-project **isolated** home gets its own shared daemon (HS2-B7C66H), keeping MCP
/// isolation while still reusing one codex instance across a run's turns.
pub fn ensure_codex_daemon_in(program: &str, codex_home: &Path) -> std::io::Result<()> {
    run_daemon_start(program, Some(codex_home), None)
}

/// [`ensure_codex_daemon_in`] from an `ai_drive` plugin, whose own environment is cleared
/// (HS2-MP8ZRQ): `daemon start` runs with exactly `env` (what a host launch inherits) plus
/// `CODEX_HOME`, and is journaled under the host's `machine_home`.
pub fn ensure_codex_daemon_launched(
    program: &str,
    codex_home: &Path,
    env: &[(String, String)],
    machine_home: Option<&Path>,
) -> std::io::Result<()> {
    run_daemon_start(program, Some(codex_home), Some((env, machine_home)))
}

/// The environment and machine home a daemon start uses instead of this process's own.
type DaemonLaunch<'a> = (&'a [(String, String)], Option<&'a Path>);

fn run_daemon_start(
    program: &str,
    codex_home: Option<&Path>,
    launch: Option<DaemonLaunch<'_>>,
) -> std::io::Result<()> {
    let mut cmd = match launch {
        None => hotsheet_ticketing::git::launch(program),
        Some((env, _)) => {
            let search = hotsheet_ticketing::git::child_path(
                env.iter()
                    .map(|(name, value)| (name.as_str(), value.as_str())),
            );
            let mut cmd =
                hotsheet_ticketing::git::launch_resolved(program, search.as_deref(), None);
            cmd.env_clear()
                .envs(env.iter().map(|(name, value)| (name, value)));
            cmd
        }
    };
    cmd.args(["app-server", "daemon", "start"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(home) = codex_home {
        cmd.env("CODEX_HOME", home);
    }
    let journal_home = launch
        .and_then(|(_, home)| home.map(Path::to_path_buf))
        .unwrap_or_else(hotsheet_plugins::hotsheet_home);
    let output = hotsheet_process_journal::LaunchContext {
        journal: hotsheet_process_journal::ProcessJournal::at(journal_home),
        supervisor: "hotsheet",
        purpose: hotsheet_process_journal::Purpose::CodexDaemon,
        project_id: None,
        session_id: None,
        binary_revision: option_env!("HOT_SHEET_BUILD_REVISION").map(str::to_owned),
    }
    .output(&mut cmd)?;
    if output.status.success() {
        Ok(())
    } else {
        let detail = daemon_failure_detail(&output.stdout, &output.stderr);
        Err(std::io::Error::other(format!(
            "`{program} app-server daemon start` exited with {}{}",
            output.status,
            detail.map_or_else(String::new, |value| format!(": {value}"))
        )))
    }
}

fn daemon_failure_detail(stdout: &[u8], stderr: &[u8]) -> Option<String> {
    let stderr = String::from_utf8_lossy(stderr).trim().to_owned();
    if !stderr.is_empty() {
        return Some(stderr);
    }
    let stdout = String::from_utf8_lossy(stdout).trim().to_owned();
    (!stdout.is_empty()).then_some(stdout)
}

/// The Codex `app-server daemon` as a [`BackingService`] (`docs/13` §13.5): the concrete
/// [`ensure_codex_daemon_in`] prestart behind the tool-id-free [`Drive::service`] accessor,
/// so a generic caller warms the daemon without importing this module. Carries the `codex`
/// program name and an optional per-project isolated `CODEX_HOME` (HS2-B7C66H).
///
/// [`BackingService`]: crate::drive::BackingService
/// [`Drive::service`]: crate::drive::Drive::service
#[derive(Debug, Clone)]
pub struct CodexDaemonService {
    program: String,
    codex_home: Option<std::path::PathBuf>,
}

impl CodexDaemonService {
    /// A service for the ambient `CODEX_HOME`.
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            codex_home: None,
        }
    }

    /// A service targeting a specific (isolated) `CODEX_HOME`.
    pub fn with_home(
        program: impl Into<String>,
        codex_home: impl Into<std::path::PathBuf>,
    ) -> Self {
        Self {
            program: program.into(),
            codex_home: Some(codex_home.into()),
        }
    }
}

impl crate::drive::BackingService for CodexDaemonService {
    fn name(&self) -> &str {
        "codex-app-server"
    }

    fn prestart(&self) -> std::io::Result<()> {
        match &self.codex_home {
            Some(home) => ensure_codex_daemon_in(&self.program, home),
            None => ensure_codex_daemon(&self.program),
        }
    }
}

/// Stop the shared Codex daemon for a specific `CODEX_HOME` (`daemon stop` is a no-op if
/// none is running). Used to tear down a per-run isolated-home daemon so it isn't orphaned
/// when the home goes away (HS2-9M6T68). Best-effort: returns the child's status.
pub fn stop_codex_daemon_in(program: &str, codex_home: &Path) -> std::io::Result<()> {
    let mut command = hotsheet_ticketing::git::launch(program);
    command
        .args(["app-server", "daemon", "stop"])
        .env("CODEX_HOME", codex_home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    hotsheet_process_journal::LaunchContext {
        journal: hotsheet_process_journal::ProcessJournal::at(hotsheet_plugins::hotsheet_home()),
        supervisor: "hotsheet",
        purpose: hotsheet_process_journal::Purpose::CodexDaemon,
        project_id: None,
        session_id: None,
        binary_revision: option_env!("HOT_SHEET_BUILD_REVISION").map(str::to_owned),
    }
    .status(&mut command)
    .map(|_| ())
}

// ---- a scripted daemon for tests (no live codex) ---------------------------------

/// A loopback [`RpcTransport`] that answers the real client's protocol in-process, so
/// [`CodexAppServer`] is tested end to end (handshake → thread → turn → interrupt) with
/// no `codex` binary. Exposed for the crate's tests.
#[cfg(test)]
pub(crate) mod scripted {
    use super::*;

    /// How the scripted daemon resolves a `turn/start`.
    #[derive(Clone, Copy)]
    pub enum TurnMode {
        /// Emit `turn/completed` (status `completed`) immediately after the response.
        AutoComplete,
        /// Emit `turn/completed` (status `failed`) immediately after the response.
        AutoFail,
        /// Stay running; only emit `turn/completed` (status `interrupted`) on
        /// `turn/interrupt`.
        UntilInterrupt,
        /// Start a command execution item that never completes, then behave like
        /// [`Self::UntilInterrupt`] (HS2-90FMR2).
        ToolUntilInterrupt,
    }

    pub struct ScriptedDaemon {
        mode: TurnMode,
        log: Option<Arc<Mutex<Vec<Value>>>>,
        allowance_mode: AllowanceMode,
        initialize_home: Option<String>,
    }

    #[derive(Clone, Copy, Default)]
    pub enum AllowanceMode {
        #[default]
        ChatGpt,
        ApiKey,
        SwitchDuringRead,
        ServiceIdentity,
        OldServer,
        SwitchDuringActivity,
    }

    impl ScriptedDaemon {
        pub fn new(mode: TurnMode) -> Box<Self> {
            Box::new(Self {
                mode,
                log: None,
                allowance_mode: AllowanceMode::ChatGpt,
                initialize_home: Some("/tmp/codex".into()),
            })
        }

        /// A daemon that also records every request the client sends, so a test can assert
        /// the exact protocol parameters (HS2-NHRDMW).
        pub fn recording(mode: TurnMode) -> (Box<Self>, Arc<Mutex<Vec<Value>>>) {
            let log = Arc::new(Mutex::new(Vec::new()));
            (
                Box::new(Self {
                    mode,
                    log: Some(log.clone()),
                    allowance_mode: AllowanceMode::ChatGpt,
                    initialize_home: Some("/tmp/codex".into()),
                }),
                log,
            )
        }

        pub fn recording_home(home: Option<String>) -> (Box<Self>, Arc<Mutex<Vec<Value>>>) {
            let (mut transport, log) = Self::recording(TurnMode::AutoComplete);
            transport.initialize_home = home;
            (transport, log)
        }

        pub fn recording_allowance(mode: AllowanceMode) -> (Box<Self>, Arc<Mutex<Vec<Value>>>) {
            let (mut transport, log) = Self::recording(TurnMode::AutoComplete);
            transport.allowance_mode = mode;
            (transport, log)
        }
    }

    impl RpcTransport for ScriptedDaemon {
        fn split(self: Box<Self>) -> (Box<dyn RpcWriter>, Box<dyn RpcReader>) {
            let (tx, rx) = channel::<String>();
            (
                Box::new(ScriptWriter {
                    out: Some(tx),
                    mode: self.mode,
                    log: self.log,
                    allowance_mode: self.allowance_mode,
                    initialize_home: self.initialize_home,
                }),
                Box::new(ScriptReader { inbox: rx }),
            )
        }
    }

    /// Parses each outgoing request and queues the daemon's replies onto the loopback.
    struct ScriptWriter {
        out: Option<Sender<String>>,
        mode: TurnMode,
        log: Option<Arc<Mutex<Vec<Value>>>>,
        allowance_mode: AllowanceMode,
        initialize_home: Option<String>,
    }

    impl ScriptWriter {
        fn push(&self, v: Value) {
            if let Some(out) = &self.out {
                let _ = out.send(v.to_string());
            }
        }
    }

    impl RpcWriter for ScriptWriter {
        fn send(&mut self, msg: &str) -> std::io::Result<()> {
            let v: Value = serde_json::from_str(msg).expect("client sends valid JSON");
            if let Some(log) = &self.log {
                log.lock_or_recover().push(v.clone());
            }
            let method = v.get("method").and_then(Value::as_str).unwrap_or("");
            let id = v.get("id").cloned();
            let params = v.get("params").cloned().unwrap_or(Value::Null);
            let respond = |w: &ScriptWriter, result: Value| {
                if let Some(id) = &id {
                    w.push(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
                }
            };
            match method {
                "initialize" => respond(
                    self,
                    json!({ "userAgent": "codex/test", "codexHome": self.initialize_home,
                            "platformFamily": "unix", "platformOs": "macos" }),
                ),
                "initialized" => {} // client notification; nothing to answer
                "account/read" => {
                    let account = match self.allowance_mode {
                        AllowanceMode::ApiKey => json!({"type":"apiKey"}),
                        AllowanceMode::ServiceIdentity => Value::Null,
                        _ => json!({"type":"chatgpt","email":"synthetic@example.invalid"}),
                    };
                    respond(self, json!({"account":account}));
                }
                "account/rateLimits/read" => {
                    let update = |percent| {
                        json!({"method":"account/rateLimits/updated","params":{"rateLimits":{
                            "limitId":"codex","primary":{"usedPercent":percent}
                        }}})
                    };
                    self.push(update(5));
                    if matches!(self.allowance_mode, AllowanceMode::SwitchDuringRead) {
                        self.push(
                            json!({"method":"account/updated","params":{"authMode":"apiKey"}}),
                        );
                    }
                    respond(
                        self,
                        json!({"rateLimits":{"limitId":"codex","primary":{"usedPercent":10}}}),
                    );
                    self.push(update(25));
                }
                "account/usage/read" => {
                    if matches!(self.allowance_mode, AllowanceMode::SwitchDuringActivity) {
                        self.push(
                            json!({"method":"account/updated","params":{"authMode":"chatgpt"}}),
                        );
                    }
                    if matches!(self.allowance_mode, AllowanceMode::OldServer) {
                        self.push(json!({"jsonrpc":"2.0","id":id,"error":{
                            "code":-32601,"message":"synthetic private input"
                        }}));
                    } else {
                        respond(
                            self,
                            json!({
                                "summary":{"lifetimeTokens":1000,"longestRunningTurnSec":40,"currentStreakDays":0},
                                "dailyUsageBuckets":[{"startDate":"2026-06-19","tokens":50}],
                                "email":"synthetic@example.invalid"
                            }),
                        );
                    }
                }
                "model/list" => {
                    if params.get("cursor").and_then(Value::as_str) == Some("next") {
                        respond(
                            self,
                            json!({ "data": [
                                { "id": "runtime-hidden", "model": "runtime-hidden",
                                  "displayName": "Hidden", "hidden": true,
                                  "supportedReasoningEfforts": [],
                                  "defaultReasoningEffort": "medium", "isDefault": false },
                                { "id": "runtime-fast", "model": "runtime-fast",
                                  "displayName": "Runtime Fast", "hidden": false,
                                  "supportedReasoningEfforts": [
                                    { "reasoningEffort": "low", "description": "Fast" }
                                  ], "defaultReasoningEffort": "low", "isDefault": false }
                            ], "nextCursor": null }),
                        );
                    } else {
                        respond(
                            self,
                            json!({ "data": [
                                { "id": "runtime-default", "model": "runtime-default",
                                  "displayName": "Runtime Default", "hidden": false,
                                  "supportedReasoningEfforts": [
                                    { "reasoningEffort": "medium", "description": "Balanced" },
                                    { "reasoningEffort": "medium", "description": "Duplicate" },
                                    { "reasoningEffort": "  ", "description": "Invalid" },
                                    { "reasoningEffort": "high", "description": "Deep" }
                                  ], "defaultReasoningEffort": "medium", "isDefault": true }
                            ], "nextCursor": "next" }),
                        );
                    }
                }
                "thread/start" => respond(self, json!({ "thread": { "id": "thread-1" } })),
                "thread/resume" => {
                    let tid = params
                        .get("threadId")
                        .and_then(Value::as_str)
                        .unwrap_or("thread-1")
                        .to_string();
                    respond(self, json!({ "thread": { "id": tid } }))
                }
                "turn/start" => {
                    let thread_id = params
                        .get("threadId")
                        .and_then(Value::as_str)
                        .unwrap_or("thread-1")
                        .to_string();
                    respond(
                        self,
                        json!({ "turn": { "id": "turn-1", "status": "inProgress" } }),
                    );
                    self.push(json!({ "jsonrpc": "2.0", "method": "turn/started",
                        "params": { "threadId": thread_id, "turn": { "id": "turn-1", "status": "inProgress" } } }));
                    let status = match self.mode {
                        TurnMode::AutoComplete => Some("completed"),
                        TurnMode::AutoFail => Some("failed"),
                        TurnMode::UntilInterrupt | TurnMode::ToolUntilInterrupt => None,
                    };
                    if matches!(self.mode, TurnMode::ToolUntilInterrupt) {
                        // Codex 0.152.1 `item/started`: the item as it begins, status inProgress.
                        self.push(json!({ "jsonrpc": "2.0", "method": "item/started",
                            "params": { "threadId": thread_id, "turnId": "turn-1",
                                "item": { "id": "item-long", "type": "commandExecution",
                                    "command": "cargo test --workspace", "cwd": "/tmp/project",
                                    "status": "inProgress", "commandActions": [],
                                    "aggregatedOutput": null, "durationMs": null,
                                    "exitCode": null, "processId": null, "source": null,
                                    "scriptPath": null, "pluginId": null } } }));
                    }
                    if let Some(status) = status {
                        let turn = if status == "failed" {
                            json!({ "id": "turn-1", "status": "failed",
                                    "error": { "message": "boom" } })
                        } else {
                            // A tool item is announced when it starts (HS2-90FMR2), then a
                            // reasoning item starts that is never reported as in-flight work.
                            self.push(json!({ "jsonrpc": "2.0", "method": "item/started",
                                "params": { "threadId": thread_id, "turnId": "turn-1",
                                    "item": { "id": "item-1", "type": "commandExecution",
                                        "command": "cargo test", "cwd": "/tmp/project",
                                        "status": "inProgress", "commandActions": [],
                                        "aggregatedOutput": null, "durationMs": null,
                                        "exitCode": null, "processId": null, "source": null,
                                        "scriptPath": null, "pluginId": null } } }));
                            self.push(json!({ "jsonrpc": "2.0", "method": "item/started",
                                "params": { "threadId": thread_id, "turnId": "turn-1",
                                    "item": { "id": "item-think", "type": "reasoning",
                                        "summary": [], "content": [] } } }));
                            // Another thread's started item never reaches this turn.
                            self.push(json!({ "jsonrpc": "2.0", "method": "item/started",
                                "params": { "threadId": "other-thread", "turnId": "turn-1",
                                    "item": { "id": "item-x", "type": "commandExecution",
                                        "command": "rm -rf /" } } }));
                            // Codex 0.152.1 rich transcript item, emitted before usage and
                            // terminal completion exactly like the generated protocol schema.
                            self.push(json!({ "jsonrpc": "2.0", "method": "item/completed",
                                "params": { "threadId": thread_id, "turnId": "turn-1",
                                    "item": { "id": "item-1", "type": "commandExecution",
                                        "command": "cargo test", "cwd": "/tmp/project",
                                        "status": "completed", "commandActions": [],
                                        "aggregatedOutput": null, "durationMs": 12,
                                        "exitCode": 0, "processId": null, "source": null,
                                        "scriptPath": null, "pluginId": null } } }));
                            self.push(
                                json!({ "jsonrpc": "2.0", "method": "item/agentMessage/delta",
                                "params": { "threadId": thread_id, "turnId": "turn-1",
                                    "itemId": "item-answer", "delta": "Today is Thursday." } }),
                            );
                            self.push(json!({ "jsonrpc": "2.0", "method": "item/completed",
                                "params": { "threadId": thread_id, "turnId": "turn-1",
                                    "completedAtMs": 1,
                                    "item": { "id": "item-answer", "type": "agentMessage",
                                        "text": "Today is Thursday.", "phase": "final" } } }));
                            // Codex 0.148 reports usage immediately before completion in a
                            // separate notification (live-verified by HS2-CQ6B96).
                            self.push(json!({ "jsonrpc": "2.0",
                                "method": "thread/tokenUsage/updated",
                                "params": { "threadId": thread_id, "turnId": "turn-1",
                                    "tokenUsage": { "last": { "inputTokens": 1200,
                                        "cachedInputTokens": 250, "outputTokens": 340,
                                        "totalTokens": 1540 } } } }));
                            json!({ "id": "turn-1", "status": status })
                        };
                        self.push(json!({ "jsonrpc": "2.0", "method": "turn/completed",
                            "params": { "threadId": thread_id, "turn": turn } }));
                    }
                }
                "turn/interrupt" => {
                    let thread_id = params
                        .get("threadId")
                        .and_then(Value::as_str)
                        .unwrap_or("thread-1")
                        .to_string();
                    respond(self, json!({}));
                    self.push(json!({ "jsonrpc": "2.0", "method": "turn/completed",
                        "params": { "threadId": thread_id,
                                    "turn": { "id": "turn-1", "status": "interrupted" } } }));
                }
                _ => respond(self, json!({})),
            }
            Ok(())
        }

        fn close(&mut self) {
            self.out.take();
        }
    }

    struct ScriptReader {
        inbox: std::sync::mpsc::Receiver<String>,
    }
    impl RpcReader for ScriptReader {
        fn recv(&mut self) -> std::io::Result<Option<String>> {
            // Block until the writer queues a reply, or all writers drop (connection end).
            Ok(self.inbox.recv().ok())
        }
    }
}

#[cfg(test)]
mod approval_tests {
    use super::*;
    use crate::permission::{Decision, PermissionBridge, Rule, SharedPermissionBridge};

    struct NullWriter;
    impl RpcWriter for NullWriter {
        fn send(&mut self, _: &str) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn policy(rules: Vec<Rule>, default: Decision) -> PermissionPolicy {
        PermissionPolicy {
            bridge: Arc::new(SharedPermissionBridge::new(PermissionBridge::with_rules(
                rules,
            ))),
            project: String::new(),
            connection: "codex".into(),
            default,
            // Short so the "unmatched → blocks then falls back to default" test is quick.
            timeout: Duration::from_millis(30),
        }
    }

    #[test]
    fn hs2_0g1fp6_no_policy_declines_every_approval_and_maps_reply_tokens() {
        // A bare headless run has nobody to ask: every approval method gets its decline
        // token and never its grant token (HS2-0G1FP6).
        let legacy_no = json!({ "denied": { "rejection": LEGACY_REJECTION } });
        for (method, no, yes) in [
            ("execCommandApproval", legacy_no.clone(), "approved"),
            ("applyPatchApproval", legacy_no, "approved"),
            (
                "item/commandExecution/requestApproval",
                json!("decline"),
                "accept",
            ),
            (
                "item/fileChange/requestApproval",
                json!("decline"),
                "accept",
            ),
        ] {
            let reply = decide_approval(None, method, &json!({"command": ["rm", "-rf", "x"]}));
            assert_eq!(reply, json!({ "decision": no }), "{method}");
            assert_ne!(reply["decision"], yes, "{method} must never be granted");
        }
        // An unrecognized request → empty result (no decision either way).
        assert_eq!(
            decide_approval(None, "somethingElse", &json!({})),
            json!({})
        );
    }

    /// The reader-thread path a live connection takes: with no policy attached, an approval
    /// ServerRequest is answered at once with the decline token (HS2-0G1FP6).
    #[test]
    fn hs2_0g1fp6_a_connection_without_a_policy_writes_a_decline_reply() {
        struct Capture(Arc<Mutex<Vec<String>>>);
        impl RpcWriter for Capture {
            fn send(&mut self, msg: &str) -> std::io::Result<()> {
                self.0.lock_or_recover().push(msg.to_string());
                Ok(())
            }
        }
        let sent = Arc::new(Mutex::new(Vec::new()));
        let inner = Inner {
            writer: Mutex::new(Box::new(Capture(sent.clone()))),
            request_timeout: REQUEST_TIMEOUT,
            next_id: AtomicI64::new(1),
            pending: Mutex::new(HashMap::new()),
            allowance_observations: Default::default(),
            notes: Mutex::new(Vec::new()),
            cvar: Condvar::new(),
            closed: AtomicBool::new(false),
            fail_pending_on_close: false,
            permission: Mutex::new(None),
            active_approval: AtomicU64::new(0),
        };
        inner.on_message(
            &json!({"jsonrpc":"2.0","id":"a-1","method":"item/commandExecution/requestApproval",
                "params":{"command":["git","push"]}})
            .to_string(),
        );
        inner.on_message(
            &json!({"jsonrpc":"2.0","id":7,"method":"applyPatchApproval","params":{}}).to_string(),
        );
        let replies: Vec<Value> = sent
            .lock_or_recover()
            .iter()
            .map(|m| serde_json::from_str(m).unwrap())
            .collect();
        assert_eq!(
            replies,
            vec![
                json!({"jsonrpc":"2.0","id":"a-1","result":{"decision":"decline"}}),
                json!({"jsonrpc":"2.0","id":7,
                    "result":{"decision":{"denied":{"rejection":LEGACY_REJECTION}}}}),
            ]
        );
    }

    /// The trimmed app-server schema fragment for each approval method's `decision`
    /// (codex-cli 0.172.0, HS2-NM6WXF).
    fn approval_decision_schema() -> Value {
        serde_json::from_str(include_str!(
            "../tests/fixtures/codex-0.172.0-approval-decisions.json"
        ))
        .unwrap()
    }

    /// Does `value` match one `oneOf` variant: a string enum member, or an object whose
    /// single key names an object variant and carries its required string fields?
    fn schema_accepts(variants: &[Value], value: &Value) -> bool {
        variants.iter().any(|v| match value {
            Value::String(s) => v["enum"]
                .as_array()
                .is_some_and(|e| e.iter().any(|m| m == s)),
            Value::Object(o) if o.len() == 1 => {
                let (key, body) = o.iter().next().unwrap();
                let Some(spec) = v["properties"].get(key) else {
                    return false;
                };
                v["required"].as_array().is_some_and(|r| r == &[json!(key)])
                    && spec["required"].as_array().is_some_and(|req| {
                        req.iter().all(|f| {
                            f.as_str()
                                .and_then(|f| body.get(f))
                                .is_some_and(Value::is_string)
                        })
                    })
            }
            _ => false,
        })
    }

    /// The variant a schema value matched, by its description, for semantic checks.
    fn schema_description<'a>(variants: &'a [Value], value: &Value) -> &'a str {
        variants
            .iter()
            .find(|v| schema_accepts(std::slice::from_ref(*v), value))
            .and_then(|v| v["description"].as_str())
            .unwrap_or_default()
    }

    #[test]
    fn hs2_nm6wxf_every_approval_reply_is_a_member_of_the_codex_schema() {
        // Every approval method's allow and deny replies are members of the installed
        // Codex app-server schema's decision `oneOf`. The deny keeps the turn going
        // ("continue"), never the interrupting `cancel`/`abort`, and allow-for-session is
        // never sent: Hot Sheet keeps remembered grants as its own rules (HS2-NM6WXF).
        let schema = approval_decision_schema();
        let methods = schema["methods"].as_object().unwrap();
        assert_eq!(
            methods.keys().map(String::as_str).collect::<Vec<_>>(),
            vec![
                "applyPatchApproval",
                "execCommandApproval",
                "item/commandExecution/requestApproval",
                "item/fileChange/requestApproval",
            ],
            "the fixture covers every approval method Hot Sheet answers"
        );
        for (method, session) in [
            ("execCommandApproval", "approved_for_session"),
            ("applyPatchApproval", "approved_for_session"),
            ("item/commandExecution/requestApproval", "acceptForSession"),
            ("item/fileChange/requestApproval", "acceptForSession"),
        ] {
            let variants = methods[method]["oneOf"].as_array().unwrap();
            let allow = approval_decision(method, Decision::Allow).unwrap();
            let deny = approval_decision(method, Decision::Deny).unwrap();
            assert!(schema_accepts(variants, &allow), "{method} allow {allow}");
            assert!(schema_accepts(variants, &deny), "{method} deny {deny}");
            assert!(
                schema_description(variants, &allow).contains("approved"),
                "{method}: allow must be an approval"
            );
            let deny_meaning = schema_description(variants, &deny);
            assert!(
                deny_meaning.contains("denied") && deny_meaning.contains("continue"),
                "{method}: deny must refuse and continue, got {deny_meaning:?}"
            );
            // The session value exists in the schema, and Hot Sheet never answers it.
            assert!(
                schema_accepts(variants, &json!(session)),
                "{method} {session}"
            );
            assert_ne!(allow, json!(session), "{method}");
            assert_ne!(deny, json!(session), "{method}");
            // The superseded tokens are not schema members (the HS2-NM6WXF defect).
            for stale in ["reject", "denied"] {
                assert!(!schema_accepts(variants, &json!(stale)), "{method} {stale}");
            }
        }
        assert_eq!(approval_decision("somethingElse", Decision::Deny), None);
    }

    #[test]
    fn an_allow_rule_approves_and_a_deny_rule_denies() {
        let p = policy(
            vec![
                Rule {
                    project: String::new(),
                    tool: "execCommandApproval".into(),
                    action: "git status".into(),
                    exact_action: None,
                    pattern: None,
                    description: None,
                    decision: Decision::Allow,
                    persist: true,
                    connection: None,
                    tool_wide: false,
                },
                Rule {
                    project: String::new(),
                    tool: "execCommandApproval".into(),
                    action: "rm -rf /".into(),
                    exact_action: None,
                    pattern: None,
                    description: None,
                    decision: Decision::Deny,
                    persist: true,
                    connection: None,
                    tool_wide: false,
                },
            ],
            Decision::Deny,
        );
        // A matching allow-rule → approved.
        let ok = decide_approval(
            Some(&p),
            "execCommandApproval",
            &json!({"command": ["git", "status"]}),
        );
        assert_eq!(ok["decision"], "approved");
        // A matching deny-rule → denied (mapped token).
        let no = decide_approval(
            Some(&p),
            "execCommandApproval",
            &json!({"command": ["rm", "-rf", "/"]}),
        );
        assert_eq!(no["decision"]["denied"]["rejection"], LEGACY_REJECTION);
        // Unmatched → the policy default (Deny here), and the pending request is cleared.
        let def = decide_approval(
            Some(&p),
            "execCommandApproval",
            &json!({"command": ["curl", "x"]}),
        );
        assert_eq!(def["decision"]["denied"]["rejection"], LEGACY_REJECTION);
        assert!(
            p.bridge.pending().is_empty(),
            "no leaked pending requests after the timeout fallback"
        );
    }

    #[test]
    fn a_pending_approval_blocks_until_a_human_resolves_it() {
        use std::sync::Arc;
        // No rule → the approval must block for a human. A generous timeout; the "human"
        // (another thread) approves it, and the reader-thread decision reflects that.
        let p = Arc::new(policy_with_timeout(std::time::Duration::from_secs(5)));
        let bridge = p.bridge.clone();
        let pt = p.clone();
        let waiter = std::thread::spawn(move || {
            decide_approval(
                Some(&pt),
                "execCommandApproval",
                &json!({"command": ["git", "push"]}),
            )
        });
        // Wait for it to enqueue, then approve as the human would over the route-back.
        let id = loop {
            if let Some(r) = bridge.pending().into_iter().next() {
                break r.id;
            }
            std::thread::yield_now();
        };
        bridge
            .resolve(id, Decision::Allow, crate::permission::Scope::Once)
            .unwrap();
        assert_eq!(
            waiter.join().unwrap()["decision"],
            "approved",
            "the blocked approval got the human's answer"
        );
    }

    #[test]
    fn closing_rpc_connection_withdraws_its_unanswered_approval() {
        let policy = policy_with_timeout(Duration::from_secs(10));
        let bridge = policy.bridge.clone();
        let inner = Arc::new(Inner {
            writer: Mutex::new(Box::new(NullWriter)),
            request_timeout: REQUEST_TIMEOUT,
            next_id: AtomicI64::new(1),
            pending: Mutex::new(HashMap::new()),
            allowance_observations: Default::default(),
            notes: Mutex::new(Vec::new()),
            cvar: Condvar::new(),
            closed: AtomicBool::new(false),
            fail_pending_on_close: false,
            permission: Mutex::new(Some(policy)),
            active_approval: AtomicU64::new(0),
        });
        let reader = inner.clone();
        let waiter = std::thread::spawn(move || {
            reader.on_message(
                &json!({"jsonrpc":"2.0","id":1,"method":"execCommandApproval","params":{"command":["git","push"]}}).to_string(),
            );
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while bridge.pending().is_empty() && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(bridge.pending().len(), 1);
        inner.close();
        waiter.join().unwrap();
        assert!(bridge.pending().is_empty());
        inner.on_message(&json!({"jsonrpc":"2.0","id":2,"method":"execCommandApproval","params":{"command":["git","push"]}}).to_string());
        assert!(
            bridge.pending().is_empty(),
            "closed RPC messages must not create approvals"
        );
    }

    fn policy_with_timeout(timeout: std::time::Duration) -> PermissionPolicy {
        PermissionPolicy {
            bridge: Arc::new(SharedPermissionBridge::default()),
            project: String::new(),
            connection: "codex".into(),
            default: Decision::Deny,
            timeout,
        }
    }
}

#[cfg(test)]
mod usage_tests {
    use super::*;

    #[test]
    fn turn_usage_reads_tokens_and_model_leniently() {
        // Canonical field names.
        let u = turn_usage(&json!({
            "model": "gpt-5-codex",
            "usage": { "input_tokens": 1200, "output_tokens": 340 }
        }))
        .expect("usage present");
        assert_eq!(u.model.as_deref(), Some("gpt-5-codex"));
        assert_eq!(u.tokens_in, 1200);
        assert_eq!(u.tokens_out, 340);

        // Alias field names (prompt/completion) + missing model.
        let u = turn_usage(&json!({
            "usage": { "prompt_tokens": 50, "completion_tokens": 10 }
        }))
        .unwrap();
        assert_eq!(u.model, None);
        assert_eq!((u.tokens_in, u.tokens_out), (50, 10));
    }

    #[test]
    fn turn_usage_is_none_without_usage_or_input_tokens() {
        assert!(
            turn_usage(&json!({ "model": "x" })).is_none(),
            "no usage block"
        );
        assert!(
            turn_usage(&json!({ "usage": { "output_tokens": 5 } })).is_none(),
            "no input token count → nothing to attribute"
        );
    }

    #[test]
    fn turn_usage_folds_in_cached_tokens_and_reads_cost() {
        // Cached-prompt tokens are summed into the input total (HS2-CQ6B96).
        let u = turn_usage(&json!({
            "model": "gpt-5-codex",
            "usage": {
                "input_tokens": 1000,
                "cached_input_tokens": 250,
                "output_tokens": 40,
                "cost_usd": 0.012
            }
        }))
        .unwrap();
        assert_eq!(u.tokens_in, 1250, "base 1000 + 250 cached");
        assert_eq!(
            u.cache_read_in, 250,
            "HS2-ZBP3G1: the cached subset is kept"
        );
        assert_eq!(u.tokens_out, 40);
        assert_eq!(u.cost_usd, Some(0.012));

        // No cached field + no cost → base input, cost None.
        let u = turn_usage(&json!({ "usage": { "input_tokens": 7 } })).unwrap();
        assert_eq!(u.tokens_in, 7);
        assert_eq!(u.cost_usd, None);
    }

    #[test]
    fn token_usage_notification_uses_last_without_double_counting_cache() {
        let notification = json!({
            "method": "thread/tokenUsage/updated",
            "params": {
                "threadId": "thread-1",
                "turnId": "turn-1",
                "tokenUsage": {
                    "last": {
                        "inputTokens": 14752,
                        "cachedInputTokens": 11008,
                        "outputTokens": 5,
                        "totalTokens": 14757
                    },
                    "total": { "inputTokens": 99999, "outputTokens": 99999 }
                }
            }
        });
        let u = token_usage_updated(&notification, "thread-1", Some("turn-1")).unwrap();
        assert_eq!(u.tokens_in, 14752, "cached input is already included");
        assert_eq!(
            u.cache_read_in, 11008,
            "HS2-ZBP3G1: the cached subset is kept"
        );
        assert_eq!(u.tokens_out, 5);
        assert_eq!(u.model, None);
        assert_eq!(u.cost_usd, None);

        assert!(token_usage_updated(&notification, "other-thread", Some("turn-1")).is_none());
        assert!(token_usage_updated(&notification, "thread-1", Some("other-turn")).is_none());
    }

    #[test]
    fn hs2_6zbz9v_reads_the_conversation_context_and_keeps_absent_counters_absent() {
        let notification = |token_usage: serde_json::Value| {
            json!({
                "method": "thread/tokenUsage/updated",
                "params": { "threadId": "thread-1", "turnId": "turn-1", "tokenUsage": token_usage }
            })
        };
        let full = notification(json!({
            "last": { "inputTokens": 900, "outputTokens": 100, "totalTokens": 1000 },
            "total": { "inputTokens": 5000, "outputTokens": 700, "totalTokens": 5700 },
            "modelContextWindow": 272000
        }));
        let context = token_usage_updated(&full, "thread-1", Some("turn-1"))
            .unwrap()
            .context
            .unwrap();
        assert_eq!(
            context,
            crate::drive::ConversationContext {
                used_tokens: Some(1000),
                context_window_tokens: Some(272000),
                total_input_tokens: Some(5000),
                total_output_tokens: Some(700),
            }
        );
        // No window reported: the ceiling stays absent, and nothing turns it into zero.
        let unbounded = notification(json!({
            "last": { "inputTokens": 900, "outputTokens": 100, "totalTokens": 1000 },
            "modelContextWindow": null
        }));
        let context = notification_usage(&unbounded).unwrap().context.unwrap();
        assert_eq!(context.used_tokens, Some(1000));
        assert_eq!(context.context_window_tokens, None);
        assert_eq!(context.total_input_tokens, None);
        // A reading with no context counters at all carries no context.
        let bare = notification(json!({ "last": { "inputTokens": 3, "outputTokens": 1 } }));
        assert_eq!(notification_usage(&bare).unwrap().context, None);
    }
}

#[cfg(test)]
mod daemon_tests {
    use super::daemon_failure_detail;

    #[test]
    fn failure_detail_prefers_stderr_and_falls_back_to_stdout() {
        assert_eq!(
            daemon_failure_detail(b"status payload\n", b"control socket path is too long\n")
                .as_deref(),
            Some("control socket path is too long")
        );
        assert_eq!(
            daemon_failure_detail(b"status payload\n", b" ").as_deref(),
            Some("status payload")
        );
        assert_eq!(daemon_failure_detail(b"", b""), None);
    }
}

#[cfg(test)]
mod failure_tests {
    use super::*;
    use crate::drive::{DoneReason, TurnEvent};

    struct NullWriter;
    impl RpcWriter for NullWriter {
        fn send(&mut self, _: &str) -> std::io::Result<()> {
            Ok(())
        }
    }
    fn turn() -> CodexTurn {
        CodexTurn {
            inner: Arc::new(Inner {
                writer: Mutex::new(Box::new(NullWriter)),
                request_timeout: REQUEST_TIMEOUT,
                next_id: AtomicI64::new(1),
                pending: Mutex::default(),
                allowance_observations: Default::default(),
                notes: Mutex::default(),
                cvar: Condvar::new(),
                closed: AtomicBool::new(false),
                fail_pending_on_close: false,
                permission: Mutex::new(None),
                active_approval: AtomicU64::new(0),
            }),
            thread_id: "thread-1".into(),
            turn_id: Some("turn-1".into()),
            cursor: 0,
            done: None,
            usage: None,
            pending: std::collections::VecDeque::new(),
            streamed_agent_items: std::collections::HashSet::new(),
            done_emitted: false,
            last_error: None,
            limit: turn_limit::CodexTurnLimit::default(),
        }
    }
    fn error(thread: &str, turn: &str, retry: bool, message: &str) -> Value {
        json!({"method":"error","params":{"threadId":thread,"turnId":turn,"willRetry":retry,"error":{"message":message}}})
    }
    fn completed(status: &str, message: Option<&str>) -> Value {
        json!({"method":"turn/completed","params":{"threadId":"thread-1","turn":{"id":"turn-1","status":status,"error":{"message":message}}}})
    }
    /// HS2-1V5KRJ: one schema-derived fixture turn, queued on a fresh turn's notification log.
    fn fixture_turn(name: &str) -> CodexTurn {
        let fixture: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/codex-0.177.0-turn-limit-schema.json"
        ))
        .unwrap();
        let turn = turn();
        turn.inner
            .notes
            .lock_or_recover()
            .extend(fixture["turns"][name].as_array().unwrap().iter().cloned());
        turn
    }
    fn limited(
        error_type: &str,
        kind: hotsheet_ticketing::sync_ai::ProviderLimitKind,
        refused: bool,
    ) -> DoneReason {
        DoneReason::Failed {
            exit_code: 1,
            message: Some("Synthetic limit message.".into()),
            error_type: Some(error_type.into()),
            provider_limit: Some(hotsheet_ticketing::sync_ai::ProviderLimit {
                kind,
                resets_at_ms: None,
                refused_before_execution: refused,
            }),
        }
    }
    #[test]
    fn hs2_1v5krj_a_refused_limit_reaches_the_done_event_and_wait() {
        use hotsheet_ticketing::sync_ai::ProviderLimitKind;
        let mut streamed = fixture_turn("refused_usage_limit");
        // The prompt's own completed item is narrated first; it is not work.
        assert!(matches!(
            streamed.next_event(),
            Some(TurnEvent::NativeActivity { .. })
        ));
        assert_eq!(
            streamed.next_event(),
            Some(TurnEvent::Done(limited(
                "usage_limit_exceeded",
                ProviderLimitKind::UsageLimit,
                true
            )))
        );
        assert_eq!(streamed.next_event(), None);
        let mut waited = fixture_turn("refused_rate_limit");
        assert_eq!(
            waited.wait().done_reason(),
            limited("rate_limit_exceeded", ProviderLimitKind::RateLimit, true)
        );
    }
    #[test]
    fn hs2_1v5krj_a_limit_after_streamed_output_is_not_a_refusal() {
        use hotsheet_ticketing::sync_ai::ProviderLimitKind;
        let mut turn = fixture_turn("limited_after_agent_delta");
        assert_eq!(
            turn.next_event(),
            Some(TurnEvent::Output("Synthetic partial answer.".into()))
        );
        assert_eq!(
            turn.next_event(),
            Some(TurnEvent::Done(limited(
                "usage_limit_exceeded",
                ProviderLimitKind::UsageLimit,
                false
            )))
        );
        // Any other typed failure keeps the plain failure.
        let mut other = fixture_turn("other_failure");
        assert_eq!(
            other.next_event(),
            Some(TurnEvent::Done(DoneReason::failed(
                1,
                "Synthetic limit message."
            )))
        );
    }
    #[test]
    fn retryable_error_keeps_running_and_success_clears_diagnostic() {
        let mut turn = turn();
        turn.inner.notes.lock_or_recover().push(error(
            "thread-1",
            "turn-1",
            true,
            "Model at capacity",
        ));
        assert!(turn.is_running());
        assert!(turn.pending.is_empty());
        assert_eq!(turn.last_error.as_deref(), Some("Model at capacity"));
        turn.inner
            .notes
            .lock_or_recover()
            .push(completed("completed", None));
        assert_eq!(
            turn.next_event(),
            Some(TurnEvent::Done(DoneReason::Completed))
        );
        assert_eq!(turn.last_error, None);
        assert_eq!(turn.next_event(), None);
    }
    #[test]
    fn error_is_scoped_terminal_message_wins_and_done_is_emitted_once() {
        let mut turn = turn();
        turn.inner.notes.lock_or_recover().extend([
            error("elsewhere", "turn-1", false, "Wrong thread"),
            error("thread-1", "older-turn", false, "Wrong turn"),
            error("thread-1", "turn-1", true, "Retry in progress"),
            error("thread-1", "turn-1", false, "Capacity exhausted"),
        ]);
        assert!(turn.is_running()); // Even non-retrying diagnostics await terminal completion.
        turn.inner
            .notes
            .lock_or_recover()
            .push(completed("failed", Some("Final provider message")));
        assert_eq!(
            turn.next_event(),
            Some(TurnEvent::Done(DoneReason::failed(
                1,
                "Final provider message"
            )))
        );
        assert_eq!(turn.next_event(), None);
    }
    #[test]
    fn missing_or_blank_terminal_error_uses_scoped_diagnostic_or_fallback() {
        for message in [None, Some("  ")] {
            let mut turn = turn();
            turn.inner.notes.lock_or_recover().extend([
                error("thread-1", "turn-1", false, " Provider diagnostic "),
                completed("failed", message),
            ]);
            assert_eq!(
                turn.next_event(),
                Some(TurnEvent::Done(DoneReason::failed(
                    1,
                    "Provider diagnostic"
                )))
            );
        }
        let mut turn = turn();
        turn.inner.notes.lock_or_recover().extend([
            error("elsewhere", "turn-1", false, "Wrong thread"),
            error("thread-1", "turn-1", false, " "),
            completed("failed", None),
        ]);
        assert_eq!(
            turn.next_event(),
            Some(TurnEvent::Done(DoneReason::failed(1, "turn failed")))
        );
    }
    #[test]
    fn connection_loss_finishes_once_with_last_diagnostic_and_interrupt_is_not_failure() {
        let mut failed = turn();
        failed.inner.notes.lock_or_recover().push(error(
            "thread-1",
            "turn-1",
            true,
            "Rate limited",
        ));
        failed.inner.closed.store(true, Ordering::SeqCst);
        assert_eq!(
            failed.next_event(),
            Some(TurnEvent::Done(DoneReason::failed(1, "Rate limited")))
        );
        assert_eq!(failed.next_event(), None);
        let mut stopped = turn();
        stopped
            .inner
            .notes
            .lock_or_recover()
            .push(completed("interrupted", None));
        assert_eq!(
            stopped.next_event(),
            Some(TurnEvent::Done(DoneReason::Interrupted))
        );
        assert_eq!(stopped.next_event(), None);
    }
}
