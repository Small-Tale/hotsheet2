//! Lossless mappings between the ticketing core and generated ticket-source requests (HS2-5P32MR).

use std::time::Duration;

use hotsheet_model::{Confidence, NoteActor, NoteKind, Timestamp};
use hotsheet_plugin_protocol::{PluginError, v1};
use hotsheet_ticketing::advisory_claim::{AdvisoryClaim, AdvisoryClaimProjection};
use hotsheet_ticketing::checkout_order::{AfterKey, MergeKey};
use hotsheet_ticketing::ops::{
    NoteEditInput, NoteMetadataInput, SortKey, TicketCollection, TicketQuery,
};
use hotsheet_ticketing::provider::{
    MutationContext, ProviderCapabilities, ProviderDraft, ProviderMutationTiming, ProviderPatch,
    TicketRef, TransferProvenance,
};
use serde::{Serialize, de::DeserializeOwned, de::value::StringDeserializer};

use v1::ticket_source_string_change::Change;

use crate::ticket_source_ticket::decode_feedback;

/// Builds a qualified query without changing any filter or continuation.
pub fn encode_query(
    connection_id: &str,
    query: &TicketQuery,
) -> Result<v1::TicketSourceQueryRequest, PluginError> {
    let after_key = query.after_key.as_ref().map(|after| {
        if after.connection_id != connection_id {
            return Err(invalid("after key connection"));
        }
        encode_merge_key(&after.key)
    });
    Ok(v1::TicketSourceQueryRequest {
        connection_id: connection_id.to_string(),
        filters: Some(encode_filters(query)?),
        limit: query
            .limit
            .map(|limit| u32::try_from(limit).map_err(|_| invalid("limit")))
            .transpose()?,
        page_after: query.page_after.map(|value| value.to_string()),
        after_key: after_key.transpose()?,
    })
}

/// Reads every query filter, including false values and explicit zero bounds.
pub fn decode_query(request: v1::TicketSourceQueryRequest) -> Result<TicketQuery, PluginError> {
    let mut query = decode_filters(request.filters.unwrap_or_default())?;
    query.limit = request
        .limit
        .map(|limit| usize::try_from(limit).map_err(|_| invalid("limit")))
        .transpose()?;
    query.page_after = request
        .page_after
        .map(|value| parse("page_after", &value))
        .transpose()?;
    query.after_key = request
        .after_key
        .map(|key| {
            Ok(AfterKey {
                key: decode_merge_key(key)?,
                connection_id: request.connection_id,
            })
        })
        .transpose()?;
    Ok(query)
}

/// Encodes the filters shared by query, opaque page, and keyset calls.
pub fn encode_filters(query: &TicketQuery) -> Result<v1::TicketSourceFilters, PluginError> {
    Ok(v1::TicketSourceFilters {
        status: query.status.map(enum_name).transpose()?,
        collection: query.collection.map(collection_name).map(str::to_owned),
        priority: query.priority.map(enum_name).transpose()?,
        category: query.category.clone(),
        tags: query.tags.clone(),
        text: query.text.clone(),
        up_next_only: query.up_next_only,
        open_only: query.open_only,
        close_reason: query.close_reason.map(enum_name).transpose()?,
        closed: query.closed,
        assignee: query.assignee.clone(),
        review_requested: query.review_requested.clone(),
        review_by: query.review_by.clone(),
        needs_review: query.needs_review,
        ai_created: query.ai_created,
        claimed: query.claimed,
        blocked: query.blocked,
        group: query.group.clone(),
        group_ids: query.group_ids.clone(),
        has_group: query.has_group,
        milestone_ids: query
            .milestone_ids
            .clone()
            .map(|values| v1::TicketSourceStrings { values }),
        has_milestone: query.has_milestone,
        due_before: query.due_before.clone(),
        due_milestone_ids: query.due_milestone_ids.clone(),
        created_after: query.created_after.clone(),
        created_before: query.created_before.clone(),
        updated_after: query.updated_after.clone(),
        updated_before: query.updated_before.clone(),
        completed_after: query.completed_after.clone(),
        completed_before: query.completed_before.clone(),
        verified_after: query.verified_after.clone(),
        verified_before: query.verified_before.clone(),
        has_attachment: query.has_attachment,
        has_media_annotation: query.has_media_annotation,
        attachment_patterns: query.attachment_patterns.clone(),
        min_confidence: query.min_confidence.map(u32::from),
        max_confidence: query.max_confidence.map(u32::from),
        sort: Some(sort_name(query.sort).to_string()),
        descending: query.descending,
    })
}

