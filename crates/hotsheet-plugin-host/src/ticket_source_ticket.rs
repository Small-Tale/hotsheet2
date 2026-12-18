//! Ticket responses and attachment markup shared by hosts and provider executables.

use hotsheet_model::{
    AiFeedback, AnnotationArrowHead, AnnotationPoint, AnnotationShape, AttachmentActor, ClaimEvent,
    ImageCrop, MediaAnnotation, OrchestrationLink, ReviewRequest, Timestamp,
};
use hotsheet_plugin_protocol::{PluginError, v1};
use hotsheet_ticketing::ProjectTicketRef;
use hotsheet_ticketing::wire::{ApiAttachment, ApiNote, ApiTicket};
use v1::ticket_source_annotation::Shape;

use crate::ticket_source_mapping::{
    confidence, decode_actor, encode_actor, enum_name, invalid, parse, parse_enum,
};

/// Converts provider-owned response fields to the typed ticket-source shape.
pub fn encode_ticket(ticket: ApiTicket) -> Result<v1::TicketSourceTicket, PluginError> {
    if ticket.connection_id.is_empty() || ticket.native_id.is_empty() {
        return Err(invalid("ticket identity"));
    }
    Ok(v1::TicketSourceTicket {
        ticket: Some(v1::TicketSourceRef {
            connection_id: ticket.connection_id,
            native_id: ticket.native_id,
        }),
        native_url: ticket.native_url,
        concurrency_token: ticket.concurrency_token,
        slug: ticket.slug,
        title: ticket.title,
        details: ticket.details,
        category: ticket.category,
        priority: enum_name(ticket.priority)?,
        status: enum_name(ticket.status)?,
        started_phase: ticket.started_phase.map(enum_name).transpose()?,
        up_next: ticket.up_next,
        feedback_needed: ticket.feedback_needed,
        needs_review: ticket.needs_review,
        tags: ticket.tags,
        blocked_by: ticket.blocked_by,
        blocked_reason: ticket.blocked_reason,
        group: ticket.group,
        created_at: ticket.created_at,
        created_by: ticket.created_by.as_ref().map(encode_actor).transpose()?,
        updated_at: ticket.updated_at,
        completed_at: ticket.completed_at,
        verified_at: ticket.verified_at,
        closed_at: ticket.closed_at,
        close_reason: ticket.close_reason.map(enum_name).transpose()?,
        duplicate_of: ticket.duplicate_of,
        transfer_operation_id: ticket.transfer_operation_id,
        transferred_from: ticket.transferred_from,
        copied_from: ticket.copied_from,
        assignees: ticket.assignees,
        reviews: ticket
            .review_requests
            .into_iter()
            .map(encode_review)
            .collect::<Result<_, _>>()?,
        notes: ticket
            .notes
            .into_iter()
            .map(encode_note)
            .collect::<Result<_, _>>()?,
        attachments: ticket
            .attachments
            .into_iter()
            .map(encode_attachment)
            .collect::<Result<_, _>>()?,
        warnings: ticket.warnings,
        latest_confidence: ticket.latest_confidence.map(u32::from),
        claimed_by: ticket.claimed_by,
        claim_lease_expires_at: ticket.claim_lease_expires_at,
        claim_started_at: ticket.claim_started_at,
        claim_eta_at: ticket.claim_eta_at,
        worker_label: ticket.worker_label,
        claim_count: ticket.claim_count,
        claim_history: ticket
            .claim_history
            .into_iter()
            .map(encode_claim)
            .collect::<Result<_, _>>()?,
        started_phase_since: ticket.started_phase_since,
        started_phase_estimate_ms: ticket.started_phase_estimate_ms,
        follow_ups: ticket
            .follow_ups
            .into_iter()
            .map(encode_project_ref)
            .collect(),
        orchestration_links: ticket
            .orchestration_links
            .into_iter()
            .map(encode_orchestration_link)
            .collect::<Result<_, _>>()?,
        legacy_number: ticket.legacy_number,
        source_schema: Some(ticket.schema),
        milestone: ticket.milestone,
        due_on: ticket.due_on,
    })
}

