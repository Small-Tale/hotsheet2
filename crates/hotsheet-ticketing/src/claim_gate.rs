//! Exact ticket claims through a bound claim backend (HS2-WJF0D8, `docs/36` §36.14).
//!
//! A Git ticket store whose data source is bound to a `git_ref` configuration
//! (`claim_backends`) takes every claim through the remote's compare-and-swap before the
//! ticket's frontmatter changes, so two machines sharing the store never both hold one
//! ticket. The frontmatter mirrors the marker:
//!
//! - **claim** ([`gate_claim`]): acquire `refs/hotsheet/claims/<ULID>` for the new claim
//!   attempt; a live marker of another attempt refuses the claim and the local ticket is
//!   repaired to name that holder.
//! - **renew** ([`gate_renew`]): extend the attempt's own marker or reconcile a documented
//!   provisional attempt. Durable automatic-release evidence prevents stale reacquisition.
//! - **release** ([`after_write`]): a write that ended a claim deletes its marker, which
//!   covers explicit release, completion and every other terminal transition.
//! - **offline**: `fail_closed` refuses with [`StoreError::ClaimBackendUnreachable`];
//!   `provisional` writes the claim locally, records it as provisional (never reported as
//!   exclusive), and reconciles it on the next renew or sync.
//! - **lost in a merge** ([`reconcile`]): after a sync pulls, every live claim this host
//!   holds is checked against its marker; a claim another machine holds is repaired to
//!   that holder and recorded as a conflict the losing session reads
//!   ([`take_conflicts`]), and its next renew is refused naming the holder.
//!
//! - **holder fields** (HS2-EWGPTZ): when the configuration keeps a key in the OS
//!   credential store, the backend never sees a plain worker id. The marker's `worker`
//!   is its `hmac-sha256:` digest (comparable by anyone with the key, readable by no
//!   one) and a display label rides in the marker metadata as `enc:v1:`. A reader
//!   without the key sees [`UNREADABLE_HOLDER`]; it cannot tell its own claim from
//!   another's until the key is imported.
//!
//! An unbound store, or one bound to a `local` configuration, behaves exactly as before.
//! A store bound to an `external` or `upstash_redis` configuration claims through
//! [`crate::claim_port`] instead (HS2-VPZGJK).

#[path = "claim_gate_unprojected.rs"]
mod unprojected;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use hotsheet_model::{ClaimEvent, ClaimEventKind, ClaimEventReason, Ticket, Timestamp, Ulid};

use crate::claim_backends::{BackendKind, Registries, git_store_sources};
use crate::claim_codec::{ClaimKey, KEY_LEN, MetadataCodec, MetadataCodecs, MetadataValue};
pub use crate::claim_release::ReleaseReceipt;
use crate::claim_release::{self, ClaimAttempt, TicketAcquisition};
use crate::gitref_cas::{Acquired, CasError, GitRefCas, RefMarker, millis};
use crate::orchestration::OfflinePolicy;
use crate::{FsStore, StoreError};

/// The metadata key a claim's display label is stored under.
pub const LABEL_KEY: &str = "label";

/// Shown for a holder whose label this machine cannot read (the key is not here, or it
/// is another key).
pub const UNREADABLE_HOLDER: &str = "(holder unreadable: configuration key not available)";

/// How a gate encodes the holder fields it writes.
#[derive(Clone)]
pub enum HolderKey {
    /// The configuration names no credential: holder fields are written plain, as before.
    Plain,
    /// The configuration's key is available: worker ids are keyed digests.
    Keyed(std::sync::Arc<MetadataCodecs>),
    /// The configuration names a key that is not in the credential store. Nothing is
    /// written (a plain id must never reach the backend) and holders read as unreadable.
    Missing { configuration: String },
}

impl std::fmt::Debug for HolderKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Plain => f.write_str("Plain"),
            Self::Keyed(_) => f.write_str("Keyed(..)"),
            Self::Missing { configuration } => write!(f, "Missing({configuration})"),
        }
    }
}

/// The claim backend a store's tickets go through.
#[derive(Debug, Clone)]
pub struct TicketGate {
    pub configuration: String,
    pub cas: GitRefCas,
    pub offline: OfflinePolicy,
    pub holder: HolderKey,
}

impl TicketGate {
    /// The `worker` field a marker for `worker` carries.
    pub fn worker_field(&self, worker: &str) -> Result<String, StoreError> {
        match &self.holder {
            HolderKey::Plain => Ok(worker.to_owned()),
            HolderKey::Keyed(codecs) => codecs
                .encode(MetadataCodec::HmacSha256, worker)
                .map_err(config_error),
            HolderKey::Missing { configuration } => Err(missing_key(configuration)),
        }
    }

    /// The metadata a marker for a claim labelled `label` carries.
    pub fn marker_metadata(&self, label: &str) -> Result<BTreeMap<String, String>, StoreError> {
        let mut metadata = BTreeMap::new();
        if let HolderKey::Keyed(codecs) = &self.holder {
            metadata.insert(
                LABEL_KEY.to_owned(),
                codecs
                    .encode(MetadataCodec::EncV1, label)
                    .map_err(config_error)?,
            );
        }
        Ok(metadata)
    }

    /// Whether a marker's `worker` field names the local `worker`. A plain marker (taken
    /// before the key existed, or by the distributed work loop) compares plain.
    pub fn owns(&self, marker_worker: &str, worker: &str) -> bool {
        match &self.holder {
            HolderKey::Keyed(codecs)
                if marker_worker.starts_with(crate::claim_codec::HMAC_PREFIX) =>
            {
                codecs.hmac_matches(marker_worker, worker)
            }
            _ => marker_worker == worker,
        }
    }

    /// The holder a marker names, for people: the plain worker, the decrypted label, or
    /// [`UNREADABLE_HOLDER`].
    pub fn holder_name(&self, marker: &RefMarker) -> String {
        if !marker.worker.starts_with(crate::claim_codec::HMAC_PREFIX) {
            return marker.worker.clone();
        }
        let HolderKey::Keyed(codecs) = &self.holder else {
            return UNREADABLE_HOLDER.to_owned();
        };
        match marker.metadata.get(LABEL_KEY).map(|v| codecs.decode(v)) {
            Some(Ok(MetadataValue::Decrypted(label))) => label,
            _ => UNREADABLE_HOLDER.to_owned(),
        }
    }
}