/// Decodes the filters shared by query, opaque page, and keyset calls.
pub fn decode_filters(filter: v1::TicketSourceFilters) -> Result<TicketQuery, PluginError> {
    Ok(TicketQuery {
        status: filter
            .status
            .map(|value| parse_enum("status", value))
            .transpose()?,
        collection: filter
            .collection
            .map(|value| parse("collection", &value))
            .transpose()?,
        priority: filter
            .priority
            .map(|value| parse_enum("priority", value))
            .transpose()?,
        category: filter.category,
        tags: filter.tags,
        text: filter.text,
        up_next_only: filter.up_next_only,
        open_only: filter.open_only,
        close_reason: filter
            .close_reason
            .map(|value| parse_enum("close_reason", value))
            .transpose()?,
        closed: filter.closed,
        assignee: filter.assignee,
        review_requested: filter.review_requested,
        review_by: filter.review_by,
        needs_review: filter.needs_review,
        ai_created: filter.ai_created,
        claimed: filter.claimed,
        blocked: filter.blocked,
        group: filter.group,
        group_ids: filter.group_ids,
        has_group: filter.has_group,
        milestone_ids: filter.milestone_ids.map(|list| list.values),
        has_milestone: filter.has_milestone,
        due_before: filter.due_before,
        due_milestone_ids: filter.due_milestone_ids,
        created_after: filter.created_after,
        created_before: filter.created_before,
        updated_after: filter.updated_after,
        updated_before: filter.updated_before,
        completed_after: filter.completed_after,
        completed_before: filter.completed_before,
        verified_after: filter.verified_after,
        verified_before: filter.verified_before,
        has_attachment: filter.has_attachment,
        has_media_annotation: filter.has_media_annotation,
        attachment_patterns: filter.attachment_patterns,
        min_confidence: filter
            .min_confidence
            .map(|value| confidence("min_confidence", value))
            .transpose()?,
        max_confidence: filter
            .max_confidence
            .map(|value| confidence("max_confidence", value))
            .transpose()?,
        sort: filter
            .sort
            .map(|value| parse("sort", &value))
            .transpose()?
            .unwrap_or_default(),
        descending: filter.descending,
        ..Default::default()
    })
}

/// Encodes the stable global ordering key of a row from any connection.
pub fn encode_merge_key(key: &MergeKey) -> Result<v1::TicketSourceMergeKey, PluginError> {
    let (connection_id, native_id) = key
        .qualified_id
        .split_once(':')
        .ok_or_else(|| invalid("qualified continuation"))?;
    if connection_id.is_empty() || native_id.is_empty() || native_id != key.native_id {
        return Err(invalid("qualified continuation"));
    }
    Ok(v1::TicketSourceMergeKey {
        ticket: Some(v1::TicketSourceRef {
            connection_id: connection_id.to_string(),
            native_id: native_id.to_string(),
        }),
        title: key.title.clone(),
        created_at: key.created_at.clone(),
        updated_at: key.updated_at.clone(),
        priority_rank: u32::from(key.priority_rank),
        status_rank: u32::from(key.status_rank),
        confidence_rank: u32::from(key.confidence_rank),
    })
}

/// Reads a value-keyset cursor without coercing or rewriting native ids.
pub fn decode_merge_key(key: v1::TicketSourceMergeKey) -> Result<MergeKey, PluginError> {
    let ticket = key.ticket.ok_or_else(|| invalid("continuation ticket"))?;
    if ticket.connection_id.is_empty() || ticket.native_id.is_empty() {
        return Err(invalid("qualified continuation"));
    }
    Ok(MergeKey {
        qualified_id: format!("{}:{}", ticket.connection_id, ticket.native_id),
        native_id: ticket.native_id,
        title: key.title,
        created_at: key.created_at,
        updated_at: key.updated_at,
        priority_rank: u8::try_from(key.priority_rank).map_err(|_| invalid("priority rank"))?,
        status_rank: u8::try_from(key.status_rank).map_err(|_| invalid("status rank"))?,
        confidence_rank: u8::try_from(key.confidence_rank)
            .map_err(|_| invalid("confidence rank"))?,
    })
}

