//! Exact, replayable code and findings review returns (HS2-65ETRJ/HS2-AEBJYN).

use super::*;
use hotsheet_model::{NoteKind, Timestamp, Ulid};

impl Coordinator {
    /// Preserve a rejected handoff, allowing a new operation to assign its corrections.
    /// Ticket and mailbox checks share the mutation lock, so a concurrent claim cannot
    /// slip between the released-claim check and the durable return.
    pub fn review_return(
        &self,
        integrator: &str,
        generation: &str,
        now: time::OffsetDateTime,
        id: &str,
        evidence_note: &str,
    ) -> std::result::Result<(), CoordinationError> {
        let note_id = Ulid::from_string(evidence_note)
            .map_err(|error| CoordinationError::Invalid(error.to_string()))?;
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
        store.with_ticket_transaction(|| {
            self.change_transaction::<_, CoordinationError>(|state| {
                Self::integrator(state, integrator, generation, now.unix_timestamp())?;
                // HS2-SHA5NM: under pr-review an integrating handoff whose pull request
                // requested changes or was closed returns from integration.
                let pull_request_return = self.pull_request_returnable(state, id);
                let a = state
                    .assignments
                    .get_mut(id)
                    .ok_or_else(|| CoordinationError::NotFound("unknown assignment".into()))?;
                ensure_coordination!(
                    a.ticket.connection_id == git_connection_id(&store),
                    CoordinationError::UnsupportedSource(format!(
                        "provider review-return verification is unsupported for this connection; {}",
                        self.unsupported_source(&a.ticket.connection_id)?
                    ))
                );
                if a.returned_for_review() {
                    ensure_coordination!(
                        a.recovery_note.as_deref() == Some(evidence_note),
                        CoordinationError::Conflict("review return already recorded with different evidence".into())
                    );
                    return Ok(());
                }
                let original_evidence = match a.handoff.as_ref() {
                    Some(HandoffEvidence::Findings { note_id }) => {
                        ensure_coordination!(
                            matches!(a.phase, Phase::Handoff | Phase::Verifying),
                            CoordinationError::Conflict(
                                "only a findings handoff or verification can be returned for review".into()
                            )
                        );
                        note_id.as_str()
                    }
                    _ => {
                        ensure_coordination!(
                            a.phase == Phase::Handoff
                                || (pull_request_return && a.phase == Phase::Integrating),
                            CoordinationError::Conflict("only a handoff can be returned for review".into())
                        );
                        a.commit.as_deref().ok_or_else(|| CoordinationError::Corrupt("handoff has no commit".into()))?
                    }
                };
                let ticket_id = Ulid::from_string(&a.ticket.native_id)
                    .map_err(|error| CoordinationError::Corrupt(error.to_string()))?;
                let ticket = store.read_ticket(&ticket_id)?;
                ensure_coordination!(
                    ops::is_open(&ticket)
                        && ops::claim_available(&ticket, &Timestamp::from_datetime(now)),
                    CoordinationError::Conflict("review return requires an open ticket without a live claim".into())
                );
                if matches!(a.handoff, Some(HandoffEvidence::Findings { .. })) {
                    if a.phase == Phase::Verifying {
                        ensure_coordination!(
                            ticket.claimed_by.is_none(),
                            CoordinationError::Conflict(
                                "release the integrator claim before returning findings verification".into()
                            )
                        );
                    }
                    let original_note = Ulid::from_string(original_evidence)
                        .map_err(|error| CoordinationError::Corrupt(error.to_string()))?;
                    ensure_coordination!(
                        ticket.notes.iter().any(|note| note.id == original_note
                            && note.kind == NoteKind::Regular
                            && note.text.lines().next() == Some("## Findings handoff")
                            && note.text.lines().skip(1).any(|line| !line.trim().is_empty())),
                        CoordinationError::Conflict(
                            "original regular Findings handoff note must exist with findings on this exact ticket".into()
                        )
                    );
                }
                ensure_coordination!(
                    ticket.notes.iter().any(|note| note.id == note_id
                        && note.kind == NoteKind::Regular
                        && note.text.lines().any(|line| line == "## Review return")
                        && note.text.split_whitespace().any(|word| word == id)
                        && note.text.split_whitespace().any(|word| word == original_evidence)),
                    CoordinationError::Conflict(
                        "regular Review return note must exist on this exact ticket and name the assignment id and exact original handoff evidence"
                            .into()
                    )
                );
                a.phase = Phase::Blocked;
                a.recovery_note = Some(evidence_note.into());
                a.record_transition(TransitionKind::ReviewReturn, now, Role::Integrator, integrator)
                    .map_err(|error| CoordinationError::Conflict(error.to_string()))?;
                Ok(())
            })
        })
    }
}
