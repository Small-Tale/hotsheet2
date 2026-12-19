//! PR-review integration (HS2-SHA5NM): each code handoff reaches `main` through its own
//! pull request, which the code host merges after approval and CI.
//!
//! The pull request ledger lives beside the pool in `pull_requests.json` and is read and
//! written under the pool's `state.lock`, like the batch ledger. It needs no pool schema
//! bump: only a pr-review integrator session (pool schema eight, which every artifact
//! without integration strategies refuses) opens a pull request, so serial pools never
//! have a ledger, and the ledger has its own `version`, which this executable checks.
//!
//! Records are keyed by assignment id. A correction assignment after a review return gets
//! its own record, which may name the same pull request number as the returned one when
//! the correction is pushed to the same `review/<SLUG>` branch.
//!
//! Code-host reads are authoritative and applied with a revision guard: an observation
//! older than the stored `provider_updated_at` is ignored, so a delayed re-read never
//! undoes a newer one.

use std::collections::BTreeMap;

use hotsheet_model::{NoteKind, Timestamp, Ulid};
use serde::{Deserialize, Serialize};
use time::format_description::well_known::Rfc3339;

use super::*;

/// The ledger file in the coordination directory.
pub const PR_LEDGER_FILE: &str = "pull_requests.json";
/// The only ledger version this executable reads and writes.
pub const PR_LEDGER_VERSION: u32 = 1;
/// The review branch prefix; the full branch is `review/<SLUG>`.
pub const REVIEW_BRANCH_PREFIX: &str = "review/";
/// First line of the regular note that returns a pull request's handoff for corrections.
pub const REVIEW_RETURN_HEADING: &str = "## Review return";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PullRequestLedger {
    pub version: u32,
    /// Keyed by assignment id.
    #[serde(default)]
    pub pull_requests: BTreeMap<String, PullRequestRecord>,
}

impl Default for PullRequestLedger {
    fn default() -> Self {
        Self {
            version: PR_LEDGER_VERSION,
            pull_requests: BTreeMap::new(),
        }
    }
}

/// The review state of one pull request, as the code host reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PullRequestState {
    /// Open and awaiting review (or re-review after a new push).
    Open,
    /// Open; a reviewer requested changes on the current head.
    ChangesRequested,
    /// Open; approved with no outstanding change request.
    Approved,
    Merged,
    /// Closed without merging.
    Closed,
}

impl PullRequestState {
    /// Merged or closed: the code host will not change it again.
    pub fn terminal(self) -> bool {
        matches!(self, Self::Merged | Self::Closed)
    }
}

impl std::fmt::Display for PullRequestState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Open => "open",
            Self::ChangesRequested => "changes_requested",
            Self::Approved => "approved",
            Self::Merged => "merged",
            Self::Closed => "closed",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PullRequestRecord {
    pub assignment: String,
    pub ticket: TicketRef,
    pub slug: String,
    /// `owner/name` on the code host.
    pub repository: String,
    /// `review/<SLUG>`.
    pub branch: String,
    /// The branch the pull request merges into.
    pub base: String,
    pub number: u64,
    pub url: String,
    /// The pushed review branch head: the assignment's verified handoff commit.
    pub head_sha: String,
    pub state: PullRequestState,
    /// The commit the code host created on `base` when it merged the pull request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_commit: Option<String>,
    /// RFC 3339 `updated_at` of the newest applied code-host read (the revision guard).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_updated_at: Option<String>,
    /// Unix seconds.
    pub opened_at: i64,
    /// Unix seconds of the newest applied code-host read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_synced_at: Option<i64>,
    /// The latest webhook signal delivery this record was synced after; a newer signal
    /// makes the pool snapshot report the pull request as signaled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_signal: Option<String>,
    /// The `## Review return` note that returned this record's handoff.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_return_note: Option<String>,
}

/// One authoritative code-host read of a pull request, already reduced to a state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestObservation {
    pub number: u64,
    pub state: PullRequestState,
    pub head_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_commit: Option<String>,
    /// RFC 3339.
    pub updated_at: String,
    /// The webhook signal delivery read before this observation, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<String>,
}

/// What applying an observation did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PullRequestOutcome {
    /// Older than the stored read; nothing changed.
    Stale,
    /// Recorded; the assignment did not move.
    Recorded,
    /// Merged: the assignment entered CI; record the integration of `merge_commit`.
    Merged,
    /// Changes requested or closed unmerged: the handoff must be review-returned.
    ReturnNeeded,
}

