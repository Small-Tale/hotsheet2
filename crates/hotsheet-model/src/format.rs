//! Read/write the on-disk ticket file: **YAML frontmatter** + a Markdown **body**
//! (`details`) + an optional `## Notes` section. This is the parser the whole system
//! is built against (`docs/17-ticket-file-format.md` §17.4) and the migrator is
//! conformance-tested against (`docs/07` §7.2.1).
//!
//! Guarantees:
//! - **Round-trip stable** — `parse_file(to_file_string(t))` reproduces `t`, and
//!   re-serializing is byte-identical for a canonical file.
//! - **Unknown frontmatter keys preserved** in [`Ticket::extra`] (forward-compat).
//! - **Never panics** on arbitrary input — malformed files return a [`ParseError`];
//!   individual malformed notes are skipped rather than aborting the parse.

use serde_yaml::{Mapping, Value};

use crate::enums::NoteKind;
use crate::ids::Ulid;
use crate::ticket::{AttachmentActorRole, Confidence, Note, NoteActor, Ticket};
use crate::timestamp::Timestamp;

const GUARDED_SCHEMA_V2: &str = "hotsheet/v2-bounded-notes";
const GUARDED_SCHEMA_V3: &str = "hotsheet/v3-annotation-shapes";
const GUARDED_SCHEMA_V4: &str = "hotsheet/v4-annotation-intents";
const GUARDED_SCHEMA_V5: &str = "hotsheet/v5-attachment-crop";
const GUARDED_SCHEMA_V6: &str = "hotsheet/v6-annotation-arrow-heads";

/// Frontmatter keys the current schema defines. Anything else parsed from a file's
/// frontmatter is retained in [`Ticket::extra`]. Kept in sync with `Ticket`'s fields
/// by the `known_keys_cover_serialized_fields` test.
const KNOWN_KEYS: &[&str] = &[
    "id",
    "slug",
    "title",
    "category",
    "priority",
    "status",
    "started_phase",
    "up_next",
    "tags",
    "blocked_by",
    "follow_ups",
    "orchestration_links",
    "blocked_reason",
    "group",
    "milestone",
    "due_on",
    "created_at",
    "created_by",
    "updated_at",
    "completed_at",
    "verified_at",
    "closed_at",
    "close_reason",
    "duplicate_of",
    "claimed_by",
    "claim_lease_expires_at",
    "claim_eta_at",
    "worker_label",
    "claim_host",
    "claim_count",
    "claim_history",
    "assignees",
    "review_requests",
    "external",
    "attachments",
    "moved_to_store",
    "moved_at",
    "copied_from",
    "transfer_operation_id",
    "transferred_from",
    "legacy_number",
    "schema",
];

/// An error parsing a ticket file. Returned (never panicked) for any malformed input.
#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    /// The file does not begin with a `---` frontmatter fence.
    #[error("file does not begin with a '---' YAML frontmatter fence")]
    MissingFrontmatter,
    /// The opening fence is never closed by a `---` line.
    #[error("frontmatter fence is not terminated by a closing '---'")]
    UnterminatedFrontmatter,
    /// The frontmatter is valid YAML but not a mapping of fields.
    #[error("frontmatter is not a YAML mapping")]
    FrontmatterNotMapping,
    /// The frontmatter is not valid YAML, or a required field is missing/mistyped.
    #[error("invalid frontmatter: {0}")]
    Yaml(#[from] serde_yaml::Error),
    /// A bounded canonical ticket has content after its notes container. A newer
    /// schema may define such sections; this reader refuses to silently discard it.
    #[error("unsupported content follows the bounded Notes section")]
    TrailingContent,
    /// A newer writer guard is intentionally unreadable to older serializers, and a
    /// current reader must likewise refuse markers it does not understand.
    #[error("unsupported ticket schema marker '{0}'")]
    UnsupportedSchema(String),
    /// An attachment entry names a file outside its attachment directory (parent
    /// segments, an absolute path, or a separator). The whole ticket is refused
    /// rather than the entry dropped, so a later rewrite can never silently lose
    /// it; the file stays untouched on disk for repair (HS2-SY15VS).
    #[error("attachment {id} has an unsafe filename: {reason}")]
    UnsafeAttachmentFilename { id: Ulid, reason: &'static str },
}

/// The [`ParseError::code`] of a ticket that only an unsafe attachment filename keeps
/// from parsing; the attachment-name repair fixes it in place (HS2-Z8X4XP, HS2-39CT3J).
pub const UNSAFE_ATTACHMENT_FILENAME_CODE: &str = "unsafe_attachment_filename";

impl ParseError {
    /// Stable machine classification for callers that must distinguish a newer
    /// writer from damaged content. Never show an unsupported schema as corruption.
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnsupportedSchema(_) => "upgrade_required",
            // HS2-39CT3J: repairable in place by the attachment-name repair (HS2-Z8X4XP).
            Self::UnsafeAttachmentFilename { .. } => UNSAFE_ATTACHMENT_FILENAME_CODE,
            _ => "invalid_ticket",
        }
    }

    /// User-facing recovery guidance suitable for CLI, server, and clients.
    pub fn user_message(&self) -> String {
        match self {
            Self::UnsupportedSchema(marker) => format!(
                "This ticket was created by a newer version of Hot Sheet 2 and cannot be opened by this version. Update Hot Sheet 2 to open it (ticket schema: {marker})."
            ),
            Self::UnsafeAttachmentFilename { .. } => format!(
                "{self}. Run `hotsheet-cli doctor --repair-attachment-names` to rename it to a safe name (HS2-Z8X4XP)."
            ),
            _ => self.to_string(),
        }
    }
}

const BODY_BEGIN: &str = "<!-- hotsheet:body:begin -->";
const BODY_END: &str = "<!-- hotsheet:body:end -->";
const NOTES_BEGIN: &str = "<!-- hotsheet:notes:begin -->";
const NOTES_END: &str = "<!-- hotsheet:notes:end -->";
const NOTE_BEGIN_PREFIX: &str = "<!-- hotsheet:note:begin ";
const NOTE_END: &str = "<!-- hotsheet:note:end -->";

/// Serialize a ticket to its canonical on-disk form.
pub fn to_file_string(t: &Ticket) -> String {
    let frontmatter = frontmatter_to_string(t);

    let mut out = String::with_capacity(frontmatter.len() + t.details.len() + 160);
    out.push_str("---\n");
    out.push_str(&frontmatter); // serde_yaml output ends in '\n'
    out.push_str("---\n");

    out.push('\n');
    out.push_str(BODY_BEGIN);
    out.push('\n');
    let details = t.details.trim();
    if !details.is_empty() {
        out.push_str(&escape_content(details));
        out.push('\n');
    }
    out.push_str(BODY_END);
    out.push('\n');

    // Skip local-only feedback drafts and content-less notes: an empty-text note
    // can't be distinguished from its own timestamp on re-parse, so it isn't a
    // shape the shared file represents (proptest regression).
    let notes: Vec<&Note> = t
        .notes
        .iter()
        .filter(|n| n.kind != NoteKind::FeedbackDraft && !n.text.trim().is_empty())
        .collect();
    if !notes.is_empty() {
        out.push('\n');
        out.push_str(&notes_to_string(&notes));
    }

    out
}

/// Parse a ticket from its on-disk form.
pub fn parse_file(text: &str) -> Result<Ticket, ParseError> {
    parse_file_checked(text, true)
}

/// Parse a ticket exactly as [`parse_file`] does, except that attachment filenames
/// are not checked. Only the unsafe-attachment-name repair uses this
/// (HS2-Z8X4XP): it must read the entries [`parse_file`] refuses in order to rename
/// them, and it never joins a returned filename onto a path before sanitizing it.
pub fn parse_file_allowing_unsafe_attachment_names(text: &str) -> Result<Ticket, ParseError> {
    parse_file_checked(text, false)
}

fn parse_file_checked(text: &str, check_attachment_names: bool) -> Result<Ticket, ParseError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text); // tolerate a BOM
    let normalized = text.replace("\r\n", "\n");

    let rest = normalized
        .strip_prefix("---\n")
        .ok_or(ParseError::MissingFrontmatter)?;
    let (frontmatter, after) = match rest.split_once("\n---\n") {
        Some((fm, after)) => (fm, after),
        // A frontmatter-only file that ends right at the closing fence.
        None => (
            rest.strip_suffix("\n---")
                .ok_or(ParseError::UnterminatedFrontmatter)?,
            "",
        ),
    };

    let value: Value = serde_yaml::from_str(frontmatter)?;
    let mut mapping = value
        .as_mapping()
        .ok_or(ParseError::FrontmatterNotMapping)?
        .clone();

    normalize_schema_marker(&mut mapping)?;
    let value = Value::Mapping(mapping.clone());

    let mut ticket: Ticket = serde_yaml::from_value(value)?;
    if check_attachment_names {
        for attachment in &ticket.attachments {
            crate::ticket::safe_attachment_component(&attachment.filename).map_err(|reason| {
                ParseError::UnsafeAttachmentFilename {
                    id: attachment.id,
                    reason,
                }
            })?;
        }
    }

    // Retain keys the current schema doesn't know (forward-compat, docs/17 §17.4).
    // `legacy_number` is a known field (the retained HS1 ticket number, HS2-4H2ZR1), so it is
    // deserialized into the struct above and excluded here by KNOWN_KEYS.
    for (k, v) in &mapping {
        if let Some(key) = k.as_str()
            && !KNOWN_KEYS.contains(&key)
        {
            ticket.extra.insert(key.to_string(), v.clone());
        }
    }

    if after.trim_start().starts_with(BODY_BEGIN) {
        let (body, notes) = parse_bounded_content(after)?;
        ticket.details = body;
        ticket.notes = notes;
    } else {
        let (body, notes_section) = split_legacy_body_and_notes(after);
        ticket.details = body;
        ticket.notes = notes_section.map(parse_legacy_notes).unwrap_or_default();
    }

    Ok(ticket)
}

