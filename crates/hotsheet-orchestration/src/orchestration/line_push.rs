//! HS2-KB2Y51: pushing this machine's orchestration lines to the remote servers that
//! host its targets, so anyone who views such a target sees them.
//!
//! Part A (HS2-3D8D6V) answers a remote checkout's lines here, from this machine's
//! records. A pass recomputes them for every remote destination a reviewed binding
//! names and sends one replace to the target's server only when they changed, when
//! half their lifetime passed (a lease renewal of display facts, not a poll), or when
//! an earlier send failed and its bounded backoff elapsed: the re-assert after a
//! reconnect. A destination no longer bound is withdrawn with an empty push. The
//! lines carry display facts only (`display_line`), never run, session, permission or
//! decision identifiers. Nothing here writes this machine's records.

use std::collections::BTreeMap;

use hotsheet_ticketing::orchestration::{
    BindingRegistry, DEFAULT_OBSERVATION_TTL_MS, MAX_OBSERVATION_TTL_MS, ObservedLines,
    ObservedVerdict, ObservedVerdicts, TargetDestination, VerdictOutcome, destination_verdicts,
    display_line,
};
use hotsheet_ticketing::remote_servers::ReviewedRemoteIdentity;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::hosted_audit::LOCAL_REQUESTER;
use super::request::{Clock, Rng};
use super::target_lines::LinesOf;
use super::tickets::peer_refusal;
use super::*;

/// The hosted route a push replaces.
pub const LINE_OBSERVATION_LEAF: &str = "/target-line-observations";
/// The lifetime each push asks for; a pass re-asserts at half of it.
pub const LINE_PUSH_TTL_MS: u64 = DEFAULT_OBSERVATION_TTL_MS;
/// At least this long between two pushes to one destination.
pub const LINE_PUSH_MIN_GAP_MS: u64 = 2_000;
/// The first retry after a failure; it doubles up to [`LINE_PUSH_MAX_BACKOFF_MS`].
pub const LINE_PUSH_FIRST_BACKOFF_MS: u64 = 2_000;
pub const LINE_PUSH_MAX_BACKOFF_MS: u64 = 5 * 60_000;
/// At most this many remote destinations are pushed to in one pass.
pub const MAX_LINE_PUSH_DESTINATIONS: usize = 64;
/// HS2-K8AJBK: the hosted route for the typed gate-verdict projection.
pub const GATE_VERDICT_LEAF: &str = "/target-gate-verdicts";
/// HS2-K8AJBK: how long a peer that lacks [`GATE_VERDICT_LEAF`] is left alone before
/// it is asked again (it may have been upgraded).
pub const VERDICT_REPROBE_MS: u64 = 60 * 60_000;

/// HS2-K8AJBK: what one destination was last told about gate verdicts.
#[derive(Debug, Clone, Default)]
struct VerdictsPushed {
    /// The verdicts the target last acknowledged; `None` before the first success.
    sent: Option<Vec<ObservedVerdict>>,
    pushed_at_ms: u64,
    failures: u32,
    retry_at_ms: u64,
    /// The peer answered that it has no verdict route; ask again after this.
    unsupported_until_ms: Option<u64>,
}

#[derive(Debug, Clone)]
struct Pushed {
    registration_id: String,
    identity: ReviewedRemoteIdentity,
    checkout_id: String,
    /// The version the target last acknowledged.
    version: Option<String>,
    lines: usize,
    pushed_at_ms: u64,
    failures: u32,
    retry_at_ms: u64,
}

/// What one machine remembers between passes. A fresh state pushes everything once.
#[derive(Debug, Clone, Default)]
pub struct LinePushState {
    destinations: BTreeMap<(String, String), Pushed>,
    sequence: u64,
    /// HS2-K8AJBK: per destination, independent of its lines.
    verdicts: BTreeMap<(String, String), VerdictsPushed>,
}

/// What a pass did for one destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinePushOutcome {
    pub registration_id: String,
    pub checkout_id: String,
    pub lines: u32,
    /// `pushed`, `withdrawn`, `unchanged`, `waiting` (coalescing or backing off) or
    /// `failed`.
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// One pass over every remote destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinePushReport {
    pub destinations: Vec<LinePushOutcome>,
    /// When the next pass has something to do even if nothing changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_due_ms: Option<u64>,
    /// HS2-K8AJBK: the gate-verdict push to each destination; `lines` counts verdicts.
    /// `unsupported` names a peer without the verdict route.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verdicts: Vec<LinePushOutcome>,
}

