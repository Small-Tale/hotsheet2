//! The ticket-remote transaction for cooperative managed completion (HS2-7J9J01).
//! The integration caller supplies an already reviewed ticket commit and code
//! publication evidence. This layer only compares and updates Git refs.

use std::collections::BTreeMap;
use std::path::Path;

use hotsheet_model::{Status, Ulid, parse_file};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::distclaim::git;
use crate::git::{GitError, GitOutput};
use crate::gitref_cas::{COMPLETION_RESERVATION_KEY, GitRefCas, RefMarker, marker_commit};

const OWNER_REF: &str = "refs/hotsheet/completion-owner";
const VERSION: u8 = 1;
const PAIRED_OWNER_VERSION: u8 = 2;

#[derive(Debug, thiserror::Error)]
pub enum CompletionError {
    #[error("invalid managed completion input or remote record")]
    Invalid,
    #[error("the inspected completion owner changed")]
    OwnerChanged,
    #[error("the owner already holds a different completion reservation")]
    OwnerBusy,
    #[error("the expected Git-ref ticket claim cannot authorize completion")]
    ClaimChanged,
    #[error("the canonical ticket branch changed")]
    BranchChanged,
    #[error("the completion operation already exists with different inputs")]
    OperationConflict,
    #[error("no matching completion reservation exists")]
    MissingReservation,
    #[error("cannot confirm the ticket remote; inspect the operation before retrying")]
    RemoteUnconfirmed,
    #[error("cannot read or prepare local Git objects for managed completion")]
    LocalGit,
    #[error(
        "managed completion requires accessible Git history without local grafts or shallow boundaries"
    )]
    IncompleteHistory,
}

/// One operation which an integration caller has prepared and verified.
/// Hashes identify the exact Git objects, including the observed claim marker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletionRequest {
    pub operation: Ulid,
    pub ticket: Ulid,
    pub owner: Ulid,
    pub branch_base: String,
    pub completed_ticket: String,
    pub claim: String,
    pub publication: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Owner {
    version: u8,
    branch: String,
    identity: Ulid,
    generation: Ulid,
    state: OwnerState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    paired: Option<publication::PairedOwnerBinding>,
}

impl Owner {
    fn new(branch: &str, identity: Ulid, state: OwnerState) -> Self {
        Self {
            version: VERSION,
            branch: branch.to_owned(),
            identity,
            generation: Ulid::new(),
            state,
            paired: None,
        }
    }

    fn advance(mut self, state: OwnerState) -> Self {
        self.generation = Ulid::new();
        self.state = state;
        self
    }

    fn require_authority(
        &self,
        marker: &str,
        paired: Option<&PairedOwnerObservation>,
    ) -> Result<(), CompletionError> {
        match (&self.paired, paired) {
            (None, None) => Ok(()),
            (Some(binding), Some(observed))
                if observed.ticket_marker == marker
                    && observed.epoch == self.identity
                    && &observed.binding == binding =>
            {
                Ok(())
            }
            _ => Err(CompletionError::OwnerChanged),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum OwnerState {
    Pending,
    Ready,
    Reserved(Ulid),
}

/// Durable evidence that the remote admitted an exact claim and ticket commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletionReservation {
    version: u8,
    branch: String,
    pub request: CompletionRequest,
    admitted_claim: String,
    owner_marker: String,
}

/// Evidence for the one confirmed terminal Git transaction of an operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletionReceipt {
    version: u8,
    branch: String,
    reservation_marker: String,
    pub request: CompletionRequest,
}

/// Compiled observation of the exact current Pending and code acquisition.
/// Only recovery can construct it. It carries no authority to complete a ticket.
pub struct RecoveredPendingOwner<'proof, 'store> {
    store: &'proof CompletionStore<'store>,
    code: &'proof GithubCodeOrigin,
    ticket_origin: String,
    pending: String,
    reviewed_repository_id: u64,
    epoch: Ulid,
    acquisition: String,
}

impl RecoveredPendingOwner<'_, '_> {
    pub fn epoch(&self) -> Ulid {
        self.epoch
    }

    pub fn acquisition(&self) -> &str {
        &self.acquisition
    }

    /// Activate only this exact Pending marker after independently rechecking
    /// the reviewed code owner. The two remotes cannot share one atomic CAS.
    pub fn activate(self) -> Result<String, SerialCompletionError> {
        self.require_ticket_origin()?;
        let mut ready = self.store.read_paired_pending(&self.pending)?;
        ready.generation = Ulid::new();
        ready.state = OwnerState::Ready;
        let next = self.store.marker(&ready, &[&self.pending])?;
        let paired = ready.paired.as_ref().ok_or(CompletionError::OwnerChanged)?;
        self.code
            .recover_paired_acquisition(paired, self.reviewed_repository_id)?;
        self.require_ticket_origin()?;
        let pushed = self
            .store
            .push(&[RefUpdate::change(OWNER_REF, &self.pending, &next)]);
        // Even a lost transport acknowledgement can leave the exact new
        // marker current. A moved or unconfirmed ref is never accepted.
        self.require_ticket_origin()?;
        if self.store.require_owner_marker(&next).is_ok() {
            return Ok(next);
        }
        Err(pushed
            .err()
            .unwrap_or(CompletionError::RemoteUnconfirmed)
            .into())
    }

