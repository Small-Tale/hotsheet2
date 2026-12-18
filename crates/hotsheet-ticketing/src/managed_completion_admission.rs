//! Pending completion admission for batch members (HS2-QPHVC6, maintainer choice A of
//! HS2-Q0SN8S, "Reserve at handoff").
//!
//! A serial reservation binds the ticket-branch base, the completed ticket commit and
//! the code publication, and moves the single completion owner to `Reserved`. None of
//! those exist when a batch member hands off: the batch's shipping commit appears only
//! after the shared smoke gate, and the owner finalizes one member at a time. So the
//! worker records an admission while its exact claim is still live:
//!
//! - one atomic push keys the claim marker with the operation and creates
//!   `refs/hotsheet/completion-admissions/<operation>`;
//! - the owner and the canonical branch are untouched and no publication is bound, so
//!   every member of a batch can hold an admission at once;
//! - the keyed claim survives the worker's release and the expiry sweep, and a new
//!   claimant still replaces it, which fences the admission.
//!
//! At batch green (unstaged) or promotion (staged) the integrator finalizes each member
//! through the unchanged serial reservation and terminal transaction, with the admitted
//! claim identity standing in for the live lease. Each operation still has one
//! reservation and one receipt, so a replay never writes twice. A red or aborted batch
//! abandons the admission instead.

use serde::{Deserialize, Serialize};

use hotsheet_model::Ulid;

use super::{
    CompletionError, CompletionReceipt, CompletionRequest, CompletionReservation, CompletionStore,
    RefUpdate, VERSION, receipt_ref, reservation_ref, valid_oid,
};
use crate::gitref_cas::{COMPLETION_RESERVATION_KEY, GitRefCas, RefMarker};

/// The worker's handoff intent: the exact live claim it held and the operation that
/// will complete the ticket. It names no owner, base or publication; those are bound
/// when the batch finalizes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdmissionRequest {
    pub operation: Ulid,
    pub ticket: Ulid,
    pub claim: String,
}

/// Durable evidence that the remote admitted an exact live claim for one operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletionAdmission {
    version: u8,
    branch: String,
    pub request: AdmissionRequest,
    /// The keyed claim marker the admission wrote, whose identity later authorizes
    /// the reservation in place of the expired lease.
    pub admitted_claim: String,
}

/// What authorizes the exact claim in the serial reservation transaction.
pub(super) enum ClaimCheck<'a, F> {
    /// The serial protocol: the lease must still be live at admission.
    Live(F),
    /// A pending admission recorded while the lease was live.
    Admitted {
        anchor: &'a str,
        admission: &'a CompletionAdmission,
    },
}

pub(super) fn admission_ref(operation: Ulid) -> String {
    format!("refs/hotsheet/completion-admissions/{operation}")
}

