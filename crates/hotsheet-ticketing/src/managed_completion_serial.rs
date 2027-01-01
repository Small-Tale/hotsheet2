//! Ticket-side preparation for managed serial completion. Publication evidence is
//! resolved by the eventual serial adapter before it can reserve or finalize.

use std::path::Path;

use hotsheet_model::{
    ProjectTicketRef, StartedPhase, Status, Ticket, Timestamp, Ulid, to_file_string,
};
use hotsheet_sync::paths::canonicalize;
use serde::{Deserialize, Serialize};

use super::admission::{AdmissionRequest, ClaimCheck, CompletionAdmission, admission_ref};
use super::{
    CompletionError, CompletionReceipt, CompletionRequest, CompletionReservation, CompletionStore,
    GithubCodeOrigin, GithubRun, OwnerState, PairedOwnerObservation, PublicationCheck, publication,
    reservation_ref, stdout, valid_oid,
};
use crate::actor::{self, MutationActor};
use crate::checkouts::Checkout;
use crate::claim_gate::{TicketGate, attempt_id};
use crate::distclaim::git_stdin;
use crate::gitref_cas::{COMPLETION_RESERVATION_KEY, GitRefCas, RefMarker, millis};
use crate::provider_kind::ProviderIdentity;
use crate::store::SHARD_ID_SUFFIX_2;
use crate::{ManagedCompletionMode, STORE_METADATA_FILE, STORE_SCHEMA_VERSION, StoreMetadata, ops};

#[derive(Debug, thiserror::Error)]
pub enum SerialCompletionError {
    #[error(
        "managed completion requires the exact registered canonical Git store and shared claim gate"
    )]
    Binding,
    #[error(transparent)]
    Completion(#[from] CompletionError),
    #[error(transparent)]
    Confidence(#[from] actor::RuleViolation),
    #[error(
        "the verified publication does not match the reviewed operation, source, and canonical ticket branch"
    )]
    Evidence,
    #[error(
        "fresh managed completion requires a reviewed GitHub.com source for the code repository"
    )]
    ProviderBinding,
    #[error("the reviewed GitHub.com credential or exact CI run is unavailable")]
    ProviderUnavailable,
    #[error("the paired acquisition is beyond the bounded code-owner history")]
    ReadyHistoryLimit,
    /// HS2-09V69C: the code origin still names the acquisition's predecessor, so the acquisition
    /// was never published. Its bytes lived only in the issuer's checkout; the Pending fence stays
    /// terminal until an operator recovers it (docs/34-development-strategies.md).
    #[error(
        "the paired acquisition was never published: the code origin still names its predecessor, so the pending owner stays fenced until an operator recovers it"
    )]
    UnpublishedAcquisition,
    #[error("managed owner transfer requires the installed code pre-push hook")]
    TransferHook,
}

/// Candidate Git objects only. These values do not prove reviewed code publication or CI.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct PreparedTicketCommit {
    pub ticket: Ulid,
    pub branch_base: String,
    pub completed_ticket: String,
    pub claim: String,
}

/// A durable receipt can remain valid history after the canonical ticket reopens.
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiptCycle {
    Current(CompletionReceipt),
    Historical(CompletionReceipt),
}

impl ReceiptCycle {
    fn receipt(&self) -> &CompletionReceipt {
        match self {
            Self::Current(receipt) | Self::Historical(receipt) => receipt,
        }
    }
}

/// Why batch replay refuses an operation's receipt (HS2-Z24GMK). Each is typed so an
/// integrator that moved hosts never marks a member done from an unverified record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptRefusal {
    /// A receipt, reservation or publication evidence record fails verification or names
    /// another operation, ticket, store or branch.
    #[error("the completion receipt or a record it names fails verification")]
    Tampered,
    /// The receipt exists but the reservation or an object it names is missing.
    #[error("the completion receipt exists but its reservation is missing")]
    Incomplete,
    /// The ticket remote could not confirm the records.
    #[error("the ticket remote cannot confirm the completion receipt")]
    Unreachable,
}

impl ReceiptRefusal {
    fn from_completion(error: CompletionError) -> Self {
        match error {
            CompletionError::RemoteUnconfirmed => Self::Unreachable,
            CompletionError::MissingReservation => Self::Incomplete,
            _ => Self::Tampered,
        }
    }

    fn from_serial(error: SerialCompletionError) -> Self {
        match error {
            SerialCompletionError::Completion(error) => Self::from_completion(error),
            _ => Self::Tampered,
        }
    }
}

/// A receipt batch replay verified (HS2-Z24GMK): the identifiers replay compares with the
/// carried ledger, and whether the ticket is still in the completed cycle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReplayedReceipt {
    pub operation: Ulid,
    pub ticket: Ulid,
    pub code_head: String,
    pub current: bool,
}