    fn require_ticket_origin(&self) -> Result<(), SerialCompletionError> {
        if self.store.paired_ticket_origin()? != self.ticket_origin {
            return Err(SerialCompletionError::Binding);
        }
        Ok(())
    }
}

/// Exact read-only Ready authority observed through the registered Git contexts.
/// Only the compiled reader can construct it. It cannot change either remote.
pub struct PairedReadyOwner<'proof, 'store> {
    store: &'proof CompletionStore<'store>,
    code: &'proof GithubCodeOrigin,
    observed: PairedOwnerObservation,
}

#[derive(PartialEq, Eq)]
struct PairedOwnerObservation {
    ticket_origin: String,
    ticket_marker: String,
    epoch: Ulid,
    binding: publication::PairedOwnerBinding,
    code: publication::ReadyCodeOwner,
}

impl PairedReadyOwner<'_, '_> {
    pub fn epoch(&self) -> Ulid {
        self.observed.epoch
    }

    pub fn ticket_marker(&self) -> &str {
        &self.observed.ticket_marker
    }

    pub fn acquisition(&self) -> &str {
        &self.observed.binding.acquisition
    }

    pub fn code_repository_id(&self) -> u64 {
        self.observed.binding.repository_id()
    }

    pub fn code_marker(&self) -> &str {
        &self.observed.code.marker
    }

    pub fn code_head(&self) -> Option<&str> {
        self.observed.code.head.as_deref()
    }

    /// Require the same observations. A later same-owner publication needs a
    /// new proof even when it still retains the same Ready acquisition.
    pub fn recheck(&self) -> Result<(), SerialCompletionError> {
        if self
            .store
            .observe_paired_owner(self.code, OwnerState::Ready)?
            != self.observed
        {
            return Err(SerialCompletionError::Evidence);
        }
        Ok(())
    }
}

/// Bound to the canonical branch and the same remote as the Git-ref claim.
/// No worktree or local ticket file is changed by this transaction.
pub struct CompletionStore<'a> {
    repository: &'a Path,
    remote: &'a str,
    branch: &'a str,
    first_origin: Option<&'a crate::sync_managed::RemoteSnapshot>,
}

impl<'a> CompletionStore<'a> {
    pub fn new(claims: &'a GitRefCas, branch: &'a str) -> Result<Self, CompletionError> {
        let result = Self {
            repository: claims.repository(),
            remote: claims.remote(),
            branch,
            first_origin: None,
        };
        if !branch.starts_with("refs/heads/")
            || result.git(&["check-ref-format", branch]).is_err()
            || result.remote.starts_with('-')
        {
            return Err(CompletionError::Invalid);
        }
        require_authority_history(result.repository)?;
        Ok(result)
    }

    /// Fence the old owner before the separate code-owner handover. The new
    /// owner stays pending until the caller verifies the code transfer.
    pub fn prepare_owner(
        &self,
        identity: Ulid,
        expected: Option<&str>,
    ) -> Result<String, CompletionError> {
        let refs = self.refs(&[OWNER_REF])?;
        if refs.get(OWNER_REF).map(String::as_str) != expected {
            return Err(CompletionError::OwnerChanged);
        }
        if let Some(oid) = expected
            && self.read_owner(oid)?.paired.is_some()
        {
            return Err(CompletionError::OwnerChanged);
        }
        self.write_pending_owner(
            &Owner::new(self.branch, identity, OwnerState::Pending),
            expected,
        )
    }

    fn write_pending_owner(
        &self,
        owner: &Owner,
        expected: Option<&str>,
    ) -> Result<String, CompletionError> {
        let parents = expected.into_iter().collect::<Vec<_>>();
        let next = self.marker(owner, &parents)?;
        self.push(&[RefUpdate {
            name: OWNER_REF,
            previous: expected,
            next: Some(&next),
        }])?;
        Ok(next)
    }

    /// Fence the exact reviewed predecessor with the prepared acquisition.
    /// A paired successor retains the same reviewed repository and branch.
    pub fn prepare_paired_owner(
        &self,
        code: &GithubCodeOrigin,
        reviewed_repository_id: u64,
        acquisition: &CodeOwnerAcquisition,
        expected: Option<&str>,
    ) -> Result<String, SerialCompletionError> {
        let ticket_origin = self.paired_ticket_origin()?;
        let paired = code.pair_prepared(reviewed_repository_id, acquisition)?;
        let refs = self.refs(&[OWNER_REF])?;
        let current = refs.get(OWNER_REF).map(String::as_str);
        let predecessor = if let Some(current) = current {
            let owner = self.read_owner(current)?;
            if owner.state == OwnerState::Pending && owner.paired.is_some() {
                if owner
                    .paired
                    .as_ref()
                    .is_some_and(|binding| binding.first_admission.is_some())
                {
                    return Err(CompletionError::OperationConflict.into());
                }
                let parents = stdout(self.graph_git(&["show", "-s", "--format=%P", current]));
                if owner.paired.as_ref() == Some(&paired)
                    && parents.is_some_and(|parents| parents.trim() == expected.unwrap_or_default())
                    && self.paired_ticket_origin()? == ticket_origin
                {
                    self.require_owner_marker(current)?;
                    return Ok(current.to_owned());
                }
                return Err(CompletionError::OperationConflict.into());
            }
            if matches!(owner.state, OwnerState::Reserved(_)) {
                return Err(CompletionError::OwnerBusy.into());
            }
            if owner.paired.is_some() && owner.identity == acquisition.epoch() {
                return Err(CompletionError::OperationConflict.into());
            }
            owner.paired
        } else {
            None
        };
        if current != expected {
            return Err(CompletionError::OwnerChanged.into());
        }
        match predecessor {
            Some(binding) => code.require_paired_predecessor(&binding, &paired)?,
            None => code.require_predecessor(acquisition)?,
        }
        if code.pair_prepared(reviewed_repository_id, acquisition)? != paired {
            return Err(SerialCompletionError::Evidence);
        }
        if self.paired_ticket_origin()? != ticket_origin {
            return Err(SerialCompletionError::Binding);
        }
        let owner = Owner {
            version: PAIRED_OWNER_VERSION,
            paired: Some(paired),
            ..Owner::new(self.branch, acquisition.epoch(), OwnerState::Pending)
        };
        Ok(self.write_pending_owner(&owner, expected)?)
    }