/// Pull request facts the pool snapshot reports (HS2-SHA5NM). Present once a ledger exists.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestStatus {
    /// Pull requests whose assignment is still integrating, by state.
    pub open: BTreeMap<String, usize>,
    /// Integrating assignments whose pull request has a webhook signal not yet synced:
    /// run `coordination pr-sync`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signaled: Vec<String>,
}

/// What `pr-open` needs before it pushes anything.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PullRequestPreflight {
    pub assignment: Assignment,
    pub title: String,
    /// The record when this assignment already opened its pull request.
    pub existing: Option<PullRequestRecord>,
}

#[derive(Debug, thiserror::Error)]
enum PrLedgerFormatError {
    #[error("invalid pull request ledger: {0}")]
    Decode(String),
    #[error("pull request ledger version {0} is not supported by this executable")]
    UnsupportedVersion(u32),
}

impl From<PrLedgerFormatError> for CoordinationError {
    fn from(error: PrLedgerFormatError) -> Self {
        let message = error.to_string();
        match error {
            PrLedgerFormatError::UnsupportedVersion(_) => Self::UnsupportedVersion(message),
            PrLedgerFormatError::Decode(_) => Self::Corrupt(message),
        }
    }
}

/// The review branch of one ticket slug.
pub fn review_branch(slug: &str) -> Result<String, CoordinationError> {
    let branch = format!("{REVIEW_BRANCH_PREFIX}{slug}");
    super::strategy::validate_staging_branch(&branch)
        .map_err(|_| CoordinationError::Invalid(format!("slug {slug} cannot name a branch")))?;
    Ok(branch)
}

fn parse_instant(at: &str) -> Result<time::OffsetDateTime, CoordinationError> {
    time::OffsetDateTime::parse(at, &Rfc3339).map_err(|error| {
        CoordinationError::Invalid(format!("invalid pull request update time {at}: {error}"))
    })
}

impl Coordinator {
    fn pr_ledger_path(&self) -> PathBuf {
        self.directory.join(PR_LEDGER_FILE)
    }

    fn read_pr_ledger(path: &Path) -> Result<PullRequestLedger, CoordinationError> {
        let ledger = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice::<PullRequestLedger>(&bytes)
                .map_err(|error| PrLedgerFormatError::Decode(error.to_string()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(PullRequestLedger::default());
            }
            Err(error) => return Err(error.into()),
        };
        if ledger.version != PR_LEDGER_VERSION {
            return Err(PrLedgerFormatError::UnsupportedVersion(ledger.version).into());
        }
        Ok(ledger)
    }

    /// Change the pool and the pull request ledger under one lock. The ledger is written
    /// only when it changed, so pools without pr-review never create it.
    fn change_pull_requests<T>(
        &self,
        update: impl FnOnce(&mut State, &mut PullRequestLedger) -> Result<T, CoordinationError>,
    ) -> Result<T, CoordinationError> {
        let path = self.pr_ledger_path();
        self.change_transaction(|state| {
            let mut ledger = Self::read_pr_ledger(&path)?;
            let before = ledger.clone();
            let result = update(state, &mut ledger)?;
            if ledger != before {
                self.persist_pool_json(&ledger, &path)?;
            }
            Ok(result)
        })
    }

    /// The pull request ledger, or `None` when this pool never opened a pull request.
    pub fn pull_request_ledger(&self) -> Result<Option<PullRequestLedger>, CoordinationError> {
        let path = self.pr_ledger_path();
        self.change_transaction(|_| {
            if path.exists() {
                Ok(Some(Self::read_pr_ledger(&path)?))
            } else {
                Ok(None)
            }
        })
    }

    /// Read the ledger while the caller holds the pool lock (snapshot, review return).
    pub(super) fn pull_requests_locked(
        &self,
    ) -> Result<Option<PullRequestLedger>, CoordinationError> {
        let path = self.pr_ledger_path();
        if path.exists() {
            Ok(Some(Self::read_pr_ledger(&path)?))
        } else {
            Ok(None)
        }
    }

    fn review_integrator(
        state: &State,
        id: &str,
        generation: &str,
        now: i64,
    ) -> Result<(), CoordinationError> {
        Self::integrator(state, id, generation, now)?;
        let strategy = Self::active_strategy(state);
        ensure_coordination!(
            strategy.rules().review_integration,
            CoordinationError::Conflict(format!(
                "pull request integration requires an integrator session registered with the pr-review strategy; this session runs {strategy}"
            ))
        );
        Ok(())
    }

