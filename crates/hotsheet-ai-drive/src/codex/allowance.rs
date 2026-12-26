//! Read-only Codex App Server allowance requests and rolling updates (HS2-81BSTR).

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hotsheet_sync::LockExt;
use hotsheet_ticketing::provider_usage::account_activity::AccountTokenActivity;
use hotsheet_ticketing::provider_usage::{SubscriptionAllowance, UsageAvailability};
use serde_json::{Value, json};

use super::{
    CodexAppServer, Inner, RpcReply, RpcTransport, StdioTransport, UdsWsTransport,
    codex_control_socket_path,
};
use hotsheet_aitools::provider_usage::{
    CodexAllowanceAuth, CodexAllowanceUpdate, codex_allowance_auth, codex_allowance_read,
    codex_allowance_update,
};

mod activity;

const MAX_QUEUED_UPDATES: usize = 64;
const REQUEST_LIMIT: Duration = Duration::from_secs(3);
const PROBE_LIMIT: Duration = Duration::from_secs(13);

#[derive(Debug, Clone, PartialEq)]
pub struct CodexAllowanceReading {
    pub availability: UsageAvailability,
    pub allowance: SubscriptionAllowance,
    /// Whether this connection positively observed ChatGPT authentication on this scope.
    pub chatgpt_authenticated: bool,
    /// Ignore previously queued observations at or before this RPC reader position.
    pub sequence: u64,
}

impl CodexAllowanceReading {
    fn from_rate_limits_reply(reply: RpcReply) -> Self {
        // The reader also timestamps sparse notifications. A delayed caller must
        // not make the earlier reply appear fresher than those notifications.
        let allowance = codex_allowance_read(&reply.body, reply.allowance_observed_at_ms);
        Self {
            availability: if allowance.is_empty() {
                UsageAvailability::Unavailable
            } else {
                UsageAvailability::Available
            },
            allowance,
            chatgpt_authenticated: true,
            sequence: reply.allowance_sequence,
        }
    }