/// Builds a write request without changing presence, provenance, or edit tokens.
pub fn encode_update(
    ticket: v1::TicketSourceRef,
    now: &Timestamp,
    patch: &ProviderPatch,
) -> Result<v1::TicketSourceUpdateRequest, PluginError> {
    let started_phase = patch
        .started_phase
        .map(|phase| phase.map(enum_name).transpose())
        .transpose()?;
    Ok(v1::TicketSourceUpdateRequest {
        ticket: Some(ticket),
        now: now.to_string(),
        expected_token: patch.expected_token.clone(),
        title: patch.title.clone(),
        details: patch.details.clone(),
        category: patch.category.clone(),
        priority: patch.priority.map(enum_name).transpose()?,
        status: patch.status.map(enum_name).transpose()?,
        started_phase: encode_string_change(started_phase),
        tags: patch
            .tags
            .clone()
            .map(|values| v1::TicketSourceStrings { values }),
        up_next: patch.up_next,
        blocked_by: patch
            .blocked_by
            .clone()
            .map(|values| v1::TicketSourceStrings { values }),
        blocked_reason: encode_string_change(patch.blocked_reason.clone()),
        group: encode_string_change(patch.group.clone()),
        actor: patch.actor.as_ref().map(encode_actor).transpose()?,
        milestone: encode_string_change(patch.milestone.clone()),
        due_on: encode_string_change(patch.due_on.clone()),
    })
}

/// Decodes provider-owned fields and keeps leave, clear and empty writes distinct.
pub fn decode_update(
    request: v1::TicketSourceUpdateRequest,
) -> Result<(v1::TicketSourceRef, Timestamp, ProviderPatch), PluginError> {
    let ticket = request.ticket.ok_or_else(|| invalid("ticket"))?;
    if ticket.connection_id.is_empty() || ticket.native_id.is_empty() {
        return Err(invalid("ticket"));
    }
    let started_phase = decode_string_change("started_phase", request.started_phase)?
        .map(|phase| {
            phase
                .map(|value| parse_enum("started_phase", value))
                .transpose()
        })
        .transpose()?;
    Ok((
        ticket,
        Timestamp::new(request.now),
        ProviderPatch {
            expected_token: request.expected_token,
            title: request.title,
            details: request.details,
            category: request.category,
            priority: request
                .priority
                .map(|value| parse_enum("priority", value))
                .transpose()?,
            status: request
                .status
                .map(|value| parse_enum("status", value))
                .transpose()?,
            started_phase,
            tags: request.tags.map(|list| list.values),
            up_next: request.up_next,
            blocked_by: request.blocked_by.map(|list| list.values),
            blocked_reason: decode_string_change("blocked_reason", request.blocked_reason)?,
            milestone: decode_string_change("milestone", request.milestone)?,
            due_on: decode_string_change("due_on", request.due_on)?,
            group: decode_string_change("group", request.group)?,
            actor: request.actor.map(decode_actor).transpose()?,
        },
    ))
}

pub fn encode_mutation_timing(timing: ProviderMutationTiming) -> v1::TicketSourceMutationTiming {
    let nanos = |value: Duration| value.as_nanos().try_into().unwrap_or(u64::MAX);
    v1::TicketSourceMutationTiming {
        remote_read_nanos: nanos(timing.remote_read),
        token_check_nanos: nanos(timing.token_check),
        remote_write_nanos: nanos(timing.remote_write),
        acknowledgement_nanos: nanos(timing.acknowledgement),
        queue_wait_nanos: nanos(timing.queue_wait),
    }
}