    fn finish_paired_handover(
        &self,
        code: &GithubCodeOrigin,
        repository_id: u64,
        operation: Ulid,
        pending: &str,
    ) -> Result<String, SerialCompletionError> {
        let ticket_origin = self.paired_ticket_origin()?;
        let current = self
            .refs(&[OWNER_REF])?
            .remove(OWNER_REF)
            .ok_or(CompletionError::OwnerChanged)?;
        let owner = self.read_owner(&current)?;
        let binding = owner.paired.ok_or(CompletionError::OwnerChanged)?;
        if binding.operation != operation || binding.first_admission.is_some() {
            return Err(CompletionError::OperationConflict.into());
        }
        if owner.state == OwnerState::Ready {
            let parents = stdout(self.graph_git(&["show", "-s", "--format=%P", &current]));
            if parents.is_none_or(|parents| parents.trim() != pending) {
                return Err(CompletionError::OwnerChanged.into());
            }
            let predecessor = self.read_owner(pending)?;
            if predecessor.state != OwnerState::Pending
                || predecessor.identity != owner.identity
                || predecessor.paired.as_ref() != Some(&binding)
            {
                return Err(CompletionError::OwnerChanged.into());
            }
            code.confirm_paired_history(&binding, repository_id)?;
            self.require_owner_marker(&current)?;
            if self.paired_ticket_origin()? != ticket_origin {
                return Err(SerialCompletionError::Binding);
            }
            return Ok(current);
        }
        if owner.state != OwnerState::Pending || current != pending {
            return Err(CompletionError::OwnerChanged.into());
        }
        if !code.paired_acquisition_is_current(&binding, repository_id)? {
            let acquisition = code.prepared_acquisition(operation)?;
            if code.pair_prepared(repository_id, &acquisition)? != binding {
                return Err(CompletionError::OperationConflict.into());
            }
            if self.paired_ticket_origin()? != ticket_origin {
                return Err(SerialCompletionError::Binding);
            }
            self.require_owner_marker(pending)?;
            code.publish_prepared_acquisition(&acquisition)?;
        }
        self.recover_paired_owner(pending, operation, code, repository_id)?
            .activate()
    }

