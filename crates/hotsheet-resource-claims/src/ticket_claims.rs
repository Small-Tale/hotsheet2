//! Process claims for provider tickets through the source's bound backend (HS2-3SJ8JX,
//! `docs/36` §36.17, `docs/10` §10.12).
//!
//! A GitHub, GitLab or Jira connection bound to a claim backend configuration
//! (`resource source bind <connection> --backend <id>`) gets real process claims. Each
//! claim is keyed by the qualified `(connection_id, native_id)` and stored as a resource
//! claim in that backend. Nothing is written to the provider: provider user assignment
//! stays separate. A connection with no binding is refused with an explicit
//! `unsupported` error that names the bind command. Jira's provider-native advisory
//! markers (HS2-BPKM76) are not involved.
//!
//! - **Holder fields.** When the configuration has a key, `worker` is stored as its
//!   `hmac-sha256:` digest and `label` as `enc:v1:`. The backend never sees a plain worker
//!   id. A configuration with no credential stores both as `plain:`. A configuration that
//!   names a key that is not on this machine fails closed, so a plain id never leaks.
//! - **Renewal tokens** stay on this machine under
//!   `<HOTSHEET_HOME>/resource-claims/ticket-claims/` (owner-only). Renew and release by
//!   worker id use them, so later CLI calls and other surfaces on the same machine can
//!   act on the claim.
//! - **Provisional claims.** A backend that is exclusive but answers with an advisory
//!   grant (Git-ref with the `provisional` offline policy while its remote cannot be
//!   reached) yields a *provisional* claim. It is never reported as exclusive, and
//!   [`TicketClaimStatus::automatic_handoff_safe`] stays false. The next renew
//!   reconciles it. If another holder won meanwhile, the claim is recorded as a
//!   **conflict**: status reports it and every renew refuses it until the worker
//!   releases it.
//! - Expiry is always the backend's clock. Nothing here compares the client's time.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ring::digest;
use serde::{Deserialize, Serialize};

use hotsheet_ticketing::claim_backends::{BackendKind, Registries};

use crate::backend::ClaimBackend;
use crate::codec::{MetadataCodec, MetadataCodecs, MetadataValue, hex};
use crate::config::{OfflinePolicy, backend_for, registry_error};
use crate::error::ClaimError;
use crate::local::LOCAL_ROOT_DIR;
use crate::model::{AcquireRequest, Claim, Guarantee, Namespace, ResourceRef};

/// The directory under `<home>/resource-claims` that keeps this machine's ticket-claim
/// renewal tokens.
pub const TOKENS_DIR: &str = "ticket-claims";
/// The metadata key of the holder's worker id (a keyed digest when the configuration has
/// a key).
pub const WORKER_KEY: &str = "worker";
/// The metadata key of the holder's display label.
pub const LABEL_KEY: &str = hotsheet_ticketing::claim_gate::LABEL_KEY;
/// Shown for a holder whose label this machine cannot read.
pub const UNREADABLE_HOLDER: &str = hotsheet_ticketing::claim_gate::UNREADABLE_HOLDER;
const RECORD_SCHEMA: u32 = 1;

/// How a bound configuration encodes holder fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolderKeying {
    /// The configuration keeps a key: holder fields must be keyed, or nothing is written.
    Required,
    /// The configuration names no credential: holder fields are `plain:`.
    Plain,
}

/// A connection's bound backend.
#[derive(Clone)]
pub struct BoundSource {
    pub configuration: String,
    /// `machine` or `project`.
    pub binding_scope: &'static str,
    pub offline: OfflinePolicy,
    pub keying: HolderKeying,
    pub backend: Arc<dyn ClaimBackend>,
}

impl std::fmt::Debug for BoundSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BoundSource")
            .field("configuration", &self.configuration)
            .field("binding_scope", &self.binding_scope)
            .field("offline", &self.offline)
            .field("keying", &self.keying)
            .finish_non_exhaustive()
    }
}

type Resolver = dyn Fn(&str) -> Result<Option<BoundSource>, ClaimError> + Send + Sync;

/// Why a ticket claim operation did not succeed.
#[derive(Debug, thiserror::Error)]
pub enum TicketClaimError {
    #[error("milestone focus excludes connection '{connection}': {reason}")]
    MilestoneFocus { connection: String, reason: String },
    /// The connection is bound to no claim backend.
    #[error(
        "process claims are unsupported for connection '{connection}': it is bound to no claim backend; run `hotsheet-cli resource source bind {connection} --backend <configuration>` first"
    )]
    Unsupported { connection: String },
    /// Another holder has the ticket.
    #[error("{target} is claimed by {} until {}", holder.holder, holder.expires_at)]
    Held {
        target: String,
        holder: Box<HolderView>,
    },
    /// A provisional claim lost to another holder on reconnect. It stays recorded until
    /// the worker releases it.
    #[error(
        "{target}: the provisional claim conflicts with {conflict}; release it (`release --connection`) before claiming again"
    )]
    Conflict { target: String, conflict: String },
    /// This worker holds no claim on the ticket from this machine.
    #[error("{target}: {worker} holds no claim on it from this machine")]
    NotHeld { target: String, worker: String },
    /// The claim lapsed or was replaced. The local record was removed.
    #[error("{target}: the claim was lost ({reason}); claim it again")]
    Lost { target: String, reason: String },
    #[error(transparent)]
    Backend(#[from] ClaimError),
}