/// Validates a ticket's scope and restores its provider projection. The caller
/// applies project-local overlays after this boundary.
pub fn decode_ticket(
    expected_connection_id: &str,
    ticket: v1::TicketSourceTicket,
) -> Result<ApiTicket, PluginError> {
    let id = ticket.ticket.ok_or_else(|| invalid("ticket identity"))?;
    if id.connection_id.is_empty()
        || id.connection_id != expected_connection_id
        || id.native_id.is_empty()
    {
        return Err(invalid("ticket connection scope"));
    }
    Ok(ApiTicket {
        qualified_id: format!("{}:{}", id.connection_id, id.native_id),
        connection_id: id.connection_id,
        id: id.native_id.clone(),
        native_id: id.native_id,
        native_url: ticket.native_url,
        concurrency_token: ticket.concurrency_token,
        pending_operation_ids: vec![],
        slug: ticket.slug,
        title: ticket.title,
        details: ticket.details,
        category: ticket.category,
        priority: parse_enum("priority", ticket.priority)?,
        status: parse_enum("status", ticket.status)?,
        started_phase: ticket
            .started_phase
            .map(|value| parse_enum("started_phase", value))
            .transpose()?,
        up_next: ticket.up_next,
        feedback_needed: ticket.feedback_needed,
        needs_review: ticket.needs_review,
        tags: ticket.tags,
        blocked_by: ticket.blocked_by,
        follow_ups: ticket
            .follow_ups
            .into_iter()
            .map(decode_project_ref)
            .collect::<Result<_, _>>()?,
        orchestration_links: ticket
            .orchestration_links
            .into_iter()
            .map(decode_orchestration_link)
            .collect::<Result<_, _>>()?,
        follow_up_link_error: None,
        blocked_reason: ticket.blocked_reason,
        group: ticket.group,
        milestone: ticket.milestone,
        due_on: ticket.due_on,
        created_at: ticket.created_at,
        created_by: ticket.created_by.map(decode_actor).transpose()?,
        updated_at: ticket.updated_at,
        completed_at: ticket.completed_at,
        verified_at: ticket.verified_at,
        closed_at: ticket.closed_at,
        close_reason: ticket
            .close_reason
            .map(|value| parse_enum("close reason", value))
            .transpose()?,
        duplicate_of: ticket.duplicate_of,
        copied_from: ticket.copied_from,
        transfer_operation_id: ticket.transfer_operation_id,
        transferred_from: ticket.transferred_from,
        moved_to_store: None,
        moved_at: None,
        claimed_by: ticket.claimed_by,
        claim_lease_expires_at: ticket.claim_lease_expires_at,
        claim_eta_at: ticket.claim_eta_at,
        claim_started_at: ticket.claim_started_at,
        started_phase_since: ticket.started_phase_since,
        started_phase_estimate_ms: ticket.started_phase_estimate_ms,
        worker_label: ticket.worker_label,
        claim_origin: None,
        claim_standing: None,
        legacy_number: ticket.legacy_number,
        claim_count: ticket.claim_count,
        claim_history: ticket
            .claim_history
            .into_iter()
            .map(decode_claim)
            .collect::<Result<_, _>>()?,
        assignees: ticket.assignees,
        review_requests: ticket
            .reviews
            .into_iter()
            .map(decode_review)
            .collect::<Result<_, _>>()?,
        schema: ticket.source_schema.unwrap_or(1),
        notes: ticket
            .notes
            .into_iter()
            .map(decode_note)
            .collect::<Result<_, _>>()?,
        latest_confidence: ticket
            .latest_confidence
            .map(|value| confidence("latest confidence", value))
            .transpose()?,
        attachments: ticket
            .attachments
            .into_iter()
            .map(decode_attachment)
            .collect::<Result<_, _>>()?,
        warnings: ticket.warnings,
        auto_context: vec![],
    })
}