    /// Recover from current paired Pending and the actual code origin after loss
    /// of the local anchor. This observation does not identify a local writer.
    pub fn recover_paired_owner<'proof>(
        &'proof self,
        expected_pending: &str,
        operation: Ulid,
        code: &'proof GithubCodeOrigin,
        reviewed_repository_id: u64,
    ) -> Result<RecoveredPendingOwner<'proof, 'a>, SerialCompletionError> {
        let ticket_origin = self.paired_ticket_origin()?;
        let owner = self.read_paired_pending(expected_pending)?;
        let paired = owner.paired.ok_or(CompletionError::OwnerChanged)?;
        if paired.operation != operation || paired.first_admission.is_some() {
            return Err(CompletionError::OperationConflict.into());
        }
        code.recover_paired_acquisition(&paired, reviewed_repository_id)?;
        self.require_owner_marker(expected_pending)?;
        let proof = RecoveredPendingOwner {
            store: self,
            code,
            ticket_origin,
            pending: expected_pending.to_owned(),
            reviewed_repository_id,
            epoch: owner.identity,
            acquisition: paired.acquisition,
        };
        proof.require_ticket_origin()?;
        Ok(proof)
    }

    /// Observe the current paired Ready owner without a caller-selected epoch,
    /// repository ID or holder. The repository ID comes from the earlier review.
    pub fn inspect_paired_ready_owner<'proof>(
        &'proof self,
        code: &'proof GithubCodeOrigin,
    ) -> Result<PairedReadyOwner<'proof, 'a>, SerialCompletionError> {
        Ok(PairedReadyOwner {
            store: self,
            code,
            observed: self.observe_paired_owner(code, OwnerState::Ready)?,
        })
    }

    fn observe_paired_owner(
        &self,
        code: &GithubCodeOrigin,
        expected: OwnerState,
    ) -> Result<PairedOwnerObservation, SerialCompletionError> {
        let ticket_origin = self.paired_ticket_origin()?;
        let mut refs = self.refs(&[OWNER_REF])?;
        let ticket_marker = refs
            .remove(OWNER_REF)
            .ok_or(CompletionError::OwnerChanged)?;
        let owner = self.read_owner(&ticket_marker)?;
        if owner.state != expected {
            return Err(CompletionError::OwnerChanged.into());
        }
        let binding = owner.paired.ok_or(CompletionError::OwnerChanged)?;
        let code_observation = code.observe_paired_owner(&binding)?;
        self.require_owner_marker(&ticket_marker)?;
        if self.paired_ticket_origin()? != ticket_origin {
            return Err(SerialCompletionError::Binding);
        }
        Ok(PairedOwnerObservation {
            ticket_origin,
            ticket_marker,
            epoch: owner.identity,
            binding,
            code: code_observation,
        })
    }

    fn require_owner_marker(&self, expected: &str) -> Result<(), CompletionError> {
        let refs = self.refs(&[OWNER_REF])?;
        if refs.get(OWNER_REF).map(String::as_str) != Some(expected) {
            return Err(CompletionError::OwnerChanged);
        }
        Ok(())
    }

    fn read_paired_pending(&self, expected: &str) -> Result<Owner, CompletionError> {
        self.require_owner_marker(expected)?;
        let owner = self.read_owner(expected)?;
        if owner.state != OwnerState::Pending || owner.paired.is_none() {
            return Err(CompletionError::OwnerChanged);
        }
        Ok(owner)
    }

    /// Activate the exact pending owner after the code-side transfer is verified.
    pub fn activate_owner(
        &self,
        identity: Ulid,
        expected: &str,
    ) -> Result<String, CompletionError> {
        let (oid, owner) = self.owner(identity)?;
        if oid != expected || owner.state != OwnerState::Pending || owner.paired.is_some() {
            return Err(CompletionError::OwnerChanged);
        }
        let next = self.marker(
            &Owner::new(self.branch, identity, OwnerState::Ready),
            &[&oid],
        )?;
        self.push(&[RefUpdate::change(OWNER_REF, &oid, &next)])?;
        Ok(next)
    }

    /// Reserve while the exact claim is live. Rewriting the claim marker with
    /// identical metadata and a parent forces Git to compare its old OID.
    pub fn reserve(
        &self,
        request: &CompletionRequest,
        now_ms: impl FnOnce() -> u64,
    ) -> Result<CompletionReservation, CompletionError> {
        self.reserve_inner(request, now_ms, false, None)
            .map(|(_, reservation)| reservation)
    }

    fn reserve_inner(
        &self,
        request: &CompletionRequest,
        now_ms: impl FnOnce() -> u64,
        retain_publication: bool,
        paired: Option<&PairedOwnerObservation>,
    ) -> Result<(String, CompletionReservation), CompletionError> {
        self.reserve_checked(
            request,
            ClaimCheck::Live(now_ms),
            retain_publication,
            paired,
        )
    }

    /// The one serial reservation transaction. A live lease, or a pending admission
    /// recorded while the lease was live (HS2-QPHVC6), authorizes the exact claim.
    fn reserve_checked<F: FnOnce() -> u64>(
        &self,
        request: &CompletionRequest,
        claim_check: ClaimCheck<'_, F>,
        retain_publication: bool,
        paired: Option<&PairedOwnerObservation>,
    ) -> Result<(String, CompletionReservation), CompletionError> {
        Self::validate_request(request)?;
        let reservation_ref = reservation_ref(request.operation);
        if let Some((oid, reservation)) = self.reservation(&reservation_ref)? {
            if reservation.request != *request {
                return Err(CompletionError::OperationConflict);
            }
            self.require_paired_ticket_origin(paired)?;
            self.check_reserved_admission(&reservation, paired)?;
            return Ok((oid, reservation));
        }
        // HS2-QPHVC6: an admitted operation completes only through its admission, so a
        // live reservation of the same operation cannot bypass the batch.
        if matches!(claim_check, ClaimCheck::Live(_))
            && self.admission(request.operation)?.is_some()
        {
            return Err(CompletionError::OperationConflict);
        }
        let (owner_oid, owner) = self.owner(request.owner)?;
        owner.require_authority(&owner_oid, paired)?;
        match owner.state {
            OwnerState::Ready => {}
            OwnerState::Pending => return Err(CompletionError::OwnerChanged),
            OwnerState::Reserved(_) => return Err(CompletionError::OwnerBusy),
        }
        let branch = self.refs(&[self.branch])?;
        if branch.get(self.branch) != Some(&request.branch_base) {
            return Err(CompletionError::BranchChanged);
        }
        self.verify_ticket_commit(request)?;

        let claim_ref = GitRefCas::ticket_ref(&request.ticket);
        let claim = GitRefCas::new(self.repository, self.remote);
        let (claim_oid, mut claim) = claim
            .read(&claim_ref)
            .map_err(|_| CompletionError::RemoteUnconfirmed)?
            .filter(|(oid, claim)| oid == &request.claim && !claim.claim_id.is_empty())
            .ok_or(CompletionError::ClaimChanged)?;
        let operation = request.operation.to_string();
        match (&claim_check, claim.metadata.get(COMPLETION_RESERVATION_KEY)) {
            (ClaimCheck::Admitted { admission, .. }, held) => {
                if held != Some(&operation) || !self.admitted_identity(admission, &claim)? {
                    return Err(CompletionError::ClaimChanged);
                }
            }
            // HS2-QPHVC6: a claim keyed to another operation's pending admission belongs
            // to that batch member until the admission finalizes or is abandoned. A
            // serial reservation fenced by an owner change still yields, as before.
            (ClaimCheck::Live(_), Some(held)) if held != &operation => {
                let held = Ulid::from_string(held).map_err(|_| CompletionError::Invalid)?;
                if self.admission(held)?.is_some() {
                    return Err(CompletionError::OperationConflict);
                }
            }
            (ClaimCheck::Live(_), _) => {}
        }
        claim
            .metadata
            .insert(COMPLETION_RESERVATION_KEY.into(), operation);
        let admitted_claim = self.marker(&claim, &[&claim_oid])?;
        let owner_marker = self.marker(
            &owner.advance(OwnerState::Reserved(request.operation)),
            &[&owner_oid],
        )?;
        let reservation = CompletionReservation {
            version: VERSION,
            branch: self.branch.to_owned(),
            request: request.clone(),
            admitted_claim,
            owner_marker,
        };
        let mut parents = vec![
            request.completed_ticket.as_str(),
            reservation.admitted_claim.as_str(),
        ];
        if retain_publication {
            parents.push(&request.publication);
        }
        let live = match claim_check {
            ClaimCheck::Live(now_ms) => Some(now_ms),
            ClaimCheck::Admitted { anchor, .. } => {
                parents.push(anchor);
                None
            }
        };
        let reservation_marker = self.marker(&reservation, &parents)?;
        if live.is_some_and(|now_ms| !claim.is_live(now_ms())) {
            return Err(CompletionError::ClaimChanged);
        }
        self.require_paired_ticket_origin(paired)?;
        let pushed = self.push(&[
            RefUpdate::change(OWNER_REF, &owner_oid, &reservation.owner_marker),
            RefUpdate::change(&claim_ref, &claim_oid, &reservation.admitted_claim),
            RefUpdate::create(&reservation_ref, &reservation_marker),
        ]);
        let (reservation_oid, reservation) = if let Err(error) = pushed {
            let Some((oid, confirmed)) = self.reservation(&reservation_ref)? else {
                return Err(error);
            };
            if confirmed.request != *request {
                return Err(CompletionError::OperationConflict);
            }
            (oid, confirmed)
        } else {
            (reservation_marker, reservation)
        };
        self.require_paired_ticket_origin(paired)?;
        self.check_reserved_admission(&reservation, paired)?;
        Ok((reservation_oid, reservation))
    }

    /// Publish once under the reserved claim and owner. Lease time is checked
    /// only at admission. A new claim or owner still fences this write.
    pub fn finalize(
        &self,
        owner_id: Ulid,
        operation: Ulid,
    ) -> Result<CompletionReceipt, CompletionError> {
        self.finalize_inner(owner_id, operation, None, None)
    }

    fn finalize_inner(
        &self,
        owner_id: Ulid,
        operation: Ulid,
        expected_reservation: Option<&str>,
        paired: Option<&PairedOwnerObservation>,
    ) -> Result<CompletionReceipt, CompletionError> {
        if let Some(receipt) = self.receipt(operation)? {
            if expected_reservation.is_some_and(|expected| expected != receipt.reservation_marker) {
                return Err(CompletionError::OperationConflict);
            }
            return Ok(receipt);
        }
        let (reservation_oid, reservation) = self
            .reservation(&reservation_ref(operation))?
            .ok_or(CompletionError::MissingReservation)?;
        if expected_reservation.is_some_and(|expected| expected != reservation_oid) {
            return Err(CompletionError::OperationConflict);
        }
        let request = &reservation.request;
        if request.operation != operation || request.owner != owner_id {
            return Err(CompletionError::OwnerChanged);
        }
        let owner_oid = &reservation.owner_marker;
        let owner = self.check_reserved_owner(&reservation)?;
        owner.require_authority(owner_oid, paired)?;
        let claim_ref = GitRefCas::ticket_ref(&request.ticket);
        let refs = self.refs(&[self.branch])?;
        if refs.get(self.branch) != Some(&request.branch_base) {
            return Err(CompletionError::BranchChanged);
        }
        let (claim_oid, _) = self.current_claim(&claim_ref, &reservation)?;
        self.verify_ticket_commit(request)?;
        let next_owner = self.marker(&owner.advance(OwnerState::Ready), &[owner_oid])?;
        let receipt = CompletionReceipt {
            version: VERSION,
            branch: self.branch.to_owned(),
            reservation_marker: reservation_oid,
            request: request.clone(),
        };
        let receipt_oid = self.marker(&receipt, &[&receipt.reservation_marker])?;
        self.require_paired_ticket_origin(paired)?;
        let pushed = self.push(&[
            RefUpdate::change(OWNER_REF, owner_oid, &next_owner),
            RefUpdate::change(self.branch, &request.branch_base, &request.completed_ticket),
            RefUpdate::create(&receipt_ref(operation), &receipt_oid),
            RefUpdate {
                name: &claim_ref,
                previous: Some(&claim_oid),
                next: None,
            },
        ]);
        self.require_paired_ticket_origin(paired)?;
        if let Some(confirmed) = self.receipt(operation)? {
            return if confirmed == receipt {
                Ok(confirmed)
            } else {
                Err(CompletionError::OperationConflict)
            };
        }
        pushed?;
        Err(CompletionError::RemoteUnconfirmed)
    }

    /// Retire the exact reservation after the caller determines that it cannot
    /// finish. Preserve a surviving claim and leave the canonical branch alone.
    pub fn abandon(&self, owner_id: Ulid, operation: Ulid) -> Result<(), CompletionError> {
        self.abandon_inner(owner_id, operation, None, None)
    }

    fn abandon_inner(
        &self,
        owner_id: Ulid,
        operation: Ulid,
        expected_reservation: Option<&str>,
        paired: Option<&PairedOwnerObservation>,
    ) -> Result<(), CompletionError> {
        let (anchor, reservation) = self
            .reservation(&reservation_ref(operation))?
            .ok_or(CompletionError::MissingReservation)?;
        if expected_reservation.is_some_and(|expected| expected != anchor) {
            return Err(CompletionError::OperationConflict);
        }
        if reservation.request.owner != owner_id {
            return Err(CompletionError::OwnerChanged);
        }
        let owner_oid = &reservation.owner_marker;
        let owner = self.check_reserved_owner(&reservation)?;
        owner.require_authority(owner_oid, paired)?;
        let next_owner = self.marker(&owner.advance(OwnerState::Ready), &[owner_oid])?;
        let owner = RefUpdate::change(OWNER_REF, owner_oid, &next_owner);
        let claim_ref = GitRefCas::ticket_ref(&reservation.request.ticket);
        match self.current_claim(&claim_ref, &reservation) {
            Ok((oid, mut claim)) => {
                claim.metadata.remove(COMPLETION_RESERVATION_KEY);
                let next_claim = self.marker(&claim, &[&oid])?;
                self.require_paired_ticket_origin(paired)?;
                self.push(&[owner, RefUpdate::change(&claim_ref, &oid, &next_claim)])
            }
            Err(CompletionError::ClaimChanged) => {
                self.require_paired_ticket_origin(paired)?;
                self.push(&[owner])
            }
            Err(error) => Err(error),
        }
    }

    /// Read canonical evidence, including after a lost push acknowledgement.
    pub fn receipt(&self, operation: Ulid) -> Result<Option<CompletionReceipt>, CompletionError> {
        let receipt_ref = receipt_ref(operation);
        let reservation_ref = reservation_ref(operation);
        let refs = self.refs(&[self.branch, &reservation_ref, &receipt_ref])?;
        let Some(oid) = refs.get(&receipt_ref) else {
            return Ok(None);
        };
        let receipt: CompletionReceipt = self.read_marker(&receipt_ref, oid)?;
        let branch_oid = refs.get(self.branch).ok_or(CompletionError::Invalid)?;
        if receipt.version != VERSION
            || receipt.branch != self.branch
            || receipt.request.operation != operation
            || refs.get(&reservation_ref) != Some(&receipt.reservation_marker)
        {
            return Err(CompletionError::Invalid);
        }
        let reservation: CompletionReservation =
            self.read_marker(&reservation_ref, &receipt.reservation_marker)?;
        if reservation.version != VERSION
            || reservation.branch != self.branch
            || reservation.request != receipt.request
        {
            return Err(CompletionError::Invalid);
        }
        Self::validate_request(&receipt.request)?;
        self.verify_ticket_commit(&receipt.request)?;
        self.fetch_object(self.branch, branch_oid)?;
        if self
            .graph_git(&[
                "merge-base",
                "--is-ancestor",
                &receipt.request.completed_ticket,
                branch_oid,
            ])
            .is_err()
        {
            return Err(CompletionError::Invalid);
        }
        Ok(Some(receipt))
    }

    fn paired_ticket_origin(&self) -> Result<String, SerialCompletionError> {
        require_authority_history(self.repository)?;
        let remote = publication::matching_remote(self.repository, self.remote)?;
        if remote != publication::matching_remote(self.repository, "origin")? {
            return Err(SerialCompletionError::Binding);
        }
        Ok(remote)
    }

    fn require_paired_ticket_origin(
        &self,
        authority: Option<&PairedOwnerObservation>,
    ) -> Result<(), CompletionError> {
        if let Some(authority) = authority
            && !self
                .paired_ticket_origin()
                .is_ok_and(|remote| remote == authority.ticket_origin)
        {
            return Err(CompletionError::OwnerChanged);
        }
        Ok(())
    }

    fn owner(&self, identity: Ulid) -> Result<(String, Owner), CompletionError> {
        let mut refs = self.refs(&[OWNER_REF])?;
        let oid = refs
            .remove(OWNER_REF)
            .ok_or(CompletionError::OwnerChanged)?;
        let owner = self.read_owner(&oid)?;
        if owner.identity != identity {
            return Err(CompletionError::OwnerChanged);
        }
        Ok((oid, owner))
    }

    fn read_owner(&self, oid: &str) -> Result<Owner, CompletionError> {
        let owner: Owner = self.read_marker(OWNER_REF, oid)?;
        let valid_version = match (owner.version, &owner.paired) {
            (VERSION, None) => true,
            (PAIRED_OWNER_VERSION, Some(paired)) => paired.valid_for(owner.identity),
            _ => false,
        };
        if owner.branch != self.branch || !valid_version {
            return Err(CompletionError::Invalid);
        }
        Ok(owner)
    }

    fn current_claim(
        &self,
        name: &str,
        reservation: &CompletionReservation,
    ) -> Result<(String, RefMarker), CompletionError> {
        let claims = GitRefCas::new(self.repository, self.remote);
        let (oid, current) = claims
            .read(name)
            .map_err(|_| CompletionError::RemoteUnconfirmed)?
            .ok_or(CompletionError::ClaimChanged)?;
        if current.metadata.get(COMPLETION_RESERVATION_KEY)
            != Some(&reservation.request.operation.to_string())
        {
            return Err(CompletionError::ClaimChanged);
        }
        let admitted: RefMarker = self.read_marker(
            &reservation_ref(reservation.request.operation),
            &reservation.admitted_claim,
        )?;
        if oid != reservation.admitted_claim
            && (current.worker != admitted.worker
                || current.claim_id != admitted.claim_id
                || current.fencing != admitted.fencing
                || current.claimed_at != admitted.claimed_at
                || current.acquired_at_ms != admitted.acquired_at_ms)
        {
            return Err(CompletionError::ClaimChanged);
        }
        Ok((oid, current))
    }

    fn check_reserved_owner(
        &self,
        reservation: &CompletionReservation,
    ) -> Result<Owner, CompletionError> {
        let (oid, owner) = self.owner(reservation.request.owner)?;
        if oid != reservation.owner_marker
            || owner.state != OwnerState::Reserved(reservation.request.operation)
        {
            return Err(CompletionError::OwnerChanged);
        }
        Ok(owner)
    }

    /// Also validate the exact Ready parent when an identical admission won a
    /// concurrent push, or its acknowledgement was lost.
    fn check_reserved_admission(
        &self,
        reservation: &CompletionReservation,
        paired: Option<&PairedOwnerObservation>,
    ) -> Result<(), CompletionError> {
        let owner = self.check_reserved_owner(reservation)?;
        let Some(paired) = paired else {
            return owner.require_authority(&reservation.owner_marker, None);
        };
        let parents =
            stdout(self.graph_git(&["show", "-s", "--format=%P", &reservation.owner_marker]))
                .ok_or(CompletionError::OwnerChanged)?;
        owner.require_authority(parents.trim(), Some(paired))
    }

    fn reservation(
        &self,
        name: &str,
    ) -> Result<Option<(String, CompletionReservation)>, CompletionError> {
        let mut refs = self.refs(&[name])?;
        let Some(oid) = refs.remove(name) else {
            return Ok(None);
        };
        let reservation: CompletionReservation = self.read_marker(name, &oid)?;
        if reservation.version != VERSION
            || reservation.branch != self.branch
            || !valid_oid(&reservation.owner_marker)
            || !valid_oid(&reservation.admitted_claim)
        {
            return Err(CompletionError::Invalid);
        }
        Self::validate_request(&reservation.request)?;
        Ok(Some((oid, reservation)))
    }

    fn validate_request(request: &CompletionRequest) -> Result<(), CompletionError> {
        [
            &request.branch_base,
            &request.completed_ticket,
            &request.claim,
            &request.publication,
        ]
        .into_iter()
        .all(|oid| valid_oid(oid))
        .then_some(())
        .ok_or(CompletionError::Invalid)
    }

    fn verify_ticket_commit(&self, request: &CompletionRequest) -> Result<(), CompletionError> {
        let parents =
            stdout(self.graph_git(&["show", "-s", "--format=%P", &request.completed_ticket]));
        if parents.is_none_or(|parents| parents.trim() != request.branch_base) {
            return Err(CompletionError::Invalid);
        }
        let changes = stdout(self.git(&[
            "diff-tree",
            "--no-commit-id",
            "--no-renames",
            "--raw",
            "-r",
            "-z",
            &request.branch_base,
            &request.completed_ticket,
        ]))
        .ok_or(CompletionError::Invalid)?;
        let mut fields = changes.split_terminator('\0');
        let change = fields.next().ok_or(CompletionError::Invalid)?;
        let path = fields.next().ok_or(CompletionError::Invalid)?;
        let file_name = format!("{}.md", request.ticket);
        let path_parts = path.split('/').collect::<Vec<_>>();
        let ["tickets", shard, file] = path_parts.as_slice() else {
            return Err(CompletionError::Invalid);
        };
        if fields.next().is_some()
            || !change.starts_with(":100644 100644 ")
            || !change.ends_with(" M")
            || shard.len() != 2
            || *file != file_name
        {
            return Err(CompletionError::Invalid);
        }
        let before = self.ticket_at(&request.branch_base, path)?;
        let completed = self.ticket_at(&request.completed_ticket, path)?;
        if before.id != request.ticket
            || before.status != Status::Started
            || completed.id != request.ticket
            || completed.slug != before.slug
            || completed.status != Status::Completed
            || completed.completed_at.is_none()
            || completed.claimed_by.is_some()
            || completed.claim_lease_expires_at.is_some()
            || completed.started_phase.is_some()
            || completed.up_next
        {
            return Err(CompletionError::Invalid);
        }
        Ok(())
    }

    fn ticket_at(
        &self,
        commit: &str,
        path: &str,
    ) -> Result<hotsheet_model::Ticket, CompletionError> {
        let markdown = stdout(self.git(&["show", &format!("{commit}:{path}")]))
            .ok_or(CompletionError::Invalid)?;
        parse_file(&markdown).map_err(|_| CompletionError::Invalid)
    }

    fn git(&self, args: &[&str]) -> Result<GitOutput, GitError> {
        if self.first_origin.is_none() {
            return authority_git(self.repository, args);
        }
        crate::git::run(self.authority_command().args(args))
    }

    fn authority_command(&self) -> std::process::Command {
        let mut command = self.first_origin.map_or_else(
            || crate::git::command_in(self.repository),
            |origin| origin.command(self.repository),
        );
        command.arg("--no-replace-objects");
        command
    }

    fn remote_name(&self) -> &str {
        self.first_origin.map_or(self.remote, |origin| &origin.name)
    }

    fn graph_git(&self, args: &[&str]) -> Result<GitOutput, GitError> {
        authority_graph_git(self.repository, args)
    }

    fn refs(&self, names: &[&str]) -> Result<BTreeMap<String, String>, CompletionError> {
        read_authority_refs(self.remote_name(), names, |args| self.git(args))
    }

    fn fetch_object(&self, name: &str, oid: &str) -> Result<(), CompletionError> {
        read_authority_commit(self.remote_name(), name, oid, |args| self.git(args))
    }

    fn read_marker<T: DeserializeOwned>(
        &self,
        name: &str,
        oid: &str,
    ) -> Result<T, CompletionError> {
        self.fetch_object(name, oid)?;
        authority_marker(self.repository, oid)
    }

    fn marker(&self, value: &impl Serialize, parents: &[&str]) -> Result<String, CompletionError> {
        require_authority_history(self.repository)?;
        marker_commit(self.repository, value, parents).map_err(|_| CompletionError::LocalGit)
    }

    fn push(&self, updates: &[RefUpdate<'_>]) -> Result<(), CompletionError> {
        let history = require_authority_history(self.repository)?;
        if self.first_origin.is_none() {
            let fetch_urls = stdout(self.git(&["remote", "get-url", "--all", self.remote]));
            let push_urls =
                stdout(self.git(&["remote", "get-url", "--push", "--all", self.remote]));
            if single_matching_url(fetch_urls, push_urls).is_none() {
                return Err(CompletionError::Invalid);
            }
        }
        let mut args = vec![
            "push".to_owned(),
            "--atomic".into(),
            "--no-follow-tags".into(),
        ];
        args.extend(updates.iter().map(|update| {
            format!(
                "--force-with-lease={}:{}",
                update.name,
                update.previous.unwrap_or("")
            )
        }));
        args.push(self.remote_name().to_owned());
        args.extend(
            updates
                .iter()
                .map(|update| format!("{}:{}", update.next.unwrap_or(""), update.name)),
        );
        let args = args.iter().map(String::as_str).collect::<Vec<_>>();
        if !crate::git::has_complete_managed_history(&history) {
            return Err(CompletionError::IncompleteHistory);
        }
        self.git(&args)
            .map(drop)
            .map_err(|_| CompletionError::RemoteUnconfirmed)
    }
}