impl TicketClaimError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::MilestoneFocus { .. } => "milestone_focus_unavailable",
            Self::Unsupported { .. } => "unsupported",
            Self::Held { .. } => "held_by",
            Self::Conflict { .. } => "conflict",
            Self::NotHeld { .. } => "not_held",
            Self::Lost { .. } => "lost",
            Self::Backend(error) => error.code(),
        }
    }
}

/// The holder of a ticket claim as a reader sees it. The worker id is never included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HolderView {
    /// The decoded label, a plain label, or [`UNREADABLE_HOLDER`].
    pub holder: String,
    /// Whether the claim belongs to the worker that asked.
    pub mine: bool,
    pub claim_id: String,
    pub fencing_token: u64,
    pub expires_at: String,
    pub expires_at_ms: u64,
    pub guarantee: Guarantee,
}

/// One provider ticket's process claim as this machine sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketClaimStatus {
    pub connection_id: String,
    pub native_id: String,
    pub configuration: String,
    pub holder: Option<HolderView>,
    /// The claim was granted while the backend could not be reached. It is advisory
    /// until a renew confirms it.
    pub provisional: bool,
    /// A provisional claim that lost to another holder: the holder it lost to.
    pub conflict: Option<String>,
    /// True only for a live, exclusive, confirmed claim with no conflict.
    pub automatic_handoff_safe: bool,
}

/// What this machine keeps for one of its claims.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    schema: u32,
    configuration: String,
    connection_id: String,
    native_id: String,
    worker: String,
    claim_id: String,
    renewal_token: hotsheet_sync::secret::SecretString,
    #[serde(default)]
    provisional: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conflict: Option<String>,
    /// HS2-JZ7RG9: another holder now has this claim's ticket. Kept until the worker
    /// renews or releases, so the loss can be told to its session once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lost_to: Option<LostTo>,
}

/// Who took a claim this machine held, and whether its worker has been told.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct LostTo {
    holder: String,
    claim_id: String,
    #[serde(default)]
    notified: bool,
}

/// HS2-JZ7RG9: a claim this machine held on a provider ticket that another holder now
/// has. The worker is the losing session's claim worker id; it is matched against live
/// sessions on this machine and never sent to the claim backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessClaimLoss {
    pub connection_id: String,
    pub native_id: String,
    pub configuration: String,
    pub worker: String,
    /// The readable label of the holder that has the ticket now, or [`UNREADABLE_HOLDER`].
    pub holder: String,
    /// The lost claim was provisional, so it is now a recorded conflict that blocks
    /// handoff until it is released.
    pub conflict: bool,
}

/// HS2-JZ7RG9: one lost provider claim as a CLI or MCP worker reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessClaimNotice {
    #[serde(flatten)]
    pub loss: ProcessClaimLoss,
    pub message: String,
}

/// The words a losing session is told: the same text reaches a live terminal and an MCP
/// notice (the provider counterpart of `claim_gate::conflict_message`).
pub fn loss_message(loss: &ProcessClaimLoss) -> String {
    let target = describe(&loss.connection_id, &loss.native_id);
    let next = if loss.conflict {
        format!(
            "Your provisional claim is now a conflict: release it with `hotsheet-cli release {native} --connection {connection}` before claiming again.",
            native = loss.native_id,
            connection = loss.connection_id,
        )
    } else {
        "Take other work.".to_owned()
    };
    format!(
        "Hot Sheet: your claim on {target} was lost. Another holder has it now ({holder}). Stop work on {target} now and set down anything you started for it. {next} `hotsheet-cli resource source status {connection} {native}` names the current holder.",
        holder = loss.holder,
        connection = loss.connection_id,
        native = loss.native_id,
    )
}

/// The resource that holds the process claim of `(connection_id, native_id)`.
///
/// The namespace is `tickets.<connection>` when the connection id is a valid namespace,
/// and `tickets-h.<digest>` otherwise. The resource is the native id when it is a valid
/// resource name not starting with `x.`, and `x.<digest>` otherwise. The two forms
/// never collide.
pub fn ticket_resource(connection_id: &str, native_id: &str) -> Result<ResourceRef, ClaimError> {
    if connection_id.is_empty() || native_id.is_empty() {
        return Err(ClaimError::Invalid(
            "a ticket claim needs a connection id and a native id".into(),
        ));
    }
    let namespace = Namespace::parse(&format!("tickets.{connection_id}"))
        .or_else(|_| Namespace::parse(&format!("tickets-h.{}", digest_hex(connection_id, 16))))?;
    if !native_id.starts_with("x.")
        && let Ok(target) = ResourceRef::new(namespace.clone(), native_id)
    {
        return Ok(target);
    }
    ResourceRef::new(namespace, &format!("x.{}", digest_hex(native_id, 32)))
}