// ---- frontmatter -----------------------------------------------------------------

fn frontmatter_to_string(t: &Ticket) -> String {
    let value = serde_yaml::to_value(t).expect("a Ticket always serializes to YAML");
    let mut mapping = match value {
        Value::Mapping(m) => m,
        _ => Mapping::new(),
    };
    // Unknown keys are re-emitted after the known ones, in sorted (BTreeMap) order.
    for (k, v) in &t.extra {
        mapping.insert(Value::String(k.clone()), v.clone());
    }
    let intents = t.attachments.iter().any(|attachment| {
        attachment
            .annotations
            .iter()
            .any(|annotation| !annotation.intents.is_empty())
    });
    let shapes = t.attachments.iter().any(|attachment| {
        attachment
            .annotations
            .iter()
            .any(|annotation| annotation.shape.is_some())
    });
    let crops = t
        .attachments
        .iter()
        .any(|attachment| attachment.crop.is_some());
    let arrow_heads = t.attachments.iter().any(|attachment| {
        attachment.annotations.iter().any(|annotation| {
            matches!(
                annotation.shape.as_ref(),
                Some(crate::AnnotationShape::Arrow { start_head, end_head, .. })
                    if *start_head != crate::AnnotationArrowHead::None
                        || *end_head != crate::AnnotationArrowHead::Closed
            )
        })
    });
    let schema = if arrow_heads {
        t.schema.max(crate::ARROW_HEAD_SCHEMA_VERSION)
    } else if crops {
        t.schema.max(crate::CROP_SCHEMA_VERSION)
    } else if intents {
        t.schema.max(crate::INTENT_SCHEMA_VERSION)
    } else if shapes {
        t.schema.max(crate::SHAPE_SCHEMA_VERSION)
    } else {
        t.schema
    };
    if schema == crate::SCHEMA_VERSION {
        mapping.insert(
            Value::String("schema".into()),
            Value::String(GUARDED_SCHEMA_V2.into()),
        );
    } else if schema == crate::SHAPE_SCHEMA_VERSION {
        mapping.insert(
            Value::String("schema".into()),
            Value::String(GUARDED_SCHEMA_V3.into()),
        );
    } else if schema == crate::INTENT_SCHEMA_VERSION {
        mapping.insert(
            Value::String("schema".into()),
            Value::String(GUARDED_SCHEMA_V4.into()),
        );
    } else if schema == crate::CROP_SCHEMA_VERSION {
        mapping.insert(
            Value::String("schema".into()),
            Value::String(GUARDED_SCHEMA_V5.into()),
        );
    } else if schema == crate::ARROW_HEAD_SCHEMA_VERSION {
        mapping.insert(
            Value::String("schema".into()),
            Value::String(GUARDED_SCHEMA_V6.into()),
        );
    }
    serde_yaml::to_string(&Value::Mapping(mapping)).expect("a YAML mapping always serializes")
}

fn normalize_schema_marker(mapping: &mut Mapping) -> Result<(), ParseError> {
    let key = Value::String("schema".into());
    let Some(value) = mapping.get(&key) else {
        return Ok(());
    };
    if let Value::String(marker) = value {
        let schema = match marker.as_str() {
            GUARDED_SCHEMA_V2 => crate::SCHEMA_VERSION,
            GUARDED_SCHEMA_V3 => crate::SHAPE_SCHEMA_VERSION,
            GUARDED_SCHEMA_V4 => crate::INTENT_SCHEMA_VERSION,
            GUARDED_SCHEMA_V5 => crate::CROP_SCHEMA_VERSION,
            GUARDED_SCHEMA_V6 => crate::ARROW_HEAD_SCHEMA_VERSION,
            _ => return Err(ParseError::UnsupportedSchema(marker.clone())),
        };
        mapping.insert(key, Value::Number(schema.into()));
    }
    Ok(())
}

// ---- body / notes split ----------------------------------------------------------

/// Split the post-frontmatter region into the trimmed body and an optional notes
/// section (everything from a line that is exactly `## Notes`).
fn split_legacy_body_and_notes(after: &str) -> (String, Option<&str>) {
    match find_notes_header(after) {
        Some(idx) => (after[..idx].trim().to_string(), Some(&after[idx..])),
        None => (after.trim().to_string(), None),
    }
}

fn find_notes_header(s: &str) -> Option<usize> {
    let mut offset = 0;
    for line in s.split_inclusive('\n') {
        if line.strip_suffix('\n').unwrap_or(line) == "## Notes" {
            return Some(offset);
        }
        offset += line.len();
    }
    None
}

fn parse_legacy_notes(section: &str) -> Vec<Note> {
    let body = section.strip_prefix("## Notes").unwrap_or(section);
    let lines: Vec<&str> = body.lines().collect();

    let mut notes = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if let Some(metadata) = parse_note_marker(lines[i].trim()) {
            i += 1;
            let start = i;
            while i < lines.len() && parse_note_marker(lines[i].trim()).is_none() {
                i += 1;
            }
            if let Some(note) = build_note(metadata, lines[start..i].join("\n").trim()) {
                notes.push(note);
            }
        } else {
            i += 1;
        }
    }
    notes
}

/// Parse `<!-- note: <ulid> [kind: <kind>] -->`. Returns `None` for a non-marker line
/// or an unparseable id (that block is then skipped — degrade, don't panic).
fn parse_note_marker(line: &str) -> Option<NoteMetadata> {
    let inner = line
        .strip_prefix("<!--")?
        .strip_suffix("-->")?
        .trim()
        .strip_prefix("note:")?
        .trim();

    let mut tokens = inner.split_whitespace();
    let id = Ulid::from_string(tokens.next()?).ok()?;

    Some(parse_note_metadata(id, tokens.collect()))
}

#[derive(Debug)]
struct NoteMetadata {
    id: Ulid,
    kind: NoteKind,
    kind_explicit: bool,
    created_at: Option<Timestamp>,
    edited_at: Option<Timestamp>,
    summary: Option<String>,
    confidence: Option<Confidence>,
    feedback_for: Option<Ulid>,
    feedback_request: bool,
    response_to: Option<Ulid>,
    ai_feedback: Option<crate::ticket::AiFeedback>,
    human_edited: bool,
    actor: Option<NoteActor>,
}

/// The `actor:` role token (HS2-32QDZ3). An unknown role degrades to "no actor" so a
/// future vocabulary never fails the file.
fn parse_actor_role(value: &str) -> Option<AttachmentActorRole> {
    match value {
        "human" => Some(AttachmentActorRole::Human),
        "ai" => Some(AttachmentActorRole::Ai),
        "system" => Some(AttachmentActorRole::System),
        _ => None,
    }
}

fn actor_role_str(role: AttachmentActorRole) -> &'static str {
    match role {
        AttachmentActorRole::Human => "human",
        AttachmentActorRole::Ai => "ai",
        AttachmentActorRole::System => "system",
        AttachmentActorRole::Unknown => "unknown",
    }
}

fn parse_note_metadata(id: Ulid, tokens: Vec<&str>) -> NoteMetadata {
    let value_after = |key: &str| {
        tokens
            .iter()
            .position(|token| *token == key)
            .and_then(|position| tokens.get(position + 1))
            .copied()
    };
    NoteMetadata {
        id,
        kind: value_after("kind:").map_or(NoteKind::Regular, parse_note_kind),
        created_at: value_after("created_at:").map(Timestamp::new),
        edited_at: value_after("edited_at:").map(Timestamp::new),
        summary: value_after("summary_hex:").and_then(decode_note_summary),
        // An out-of-range or malformed score degrades to "no score" rather than failing
        // the whole file (HS2-DWTJ43); writers can only emit validated values.
        confidence: value_after("confidence:").and_then(|value| value.parse().ok()),
        feedback_for: value_after("feedback_for:").and_then(|value| Ulid::from_string(value).ok()),
        kind_explicit: value_after("kind_explicit:") == Some("true"),
        feedback_request: value_after("feedback_request:") == Some("true"),
        response_to: value_after("response_to:").and_then(|value| Ulid::from_string(value).ok()),
        ai_feedback: value_after("ai_feedback_hex:")
            .and_then(decode_note_summary)
            .and_then(|value| serde_json::from_str(&value).ok()),
        human_edited: value_after("human_edited:") == Some("true"),
        actor: value_after("actor:")
            .and_then(parse_actor_role)
            .map(|role| NoteActor {
                role,
                id: value_after("actor_id_hex:").and_then(decode_note_summary),
                on_behalf_of: None,
            }),
    }
}

fn build_note(metadata: NoteMetadata, block: &str) -> Option<Note> {
    if block.is_empty() {
        return None;
    }
    let (legacy_at, text) = if metadata.created_at.is_none() {
        match block.split_once(" — ") {
            Some((at, text)) => (Some(Timestamp::new(at.trim())), text.trim().to_string()),
            None => (None, block.to_string()),
        }
    } else {
        (None, block.to_string())
    };
    let created_at = metadata
        .created_at
        .or(legacy_at)
        .unwrap_or_else(|| note_id_timestamp(metadata.id));
    let edited_at = metadata.edited_at.unwrap_or_else(|| created_at.clone());
    Some(Note {
        id: metadata.id,
        kind: metadata.kind,
        created_at,
        edited_at,
        summary: metadata.summary,
        confidence: metadata.confidence,
        feedback_for: metadata.feedback_for,
        kind_explicit: metadata.kind_explicit,
        feedback_request: metadata.feedback_request,
        response_to: metadata.response_to,
        ai_feedback: metadata.ai_feedback,
        human_edited: metadata.human_edited,
        actor: metadata.actor,
        text,
    })
}