    /// Check everything `pr-open` needs before any push or code-host call: the exact
    /// live pr-review integrator, and a code handoff (or this assignment's own open record).
    pub fn pull_request_preflight(
        &self,
        integrator: &str,
        generation: &str,
        now: i64,
        id: &str,
    ) -> Result<PullRequestPreflight, CoordinationError> {
        let (assignment, existing) = self.change_pull_requests(|state, ledger| {
            Self::review_integrator(state, integrator, generation, now)?;
            let a = state
                .assignments
                .get(id)
                .ok_or_else(|| CoordinationError::NotFound(format!("unknown assignment {id}")))?;
            let existing = ledger.pull_requests.get(id).cloned();
            if existing.is_none() {
                Self::openable(a)?;
            }
            Ok((a.clone(), existing))
        })?;
        let title = self.ticket_title(&assignment)?;
        Ok(PullRequestPreflight {
            assignment,
            title,
            existing,
        })
    }

    fn openable(a: &Assignment) -> Result<(), CoordinationError> {
        ensure_coordination!(
            !a.returned_for_review(),
            CoordinationError::Conflict(
                "review-returned handoff is preserved; open a pull request for its correction assignment instead".into()
            )
        );
        ensure_coordination!(
            a.phase == Phase::Handoff,
            CoordinationError::Conflict(format!(
                "only a code handoff opens a pull request; assignment {} is {:?}",
                a.id, a.phase
            ))
        );
        ensure_coordination!(
            matches!(a.handoff, Some(HandoffEvidence::Code { .. })),
            CoordinationError::Conflict("only code handoffs open a pull request".into())
        );
        Ok(())
    }

    /// The ticket title from the selected Git store; the slug for any other source.
    fn ticket_title(&self, a: &Assignment) -> Result<String, CoordinationError> {
        if !self
            .source
            .join(hotsheet_ticketing::STORE_METADATA_FILE)
            .exists()
        {
            return Ok(a.slug.clone());
        }
        let store = FsStore::open_without_maintenance(&self.source)?;
        if a.ticket.connection_id != git_connection_id(&store) {
            return Ok(a.slug.clone());
        }
        let Ok(id) = Ulid::from_string(&a.ticket.native_id) else {
            return Ok(a.slug.clone());
        };
        Ok(store.read_ticket(&id)?.title)
    }

    /// Record an opened pull request and move its code handoff to integrating, atomically.
    /// Idempotent: replaying returns the record already stored for this assignment.
    pub fn pull_request_opened(
        &self,
        integrator: &str,
        generation: &str,
        now: i64,
        record: PullRequestRecord,
    ) -> Result<PullRequestRecord, CoordinationError> {
        ensure_coordination!(
            valid_full_sha(&record.head_sha),
            CoordinationError::Invalid("pull request head must be a full commit SHA".into())
        );
        ensure_coordination!(
            record.number > 0 && record.state == PullRequestState::Open,
            CoordinationError::Invalid("a newly opened pull request must be open".into())
        );
        parse_instant(record.provider_updated_at.as_deref().unwrap_or_default())?;
        // HS2-2SJPCH: provisional work enters integration only as its rule allows.
        self.speculation_integration_rule(&record.assignment)?;
        self.change_pull_requests(|state, ledger| {
            Self::review_integrator(state, integrator, generation, now)?;
            if let Some(existing) = ledger.pull_requests.get(&record.assignment) {
                return Ok(existing.clone());
            }
            let a = state
                .assignments
                .get_mut(&record.assignment)
                .ok_or_else(|| {
                    CoordinationError::NotFound(format!("unknown assignment {}", record.assignment))
                })?;
            Self::openable(a)?;
            ensure_coordination!(
                a.ticket == record.ticket
                    && a.slug == record.slug
                    && a.commit.as_deref() == Some(record.head_sha.as_str()),
                CoordinationError::Conflict(
                    "the pull request must carry this assignment's ticket and exact handoff commit"
                        .into()
                )
            );
            ensure_coordination!(
                record.branch == review_branch(&a.slug)?,
                CoordinationError::Conflict(format!(
                    "the review branch must be {}",
                    review_branch(&a.slug)?
                ))
            );
            a.phase = Phase::Integrating;
            a.record_transition(
                TransitionKind::Integrating,
                time::OffsetDateTime::now_utc(),
                Role::Integrator,
                integrator,
            )
            .map_err(|error| CoordinationError::Conflict(error.to_string()))?;
            let mut stored = record;
            stored.last_synced_at = Some(now);
            ledger
                .pull_requests
                .insert(stored.assignment.clone(), stored.clone());
            Ok(stored)
        })
    }