fn backoff(failures: u32) -> u64 {
    LINE_PUSH_FIRST_BACKOFF_MS
        .saturating_mul(1 << failures.saturating_sub(1).min(16))
        .min(LINE_PUSH_MAX_BACKOFF_MS)
}

fn refusal_code(status: u16, code: Option<&str>) -> String {
    // HS2-JGC1PB: report pairing refusals the same way as other hosted calls.
    if matches!(status, 401 | 403) {
        return peer_refusal(status, code).code().into();
    }
    code.map(str::to_owned).unwrap_or_else(|| match status {
        404 | 405 => "peer_unsupported".into(),
        429 => "rate_limited".into(),
        _ => format!("status_{status}"),
    })
}

impl OrchestrationRuntime {
    fn send_lines(&self, pushed: &Pushed, body: &ObservedLines) -> Result<(), String> {
        let bytes = serde_json::to_vec(body).map_err(|_| "corrupt".to_owned())?;
        let reply = self
            .remotes
            .call_checkout(
                &pushed.registration_id,
                &pushed.identity,
                &pushed.checkout_id,
                self.secrets.as_ref(),
                self.transport.as_ref(),
                "PUT",
                LINE_OBSERVATION_LEAF,
                Some(&bytes),
            )
            .map_err(|failure| {
                serde_json::to_value(failure)
                    .ok()
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .unwrap_or_else(|| "observation_failed".into())
            })?;
        if (200..300).contains(&reply.status) {
            return Ok(());
        }
        // Read only the peer's code. Discard its message text.
        let parsed: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
        Err(refusal_code(
            reply.status,
            parsed.get("code").and_then(Value::as_str),
        ))
    }

    fn send_verdicts(
        &self,
        registration_id: &str,
        identity: &ReviewedRemoteIdentity,
        checkout_id: &str,
        body: &ObservedVerdicts,
    ) -> Result<(), String> {
        let bytes = serde_json::to_vec(body).map_err(|_| "corrupt".to_owned())?;
        let reply = self
            .remotes
            .call_checkout(
                registration_id,
                identity,
                checkout_id,
                self.secrets.as_ref(),
                self.transport.as_ref(),
                "PUT",
                GATE_VERDICT_LEAF,
                Some(&bytes),
            )
            .map_err(|failure| {
                serde_json::to_value(failure)
                    .ok()
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .unwrap_or_else(|| "observation_failed".into())
            })?;
        if (200..300).contains(&reply.status) {
            return Ok(());
        }
        let parsed: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
        Err(refusal_code(
            reply.status,
            parsed.get("code").and_then(Value::as_str),
        ))
    }