pub fn decode_mutation_timing(timing: v1::TicketSourceMutationTiming) -> ProviderMutationTiming {
    ProviderMutationTiming {
        remote_read: Duration::from_nanos(timing.remote_read_nanos),
        token_check: Duration::from_nanos(timing.token_check_nanos),
        remote_write: Duration::from_nanos(timing.remote_write_nanos),
        acknowledgement: Duration::from_nanos(timing.acknowledgement_nanos),
        queue_wait: Duration::from_nanos(timing.queue_wait_nanos),
    }
}

pub(crate) fn encode_actor(actor: &NoteActor) -> Result<v1::TicketSourceActor, PluginError> {
    Ok(v1::TicketSourceActor {
        role: enum_name(actor.role)?,
        id: actor.id.clone(),
        display_name: None,
        on_behalf_of: actor
            .on_behalf_of
            .map(|principal| principal.as_str().to_owned()),
    })
}

/// A plugin actor as Hot Sheet authorship. A creator's `on_behalf_of` (HS2-BZQ5V6) must be
/// `human` on an `ai` actor; anything else is refused like an unknown role.
pub(crate) fn decode_actor(actor: v1::TicketSourceActor) -> Result<NoteActor, PluginError> {
    let role = parse_enum("actor role", actor.role)?;
    let on_behalf_of = actor
        .on_behalf_of
        .map(|principal| {
            hotsheet_model::OnBehalfOf::parse(&principal)
                .ok()
                .filter(|_| role == hotsheet_model::AttachmentActorRole::Ai)
                .ok_or_else(|| invalid("actor on_behalf_of"))
        })
        .transpose()?;
    Ok(NoteActor {
        role,
        id: actor.id,
        on_behalf_of,
    })
}

pub(crate) fn encode_string_change(
    value: Option<Option<String>>,
) -> Option<v1::TicketSourceStringChange> {
    value.map(|change| v1::TicketSourceStringChange {
        change: Some(match change {
            Some(value) => Change::Set(value),
            None => Change::Clear(v1::Empty {}),
        }),
    })
}

fn decode_string_change(
    field: &str,
    value: Option<v1::TicketSourceStringChange>,
) -> Result<Option<Option<String>>, PluginError> {
    match value {
        None => Ok(None),
        Some(value) => match value.change {
            Some(Change::Set(value)) => Ok(Some(Some(value))),
            Some(Change::Clear(_)) => Ok(Some(None)),
            None => Err(invalid(field)),
        },
    }
}

fn collection_name(collection: TicketCollection) -> &'static str {
    match collection {
        TicketCollection::Queue => "queue",
        TicketCollection::Archive => "archive",
        TicketCollection::Trash => "trash",
        TicketCollection::All => "all",
    }
}

fn sort_name(sort: SortKey) -> &'static str {
    match sort {
        SortKey::Id => "id",
        SortKey::Created => "created",
        SortKey::Updated => "updated",
        SortKey::Priority => "priority",
        SortKey::Status => "status",
        SortKey::Title => "title",
        SortKey::Confidence => "confidence",
    }
}

pub(crate) fn parse_enum<T: DeserializeOwned>(
    field: &str,
    value: String,
) -> Result<T, PluginError> {
    T::deserialize(StringDeserializer::<serde::de::value::Error>::new(value))
        .map_err(|_| invalid(field))
}

pub(crate) fn parse<T: std::str::FromStr>(field: &str, value: &str) -> Result<T, PluginError> {
    value.parse().map_err(|_| invalid(field))
}

pub(crate) fn enum_name<T: Serialize>(value: T) -> Result<String, PluginError> {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(name)) => Ok(name),
        _ => Err(PluginError::internal("expected a ticket model enum name")),
    }
}

pub(crate) fn confidence(field: &str, value: u32) -> Result<u8, PluginError> {
    Confidence::new(u64::from(value))
        .map(Confidence::get)
        .map_err(|_| invalid(field))
}

pub(crate) fn invalid(field: &str) -> PluginError {
    PluginError::invalid_argument(format!("invalid ticket-source {field}"))
}

pub(crate) fn encode_mutation(context: MutationContext) -> v1::TicketSourceMutation {
    v1::TicketSourceMutation {
        now: context.now.to_string(),
        generated_id: context.generated_id.to_string(),
    }
}