    /// Apply one authoritative code-host read to an assignment's pull request record.
    /// Merged moves the assignment from integrating to CI; changes requested or closed
    /// unmerged report [`PullRequestOutcome::ReturnNeeded`] for the review return.
    pub fn pull_request_observed(
        &self,
        integrator: &str,
        generation: &str,
        now: i64,
        id: &str,
        observation: PullRequestObservation,
    ) -> Result<(PullRequestRecord, PullRequestOutcome), CoordinationError> {
        let observed_at = parse_instant(&observation.updated_at)?;
        if observation.state == PullRequestState::Merged {
            ensure_coordination!(
                observation
                    .merge_commit
                    .as_deref()
                    .is_some_and(valid_full_sha),
                CoordinationError::Invalid(
                    "a merged pull request needs its full merge commit SHA".into()
                )
            );
        }
        self.change_pull_requests(|state, ledger| {
            Self::review_integrator(state, integrator, generation, now)?;
            let record = ledger.pull_requests.get_mut(id).ok_or_else(|| {
                CoordinationError::NotFound(format!("assignment {id} has no pull request"))
            })?;
            ensure_coordination!(
                record.number == observation.number,
                CoordinationError::Conflict(format!(
                    "assignment {id} has pull request #{}, not #{}",
                    record.number, observation.number
                ))
            );
            let a = state
                .assignments
                .get_mut(id)
                .ok_or_else(|| CoordinationError::NotFound(format!("unknown assignment {id}")))?;
            if let Some(stored) = record.provider_updated_at.as_deref()
                && parse_instant(stored)? > observed_at
            {
                return Ok((record.clone(), PullRequestOutcome::Stale));
            }
            // A record already returned or merged keeps its decision; a later read only
            // refreshes the revision.
            let decided = a.returned_for_review() || matches!(a.phase, Phase::Ci | Phase::Done);
            record.provider_updated_at = Some(observation.updated_at.clone());
            record.last_synced_at = Some(now);
            if observation.signal.is_some() {
                record.last_signal.clone_from(&observation.signal);
            }
            if decided {
                return Ok((record.clone(), PullRequestOutcome::Recorded));
            }
            // A newer push to the review branch belongs to another assignment's record.
            let current_head = observation.head_sha == record.head_sha;
            record.state = match observation.state {
                PullRequestState::ChangesRequested | PullRequestState::Approved
                    if !current_head =>
                {
                    PullRequestState::Open
                }
                state => state,
            };
            let outcome = match record.state {
                PullRequestState::Merged => {
                    record.merge_commit.clone_from(&observation.merge_commit);
                    if a.phase == Phase::Integrating {
                        a.phase = Phase::Ci;
                        a.record_transition(
                            TransitionKind::Ci,
                            time::OffsetDateTime::now_utc(),
                            Role::Integrator,
                            integrator,
                        )
                        .map_err(|error| CoordinationError::Conflict(error.to_string()))?;
                    }
                    PullRequestOutcome::Merged
                }
                PullRequestState::ChangesRequested | PullRequestState::Closed
                    if a.phase == Phase::Integrating =>
                {
                    PullRequestOutcome::ReturnNeeded
                }
                _ => PullRequestOutcome::Recorded,
            };
            Ok((record.clone(), outcome))
        })
    }