fn missing_key(configuration: &str) -> StoreError {
    config_error(format!(
        "no key for configuration '{configuration}' in the OS credential store; run `hotsheet-cli resource backend key {configuration} --generate` on the first machine, then `--export` there and `--import` (key on standard input) here"
    ))
}

/// A configuration key as stored: base64url of 32 bytes.
pub fn decode_key(stored: &str) -> Option<ClaimKey> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(stored.trim())
        .ok()?;
    let bytes: [u8; KEY_LEN] = bytes.try_into().ok()?;
    Some(ClaimKey::from_bytes(bytes))
}

fn holder_key(
    secrets: &dyn crate::secrets::SecretStore,
    configuration: &crate::claim_backends::BackendConfiguration,
) -> HolderKey {
    let Some(account) = &configuration.credential else {
        return HolderKey::Plain;
    };
    let key = secrets
        .get(account)
        .ok()
        .flatten()
        .and_then(|stored| decode_key(&stored))
        .and_then(|key| MetadataCodecs::new(&key).ok());
    key.map_or_else(
        || HolderKey::Missing {
            configuration: configuration.id.clone(),
        },
        |codecs| HolderKey::Keyed(std::sync::Arc::new(codecs)),
    )
}

fn config_error(error: impl std::fmt::Display) -> StoreError {
    StoreError::Io(std::io::Error::other(format!(
        "claim backend configuration: {error}"
    )))
}

/// The gate of `store`, from its own project registry and the machine's.
pub fn ticket_gate(store: &FsStore) -> Result<Option<TicketGate>, StoreError> {
    ticket_gate_at(&crate::settings::hotsheet_home(), store)
}

/// [`ticket_gate`] with an explicit machine home.
pub fn ticket_gate_at(home: &Path, store: &FsStore) -> Result<Option<TicketGate>, StoreError> {
    #[cfg(test)]
    if let Some(secrets) = tests::injected_secrets() {
        return ticket_gate_with(home, store, secrets.as_ref());
    }
    ticket_gate_with(home, store, &crate::secrets::OsKeychain::at(home))
}

/// [`ticket_gate_at`] reading configuration keys from `secrets` (tests inject one).
pub fn ticket_gate_with(
    home: &Path,
    store: &FsStore,
    secrets: &dyn crate::secrets::SecretStore,
) -> Result<Option<TicketGate>, StoreError> {
    let registries = Registries::load(home, Some(store.root())).map_err(config_error)?;
    let Some(resolved) = registries
        .source(&git_store_sources(store))
        .map_err(config_error)?
    else {
        return Ok(None);
    };
    let configuration = resolved.configuration;
    Ok(match configuration.kind {
        // HS2-VPZGJK: these kinds claim through the `ClaimBackend` trait
        // (`crate::claim_port`), which fails closed in a program without it.
        BackendKind::Local | BackendKind::External | BackendKind::UpstashRedis => None,
        BackendKind::GitRef => {
            let repository = configuration
                .setting("repository")
                .map_or_else(|| store.root().to_path_buf(), PathBuf::from);
            let remote = configuration.setting("remote").unwrap_or("origin");
            Some(TicketGate {
                cas: GitRefCas::new(repository, remote),
                offline: configuration.offline,
                holder: holder_key(secrets, &configuration),
                configuration: configuration.id,
            })
        }
    })
}

/// The id of `worker`'s latest claim attempt on `ticket`.
pub fn attempt_id(ticket: &Ticket, worker: &str) -> Option<Ulid> {
    ticket
        .claim_history
        .iter()
        .rev()
        .find(|event| event.kind == ClaimEventKind::Claim && event.worker == worker)
        .map(|event| event.id)
}

/// What the backend said about a claim or renewal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateOutcome {
    /// The backend holds the claim for this attempt.
    Exclusive,
    /// The backend was unreachable and the configuration allows a provisional claim.
    Provisional,
    /// Another claim holds the ticket.
    HeldBy(Box<RefMarker>),
    /// An exact automatic release survived its local projection.
    Retired(ReleaseReceipt),
    /// A shared attempt was already admitted, but no current claim can be verified.
    Missing,
}

fn unreachable(gate: &TicketGate, ticket: &Ticket, message: &str) -> StoreError {
    StoreError::ClaimBackendUnreachable(format!(
        "{}: claim backend '{}' is unreachable ({message}); nothing was claimed",
        ticket.slug, gate.configuration
    ))
}

fn offline(
    store: &FsStore,
    gate: &TicketGate,
    ticket: &Ticket,
    attempt: &Ulid,
    worker: &str,
    error: CasError,
    began_offline: bool,
) -> Result<GateOutcome, StoreError> {
    let message = error.to_string();
    match (gate.offline, error) {
        (OfflinePolicy::Provisional, CasError::Unreachable(_)) => {
            record_provisional(store, ticket.id, attempt, worker, began_offline)?;
            Ok(GateOutcome::Provisional)
        }
        _ => Err(unreachable(gate, ticket, &message)),
    }
}

/// Take the backend claim for `ticket`'s current attempt by `worker` (its frontmatter
/// already names the new lease). Called inside the store transaction, before the write.
pub fn gate_claim(
    store: &FsStore,
    gate: &TicketGate,
    ticket: &Ticket,
    worker: &str,
    now: &Timestamp,
) -> Result<GateOutcome, StoreError> {
    acquire_ticket(store, gate, ticket, worker, now, true)
}

pub(crate) fn gate_reclaim(
    store: &FsStore,
    gate: &TicketGate,
    ticket: &Ticket,
    worker: &str,
    now: &Timestamp,
) -> Result<GateOutcome, StoreError> {
    acquire_ticket(store, gate, ticket, worker, now, false)
}