pub(crate) fn capabilities(description: v1::TicketSourceDescription) -> ProviderCapabilities {
    let supports = |feature| description.features.iter().any(|name| name == feature);
    ProviderCapabilities {
        // An installed source is always reached through its plugin, never a native store.
        native_store: false,
        create: supports("create"),
        update: supports("update"),
        close: supports("close"),
        notes: supports("notes"),
        note_kind_edit: supports("note_kind_edit"),
        note_response_link: supports("note_response_link"),
        note_edit: supports("note_edit"),
        note_delete: supports("note_delete"),
        attachments: supports("attachments"),
        attachment_edit: supports("attachment_edit"),
        attachment_delete: supports("attachment_delete"),
        attachment_crop: supports("attachment_crop"),
        assignment: supports("assignment"),
        review_requests: supports("review_requests"),
        dependencies: supports("dependencies"),
        up_next: supports("up_next"),
        close_reasons: supports("close_reasons"),
        claims: supports("claims"),
        milestones: supports("milestones"),
        due_dates: supports("due_dates"),
        advisory_claims: supports("advisory_claims"),
        // No ticket-source method batches arbitrary writes, so none can be advertised.
        atomic_batch: false,
        // HS2-9953F3: ReportNotWorking stages evidence and reopens in one call.
        not_working_report: supports("not_working_report"),
        note_confidence: supports("note_confidence"),
        ai_feedback: supports("ai_feedback"),
        offline_mutation: supports("offline_mutation"),
        write_behind: supports("write_behind"),
        history: supports("history"),
        watch: supports("watch"),
        provider_idempotency: supports("provider_idempotency"),
        // HS2-9953F3: GroupDirectory and SetGroupOfMembers keep plugin native ids.
        groups: supports("groups"),
        query_fields: description.query_fields,
    }
}

pub(crate) fn decode_advisory_projection(
    reply: v1::TicketSourceAdvisoryProjection,
) -> Result<AdvisoryClaimProjection, PluginError> {
    Ok(AdvisoryClaimProjection {
        claims: reply
            .claims
            .into_iter()
            .map(|claim| AdvisoryClaim {
                worker: claim.worker,
                operation_id: claim.operation_id,
                expires_unix_ms: claim.expires_unix_ms,
            })
            .collect(),
        conflicted: reply.conflicted,
        invalid_markers: usize::try_from(reply.invalid_markers)
            .map_err(|_| PluginError::invalid_argument("invalid advisory marker count"))?,
    })
}

/// Converts a scoped first-party creation request to the existing provider draft.
pub fn decode_create(
    request: v1::TicketSourceCreateRequest,
) -> Result<(MutationContext, ProviderDraft), PluginError> {
    let transfer = request
        .transfer
        .map(|transfer| {
            let source = transfer.source.ok_or_else(|| invalid("transfer source"))?;
            if source.connection_id.is_empty()
                || source.native_id.is_empty()
                || transfer.operation_id.is_empty()
            {
                return Err(invalid("transfer provenance"));
            }
            Ok(TransferProvenance {
                operation_id: transfer.operation_id,
                source: TicketRef {
                    connection_id: source.connection_id,
                    native_id: source.native_id,
                },
            })
        })
        .transpose()?;
    Ok((
        decode_mutation(request.mutation)?,
        ProviderDraft {
            title: request.title,
            category: request.category,
            priority: parse_enum("priority", request.priority)?,
            status: parse_enum("status", request.status)?,
            details: request.details,
            tags: request.tags,
            up_next: request.up_next,
            blocked_by: request.blocked_by,
            transfer,
            created_by: request.created_by.map(decode_actor).transpose()?,
            group: request.group,
            milestone: request.milestone,
            due_on: request.due_on,
        },
    ))
}