fn require_authority_history(repository: &Path) -> Result<std::path::PathBuf, CompletionError> {
    crate::git::managed_history_directory(repository).ok_or(CompletionError::IncompleteHistory)
}

/// stdout of a successful run; `None` for any failure (HS2-J1FHYM).
fn stdout(result: Result<GitOutput, GitError>) -> Option<String> {
    result.ok().map(|output| output.stdout_lossy())
}

/// The fetch URL listing of a remote whose fetch and push listings both succeeded and
/// name the same single URL; `None` otherwise.
fn single_matching_url(fetch: Option<String>, push: Option<String>) -> Option<String> {
    let (fetch, push) = (fetch?, push?);
    (fetch.lines().count() == 1 && fetch == push).then_some(fetch)
}

fn authority_git(repository: &Path, args: &[&str]) -> Result<GitOutput, GitError> {
    let mut command = vec!["--no-replace-objects"];
    command.extend_from_slice(args);
    git(repository, &command)
}

/// [`authority_git`] for a history read, refused (as a [`GitError::Spawn`] carrying
/// [`CompletionError::IncompleteHistory`]) when grafts or a shallow boundary could hide
/// part of the graph before or after the read.
fn authority_graph_git(repository: &Path, args: &[&str]) -> Result<GitOutput, GitError> {
    let refused = || {
        Err(GitError::Spawn {
            args: args.join(" "),
            source: std::io::Error::other(CompletionError::IncompleteHistory.to_string()),
        })
    };
    let Ok(history) = require_authority_history(repository) else {
        return refused();
    };
    let result = authority_git(repository, args);
    if !crate::git::has_complete_managed_history(&history) {
        return refused();
    }
    result
}