fn note_id_timestamp(id: Ulid) -> Timestamp {
    let nanos = i128::from(id.timestamp_ms()) * 1_000_000;
    time::OffsetDateTime::from_unix_timestamp_nanos(nanos)
        .map(Timestamp::from_datetime)
        .unwrap_or_default()
}

fn notes_to_string(notes: &[&Note]) -> String {
    let mut out = format!("{NOTES_BEGIN}\n## Notes\n");
    for n in notes {
        out.push('\n');
        out.push_str(NOTE_BEGIN_PREFIX);
        out.push_str(&n.id.to_string());
        if n.kind != NoteKind::Regular {
            out.push_str(" kind: ");
            out.push_str(note_kind_str(n.kind));
        }
        out.push_str(" created_at: ");
        out.push_str(n.created_at.as_str());
        out.push_str(" edited_at: ");
        out.push_str(n.edited_at.as_str());
        if let Some(summary) = n.summary.as_deref() {
            out.push_str(" summary_hex: ");
            out.push_str(&encode_note_summary(summary));
        }
        if let Some(confidence) = n.confidence {
            out.push_str(" confidence: ");
            out.push_str(&confidence.to_string());
        }
        if let Some(feedback_for) = n.feedback_for {
            out.push_str(" feedback_for: ");
            out.push_str(&feedback_for.to_string());
        }
        if n.kind_explicit {
            out.push_str(" kind_explicit: true");
        }
        if n.feedback_request {
            out.push_str(" feedback_request: true");
        }
        if let Some(response_to) = n.response_to {
            out.push_str(" response_to: ");
            out.push_str(&response_to.to_string());
        }
        if let Some(feedback) = &n.ai_feedback {
            out.push_str(" ai_feedback_hex: ");
            out.push_str(&encode_note_summary(
                &serde_json::to_string(feedback).expect("feedback serializes"),
            ));
        }
        if n.human_edited {
            out.push_str(" human_edited: true");
        }
        if let Some(actor) = n
            .actor
            .as_ref()
            .filter(|actor| actor.role != AttachmentActorRole::Unknown)
        {
            out.push_str(" actor: ");
            out.push_str(actor_role_str(actor.role));
            if let Some(id) = actor.id.as_deref().filter(|id| !id.is_empty()) {
                out.push_str(" actor_id_hex: ");
                out.push_str(&encode_note_summary(id));
            }
        }
        out.push_str(" -->\n");
        out.push_str(&escape_content(&n.text));
        out.push('\n');
        out.push_str(NOTE_END);
        out.push('\n');
    }
    out.push_str(NOTES_END);
    out.push('\n');
    out
}

fn encode_note_summary(summary: &str) -> String {
    summary
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn decode_note_summary(encoded: &str) -> Option<String> {
    if !encoded.len().is_multiple_of(2) {
        return None;
    }
    let bytes = (0..encoded.len())
        .step_by(2)
        .map(|offset| u8::from_str_radix(&encoded[offset..offset + 2], 16).ok())
        .collect::<Option<Vec<_>>>()?;
    String::from_utf8(bytes).ok()
}

fn parse_bounded_content(after: &str) -> Result<(String, Vec<Note>), ParseError> {
    let Some((_, body_and_rest)) = split_once_marker_line(after, BODY_BEGIN) else {
        unreachable!("caller checked for the body marker")
    };
    let Some((body, rest)) = split_once_marker_line(body_and_rest, BODY_END) else {
        return Err(ParseError::TrailingContent);
    };
    let details = unescape_content(body.trim());
    let rest = rest.trim();
    if rest.is_empty() {
        return Ok((details, Vec::new()));
    }
    let Some((before_notes, notes_and_rest)) = split_once_marker_line(rest, NOTES_BEGIN) else {
        return Err(ParseError::TrailingContent);
    };
    if !before_notes.trim().is_empty() {
        return Err(ParseError::TrailingContent);
    }
    let Some((notes, trailing)) = split_once_marker_line(notes_and_rest, NOTES_END) else {
        return Err(ParseError::TrailingContent);
    };
    if !trailing.trim().is_empty() {
        return Err(ParseError::TrailingContent);
    }
    Ok((details, parse_bounded_notes(notes)))
}

fn parse_bounded_notes(section: &str) -> Vec<Note> {
    let section = section.trim().strip_prefix("## Notes").unwrap_or(section);
    let mut notes = Vec::new();
    let mut rest = section;
    while let Some((_, marker, content)) = split_once_prefixed_marker_line(rest, NOTE_BEGIN_PREFIX)
    {
        let Some(metadata) = marker
            .strip_prefix(NOTE_BEGIN_PREFIX)
            .and_then(|value| value.strip_suffix("-->"))
        else {
            break;
        };
        let Some((block, after_end)) = split_once_marker_line(content, NOTE_END) else {
            break;
        };
        if let Some(metadata) = parse_bounded_note_metadata(metadata.trim())
            && let Some(mut note) = build_note(metadata, block.trim())
        {
            note.text = unescape_content(&note.text);
            notes.push(note);
        }
        rest = after_end;
    }
    notes
}

fn split_once_marker_line<'a>(text: &'a str, marker: &str) -> Option<(&'a str, &'a str)> {
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let bare = line.strip_suffix('\n').unwrap_or(line);
        if bare == marker {
            return Some((&text[..offset], &text[offset + line.len()..]));
        }
        offset += line.len();
    }
    None
}

fn split_once_prefixed_marker_line<'a>(
    text: &'a str,
    prefix: &str,
) -> Option<(&'a str, &'a str, &'a str)> {
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let bare = line.strip_suffix('\n').unwrap_or(line);
        if bare.starts_with(prefix) {
            return Some((&text[..offset], bare, &text[offset + line.len()..]));
        }
        offset += line.len();
    }
    None
}

fn parse_bounded_note_metadata(metadata: &str) -> Option<NoteMetadata> {
    let mut tokens = metadata.split_whitespace();
    let id = Ulid::from_string(tokens.next()?).ok()?;
    Some(parse_note_metadata(id, tokens.collect()))
}