fn acquire_ticket(
    store: &FsStore,
    gate: &TicketGate,
    ticket: &Ticket,
    worker: &str,
    now: &Timestamp,
    fresh: bool,
) -> Result<GateOutcome, StoreError> {
    let attempt = attempt_id(ticket, worker)
        .ok_or_else(|| config_error("a claim write without a claim event"))?;
    let lease = ticket.claim_lease_expires_at.as_ref().map_or(0, millis);
    let now_ms = millis(now);
    let mut marker = RefMarker::new(
        &gate.worker_field(worker)?,
        &attempt.to_string(),
        now_ms,
        lease,
    );
    marker.metadata = gate.marker_metadata(ticket.worker_label.as_deref().unwrap_or(worker))?;
    marker.host.clone_from(&ticket.claim_host);
    let result = if let Some(identity) = ClaimAttempt::new(store, ticket.id, attempt)? {
        let provisional = !fresh
            && provisional_claims(store)
                .get(&ticket.id)
                .is_some_and(|entry| entry.allows_rebind(&attempt, worker));
        claim_release::acquire(&gate.cas, identity, marker, now_ms, fresh || provisional)
    } else if fresh {
        let refname = GitRefCas::ticket_ref(&ticket.id);
        match gate.cas.acquire_tracked(&refname, marker, now_ms) {
            // HS2-32EZ8T: a push was attempted and not confirmed, so the remote may hold
            // this attempt's marker while the frontmatter is never written. Withdraw it, and
            // take no provisional claim beside a marker the remote may hold.
            (Err(error), true) => {
                return Err(withdraw_unconfirmed(
                    gate, ticket, &refname, &attempt, &error,
                ));
            }
            (result, _) => result.map(TicketAcquisition::Claim),
        }
    } else {
        let refname = GitRefCas::ticket_ref(&ticket.id);
        gate.cas.read(&refname).and_then(|current| {
            if current.as_ref().is_some_and(|(_, holder)| {
                holder.claim_id == marker.claim_id || holder.is_live(now_ms)
            }) {
                gate.cas
                    .acquire_observed(&refname, &mut marker, now_ms, current.as_ref())
                    .map(|outcome| {
                        outcome.map_or(TicketAcquisition::Missing, TicketAcquisition::Claim)
                    })
            } else {
                Ok(TicketAcquisition::Missing)
            }
        })
    };
    match result {
        Ok(TicketAcquisition::Retired(receipt)) => Ok(GateOutcome::Retired(receipt)),
        Ok(TicketAcquisition::Missing) => Ok(GateOutcome::Missing),
        Ok(TicketAcquisition::Unconfirmed) => Err(StoreError::ClaimBackendUnreachable(format!(
            "{}: paired claim update on '{}' could not be verified",
            ticket.slug, gate.configuration
        ))),
        Ok(TicketAcquisition::Claim(Acquired::Won(_))) => {
            clear_provisional(store, ticket.id);
            Ok(GateOutcome::Exclusive)
        }
        Ok(TicketAcquisition::Claim(Acquired::Held(holder))) => {
            // A provisional claim that lost is settled: the caller adopts the holder.
            clear_provisional(store, ticket.id);
            Ok(GateOutcome::HeldBy(Box::new(holder)))
        }
        Err(error) => offline(store, gate, ticket, &attempt, worker, error, fresh),
    }
}

/// HS2-32EZ8T: after a claim push that was attempted but not confirmed, delete this
/// attempt's own marker (the release checks the claim id under a lease, so it never removes
/// another claim), read the ref back, and say what was found.
fn withdraw_unconfirmed(
    gate: &TicketGate,
    ticket: &Ticket,
    refname: &str,
    attempt: &Ulid,
    error: &CasError,
) -> StoreError {
    let claim_id = attempt.to_string();
    let released = gate.cas.release(refname, &claim_id);
    // Read back: a deletion whose answer was lost may still have applied.
    let found = match (gate.cas.read(refname), released) {
        (Ok(Some((_, marker))), _) if marker.claim_id == claim_id => {
            "this attempt's marker is still on the remote and lapses at its lease"
        }
        (Ok(_), Ok(false)) => "the remote holds no marker of this attempt",
        (Ok(_), _) => "this attempt's marker was withdrawn",
        (Err(_), _) => {
            "the remote could not be read back; any marker of this attempt lapses at its lease"
        }
    };
    StoreError::ClaimBackendUnreachable(format!(
        "{}: the claim push to '{}' was not confirmed ({error}); nothing was claimed and {found}",
        ticket.slug, gate.configuration
    ))
}

/// Extend the backend claim of `worker`'s attempt to `lease`.
pub fn gate_renew(
    store: &FsStore,
    gate: &TicketGate,
    ticket: &Ticket,
    worker: &str,
    now: &Timestamp,
    lease: &Timestamp,
) -> Result<GateOutcome, StoreError> {
    let Some(attempt) = attempt_id(ticket, worker) else {
        return gate_claim(store, gate, ticket, worker, now);
    };
    let refname = GitRefCas::ticket_ref(&ticket.id);
    match gate
        .cas
        .renew(&refname, &attempt.to_string(), millis(lease))
    {
        Ok(Ok(_)) => {
            clear_provisional(store, ticket.id);
            Ok(GateOutcome::Exclusive)
        }
        Ok(Err(Some(holder))) if holder.is_live(millis(now)) => {
            clear_provisional(store, ticket.id);
            Ok(GateOutcome::HeldBy(Box::new(holder)))
        }
        Ok(Err(_)) => {
            let mut renewed = ticket.clone();
            renewed.claim_lease_expires_at = Some(lease.clone());
            gate_reclaim(store, gate, &renewed, worker, now)
        }
        Err(error) => offline(store, gate, ticket, &attempt, worker, error, false),
    }
}