fn digest_hex(text: &str, len: usize) -> String {
    let hash = digest::digest(&digest::SHA256, text.as_bytes());
    let mut out = hex(hash.as_ref());
    out.truncate(len);
    out
}

/// The ticket-claim workflow every surface shares.
#[derive(Clone)]
pub struct TicketClaims {
    tokens: PathBuf,
    resolve: Arc<Resolver>,
    focus_context: Option<(PathBuf, Option<PathBuf>)>,
}

impl std::fmt::Debug for TicketClaims {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TicketClaims")
            .field("tokens", &self.tokens)
            .finish_non_exhaustive()
    }
}

impl TicketClaims {
    /// Resolve bindings from the machine registry under `home` and, when given, the
    /// project's registry. The project's binding wins.
    pub fn open(home: &Path, project: Option<&Path>) -> Self {
        let registry_home = home.to_path_buf();
        let project = project.map(Path::to_path_buf);
        let resolver_project = project.clone();
        let mut claims = Self::with_resolver(
            home,
            Arc::new(move |connection: &str| {
                bound_source(&registry_home, resolver_project.as_deref(), connection)
            }),
        );
        claims.focus_context = Some((home.to_path_buf(), project));
        claims
    }

    /// A workflow over an injected resolver (tests and embedders).
    pub fn with_resolver(home: &Path, resolve: Arc<Resolver>) -> Self {
        Self {
            tokens: home.join(LOCAL_ROOT_DIR).join(TOKENS_DIR),
            resolve,
            focus_context: None,
        }
    }

    /// External providers cannot currently prove membership in the project's milestone
    /// registry. Refuse work admission before provider reads or backend acquisition.
    pub fn require_focus_support(&self, connection: &str) -> Result<(), TicketClaimError> {
        let Some((home, project)) = &self.focus_context else {
            return Ok(());
        };
        let refusal = |reason| TicketClaimError::MilestoneFocus {
            connection: connection.to_owned(),
            reason,
        };
        let registry =
            hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"));
        let checkouts = registry
            .list()
            .map_err(|error| refusal(error.to_string()))?;
        let mut policies = checkouts
            .iter()
            .filter(|checkout| {
                project.as_ref().map_or_else(
                    || checkout.source(connection).is_some(),
                    |project| Path::new(&checkout.root) == project,
                )
            })
            .map(|checkout| checkout.settings().milestone_focus());
        let fallback = project.as_ref().filter(|project| {
            !checkouts
                .iter()
                .any(|checkout| Path::new(&checkout.root) == *project)
        });
        if let Some(project) = fallback {
            let policy = hotsheet_ticketing::Settings::for_project(project)
                .milestone_focus()
                .map_err(|error| refusal(error.to_string()))?;
            if policy.restricted() {
                return Err(refusal(
                    "provider milestone membership is unsupported".into(),
                ));
            }
        }
        if policies
            .try_fold(false, |restricted, policy| {
                policy.map(|policy| restricted || policy.restricted())
            })
            .map_err(|error| refusal(error.to_string()))?
        {
            return Err(refusal(
                "provider milestone membership is unsupported".into(),
            ));
        }
        Ok(())
    }

    /// The connection's bound backend, or `None` when it is unbound.
    pub fn bound(&self, connection_id: &str) -> Result<Option<BoundSource>, ClaimError> {
        (self.resolve)(connection_id)
    }

    fn require(&self, connection_id: &str) -> Result<BoundSource, TicketClaimError> {
        self.bound(connection_id)?
            .ok_or_else(|| TicketClaimError::Unsupported {
                connection: connection_id.to_owned(),
            })
    }