/// Prefix structural-looking user lines with one backslash. Existing leading
/// backslashes are doubled, making the transform exact and reversible.
fn escape_content(content: &str) -> String {
    content
        .lines()
        .map(|line| {
            let bare = line.trim_start_matches('\\');
            if bare.starts_with("<!-- hotsheet:") {
                format!("\\{line}")
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn unescape_content(content: &str) -> String {
    content
        .lines()
        .map(|line| {
            let without_one = line.strip_prefix('\\').unwrap_or(line);
            if without_one
                .trim_start_matches('\\')
                .starts_with("<!-- hotsheet:")
            {
                without_one
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn note_kind_str(kind: NoteKind) -> &'static str {
    match kind {
        NoteKind::Regular => "regular",
        NoteKind::FeedbackNeeded => "feedback_needed",
        NoteKind::FeedbackDraft => "feedback_draft",
        NoteKind::Status => "status",
        NoteKind::Activity => "activity",
    }
}

fn parse_note_kind(s: &str) -> NoteKind {
    match s {
        "feedback_needed" => NoteKind::FeedbackNeeded,
        "feedback_draft" => NoteKind::FeedbackDraft,
        "status" => NoteKind::Status,
        "activity" => NoteKind::Activity,
        _ => NoteKind::Regular,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enums::{CloseReason, Priority, ReviewKind, Status};
    use crate::ids::derive_slug;
    use crate::ticket::{ExternalLink, ReviewRequest};

    fn ulid(s: &str) -> Ulid {
        Ulid::from_string(s).unwrap()
    }

    fn sample() -> Ticket {
        let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV");
        let mut t = Ticket::new(
            id,
            derive_slug(&id, "HS"),
            "Fix the dashboard flicker on project switch",
            "bug",
            "2026-08-19T14:03:11Z",
            "2026-08-19T15:20:44Z",
        );
        t.priority = Priority::High;
        t.status = Status::Started;
        t.up_next = true;
        t.tags = vec!["dashboard".into(), "ui".into()];
        t.assignees = vec!["alex@example.com".into()];
        t.details =
            "The dashboard flashes white for one frame when switching projects.".to_string();
        t.notes = vec![
            Note {
                id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0"),
                kind: NoteKind::Regular,
                created_at: "2026-08-19T15:20:44Z".into(),
                edited_at: "2026-08-19T15:20:44Z".into(),
                summary: None,
                confidence: None,
                feedback_for: None,
                kind_explicit: false,
                feedback_request: false,
                response_to: None,
                ai_feedback: None,
                human_edited: false,
                actor: None,
                text: "Reproduced on macOS; root cause is the pre-theme paint.".into(),
            },
            Note {
                id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1"),
                kind: NoteKind::FeedbackNeeded,
                created_at: "2026-08-19T15:31:02Z".into(),
                edited_at: "2026-08-19T15:31:02Z".into(),
                summary: None,
                confidence: None,
                feedback_for: None,
                kind_explicit: false,
                feedback_request: false,
                response_to: None,
                ai_feedback: None,
                human_edited: false,
                actor: None,
                text: "should the fix also cover the dashboard dedicated view?".into(),
            },
        ];
        t
    }

    #[test]
    fn round_trips_and_is_byte_idempotent() {
        let t = sample();
        let text = to_file_string(&t);
        let back = parse_file(&text).expect("parses");
        assert_eq!(back, t, "parse(serialize(t)) == t");
        assert_eq!(to_file_string(&back), text, "serialize is byte-idempotent");
    }

    /// HS2-0M383C: a lost-after-sync Release round-trips with its reason and holder; a file
    /// without them (every file written before) reads and re-serializes byte for byte; and a
    /// reason this version does not know still reads.
    #[test]
    fn hs2_0m383c_claim_event_reason_round_trips_and_stays_compatible() {
        let event = |reason, holder: Option<&str>| crate::ClaimEvent {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FC6"),
            kind: crate::ClaimEventKind::Release,
            worker: "worker-a".into(),
            at: "2026-08-20T08:40:00Z".into(),
            lease_expires_at: None,
            eta_at: None,
            worker_label: None,
            host: None,
            reason,
            holder: holder.map(str::to_owned),
        };
        let mut lost = sample();
        lost.claim_history = vec![event(
            Some(crate::ClaimEventReason::LostAfterSync),
            Some("worker-b"),
        )];
        let text = to_file_string(&lost);
        assert!(text.contains("reason: lost_after_sync"), "{text}");
        assert!(text.contains("holder: worker-b"), "{text}");
        assert_eq!(parse_file(&text).unwrap(), lost);

        let mut plain = sample();
        plain.claim_history = vec![event(None, None)];
        let text = to_file_string(&plain);
        assert!(
            !text.contains("reason:") && !text.contains("holder:"),
            "{text}"
        );
        assert_eq!(to_file_string(&parse_file(&text).unwrap()), text);

        let newer = to_file_string(&lost).replace("lost_after_sync", "a_future_reason");
        let read = parse_file(&newer).expect("an unknown reason never breaks a read");
        assert_eq!(
            read.claim_history[0].reason,
            Some(crate::ClaimEventReason::Unknown)
        );
    }

    #[test]
    fn tracked_feedback_links_survive_file_round_trip() {
        let mut ticket = sample();
        ticket.notes[1].feedback_request = true;
        let request_id = ticket.notes[1].id;
        let mut answer = ticket.notes[0].clone();
        answer.id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB2");
        answer.response_to = Some(request_id);
        ticket.notes.push(answer);
        let stored = to_file_string(&ticket);
        assert!(stored.contains("feedback_request: true"));
        assert!(stored.contains(&format!("response_to: {request_id}")));
        let reloaded = parse_file(&stored).unwrap();
        assert_eq!(reloaded.notes, ticket.notes);
        assert!(!reloaded.feedback_needed());
    }

    #[test]
    fn serialized_form_is_shaped_as_expected() {
        let text = to_file_string(&sample());
        assert!(text.starts_with("---\nid: 01ARZ3NDEKTSV4RRFFQ69G5FAV\n"));
        assert!(text.contains(&format!(
            "\n---\n\n{BODY_BEGIN}\nThe dashboard flashes white"
        )));
        assert!(text.contains(BODY_END));
        assert!(text.contains(NOTES_BEGIN));
        assert!(text.contains("\n## Notes\n"));
        assert!(text.contains("<!-- hotsheet:note:begin 01ARZ3NDEKTSV4RRFFQ69G5FB0 created_at: 2026-08-19T15:20:44Z edited_at: 2026-08-19T15:20:44Z -->"));
        assert!(text.contains(
            "<!-- hotsheet:note:begin 01ARZ3NDEKTSV4RRFFQ69G5FB1 kind: feedback_needed created_at: 2026-08-19T15:31:02Z edited_at: 2026-08-19T15:31:02Z -->"
        ));
        assert!(text.contains(NOTE_END));
        assert!(text.contains(NOTES_END));
        // Regular notes omit the kind marker.
        assert!(!text.contains("kind: regular"));
    }

    #[test]
    fn guarded_schema_is_current_readable_but_rejected_by_a_legacy_deserializer() {
        let ticket = sample();
        let text = to_file_string(&ticket);
        assert!(text.contains("schema: hotsheet/v2-bounded-notes"));
        assert_eq!(parse_file(&text).unwrap(), ticket);

        let frontmatter = text
            .strip_prefix("---\n")
            .unwrap()
            .split_once("\n---\n")
            .unwrap()
            .0;
        let legacy_error = serde_yaml::from_str::<Ticket>(frontmatter).unwrap_err();
        assert!(
            legacy_error.to_string().contains("schema"),
            "the pre-guard derived deserializer must fail before it can rewrite the ticket"
        );
    }

    #[test]
    fn unknown_guarded_schema_is_rejected_instead_of_downgraded() {
        let text = to_file_string(&sample()).replacen(
            "schema: hotsheet/v2-bounded-notes",
            "schema: hotsheet/v99-future",
            1,
        );
        let error = parse_file(&text).unwrap_err();
        assert!(
            matches!(&error, ParseError::UnsupportedSchema(marker) if marker == "hotsheet/v99-future")
        );
        assert_eq!(error.code(), "upgrade_required");
        assert!(
            error
                .user_message()
                .contains("newer version of Hot Sheet 2")
        );
    }

    #[test]
    fn minimal_ticket_round_trips_without_body_or_notes() {
        let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV");
        let t = Ticket::new(id, "HS-XXXXXX", "t", "issue", "t0", "t1");
        let text = to_file_string(&t);
        assert!(!text.contains("## Notes"));
        let back = parse_file(&text).unwrap();
        assert_eq!(back, t);
        assert_eq!(to_file_string(&back), text);
    }

    #[test]
    fn started_phase_round_trips_and_legacy_file_keeps_it_absent() {
        let mut ticket = sample();
        ticket.status = crate::Status::Started;
        let legacy = to_file_string(&ticket);
        assert!(!legacy.contains("started_phase:"));
        assert_eq!(parse_file(&legacy).unwrap().started_phase, None);

        ticket.started_phase = Some(crate::StartedPhase::FinalTesting);
        let encoded = to_file_string(&ticket);
        assert!(encoded.contains("started_phase: final_testing"));
        assert_eq!(parse_file(&encoded).unwrap(), ticket);
    }

    #[test]
    fn hs1_legacy_number_is_retained_and_round_trips() {
        // The retained HS1 ticket number (HS2-4H2ZR1) parses into the typed field, is not
        // spilled into `extra`, and survives a canonical rewrite so old references stay
        // resolvable/searchable.
        let canonical = to_file_string(&sample());
        let old = canonical.replacen(
            "schema: hotsheet/v2-bounded-notes",
            "legacy_number: HS-1234\nschema: hotsheet/v2-bounded-notes",
            1,
        );
        let parsed = parse_file(&old).unwrap();
        assert_eq!(parsed.legacy_number.as_deref(), Some("HS-1234"));
        assert!(!parsed.extra.contains_key("legacy_number"));
        let rewritten = to_file_string(&parsed);
        assert!(rewritten.contains("legacy_number: HS-1234"));
        assert_eq!(
            parse_file(&rewritten).unwrap().legacy_number.as_deref(),
            Some("HS-1234")
        );
    }

    #[test]
    fn creator_is_optional_typed_and_round_trips_hs2_9fphwy() {
        // Absent on every ticket written before HS2-9FPHWY: nothing is emitted, so existing
        // files stay byte-identical across a canonical rewrite.
        let plain = sample();
        let canonical = to_file_string(&plain);
        assert!(!canonical.contains("created_by"));
        assert_eq!(parse_file(&canonical).unwrap().created_by, None);

        for (role, id, yaml) in [
            (
                AttachmentActorRole::Ai,
                Some("claude-1"),
                "created_by:\n  role: ai\n  id: claude-1\n",
            ),
            (
                AttachmentActorRole::Human,
                None,
                "created_by:\n  role: human\n",
            ),
        ] {
            let mut t = sample();
            t.created_by = Some(NoteActor {
                role,
                id: id.map(str::to_string),
                on_behalf_of: None,
            });
            let text = to_file_string(&t);
            assert!(text.contains(yaml), "{text}");
            // The creator sits beside the creation time, not among the unknown keys.
            assert!(
                text.find("created_at:").unwrap() < text.find("created_by:").unwrap()
                    && text.find("created_by:").unwrap() < text.find("updated_at:").unwrap()
            );
            let parsed = parse_file(&text).unwrap();
            assert_eq!(parsed, t);
            assert!(!parsed.extra.contains_key("created_by"));
        }
    }

    #[test]
    fn hs2_bzq5v6_ai_for_human_creator_round_trips_and_old_readers_ignore_it() {
        use crate::ticket::OnBehalfOf;
        let mut t = sample();
        t.created_by = Some(NoteActor {
            role: AttachmentActorRole::Ai,
            id: Some("claude-1".into()),
            on_behalf_of: Some(OnBehalfOf::Human),
        });
        let text = to_file_string(&t);
        assert!(
            text.contains("created_by:\n  role: ai\n  id: claude-1\n  on_behalf_of: human\n"),
            "{text}"
        );
        let parsed = parse_file(&text).unwrap();
        assert_eq!(parsed, t);
        assert!(parsed.created_by.as_ref().unwrap().ai_for_human());
        assert!(!parsed.extra.contains_key("created_by"));
        // A creator without the field is written exactly as before (byte-identical files).
        t.created_by.as_mut().unwrap().on_behalf_of = None;
        let plain = to_file_string(&t);
        assert!(!plain.contains("on_behalf_of"));
        assert_eq!(plain, text.replace("  on_behalf_of: human\n", ""));

        // An older binary's creator type (role + id, no `deny_unknown_fields`) reads the new
        // key without error and drops it on rewrite; it never refuses the ticket.
        #[derive(serde::Deserialize, serde::Serialize, PartialEq, Debug)]
        struct OldCreator {
            role: AttachmentActorRole,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            id: Option<String>,
        }
        let old: OldCreator =
            serde_yaml::from_str("role: ai\nid: claude-1\non_behalf_of: human\n").unwrap();
        assert_eq!(
            old,
            OldCreator {
                role: AttachmentActorRole::Ai,
                id: Some("claude-1".into())
            }
        );
        assert_eq!(
            serde_yaml::to_string(&old).unwrap(),
            "role: ai\nid: claude-1\n"
        );
        // An unknown principal is refused like an unknown role.
        assert!(parse_file(&text.replace("on_behalf_of: human", "on_behalf_of: team")).is_err());
    }

    #[test]
    fn full_close_and_provenance_fields_round_trip() {
        let mut t = sample();
        t.status = Status::Completed;
        t.completed_at = Some("2026-08-20T09:00:00Z".into());
        t.closed_at = Some("2026-08-20T09:00:00Z".into());
        t.close_reason = Some(CloseReason::Duplicate);
        t.duplicate_of = Some("@project-a/git-main:01ARZ3NDEKTSV4RRFFQ69G5FC0".into());
        t.blocked_by = vec![ulid("01ARZ3NDEKTSV4RRFFQ69G5FC1")];
        t.follow_ups = vec![crate::ProjectTicketRef {
            project_id: "project-a".into(),
            connection_id: "jira-eng".into(),
            native_id: "ENG:42".into(),
        }];
        t.blocked_reason = Some("waiting on the theme refactor".into());
        t.claimed_by = Some("worker-1".into());
        t.claim_lease_expires_at = Some("2026-08-20T09:30:00Z".into());
        t.claim_eta_at = Some("2026-08-20T09:10:00Z".into());
        t.worker_label = Some("worktree-2".into());
        t.claim_host = Some("01ARZ3NDEKTSV4RRFFQ69G5FC9".into());
        t.claim_count = 2;
        t.claim_history = vec![crate::ClaimEvent {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FC5"),
            kind: crate::ClaimEventKind::Claim,
            worker: "worker-1".into(),
            at: "2026-08-20T08:30:00Z".into(),
            lease_expires_at: Some("2026-08-20T09:30:00Z".into()),
            eta_at: Some("2026-08-20T09:10:00Z".into()),
            worker_label: Some("worktree-2".into()),
            host: Some("01ARZ3NDEKTSV4RRFFQ69G5FC9".into()),
            reason: None,
            holder: None,
        }];
        t.copied_from = Some(ulid("01ARZ3NDEKTSV4RRFFQ69G5FC2"));
        t.legacy_number = Some("HS-1234".into());
        t.review_requests = vec![ReviewRequest {
            who: "dana@example.com".into(),
            kind: ReviewKind::Feedback,
            by: ulid("01ARZ3NDEKTSV4RRFFQ69G5FC3"),
            at: "2026-08-20T08:00:00Z".into(),
            requested_by: Some("requester@example.com".into()),
        }];
        t.external = vec![ExternalLink {
            system: "github".into(),
            repo: "Small-Tale/hotsheet2".into(),
            id: "42".into(),
            url: "https://github.com/Small-Tale/hotsheet2/issues/42".into(),
            synced_at: "2026-08-20T07:00:00Z".into(),
            remote_hash: "abc123".into(),
        }];
        t.attachments = vec![crate::ticket::Attachment {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FC4"),
            filename: "proof.png".into(),
            created_at: "2026-08-20T06:00:00Z".into(),
            batch_id: Some("batch-stable-1".into()),
            batch_label: Some("Reviewed fix".into()),
            actor: Some(crate::ticket::AttachmentActor {
                identity: Some("codex".into()),
                display_name: Some("AI".into()),
                role: crate::ticket::AttachmentActorRole::System,
            }),
            purpose: Some(crate::ticket::AttachmentPurpose::CorrectnessEvidence),
            crop: None,
            annotations: vec![crate::ticket::MediaAnnotation {
                id: "region-1".into(),
                x: 1000,
                y: 2000,
                width: 3000,
                height: 2500,
                start_ms: Some(1000),
                end_ms: Some(2000),
                text: "Review **this**".into(),
                shape: None,
                intents: Vec::new(),
            }],
        }];

        let text = to_file_string(&t);
        let back = parse_file(&text).expect("parses");
        assert_eq!(back, t);
        assert_eq!(to_file_string(&back), text);
    }

    #[test]
    fn shaped_annotations_round_trip_under_guarded_schema_without_changing_legacy_files() {
        use crate::ticket::{AnnotationPoint, AnnotationShape, Attachment, MediaAnnotation};
        let point = |x, y| AnnotationPoint { x, y };
        let shapes = [
            (AnnotationShape::Rect, (1_000, 2_000, 5_000, 1)),
            (AnnotationShape::Strike, (1_000, 2_000, 5_000, 1)),
            (
                AnnotationShape::Freehand {
                    points: vec![
                        point(1_000, 2_000),
                        point(6_000, 2_000),
                        point(3_000, 2_000),
                    ],
                    closed: true,
                },
                (1_000, 2_000, 5_000, 1),
            ),
            (
                AnnotationShape::Freehand {
                    points: vec![
                        point(1_000, 2_000),
                        point(6_000, 2_000),
                        point(3_000, 2_000),
                    ],
                    closed: false,
                },
                (1_000, 2_000, 5_000, 1),
            ),
            (
                AnnotationShape::Arrow {
                    points: vec![point(1_000, 2_000), point(6_000, 2_000)],
                    start_head: crate::AnnotationArrowHead::None,
                    end_head: crate::AnnotationArrowHead::Closed,
                },
                (1_000, 2_000, 5_000, 1),
            ),
            (
                AnnotationShape::Insertion {
                    point: point(10_000, 10_000),
                },
                (9_999, 9_999, 1, 1),
            ),
        ];
        let legacy = to_file_string(&sample());
        assert!(legacy.contains("schema: hotsheet/v2-bounded-notes"));
        for (shape, (x, y, width, height)) in shapes {
            let mut ticket = sample();
            ticket.schema = crate::SHAPE_SCHEMA_VERSION;
            ticket.attachments.push(Attachment {
                id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FC4"),
                filename: "proof.png".into(),
                created_at: "2026-08-20T06:00:00Z".into(),
                batch_id: None,
                batch_label: None,
                actor: None,
                purpose: None,
                crop: None,
                annotations: vec![MediaAnnotation {
                    id: "mark".into(),
                    x,
                    y,
                    width,
                    height,
                    start_ms: None,
                    end_ms: None,
                    text: String::new(),
                    shape: Some(shape),
                    intents: Vec::new(),
                }],
            });
            let encoded = to_file_string(&ticket);
            assert!(encoded.contains("schema: hotsheet/v3-annotation-shapes"));
            let decoded = parse_file(&encoded).unwrap();
            assert_eq!(decoded, ticket);
            assert_eq!(to_file_string(&decoded), encoded);
        }
        assert_eq!(to_file_string(&sample()), legacy);
    }

    #[test]
    fn annotation_intents_round_trip_under_v4_guard_and_preserve_unknown_values() {
        use crate::ticket::{Attachment, MediaAnnotation};
        let mut ticket = sample();
        ticket.schema = crate::INTENT_SCHEMA_VERSION;
        ticket.attachments.push(Attachment {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FC4"),
            filename: "proof.png".into(),
            created_at: "2026-08-20T06:00:00Z".into(),
            batch_id: None,
            batch_label: None,
            actor: None,
            purpose: None,
            crop: None,
            annotations: vec![MediaAnnotation {
                id: "intent".into(),
                x: 100,
                y: 200,
                width: 300,
                height: 400,
                start_ms: None,
                end_ms: None,
                text: "Needs review".into(),
                shape: None,
                intents: vec!["comment".into(), "future_focus".into(), "bug".into()],
            }],
        });
        let encoded = to_file_string(&ticket);
        assert!(encoded.contains("schema: hotsheet/v4-annotation-intents"));
        let decoded = parse_file(&encoded).unwrap();
        assert_eq!(decoded, ticket);
        assert_eq!(to_file_string(&decoded), encoded);
        ticket.schema = crate::SCHEMA_VERSION;
        assert!(to_file_string(&ticket).contains("schema: hotsheet/v4-annotation-intents"));
    }

    #[test]
    fn crop_metadata_uses_v5_guard_and_round_trips_without_moving_annotations() {
        use crate::ticket::{Attachment, ImageCrop};
        let mut ticket = sample();
        ticket.attachments.push(Attachment {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FC4"),
            filename: "proof.png".into(),
            created_at: "2026-08-20T06:00:00Z".into(),
            batch_id: None,
            batch_label: None,
            actor: None,
            purpose: None,
            annotations: Vec::new(),
            crop: Some(ImageCrop {
                x: 2,
                y: 3,
                width: 16,
                height: 12,
            }),
        });
        let encoded = to_file_string(&ticket);
        assert!(encoded.contains("schema: hotsheet/v5-attachment-crop"));
        let decoded = parse_file(&encoded).unwrap();
        assert_eq!(decoded.attachments[0].crop, ticket.attachments[0].crop);
        assert_eq!(to_file_string(&decoded), encoded);
        ticket.attachments[0].crop = None;
        ticket.schema = crate::CROP_SCHEMA_VERSION;
        assert!(to_file_string(&ticket).contains("schema: hotsheet/v5-attachment-crop"));
    }

    #[test]
    fn nonstandard_arrow_heads_round_trip_under_v6_guard() {
        use crate::ticket::{
            AnnotationArrowHead, AnnotationPoint, AnnotationShape, Attachment, MediaAnnotation,
        };
        let mut ticket = sample();
        ticket.attachments.push(Attachment {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FC4"),
            filename: "proof.png".into(),
            created_at: "2026-08-20T06:00:00Z".into(),
            batch_id: None,
            batch_label: None,
            actor: None,
            purpose: None,
            crop: None,
            annotations: vec![MediaAnnotation {
                id: "span".into(),
                x: 100,
                y: 200,
                width: 300,
                height: 1,
                start_ms: None,
                end_ms: None,
                text: String::new(),
                intents: Vec::new(),
                shape: Some(AnnotationShape::Arrow {
                    points: vec![
                        AnnotationPoint { x: 100, y: 200 },
                        AnnotationPoint { x: 400, y: 200 },
                    ],
                    start_head: AnnotationArrowHead::Flat,
                    end_head: AnnotationArrowHead::OpenCircle,
                }),
            }],
        });
        let encoded = to_file_string(&ticket);
        assert!(encoded.contains("schema: hotsheet/v6-annotation-arrow-heads"));
        assert!(encoded.contains("startHead: flat"));
        assert!(encoded.contains("endHead: openCircle"));
        let decoded = parse_file(&encoded).unwrap();
        assert_eq!(
            decoded.attachments[0].annotations,
            ticket.attachments[0].annotations
        );
        assert_eq!(to_file_string(&decoded), encoded);
        ticket.attachments[0].annotations[0].shape = Some(AnnotationShape::Arrow {
            points: vec![
                AnnotationPoint { x: 100, y: 200 },
                AnnotationPoint { x: 400, y: 200 },
            ],
            start_head: AnnotationArrowHead::None,
            end_head: AnnotationArrowHead::Closed,
        });
        let legacy = to_file_string(&ticket);
        assert!(legacy.contains("schema: hotsheet/v3-annotation-shapes"));
        assert!(!legacy.contains("startHead:"));
        assert!(!legacy.contains("endHead:"));
    }

    fn group_file(group_line: &str) -> String {
        format!(
            "---\nid: 01ARZ3NDEKTSV4RRFFQ69G5FAV\nslug: HS-XXXXXX\ntitle: t\ncategory: issue\n\
             {group_line}created_at: t0\nupdated_at: t1\nschema: 2\n---\n\nbody\n"
        )
    }

    #[test]
    fn hs2_pdshnn_group_round_trips_and_is_omitted_when_absent() {
        let absent = parse_file(&group_file("")).expect("parses");
        assert_eq!(absent.group, None);
        assert!(!to_file_string(&absent).contains("group"));

        let null = parse_file(&group_file("group: null\n")).expect("parses");
        assert_eq!(null.group, None);
        assert!(!to_file_string(&null).contains("group"));

        let mut grouped = absent.clone();
        grouped.group = Some("Board drag & drop — Ünïcode 日本".into());
        let text = to_file_string(&grouped);
        assert!(text.contains("group: Board drag & drop — Ünïcode 日本\n"));
        assert_eq!(parse_file(&text).unwrap(), grouped);
        assert_eq!(to_file_string(&parse_file(&text).unwrap()), text);
        assert!(grouped.extra.is_empty());
    }

    #[test]
    fn hs2_pdshnn_group_parsing_is_tolerant() {
        for (line, expected) in [
            ("group: \"  Board   drag  \"\n", Some("Board drag")),
            ("group: \"a\\nb\\tc\"\n", Some("a b c")),
            ("group: \"   \"\n", None),
            ("group: 42\n", Some("42")),
            ("group: true\n", Some("true")),
            ("group:\n- a\n- b\n", None),
            ("group:\n  nested: x\n", None),
        ] {
            let parsed = parse_file(&group_file(line)).expect("a group value never fails a ticket");
            assert_eq!(parsed.group.as_deref(), expected, "{line:?}");
            assert!(!parsed.extra.contains_key("group"));
        }
        let long = format!("group: {}\n", "x".repeat(300));
        let parsed = parse_file(&group_file(&long)).unwrap();
        assert_eq!(
            parsed.group.as_deref().map(|name| name.chars().count()),
            Some(crate::GROUP_NAME_MAX_CHARS)
        );
    }

    #[test]
    fn hs2_9kzsd4_group_ids_round_trip_and_legacy_names_still_read() {
        let id = parse_file(&group_file("group: 7K3M9P2QXA\n")).expect("parses");
        assert_eq!(id.group.as_deref(), Some("7K3M9P2QXA"));
        assert!(to_file_string(&id).contains("group: 7K3M9P2QXA\n"));
        assert_eq!(parse_file(&to_file_string(&id)).unwrap(), id);
        // A pre-registry name is still read, untouched, until the explicit migration.
        let legacy = parse_file(&group_file("group: Sprint 12\n")).expect("parses");
        assert_eq!(legacy.group.as_deref(), Some("Sprint 12"));
        assert_eq!(
            crate::GroupValue::of(legacy.group.as_deref().unwrap()),
            crate::GroupValue::Legacy("Sprint 12")
        );
        assert_eq!(parse_file(&to_file_string(&legacy)).unwrap(), legacy);
    }

    #[test]
    fn hs2_a820c1_milestone_and_due_on_round_trip_and_old_files_read_neither() {
        // A file written before the keys existed reads with neither and writes neither.
        let old = parse_file(&group_file("")).expect("parses");
        assert_eq!(
            (old.milestone.as_deref(), old.due_on.as_deref()),
            (None, None)
        );
        let old_text = to_file_string(&old);
        assert!(!old_text.contains("milestone") && !old_text.contains("due_on"));

        let mut linked = old.clone();
        linked.milestone = Some("7K3M9P2QXA".into());
        linked.due_on = Some("2026-12-04".into());
        let text = to_file_string(&linked);
        assert!(text.contains("milestone: 7K3M9P2QXA\n"), "{text}");
        assert!(text.contains("due_on: 2026-12-04\n") || text.contains("due_on: '2026-12-04'\n"));
        let parsed = parse_file(&text).unwrap();
        assert_eq!(parsed, linked);
        assert!(parsed.extra.is_empty());

        // Clearing omits the keys again.
        let mut cleared = parsed;
        cleared.milestone = None;
        cleared.due_on = None;
        assert_eq!(to_file_string(&cleared), old_text);
    }

    #[test]
    fn hs2_a820c1_unknown_milestone_values_are_kept_and_odd_shapes_read_unset() {
        for (line, milestone) in [
            // An id this project's registry may not name is kept verbatim.
            ("milestone: ZZZZZZZZZZ\n", Some("ZZZZZZZZZZ")),
            // Hand-edited text is kept too; surfaces read it as an unknown milestone.
            ("milestone: \"  Toolchain   2.0 \"\n", Some("Toolchain 2.0")),
            ("milestone: 42\n", Some("42")),
            ("milestone: null\n", None),
            ("milestone: \"  \"\n", None),
            ("milestone:\n- a\n", None),
        ] {
            let parsed = parse_file(&group_file(line)).expect("a milestone never fails a ticket");
            assert_eq!(parsed.milestone.as_deref(), milestone, "{line:?}");
            assert!(!parsed.extra.contains_key("milestone"));
        }
        // A hand-edited due date that is not a date is kept as written, not dropped.
        let parsed = parse_file(&group_file("due_on: next friday\n")).unwrap();
        assert_eq!(parsed.due_on.as_deref(), Some("next friday"));
        assert!(to_file_string(&parsed).contains("due_on: next friday\n"));
    }

    #[test]
    fn unknown_frontmatter_keys_are_preserved() {
        let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV");
        let text = format!(
            "---\nid: {id}\nslug: HS-XXXXXX\ntitle: t\ncategory: issue\n\
             created_at: t0\nupdated_at: t1\nschema: 1\nfuture_field: keep me\n\
             future_list:\n- a\n- b\n---\n\nbody\n"
        );
        let t = parse_file(&text).expect("parses");
        assert_eq!(
            t.extra.get("future_field").and_then(Value::as_str),
            Some("keep me")
        );
        // ...and they survive a re-serialize.
        assert!(to_file_string(&t).contains("future_field: keep me"));
        assert_eq!(parse_file(&to_file_string(&t)).unwrap(), t);
    }

    #[test]
    fn feedback_draft_notes_are_not_written_to_the_shared_file() {
        let mut t = sample();
        t.notes.push(Note {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FB9"),
            kind: NoteKind::FeedbackDraft,
            created_at: "2026-08-19T16:00:00Z".into(),
            edited_at: "2026-08-19T16:00:00Z".into(),
            summary: None,
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: "half-written reply".into(),
        });
        let text = to_file_string(&t);
        assert!(!text.contains("half-written reply"));
        assert!(!text.contains("feedback_draft"));
    }

    #[test]
    fn empty_text_notes_are_omitted() {
        // A note whose text is empty/whitespace carries nothing and would not
        // round-trip (its timestamp would re-parse as the text), so it is not
        // written — regression for the proptest counterexample.
        let mut t = sample();
        t.notes = vec![Note {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FBA"),
            kind: NoteKind::Regular,
            created_at: "2026-08-19T15:20:44Z".into(),
            edited_at: "2026-08-19T15:20:44Z".into(),
            summary: None,
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: "   ".into(),
        }];
        let text = to_file_string(&t);
        assert!(!text.contains("## Notes"));
        assert!(parse_file(&text).unwrap().notes.is_empty());
    }

    #[test]
    fn malformed_input_errors_rather_than_panics() {
        assert!(matches!(
            parse_file("no frontmatter here"),
            Err(ParseError::MissingFrontmatter)
        ));
        assert!(matches!(
            parse_file("---\nid: 01ARZ3NDEKTSV4RRFFQ69G5FAV\nno closing fence\n"),
            Err(ParseError::UnterminatedFrontmatter)
        ));
        assert!(parse_file("---\n[]\n---\n").is_err()); // sequence, not a mapping
        assert!(parse_file("---\ntitle: t\n---\n").is_err()); // missing required id
    }

    #[test]
    fn arbitrary_markdown_and_structural_lookalikes_round_trip() {
        let mut t = sample();
        t.details = format!(
            "# Details\n\n## Notes\n\n{BODY_END}\n\\{NOTES_BEGIN}\n<script>alert('x')</script>"
        );
        t.notes[0].text = format!(
            "this is my note\n\n# What about this\n\n{NOTE_END}\n{NOTES_END}\n\\{BODY_END}"
        );

        let encoded = to_file_string(&t);
        assert!(encoded.contains(&format!("\\{BODY_END}")));
        assert!(encoded.contains(&format!("\\{NOTE_END}")));
        assert_eq!(parse_file(&encoded).unwrap(), t);
    }

    #[test]
    fn bounded_notes_reject_a_later_unknown_section_instead_of_swallowing_it() {
        let mut encoded = to_file_string(&sample());
        encoded.push_str("\n## Future section\nkeep me\n");
        assert!(matches!(
            parse_file(&encoded),
            Err(ParseError::TrailingContent)
        ));
    }

    #[test]
    fn legacy_one_sided_notes_remain_readable() {
        let encoded = to_file_string(&sample());
        let frontmatter_end = encoded.find("\n---\n").unwrap() + 5;
        let legacy = format!(
            "{}\nlegacy details\n\n## Notes\n\n<!-- note: 01ARZ3NDEKTSV4RRFFQ69G5FB0 -->\n2026-08-19T15:20:44Z — legacy note\n",
            &encoded[..frontmatter_end]
        );
        let parsed = parse_file(&legacy).unwrap();
        assert_eq!(parsed.details, "legacy details");
        assert_eq!(parsed.notes[0].text, "legacy note");
        assert_eq!(parsed.notes[0].created_at.as_str(), "2026-08-19T15:20:44Z");
        assert_eq!(parsed.notes[0].edited_at, parsed.notes[0].created_at);
        assert!(to_file_string(&parsed).contains(NOTES_END));
    }

    /// HS2-32QDZ3: note authorship round-trips as `actor:` / `actor_id_hex:` tokens; an
    /// unknown role or a malformed id degrades instead of failing the file.
    #[test]
    fn note_actor_tokens_round_trip_and_degrade() {
        let mut ticket = sample_ticket_for_actor();
        ticket.notes[0].actor = Some(NoteActor {
            role: AttachmentActorRole::Ai,
            id: Some("codex-session 7".into()),
            on_behalf_of: None,
        });
        ticket.notes[1].actor = Some(NoteActor {
            role: AttachmentActorRole::Human,
            id: None,
            on_behalf_of: None,
        });
        let encoded = to_file_string(&ticket);
        assert!(encoded.contains(" actor: ai actor_id_hex: 636f6465782d73657373696f6e2037 -->"));
        assert!(encoded.contains(" actor: human -->"));
        let parsed = parse_file(&encoded).unwrap();
        assert_eq!(parsed.notes[0].actor, ticket.notes[0].actor);
        assert_eq!(parsed.notes[1].actor, ticket.notes[1].actor);
        for (token, expected) in [
            ("actor: robot", None),
            (
                "actor: system actor_id_hex: zz",
                Some((AttachmentActorRole::System, None)),
            ),
            ("actor_id_hex: 6869", None),
        ] {
            let text = encoded.replacen(" actor: human -->", &format!(" {token} -->"), 1);
            let parsed = parse_file(&text).unwrap();
            assert_eq!(
                parsed.notes[1]
                    .actor
                    .clone()
                    .map(|actor| (actor.role, actor.id)),
                expected,
                "{token}"
            );
        }
    }

    fn sample_ticket_for_actor() -> Ticket {
        let at = Timestamp::new("2026-08-19T15:21:44Z");
        let note = |id: &str, text: &str| Note {
            id: Ulid::from_string(id).unwrap(),
            kind: NoteKind::Regular,
            created_at: at.clone(),
            edited_at: at.clone(),
            summary: None,
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: text.into(),
        };
        let mut ticket = sample();
        ticket.notes = vec![
            note("01ARZ3NDEKTSV4RRFFQ69G5FA0", "by an ai"),
            note("01ARZ3NDEKTSV4RRFFQ69G5FA1", "by a human"),
        ];
        ticket
    }

    #[test]
    fn human_edited_note_marker_round_trips_and_defaults_false() {
        let mut ticket = sample_ticket_for_actor();
        ticket.notes[0].human_edited = true;
        let encoded = to_file_string(&ticket);
        assert!(encoded.contains("human_edited: true"));
        let decoded = parse_file(&encoded).unwrap();
        assert!(decoded.notes[0].human_edited);
        assert!(!decoded.notes[1].human_edited);
        assert_eq!(to_file_string(&decoded), encoded);
    }

    #[test]
    fn note_confidence_token_round_trips_beside_the_summary() {
        let mut ticket = sample();
        ticket.notes = vec![
            Note {
                id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FB2"),
                kind: NoteKind::Regular,
                created_at: "2026-08-19T15:20:44Z".into(),
                edited_at: "2026-08-19T15:20:44Z".into(),
                summary: Some("Shipped".into()),
                confidence: Some(Confidence::new(82).unwrap()),
                feedback_for: None,
                kind_explicit: false,
                feedback_request: false,
                response_to: None,
                ai_feedback: None,
                human_edited: false,
                actor: None,
                text: "## Result\nDone\n\n## Confidence\n82".into(),
            },
            Note {
                id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FB3"),
                kind: NoteKind::Regular,
                created_at: "2026-08-19T15:21:44Z".into(),
                edited_at: "2026-08-19T15:21:44Z".into(),
                summary: None,
                confidence: Some(Confidence::new(0).unwrap()),
                feedback_for: None,
                kind_explicit: false,
                feedback_request: false,
                response_to: None,
                ai_feedback: None,
                human_edited: false,
                actor: None,
                text: "zero is a real score".into(),
            },
        ];
        let encoded = to_file_string(&ticket);
        assert!(encoded.contains("summary_hex: 53686970706564 confidence: 82 -->"));
        assert!(encoded.contains("edited_at: 2026-08-19T15:21:44Z confidence: 0 -->"));
        assert_eq!(parse_file(&encoded).unwrap(), ticket);
        assert_eq!(to_file_string(&parse_file(&encoded).unwrap()), encoded);
    }

    #[test]
    fn notes_without_or_with_invalid_confidence_parse_as_unscored() {
        let mut ticket = sample();
        ticket.notes = vec![Note {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FB2"),
            kind: NoteKind::Regular,
            created_at: "2026-08-19T15:20:44Z".into(),
            edited_at: "2026-08-19T15:20:44Z".into(),
            summary: None,
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: "unscored".into(),
        }];
        let unscored = to_file_string(&ticket);
        assert!(!unscored.contains("confidence:"));
        let marker_end = "edited_at: 2026-08-19T15:20:44Z -->";
        for (token, expected) in [
            ("confidence: 101", None),
            ("confidence: -3", None),
            ("confidence: 8.5", None),
            ("confidence: high", None),
            ("confidence:", None),
            // A future writer's unknown token beside a valid score is ignored.
            ("confidence: 64 future_token: x", Some(64)),
        ] {
            let text = unscored.replace(
                marker_end,
                &format!("edited_at: 2026-08-19T15:20:44Z {token} -->"),
            );
            let parsed = parse_file(&text).unwrap();
            assert_eq!(
                parsed.notes[0].confidence.map(Confidence::get),
                expected,
                "{token}"
            );
            assert_eq!(parsed.notes[0].text, "unscored");
        }
    }

    #[test]
    fn activity_kind_and_distinct_note_timestamps_round_trip() {
        let mut ticket = sample();
        ticket.notes = vec![Note {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FB2"),
            kind: NoteKind::Activity,
            created_at: "2026-08-19T15:20:44Z".into(),
            edited_at: "2026-08-19T16:00:00Z".into(),
            summary: Some("Completed café investigation".into()),
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: "completed investigation".into(),
        }];
        let encoded = to_file_string(&ticket);
        assert!(encoded.contains("kind: activity"));
        assert!(
            encoded.contains(
                "summary_hex: 436f6d706c6574656420636166c3a920696e7665737469676174696f6e"
            )
        );
        assert_eq!(parse_file(&encoded).unwrap(), ticket);
    }

    #[test]
    fn a_note_with_an_unparseable_id_is_skipped_not_fatal() {
        let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV");
        let text = format!(
            "---\nid: {id}\nslug: HS-X\ntitle: t\ncategory: issue\n\
             created_at: t0\nupdated_at: t1\nschema: 1\n---\n\nbody\n\n## Notes\n\n\
             <!-- note: NOT-A-ULID -->\n2026-01-01T00:00:00Z — dropped\n\n\
             <!-- note: 01ARZ3NDEKTSV4RRFFQ69G5FB0 -->\n2026-01-01T00:00:00Z — kept\n"
        );
        let t = parse_file(&text).expect("parses despite one bad note");
        assert_eq!(t.notes.len(), 1);
        assert_eq!(t.notes[0].text, "kept");
    }

    #[test]
    fn serializer_output_always_reparses_across_body_and_note_shapes() {
        // Prevention (HS2-TH0TYF): the serializer must NEVER emit a file that `parse_file`
        // rejects, across the shape matrix that mattered for the store-scan bug: empty
        // details, no notes, notes present, and marker-like/escaped content in either the
        // body or a note. (The proptest covers this over random tickets; this pins the
        // specific corners as an always-on regression.)
        let base = || {
            let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV");
            Ticket::new(
                id,
                "HS-XXXXXX",
                "t",
                "issue",
                "2026-08-19T00:00:00Z",
                "2026-08-19T00:00:00Z",
            )
        };
        let note = |text: &str| Note {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0"),
            kind: NoteKind::Regular,
            created_at: "2026-08-19T00:00:00Z".into(),
            edited_at: "2026-08-19T00:00:00Z".into(),
            summary: None,
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: text.into(),
        };
        // Content that looks exactly like the structural markers, which the writer must
        // escape before placing inside its bounded blocks.
        let marker_like = format!("{NOTES_BEGIN}\n{NOTES_END}\n{BODY_END}\n{NOTE_END}\n## Notes");

        let mut cases: Vec<Ticket> = Vec::new();
        cases.push(base()); // empty details, no notes
        cases.push({
            let mut t = base(); // empty details, notes present
            t.notes = vec![note("a note")];
            t
        });
        cases.push({
            let mut t = base(); // details present, no notes
            t.details = "some details".into();
            t
        });
        cases.push({
            let mut t = base(); // details present, notes present
            t.details = "some details".into();
            t.notes = vec![note("a note")];
            t
        });
        cases.push({
            let mut t = base(); // marker-like body, no notes
            t.details = marker_like.clone();
            t
        });
        cases.push({
            let mut t = base(); // marker-like note content
            t.details = "d".into();
            t.notes = vec![note(&marker_like)];
            t
        });

        for t in cases {
            let text = to_file_string(&t);
            let back = parse_file(&text)
                .unwrap_or_else(|e| panic!("serializer emitted unparseable output: {e}\n{text}"));
            assert_eq!(back, t, "round-trip mismatch for {text:?}");
            assert_eq!(to_file_string(&back), text, "serialize is byte-idempotent");
        }
    }

    #[test]
    fn no_notes_ticket_never_emits_a_dangling_notes_marker() {
        // Regression (HS2-PRVPCQ): a ticket with no *writable* notes must not emit a
        // `NOTES_BEGIN`/`## Notes` header without its matching `NOTES_END`. That lopsided
        // shape is precisely what parses to a hard `ParseError` and used to abort the whole
        // store scan, hiding every healthy ticket. A dropped note (empty text or a local
        // feedback draft) must also leave no header behind.
        let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV");
        let mut t = Ticket::new(id, "HS-XXXXXX", "t", "issue", "t0", "t1");
        t.details = "just a body".into();
        t.notes = vec![Note {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0"),
            kind: NoteKind::FeedbackDraft,
            created_at: "t0".into(),
            edited_at: "t0".into(),
            summary: None,
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: "half-written".into(),
        }];
        let text = to_file_string(&t);
        assert!(
            !text.contains(NOTES_BEGIN),
            "no dangling notes-begin marker"
        );
        assert!(!text.contains(NOTES_END));
        assert!(!text.contains("## Notes"));
        assert!(parse_file(&text).unwrap().notes.is_empty());
    }

    #[test]
    fn a_notes_begin_without_its_end_marker_errors_cleanly_not_panics() {
        // Pin the exact field-failure shape: a bounded body followed by a `NOTES_BEGIN`
        // that is never closed by `NOTES_END`. The reader must return a deterministic
        // `ParseError::TrailingContent` (never panic), so a resilient caller can skip the
        // one bad file and keep loading the healthy tickets.
        let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV");
        let malformed = format!(
            "---\nid: {id}\nslug: HS-BROKEN\ntitle: t\ncategory: issue\n\
             created_at: t0\nupdated_at: t1\nschema: 1\n---\n\n\
             {BODY_BEGIN}\nbody\n{BODY_END}\n\n{NOTES_BEGIN}\n## Notes\n\nunterminated note\n"
        );
        assert!(matches!(
            parse_file(&malformed),
            Err(ParseError::TrailingContent)
        ));
    }

    /// HS2-AZ15GA: links round-trip through the file, a ticket without them emits no
    /// key, and a file written before the field existed reads with none.
    #[test]
    fn hs2_az15ga_orchestration_links_round_trip_and_old_files_read_empty() {
        use crate::{OrchestrationLink, OrchestrationRelation};
        let plain = sample();
        let old_text = to_file_string(&plain);
        assert!(!old_text.contains("orchestration_links"));
        assert!(
            parse_file(&old_text)
                .unwrap()
                .orchestration_links
                .is_empty()
        );
        let mut linked = sample();
        linked.orchestration_links = vec![
            OrchestrationLink {
                target_id: "01ARZ3NDEKTSV4RRFFQ69G5FC2".into(),
                connection_id: "github-main".into(),
                native_id: None,
                relation: OrchestrationRelation::Planned,
                operation_id: Some("op-1".into()),
            },
            OrchestrationLink {
                target_id: "01ARZ3NDEKTSV4RRFFQ69G5FC2".into(),
                connection_id: "jira-eng".into(),
                native_id: Some("ENG-42".into()),
                relation: OrchestrationRelation::Validated,
                operation_id: None,
            },
        ];
        let text = to_file_string(&linked);
        assert!(text.contains("orchestration_links:"));
        assert!(text.contains("relation: planned"));
        assert!(text.contains("native_id: ENG-42"));
        let parsed = parse_file(&text).unwrap();
        assert_eq!(parsed.orchestration_links, linked.orchestration_links);
        // Byte-stable: writing what was read changes nothing.
        assert_eq!(to_file_string(&parsed), text);
        // The key is part of the schema, never preserved as an unknown extra.
        assert!(!parsed.extra.contains_key("orchestration_links"));
    }

    #[test]
    fn known_keys_cover_serialized_fields() {
        // Guard against KNOWN_KEYS drifting from the struct: every key a fully
        // populated ticket emits must be recognized.
        let mut t = full_populated();
        t.extra.clear();
        let value = serde_yaml::to_value(&t).unwrap();
        for (k, _) in value.as_mapping().unwrap() {
            let key = k.as_str().unwrap();
            assert!(KNOWN_KEYS.contains(&key), "KNOWN_KEYS is missing `{key}`");
        }
    }

    fn full_populated() -> Ticket {
        let mut t = sample();
        t.completed_at = Some("x".into());
        t.verified_at = Some("x".into());
        t.closed_at = Some("x".into());
        t.close_reason = Some(CloseReason::Completed);
        t.duplicate_of = Some("01ARZ3NDEKTSV4RRFFQ69G5FC0".into());
        t.blocked_by = vec![ulid("01ARZ3NDEKTSV4RRFFQ69G5FC1")];
        t.blocked_reason = Some("x".into());
        t.orchestration_links = vec![crate::OrchestrationLink {
            target_id: "01ARZ3NDEKTSV4RRFFQ69G5FC2".into(),
            connection_id: "c".into(),
            native_id: Some("n".into()),
            relation: crate::OrchestrationRelation::Created,
            operation_id: Some("o".into()),
        }];
        t.group = Some("g".into());
        t.milestone = Some("7K3M9P2QXA".into());
        t.due_on = Some("2026-12-04".into());
        t.claimed_by = Some("w".into());
        t.claim_lease_expires_at = Some("x".into());
        t.worker_label = Some("w".into());
        t.claim_count = 1;
        t.review_requests = vec![ReviewRequest {
            who: "d@e.com".into(),
            kind: ReviewKind::Fyi,
            by: ulid("01ARZ3NDEKTSV4RRFFQ69G5FC3"),
            at: "x".into(),
            requested_by: None,
        }];
        t.external = vec![ExternalLink {
            system: "github".into(),
            repo: "r".into(),
            id: "1".into(),
            url: "u".into(),
            synced_at: "x".into(),
            remote_hash: "h".into(),
        }];
        t.moved_to_store = Some("other".into());
        t.copied_from = Some(ulid("01ARZ3NDEKTSV4RRFFQ69G5FC2"));
        t.legacy_number = Some("HS-1234".into());
        t
    }

    #[test]
    fn hs2_sy15vs_parse_rejects_ticket_with_unsafe_attachment_filename() {
        let mut ticket = sample();
        ticket.attachments.push(crate::ticket::Attachment {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FC4"),
            filename: "proof.png".into(),
            created_at: "2026-08-20T06:00:00Z".into(),
            batch_id: None,
            batch_label: None,
            actor: None,
            purpose: None,
            annotations: Vec::new(),
            crop: None,
        });
        let safe = to_file_string(&ticket);
        assert!(parse_file(&safe).is_ok());
        for bad in [
            "../../../../outside.txt",
            "/etc/hosts",
            "sub/file.txt",
            "dir\\file.txt",
            "..",
        ] {
            ticket.attachments[0].filename = bad.into();
            let text = to_file_string(&ticket);
            let error = parse_file(&text).unwrap_err();
            assert!(
                matches!(
                    error,
                    ParseError::UnsafeAttachmentFilename { id, .. }
                        if id == ticket.attachments[0].id
                ),
                "{bad:?}: {error}"
            );
            assert_eq!(error.code(), UNSAFE_ATTACHMENT_FILENAME_CODE, "HS2-39CT3J");
            assert!(
                error
                    .user_message()
                    .contains("hotsheet-cli doctor --repair-attachment-names"),
                "{bad:?}: the corrupt listing names the repair"
            );
            let lenient = parse_file_allowing_unsafe_attachment_names(&text).unwrap();
            assert_eq!(lenient.attachments[0].filename, bad);
        }
    }
}