/// Repair `ticket`'s frontmatter to name the backend's holder: the local claim (if any)
/// ends and the holder's claim attempt is recorded with the marker's own id, so the
/// holder's renewals keep matching.
///
/// HS2-KKPWYQ: a keyed marker names its worker by digest. When this clone's history holds
/// the worker id behind that digest ([`own_worker`]), the holder is named by that id, so a
/// worker whose claim a merged-back repair overwrote with its own digest gets its claim
/// back, and the digest projection of the same claim is not recorded as a release.
pub fn adopt_holder(gate: &TicketGate, ticket: &mut Ticket, holder: &RefMarker, now: &Timestamp) {
    let worker = own_worker(gate, ticket, holder).unwrap_or_else(|| holder.worker.clone());
    let own = ticket
        .claimed_by
        .as_deref()
        .is_some_and(|local| gate.owns(&holder.worker, local));
    if own
        && ticket
            .claimed_by
            .as_deref()
            .and_then(|local| attempt_id(ticket, local))
            .map(|id| id.to_string())
            == Some(holder.claim_id.clone())
    {
        ticket.claim_lease_expires_at = Some(holder.expires_at.clone());
        return;
    }
    let name = gate.holder_name(holder);
    if let Some(local) = ticket.claimed_by.clone()
        && local != holder.worker
    {
        if own {
            // The same worker's earlier attempt, superseded by its own backend claim.
            crate::ops::append_claim_event(
                ticket,
                ClaimEventKind::Release,
                &local,
                now,
                None,
                None,
            );
        } else {
            // HS2-0M383C: the local worker did not release; its claim lost to the backend holder.
            append_lost_release(ticket, &local, &name, now);
        }
    }
    ticket.claimed_by = Some(worker.clone());
    ticket.claim_lease_expires_at = Some(holder.expires_at.clone());
    ticket.claim_eta_at = None;
    let label = (name != holder.worker && name != worker).then_some(name);
    ticket.worker_label.clone_from(&label);
    ticket.claim_host.clone_from(&holder.host);
    let id = Ulid::from_string(&holder.claim_id).unwrap_or_else(|_| Ulid::new());
    match ticket.claim_history.iter_mut().find(|event| event.id == id) {
        // A digest projection of this worker's own attempt names the worker again.
        Some(event) if event.worker == holder.worker => event.worker.clone_from(&worker),
        Some(_) => {}
        None => ticket.claim_history.push(ClaimEvent {
            id,
            kind: ClaimEventKind::Claim,
            worker,
            at: holder.claimed_at.clone(),
            lease_expires_at: Some(holder.expires_at.clone()),
            eta_at: None,
            worker_label: label,
            host: holder.host.clone(),
            reason: None,
            holder: None,
        }),
    }
    ticket.updated_at = now.clone();
}

/// HS2-KKPWYQ: the worker id behind a keyed `worker` digest, when this clone's claim history
/// names it and this machine's key says the digest is that worker's: the worker of the
/// attempt `claim_id` first, else the newest event by a worker the digest matches. `None`
/// for a plain `worker`, or a digest no recorded worker matches (another machine's
/// worker, or no key here).
fn own_worker_of(
    gate: &TicketGate,
    ticket: &Ticket,
    worker: &str,
    claim_id: &str,
) -> Option<String> {
    use crate::claim_codec::HMAC_PREFIX;
    if !worker.starts_with(HMAC_PREFIX) {
        return None;
    }
    let plain = || {
        ticket
            .claim_history
            .iter()
            .rev()
            .filter(|event| !event.worker.starts_with(HMAC_PREFIX))
    };
    plain()
        .find(|event| event.id.to_string() == claim_id && gate.owns(worker, &event.worker))
        .or_else(|| plain().find(|event| gate.owns(worker, &event.worker)))
        .map(|event| event.worker.clone())
}

fn own_worker(gate: &TicketGate, ticket: &Ticket, holder: &RefMarker) -> Option<String> {
    own_worker_of(gate, ticket, &holder.worker, &holder.claim_id)
}

/// HS2-KKPWYQ: a ticket whose `claimed_by` is the keyed digest of a worker this clone's
/// history names (a loser's repair merged back over the holder's own claim) names that
/// worker again, in a committed write. Returns the ticket as it now is.
fn restore_own_projection(
    store: &FsStore,
    gate: &TicketGate,
    ticket: Ticket,
) -> Result<Ticket, StoreError> {
    let Some(digest) = ticket.claimed_by.clone() else {
        return Ok(ticket);
    };
    let attempt = attempt_id(&ticket, &digest).map(|id| id.to_string());
    if own_worker_of(
        gate,
        &ticket,
        &digest,
        attempt.as_deref().unwrap_or_default(),
    )
    .is_none()
    {
        return Ok(ticket);
    }
    store.with_ticket_transaction(|| {
        let mut current = store.read_ticket(&ticket.id)?;
        if current.claimed_by.as_deref() != Some(digest.as_str()) {
            return Ok(current);
        }
        let attempt = attempt_id(&current, &digest).map(|id| id.to_string());
        let Some(worker) = own_worker_of(
            gate,
            &current,
            &digest,
            attempt.as_deref().unwrap_or_default(),
        ) else {
            return Ok(current);
        };
        for event in &mut current.claim_history {
            if event.worker == digest {
                event.worker.clone_from(&worker);
            }
        }
        if current.worker_label.as_deref() == Some(worker.as_str()) {
            current.worker_label = None;
        }
        current.claimed_by = Some(worker);
        store.write_ticket_committing(&current)?;
        Ok(current)
    })
}

/// Whether the remote marker of this exact attempt is keyed to an operation whose batch
/// completion admission exists (HS2-H1CBM8).
fn admitted_marker(cas: &GitRefCas, refname: &str, attempt: &Ulid) -> bool {
    let Ok(Some((_, marker))) = cas.read(refname) else {
        return false;
    };
    marker.claim_id == attempt.to_string()
        && marker
            .metadata
            .get(crate::gitref_cas::COMPLETION_RESERVATION_KEY)
            .and_then(|operation| Ulid::from_string(operation).ok())
            .is_some_and(|operation| {
                cas.remote_oid(&crate::managed_completion::admission_ref(operation))
                    .is_ok_and(|oid| oid.is_some())
            })
}

/// After a ticket write: when the write ended a claim, delete that attempt's marker.
/// Best effort; a marker left behind lapses at its lease.
pub fn after_write(store: &FsStore, ticket: &Ticket) {
    let mut events = ticket.claim_history.iter().rev();
    let Some(last) = events.next() else {
        return;
    };
    if last.kind != ClaimEventKind::Release
        || ticket.claimed_by.is_some()
        || last.at != ticket.updated_at
    {
        return;
    }
    let Some(attempt) = events
        .find(|event| event.kind == ClaimEventKind::Claim && event.worker == last.worker)
        .map(|event| event.id)
    else {
        return;
    };
    clear_provisional(store, ticket.id);
    if let Ok(Some(gate)) = ticket_gate(store) {
        let refname = GitRefCas::ticket_ref(&ticket.id);
        // HS2-H1CBM8: a batch worker releases right after admitting its completion, and
        // the admitted marker must survive for the integrator. A deliberate release still
        // fences a serial reservation (HS2-2949EJ), which has no admission.
        if !admitted_marker(&gate.cas, &refname, &attempt) {
            let _ = gate.cas.release(&refname, &attempt.to_string());
        }
    }
    // HS2-VPZGJK: a store bound through the port releases the worker's backend claim.
    if let Ok(Some(port)) = crate::claim_port::port_gate(store) {
        let _ = port.release(ticket, &last.worker); // reason: best effort; a claim left behind lapses at its lease
    }
}