/// Identifier-only result of the trusted reviewed code and CI verifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PublicationEvidence {
    pub version: u8,
    pub operation: Ulid,
    pub ticket: Ulid,
    pub store_instance: String,
    pub ticket_branch: String,
    pub ticket_base: String,
    pub code_repository: String,
    pub code_marker: String,
    pub code_head: String,
    pub intent: String,
    pub gate: PublicationRun,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PublicationRun {
    pub run_id: u64,
    pub attempt: u32,
    pub head: String,
}

/// Exact operation the reviewed operator is finalizing. The callback provides the
/// verified publication; untrusted request fields alone are never evidence.
pub struct SerialExecution<'a> {
    pub owner: Ulid,
    pub operation: Ulid,
    pub code_repository: &'a str,
    pub code_marker: &'a str,
    pub run_id: u64,
    pub run_attempt: u32,
    pub worker: &'a str,
    pub claim_attempt: Ulid,
    pub actor: &'a MutationActor,
}

#[derive(Debug, PartialEq, Eq)]
pub struct VerifiedCompletion {
    pub cycle: ReceiptCycle,
    pub publication: PublicationEvidence,
}

/// A ticket selected by exact identity from a reviewed checkout registration.
pub struct SerialCompletion<'a> {
    store: CompletionStore<'a>,
    gate: &'a TicketGate,
    ticket: Ulid,
    store_identity: &'a str,
    checkout_root: &'a str,
}

impl<'a> SerialCompletion<'a> {
    pub fn bind(
        checkout: &'a Checkout,
        qualified: &ProjectTicketRef,
        gate: &'a TicketGate,
        branch: &'a str,
    ) -> Result<Self, SerialCompletionError> {
        let binding = || SerialCompletionError::Binding;
        let source = checkout
            .source(&qualified.connection_id)
            .ok_or_else(binding)?;
        let store_identity = checkout
            .store_instance_ids
            .get(&qualified.connection_id)
            .ok_or_else(binding)?;
        let ticket = Ulid::from_string(&qualified.native_id).map_err(|_| binding())?;
        if checkout.id != qualified.project_id
            || qualified.native_id != ticket.to_string()
            || source.is_external_provider()
            || checkout
                .unverified_store_sources
                .contains_key(&qualified.connection_id)
            || canonicalize(Path::new(&source.locator)).map_err(|_| binding())?
                != canonicalize(gate.cas.repository()).map_err(|_| binding())?
        {
            return Err(binding());
        }
        Ok(Self {
            store: CompletionStore::new(&gate.cas, branch)?,
            gate,
            ticket,
            store_identity,
            checkout_root: &checkout.root,
        })
    }

    /// Begin a supervised transfer from the exact reviewed paired Ready marker.
    pub fn prepare_paired_handover(
        &self,
        code: &GithubCodeOrigin,
        repository_id: u64,
        operation: Ulid,
        ready: &str,
    ) -> Result<String, SerialCompletionError> {
        if !valid_oid(ready) {
            return Err(CompletionError::Invalid.into());
        }
        code.require_checkout_root(self.checkout_root)?;
        code.require_transfer_hook()?;
        self.current_ticket()?;
        let predecessor = self.store.read_owner(ready)?;
        if predecessor.state != OwnerState::Ready || predecessor.paired.is_none() {
            return Err(CompletionError::OwnerChanged.into());
        }
        let acquisition = code.prepared_acquisition(operation)?;
        self.store
            .prepare_paired_owner(code, repository_id, &acquisition, Some(ready))
    }

    /// Transfer the exact prepared acquisition and activate its paired ticket
    /// epoch. A confirmed transfer or activation can be observed on retry.
    pub fn finish_paired_handover(
        &self,
        code: &GithubCodeOrigin,
        repository_id: u64,
        operation: Ulid,
        pending: &str,
    ) -> Result<String, SerialCompletionError> {
        if !valid_oid(pending) {
            return Err(CompletionError::Invalid.into());
        }
        code.require_checkout_root(self.checkout_root)?;
        self.current_ticket()?;
        self.store
            .finish_paired_handover(code, repository_id, operation, pending)
    }

    /// Adopt the exact code acquisition already present on the reviewed origin.
    /// The authenticated identity read and the canonical ticket binding precede
    /// any ticket owner write. This operation never publishes a code ref.
    pub fn adopt_first_paired_owner(
        &self,
        code: &GithubCodeOrigin,
        repository_id: u64,
        operation: Ulid,
        reviewed_ticket_origin: &str,
        verify: impl FnOnce(&str) -> Result<super::GithubRepository, SerialCompletionError>,
    ) -> Result<String, SerialCompletionError> {
        code.require_checkout_root(self.checkout_root)?;
        let origin = self
            .store
            .capture_first_ticket_origin(reviewed_ticket_origin)?;
        let store = self.store.with_first_origin(&origin);
        store.require_first_canonical_branch()?;
        self.current_ticket_from(&store)?;
        code.verify_first_owner_repository(repository_id, verify)?;
        store.require_first_ticket_origin(reviewed_ticket_origin)?;
        store.require_first_canonical_branch()?;
        self.current_ticket_from(&store)?;
        store.adopt_first_owner(
            code,
            repository_id,
            operation,
            self.ticket,
            self.store_identity,
            reviewed_ticket_origin,
        )
    }