    /// HS2-K8AJBK: push each destination's standing gate verdicts beside its lines.
    /// A changed set is sent at once, an unchanged non-empty one renews at half its
    /// lifetime, and an unbound destination is withdrawn. A peer without the route
    /// is left alone for [`VERDICT_REPROBE_MS`]; its lines are unaffected.
    fn push_gate_verdicts(
        &self,
        state: &mut LinePushState,
        current: &BTreeMap<(String, String), ReviewedRemoteIdentity>,
        scoped: bool,
        now: u64,
        due: &mut dyn FnMut(u64),
    ) -> Vec<LinePushOutcome> {
        let mut outcomes = Vec::new();
        let mut targets: Vec<((String, String), Option<ReviewedRemoteIdentity>)> = current
            .iter()
            .map(|(key, identity)| (key.clone(), Some(identity.clone())))
            .collect();
        if !scoped {
            // Withdraw from destinations no longer bound, through the identity their
            // lines were last pushed with.
            for key in state.verdicts.keys() {
                if !current.contains_key(key) {
                    targets.push((key.clone(), None));
                }
            }
        }
        for (key, identity) in targets {
            let bound = identity.is_some();
            let Some(identity) = identity.or_else(|| {
                state
                    .destinations
                    .get(&key)
                    .map(|pushed| pushed.identity.clone())
            }) else {
                state.verdicts.remove(&key);
                continue;
            };
            let verdicts = if bound {
                destination_verdicts(&self.home, &self.checkouts, &key.0, &key.1)
            } else {
                Vec::new()
            };
            let entry = state.verdicts.entry(key.clone()).or_default();
            let count = u32::try_from(verdicts.len()).unwrap_or(u32::MAX);
            let outcome = |outcome: &str, code: Option<String>| LinePushOutcome {
                registration_id: key.0.clone(),
                checkout_id: key.1.clone(),
                lines: count,
                outcome: outcome.into(),
                code,
            };
            if let Some(until) = entry.unsupported_until_ms {
                if now < until {
                    if !bound {
                        state.verdicts.remove(&key);
                    }
                    outcomes.push(outcome("unsupported", None));
                    continue;
                }
                entry.unsupported_until_ms = None;
            }
            let changed = match &entry.sent {
                Some(sent) => *sent != verdicts,
                // Nothing to say to a destination never told anything.
                None => !verdicts.is_empty(),
            };
            let renew = !verdicts.is_empty()
                && now >= entry.pushed_at_ms.saturating_add(LINE_PUSH_TTL_MS / 2);
            if !changed && !renew && entry.failures == 0 {
                if verdicts.is_empty() {
                    if !bound {
                        state.verdicts.remove(&key);
                    }
                } else {
                    due(entry.pushed_at_ms.saturating_add(LINE_PUSH_TTL_MS / 2));
                }
                outcomes.push(outcome("unchanged", None));
                continue;
            }
            if entry.failures > 0 && now < entry.retry_at_ms {
                due(entry.retry_at_ms);
                outcomes.push(outcome("waiting", None));
                continue;
            }
            let gap = entry.pushed_at_ms.saturating_add(LINE_PUSH_MIN_GAP_MS);
            if entry.pushed_at_ms > 0 && now < gap {
                due(gap);
                outcomes.push(outcome("waiting", None));
                continue;
            }
            state.sequence = state.sequence.saturating_add(1).max(now);
            let body = ObservedVerdicts {
                sequence: state.sequence,
                ttl_ms: Some(LINE_PUSH_TTL_MS),
                verdicts: verdicts.clone(),
            };
            let entry = state.verdicts.entry(key.clone()).or_default();
            match self.send_verdicts(&key.0, &identity, &key.1, &body) {
                Ok(()) => {
                    entry.failures = 0;
                    entry.pushed_at_ms = now;
                    if !bound {
                        state.verdicts.remove(&key);
                        outcomes.push(outcome("withdrawn", None));
                        continue;
                    }
                    if verdicts.is_empty() {
                        entry.sent = Some(verdicts);
                    } else {
                        due(now.saturating_add(LINE_PUSH_TTL_MS / 2));
                        entry.sent = Some(verdicts);
                    }
                    outcomes.push(outcome("pushed", None));
                }
                Err(code) if code == "peer_unsupported" => {
                    entry.failures = 0;
                    entry.sent = None;
                    entry.unsupported_until_ms = Some(now.saturating_add(VERDICT_REPROBE_MS));
                    outcomes.push(outcome("unsupported", Some(code)));
                }
                Err(code) => {
                    entry.failures = entry.failures.saturating_add(1);
                    entry.retry_at_ms = now.saturating_add(backoff(entry.failures));
                    due(entry.retry_at_ms);
                    outcomes.push(outcome("failed", Some(code)));
                }
            }
        }
        outcomes
    }