// ---- provisional claims and conflicts (machine-local, in the store's Git directory) ----

const PROVISIONAL_FILE: &str = "hotsheet-provisional-claims.json";
const CONFLICTS_FILE: &str = "hotsheet-claim-conflicts.json";
const MAX_CONFLICTS: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvisionalClaim {
    pub claim_id: String,
    pub worker: String,
    /// The local claim was first prepared while its backend was unreachable.
    #[serde(default)]
    pub began_offline: bool,
}

impl ProvisionalClaim {
    fn allows_rebind(&self, attempt: &Ulid, worker: &str) -> bool {
        self.began_offline && self.claim_id == attempt.to_string() && self.worker == worker
    }
}

/// A local claim whose ownership was lost or can no longer be confirmed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimConflict {
    pub ticket: Ulid,
    pub slug: String,
    /// The local worker that lost the ticket.
    pub worker: String,
    /// The readable holder; empty when `holder_confirmed` is false.
    pub holder: String,
    /// False when merged history leaves this host without confirmed ownership.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder_confirmed: Option<bool>,
    pub detected_at: Timestamp,
}

/// HS2-68JAY3: where a machine-local claim record lives: `name` inside the store's Git
/// directory, from the HS2-CBZV9W discovery cache that [`FsStore::git_owner`] shares. A
/// list reads these records on every request, so a lookup costs a few `stat` calls rather
/// than a `git` process, and a store that becomes a Git repository while the server runs
/// gets its records at the next lookup, never a remembered "no repository". For these
/// file names `<git dir>/<name>` is what `git rev-parse --git-path <name>` prints.
fn git_path(store: &FsStore, name: &str) -> Option<PathBuf> {
    crate::store_git::store_git_dir(store.root()).map(|dir| dir.join(name))
}

/// Save a record, and say so when it could not be saved (HS2-68JAY3): the claim it
/// describes stands, but this host cannot then report it as provisional or lost.
fn save_record<T: Serialize>(path: &Path, value: &T) {
    if let Err(error) = write_json(path, value) {
        tracing::warn!("could not save claim record {}: {error}", path.display());
    }
}

/// Remove a record; one already gone is not a failure (HS2-68JAY3).
fn remove_record(path: &Path) {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => tracing::warn!("could not remove claim record {}: {error}", path.display()),
    }
}

fn read_json<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), StoreError> {
    let json = serde_json::to_string_pretty(value)?;
    crate::store::write_file_atomically(path, json.as_bytes())?;
    Ok(())
}

fn record_provisional(
    store: &FsStore,
    ticket: Ulid,
    attempt: &Ulid,
    worker: &str,
    began_offline: bool,
) -> Result<(), StoreError> {
    let path = git_path(store, PROVISIONAL_FILE)
        .ok_or_else(|| config_error("the store has no Git directory for provisional claims"))?;
    let mut claims: BTreeMap<Ulid, ProvisionalClaim> = read_json(&path);
    let began_offline = began_offline
        || claims
            .get(&ticket)
            .is_some_and(|claim| claim.allows_rebind(attempt, worker));
    claims.insert(
        ticket,
        ProvisionalClaim {
            claim_id: attempt.to_string(),
            worker: worker.to_owned(),
            began_offline,
        },
    );
    write_json(&path, &claims)
}

fn clear_provisional(store: &FsStore, ticket: Ulid) {
    clear_provisional_if(store, ticket, |_| true);
}

pub(crate) fn clear_provisional_attempt(
    store: &FsStore,
    ticket: Ulid,
    worker: &str,
    attempt: Ulid,
) {
    clear_provisional_if(store, ticket, |entry| {
        entry.worker == worker && entry.claim_id == attempt.to_string()
    });
}

fn clear_provisional_if(
    store: &FsStore,
    ticket: Ulid,
    matches: impl FnOnce(&ProvisionalClaim) -> bool,
) {
    let Some(path) = git_path(store, PROVISIONAL_FILE) else {
        return;
    };
    let mut claims: BTreeMap<Ulid, ProvisionalClaim> = read_json(&path);
    if claims.get(&ticket).is_some_and(matches) {
        claims.remove(&ticket);
        save_record(&path, &claims);
    }
}

/// Claims this clone took while the backend was unreachable and has not yet confirmed.
/// They are advisory: never report them as exclusive.
pub fn provisional_claims(store: &FsStore) -> BTreeMap<Ulid, ProvisionalClaim> {
    git_path(store, PROVISIONAL_FILE)
        .map(|path| read_json(&path))
        .unwrap_or_default()
}

fn record_conflict(store: &FsStore, conflict: ClaimConflict) {
    let Some(path) = git_path(store, CONFLICTS_FILE) else {
        return;
    };
    let mut conflicts: Vec<ClaimConflict> = read_json(&path);
    conflicts.push(conflict);
    let excess = conflicts.len().saturating_sub(MAX_CONFLICTS);
    conflicts.drain(..excess);
    save_record(&path, &conflicts);
}