    /// Read the exact remote publication, immutable intent and provider verdict.
    /// This does not reserve the claim or change the ticket or either remote.
    pub fn verify_publication(
        &self,
        code: &GithubCodeOrigin,
        check: &PublicationCheck<'_>,
        provider: impl FnOnce(&str, u64) -> Result<GithubRun, SerialCompletionError>,
    ) -> Result<publication::VerifiedPublication, SerialCompletionError> {
        code.require_checkout_root(self.checkout_root)?;
        let (ticket_base, _) = self.current_ticket()?;
        publication::verify(
            &self.store,
            self.ticket,
            self.store_identity,
            &ticket_base,
            code,
            check,
            provider,
        )
    }

    /// Execute an already reviewed operation. Only a new admission needs the
    /// trusted verifier. An admitted reservation retains its immutable proof.
    pub fn finalize_verified(
        &self,
        operation: &SerialExecution<'_>,
        verify: impl FnOnce() -> Result<publication::VerifiedPublication, SerialCompletionError>,
        clock: impl Fn() -> Timestamp,
    ) -> Result<VerifiedCompletion, SerialCompletionError> {
        self.finalize_with_authority(operation, None, verify, clock, false)
    }

    /// Worker side of a batch handoff (HS2-H1CBM8): admit this ticket's completion while
    /// the exact claim attempt is live on the canonical ticket and the shared claim gate.
    /// Nothing is bound to an owner, base or publication. Replaying the same admission,
    /// including after the claim was released or expired, returns it without a write.
    pub fn admit_handoff(
        &self,
        worker: &str,
        claim_attempt: Ulid,
        operation: Ulid,
        now: &Timestamp,
    ) -> Result<CompletionAdmission, SerialCompletionError> {
        if let Some(admission) = self.admitted_handoff(worker, claim_attempt, operation)? {
            return Ok(admission);
        }
        let (_, ticket) = self.current_ticket()?;
        if ticket.status != Status::Started
            || ticket.completed_at.is_some()
            || ticket.verified_at.is_some()
            || now.instant().is_none()
        {
            return Err(CompletionError::Invalid.into());
        }
        if ticket.claimed_by.as_deref() != Some(worker)
            || attempt_id(&ticket, worker) != Some(claim_attempt)
        {
            return Err(CompletionError::ClaimChanged.into());
        }
        let (claim, _) = self
            .gate
            .cas
            .read(&GitRefCas::ticket_ref(&self.ticket))
            .map_err(|_| CompletionError::RemoteUnconfirmed)?
            .filter(|(_, marker)| {
                marker.claim_id == claim_attempt.to_string()
                    && self.gate.owns(&marker.worker, worker)
                    && marker.is_live(millis(now))
            })
            .ok_or(CompletionError::ClaimChanged)?;
        let request = AdmissionRequest {
            operation,
            ticket: self.ticket,
            claim,
        };
        Ok(self.store.admit(&request, || millis(now))?)
    }

    /// The remote admission of `operation` when it belongs to this ticket and the exact
    /// worker claim attempt (HS2-H1CBM8). The handoff command checks it after the release,
    /// so the pool never names an operation the ticket remote does not hold.
    pub fn admitted_handoff(
        &self,
        worker: &str,
        claim_attempt: Ulid,
        operation: Ulid,
    ) -> Result<Option<CompletionAdmission>, SerialCompletionError> {
        Ok(self
            .admission_entry(worker, claim_attempt, operation)?
            .map(|(_, admission)| admission))
    }

    fn admission_entry(
        &self,
        worker: &str,
        claim_attempt: Ulid,
        operation: Ulid,
    ) -> Result<Option<(String, CompletionAdmission)>, SerialCompletionError> {
        let Some((anchor, admission)) = self.store.admission(operation)? else {
            return Ok(None);
        };
        if admission.request.ticket != self.ticket {
            return Err(CompletionError::OperationConflict.into());
        }
        let admitted: RefMarker = self
            .store
            .read_marker(&admission_ref(operation), &admission.admitted_claim)?;
        if admitted.claim_id != claim_attempt.to_string()
            || !self.gate.owns(&admitted.worker, worker)
        {
            return Err(CompletionError::ClaimChanged.into());
        }
        Ok(Some((anchor, admission)))
    }