    /// Claim `(connection_id, native_id)` for `worker` for `lease`. A claim this worker
    /// already holds from this machine is renewed instead.
    pub fn claim(
        &self,
        connection_id: &str,
        native_id: &str,
        worker: &str,
        label: Option<&str>,
        lease: Duration,
    ) -> Result<TicketClaimStatus, TicketClaimError> {
        let bound = self.require(connection_id)?;
        let target = ticket_resource(connection_id, native_id)?;
        if let Some(record) = self.load(&bound, connection_id, native_id, worker)? {
            if let Some(conflict) = record.conflict {
                return Err(TicketClaimError::Conflict {
                    target: describe(connection_id, native_id),
                    conflict,
                });
            }
            match self.renew_record(&bound, &target, record, worker, lease) {
                Err(TicketClaimError::Lost { .. }) => {}
                other => return other,
            }
        }
        self.require_focus_support(connection_id)?;
        let codecs = holder_codecs(&bound)?;
        let label = label.filter(|l| !l.trim().is_empty()).unwrap_or(worker);
        let metadata = holder_metadata(codecs.as_ref(), worker, label)?;
        let grant = match bound
            .backend
            .acquire(&target, &AcquireRequest::new(lease).with_metadata(metadata))
        {
            Ok(grant) => grant,
            Err(ClaimError::HeldBy { holder }) => {
                return Err(TicketClaimError::Held {
                    target: describe(connection_id, native_id),
                    holder: Box::new(view(codecs.as_ref(), &holder, Some(worker))),
                });
            }
            Err(error) => return Err(error.into()),
        };
        let provisional = is_provisional(&bound, &grant.claim);
        let record = Record {
            schema: RECORD_SCHEMA,
            configuration: bound.configuration.clone(),
            connection_id: connection_id.to_owned(),
            native_id: native_id.to_owned(),
            worker: worker.to_owned(),
            claim_id: grant.claim.claim_id.clone(),
            renewal_token: grant.renewal_token.clone(),
            provisional,
            conflict: None,
            lost_to: None,
        };
        if let Err(error) = self.save(&record) {
            // Without its token the claim could neither be renewed nor released; give
            // it back rather than strand it until it lapses.
            let _ = bound.backend.release(grant.renewal_token.expose());
            return Err(error.into());
        }
        Ok(self.status_of(
            &bound,
            connection_id,
            native_id,
            &grant.claim,
            worker,
            &record,
        ))
    }

    /// HS2-GSAA65: whether `worker` already holds the ticket's live claim from this machine,
    /// or keeps a recorded conflict on it. `claim-next` skips such a ticket, as Git
    /// `claim-next` skips a ticket its worker already holds. A record whose live holder
    /// cannot be read is treated as held: the next acquire reports the backend's state.
    pub(crate) fn holds(
        &self,
        connection_id: &str,
        native_id: &str,
        worker: &str,
    ) -> Result<bool, TicketClaimError> {
        let bound = self.require(connection_id)?;
        let Some(record) = self.load(&bound, connection_id, native_id, worker)? else {
            return Ok(false);
        };
        if record.conflict.is_some() {
            return Ok(true);
        }
        let target = ticket_resource(connection_id, native_id)?;
        Ok(match bound.backend.get(&target) {
            Ok(live) => live.is_some_and(|claim| claim.claim_id == record.claim_id),
            Err(_) => true,
        })
    }

    /// Renew `worker`'s claim from this machine for `lease`. A provisional claim is
    /// reconciled here; one that lost on reconnect becomes a recorded conflict.
    pub fn renew(
        &self,
        connection_id: &str,
        native_id: &str,
        worker: &str,
        lease: Duration,
    ) -> Result<TicketClaimStatus, TicketClaimError> {
        let bound = self.require(connection_id)?;
        let target = ticket_resource(connection_id, native_id)?;
        let record = self
            .load(&bound, connection_id, native_id, worker)?
            .ok_or_else(|| TicketClaimError::NotHeld {
                target: describe(connection_id, native_id),
                worker: worker.to_owned(),
            })?;
        if let Some(conflict) = record.conflict {
            return Err(TicketClaimError::Conflict {
                target: describe(connection_id, native_id),
                conflict,
            });
        }
        self.renew_record(&bound, &target, record, worker, lease)
    }