/// Converts an append operation without defaulting away explicitly supplied metadata.
pub fn decode_add_note(
    request: v1::TicketSourceAddNoteRequest,
) -> Result<(MutationContext, NoteKind, NoteMetadataInput, String), PluginError> {
    Ok((
        decode_mutation(request.mutation)?,
        parse_enum("note kind", request.kind)?,
        NoteMetadataInput {
            kind_explicit: request.kind_explicit,
            summary: request.summary,
            confidence: request.confidence.map(decode_confidence).transpose()?,
            actor: request.actor.map(decode_actor).transpose()?,
            ai_feedback: request.ai_feedback.map(decode_feedback).transpose()?,
            human_edited: request.human_edited,
            response_to: request.response_to,
        },
        request.text,
    ))
}

/// Converts note edit fields, preserving explicit clear and the prompt-edit guard.
pub fn decode_edit_note(
    request: v1::TicketSourceEditNoteRequest,
) -> Result<NoteEditInput, PluginError> {
    use v1::ticket_source_confidence_change::Change as ConfidenceChange;
    let confidence = request
        .confidence
        .map(|field| match field.change {
            Some(ConfidenceChange::Set(value)) => decode_confidence(value).map(Some),
            Some(ConfidenceChange::Clear(_)) => Ok(None),
            None => Err(invalid("note confidence change")),
        })
        .transpose()?;
    Ok(NoteEditInput {
        kind: request
            .kind
            .map(|kind| parse_enum("note kind", kind))
            .transpose()?,
        text: request.text,
        summary: decode_string_change("note summary", request.summary)?,
        confidence,
        actor: request.actor.map(decode_actor).transpose()?,
        allow_feedback_prompt_edit: request.allow_feedback_prompt_edit,
        response_to: decode_string_change("note response", request.response_to)?,
    })
}

fn decode_mutation(
    context: Option<v1::TicketSourceMutation>,
) -> Result<MutationContext, PluginError> {
    let context = context.ok_or_else(|| invalid("mutation context"))?;
    Ok(MutationContext {
        now: Timestamp::new(context.now),
        generated_id: parse("mutation id", &context.generated_id)?,
    })
}

fn decode_confidence(value: u32) -> Result<Confidence, PluginError> {
    Confidence::new(u64::from(value)).map_err(|_| invalid("note confidence"))
}

/// Restore a stable core capability without storing arbitrary plugin strings in
/// the provider error's static capability field.
pub(crate) fn unsupported_capability(reported: &str, requested: &'static str) -> &'static str {
    const PROVIDER_FIELDS: &[&str] = &[
        "assignment requires provider-native numeric user ids",
        "attachment_crop",
        "attachments",
        "blocked_reason",
        "bounded advisory claim property capacity",
        "bounded advisory claim property scan",
        "claims",
        "close transitions require project workflow mapping",
        "complete numeric assignee ids",
        "current credential user id",
        "dependencies",
        "due_dates",
        "groups",
        // HS2-3B895S: Jira refuses a non-default initial status on create.
        "initial workflow status",
        "milestones",
        "multiple assignees",
        "note_kind_edit",
        "note_response_link",
        "requested query filter",
        "review_requests",
        "started_phase",
        "status transitions",
        "up_next",
    ];
    PROVIDER_FIELDS
        .iter()
        .copied()
        .find(|capability| *capability == reported)
        .unwrap_or(requested)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HS2-F8SSG1: milestone and due-date support follow the advertised features.
    #[test]
    fn hs2_f8ssg1_milestone_and_due_date_capabilities_follow_features() {
        let describe = |features: &[&str]| {
            capabilities(v1::TicketSourceDescription {
                connection_id: "synthetic".into(),
                features: features.iter().map(|name| (*name).to_string()).collect(),
                query_fields: vec![],
            })
        };
        let none = describe(&[]);
        assert!(!none.milestones && !none.due_dates);
        let milestones = describe(&["milestones"]);
        assert!(milestones.milestones && !milestones.due_dates);
        let both = describe(&["milestones", "due_dates"]);
        assert!(both.milestones && both.due_dates);
        assert_eq!(unsupported_capability("milestones", "update"), "milestones");
        assert_eq!(unsupported_capability("due_dates", "update"), "due_dates");
        assert_eq!(
            unsupported_capability("initial workflow status", "create"),
            "initial workflow status"
        );
    }
}