    fn empty(availability: UsageAvailability, sequence: u64) -> Self {
        Self {
            availability,
            allowance: SubscriptionAllowance::default(),
            chatgpt_authenticated: false,
            sequence,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodexAccountReadings {
    pub subscription: CodexAllowanceReading,
    pub activity: AccountTokenActivity,
}

impl CodexAccountReadings {
    fn unavailable(sequence: u64) -> Self {
        Self {
            subscription: CodexAllowanceReading::empty(UsageAvailability::Unavailable, sequence),
            activity: AccountTokenActivity::empty(UsageAvailability::Unavailable),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodexAllowanceEvent {
    pub sequence: u64,
    pub kind: CodexAllowanceEventKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CodexAllowanceEventKind {
    Updated(CodexAllowanceUpdate),
    /// Invalidate the current scope before reading again. The notification's auth
    /// metadata is deliberately discarded.
    AccountChanged,
}

pub struct CodexAllowanceUpdates {
    pub events: Receiver<CodexAllowanceEvent>,
    lost: Arc<AtomicBool>,
}

impl CodexAllowanceUpdates {
    /// If the observer fell behind, discard queued partial updates until after the next
    /// authoritative read. The RPC reader never waits for the telemetry consumer.
    pub fn take_loss(&self) -> bool {
        self.lost.swap(false, Ordering::AcqRel)
    }
}

struct Observer {
    sender: SyncSender<CodexAllowanceEvent>,
    lost: Arc<AtomicBool>,
}

#[derive(Default)]
pub(super) struct ObserverState {
    /// Reader-order positions across allowance notifications and replies.
    sequence: AtomicU64,
    last_account_change: AtomicU64,
    observer: Mutex<Option<Observer>>,
}

impl CodexAppServer {
    /// Attach to the existing app-server for a configured profile without starting it.
    pub fn connect_existing_allowance(profile: &Path) -> Option<Self> {
        if !hotsheet_aitools::model_catalog::ai_tool_probes_enabled() {
            return None;
        }
        let transport =
            UdsWsTransport::connect_before(&codex_control_socket_path(profile), REQUEST_LIMIT)
                .ok()?;
        Self::connect_probe(transport, REQUEST_LIMIT).ok()
    }

    /// Initialize a provided transport and require its reported native home to match the
    /// canonical registered directory. No account request can precede this proof.
    pub fn connect_verified_profile(
        transport: Box<dyn RpcTransport>,
        profile: &Path,
    ) -> Result<Self, super::AppServerError> {
        Self::connect_with(transport, REQUEST_LIMIT, true, Some(profile))
    }

    /// HS2-62M866: a named native profile must prove its home during initialization,
    /// before the first account request. The caller also fences the registry generation.
    pub fn connect_verified_allowance(profile: &Path) -> Option<Self> {
        if !hotsheet_aitools::model_catalog::ai_tool_probes_enabled() {
            return None;
        }
        let transport =
            UdsWsTransport::connect_before(&codex_control_socket_path(profile), REQUEST_LIMIT)
                .ok()?;
        Self::connect_verified_profile(transport, profile).ok()
    }

    /// Read a named, explicitly bound native profile without starting a model turn or daemon.
    pub fn probe_verified_account_readings(
        program: &str,
        identity_policy: Option<&str>,
        profile: &Path,
    ) -> Option<CodexAccountReadings> {
        if !hotsheet_aitools::model_catalog::ai_tool_probes_enabled() {
            return None;
        }
        let program =
            hotsheet_aitools::model_catalog::trusted_program(program, identity_policy).ok()?;
        let workspace = hotsheet_aitools::probe::probe_workspace().ok()?;
        let env = [("CODEX_HOME".into(), profile.to_str()?.to_owned())];
        let (transport, _guard) =
            StdioTransport::spawn_probe(program.to_str()?, workspace.path(), &env, PROBE_LIMIT)
                .ok()?;
        let app = Self::connect_verified_profile(transport, profile).ok()?;
        Some(app.read_account_readings())
    }

    /// An idle read from the configured default profile using the standard bounded probe
    /// process. The caller owns authentication and never receives raw provider output.
    pub fn probe_account_readings(
        program: &str,
        identity_policy: Option<&str>,
    ) -> Option<CodexAccountReadings> {
        if !hotsheet_aitools::model_catalog::ai_tool_probes_enabled() {
            return None;
        }
        let program =
            hotsheet_aitools::model_catalog::trusted_program(program, identity_policy).ok()?;
        let workspace = hotsheet_aitools::probe::probe_workspace().ok()?;
        let (transport, _guard) =
            StdioTransport::spawn_probe(program.to_str()?, workspace.path(), &[], PROBE_LIMIT)
                .ok()?;
        let app = Self::connect_probe(transport, REQUEST_LIMIT).ok()?;
        Some(app.read_account_readings())
    }

    /// Subscribe before the initial allowance read so an update arriving between its reply
    /// and subscription cannot be lost. A replacement or a closed connection disconnects
    /// the prior receiver. No background request or model turn is started.
    pub fn subscribe_allowance_updates(&self) -> CodexAllowanceUpdates {
        let (sender, events) = sync_channel(MAX_QUEUED_UPDATES);
        let lost = Arc::new(AtomicBool::new(false));
        let mut observer = self.inner.allowance_observations.observer.lock_or_recover();
        if !self.inner.closed.load(Ordering::Acquire) {
            *observer = Some(Observer {
                sender,
                lost: lost.clone(),
            });
        }
        CodexAllowanceUpdates { events, lost }
    }

    /// Read the current authentication discriminator and ChatGPT subscription allowance.
    /// Neither the raw account result nor provider error text enters the returned value.
    pub fn read_subscription_allowance(&self) -> CodexAllowanceReading {
        let observations = &self.inner.allowance_observations;
        let initial = observations.last_account_change.load(Ordering::Acquire);
        let Ok(auth) = self
            .inner
            .request_reply("account/read", json!({ "refreshToken": false }))
        else {
            return CodexAllowanceReading::empty(UsageAvailability::Unavailable, initial);
        };
        self.read_subscription_for(&auth)
    }

    /// Refresh two independent measurements without mixing authentication generations.
    pub fn read_account_readings(&self) -> CodexAccountReadings {
        let observations = &self.inner.allowance_observations;
        let initial = observations.last_account_change.load(Ordering::Acquire);
        let Ok(auth) = self
            .inner
            .request_reply("account/read", json!({ "refreshToken": false }))
        else {
            return CodexAccountReadings::unavailable(initial);
        };
        let subscription = self.read_subscription_for(&auth);
        let activity = self.read_account_token_activity(&auth);
        if observations.last_account_change.load(Ordering::Acquire) > auth.allowance_sequence {
            return CodexAccountReadings::unavailable(auth.allowance_sequence);
        }
        CodexAccountReadings {
            subscription,
            activity,
        }
    }

    fn read_subscription_for(&self, auth: &RpcReply) -> CodexAllowanceReading {
        let observations = &self.inner.allowance_observations;
        match codex_allowance_auth(&auth.body) {
            Some(CodexAllowanceAuth::ChatGpt) => {}
            Some(CodexAllowanceAuth::Unsupported) => {
                return CodexAllowanceReading::empty(
                    UsageAvailability::Unsupported,
                    auth.allowance_sequence,
                );
            }
            _ => {
                return CodexAllowanceReading::empty(
                    UsageAvailability::Unavailable,
                    auth.allowance_sequence,
                );
            }
        }
        let Ok(reply) = self
            .inner
            .request_reply("account/rateLimits/read", Value::Null)
        else {
            return CodexAllowanceReading::empty(
                UsageAvailability::Unavailable,
                auth.allowance_sequence,
            );
        };
        // If the account changed after this auth read, a subsequent full read must establish
        // the new scope. Do not label an in-flight old reading with the new account.
        if observations.last_account_change.load(Ordering::Acquire) > auth.allowance_sequence {
            return CodexAllowanceReading::empty(
                UsageAvailability::Unavailable,
                auth.allowance_sequence,
            );
        }
        CodexAllowanceReading::from_rate_limits_reply(reply)
    }
}

impl Inner {
    pub(super) fn next_allowance_sequence(&self) -> u64 {
        self.allowance_observations
            .sequence
            .fetch_add(1, Ordering::Relaxed)
            + 1
    }

    pub(super) fn disconnect_allowance_observer(&self) {
        self.allowance_observations
            .observer
            .lock_or_recover()
            .take();
    }

    /// Account notifications never enter the general turn log, including on connections
    /// without an observer. Only the always-sanitized event leaves the RPC reader.
    pub(super) fn observe_allowance_message(&self, message: &Value) -> bool {
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !matches!(method, "account/updated" | "account/rateLimits/updated") {
            return false;
        }
        let sequence = self.next_allowance_sequence();
        let mut observer = self.allowance_observations.observer.lock_or_recover();
        let kind = if method == "account/updated" {
            self.allowance_observations
                .last_account_change
                .store(sequence, Ordering::Release);
            CodexAllowanceEventKind::AccountChanged
        } else if observer.is_some()
            && let Some(update) = codex_allowance_update(message, now_ms())
        {
            CodexAllowanceEventKind::Updated(update)
        } else {
            return true;
        };
        if let Some(active) = observer.as_ref() {
            match active
                .sender
                .try_send(CodexAllowanceEvent { sequence, kind })
            {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => active.lost.store(true, Ordering::Release),
                Err(TrySendError::Disconnected(_)) => {
                    observer.take();
                }
            }
        }
        true
    }
}

pub(super) fn now_ms() -> u64 {
    u64::try_from(time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::codex::scripted::{AllowanceMode, ScriptedDaemon};
    use hotsheet_aitools::provider_usage::merge_codex_allowance_update;

    #[test]
    fn hs2_zdx4wa_rate_limits_reply_keeps_its_reader_observation_time() {
        let mut read = CodexAllowanceReading::from_rate_limits_reply(RpcReply {
            body: json!({
                "rateLimits": {"limitId": "codex", "primary": {"usedPercent": 10}}
            }),
            allowance_sequence: 2,
            allowance_observed_at_ms: 1_000,
        });
        let update = |used_percent, observed_at_ms| {
            codex_allowance_update(
                &json!({"method": "account/rateLimits/updated", "params": {"rateLimits": {
                    "limitId": "codex", "primary": {"usedPercent": used_percent}
                }}}),
                observed_at_ms,
            )
            .unwrap()
        };

        assert_eq!(read.sequence, 2);
        assert_eq!(
            read.allowance.buckets["codex"].windows["primary"].observed_at_ms,
            1_000
        );
        assert!(merge_codex_allowance_update(
            &mut read.allowance,
            update(25, 1_001)
        ));
        assert!(!merge_codex_allowance_update(
            &mut read.allowance,
            update(25, 1_001)
        ));
        assert!(!merge_codex_allowance_update(
            &mut read.allowance,
            update(5, 999)
        ));
        assert_eq!(
            read.allowance.buckets["codex"].windows["primary"].percent_remaining,
            Some(75.0)
        );
    }

    #[test]
    fn hs2_62m866_named_profile_requires_positive_initialize_home_proof() {
        let directory = tempfile::tempdir().unwrap();
        let profile = hotsheet_sync::paths::canonicalize(directory.path()).unwrap();
        let other = tempfile::tempdir().unwrap();
        for unproved in [
            None,
            Some("relative".into()),
            Some(other.path().to_str().unwrap().into()),
        ] {
            let (daemon, requests) = ScriptedDaemon::recording_home(unproved);
            assert!(CodexAppServer::connect_verified_profile(daemon, &profile).is_err());
            let methods: Vec<_> = requests
                .lock_or_recover()
                .iter()
                .map(|request| request["method"].as_str().unwrap().to_owned())
                .collect();
            assert_eq!(methods, ["initialize"]);
        }
        let (daemon, requests) =
            ScriptedDaemon::recording_home(Some(profile.to_str().unwrap().into()));
        let app = CodexAppServer::connect_verified_profile(daemon, &profile).unwrap();
        let reading = app.read_subscription_allowance();
        assert_eq!(reading.availability, UsageAvailability::Available);
        let requests = requests.lock_or_recover();
        assert_eq!(requests[2]["method"], "account/read");
        assert_eq!(requests[2]["params"]["refreshToken"], false);
    }

    #[test]
    fn hs2_81bstr_app_server_reads_and_updates_without_starting_a_turn() {
        let (daemon, sent) = ScriptedDaemon::recording_allowance(AllowanceMode::ChatGpt);
        let app = CodexAppServer::connect(daemon).unwrap();
        let updates = app.subscribe_allowance_updates();
        let mut read = app.read_subscription_allowance();
        assert_eq!(read.availability, UsageAvailability::Available);
        assert_eq!(
            read.allowance.buckets["codex"].windows["primary"].percent_remaining,
            Some(90.0)
        );
        let prior = updates.events.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(prior.sequence < read.sequence);
        let event = updates.events.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(event.sequence > read.sequence);
        let CodexAllowanceEventKind::Updated(update) = event.kind else {
            panic!("expected a sanitized update")
        };
        assert!(merge_codex_allowance_update(&mut read.allowance, update));
        assert_eq!(
            read.allowance.buckets["codex"].windows["primary"].percent_remaining,
            Some(75.0)
        );
        let sent = sent.lock_or_recover();
        let methods: Vec<_> = sent
            .iter()
            .filter_map(|request| request["method"].as_str())
            .collect();
        assert_eq!(
            methods,
            [
                "initialize",
                "initialized",
                "account/read",
                "account/rateLimits/read"
            ]
        );
        assert_eq!(sent[2]["params"]["refreshToken"], false);
        assert_eq!(app.inner.notes_len(), 0);
        drop(app);
        assert!(updates.events.recv_timeout(Duration::from_secs(2)).is_err());
    }

    #[test]
    fn hs2_81bstr_api_auth_does_not_request_chatgpt_allowances() {
        let (daemon, sent) = ScriptedDaemon::recording_allowance(AllowanceMode::ApiKey);
        let app = CodexAppServer::connect(daemon).unwrap();
        let read = app.read_subscription_allowance();
        assert_eq!(read.availability, UsageAvailability::Unsupported);
        assert!(read.allowance.is_empty());
        assert!(
            !sent
                .lock_or_recover()
                .iter()
                .any(|request| request["method"] == "account/rateLimits/read")
        );
    }

    #[test]
    fn hs2_81bstr_account_change_invalidates_an_in_flight_read() {
        let (daemon, _) = ScriptedDaemon::recording_allowance(AllowanceMode::SwitchDuringRead);
        let app = CodexAppServer::connect(daemon).unwrap();
        let updates = app.subscribe_allowance_updates();
        let read = app.read_subscription_allowance();
        assert_eq!(read.availability, UsageAvailability::Unavailable);
        assert!(read.allowance.is_empty());
        let _prior = updates.events.recv_timeout(Duration::from_secs(2)).unwrap();
        let event = updates.events.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(event.sequence > read.sequence);
        assert_eq!(event.kind, CodexAllowanceEventKind::AccountChanged);
    }
}