/// The claim conflicts recorded and not yet acknowledged, oldest first, without forgetting them
/// (HS2-1639Q0): a conflict stays pending until the losing session has been told.
pub fn pending_conflicts(store: &FsStore) -> Vec<ClaimConflict> {
    let mut conflicts: Vec<ClaimConflict> = git_path(store, CONFLICTS_FILE)
        .map(|path| read_json(&path))
        .unwrap_or_default();
    conflicts.extend(unprojected::pending(store));
    conflicts.sort_by(|left, right| {
        left.detected_at
            .chronological_cmp(&right.detected_at)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    conflicts
}

/// HS2-ZR8B4N: how this machine sees a ticket's claim beside its frontmatter, on the ticket
/// and row wire (`claim_standing`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClaimStanding {
    /// The live claim was taken while the backend was unreachable and is not confirmed: it
    /// is advisory, and another machine may hold the ticket.
    Provisional,
    /// A claim this host's `worker` held was given to another machine; `holder` is the
    /// readable holder (its label, or [`UNREADABLE_HOLDER`]), never a keyed digest.
    Lost {
        worker: String,
        holder: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        holder_confirmed: Option<bool>,
        detected_at: String,
    },
}

/// HS2-ZR8B4N: one read of a store's provisional claims and pending conflicts, so a list
/// marks every row from the same local records.
#[derive(Debug)]
pub struct ClaimStandings {
    provisional: BTreeMap<Ulid, ProvisionalClaim>,
    lost: BTreeMap<Ulid, ClaimConflict>,
    /// When the records were read: a provisional claim counts only while its lease is live.
    now: Timestamp,
}

impl ClaimStandings {
    /// Read the machine-local records of `store`. A store without them (no Git directory,
    /// no bound claim backend, nothing recorded) reads as empty.
    pub fn read(store: &FsStore) -> Self {
        Self::read_at(
            store,
            Timestamp::from_datetime(time::OffsetDateTime::now_utc()),
        )
    }

    /// [`Self::read`] as of `now`.
    pub fn read_at(store: &FsStore, now: Timestamp) -> Self {
        let read = |name: &str| git_path(store, name);
        let provisional: BTreeMap<Ulid, ProvisionalClaim> = read(PROVISIONAL_FILE)
            .map(|path| read_json(&path))
            .unwrap_or_default();
        let conflicts = pending_conflicts(store);
        // The newest conflict of a ticket wins.
        let lost = conflicts.into_iter().map(|c| (c.ticket, c)).collect();
        Self {
            provisional,
            lost,
            now,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.provisional.is_empty() && self.lost.is_empty()
    }

    /// The standing of one ticket's claim. A pending loss wins: the frontmatter already
    /// names the new holder. A provisional record counts only while the ticket's live
    /// claim is still that attempt's worker.
    pub fn of(
        &self,
        ticket: &str,
        claimed_by: Option<&str>,
        lease_live: bool,
    ) -> Option<ClaimStanding> {
        let id: Ulid = ticket.parse().ok()?;
        if let Some(conflict) = self.lost.get(&id) {
            return Some(ClaimStanding::Lost {
                worker: conflict.worker.clone(),
                holder: conflict.holder.clone(),
                holder_confirmed: conflict.holder_confirmed,
                detected_at: conflict.detected_at.as_str().to_owned(),
            });
        }
        let provisional = self.provisional.get(&id)?;
        (lease_live && claimed_by == Some(provisional.worker.as_str()))
            .then_some(ClaimStanding::Provisional)
    }

    /// Mark a list row (HS2-ZR8B4N).
    pub fn apply_row(&self, row: &mut crate::TicketRow) {
        if self.is_empty() {
            return;
        }
        let live = lease_live(row.claim_lease_expires_at.as_deref(), &self.now);
        row.claim_standing = self.of(&row.id, row.claimed_by.as_deref(), live);
    }

    /// Mark a full ticket (HS2-ZR8B4N).
    pub fn apply_ticket(&self, ticket: &mut crate::wire::ApiTicket) {
        if self.is_empty() {
            return;
        }
        let live = lease_live(ticket.claim_lease_expires_at.as_deref(), &self.now);
        ticket.claim_standing = self.of(&ticket.id, ticket.claimed_by.as_deref(), live);
    }
}

fn lease_live(expires: Option<&str>, now: &Timestamp) -> bool {
    expires.is_some_and(|at| {
        Timestamp::new(at).chronological_cmp(now) == Some(std::cmp::Ordering::Greater)
    })
}

/// Forget the conflicts recorded for `tickets`, after their losing sessions were told.
pub fn acknowledge_conflicts(store: &FsStore, tickets: &[Ulid]) {
    let delivered: Vec<_> = pending_conflicts(store)
        .into_iter()
        .filter(|conflict| tickets.contains(&conflict.ticket))
        .collect();
    acknowledge_conflict_records(store, &delivered);
}

/// Acknowledge only the records actually delivered, preserving a newer loss (HS2-92BV6R).
pub fn acknowledge_conflict_records(store: &FsStore, delivered: &[ClaimConflict]) {
    if let Err(error) = unprojected::acknowledge(store, delivered) {
        tracing::warn!(error = %error, "could not acknowledge unconfirmed claim notices");
    }
    let Some(path) = git_path(store, CONFLICTS_FILE) else {
        return;
    };
    let mut conflicts: Vec<ClaimConflict> = read_json(&path);
    let before = conflicts.len();
    conflicts.retain(|c| !delivered.contains(c));
    if conflicts.len() == before {
        return;
    }
    if conflicts.is_empty() {
        remove_record(&path);
    } else {
        save_record(&path, &conflicts);
    }
}

/// HS2-0M383C: the pending conflicts of the named workers, acknowledged as they are returned,
/// so a CLI or MCP worker that never had a live terminal is told of each loss once, on its
/// next call that names it. Another worker's conflicts stay pending.
pub fn take_worker_conflicts(store: &FsStore, workers: &[&str]) -> Vec<ClaimConflict> {
    if workers.is_empty() {
        return Vec::new();
    }
    let mine: Vec<ClaimConflict> = pending_conflicts(store)
        .into_iter()
        .filter(|conflict| workers.contains(&conflict.worker.as_str()))
        .collect();
    acknowledge_conflict_records(store, &mine);
    mine
}

/// HS2-0M383C: one lost claim as a CLI or MCP worker reads it: the conflict record plus the
/// words it is told (`POST [/checkouts/{reference}]/claim-conflicts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LostClaimNotice {
    #[serde(flatten)]
    pub conflict: ClaimConflict,
    pub message: String,
}

/// [`take_worker_conflicts`] with each conflict's [`conflict_message`].
pub fn take_worker_notices(store: &FsStore, workers: &[&str]) -> Vec<LostClaimNotice> {
    take_worker_conflicts(store, workers)
        .into_iter()
        .map(|conflict| LostClaimNotice {
            message: conflict_message(&conflict),
            conflict,
        })
        .collect()
}

/// The words a losing worker is told (HS2-1639Q0, HS2-0M383C): the same text reaches a live
/// terminal, a CLI warning and an MCP notice. The holder is the readable label (or the
/// unreadable marker), never a worker id digest or a key.
pub fn conflict_message(conflict: &ClaimConflict) -> String {
    if conflict.holder_confirmed == Some(false) {
        return format!(
            "Hot Sheet: your claim on {slug} is no longer confirmed after a sync. \
             The ticket names no current holder, but your claim attempt remains in its history. \
             Stop work on {slug} now and set down anything you started for it. \
             Do not force a claim or release; wait for the leases to expire before taking a fresh claim. \
             `hotsheet-cli show {slug}` shows the current claim state.",
            slug = conflict.slug,
        );
    }
    format!(
        "Hot Sheet: your claim on {slug} was lost. Another machine holds it now ({holder}); this \
         was detected after a sync. Stop work on {slug} now, set down anything you started for \
         it, and take other work. `hotsheet-cli show {slug}` names the current holder.",
        slug = conflict.slug,
        holder = conflict.holder,
    )
}

/// HS2-0M383C: close `worker`'s claim attempt with a Release that says the claim was lost to
/// `holder` after a sync, so the history never reads as a release the worker issued.
fn append_lost_release(ticket: &mut Ticket, worker: &str, holder: &str, now: &Timestamp) {
    crate::ops::append_claim_event(ticket, ClaimEventKind::Release, worker, now, None, None);
    if let Some(event) = ticket.claim_history.last_mut() {
        event.reason = Some(ClaimEventReason::LostAfterSync);
        event.holder = Some(holder.to_owned());
    }
}

/// HS2-0M383C: `worker`'s newest claim event, when it is a Release Hot Sheet recorded because
/// the claim was lost after a sync. A later claim by the same worker clears it.
pub fn lost_after_sync<'a>(ticket: &'a Ticket, worker: &str) -> Option<&'a ClaimEvent> {
    ticket
        .claim_history
        .iter()
        .rev()
        .find(|event| event.worker == worker)
        .filter(|event| {
            event.kind == ClaimEventKind::Release
                && event.reason == Some(ClaimEventReason::LostAfterSync)
        })
}