    fn renew_record(
        &self,
        bound: &BoundSource,
        target: &ResourceRef,
        mut record: Record,
        worker: &str,
        lease: Duration,
    ) -> Result<TicketClaimStatus, TicketClaimError> {
        let (connection_id, native_id) = (record.connection_id.clone(), record.native_id.clone());
        match bound.backend.renew(record.renewal_token.expose(), lease) {
            Ok(claim) => {
                record.provisional = is_provisional(bound, &claim);
                record.claim_id.clone_from(&claim.claim_id);
                self.save(&record)?;
                Ok(self.status_of(bound, &connection_id, &native_id, &claim, worker, &record))
            }
            Err(error @ (ClaimError::HeldBy { .. } | ClaimError::NotHolder)) => {
                let codecs = holder_codecs(bound).ok().flatten();
                let holder = match error.holder() {
                    Some(holder) => Some(holder.clone()),
                    None => bound.backend.get(target).ok().flatten(),
                };
                let name = holder.map_or_else(
                    || "another holder".to_owned(),
                    |claim| view(codecs.as_ref(), &claim, Some(worker)).holder,
                );
                if record.provisional {
                    record.conflict = Some(name.clone());
                    self.save(&record)?;
                    return Err(TicketClaimError::Conflict {
                        target: describe(&connection_id, &native_id),
                        conflict: name,
                    });
                }
                self.remove(&record)?;
                Err(TicketClaimError::Lost {
                    target: describe(&connection_id, &native_id),
                    reason: format!("now held by {name}"),
                })
            }
            Err(error @ (ClaimError::Expired | ClaimError::TokenInvalid)) => {
                self.remove(&record)?;
                Err(TicketClaimError::Lost {
                    target: describe(&connection_id, &native_id),
                    reason: error.to_string(),
                })
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Release `worker`'s claim from this machine. A claim that already lapsed, was
    /// replaced, or conflicted is cleaned up too. Releasing nothing is not an error, so
    /// the call is idempotent; it reports whether a live claim ended.
    pub fn release(
        &self,
        connection_id: &str,
        native_id: &str,
        worker: &str,
    ) -> Result<bool, TicketClaimError> {
        let bound = self.require(connection_id)?;
        ticket_resource(connection_id, native_id)?;
        let Some(record) = self.load(&bound, connection_id, native_id, worker)? else {
            return Ok(false);
        };
        let ended = match bound.backend.release(record.renewal_token.expose()) {
            Ok(_) => record.conflict.is_none(),
            Err(ClaimError::Expired | ClaimError::NotHolder | ClaimError::TokenInvalid) => false,
            Err(error) => return Err(error.into()),
        };
        self.remove(&record)?;
        Ok(ended)
    }

    /// HS2-SFQ7C0: every live process claim on the connection's tickets, as backend
    /// targets (`<namespace>/<resource>`). A coordinator refuses `drained` while any
    /// remains. An unbound connection is unsupported, never an empty list.
    pub fn live_targets(&self, connection_id: &str) -> Result<Vec<String>, TicketClaimError> {
        let bound = self.require(connection_id)?;
        let namespace = ticket_resource(connection_id, "probe")?.namespace().clone();
        Ok(bound
            .backend
            .list(&namespace)?
            .iter()
            .map(crate::model::Claim::target)
            .collect())
    }

    /// The ticket's claim as this machine sees it. `worker` marks the caller's own claim
    /// and surfaces its local provisional or conflict state.
    pub fn status(
        &self,
        connection_id: &str,
        native_id: &str,
        worker: Option<&str>,
    ) -> Result<TicketClaimStatus, TicketClaimError> {
        let bound = self.require(connection_id)?;
        let target = ticket_resource(connection_id, native_id)?;
        let codecs = holder_codecs(&bound).ok().flatten();
        let record = match worker {
            Some(worker) => self.load(&bound, connection_id, native_id, worker)?,
            None => None,
        };
        let live = bound.backend.get(&target)?;
        let holder = live
            .as_ref()
            .map(|claim| view(codecs.as_ref(), claim, worker));
        let provisional = record.as_ref().is_some_and(|r| r.provisional)
            || live.as_ref().is_some_and(|c| is_provisional(&bound, c));
        let conflict = record.and_then(|r| r.conflict);
        Ok(TicketClaimStatus {
            connection_id: connection_id.to_owned(),
            native_id: native_id.to_owned(),
            configuration: bound.configuration,
            automatic_handoff_safe: holder.as_ref().is_some_and(|h| {
                h.guarantee == Guarantee::ExclusiveWithFencing && !provisional && conflict.is_none()
            }),
            holder,
            provisional,
            conflict,
        })
    }

    fn status_of(
        &self,
        bound: &BoundSource,
        connection_id: &str,
        native_id: &str,
        claim: &Claim,
        worker: &str,
        record: &Record,
    ) -> TicketClaimStatus {
        let codecs = holder_codecs(bound).ok().flatten();
        let holder = view(codecs.as_ref(), claim, Some(worker));
        TicketClaimStatus {
            connection_id: connection_id.to_owned(),
            native_id: native_id.to_owned(),
            configuration: bound.configuration.clone(),
            automatic_handoff_safe: holder.guarantee == Guarantee::ExclusiveWithFencing
                && !record.provisional
                && record.conflict.is_none(),
            holder: Some(holder),
            provisional: record.provisional,
            conflict: record.conflict.clone(),
        }
    }

    fn path(
        &self,
        configuration: &str,
        connection_id: &str,
        native_id: &str,
        worker: &str,
    ) -> PathBuf {
        let key = format!("{configuration}\0{connection_id}\0{native_id}\0{worker}");
        self.tokens.join(format!("{}.json", digest_hex(&key, 32)))
    }

    fn load(
        &self,
        bound: &BoundSource,
        connection_id: &str,
        native_id: &str,
        worker: &str,
    ) -> Result<Option<Record>, ClaimError> {
        let path = self.path(&bound.configuration, connection_id, native_id, worker);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let record: Record = serde_json::from_str(&text).map_err(|_| ClaimError::Corrupt)?;
        if record.schema != RECORD_SCHEMA
            || record.configuration != bound.configuration
            || record.connection_id != connection_id
            || record.native_id != native_id
            || record.worker != worker
        {
            return Err(ClaimError::Corrupt);
        }
        Ok(Some(record))
    }

    fn save(&self, record: &Record) -> Result<(), ClaimError> {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&self.tokens)?;
        let bytes = serde_json::to_vec_pretty(record).map_err(|_| ClaimError::Corrupt)?;
        let mut staged = tempfile::Builder::new()
            .prefix(".claim-")
            .suffix(".tmp")
            .tempfile_in(&self.tokens)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            staged
                .as_file()
                .set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        staged.write_all(&bytes)?;
        staged.as_file().sync_all()?;
        let path = self.path(
            &record.configuration,
            &record.connection_id,
            &record.native_id,
            &record.worker,
        );
        hotsheet_sync::files::persist(staged, path).map_err(ClaimError::Storage)?;
        Ok(())
    }

    fn remove(&self, record: &Record) -> Result<(), ClaimError> {
        let path = self.path(
            &record.configuration,
            &record.connection_id,
            &record.native_id,
            &record.worker,
        );
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

/// HS2-JZ7RG9: detecting and telling lost claims.
impl TicketClaims {
    /// Compare this machine's claims on `(connection_id, native_id)` with the ticket's live
    /// holder. Each claim another holder now has is recorded as lost; a provisional one also
    /// becomes the recorded conflict. Returns the losses found by this call. A loss stays
    /// pending (see [`Self::pending_losses`]) until it is acknowledged.
    pub fn reconcile(
        &self,
        connection_id: &str,
        native_id: &str,
    ) -> Result<Vec<ProcessClaimLoss>, TicketClaimError> {
        let bound = self.require(connection_id)?;
        let target = ticket_resource(connection_id, native_id)?;
        let mine: Vec<Record> = self
            .records()?
            .into_iter()
            .filter(|record| {
                record.configuration == bound.configuration
                    && record.connection_id == connection_id
                    && record.native_id == native_id
                    && record.conflict.is_none()
                    && record.lost_to.is_none()
            })
            .collect();
        if mine.is_empty() {
            return Ok(Vec::new());
        }
        let Some(live) = bound.backend.get(&target)? else {
            // A lapsed claim with no new holder is not a loss to tell; its next renew
            // reports it.
            return Ok(Vec::new());
        };
        let codecs = holder_codecs(&bound).ok().flatten();
        let mut losses = Vec::new();
        for mut record in mine {
            if record.claim_id == live.claim_id {
                continue;
            }
            let holder = view(codecs.as_ref(), &live, Some(&record.worker)).holder;
            if record.provisional {
                record.conflict = Some(holder.clone());
            }
            record.lost_to = Some(LostTo {
                holder,
                claim_id: live.claim_id.clone(),
                notified: false,
            });
            self.save(&record)?;
            losses.push(loss_of(&record));
        }
        Ok(losses)
    }

    /// Every loss on this machine that no session has been told yet.
    pub fn pending_losses(&self) -> Result<Vec<ProcessClaimLoss>, ClaimError> {
        Ok(self
            .records()?
            .iter()
            .filter(|record| record.lost_to.as_ref().is_some_and(|lost| !lost.notified))
            .map(loss_of)
            .collect())
    }

    /// Mark `losses` told, so each is delivered once. A record that changed meanwhile
    /// (released, or claimed again) is left alone.
    pub fn acknowledge(&self, losses: &[ProcessClaimLoss]) -> Result<(), ClaimError> {
        for loss in losses {
            let path = self.path(
                &loss.configuration,
                &loss.connection_id,
                &loss.native_id,
                &loss.worker,
            );
            let Some(mut record) = read_record(&path)? else {
                continue;
            };
            if let Some(lost) = record.lost_to.as_mut()
                && !lost.notified
            {
                lost.notified = true;
                self.save(&record)?;
            }
        }
        Ok(())
    }

    /// The pending losses of `workers`, acknowledged: an MCP worker without a live
    /// terminal reads each once (the provider counterpart of HS2-0M383C).
    pub fn take_notices(&self, workers: &[&str]) -> Result<Vec<ProcessClaimNotice>, ClaimError> {
        let mine: Vec<ProcessClaimLoss> = self
            .pending_losses()?
            .into_iter()
            .filter(|loss| workers.contains(&loss.worker.as_str()))
            .collect();
        self.acknowledge(&mine)?;
        Ok(mine
            .into_iter()
            .map(|loss| ProcessClaimNotice {
                message: loss_message(&loss),
                loss,
            })
            .collect())
    }

    /// Every readable claim record on this machine. Unreadable files are skipped: they
    /// belong to no session that could be told.
    fn records(&self) -> Result<Vec<Record>, ClaimError> {
        let entries = match fs::read_dir(&self.tokens) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut records = Vec::new();
        for entry in entries {
            let path = entry?.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            if let Ok(Some(record)) = read_record(&path) {
                records.push(record);
            }
        }
        Ok(records)
    }
}

/// HS2-T0ENZG: one provider ticket's process claim as a ticket view shows it. It carries
/// no worker id of the live holder and no token.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketClaimDisplay {
    /// The live holder's readable label, or [`UNREADABLE_HOLDER`]; `None` without a live
    /// claim.
    pub holder: Option<String>,
    /// The live claim's expiry on the backend's clock (RFC 3339).
    pub expires_at: Option<String>,
    /// The live claim is provisional: it is never shown as exclusive.
    pub provisional: bool,
    /// A claim this machine held on the ticket that another holder took: a recorded
    /// conflict, or a loss its session has not been told yet.
    pub lost: Option<TicketClaimLossDisplay>,
}

/// HS2-T0ENZG: the losing side of [`TicketClaimDisplay::lost`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketClaimLossDisplay {
    /// This machine's worker whose claim was taken.
    pub worker: String,
    /// The readable holder that took it, or [`UNREADABLE_HOLDER`].
    pub holder: String,
    /// When the taking claim was granted, when it is still the live claim; empty otherwise.
    pub detected_at: String,
}

/// HS2-T0ENZG: reading claims for the web ticket views.
impl TicketClaims {
    /// The process claims of `native_ids` under `connection_id`, for ticket lists and
    /// details. `None` when the connection is unbound. The live claims come from one
    /// `list` of the connection's namespace and the losses and provisional state from one
    /// read of this machine's claim records. When the backend cannot list (a Git-ref
    /// remote that is offline), only the tickets this machine holds records for are read
    /// one by one, so a provisional claim still shows. Tickets with nothing to show are
    /// left out. Nothing is written: losses are found by the claim routes' reconcile.
    pub fn display(
        &self,
        connection_id: &str,
        native_ids: &[&str],
    ) -> Result<Option<BTreeMap<String, TicketClaimDisplay>>, ClaimError> {
        let Some(bound) = self.bound(connection_id)? else {
            return Ok(None);
        };
        let mut targets: BTreeMap<String, (String, ResourceRef)> = BTreeMap::new();
        for native in native_ids {
            if let Ok(target) = ticket_resource(connection_id, native) {
                targets.insert(target.resource().to_owned(), ((*native).to_owned(), target));
            }
        }
        let records: Vec<Record> = self
            .records()?
            .into_iter()
            .filter(|record| {
                record.configuration == bound.configuration
                    && record.connection_id == connection_id
                    && targets
                        .values()
                        .any(|(native, _)| *native == record.native_id)
            })
            .collect();
        let Some((_, first)) = targets.values().next() else {
            return Ok(Some(BTreeMap::new()));
        };
        let live: Vec<Claim> = match bound.backend.list(first.namespace()) {
            Ok(claims) => claims,
            Err(error) if records.is_empty() => return Err(error),
            Err(_) => {
                let mut claims = Vec::new();
                for (native, target) in targets.values() {
                    if records.iter().any(|record| record.native_id == *native) {
                        claims.extend(bound.backend.get(target)?);
                    }
                }
                claims
            }
        };
        let codecs = holder_codecs(&bound).ok().flatten();
        let mut shown = BTreeMap::new();
        for claim in &live {
            let Some((native, _)) = targets.get(&claim.resource) else {
                continue;
            };
            let provisional = is_provisional(&bound, claim)
                || records.iter().any(|record| {
                    record.native_id == *native
                        && record.claim_id == claim.claim_id
                        && record.provisional
                });
            shown.insert(
                native.clone(),
                TicketClaimDisplay {
                    holder: Some(view(codecs.as_ref(), claim, None).holder),
                    expires_at: Some(claim.expires_at.clone()),
                    provisional,
                    lost: None,
                },
            );
        }
        for record in &records {
            let holder = match (&record.conflict, &record.lost_to) {
                (Some(conflict), _) => conflict.clone(),
                (None, Some(lost)) if !lost.notified => lost.holder.clone(),
                _ => continue,
            };
            let entry: &mut TicketClaimDisplay = shown.entry(record.native_id.clone()).or_default();
            if entry.lost.is_some() {
                continue;
            }
            let detected_at = live
                .iter()
                .find(|claim| {
                    claim.claim_id != record.claim_id
                        && targets
                            .get(&claim.resource)
                            .is_some_and(|(native, _)| *native == record.native_id)
                })
                .map(|claim| crate::model::rfc3339(claim.acquired_at_ms))
                .unwrap_or_default();
            entry.lost = Some(TicketClaimLossDisplay {
                worker: record.worker.clone(),
                holder,
                detected_at,
            });
        }
        Ok(Some(shown))
    }
}

fn read_record(path: &Path) -> Result<Option<Record>, ClaimError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let record: Record = serde_json::from_str(&text).map_err(|_| ClaimError::Corrupt)?;
    Ok((record.schema == RECORD_SCHEMA).then_some(record))
}

fn loss_of(record: &Record) -> ProcessClaimLoss {
    ProcessClaimLoss {
        connection_id: record.connection_id.clone(),
        native_id: record.native_id.clone(),
        configuration: record.configuration.clone(),
        worker: record.worker.clone(),
        holder: record
            .lost_to
            .as_ref()
            .map_or_else(|| UNREADABLE_HOLDER.to_owned(), |lost| lost.holder.clone()),
        conflict: record.conflict.is_some(),
    }
}

fn describe(connection_id: &str, native_id: &str) -> String {
    format!("{connection_id}/{native_id}")
}

/// Advisory grants from a backend that promises exclusivity are provisional.
fn is_provisional(bound: &BoundSource, claim: &Claim) -> bool {
    claim.guarantee == Guarantee::AdvisoryOnly
        && bound.backend.capabilities().guarantee == Guarantee::ExclusiveWithFencing
}

/// The codecs that encode holder fields, or `None` when they are written plain.
fn holder_codecs(bound: &BoundSource) -> Result<Option<MetadataCodecs>, ClaimError> {
    match (bound.keying, bound.backend.codecs()) {
        (_, Ok(codecs)) => Ok(Some(codecs)),
        (HolderKeying::Plain, Err(_)) => Ok(None),
        (HolderKeying::Required, Err(error)) => Err(error),
    }
}

fn holder_metadata(
    codecs: Option<&MetadataCodecs>,
    worker: &str,
    label: &str,
) -> Result<std::collections::BTreeMap<String, String>, ClaimError> {
    let mut metadata = std::collections::BTreeMap::new();
    let (worker, label) = match codecs {
        Some(codecs) => (
            codecs.encode(MetadataCodec::HmacSha256, worker)?,
            codecs.encode(MetadataCodec::EncV1, label)?,
        ),
        None => (
            format!("{}{worker}", crate::codec::PLAIN_PREFIX),
            format!("{}{label}", crate::codec::PLAIN_PREFIX),
        ),
    };
    metadata.insert(WORKER_KEY.to_owned(), worker);
    metadata.insert(LABEL_KEY.to_owned(), label);
    Ok(metadata)
}

/// A claim's holder for people: the decrypted or plain label, else
/// [`UNREADABLE_HOLDER`]. `worker` marks the caller's own claim.
fn view(codecs: Option<&MetadataCodecs>, claim: &Claim, worker: Option<&str>) -> HolderView {
    let label = claim.metadata.get(LABEL_KEY).map(|stored| match codecs {
        Some(codecs) => codecs.decode(stored).ok(),
        None => stored
            .strip_prefix(crate::codec::PLAIN_PREFIX)
            .map(|text| MetadataValue::Plain(text.to_owned())),
    });
    let holder = match label.flatten() {
        Some(MetadataValue::Decrypted(text) | MetadataValue::Plain(text)) => text,
        _ => UNREADABLE_HOLDER.to_owned(),
    };
    let mine = match (worker, claim.metadata.get(WORKER_KEY)) {
        (Some(worker), Some(stored)) => match codecs {
            Some(codecs) if stored.starts_with(crate::codec::HMAC_PREFIX) => {
                codecs.hmac_matches(stored, worker)
            }
            _ => stored.strip_prefix(crate::codec::PLAIN_PREFIX) == Some(worker),
        },
        _ => false,
    };
    HolderView {
        holder,
        mine,
        claim_id: claim.claim_id.clone(),
        fencing_token: claim.fencing_token,
        expires_at: claim.expires_at.clone(),
        expires_at_ms: claim.expires_at_ms,
        guarantee: claim.guarantee,
    }
}

/// The bound backend of `connection_id` from the registries under `home` (and
/// `project`). Every backend kind serves provider tickets.
pub fn bound_source(
    home: &Path,
    project: Option<&Path>,
    connection_id: &str,
) -> Result<Option<BoundSource>, ClaimError> {
    bound_source_for(home, project, &[connection_id.to_owned()])
}

/// [`bound_source`] for the first of several source keys that is bound (HS2-VPZGJK: a Git
/// store answers to its `store:<instanceId>` and its connection id).
pub fn bound_source_for(
    home: &Path,
    project: Option<&Path>,
    sources: &[String],
) -> Result<Option<BoundSource>, ClaimError> {
    let registries = Registries::load(home, project).map_err(registry_error)?;
    let Some(resolved) = registries.source(sources).map_err(registry_error)? else {
        return Ok(None);
    };
    let keying = if resolved.configuration.credential.is_some()
        || resolved.configuration.kind == BackendKind::Local
    {
        HolderKeying::Required
    } else {
        HolderKeying::Plain
    };
    Ok(Some(BoundSource {
        configuration: resolved.configuration.id.clone(),
        binding_scope: resolved.binding_scope,
        offline: resolved.configuration.offline,
        keying,
        backend: backend_for(home, &resolved)?,
    }))
}

#[cfg(test)]
#[path = "ticket_claims_tests.rs"]
mod tests;