fn encode_project_ref(reference: ProjectTicketRef) -> v1::TicketSourceProjectRef {
    v1::TicketSourceProjectRef {
        project_id: reference.project_id,
        ticket: Some(v1::TicketSourceRef {
            connection_id: reference.connection_id,
            native_id: reference.native_id,
        }),
    }
}

fn decode_project_ref(
    reference: v1::TicketSourceProjectRef,
) -> Result<ProjectTicketRef, PluginError> {
    let ticket = reference
        .ticket
        .ok_or_else(|| invalid("follow-up identity"))?;
    Ok(ProjectTicketRef {
        project_id: reference.project_id,
        connection_id: ticket.connection_id,
        native_id: ticket.native_id,
    })
}

fn encode_orchestration_link(
    link: OrchestrationLink,
) -> Result<v1::TicketSourceOrchestrationLink, PluginError> {
    Ok(v1::TicketSourceOrchestrationLink {
        target_id: link.target_id,
        connection_id: link.connection_id,
        native_id: link.native_id,
        relation: enum_name(link.relation)?,
        operation_id: link.operation_id,
    })
}

fn decode_orchestration_link(
    link: v1::TicketSourceOrchestrationLink,
) -> Result<OrchestrationLink, PluginError> {
    Ok(OrchestrationLink {
        target_id: link.target_id,
        connection_id: link.connection_id,
        native_id: link.native_id,
        relation: parse_enum("orchestration relation", link.relation)?,
        operation_id: link.operation_id,
    })
}

pub(crate) fn encode_review(review: ReviewRequest) -> Result<v1::TicketSourceReview, PluginError> {
    Ok(v1::TicketSourceReview {
        who: review.who,
        kind: enum_name(review.kind)?,
        by: review.by.to_string(),
        at: review.at.to_string(),
        requested_by: review.requested_by,
    })
}

fn decode_review(review: v1::TicketSourceReview) -> Result<ReviewRequest, PluginError> {
    Ok(ReviewRequest {
        who: review.who,
        kind: parse_enum("review kind", review.kind)?,
        by: parse("review author", &review.by)?,
        at: Timestamp::new(review.at),
        requested_by: review.requested_by,
    })
}

fn encode_claim(claim: ClaimEvent) -> Result<v1::TicketSourceClaimEvent, PluginError> {
    Ok(v1::TicketSourceClaimEvent {
        id: claim.id.to_string(),
        kind: enum_name(claim.kind)?,
        worker: claim.worker,
        at: claim.at.to_string(),
        lease_expires_at: claim.lease_expires_at.map(|value| value.to_string()),
        eta_at: claim.eta_at.map(|value| value.to_string()),
        worker_label: claim.worker_label,
        host: claim.host,
    })
}

fn decode_claim(claim: v1::TicketSourceClaimEvent) -> Result<ClaimEvent, PluginError> {
    Ok(ClaimEvent {
        id: parse("claim id", &claim.id)?,
        kind: parse_enum("claim event kind", claim.kind)?,
        worker: claim.worker,
        at: Timestamp::new(claim.at),
        lease_expires_at: claim.lease_expires_at.map(Timestamp::new),
        eta_at: claim.eta_at.map(Timestamp::new),
        worker_label: claim.worker_label,
        host: claim.host,
        reason: None,
        holder: None,
    })
}

pub(crate) fn encode_feedback(
    feedback: AiFeedback,
) -> Result<v1::TicketSourceFeedback, PluginError> {
    Ok(v1::TicketSourceFeedback {
        target: feedback.target,
        rating: feedback.rating.map(enum_name).transpose()?,
        explanation: feedback.explanation,
    })
}