/// HS2-0M383C: the clause a refused claim, renew or release adds when `worker` lost its claim
/// after a sync, empty otherwise.
pub fn lost_detail(ticket: &Ticket, worker: &str) -> String {
    lost_after_sync(ticket, worker).map_or_else(String::new, |event| {
        let holder = event
            .holder
            .as_deref()
            .or(ticket.claimed_by.as_deref())
            .unwrap_or("another worker");
        format!(
            "; your claim was lost to '{holder}' on another machine after a sync ({at}), \
             not released by you: stop work on {slug} and take other work",
            at = event.at.as_str(),
            slug = ticket.slug,
        )
    })
}

/// The claim conflicts recorded since the last call, oldest first, and forget them.
pub fn take_conflicts(store: &FsStore) -> Vec<ClaimConflict> {
    let conflicts = pending_conflicts(store);
    acknowledge_conflict_records(store, &conflicts);
    conflicts
}

/// What one [`reconcile`] pass found (HS2-H80D6P).
#[derive(Debug, Default)]
pub struct Reconciled {
    /// The claims this host lost to another holder, newly recorded.
    pub conflicts: Vec<ClaimConflict>,
    /// Ticket files that might hold one of this host's claims but could not be read or
    /// parsed. They were skipped; every other ticket was still reconciled.
    pub skipped: Vec<crate::CorruptTicket>,
}

/// Check every live claim this host holds in `store` against its backend marker: confirm
/// provisional claims, and repair and report a claim another machine holds. Returns the
/// conflicts found and the corrupt files skipped. An unbound store has no backend to ask,
/// so its pulled history is checked instead ([`reconcile_unbound`]).
///
/// HS2-H80D6P: this runs after every sync pass that pulls, so only tickets whose
/// frontmatter may hold a live claim of this host are parsed
/// ([`bound_claim_may_be_live`]); a corrupt candidate is skipped and reported rather than
/// ending the pass.
pub fn reconcile(store: &FsStore, now: &Timestamp) -> Result<Reconciled, StoreError> {
    let mut unprojected = unprojected::reconcile(store, now)?;
    let Some(gate) = ticket_gate(store)? else {
        let mut result = reconcile_unbound(store, now)?;
        result.conflicts.append(&mut unprojected.conflicts);
        result.skipped.append(&mut unprojected.skipped);
        return Ok(result);
    };
    let host = crate::claim_host::local_host_id();
    let listing =
        store.list_tickets_prefiltered(|fm| bound_claim_may_be_live(fm, host.as_deref(), now))?;
    let mut conflicts = unprojected.conflicts;
    for ticket in listing.tickets {
        if ticket.claimed_by.is_none()
            || crate::ops::claim_available(&ticket, now)
            || ticket.claim_host != host
        {
            continue;
        }
        // HS2-KKPWYQ: this host's own keyed claim that a merged-back repair named by its
        // digest is this host's worker's again before it is checked.
        let ticket = restore_own_projection(store, &gate, ticket)?;
        let Some(worker) = ticket.claimed_by.clone() else {
            continue;
        };
        let lease = ticket
            .claim_lease_expires_at
            .clone()
            .unwrap_or_else(|| now.clone());
        let outcome = match gate_renew(store, &gate, &ticket, &worker, now, &lease) {
            Ok(outcome) => outcome,
            Err(StoreError::ClaimBackendUnreachable(_)) => break,
            Err(error) => return Err(error),
        };
        if let GateOutcome::Retired(receipt) = &outcome
            && let Some(attempt) = attempt_id(&ticket, &worker)
        {
            store.with_ticket_transaction(|| {
                crate::ops::project_automatic_release(store, &ticket.id, &worker, attempt, receipt)
                    .map(|_| ())
            })?;
        }
        if let GateOutcome::HeldBy(holder) = outcome {
            store.with_ticket_transaction(|| {
                let mut current = store.read_ticket(&ticket.id)?;
                adopt_holder(&gate, &mut current, &holder, now);
                store.write_ticket_committing(&current)?;
                Ok::<_, StoreError>(())
            })?;
            clear_provisional(store, ticket.id);
            let conflict = ClaimConflict {
                ticket: ticket.id,
                slug: ticket.slug.clone(),
                worker,
                holder: gate.holder_name(&holder),
                holder_confirmed: None,
                detected_at: now.clone(),
            };
            record_conflict(store, conflict.clone());
            conflicts.push(conflict);
        }
    }
    unprojected.skipped.extend(listing.corrupt);
    Ok(Reconciled {
        conflicts,
        skipped: unprojected.skipped,
    })
}

