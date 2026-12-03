//! The ticket-remote transaction for cooperative managed completion (HS2-7J9J01).
//! The integration caller supplies an already reviewed ticket commit and code
//! publication evidence. This layer only compares and updates Git refs.

use std::collections::BTreeMap;
use std::path::Path;

use hotsheet_model::{Status, Ulid, parse_file};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::distclaim::git;
use crate::gitref_cas::{COMPLETION_RESERVATION_KEY, GitRefCas, RefMarker, marker_commit};

const OWNER_REF: &str = "refs/hotsheet/completion-owner";
const VERSION: u8 = 1;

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
}

impl Owner {
    fn new(branch: &str, identity: Ulid, state: OwnerState) -> Self {
        Self {
            version: VERSION,
            branch: branch.to_owned(),
            identity,
            generation: Ulid::new(),
            state,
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

/// Bound to the canonical branch and the same remote as the Git-ref claim.
/// No worktree or local ticket file is changed by this transaction.
pub struct CompletionStore<'a> {
    repository: &'a Path,
    remote: &'a str,
    branch: &'a str,
}

impl<'a> CompletionStore<'a> {
    pub fn new(claims: &'a GitRefCas, branch: &'a str) -> Result<Self, CompletionError> {
        let result = Self {
            repository: claims.repository(),
            remote: claims.remote(),
            branch,
        };
        if !branch.starts_with("refs/heads/")
            || !result.git(&["check-ref-format", branch]).0
            || result.remote.starts_with('-')
        {
            return Err(CompletionError::Invalid);
        }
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
        if let Some(oid) = expected {
            self.read_owner(oid)?;
        }
        let parents = expected.into_iter().collect::<Vec<_>>();
        let next = self.marker(
            &Owner::new(self.branch, identity, OwnerState::Pending),
            &parents,
        )?;
        self.push(&[RefUpdate {
            name: OWNER_REF,
            previous: expected,
            next: Some(&next),
        }])?;
        Ok(next)
    }

    /// Activate the exact pending owner after the code-side transfer is verified.
    pub fn activate_owner(
        &self,
        identity: Ulid,
        expected: &str,
    ) -> Result<String, CompletionError> {
        let (oid, owner) = self.owner(identity)?;
        if oid != expected || owner.state != OwnerState::Pending {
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
        self.reserve_inner(request, now_ms, false)
    }

    fn reserve_inner(
        &self,
        request: &CompletionRequest,
        now_ms: impl FnOnce() -> u64,
        retain_publication: bool,
    ) -> Result<CompletionReservation, CompletionError> {
        Self::validate_request(request)?;
        let reservation_ref = reservation_ref(request.operation);
        if let Some((_, reservation)) = self.reservation(&reservation_ref)? {
            if reservation.request != *request {
                return Err(CompletionError::OperationConflict);
            }
            self.check_reserved_owner(&reservation)?;
            return Ok(reservation);
        }
        let (owner_oid, owner) = self.owner(request.owner)?;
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
        claim.metadata.insert(
            COMPLETION_RESERVATION_KEY.into(),
            request.operation.to_string(),
        );
        let admitted_claim = self.marker(&claim, &[&claim_oid])?;
        let owner_marker = self.marker(
            &Owner::new(
                self.branch,
                request.owner,
                OwnerState::Reserved(request.operation),
            ),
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
        let reservation_marker = self.marker(&reservation, &parents)?;
        if !claim.is_live(now_ms()) {
            return Err(CompletionError::ClaimChanged);
        }
        let pushed = self.push(&[
            RefUpdate::change(OWNER_REF, &owner_oid, &reservation.owner_marker),
            RefUpdate::change(&claim_ref, &claim_oid, &reservation.admitted_claim),
            RefUpdate::create(&reservation_ref, &reservation_marker),
        ]);
        let reservation = if let Err(error) = pushed {
            let Some((_, confirmed)) = self.reservation(&reservation_ref)? else {
                return Err(error);
            };
            if confirmed.request != *request {
                return Err(CompletionError::OperationConflict);
            }
            confirmed
        } else {
            reservation
        };
        self.check_reserved_owner(&reservation)?;
        Ok(reservation)
    }

    /// Publish once under the reserved claim and owner. Lease time is checked
    /// only at admission. A new claim or owner still fences this write.
    pub fn finalize(
        &self,
        owner_id: Ulid,
        operation: Ulid,
    ) -> Result<CompletionReceipt, CompletionError> {
        if let Some(receipt) = self.receipt(operation)? {
            return Ok(receipt);
        }
        let (reservation_oid, reservation) = self
            .reservation(&reservation_ref(operation))?
            .ok_or(CompletionError::MissingReservation)?;
        let request = &reservation.request;
        if request.operation != operation || request.owner != owner_id {
            return Err(CompletionError::OwnerChanged);
        }
        self.check_reserved_owner(&reservation)?;
        let owner_oid = &reservation.owner_marker;
        let claim_ref = GitRefCas::ticket_ref(&request.ticket);
        let refs = self.refs(&[self.branch])?;
        if refs.get(self.branch) != Some(&request.branch_base) {
            return Err(CompletionError::BranchChanged);
        }
        let (claim_oid, _) = self.current_claim(&claim_ref, &reservation)?;
        self.verify_ticket_commit(request)?;
        let next_owner = self.marker(
            &Owner::new(self.branch, owner_id, OwnerState::Ready),
            &[owner_oid],
        )?;
        let receipt = CompletionReceipt {
            version: VERSION,
            branch: self.branch.to_owned(),
            reservation_marker: reservation_oid,
            request: request.clone(),
        };
        let receipt_oid = self.marker(&receipt, &[&receipt.reservation_marker])?;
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
        let (_, reservation) = self
            .reservation(&reservation_ref(operation))?
            .ok_or(CompletionError::MissingReservation)?;
        if reservation.request.owner != owner_id {
            return Err(CompletionError::OwnerChanged);
        }
        self.check_reserved_owner(&reservation)?;
        let owner_oid = &reservation.owner_marker;
        let next_owner = self.marker(
            &Owner::new(self.branch, owner_id, OwnerState::Ready),
            &[owner_oid],
        )?;
        let owner = RefUpdate::change(OWNER_REF, owner_oid, &next_owner);
        let claim_ref = GitRefCas::ticket_ref(&reservation.request.ticket);
        match self.current_claim(&claim_ref, &reservation) {
            Ok((oid, mut claim)) => {
                claim.metadata.remove(COMPLETION_RESERVATION_KEY);
                let next_claim = self.marker(&claim, &[&oid])?;
                self.push(&[owner, RefUpdate::change(&claim_ref, &oid, &next_claim)])
            }
            Err(CompletionError::ClaimChanged) => self.push(&[owner]),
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
        if !self
            .git(&[
                "merge-base",
                "--is-ancestor",
                &receipt.request.completed_ticket,
                branch_oid,
            ])
            .0
        {
            return Err(CompletionError::Invalid);
        }
        Ok(Some(receipt))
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
        if owner.version != VERSION || owner.branch != self.branch {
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
    ) -> Result<(), CompletionError> {
        let (oid, owner) = self.owner(reservation.request.owner)?;
        if oid != reservation.owner_marker
            || owner.state != OwnerState::Reserved(reservation.request.operation)
        {
            return Err(CompletionError::OwnerChanged);
        }
        Ok(())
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
        let (ok, parents, _) = self.git(&["show", "-s", "--format=%P", &request.completed_ticket]);
        if !ok || parents.trim() != request.branch_base {
            return Err(CompletionError::Invalid);
        }
        let (ok, changes, _) = self.git(&[
            "diff-tree",
            "--no-commit-id",
            "--no-renames",
            "--raw",
            "-r",
            "-z",
            &request.branch_base,
            &request.completed_ticket,
        ]);
        let mut fields = changes.split_terminator('\0');
        let change = fields.next().ok_or(CompletionError::Invalid)?;
        let path = fields.next().ok_or(CompletionError::Invalid)?;
        let file_name = format!("{}.md", request.ticket);
        let path_parts = path.split('/').collect::<Vec<_>>();
        let ["tickets", shard, file] = path_parts.as_slice() else {
            return Err(CompletionError::Invalid);
        };
        if !ok
            || fields.next().is_some()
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
        let (ok, markdown, _) = self.git(&["show", &format!("{commit}:{path}")]);
        if !ok {
            return Err(CompletionError::Invalid);
        }
        parse_file(&markdown).map_err(|_| CompletionError::Invalid)
    }

    fn git(&self, args: &[&str]) -> (bool, String, String) {
        authority_git(self.repository, args)
    }

    fn refs(&self, names: &[&str]) -> Result<BTreeMap<String, String>, CompletionError> {
        authority_refs(self.repository, self.remote, names)
    }

    fn fetch_object(&self, name: &str, oid: &str) -> Result<(), CompletionError> {
        fetch_authority_commit(self.repository, self.remote, name, oid)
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
        marker_commit(self.repository, value, parents).map_err(|_| CompletionError::LocalGit)
    }

    fn push(&self, updates: &[RefUpdate<'_>]) -> Result<(), CompletionError> {
        let (fetch_ok, fetch_urls, _) = self.git(&["remote", "get-url", "--all", self.remote]);
        let (push_ok, push_urls, _) =
            self.git(&["remote", "get-url", "--push", "--all", self.remote]);
        if !fetch_ok || !push_ok || fetch_urls.lines().count() != 1 || fetch_urls != push_urls {
            return Err(CompletionError::Invalid);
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
        args.push(self.remote.to_owned());
        args.extend(
            updates
                .iter()
                .map(|update| format!("{}:{}", update.next.unwrap_or(""), update.name)),
        );
        let args = args.iter().map(String::as_str).collect::<Vec<_>>();
        if self.git(&args).0 {
            Ok(())
        } else {
            Err(CompletionError::RemoteUnconfirmed)
        }
    }
}

fn authority_git(repository: &Path, args: &[&str]) -> (bool, String, String) {
    let mut command = vec!["--no-replace-objects"];
    command.extend_from_slice(args);
    git(repository, &command)
}

fn authority_refs(
    repository: &Path,
    remote: &str,
    names: &[&str],
) -> Result<BTreeMap<String, String>, CompletionError> {
    let mut args = vec!["ls-remote", "--refs", remote];
    args.extend_from_slice(names);
    let (ok, stdout, _) = authority_git(repository, &args);
    if !ok {
        return Err(CompletionError::RemoteUnconfirmed);
    }
    let mut refs = BTreeMap::new();
    for line in stdout.lines() {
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
    let object = format!("{oid}^{{commit}}");
    let present = || authority_git(repository, &["cat-file", "-e", &object]).0;
    if present() {
        return Ok(());
    }
    if authority_git(
        repository,
        &[
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-write-fetch-head",
            "--refmap=",
            remote,
            name,
        ],
    )
    .0 && present()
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
    let (ok, message, _) = authority_git(repository, &["show", "-s", "--format=%B", oid]);
    if !ok {
        return Err(CompletionError::LocalGit);
    }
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

#[path = "managed_publication.rs"]
mod publication;
#[path = "managed_completion_serial.rs"]
mod serial;
pub use publication::{GithubCodeOrigin, GithubRun, PublicationCheck};
pub use serial::{
    PreparedTicketCommit, PublicationEvidence, PublicationRun, ReceiptCycle, SerialCompletion,
    SerialCompletionError, SerialExecution, VerifiedCompletion,
};

#[cfg(test)]
#[path = "managed_completion_tests.rs"]
mod tests;