    /// Retire this ticket's admission when its member leaves batch integration
    /// (HS2-H1CBM8). The canonical branch is untouched; a reservation or receipt refuses.
    pub fn abandon_admitted(&self, operation: Ulid) -> Result<(), SerialCompletionError> {
        let (_, admission) = self
            .store
            .admission(operation)?
            .ok_or(CompletionError::MissingReservation)?;
        if admission.request.ticket != self.ticket {
            return Err(CompletionError::OperationConflict.into());
        }
        Ok(self.store.abandon_admission(operation)?)
    }

    /// [`Self::abandon_admitted`] for a paired coordination transition (HS2-K3D6CP): an
    /// admission that is already gone returns `false`, so replaying the transition repairs
    /// an abandonment the first attempt never reached. Another ticket's operation, a
    /// reservation or a receipt still refuses.
    pub fn abandon_admitted_if_present(
        &self,
        operation: Ulid,
    ) -> Result<bool, SerialCompletionError> {
        if self.store.admission(operation)?.is_none() {
            return Ok(false);
        }
        match self.abandon_admitted(operation) {
            Ok(()) => Ok(true),
            // A concurrent abandonment retired it between the read and the push.
            Err(SerialCompletionError::Completion(CompletionError::MissingReservation))
                if self.store.admission(operation)?.is_none() =>
            {
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    /// Finalize an admitted batch member at batch green or staged promotion (HS2-H1CBM8).
    /// The admitted claim identity stands in for the live lease and the canonical
    /// `claimed_by`, which the worker released at handoff. The candidate is prepared on
    /// the current canonical branch, so a member finalized after another one is rebuilt on
    /// the new tip. An existing reservation or receipt is finished or returned as recorded.
    pub fn finalize_admitted_verified(
        &self,
        operation: &SerialExecution<'_>,
        verify: impl FnOnce() -> Result<publication::VerifiedPublication, SerialCompletionError>,
        clock: impl Fn() -> Timestamp,
    ) -> Result<VerifiedCompletion, SerialCompletionError> {
        self.finalize_with_authority(operation, None, verify, clock, true)
    }

    /// [`Self::finalize_admitted_verified`] under a paired owner: the paired Ready
    /// observation authorizes the admitted reservation, as for a serial paired operation.
    pub fn finalize_admitted_paired_verified(
        &self,
        code: &GithubCodeOrigin,
        operation: &SerialExecution<'_>,
        verify: impl FnOnce() -> Result<publication::VerifiedPublication, SerialCompletionError>,
        clock: impl Fn() -> Timestamp,
    ) -> Result<VerifiedCompletion, SerialCompletionError> {
        code.require_checkout_root(self.checkout_root)?;
        self.finalize_with_authority(operation, Some(code), verify, clock, true)
    }

    /// Execute an exact paired operation with the locally held code authority.
    /// The caller's owner ID correlates the operation and cannot grant authority.
    pub fn finalize_paired_verified(
        &self,
        code: &GithubCodeOrigin,
        operation: &SerialExecution<'_>,
        verify: impl FnOnce() -> Result<publication::VerifiedPublication, SerialCompletionError>,
        clock: impl Fn() -> Timestamp,
    ) -> Result<VerifiedCompletion, SerialCompletionError> {
        code.require_checkout_root(self.checkout_root)?;
        self.finalize_with_authority(operation, Some(code), verify, clock, false)
    }

    fn finalize_with_authority(
        &self,
        operation: &SerialExecution<'_>,
        code: Option<&GithubCodeOrigin>,
        verify: impl FnOnce() -> Result<publication::VerifiedPublication, SerialCompletionError>,
        clock: impl Fn() -> Timestamp,
        admitted: bool,
    ) -> Result<VerifiedCompletion, SerialCompletionError> {
        if let Some(recovered) = self.recover_verified(operation)? {
            return Ok(recovered);
        }
        let reservation = reservation_ref(operation.operation);
        let (anchor, recorded) = if let Some(admitted) = self.store.reservation(&reservation)? {
            admitted
        } else {
            let ready = code
                .map(|code| self.store.inspect_paired_ready_owner(code))
                .transpose()?;
            if ready
                .as_ref()
                .is_some_and(|owner| owner.epoch() != operation.owner)
            {
                return Err(CompletionError::OwnerChanged.into());
            }
            // HS2-H1CBM8: an admitted member is checked before CI is read.
            let admission = admitted.then(|| self.admission_of(operation)).transpose()?;
            let verified = verify()?;
            self.check_publication(operation, verified.evidence())?;
            let publication = verified.check_remote_commits(self.checkout_root)?;
            let prepared = match &admission {
                Some(_) => self.prepare_admitted(operation, &clock())?,
                None => self.prepare(operation.worker, operation.actor, &clock())?,
            };
            if prepared.branch_base != publication.ticket_base {
                return Err(SerialCompletionError::Evidence);
            }
            let request = CompletionRequest {
                operation: operation.operation,
                owner: operation.owner,
                ticket: prepared.ticket,
                branch_base: prepared.branch_base,
                completed_ticket: prepared.completed_ticket,
                claim: prepared.claim,
                publication: self.store.marker(&publication, &[])?,
            };
            self.check_request_claim(operation, &request, admission.is_some())?;
            if let Some(proof) = &ready {
                proof.code.require_paired_publication(
                    &proof.observed.binding,
                    &proof.observed.code,
                    &publication,
                )?;
                proof.recheck()?;
            }
            let paired = ready.as_ref().map(|proof| &proof.observed);
            match &admission {
                Some((anchor, admission)) => self.store.reserve_checked(
                    &request,
                    ClaimCheck::Admitted::<fn() -> u64> { anchor, admission },
                    true,
                    paired,
                )?,
                None => self
                    .store
                    .reserve_inner(&request, || millis(&clock()), true, paired)?,
            }
        };
        let publication = self.check_retained_publication(operation, &recorded, &anchor)?;
        let authority = code
            .map(|code| self.paired_reservation_owner(code, operation, &publication))
            .transpose()?;
        let receipt = self.store.finalize_inner(
            operation.owner,
            operation.operation,
            Some(&anchor),
            authority.as_ref(),
        )?;
        let recovered = self
            .recover_verified(operation)?
            .ok_or(CompletionError::RemoteUnconfirmed)?;
        if recovered.cycle.receipt() != &receipt {
            return Err(CompletionError::OperationConflict.into());
        }
        Ok(recovered)
    }

    /// End the exact pending operation under the same paired owner. A surviving
    /// claim remains on its original attempt and the canonical branch is untouched.
    pub fn abandon_paired(
        &self,
        code: &GithubCodeOrigin,
        operation: &SerialExecution<'_>,
    ) -> Result<(), SerialCompletionError> {
        code.require_checkout_root(self.checkout_root)?;
        let reservation = reservation_ref(operation.operation);
        let (anchor, recorded) = self
            .store
            .reservation(&reservation)?
            .ok_or(CompletionError::MissingReservation)?;
        let publication = self.check_retained_publication(operation, &recorded, &anchor)?;
        let authority = self.paired_reservation_owner(code, operation, &publication)?;
        Ok(self.store.abandon_inner(
            operation.owner,
            operation.operation,
            Some(&anchor),
            Some(&authority),
        )?)
    }

    fn paired_reservation_owner(
        &self,
        code: &GithubCodeOrigin,
        operation: &SerialExecution<'_>,
        publication: &PublicationEvidence,
    ) -> Result<PairedOwnerObservation, SerialCompletionError> {
        let authority = self
            .store
            .observe_paired_owner(code, OwnerState::Reserved(operation.operation))?;
        if authority.epoch != operation.owner {
            return Err(CompletionError::OwnerChanged.into());
        }
        code.require_paired_publication(&authority.binding, &authority.code, publication)?;
        Ok(authority)
    }

    /// Resolve the retained proof and current ticket cycle through the canonical receipt.
    /// No local integration ledger or second terminal write is needed after a lost reply.
    pub fn recover_verified(
        &self,
        operation: &SerialExecution<'_>,
    ) -> Result<Option<VerifiedCompletion>, SerialCompletionError> {
        let Some(cycle) = self.recover(operation.operation)? else {
            return Ok(None);
        };
        let receipt = cycle.receipt();
        let reservation: CompletionReservation = self.store.read_marker(
            &reservation_ref(operation.operation),
            &receipt.reservation_marker,
        )?;
        let publication =
            self.check_retained_publication(operation, &reservation, &receipt.reservation_marker)?;
        Ok(Some(VerifiedCompletion { cycle, publication }))
    }

    /// Read and verify an operation's receipt for batch replay on any host (HS2-Z24GMK).
    ///
    /// Replay has no operator arguments, CI run or provider access: it checks the receipt
    /// through the same canonical reader as recovery, then that the reservation's retained
    /// publication evidence names this operation, ticket, store instance, ticket branch and
    /// base. It never writes. `Ok(None)` means no receipt exists, so finalization is owed.
    pub fn replay_receipt(
        &self,
        operation: Ulid,
    ) -> Result<Option<ReplayedReceipt>, ReceiptRefusal> {
        let receipt_name = super::receipt_ref(operation);
        let reservation_name = reservation_ref(operation);
        let listed = self
            .store
            .refs(&[&receipt_name, &reservation_name])
            .map_err(ReceiptRefusal::from_completion)?;
        if !listed.contains_key(&receipt_name) {
            return Ok(None);
        }
        if !listed.contains_key(&reservation_name) {
            return Err(ReceiptRefusal::Incomplete);
        }
        let cycle = self
            .recover(operation)
            .map_err(ReceiptRefusal::from_serial)?
            .ok_or(ReceiptRefusal::Incomplete)?;
        let receipt = cycle.receipt();
        let reservation: CompletionReservation = self
            .store
            .read_marker(&reservation_name, &receipt.reservation_marker)
            .map_err(ReceiptRefusal::from_completion)?;
        let request = &reservation.request;
        let admission = self
            .store
            .admission(operation)
            .map_err(ReceiptRefusal::from_completion)?;
        let mut expected = vec![
            request.completed_ticket.as_str(),
            reservation.admitted_claim.as_str(),
            request.publication.as_str(),
        ];
        if let Some((oid, admission)) = &admission {
            if admission.request.ticket != request.ticket {
                return Err(ReceiptRefusal::Tampered);
            }
            expected.push(oid);
        }
        let parents = stdout(self.store.graph_git(&[
            "show",
            "-s",
            "--format=%P",
            &receipt.reservation_marker,
        ]));
        if !parents.is_some_and(|parents| parents.split_whitespace().eq(expected)) {
            return Err(ReceiptRefusal::Tampered);
        }
        let evidence: PublicationEvidence = self
            .store
            .read_marker(&reservation_name, &request.publication)
            .map_err(ReceiptRefusal::from_completion)?;
        if evidence.version != 1
            || evidence.operation != operation
            || evidence.ticket != self.ticket
            || evidence.store_instance != self.store_identity
            || evidence.ticket_branch != self.store.branch
            || evidence.ticket_base != request.branch_base
            || !valid_oid(&evidence.code_head)
        {
            return Err(ReceiptRefusal::Tampered);
        }
        Ok(Some(ReplayedReceipt {
            operation,
            ticket: self.ticket,
            code_head: evidence.code_head,
            current: matches!(cycle, ReceiptCycle::Current(_)),
        }))
    }

    /// The admission an admitted finalization needs: this ticket's, keyed by the exact
    /// worker claim attempt (HS2-H1CBM8).
    fn admission_of(
        &self,
        operation: &SerialExecution<'_>,
    ) -> Result<(String, CompletionAdmission), SerialCompletionError> {
        Ok(self
            .admission_entry(
                operation.worker,
                operation.claim_attempt,
                operation.operation,
            )?
            .ok_or(CompletionError::MissingReservation)?)
    }

    /// Prepare an admitted member's candidate from the current canonical branch
    /// (HS2-H1CBM8). The worker released its claim at handoff, so the claim attempt is
    /// proven by the canonical history and the keyed Git-ref claim, whose lease may have
    /// expired; a new claimant fences it.
    fn prepare_admitted(
        &self,
        operation: &SerialExecution<'_>,
        now: &Timestamp,
    ) -> Result<PreparedTicketCommit, SerialCompletionError> {
        let (branch_base, ticket) = self.current_ticket()?;
        if ticket.status != Status::Started
            || ticket.started_phase != Some(StartedPhase::FinalTesting)
            || ticket.completed_at.is_some()
            || ticket.verified_at.is_some()
            || now.instant().is_none()
        {
            return Err(CompletionError::Invalid.into());
        }
        if ticket.claimed_by.is_some()
            || attempt_id(&ticket, operation.worker) != Some(operation.claim_attempt)
        {
            return Err(CompletionError::ClaimChanged.into());
        }
        let key = operation.operation.to_string();
        let (claim, _) = self
            .gate
            .cas
            .read(&GitRefCas::ticket_ref(&self.ticket))
            .map_err(|_| CompletionError::RemoteUnconfirmed)?
            .filter(|(_, marker)| {
                marker.claim_id == operation.claim_attempt.to_string()
                    && self.gate.owns(&marker.worker, operation.worker)
                    && marker.metadata.get(COMPLETION_RESERVATION_KEY) == Some(&key)
            })
            .ok_or(CompletionError::ClaimChanged)?;
        self.completed_candidate(branch_base, ticket, claim, operation.actor, now)
    }

    fn check_publication(
        &self,
        operation: &SerialExecution<'_>,
        evidence: &PublicationEvidence,
    ) -> Result<(), SerialCompletionError> {
        if evidence.version != 1
            || evidence.operation != operation.operation
            || evidence.ticket != self.ticket
            || evidence.store_instance != self.store_identity
            || evidence.ticket_branch != self.store.branch
            || evidence.code_repository != operation.code_repository
            || evidence.code_repository.is_empty()
            || evidence.code_marker != operation.code_marker
            || evidence.gate.run_id != operation.run_id
            || evidence.gate.run_id == 0
            || evidence.gate.attempt != operation.run_attempt
            || evidence.gate.attempt == 0
            || [
                &evidence.ticket_base,
                &evidence.code_marker,
                &evidence.code_head,
                &evidence.intent,
                &evidence.gate.head,
            ]
            .into_iter()
            .any(|oid| !valid_oid(oid))
        {
            return Err(SerialCompletionError::Evidence);
        }
        Ok(())
    }

    /// `admitted` (HS2-H1CBM8): the worker released the canonical claim at handoff, so
    /// only its exact attempt in the canonical history and the keyed claim marker count.
    fn check_request_claim(
        &self,
        operation: &SerialExecution<'_>,
        request: &CompletionRequest,
        admitted: bool,
    ) -> Result<RefMarker, SerialCompletionError> {
        if request.owner != operation.owner
            || request.operation != operation.operation
            || request.ticket != self.ticket
        {
            return Err(CompletionError::OperationConflict.into());
        }
        let base = self.store.ticket_at(&request.branch_base, &self.path())?;
        let claim: RefMarker = self
            .store
            .read_marker(&GitRefCas::ticket_ref(&self.ticket), &request.claim)?;
        let holder = if admitted {
            base.claimed_by.is_none()
        } else {
            base.claimed_by.as_deref() == Some(operation.worker)
        };
        if !holder
            || attempt_id(&base, operation.worker) != Some(operation.claim_attempt)
            || claim.claim_id != operation.claim_attempt.to_string()
            || !self.gate.owns(&claim.worker, operation.worker)
        {
            return Err(CompletionError::ClaimChanged.into());
        }
        Ok(claim)
    }

    fn check_retained_publication(
        &self,
        operation: &SerialExecution<'_>,
        reservation: &CompletionReservation,
        anchor: &str,
    ) -> Result<PublicationEvidence, SerialCompletionError> {
        let request = &reservation.request;
        let parents = stdout(self.store.graph_git(&["show", "-s", "--format=%P", anchor]));
        // HS2-H1CBM8: an admitted reservation names its admission as the fourth parent.
        let admission = self.store.admission(request.operation)?;
        if let Some((_, admission)) = &admission
            && admission.request.ticket != request.ticket
        {
            return Err(SerialCompletionError::Evidence);
        }
        let mut expected = vec![
            request.completed_ticket.as_str(),
            reservation.admitted_claim.as_str(),
            request.publication.as_str(),
        ];
        if let Some((oid, _)) = &admission {
            expected.push(oid);
        }
        let claim_parent = stdout(self.store.graph_git(&[
            "show",
            "-s",
            "--format=%P",
            &reservation.admitted_claim,
        ]));
        if !parents.is_some_and(|parents| parents.split_whitespace().eq(expected))
            || !claim_parent.is_some_and(|parent| parent.trim() == request.claim)
        {
            return Err(SerialCompletionError::Evidence);
        }
        let mut claim = self.check_request_claim(operation, request, admission.is_some())?;
        claim.metadata.insert(
            COMPLETION_RESERVATION_KEY.into(),
            operation.operation.to_string(),
        );
        let name = reservation_ref(request.operation);
        let admitted: RefMarker = self.store.read_marker(&name, &reservation.admitted_claim)?;
        let publication = self.store.read_marker(&name, &request.publication)?;
        self.check_publication(operation, &publication)?;
        if admitted != claim || publication.ticket_base != request.branch_base {
            return Err(SerialCompletionError::Evidence);
        }
        Ok(publication)
    }

    /// Prepare a single-ticket candidate from the current canonical branch and claim.
    /// Existing scored notes are part of the candidate. A new note can be prepared
    /// through the ordinary note path before selecting this branch snapshot.
    pub(super) fn prepare(
        &self,
        worker: &str,
        actor: &MutationActor,
        now: &Timestamp,
    ) -> Result<PreparedTicketCommit, SerialCompletionError> {
        let (branch_base, ticket) = self.current_ticket()?;
        if ticket.status != Status::Started
            || ticket.started_phase != Some(StartedPhase::FinalTesting)
            || ticket.completed_at.is_some()
            || ticket.verified_at.is_some()
            || now.instant().is_none()
        {
            return Err(CompletionError::Invalid.into());
        }
        let attempt = attempt_id(&ticket, worker).ok_or(CompletionError::ClaimChanged)?;
        if ticket.claimed_by.as_deref() != Some(worker) {
            return Err(CompletionError::ClaimChanged.into());
        }
        let (claim, _) = self
            .gate
            .cas
            .read(&GitRefCas::ticket_ref(&self.ticket))
            .map_err(|_| CompletionError::RemoteUnconfirmed)?
            .filter(|(_, marker)| {
                marker.claim_id == attempt.to_string()
                    && self.gate.owns(&marker.worker, worker)
                    && marker.is_live(millis(now))
            })
            .ok_or(CompletionError::ClaimChanged)?;
        self.completed_candidate(branch_base, ticket, claim, actor, now)
    }

    /// The scored completion candidate shared by the live-claim and admitted paths.
    /// Both callers verify the remote commits before preparing it.
    fn completed_candidate(
        &self,
        branch_base: String,
        mut ticket: Ticket,
        claim: String,
        actor: &MutationActor,
        now: &Timestamp,
    ) -> Result<PreparedTicketCommit, SerialCompletionError> {
        actor::check_completion(
            Some(actor),
            &ticket.slug,
            true,
            actor::scored_in_current_cycle(&ticket),
        )?;
        ops::prepare_completed_status(&mut ticket, now, actor::note_actor(Some(actor)).as_ref());
        let completed_ticket = self.candidate_commit(&branch_base, &ticket, now)?;
        Ok(PreparedTicketCommit {
            ticket: self.ticket,
            branch_base,
            completed_ticket,
            claim,
        })
    }

    /// Check the current canonical cycle before a recovered receipt can project Done.
    pub fn recover(&self, operation: Ulid) -> Result<Option<ReceiptCycle>, SerialCompletionError> {
        let Some(receipt) = self.store.receipt(operation)? else {
            return Ok(None);
        };
        if receipt.request.ticket != self.ticket {
            return Err(SerialCompletionError::Binding);
        }
        let (branch, current) = self.current_ticket()?;
        let completed_commit = &receipt.request.completed_ticket;
        if self
            .store
            .graph_git(&["merge-base", "--is-ancestor", completed_commit, &branch])
            .is_err()
        {
            return Err(CompletionError::Invalid.into());
        }
        let completed = self.store.ticket_at(completed_commit, &self.path())?;
        let original_transition =
            ops::completion_transition(&completed).ok_or(CompletionError::Invalid)?;
        let in_cycle = matches!(current.status, Status::Completed | Status::Verified)
            && current.claimed_by.is_none()
            && current.completed_at == completed.completed_at
            && ops::completion_transition(&current) == Some(original_transition);
        Ok(Some(if in_cycle {
            ReceiptCycle::Current(receipt)
        } else {
            ReceiptCycle::Historical(receipt)
        }))
    }

    fn path(&self) -> String {
        let id = self.ticket.to_string();
        format!("tickets/{}/{id}.md", &id[24..])
    }

    fn current_ticket(&self) -> Result<(String, Ticket), SerialCompletionError> {
        self.current_ticket_from(&self.store)
    }

    fn current_ticket_from(
        &self,
        store: &CompletionStore<'_>,
    ) -> Result<(String, Ticket), SerialCompletionError> {
        let branch = store
            .refs(&[store.branch])?
            .remove(store.branch)
            .ok_or(CompletionError::BranchChanged)?;
        store.fetch_object(store.branch, &branch)?;
        let metadata = stdout(store.git(&["show", &format!("{branch}:{STORE_METADATA_FILE}")]))
            .ok_or(SerialCompletionError::Binding)?;
        let metadata: StoreMetadata =
            serde_json::from_str(&metadata).map_err(|_| SerialCompletionError::Binding)?;
        if metadata.managed_completion != Some(ManagedCompletionMode::CooperativeGit)
            || metadata.schema_version != STORE_SCHEMA_VERSION
            || metadata.shard != SHARD_ID_SUFFIX_2
            || metadata.instance_id.as_deref() != Some(self.store_identity)
        {
            return Err(SerialCompletionError::Binding);
        }
        let ticket = store.ticket_at(&branch, &self.path())?;
        if ticket.id != self.ticket {
            return Err(SerialCompletionError::Binding);
        }
        Ok((branch, ticket))
    }

    fn candidate_commit(
        &self,
        base: &str,
        ticket: &Ticket,
        now: &Timestamp,
    ) -> Result<String, CompletionError> {
        let temp = tempfile::tempdir().map_err(|_| CompletionError::LocalGit)?;
        let index = temp.path().join("index");
        let run = |args: &[&str]| -> Result<String, CompletionError> {
            let result = crate::git::run(
                crate::git::command_in(self.store.repository)
                    .args(args)
                    .env("GIT_INDEX_FILE", &index)
                    .env("GIT_AUTHOR_DATE", now.as_str())
                    .env("GIT_COMMITTER_DATE", now.as_str()),
            )
            .map_err(|_| CompletionError::LocalGit)?;
            Ok(result.stdout_lossy().trim().to_owned())
        };
        let blob = stdout(git_stdin(
            self.store.repository,
            &["hash-object", "-w", "--stdin"],
            &to_file_string(ticket),
        ))
        .ok_or(CompletionError::LocalGit)?;
        if !valid_oid(blob.trim()) {
            return Err(CompletionError::LocalGit);
        }
        run(&["read-tree", base])?;
        run(&[
            "update-index",
            "--cacheinfo",
            &format!("100644,{},{}", blob.trim(), self.path()),
        ])?;
        let tree = run(&["write-tree"])?;
        run(&[
            "-c",
            "user.name=Hot Sheet",
            "-c",
            "user.email=hotsheet@localhost",
            "-c",
            "commit.gpgsign=false",
            "commit-tree",
            &tree,
            "-p",
            base,
            "-m",
            "Hot Sheet: complete managed ticket",
        ])
    }
}