fn authority_refs(
    repository: &Path,
    remote: &str,
    names: &[&str],
) -> Result<BTreeMap<String, String>, CompletionError> {
    read_authority_refs(remote, names, |args| authority_git(repository, args))
}

fn read_authority_refs(
    remote: &str,
    names: &[&str],
    git: impl FnOnce(&[&str]) -> Result<GitOutput, GitError>,
) -> Result<BTreeMap<String, String>, CompletionError> {
    let mut args = vec!["ls-remote", "--refs", remote];
    args.extend_from_slice(names);
    let listing = stdout(git(&args)).ok_or(CompletionError::RemoteUnconfirmed)?;
    let mut refs = BTreeMap::new();
    for line in listing.lines() {
        let (oid, name) = line.split_once('\t').ok_or(CompletionError::Invalid)?;
        if !valid_oid(oid)
            || !names.contains(&name)
            || refs.insert(name.to_owned(), oid.to_owned()).is_some()
        {
            return Err(CompletionError::Invalid);
        }
    }
    Ok(refs)
}

fn fetch_authority_commit(
    repository: &Path,
    remote: &str,
    name: &str,
    oid: &str,
) -> Result<(), CompletionError> {
    read_authority_commit(remote, name, oid, |args| authority_git(repository, args))
}

fn read_authority_commit(
    remote: &str,
    name: &str,
    oid: &str,
    git: impl Fn(&[&str]) -> Result<GitOutput, GitError>,
) -> Result<(), CompletionError> {
    let object = format!("{oid}^{{commit}}");
    let present = || git(&["cat-file", "-e", &object]).is_ok();
    if present() {
        return Ok(());
    }
    if git(&[
        "fetch",
        "--quiet",
        "--no-tags",
        "--no-write-fetch-head",
        "--refmap=",
        remote,
        name,
    ])
    .is_ok()
        && present()
    {
        Ok(())
    } else {
        Err(CompletionError::RemoteUnconfirmed)
    }
}