impl CompletionStore<'_> {
    /// Admit `request` while its exact claim is live. Replaying an identical admission,
    /// even after the lease expired or from another clone, returns it without a write.
    pub fn admit(
        &self,
        request: &AdmissionRequest,
        now_ms: impl FnOnce() -> u64,
    ) -> Result<CompletionAdmission, CompletionError> {
        if !valid_oid(&request.claim) {
            return Err(CompletionError::Invalid);
        }
        if let Some((_, existing)) = self.admission(request.operation)? {
            return if existing.request == *request {
                Ok(existing)
            } else {
                Err(CompletionError::OperationConflict)
            };
        }
        let reservation = reservation_ref(request.operation);
        let receipt = receipt_ref(request.operation);
        if !self.refs(&[&reservation, &receipt])?.is_empty() {
            return Err(CompletionError::OperationConflict);
        }
        let claim_ref = GitRefCas::ticket_ref(&request.ticket);
        let (claim_oid, mut claim) = GitRefCas::new(self.repository, self.remote)
            .read(&claim_ref)
            .map_err(|_| CompletionError::RemoteUnconfirmed)?
            .filter(|(oid, claim)| oid == &request.claim && !claim.claim_id.is_empty())
            .ok_or(CompletionError::ClaimChanged)?;
        if claim.metadata.contains_key(COMPLETION_RESERVATION_KEY) {
            return Err(CompletionError::OperationConflict);
        }
        claim.metadata.insert(
            COMPLETION_RESERVATION_KEY.into(),
            request.operation.to_string(),
        );
        let admission = CompletionAdmission {
            version: VERSION,
            branch: self.branch.to_owned(),
            request: request.clone(),
            admitted_claim: self.marker(&claim, &[&claim_oid])?,
        };
        let name = admission_ref(request.operation);
        let marker = self.marker(&admission, &[&admission.admitted_claim])?;
        if !claim.is_live(now_ms()) {
            return Err(CompletionError::ClaimChanged);
        }
        let pushed = self.push(&[
            RefUpdate::change(&claim_ref, &claim_oid, &admission.admitted_claim),
            RefUpdate::create(&name, &marker),
        ]);
        // A lost acknowledgement, or an identical admission from another host that won
        // the race, still leaves this exact intent current.
        match self.admission(request.operation)? {
            Some((_, confirmed)) if confirmed.request == admission.request => Ok(confirmed),
            Some(_) => Err(CompletionError::OperationConflict),
            None => Err(pushed.err().unwrap_or(CompletionError::RemoteUnconfirmed)),
        }
    }

    /// Read the admission of `operation`, if the remote holds one.
    pub fn admission(
        &self,
        operation: Ulid,
    ) -> Result<Option<(String, CompletionAdmission)>, CompletionError> {
        let name = admission_ref(operation);
        let mut refs = self.refs(&[&name])?;
        let Some(oid) = refs.remove(&name) else {
            return Ok(None);
        };
        let admission: CompletionAdmission = self.read_marker(&name, &oid)?;
        if admission.version != VERSION
            || admission.branch != self.branch
            || admission.request.operation != operation
            || !valid_oid(&admission.request.claim)
            || !valid_oid(&admission.admitted_claim)
        {
            return Err(CompletionError::Invalid);
        }
        Ok(Some((oid, admission)))
    }

    /// Reserve an admitted operation with its now-known base, completed ticket and
    /// publication. `request.claim` is the current keyed claim marker; its identity must
    /// still be the admitted one, but its lease may have expired.
    pub fn reserve_admitted(
        &self,
        request: &CompletionRequest,
    ) -> Result<CompletionReservation, CompletionError> {
        let (anchor, admission) = self
            .admission(request.operation)?
            .ok_or(CompletionError::MissingReservation)?;
        if admission.request.ticket != request.ticket {
            return Err(CompletionError::OperationConflict);
        }
        self.reserve_checked(
            request,
            ClaimCheck::Admitted::<fn() -> u64> {
                anchor: &anchor,
                admission: &admission,
            },
            false,
            None,
        )
        .map(|(_, reservation)| reservation)
    }

    /// Finalize one admitted member at batch green or promotion. Exactly once: an
    /// existing receipt is returned, and an existing reservation is finished as
    /// recorded rather than replaced by a newly prepared candidate.
    pub fn finalize_admitted(
        &self,
        request: &CompletionRequest,
    ) -> Result<CompletionReceipt, CompletionError> {
        if let Some(receipt) = self.receipt(request.operation)? {
            return if receipt.request.ticket == request.ticket {
                Ok(receipt)
            } else {
                Err(CompletionError::OperationConflict)
            };
        }
        if self
            .admission(request.operation)?
            .is_some_and(|(_, admission)| admission.request.ticket != request.ticket)
        {
            return Err(CompletionError::OperationConflict);
        }
        if self
            .reservation(&reservation_ref(request.operation))?
            .is_none()
        {
            self.reserve_admitted(request)?;
        }
        self.finalize(request.owner, request.operation)
    }

    /// Retire a red or aborted member's admission. A surviving admitted claim loses its
    /// operation key in the same atomic push; the canonical branch is never touched. Once
    /// a reservation exists, only the serial `abandon` or the receipt decides it.
    pub fn abandon_admission(&self, operation: Ulid) -> Result<(), CompletionError> {
        let (anchor, admission) = self
            .admission(operation)?
            .ok_or(CompletionError::MissingReservation)?;
        let reservation = reservation_ref(operation);
        let receipt = receipt_ref(operation);
        if !self.refs(&[&reservation, &receipt])?.is_empty() {
            return Err(CompletionError::OperationConflict);
        }
        let name = admission_ref(operation);
        let retire = RefUpdate {
            name: &name,
            previous: Some(&anchor),
            next: None,
        };
        let claim_ref = GitRefCas::ticket_ref(&admission.request.ticket);
        let current = GitRefCas::new(self.repository, self.remote)
            .read(&claim_ref)
            .map_err(|_| CompletionError::RemoteUnconfirmed)?;
        let pushed = match current {
            Some((oid, mut claim))
                if claim.metadata.get(COMPLETION_RESERVATION_KEY)
                    == Some(&operation.to_string())
                    && self.admitted_identity(&admission, &claim)? =>
            {
                claim.metadata.remove(COMPLETION_RESERVATION_KEY);
                let next = self.marker(&claim, &[&oid])?;
                self.push(&[RefUpdate::change(&claim_ref, &oid, &next), retire])
            }
            _ => self.push(&[retire]),
        };
        if self.admission(operation)?.is_none() {
            return Ok(());
        }
        Err(pushed.err().unwrap_or(CompletionError::RemoteUnconfirmed))
    }

    /// Whether `current` is the same claim attempt the admission keyed: renewal may
    /// change its lease, but never its holder, attempt or fencing.
    pub(super) fn admitted_identity(
        &self,
        admission: &CompletionAdmission,
        current: &RefMarker,
    ) -> Result<bool, CompletionError> {
        let admitted: RefMarker = self.read_marker(
            &admission_ref(admission.request.operation),
            &admission.admitted_claim,
        )?;
        Ok(current.worker == admitted.worker
            && current.claim_id == admitted.claim_id
            && current.fencing == admitted.fencing
            && current.claimed_at == admitted.claimed_at
            && current.acquired_at_ms == admitted.acquired_at_ms)
    }
}