/// HS2-JKMV7Q: claim contention between two machines on a store without a bound claim
/// backend. A pull merges `claimed_by` by the newer `updated_at` but unions
/// `claim_history`, so a claim this host lost keeps its open Claim event beside the other
/// machine's holder. For each such ticket the losing attempt is closed with a Release
/// event (committed, so a later pull never reports it again, as [`adopt_holder`] does for
/// a bound store) and a conflict is recorded for the losing session.
fn reconcile_unbound(store: &FsStore, now: &Timestamp) -> Result<Reconciled, StoreError> {
    let Some(host) = crate::claim_host::local_host_id() else {
        return Ok(Reconciled::default());
    };
    let listing = store.list_tickets_prefiltered(|fm| unbound_claim_may_be_lost(fm, &host))?;
    let mut conflicts = Vec::new();
    for ticket in listing.tickets {
        if lost_local_claim(&ticket, &host, now).is_none() {
            continue;
        }
        let conflict = store.with_ticket_transaction(|| {
            let mut current = store.read_ticket(&ticket.id)?;
            let Some((worker, holder)) = lost_local_claim(&current, &host, now) else {
                return Ok::<_, StoreError>(None);
            };
            append_lost_release(&mut current, &worker, &holder, now);
            current.updated_at = now.clone();
            store.write_ticket_committing(&current)?;
            Ok(Some(ClaimConflict {
                ticket: current.id,
                slug: current.slug.clone(),
                worker,
                holder,
                holder_confirmed: None,
                detected_at: now.clone(),
            }))
        })?;
        if let Some(conflict) = conflict {
            record_conflict(store, conflict.clone());
            conflicts.push(conflict);
        }
    }
    Ok(Reconciled {
        conflicts,
        skipped: listing.corrupt,
    })
}

/// HS2-H80D6P: whether a ticket's frontmatter text `fm` may hold a live claim of `host`
/// that a bound [`reconcile`] checks: `claimed_by` set, `claim_host` equal to `host`, and
/// a lease later than `now` (the [`crate::ops::claim_available`] rule). It answers `false`
/// only from proof: no `claimed_by` text at all, a plain `claim_host` naming another host
/// (or none where `host` is known), or no lease or a plain lease at or before `now`. Any
/// escape sequence, or a value that is not a plain token, keeps the ticket.
pub(crate) fn bound_claim_may_be_live(fm: &str, host: Option<&str>, now: &Timestamp) -> bool {
    if fm.contains('\\') {
        return true;
    }
    if !fm.contains("claimed_by") {
        return false;
    }
    match plain_value(fm, "claim_host") {
        Some(value) if host != Some(value) => return false,
        Some(_) => {}
        None if host.is_some() && !fm.contains("claim_host") => return false,
        None => {}
    }
    if !fm.contains("claim_lease_expires_at") {
        return false;
    }
    !plain_value(fm, "claim_lease_expires_at").is_some_and(|lease| {
        Timestamp::new(lease).chronological_cmp(now) != Some(std::cmp::Ordering::Greater)
    })
}

/// HS2-H80D6P: whether a ticket's frontmatter text `fm` may show a claim `host` lost, as
/// [`lost_local_claim`] decides: it needs a holder and a Claim event this host wrote, so
/// text without `claimed_by` or without the host id rules it out. Any escape sequence
/// keeps the ticket, since it could spell either.
pub(crate) fn unbound_claim_may_be_lost(fm: &str, host: &str) -> bool {
    fm.contains('\\') || (fm.contains("claimed_by") && fm.contains(host))
}

/// The value of the single unindented `key:` line in frontmatter text, when it is a plain
/// YAML token the parser reads back verbatim as a string: not quoted, commented, null-like
/// or repeated. Anything else is `None`, which proves nothing (HS2-H80D6P).
fn plain_value<'a>(fm: &'a str, key: &str) -> Option<&'a str> {
    let mut values = fm
        .lines()
        .filter_map(|line| line.strip_prefix(key)?.strip_prefix(':'));
    let value = values.next()?.trim();
    if values.next().is_some() || matches!(value, "null" | "Null" | "NULL" | "~") {
        return None;
    }
    let plain =
        |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':' | b'+');
    (!value.is_empty() && value.bytes().all(plain)).then_some(value)
}

/// The `(losing worker, readable holder)` when `ticket` shows a live claim `host` took
/// that another machine's claim now overrides: the newest Claim event this host wrote has
/// no later Release by its worker, its lease (or this host's later renewal) is still live,
/// and the frontmatter names another worker, or the same worker on another host.
fn lost_local_claim(ticket: &Ticket, host: &str, now: &Timestamp) -> Option<(String, String)> {
    let history = &ticket.claim_history;
    let start = history
        .iter()
        .rposition(|e| e.kind == ClaimEventKind::Claim && e.host.as_deref() == Some(host))?;
    let claim = &history[start];
    let mut lease = claim.lease_expires_at.clone();
    for event in history[start + 1..]
        .iter()
        .filter(|e| e.worker == claim.worker)
    {
        match event.kind {
            ClaimEventKind::Release => return None,
            ClaimEventKind::Renew if event.host.as_deref() == Some(host) => {
                if event.lease_expires_at.is_some() {
                    lease.clone_from(&event.lease_expires_at);
                }
            }
            ClaimEventKind::Claim | ClaimEventKind::Renew => {}
        }
    }
    if !lease_live(lease.as_ref().map(Timestamp::as_str), now) {
        return None;
    }
    let holder = ticket.claimed_by.as_deref()?;
    let same_host = ticket.claim_host.as_deref().is_none_or(|h| h == host);
    if holder == claim.worker && same_host {
        return None;
    }
    let name = ticket
        .worker_label
        .clone()
        .unwrap_or_else(|| holder.to_owned());
    Some((claim.worker.clone(), name))
}

#[cfg(test)]
#[path = "claim_gate_tests.rs"]
mod tests;