    /// Return a pull request's handoff for corrections: reuse or write the regular
    /// `## Review return` note naming the assignment, its handoff commit and the pull
    /// request, then record the review return through [`Self::review_return`], whose
    /// checks stay authoritative (open ticket, no live claim, exact note).
    pub fn pull_request_review_return(
        &self,
        integrator: &str,
        generation: &str,
        now: time::OffsetDateTime,
        id: &str,
        actor: Option<hotsheet_model::NoteActor>,
    ) -> Result<PullRequestRecord, CoordinationError> {
        let ledger = self.pull_request_ledger()?.unwrap_or_default();
        let record = ledger.pull_requests.get(id).cloned().ok_or_else(|| {
            CoordinationError::NotFound(format!("assignment {id} has no pull request"))
        })?;
        ensure_coordination!(
            matches!(
                record.state,
                PullRequestState::ChangesRequested | PullRequestState::Closed
            ),
            CoordinationError::Conflict(format!(
                "pull request #{} is {}; only requested changes or a closed pull request return the handoff",
                record.number, record.state
            ))
        );
        if !self
            .source
            .join(hotsheet_ticketing::STORE_METADATA_FILE)
            .exists()
        {
            return Err(CoordinationError::UnsupportedSource(
                "provider review-return verification is unsupported for this selected source (HS2-3ETJ26)"
                    .into(),
            ));
        }
        let store = FsStore::open_without_maintenance(&self.source)?;
        let ticket_id = Ulid::from_string(&record.ticket.native_id)
            .map_err(|error| CoordinationError::Corrupt(error.to_string()))?;
        let ticket = store.read_ticket(&ticket_id)?;
        let note = match ticket.notes.iter().find(|note| {
            note.kind == NoteKind::Regular
                && note.text.lines().next() == Some(REVIEW_RETURN_HEADING)
                && note.text.split_whitespace().any(|word| word == id)
                && note.text.split_whitespace().any(|word| word == record.url)
        }) {
            Some(note) => note.id.to_string(),
            None => {
                let reason = if record.state == PullRequestState::Closed {
                    "The pull request was closed without merging."
                } else {
                    "A reviewer requested changes on the pull request."
                };
                let text = format!(
                    "{REVIEW_RETURN_HEADING}\n\n\
                     - assignment: {id}\n\
                     - handoff commit: {commit}\n\
                     - pull request: {url}\n\
                     - review branch: {branch}\n\n\
                     {reason} The handoff is preserved; a correction assignment pushes its \
                     corrected commit to the same review branch. Read the review on the code host.",
                    commit = record.head_sha,
                    url = record.url,
                    branch = record.branch,
                );
                let note_id = Ulid::new();
                ops::add_note_with_metadata(
                    &store,
                    &ticket.id,
                    note_id,
                    Timestamp::from_datetime(now),
                    NoteKind::Regular,
                    ops::NoteMetadataInput {
                        kind_explicit: true,
                        summary: Some(format!(
                            "Returned pull request #{} for corrections",
                            record.number
                        )),
                        actor,
                        ..ops::NoteMetadataInput::default()
                    },
                    text,
                )?;
                note_id.to_string()
            }
        };
        self.review_return(integrator, generation, now, id, &note)?;
        self.change_pull_requests(|_, ledger| {
            let stored = ledger.pull_requests.get_mut(id).ok_or_else(|| {
                CoordinationError::Corrupt(format!("assignment {id} lost its pull request"))
            })?;
            stored.review_return_note = Some(note.clone());
            Ok(stored.clone())
        })
    }

    /// Whether the review return of an integrating assignment is legal: only under
    /// pr-review, and only for a pull request that requested changes or was closed.
    pub(super) fn pull_request_returnable(&self, state: &State, id: &str) -> bool {
        Self::active_strategy(state).rules().review_integration
            && self
                .pull_requests_locked()
                .ok()
                .flatten()
                .and_then(|ledger| ledger.pull_requests.get(id).map(|r| r.state))
                .is_some_and(|state| {
                    matches!(
                        state,
                        PullRequestState::ChangesRequested | PullRequestState::Closed
                    )
                })
    }

    /// The snapshot's pull request facts, read under the pool lock.
    pub(super) fn pull_request_status(
        &self,
        state: &State,
        ledger: &PullRequestLedger,
    ) -> PullRequestStatus {
        let mut status = PullRequestStatus::default();
        for record in ledger.pull_requests.values() {
            let integrating = state
                .assignments
                .get(&record.assignment)
                .is_some_and(|a| a.phase == Phase::Integrating);
            if !integrating {
                continue;
            }
            *status.open.entry(record.state.to_string()).or_default() += 1;
            let signal = hotsheet_ticketing::pr_signals::read(
                &self.registry_home,
                &record.repository,
                record.number,
            );
            if signal.is_some_and(|signal| Some(&signal.delivery) != record.last_signal.as_ref()) {
                status.signaled.push(record.assignment.clone());
            }
        }
        status
    }
}

#[cfg(test)]
#[path = "pull_request_tests.rs"]
mod tests;