    /// HS2-KB2Y51: one push pass. With `owner`, only the destinations that owner's
    /// bindings name (each still carries every owner's lines for it, since a push
    /// replaces this machine's whole entry).
    pub fn push_target_lines(
        &self,
        state: &mut LinePushState,
        owner: Option<&str>,
        tx: &mut Transaction<'_>,
    ) -> Result<LinePushReport, OrchestrationError> {
        if let Some(owner) = owner {
            self.owner(owner)?;
        }
        let now = tx.clock.now_ms();
        let mut current: BTreeMap<(String, String), ReviewedRemoteIdentity> = BTreeMap::new();
        for (target, destination) in BindingRegistry::new(&self.home).remote_destinations()? {
            if owner.is_some_and(|owner| owner != target.owner_checkout_id) {
                continue;
            }
            let TargetDestination::Remote {
                registration_id,
                identity,
                checkout_id,
                ..
            } = destination
            else {
                continue;
            };
            if current.len() >= MAX_LINE_PUSH_DESTINATIONS {
                break;
            }
            current
                .entry((registration_id, checkout_id))
                .or_insert(identity);
        }
        let mut report = LinePushReport {
            destinations: Vec::new(),
            next_due_ms: None,
            verdicts: Vec::new(),
        };
        let mut due = |at: u64| {
            report.next_due_ms = Some(report.next_due_ms.map_or(at, |next| next.min(at)));
        };
        let mut outcomes = Vec::new();
        for ((registration_id, checkout_id), identity) in &current {
            let (lines, ..) = self.target_lines_now(
                LinesOf::Remote {
                    registration_id,
                    checkout_id,
                },
                tx,
            )?;
            let key = (registration_id.clone(), checkout_id.clone());
            let entry = state.destinations.entry(key).or_insert_with(|| Pushed {
                registration_id: registration_id.clone(),
                identity: identity.clone(),
                checkout_id: checkout_id.clone(),
                version: None,
                lines: 0,
                pushed_at_ms: 0,
                failures: 0,
                retry_at_ms: 0,
            });
            // A reviewed identity change replaces the one remembered.
            entry.identity = identity.clone();
            let count = u32::try_from(lines.lines.len()).unwrap_or(u32::MAX);
            let outcome = |outcome: &str, code: Option<String>| LinePushOutcome {
                registration_id: registration_id.clone(),
                checkout_id: checkout_id.clone(),
                lines: count,
                outcome: outcome.into(),
                code,
            };
            let changed = entry.version.as_deref() != Some(lines.version.as_str());
            let renew = !lines.lines.is_empty()
                && now >= entry.pushed_at_ms.saturating_add(LINE_PUSH_TTL_MS / 2);
            if !changed && !renew && entry.failures == 0 {
                if !lines.lines.is_empty() {
                    due(entry.pushed_at_ms.saturating_add(LINE_PUSH_TTL_MS / 2));
                }
                outcomes.push(outcome("unchanged", None));
                continue;
            }
            if entry.failures > 0 && now < entry.retry_at_ms {
                due(entry.retry_at_ms);
                outcomes.push(outcome("waiting", None));
                continue;
            }
            let gap = entry.pushed_at_ms.saturating_add(LINE_PUSH_MIN_GAP_MS);
            if entry.pushed_at_ms > 0 && now < gap {
                due(gap);
                outcomes.push(outcome("waiting", None));
                continue;
            }
            state.sequence = state.sequence.saturating_add(1).max(now);
            let body = ObservedLines {
                owner_server_id: self.server_id.clone(),
                sequence: state.sequence,
                ttl_ms: Some(LINE_PUSH_TTL_MS),
                lines: lines.lines.iter().map(display_line).collect(),
            };
            match self.send_lines(entry, &body) {
                Ok(()) => {
                    entry.version = Some(lines.version.clone());
                    entry.lines = lines.lines.len();
                    entry.pushed_at_ms = now;
                    entry.failures = 0;
                    if !lines.lines.is_empty() {
                        due(now.saturating_add(LINE_PUSH_TTL_MS / 2));
                    }
                    outcomes.push(outcome("pushed", None));
                }
                Err(code) => {
                    entry.failures = entry.failures.saturating_add(1);
                    entry.retry_at_ms = now.saturating_add(backoff(entry.failures));
                    due(entry.retry_at_ms);
                    outcomes.push(outcome("failed", Some(code)));
                }
            }
        }
        // HS2-KB2Y51 lines are done; HS2-K8AJBK verdicts use the same destinations.
        let mut verdict_due = None::<u64>;
        let verdicts = self.push_gate_verdicts(state, &current, owner.is_some(), now, &mut |at| {
            verdict_due = Some(verdict_due.map_or(at, |next: u64| next.min(at)));
        });
        if let Some(at) = verdict_due {
            due(at);
        }
        // Destinations no longer bound (in this pass's scope) are withdrawn once;
        // one the target cannot be told about expires there on its own.
        let gone: Vec<(String, String)> = state
            .destinations
            .iter()
            .filter(|(key, pushed)| {
                !current.contains_key(*key)
                    && owner.is_none()
                    && (pushed.version.is_some() || pushed.failures > 0)
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in gone {
            let Some(entry) = state.destinations.get_mut(&key) else {
                continue;
            };
            let expired = now >= entry.pushed_at_ms.saturating_add(MAX_OBSERVATION_TTL_MS);
            let report_of = |outcome: &str, code: Option<String>| LinePushOutcome {
                registration_id: key.0.clone(),
                checkout_id: key.1.clone(),
                lines: 0,
                outcome: outcome.into(),
                code,
            };
            if entry.lines == 0 && entry.failures == 0 || expired {
                state.destinations.remove(&key);
                continue;
            }
            if entry.failures > 0 && now < entry.retry_at_ms {
                due(entry.retry_at_ms);
                outcomes.push(report_of("waiting", None));
                continue;
            }
            state.sequence = state.sequence.saturating_add(1).max(now);
            let body = ObservedLines {
                owner_server_id: self.server_id.clone(),
                sequence: state.sequence,
                ttl_ms: Some(LINE_PUSH_TTL_MS),
                lines: Vec::new(),
            };
            match self.send_lines(entry, &body) {
                Ok(()) => {
                    state.destinations.remove(&key);
                    outcomes.push(report_of("withdrawn", None));
                }
                Err(code) => {
                    entry.failures = entry.failures.saturating_add(1);
                    entry.retry_at_ms = now.saturating_add(backoff(entry.failures));
                    due(entry.retry_at_ms);
                    outcomes.push(report_of("failed", Some(code)));
                }
            }
        }
        report.destinations = outcomes;
        report.verdicts = verdicts;
        Ok(report)
    }

    /// [`Self::push_target_lines`] on the system clock, for the server's follower.
    pub fn push_target_lines_now(
        &self,
        state: &mut LinePushState,
    ) -> Result<LinePushReport, OrchestrationError> {
        let mut rng = Rng;
        self.push_target_lines(
            state,
            None,
            &mut Transaction {
                clock: &Clock,
                rng: &mut rng,
            },
        )
    }

    /// Whether any reviewed binding on this machine names a remote destination.
    pub fn has_remote_targets(&self) -> bool {
        BindingRegistry::new(&self.home)
            .remote_destinations()
            .is_ok_and(|destinations| !destinations.is_empty())
    }

    /// HS2-KB2Y51: the hosted half. Keep what another machine pushed for checkout
    /// `checkout_id` hosted here: display-only, expiring, never a plan record, never
    /// written to git or a ticket store. Lines of tickets outside the checkout's own
    /// sources are dropped.
    pub fn target_line_observations_put(
        &self,
        checkout_id: &str,
        post: ObservedLines,
        tx: &mut Transaction<'_>,
    ) -> Result<hotsheet_ticketing::orchestration::ObservationOutcome, OrchestrationError> {
        let checkout = self.owner(checkout_id)?;
        let sources: Vec<String> = checkout
            .sources
            .iter()
            .map(|source| source.connection_id.clone())
            .collect();
        hotsheet_ticketing::orchestration::LineObservations::new(&self.home).put(
            &checkout.id,
            post,
            &sources,
            tx.clock.now_ms(),
        )
    }
}

impl OrchestrationRuntime {
    /// HS2-K8AJBK: the hosted half of the gate-verdict projection. The entry is keyed
    /// by the authenticated requester, never by the body, and verdicts for tickets
    /// outside the checkout's own sources are dropped.
    pub fn target_gate_verdicts_put(
        &self,
        checkout_id: &str,
        post: ObservedVerdicts,
        tx: &mut Transaction<'_>,
    ) -> Result<VerdictOutcome, OrchestrationError> {
        let checkout = self.owner(checkout_id)?;
        let sources: Vec<String> = checkout
            .sources
            .iter()
            .map(|source| source.connection_id.clone())
            .collect();
        hotsheet_ticketing::orchestration::VerdictObservations::new(&self.home).put(
            &checkout.id,
            self.requester.as_deref().unwrap_or(LOCAL_REQUESTER),
            post,
            &sources,
            tx.clock.now_ms(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::refusal_code;

    #[test]
    fn hs2_jgc1pb_pairing_refusals_use_stable_codes() {
        for (status, code, expected) in [
            (401, Some("session_expired"), "target_peer_session_expired"),
            (401, Some("session_revoked"), "target_peer_session_revoked"),
            (401, Some("session_invalid"), "target_peer_auth_refused"),
            (403, Some("read_only"), "target_peer_read_only"),
            (403, Some("csrf_required"), "target_peer_csrf_required"),
            (403, Some("certificate_denied"), "target_peer_auth_refused"),
            (403, Some("unknown_refusal"), "target_peer_auth_refused"),
            (401, None, "target_peer_auth_refused"),
            (403, None, "target_peer_auth_refused"),
            (403, Some("target_peer_read_only"), "target_peer_read_only"),
            (404, None, "peer_unsupported"),
            (405, None, "peer_unsupported"),
            (409, Some("owner_limit"), "owner_limit"),
            (429, None, "rate_limited"),
            (503, None, "status_503"),
        ] {
            assert_eq!(refusal_code(status, code), expected, "{status} {code:?}");
        }
    }
}