pub(crate) fn decode_feedback(
    feedback: v1::TicketSourceFeedback,
) -> Result<AiFeedback, PluginError> {
    Ok(AiFeedback {
        target: feedback.target,
        rating: feedback
            .rating
            .map(|rating| parse_enum("feedback rating", rating))
            .transpose()?,
        explanation: feedback.explanation,
    })
}

fn encode_note(note: ApiNote) -> Result<v1::TicketSourceNote, PluginError> {
    Ok(v1::TicketSourceNote {
        id: note.id,
        hotsheet_note_id: note.hotsheet_note_id,
        kind: enum_name(note.kind)?,
        kind_explicit: note.kind_explicit,
        created_at: note.created_at,
        edited_at: note.edited_at,
        summary: note.summary,
        confidence: note.confidence.map(u32::from),
        feedback_for: note.feedback_for,
        feedback_request: note.feedback_request,
        response_to: note.response_to,
        ai_feedback: note.ai_feedback.map(encode_feedback).transpose()?,
        human_edited: note.human_edited,
        actor: note.actor.as_ref().map(encode_actor).transpose()?,
        text: note.text,
    })
}

fn decode_note(note: v1::TicketSourceNote) -> Result<ApiNote, PluginError> {
    Ok(ApiNote {
        id: note.id,
        hotsheet_note_id: note.hotsheet_note_id,
        kind: parse_enum("note kind", note.kind)?,
        kind_explicit: note.kind_explicit,
        created_at: note.created_at,
        edited_at: note.edited_at,
        summary: note.summary,
        confidence: note
            .confidence
            .map(|value| confidence("note confidence", value))
            .transpose()?,
        feedback_for: note.feedback_for,
        feedback_request: note.feedback_request,
        response_to: note.response_to,
        ai_feedback: note.ai_feedback.map(decode_feedback).transpose()?,
        human_edited: note.human_edited,
        actor: note.actor.map(decode_actor).transpose()?,
        text: note.text,
    })
}

/// Converts provider attachment metadata without retaining any attachment bytes.
pub fn encode_attachment(
    attachment: ApiAttachment,
) -> Result<v1::TicketSourceAttachment, PluginError> {
    let actor = attachment
        .actor
        .map(|actor| {
            Ok::<_, PluginError>(v1::TicketSourceActor {
                role: enum_name(actor.role)?,
                id: actor.identity,
                display_name: actor.display_name,
                on_behalf_of: None,
            })
        })
        .transpose()?;
    Ok(v1::TicketSourceAttachment {
        id: attachment.id,
        filename: attachment.filename,
        created_at: attachment.created_at,
        batch_id: attachment.batch_id,
        batch_label: attachment.batch_label,
        actor,
        purpose: attachment.purpose.map(enum_name).transpose()?,
        annotations: attachment
            .annotations
            .into_iter()
            .map(encode_annotation)
            .collect::<Result<_, _>>()?,
        crop: attachment.crop.map(encode_crop),
        revision: attachment.revision,
    })
}

/// Converts attachment metadata, including crop and shape geometry.
pub fn decode_attachment(
    attachment: v1::TicketSourceAttachment,
) -> Result<ApiAttachment, PluginError> {
    let actor = attachment
        .actor
        .map(|actor| {
            Ok::<_, PluginError>(AttachmentActor {
                identity: actor.id,
                display_name: actor.display_name,
                role: parse_enum("attachment actor role", actor.role)?,
            })
        })
        .transpose()?;
    Ok(ApiAttachment {
        id: attachment.id,
        filename: attachment.filename,
        created_at: attachment.created_at,
        batch_id: attachment.batch_id,
        batch_label: attachment.batch_label,
        actor,
        purpose: attachment
            .purpose
            .map(|value| parse_enum("attachment purpose", value))
            .transpose()?,
        annotations: attachment
            .annotations
            .into_iter()
            .map(decode_annotation)
            .collect::<Result<_, _>>()?,
        crop: attachment.crop.map(decode_crop),
        revision: attachment.revision,
    })
}