fn authority_marker<T: DeserializeOwned>(
    repository: &Path,
    oid: &str,
) -> Result<T, CompletionError> {
    let message = stdout(authority_git(
        repository,
        &["show", "-s", "--format=%B", oid],
    ))
    .ok_or(CompletionError::LocalGit)?;
    serde_json::from_str(&message).map_err(|_| CompletionError::Invalid)
}

struct RefUpdate<'a> {
    name: &'a str,
    previous: Option<&'a str>,
    next: Option<&'a str>,
}

impl<'a> RefUpdate<'a> {
    fn create(name: &'a str, next: &'a str) -> Self {
        Self {
            name,
            previous: None,
            next: Some(next),
        }
    }

    fn change(name: &'a str, previous: &'a str, next: &'a str) -> Self {
        Self {
            name,
            previous: Some(previous),
            next: Some(next),
        }
    }
}

fn reservation_ref(operation: Ulid) -> String {
    format!("refs/hotsheet/completion-reservations/{operation}")
}

fn receipt_ref(operation: Ulid) -> String {
    format!("refs/hotsheet/completion-receipts/{operation}")
}

fn valid_oid(oid: &str) -> bool {
    oid.len() == 40
        && oid
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        && oid.bytes().any(|byte| byte != b'0')
}

#[path = "managed_completion_admission.rs"]
mod admission;
#[path = "managed_first_owner.rs"]
mod first_owner;
#[path = "managed_publication.rs"]
mod publication;
#[path = "managed_completion_serial.rs"]
mod serial;
use admission::ClaimCheck;
pub(crate) use admission::admission_ref;
pub use admission::{AdmissionRequest, CompletionAdmission};
pub use publication::{
    CodeOwnerAcquisition, GithubCodeOrigin, GithubRepository, GithubRun, PublicationCheck,
    VerifiedPublication,
};
pub use serial::{
    PublicationEvidence, PublicationRun, ReceiptCycle, ReceiptRefusal, ReplayedReceipt,
    SerialCompletion, SerialCompletionError, SerialExecution, VerifiedCompletion,
};

#[cfg(test)]
#[path = "managed_completion_tests.rs"]
mod tests;