pub(crate) fn encode_annotation(
    annotation: MediaAnnotation,
) -> Result<v1::TicketSourceAnnotation, PluginError> {
    let shape = match annotation.shape {
        None => None,
        Some(AnnotationShape::Rect) => Some(Shape::Rect(v1::Empty {})),
        Some(AnnotationShape::Strike) => Some(Shape::Strike(v1::Empty {})),
        Some(AnnotationShape::Freehand { points, closed }) => {
            Some(Shape::Freehand(v1::TicketSourceFreehand {
                points: points.into_iter().map(encode_point).collect(),
                closed: Some(closed),
            }))
        }
        Some(AnnotationShape::Arrow {
            points,
            start_head,
            end_head,
        }) => Some(Shape::Arrow(v1::TicketSourceArrow {
            points: points.into_iter().map(encode_point).collect(),
            start_head: Some(enum_name(start_head)?),
            end_head: Some(enum_name(end_head)?),
        })),
        Some(AnnotationShape::Insertion { point }) => Some(Shape::Insertion(encode_point(point))),
    };
    Ok(v1::TicketSourceAnnotation {
        id: annotation.id,
        bounds: Some(v1::TicketSourceRectangle {
            x: annotation.x,
            y: annotation.y,
            width: annotation.width,
            height: annotation.height,
        }),
        start_ms: annotation.start_ms,
        end_ms: annotation.end_ms,
        text: annotation.text,
        intents: annotation.intents,
        shape,
    })
}

fn decode_annotation(
    annotation: v1::TicketSourceAnnotation,
) -> Result<MediaAnnotation, PluginError> {
    let bounds = annotation
        .bounds
        .ok_or_else(|| invalid("annotation bounds"))?;
    let shape = match annotation.shape {
        None => None,
        Some(Shape::Rect(_)) => Some(AnnotationShape::Rect),
        Some(Shape::Strike(_)) => Some(AnnotationShape::Strike),
        Some(Shape::Freehand(freehand)) => Some(AnnotationShape::Freehand {
            points: freehand.points.into_iter().map(decode_point).collect(),
            closed: freehand.closed.unwrap_or(true),
        }),
        Some(Shape::Arrow(arrow)) => Some(AnnotationShape::Arrow {
            points: arrow.points.into_iter().map(decode_point).collect(),
            start_head: arrow
                .start_head
                .map(|value| parse_enum("arrow start head", value))
                .transpose()?
                .unwrap_or(AnnotationArrowHead::None),
            end_head: arrow
                .end_head
                .map(|value| parse_enum("arrow end head", value))
                .transpose()?
                .unwrap_or(AnnotationArrowHead::Closed),
        }),
        Some(Shape::Insertion(point)) => Some(AnnotationShape::Insertion {
            point: decode_point(point),
        }),
    };
    Ok(MediaAnnotation {
        id: annotation.id,
        x: bounds.x,
        y: bounds.y,
        width: bounds.width,
        height: bounds.height,
        start_ms: annotation.start_ms,
        end_ms: annotation.end_ms,
        text: annotation.text,
        shape,
        intents: annotation.intents,
    })
}

fn encode_point(point: AnnotationPoint) -> v1::TicketSourcePoint {
    v1::TicketSourcePoint {
        x: point.x,
        y: point.y,
    }
}

fn decode_point(point: v1::TicketSourcePoint) -> AnnotationPoint {
    AnnotationPoint {
        x: point.x,
        y: point.y,
    }
}

pub(crate) fn encode_crop(crop: ImageCrop) -> v1::TicketSourceRectangle {
    v1::TicketSourceRectangle {
        x: crop.x,
        y: crop.y,
        width: crop.width,
        height: crop.height,
    }
}

fn decode_crop(crop: v1::TicketSourceRectangle) -> ImageCrop {
    ImageCrop {
        x: crop.x,
        y: crop.y,
        width: crop.width,
        height: crop.height,
    }
}
