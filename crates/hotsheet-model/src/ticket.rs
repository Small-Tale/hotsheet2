//! The `Ticket` aggregate + its sub-records. The full field schema (types, tiers,
//! required/optional) is `docs/17-ticket-file-format.md`.
//!
//! The `Serialize`/`Deserialize` derives here cover the **YAML frontmatter only**:
//! `details` is the Markdown body and `notes` is the `## Notes` section, so both are
//! `#[serde(skip)]` and handled by [`crate::format`]. Unknown frontmatter keys are
//! retained in [`Ticket::extra`] (forward-compat, docs/17 §17.4).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ProjectTicketRef;
use crate::enums::{CloseReason, NoteKind, Priority, ReviewKind, StartedPhase, Status};
use crate::ids::Ulid;
use crate::timestamp::Timestamp;

/// A single note entry. `FeedbackDraft` notes are stored locally (per-user overlay),
/// not in the committed file (`docs/02` §2.6 / `docs/17` §17.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub id: Ulid,
    pub kind: NoteKind,
    /// Explicit author intent suppresses legacy lexical kind inference (HS2-CV5NMC).
    pub kind_explicit: bool,
    pub created_at: Timestamp,
    pub edited_at: Timestamp,
    /// Concise, plain-text timeline headline. Optional for files written before
    /// HS2-A32EAK and for note kinds that do not appear in the timeline.
    pub summary: Option<String>,
    /// The author's self-reported confidence (0-100) in the work this note reports,
    /// carried as the `confidence:` note-marker token (HS2-DWTJ43). Optional and
    /// absent on every note written before it existed.
    pub confidence: Option<Confidence>,
    /// Source note of an AI thumbs rating. Legacy files without this marker retain
    /// their relationship through the known first-line prefix.
    pub feedback_for: Option<Ulid>,
    /// New feedback requests use independent response tracking. Absent on legacy notes.
    pub feedback_request: bool,
    /// Feedback request answered by this note. Distinct from AI thumbs `feedback_for`.
    pub response_to: Option<Ulid>,
    /// Structured thumbs feedback. The note id is the stable rating id; edits replace
    /// its current value and `None` rating records a withdrawal.
    pub ai_feedback: Option<AiFeedback>,
    /// A human changed the text after AI authorship; remains true even after a revert.
    pub human_edited: bool,
    /// Who wrote the note: the acting role and optional stable id of the mutation that
    /// created it (HS2-32QDZ3), carried as the `actor:` / `actor_id_hex:` note-marker
    /// tokens. Absent on notes written before it existed or by an unspecified caller.
    pub actor: Option<NoteActor>,
    pub text: String,
}

/// The author of a note (HS2-32QDZ3): the role vocabulary shared with attachment
/// provenance plus an optional stable identity (worker id, account, or tool name).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteActor {
    pub role: AttachmentActorRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Whom an AI creator acted for (HS2-BZQ5V6): `human` when a person asked for the
    /// ticket (in chat, or through intake of their own request). Only a ticket's
    /// `created_by` carries it, and only with role `ai`; note actors never do. Absent is
    /// the AI's own initiative. Older readers ignore the key and drop it on rewrite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_behalf_of: Option<OnBehalfOf>,
}

/// The principal an AI ticket creator acted for (HS2-BZQ5V6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnBehalfOf {
    Human,
}

impl OnBehalfOf {
    /// Parse the wire spelling (`human`, case-insensitive); anything else is an explicit
    /// error naming the accepted value.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "human" => Ok(Self::Human),
            other => Err(format!("invalid on_behalf_of '{other}': expected human")),
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Human => "human",
        }
    }
}

impl NoteActor {
    /// An actor with a role and optional id, acting for no one else.
    #[must_use]
    pub fn new(role: AttachmentActorRole, id: Option<String>) -> Self {
        Self {
            role,
            id,
            on_behalf_of: None,
        }
    }

    /// Whether a `created-by:` search value names this creator (HS2-F3WJ5Z): its actor id or
    /// its role (`human`, `ai`, `system`), compared case-insensitively. The index's SQL and the
    /// web client's evaluator apply the same rule.
    #[must_use]
    pub fn matches_creator(&self, value: &str) -> bool {
        let value = value.trim();
        let role = match self.role {
            AttachmentActorRole::Human => "human",
            AttachmentActorRole::Ai => "ai",
            AttachmentActorRole::System => "system",
            AttachmentActorRole::Unknown => "unknown",
        };
        !value.is_empty()
            && (role.eq_ignore_ascii_case(value)
                || self
                    .id
                    .as_deref()
                    .is_some_and(|id| id.eq_ignore_ascii_case(value)))
    }

    /// An AI created this ticket because a person asked for it (HS2-BZQ5V6): it renders
    /// and filters like a person's ticket while its authorship stays recorded as AI.
    #[must_use]
    pub fn ai_for_human(&self) -> bool {
        self.role == AttachmentActorRole::Ai && self.on_behalf_of == Some(OnBehalfOf::Human)
    }

    /// An AI created this ticket on its own initiative: the `ai-created` filter, lifecycle
    /// fact, and quiet summary all use this one rule (HS2-9FPHWY, HS2-BZQ5V6).
    #[must_use]
    pub fn ai_initiated(&self) -> bool {
        self.role == AttachmentActorRole::Ai && self.on_behalf_of.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiFeedbackRating {
    Helpful,
    NotHelpful,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiFeedback {
    /// Stable source identifier, such as `note:<id>` or `activity:<id>`.
    pub target: String,
    /// Absent after withdrawal; the source note remains for audit.
    pub rating: Option<AiFeedbackRating>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explanation: Option<String>,
}

impl AiFeedback {
    pub fn from_legacy_text(text: &str) -> Option<Self> {
        let first = text.lines().next()?;
        let target = Note::ai_feedback_target(text)?;
        let rating = if first.ends_with("Helpful — keep suggestions like this.") {
            AiFeedbackRating::Helpful
        } else {
            AiFeedbackRating::NotHelpful
        };
        let explanation = text[first.len()..].trim();
        Some(Self {
            target: target.to_owned(),
            rating: Some(rating),
            explanation: (!explanation.is_empty()).then(|| explanation.to_owned()),
        })
    }
}

/// A validated AI completion confidence score: an integer percentage from 0 to 100
/// (`docs/17` §17.3, HS2-DWTJ43). Construct through [`Confidence::new`] or
/// [`str::parse`] so an out-of-range value can never reach a ticket file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct Confidence(u8);

/// Why a confidence value was rejected. The message is shared by every write surface
/// (CLI, server, MCP) so callers see one explicit contract.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("confidence must be an integer from 0 to 100 (got {0})")]
pub struct ConfidenceError(pub String);

impl Confidence {
    pub const MAX: u8 = 100;

    pub fn new(value: u64) -> Result<Self, ConfidenceError> {
        u8::try_from(value)
            .ok()
            .filter(|value| *value <= Self::MAX)
            .map(Self)
            .ok_or_else(|| ConfidenceError(value.to_string()))
    }

    pub fn get(self) -> u8 {
        self.0
    }
}

impl std::str::FromStr for Confidence {
    type Err = ConfidenceError;

    /// Accept only a plain base-10 integer (no sign, fraction, or whitespace padding
    /// beyond trimming), matching the documented `confidence: NN` token.
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let trimmed = value.trim();
        if trimmed.is_empty() || !trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(ConfidenceError(value.to_string()));
        }
        trimmed
            .parse::<u64>()
            .map_err(|_| ConfidenceError(value.to_string()))
            .and_then(Self::new)
    }
}

impl std::fmt::Display for Confidence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl Note {
    /// Current structured value or an exact legacy thumbs note. A structured
    /// withdrawal wins over its still-readable text.
    pub fn ai_feedback_value(&self) -> Option<AiFeedback> {
        if let Some(feedback) = &self.ai_feedback {
            return Some(feedback.clone());
        }
        AiFeedback::from_legacy_text(&self.text)
    }

    /// Source note of a thumbs rating written by the web client. New Git notes carry
    /// a marker; the exact legacy prefix remains a link for older and provider notes.
    /// Malformed or non-note targets stay ordinary notes so they cannot disappear.
    pub fn ai_feedback_for_note(&self) -> Option<Ulid> {
        self.ai_feedback
            .as_ref()
            .and_then(|feedback| feedback.target.strip_prefix("note:"))
            .and_then(|id| Ulid::from_string(id).ok())
            .or(self.feedback_for)
            .or_else(|| Self::feedback_parent_from_text(&self.text))
    }

    pub fn feedback_parent_from_text(text: &str) -> Option<Ulid> {
        let target = Self::ai_feedback_target(text)?;
        Ulid::from_string(target.strip_prefix("note:")?).ok()
    }

    pub fn is_ai_thumbs_feedback(&self) -> bool {
        self.ai_feedback.is_some()
            || self.feedback_for.is_some()
            || Self::text_is_ai_thumbs_feedback(&self.text)
    }

    pub fn text_is_ai_thumbs_feedback(text: &str) -> bool {
        Self::ai_feedback_target(text).is_some()
    }

    fn ai_feedback_target(text: &str) -> Option<&str> {
        let first = text.lines().next()?;
        let target = first.strip_prefix("AI feedback for ")?;
        let (id, rating) = target.rsplit_once(": ")?;
        if !matches!(
            rating,
            "Helpful — keep suggestions like this." | "Not helpful — stop suggestions like this."
        ) {
            return None;
        }
        Some(id)
    }

    /// Whether note text carried HS1's historical feedback marker (HS1 import only).
    ///
    /// HS1 accepted the case-sensitive all-caps phrase anywhere on a line and did not
    /// require a colon. HS2 readers no longer use this rule (HS2-RG6Z9H): the HS1 importer
    /// applies it once and stores the result as the note's kind, so an imported note keeps
    /// the meaning HS1 gave it. Markdown blockquote lines are ignored (HS2-HG7FZ0).
    pub fn hs1_text_requests_feedback(text: &str) -> bool {
        text.lines()
            .filter(|line| !line.trim_start().starts_with('>'))
            .any(|line| line.contains("FEEDBACK NEEDED"))
    }

    /// Whether note text opens a feedback request when its kind was not set explicitly
    /// (HS2-RG6Z9H).
    ///
    /// Notes use the details line-start rule ([`Self::details_request_feedback`]), so prose
    /// that mentions the marker mid-line, in inline code, in a quote or in a code block
    /// never opens a request. A reply that quotes the original request back (HS2-HG7FZ0)
    /// therefore stays a reply. Notes alone also accept HS1's urgent form, the word
    /// `IMMEDIATE` and one space before the phrase, because HS1's ask-feedback tool wrote
    /// that prefix at the start of a note. The web client mirrors this in
    /// `textRequestsFeedback` (`clients/web/src/feedback-needed.ts`).
    pub fn text_requests_feedback(text: &str) -> bool {
        Self::line_start_feedback_marker(text, true)
    }

    /// Whether ticket details carry the dedicated feedback marker (HS2-FF9ZMS).
    ///
    /// Details are free prose that often describes feedback state, so a mention there
    /// must not open a request on a new ticket. Details open one only when a line *begins*
    /// with the case-sensitive phrase:
    /// - up to three spaces of indentation are allowed, then an optional heading (`#`…),
    ///   list (`-`, `*`, `+`, `1.`, `1)`) and emphasis (`**`, `__`, `*`, `_`) prefix;
    /// - the phrase must be followed by the end of the line or a non-word character.
    ///
    /// Quoted lines, fenced code blocks and indented code never count. Notes use the same
    /// rule plus HS1's urgent prefix ([`Self::text_requests_feedback`], HS2-RG6Z9H). The
    /// web client mirrors this in `detailsTextRequestsFeedback`
    /// (`clients/web/src/feedback-needed.ts`).
    pub fn details_request_feedback(text: &str) -> bool {
        Self::line_start_feedback_marker(text, false)
    }

    /// The shared line-start marker scan; `allow_immediate` admits HS1's urgent prefix.
    fn line_start_feedback_marker(text: &str, allow_immediate: bool) -> bool {
        const MARKER: &str = "FEEDBACK NEEDED";
        let mut fence: Option<(char, usize)> = None;
        for line in text.lines() {
            let indent = line.len() - line.trim_start_matches(' ').len();
            let body = line.trim_start_matches(' ');
            // A fence opens and closes on a run of three or more backticks or tildes.
            let run = |c: char| body.chars().take_while(|&x| x == c).count();
            if let Some((c, n)) = fence {
                if indent < 4 && run(c) >= n && body[run(c)..].trim().is_empty() {
                    fence = None;
                }
                continue;
            }
            if indent < 4
                && let Some(c) = ['`', '~'].into_iter().find(|&c| run(c) >= 3)
            {
                fence = Some((c, run(c)));
                continue;
            }
            // Indented code, tab-indented text and quotes never carry the marker.
            if indent >= 4 || body.starts_with('\t') || body.starts_with('>') {
                continue;
            }
            let mut rest = body;
            let hashes = rest.chars().take_while(|&c| c == '#').count();
            if (1..=6).contains(&hashes) && rest[hashes..].starts_with(' ') {
                rest = rest[hashes..].trim_start_matches(' ');
            }
            if let Some(after) = rest
                .strip_prefix("- ")
                .or_else(|| rest.strip_prefix("* "))
                .or_else(|| rest.strip_prefix("+ "))
            {
                rest = after.trim_start_matches(' ');
            } else {
                let digits = rest.chars().take_while(char::is_ascii_digit).count();
                if (1..=9).contains(&digits)
                    && (rest[digits..].starts_with(". ") || rest[digits..].starts_with(") "))
                {
                    rest = rest[digits + 2..].trim_start_matches(' ');
                }
            }
            let mut emphasis = "";
            for opener in ["**", "__", "*", "_"] {
                if let Some(after) = rest.strip_prefix(opener) {
                    (rest, emphasis) = (after, opener);
                    break;
                }
            }
            if allow_immediate {
                rest = rest.strip_prefix("IMMEDIATE ").unwrap_or(rest);
            }
            if let Some(after) = rest.strip_prefix(MARKER) {
                // The matching closing emphasis ends the word; any other word character
                // (FEEDBACK NEEDEDS, FEEDBACK NEEDED_X) means this is not the marker.
                let after = after
                    .strip_prefix(emphasis)
                    .filter(|_| !emphasis.is_empty())
                    .unwrap_or(after);
                if !after
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_')
                {
                    return true;
                }
            }
        }
        false
    }

    /// Canonical append/read inference for legacy callers only (HS2-CV5NMC).
    /// Early automation wrote the feedback marker as a regular note. Preserve that
    /// convention unless the caller explicitly selected the note kind. Only a line-start
    /// marker counts (HS2-RG6Z9H, [`Self::text_requests_feedback`]); a stored non-regular
    /// kind is returned unchanged, so reads never reclassify a stored request.
    pub fn infer_kind(kind: NoteKind, explicit: bool, text: &str) -> NoteKind {
        if kind == NoteKind::Regular
            && !explicit
            && !Self::text_is_ai_thumbs_feedback(text)
            && Self::text_requests_feedback(text)
        {
            NoteKind::FeedbackNeeded
        } else {
            kind
        }
    }

    /// Whether this note opens a typed or legacy feedback exchange.
    pub fn is_feedback_needed_request(&self) -> bool {
        !self.is_ai_thumbs_feedback()
            && Self::infer_kind(self.kind, self.kind_explicit, &self.text)
                == NoteKind::FeedbackNeeded
    }

    /// Whether this note takes part in a feedback exchange: a typed or legacy request, a
    /// linked or sequential reply, or any ordinary note that would answer one. While any
    /// such note exists the ticket details marker no longer decides feedback state
    /// (HS2-NVD36W); mirrors the web client's `hasFeedbackExchange`.
    pub fn participates_in_feedback_exchange(&self) -> bool {
        matches!(self.kind, NoteKind::Regular | NoteKind::FeedbackNeeded)
            && !self.is_ai_thumbs_feedback()
    }

    /// Whether an explicitly `regular` note carries a line-start feedback marker that its
    /// kind suppresses (HS2-C1CFSH). It uses the note rule (HS2-RG6Z9H), so a note that
    /// only mentions the marker mid-line is not warned about: without the explicit kind it
    /// would not open a request either. Such a note never opens a request, which is almost
    /// always an authoring mistake, so write paths warn about it. A linked reply is
    /// intentionally regular and AI thumbs ratings are never requests, so both are exempt.
    pub fn explicit_kind_suppresses_feedback_marker(
        kind: NoteKind,
        explicit: bool,
        responds: bool,
        text: &str,
    ) -> bool {
        kind == NoteKind::Regular
            && explicit
            && !responds
            && !Self::text_is_ai_thumbs_feedback(text)
            && Self::text_requests_feedback(text)
    }

    /// Whether an AI note asks the maintainer something but is stored as a regular note,
    /// so its ticket never shows Feedback Needed (HS2-4ZC8VT).
    ///
    /// The note-kind inference stays line-start only (HS2-RG6Z9H); this never changes a
    /// kind. It only lets write paths and the note doctor *surface* the likely mistake. It
    /// is true when the note was written by an AI actor, its kind after legacy inference
    /// ([`Self::infer_kind`]) is `regular`, it is not a linked reply or an AI thumbs
    /// rating, the HS2-C1CFSH warning does not already cover it, and its text
    /// [`poses a question`](Self::text_poses_feedback_question). Human and unattributed
    /// notes are never flagged.
    pub fn unflagged_feedback_prompt(
        kind: NoteKind,
        explicit: bool,
        responds: bool,
        ai: bool,
        text: &str,
    ) -> bool {
        ai && !responds
            && Self::infer_kind(kind, explicit, text) == NoteKind::Regular
            && !Self::text_is_ai_thumbs_feedback(text)
            && !Self::explicit_kind_suppresses_feedback_marker(kind, explicit, responds, text)
            && Self::text_poses_feedback_question(text)
    }

    /// Whether note text looks like a question for the maintainer (HS2-4ZC8VT): a choice
    /// group that names an uppercase `CHOICE`, or a `FEEDBACK NEEDED` label. A label is the
    /// marker inside a Markdown heading, in emphasis, or followed by a colon; a plain prose
    /// mention mid-sentence is not one. Quoted lines, fenced or indented code and inline
    /// code never count.
    pub fn text_poses_feedback_question(text: &str) -> bool {
        const MARKER: &str = "FEEDBACK NEEDED";
        let mut fence: Option<(char, usize)> = None;
        let mut unquoted = String::new();
        let mut labelled = false;
        for line in text.lines() {
            let indent = line.len() - line.trim_start_matches(' ').len();
            let body = line.trim_start_matches(' ');
            let run = |c: char| body.chars().take_while(|&x| x == c).count();
            if let Some((c, n)) = fence {
                if indent < 4 && run(c) >= n && body[run(c)..].trim().is_empty() {
                    fence = None;
                }
                unquoted.push_str(line);
                unquoted.push('\n');
                continue;
            }
            if indent < 4
                && let Some(c) = ['`', '~'].into_iter().find(|&c| run(c) >= 3)
            {
                fence = Some((c, run(c)));
                unquoted.push_str(line);
                unquoted.push('\n');
                continue;
            }
            if body.starts_with('>') {
                continue;
            }
            unquoted.push_str(line);
            unquoted.push('\n');
            if indent >= 4 || body.starts_with('\t') || labelled {
                continue;
            }
            let heading = {
                let hashes = body.chars().take_while(|&c| c == '#').count();
                (1..=6).contains(&hashes) && body[hashes..].starts_with(' ')
            };
            // Text outside inline code spans: every odd backtick-delimited segment is code.
            for (segment_index, segment) in body.split('`').enumerate() {
                if segment_index % 2 == 1 {
                    continue;
                }
                for (at, _) in segment.match_indices(MARKER) {
                    let before = segment[..at].chars().next_back();
                    let after = &segment[at + MARKER.len()..];
                    let emphasised =
                        matches!(before, Some('*' | '_')) && after.starts_with(['*', '_']);
                    let label = after.trim_start_matches(['*', '_']).starts_with(':');
                    labelled |= heading || emphasised || label;
                }
            }
        }
        labelled
            || (unquoted.contains("CHOICE")
                && crate::feedback_choices::parse_feedback_choices(&unquoted)
                    .is_some_and(|document| !document.groups.is_empty()))
    }

    /// Whether note text cites an internal id (HS2-4ZC8VT): a 26-character uppercase
    /// ULID-shaped token such as a note id. Note ids are never visible to users, so a
    /// feedback request must restate each question instead of pointing at another note.
    pub fn text_cites_internal_id(text: &str) -> bool {
        text.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|token| {
                token.len() == 26
                    && token.bytes().any(|b| b.is_ascii_digit())
                    && token.bytes().all(|b| {
                        b.is_ascii_digit()
                            || (b.is_ascii_uppercase() && !matches!(b, b'I' | b'L' | b'O' | b'U'))
                    })
                    && token.as_bytes()[0] <= b'7'
            })
    }
}

/// Durable metadata for one attachment payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaAnnotation {
    pub id: String,
    /// Rectangle coordinates normalized to 0…10,000 relative to the media itself.
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// Video/SVG timeline range. Equal endpoints represent one point in time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Optional geometry beyond the legacy bounding rectangle. Presence requires the
    /// guarded ticket schema v3 so older writers cannot silently discard it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<AnnotationShape>,
    /// Reviewer intent in priority order. An empty list inherits the shape default.
    /// Unknown values remain strings so future intent kinds survive a round trip.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intents: Vec<String>,
}

impl MediaAnnotation {
    pub fn shape_type(&self) -> &'static str {
        match &self.shape {
            None | Some(AnnotationShape::Rect) => "rect",
            Some(AnnotationShape::Strike) => "strike",
            Some(AnnotationShape::Freehand { .. }) => "freehand",
            Some(AnnotationShape::Arrow { .. }) => "arrow",
            Some(AnnotationShape::Insertion { .. }) => "insertion",
        }
    }

    pub fn default_intent(&self) -> &'static str {
        match &self.shape {
            Some(AnnotationShape::Strike) => "remove",
            Some(AnnotationShape::Insertion { .. }) => "insert",
            Some(AnnotationShape::Arrow {
                start_head,
                end_head,
                ..
            }) => {
                let points = |head: &AnnotationArrowHead| {
                    matches!(
                        head,
                        AnnotationArrowHead::Open | AnnotationArrowHead::Closed
                    )
                };
                if (points(start_head) && *end_head == AnnotationArrowHead::None)
                    || (*start_head == AnnotationArrowHead::None && points(end_head))
                {
                    "move"
                } else {
                    "comment"
                }
            }
            _ => "comment",
        }
    }

    /// First explicitly added non-default intent, or the shape's default.
    pub fn primary_intent(&self) -> &str {
        let default = self.default_intent();
        self.intents
            .iter()
            .find(|intent| intent.as_str() != default)
            .map(String::as_str)
            .unwrap_or(default)
    }

    /// Named colour family for known intents. Future unknown intents have no assigned colour.
    pub fn primary_intent_color(&self) -> Option<&'static str> {
        match self.primary_intent() {
            "comment" => Some("blue"),
            "bug" => Some("red"),
            "change" => Some("orange"),
            "insert" => Some("green"),
            "remove" => Some("purple"),
            "move" => Some("teal"),
            "question" => Some("yellow"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnnotationPoint {
    pub x: u32,
    pub y: u32,
}

/// Style at either end of an annotation arrow; matches UX Review's wire names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnnotationArrowHead {
    #[default]
    None,
    Open,
    Closed,
    Flat,
    OpenCircle,
    ClosedCircle,
}

impl AnnotationArrowHead {
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Open => "open",
            Self::Closed => "closed",
            Self::Flat => "flat",
            Self::OpenCircle => "open circle",
            Self::ClosedCircle => "closed circle",
        }
    }
}

fn default_end_head() -> AnnotationArrowHead {
    AnnotationArrowHead::Closed
}

fn is_default_start_head(head: &AnnotationArrowHead) -> bool {
    *head == AnnotationArrowHead::None
}

fn is_default_end_head(head: &AnnotationArrowHead) -> bool {
    *head == AnnotationArrowHead::Closed
}

fn default_closed() -> bool {
    true
}

fn is_closed(value: &bool) -> bool {
    *value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AnnotationShape {
    Rect,
    Strike,
    Freehand {
        points: Vec<AnnotationPoint>,
        #[serde(default = "default_closed", skip_serializing_if = "is_closed")]
        closed: bool,
    },
    Arrow {
        points: Vec<AnnotationPoint>,
        #[serde(
            default,
            rename = "startHead",
            skip_serializing_if = "is_default_start_head"
        )]
        start_head: AnnotationArrowHead,
        #[serde(
            default = "default_end_head",
            rename = "endHead",
            skip_serializing_if = "is_default_end_head"
        )]
        end_head: AnnotationArrowHead,
    },
    Insertion {
        point: AnnotationPoint,
    },
}

const ANNOTATION_EXTENT: u32 = 10_000;

fn point_box(points: &[AnnotationPoint]) -> Option<(u32, u32, u32, u32)> {
    let min_x = points.iter().map(|point| point.x).min()?;
    let min_y = points.iter().map(|point| point.y).min()?;
    let max_x = points.iter().map(|point| point.x).max()?;
    let max_y = points.iter().map(|point| point.y).max()?;
    if max_x > ANNOTATION_EXTENT || max_y > ANNOTATION_EXTENT {
        return None;
    }
    let x = min_x.min(ANNOTATION_EXTENT - 1);
    let y = min_y.min(ANNOTATION_EXTENT - 1);
    Some((x, y, max_x.max(x + 1) - x, max_y.max(y + 1) - y))
}

/// Public validation diagnostic for invalid replacement annotation metadata.
pub const INVALID_MEDIA_ANNOTATIONS: &str = "annotations require unique ids, valid shape geometry and bounding boxes, nonempty unique intents, and complete ordered time ranges";

/// Shared validation for a complete replacement batch of media annotations.
pub fn validate_media_annotations(annotations: &[MediaAnnotation]) -> Result<(), &'static str> {
    let mut seen = std::collections::HashSet::new();
    for annotation in annotations {
        let valid_rectangle = annotation.width > 0
            && annotation.height > 0
            && annotation.x.saturating_add(annotation.width) <= ANNOTATION_EXTENT
            && annotation.y.saturating_add(annotation.height) <= ANNOTATION_EXTENT;
        let valid_time = match (annotation.start_ms, annotation.end_ms) {
            (Some(start), Some(end)) => start <= end,
            (None, None) => true,
            _ => false,
        };
        let valid_shape = match &annotation.shape {
            None | Some(AnnotationShape::Rect | AnnotationShape::Strike) => true,
            Some(AnnotationShape::Freehand { points, .. }) if points.len() >= 3 => {
                point_box(points).is_some_and(|bounds| {
                    bounds
                        == (
                            annotation.x,
                            annotation.y,
                            annotation.width,
                            annotation.height,
                        )
                })
            }
            Some(AnnotationShape::Arrow { points, .. }) if points.len() >= 2 => point_box(points)
                .is_some_and(|bounds| {
                    bounds
                        == (
                            annotation.x,
                            annotation.y,
                            annotation.width,
                            annotation.height,
                        )
                }),
            Some(AnnotationShape::Insertion { point }) => point_box(std::slice::from_ref(point))
                .is_some_and(|bounds| {
                    bounds
                        == (
                            annotation.x,
                            annotation.y,
                            annotation.width,
                            annotation.height,
                        )
                }),
            _ => false,
        };
        let mut intents = std::collections::HashSet::new();
        let valid_intents = annotation
            .intents
            .iter()
            .all(|intent| !intent.trim().is_empty() && intents.insert(intent));
        if !seen.insert(&annotation.id)
            || !valid_rectangle
            || !valid_time
            || !valid_shape
            || !valid_intents
        {
            return Err(INVALID_MEDIA_ANNOTATIONS);
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageCrop {
    /// Integer pixels in the immutable original image, with a top-left origin.
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Longest attachment filename, in bytes, that fits one path component on every
/// supported filesystem.
pub const MAX_ATTACHMENT_FILENAME_BYTES: usize = 255;

/// Validate that an attachment filename is exactly one normal path component, so
/// joining it onto a ticket's attachment directory can never leave that directory
/// (HS2-SY15VS). Ticket files arrive by git sync from other clones, so the stored
/// [`Attachment::filename`] is untrusted: the parser rejects unsafe names and every
/// filesystem join asserts this again.
///
/// Rejects empty names, names over [`MAX_ATTACHMENT_FILENAME_BYTES`], `.` and `..`,
/// either path separator (`/` or `\`, which Windows also treats as a separator),
/// NUL, and anything the platform path parser does not read as a single normal
/// component (absolute paths, Windows drive or UNC prefixes).
pub fn safe_attachment_component(name: &str) -> Result<&str, &'static str> {
    if name.is_empty() {
        return Err("attachment filename is empty");
    }
    if name.len() > MAX_ATTACHMENT_FILENAME_BYTES {
        return Err("attachment filename is longer than 255 bytes");
    }
    if name == "." || name == ".." {
        return Err("attachment filename is a relative directory reference");
    }
    if name.contains(['/', '\\']) {
        return Err("attachment filename contains a path separator");
    }
    if name.contains('\0') {
        return Err("attachment filename contains NUL");
    }
    let mut components = std::path::Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(std::path::Component::Normal(component)), None) if component == name => Ok(name),
        _ => Err("attachment filename is not a single path component"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub id: Ulid,
    pub filename: String,
    pub created_at: Timestamp,
    /// Stable identity shared by files added in one gesture or AI operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<String>,
    /// Optional user-facing batch name. Round labels are derived and never stored here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<AttachmentActor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<AttachmentPurpose>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub annotations: Vec<MediaAnnotation>,
    /// One non-destructive rectangle relative to the immutable original image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<ImageCrop>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentActor {
    /// Stable account/tool identity where one is available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub role: AttachmentActorRole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentActorRole {
    Human,
    Ai,
    System,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentPurpose {
    ProblemEvidence,
    CorrectnessEvidence,
    Reference,
    Other,
}

impl std::str::FromStr for AttachmentPurpose {
    type Err = serde::de::value::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::deserialize(serde::de::value::StrDeserializer::new(value))
    }
}

/// Optional provenance/grouping fields supplied when an attachment is created or regrouped.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<AttachmentActor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<AttachmentPurpose>,
}

impl AttachmentMetadata {
    pub fn validate(&self) -> Result<(), String> {
        if self.batch_label.is_some() && self.batch_id.is_none() {
            return Err("attachment batch_label requires batch_id".into());
        }
        for (label, value) in [
            ("batch_id", self.batch_id.as_deref()),
            ("batch_label", self.batch_label.as_deref()),
            (
                "actor.identity",
                self.actor
                    .as_ref()
                    .and_then(|actor| actor.identity.as_deref()),
            ),
            (
                "actor.display_name",
                self.actor
                    .as_ref()
                    .and_then(|actor| actor.display_name.as_deref()),
            ),
        ] {
            if value.is_some_and(|value| value.trim().is_empty() || value.len() > 200) {
                return Err(format!("attachment {label} must contain 1–200 bytes"));
            }
        }
        Ok(())
    }
}

/// A request for a specific person's involvement (`docs/10` §10.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewRequest {
    pub who: String,
    pub kind: ReviewKind,
    pub by: Ulid,
    pub at: Timestamp,
    /// Git email of the person who requested the review. Optional for files written
    /// before HS2-NZT80R; new writes populate it from the store's git identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_by: Option<String>,
}

/// A link to a ticket's counterpart in an external tracker (`docs/16` §16.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalLink {
    pub system: String,
    pub repo: String,
    pub id: String,
    pub url: String,
    pub synced_at: Timestamp,
    pub remote_hash: String,
}

/// One durable transition in a ticket's claim-lease lifecycle. The current lease fields
/// remain the live coordination signal; this append-only history exists for exact process
/// timing and audit across expiry, handoff, and repeated claims.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimEvent {
    pub id: Ulid,
    pub kind: ClaimEventKind,
    pub worker: String,
    pub at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_expires_at: Option<Timestamp>,
    /// The worker's estimated completion time as of this claim or renewal (HS2-DQQ0AX).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_label: Option<String>,
    /// The Hot Sheet host that wrote this claim or renewal (HS2-DQJPW0); absent in history
    /// written before hosts were recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// Why a Release was recorded when the worker did not ask for it (HS2-0M383C): absent on
    /// every deliberate release and in history written before reasons were recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<ClaimEventReason>,
    /// The readable holder that took the ticket, beside [`ClaimEventReason::LostAfterSync`]
    /// (HS2-0M383C): a label or worker id, never a keyed digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimEventKind {
    Claim,
    Renew,
    Release,
}

/// Why Hot Sheet itself recorded a claim event (HS2-0M383C).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimEventReason {
    /// After a sync, another machine's claim named the holder, so this worker's claim ended
    /// without the worker releasing it.
    LostAfterSync,
    /// A reason written by a newer Hot Sheet that this version does not know; reading it
    /// must never make the ticket unreadable.
    #[serde(other)]
    Unknown,
}

/// A ticket. Shared frontmatter fields serialize to YAML; `details` renders as the
/// Markdown body and `notes` under `## Notes`. Optional/empty fields are omitted for
/// clean diffs. Construct via [`Ticket::new`] and fill the rest.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Ticket {
    pub id: Ulid,
    pub slug: String,
    pub title: String,
    pub category: String,
    #[serde(default)]
    pub priority: Priority,
    #[serde(default)]
    pub status: Status,
    /// Optional progress inside Started; absent on legacy tickets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_phase: Option<StartedPhase>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub up_next: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<Ulid>,
    /// Explicit follow-up tickets; unlike blockers or Markdown mentions these are
    /// directed relationships from this source to provider-qualified targets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub follow_ups: Vec<ProjectTicketRef>,
    /// Structured links to tickets in declared orchestration targets (HS2-AZ15GA,
    /// docs/26 §26.3). Empty for every ticket that is not an orchestration ticket.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orchestration_links: Vec<crate::OrchestrationLink>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
    /// The one group this ticket belongs to (HS2-PDSHNN); absent means ungrouped. Holds a
    /// group id from the project's registry (HS2-9KZSD4); a value that is not id-shaped is
    /// a legacy name awaiting migration. Compare through [`crate::group::group_value_key`].
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::group::deserialize_group"
    )]
    pub group: Option<String>,
    /// The one milestone this ticket belongs to (HS2-A820C1, docs/38 §38.2): a registry id.
    /// An id the reading project's registry does not name is kept and read as unknown.
    /// Organization, not content: changing it does not bump `updated_at`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::milestone_link::deserialize_scalar_text"
    )]
    pub milestone: Option<String>,
    /// The ticket's own due date, `YYYY-MM-DD` (HS2-A820C1, docs/38 §38.3). Its effective
    /// due is the earlier of this and its open milestone's date. Does not bump `updated_at`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::milestone_link::deserialize_scalar_text"
    )]
    pub due_on: Option<String>,
    pub created_at: Timestamp,
    /// Who created the ticket (HS2-9FPHWY): the acting role and optional stable id of the
    /// creating mutation, in the note-authorship vocabulary. Write-once; absent on tickets
    /// created before it existed or by an unspecified caller, which clients treat as unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<NoteActor>,
    pub updated_at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<Timestamp>,

    // Close outcome (`docs/02` §2.6a) — separate optional field, orthogonal to status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_reason: Option<CloseReason>,
    /// Canonical duplicate target. Legacy git-only tickets contain a bare ULID; new
    /// cross-project/provider references use `@<project>/<connection>:<native-id>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duplicate_of: Option<String>,

    // Coordination (`docs/05` §5.7) — ephemeral, lease-expiring.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_lease_expires_at: Option<Timestamp>,
    /// The live claim holder's estimated completion time (HS2-DQQ0AX). Meaningful only while
    /// the claim is live; cleared with the claim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_eta_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_label: Option<String>,
    /// The opaque id of the Hot Sheet host (machine home) whose worker holds the live claim
    /// (HS2-DQJPW0). Another server sees the claim through the synced store and can tell it is
    /// remote; absent for claims written before hosts were recorded. Cleared with the claim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_host: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub claim_count: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub claim_history: Vec<ClaimEvent>,

    // Assignment (`docs/10` §10.2).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assignees: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub review_requests: Vec<ReviewRequest>,

    // External sync (`docs/16` §16.2).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external: Vec<ExternalLink>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,

    // Move tombstone (`docs/02` §2.13) — only on a `Status::Moved` record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_to_store: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_at: Option<Timestamp>,

    // Provenance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copied_from: Option<Ulid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transfer_operation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transferred_from: Option<String>,
    /// The HS1 ticket number (e.g. `HS-1234`) this ticket was imported from, retained so
    /// legacy references in titles/details/notes resolve and search against the new ticket
    /// (HS2-4H2ZR1). It is provenance metadata, not an HS2 identity; only the importer sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_number: Option<String>,

    pub schema: u32,

    /// The Markdown body — **not** frontmatter.
    #[serde(skip)]
    pub details: String,

    /// The `## Notes` section — **not** frontmatter.
    #[serde(skip)]
    pub notes: Vec<Note>,

    /// Frontmatter keys the current schema doesn't recognize, preserved verbatim for
    /// forward-compat (docs/17 §17.4). Populated + re-emitted by [`crate::format`];
    /// empty for a canonical current-schema file.
    #[serde(skip)]
    pub extra: BTreeMap<String, serde_yaml::Value>,
}

impl Ticket {
    /// A new ticket with the required fields set and everything else defaulted
    /// (including `schema = SCHEMA_VERSION`). Callers fill optional fields after.
    pub fn new(
        id: Ulid,
        slug: impl Into<String>,
        title: impl Into<String>,
        category: impl Into<String>,
        created_at: impl Into<Timestamp>,
        updated_at: impl Into<Timestamp>,
    ) -> Self {
        Self {
            id,
            slug: slug.into(),
            title: title.into(),
            category: category.into(),
            created_at: created_at.into(),
            updated_at: updated_at.into(),
            schema: crate::SCHEMA_VERSION,
            ..Self::default()
        }
    }

    /// Whether any independently tracked request or legacy sequential exchange is open.
    ///
    /// The ticket details marker decides only while no note takes part in a feedback
    /// exchange (HS2-NVD36W): once a typed request, legacy request, or reply exists, the
    /// notes alone decide, so answering a typed request also settles a details pointer.
    pub fn feedback_needed(&self) -> bool {
        let tracked_open = self.notes.iter().any(|request| {
            request.kind == NoteKind::FeedbackNeeded
                && request.feedback_request
                && !self
                    .notes
                    .iter()
                    .any(|reply| reply.response_to == Some(request.id))
        });
        if tracked_open {
            return true;
        }
        self.notes
            .iter()
            .filter(|note| {
                matches!(note.kind, NoteKind::Regular | NoteKind::FeedbackNeeded)
                    && !note.is_ai_thumbs_feedback()
                    && !note.feedback_request
                    && note.response_to.is_none()
            })
            .max_by(|a, b| {
                a.created_at
                    .chronological_cmp(&b.created_at)
                    .unwrap_or_else(|| a.created_at.as_str().cmp(b.created_at.as_str()))
                    .then(a.id.cmp(&b.id))
            })
            .map_or_else(
                || {
                    !self
                        .notes
                        .iter()
                        .any(Note::participates_in_feedback_exchange)
                        && Note::details_request_feedback(&self.details)
                },
                |note| {
                    Note::is_feedback_needed_request(note)
                        && !self
                            .notes
                            .iter()
                            .any(|reply| reply.response_to == Some(note.id))
                },
            )
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_f4997b_attachment_purpose_uses_serde_spellings() {
        for (purpose, spelling) in [
            (AttachmentPurpose::ProblemEvidence, "problem_evidence"),
            (
                AttachmentPurpose::CorrectnessEvidence,
                "correctness_evidence",
            ),
            (AttachmentPurpose::Reference, "reference"),
            (AttachmentPurpose::Other, "other"),
        ] {
            assert_eq!(spelling.parse::<AttachmentPurpose>().unwrap(), purpose);
            assert_eq!(serde_json::to_value(purpose).unwrap(), spelling);
        }
        for invalid in [
            "",
            "Reference",
            " reference",
            "problem-evidence",
            "unrecognized",
        ] {
            assert!(invalid.parse::<AttachmentPurpose>().is_err(), "{invalid:?}");
        }
    }

    fn note(id: &str, kind: NoteKind, created_at: &str) -> Note {
        Note {
            id: Ulid::from_string(id).unwrap(),
            kind,
            created_at: Timestamp::new(created_at),
            edited_at: Timestamp::new(created_at),
            summary: None,
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: String::new(),
        }
    }

    #[test]
    fn hs2_cv5nmc_explicit_regular_suppresses_only_legacy_inference() {
        let mut n = note(
            "01ARZ3NDEKTSV4RRFFQ69G5FAV",
            NoteKind::Regular,
            "2026-10-26T00:00:00Z",
        );
        n.text = "FEEDBACK NEEDED: which one?".into();
        assert!(n.is_feedback_needed_request());
        n.kind_explicit = true;
        assert!(!n.is_feedback_needed_request());
        n.kind = NoteKind::FeedbackNeeded;
        assert!(n.is_feedback_needed_request());
    }

    #[test]
    fn confidence_accepts_only_integers_from_0_to_100() {
        assert_eq!(Confidence::new(0).unwrap().get(), 0);
        assert_eq!(Confidence::new(100).unwrap().get(), 100);
        assert!(Confidence::new(101).is_err());
        assert!(Confidence::new(u64::MAX).is_err());
        assert_eq!("82".parse::<Confidence>().unwrap().get(), 82);
        assert_eq!(" 7 ".parse::<Confidence>().unwrap().get(), 7);
        for bad in [
            "",
            "-1",
            "+5",
            "82.5",
            "1e2",
            "abc",
            "101",
            "999999999999999999999",
        ] {
            let error = bad.parse::<Confidence>().unwrap_err();
            assert!(
                error.to_string().contains("integer from 0 to 100"),
                "{bad}: {error}"
            );
        }
        assert_eq!(Confidence::new(82).unwrap().to_string(), "82");
        assert_eq!(
            serde_json::to_string(&Confidence::new(82).unwrap()).unwrap(),
            "82"
        );
    }

    #[test]
    fn latest_regular_or_feedback_note_controls_feedback_needed() {
        let mut ticket = Ticket::default();
        ticket.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA1",
            NoteKind::FeedbackNeeded,
            "2026-08-20T00:00:00Z",
        ));
        assert!(ticket.feedback_needed());

        ticket.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA2",
            NoteKind::Activity,
            "2026-08-20T00:01:00Z",
        ));
        assert!(ticket.feedback_needed());

        ticket.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA3",
            NoteKind::Regular,
            "2026-08-20T00:02:00Z",
        ));
        assert!(!ticket.feedback_needed());

        ticket.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA4",
            NoteKind::FeedbackNeeded,
            "2026-08-20T00:03:00Z",
        ));
        assert!(ticket.feedback_needed());
    }

    #[test]
    fn tracked_requests_close_only_by_their_own_linked_response() {
        let mut ticket = Ticket::default();
        let mut oldest = note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA1",
            NoteKind::FeedbackNeeded,
            "2026-08-20T00:00:00Z",
        );
        oldest.feedback_request = true;
        let mut newest = note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA2",
            NoteKind::FeedbackNeeded,
            "2026-08-20T00:01:00Z",
        );
        newest.feedback_request = true;
        ticket.notes.extend([oldest.clone(), newest.clone()]);
        ticket.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA3",
            NoteKind::Regular,
            "2026-08-20T00:02:00Z",
        ));
        assert!(
            ticket.feedback_needed(),
            "unrelated regular note cannot answer either request"
        );

        for (first, second) in [(newest.id, oldest.id), (oldest.id, newest.id)] {
            let mut sequence = ticket.clone();
            let mut answer = note(
                "01ARZ3NDEKTSV4RRFFQ69G5FA4",
                NoteKind::Regular,
                "2026-08-20T00:03:00Z",
            );
            answer.response_to = Some(first);
            sequence.notes.push(answer.clone());
            assert!(
                sequence.feedback_needed(),
                "one of two requests remains open"
            );
            sequence.notes.push(answer.clone());
            assert!(
                sequence.feedback_needed(),
                "repeat reply does not answer another request"
            );
            answer.id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FA5").unwrap();
            answer.response_to = Some(second);
            sequence.notes.push(answer);
            assert!(!sequence.feedback_needed());
            sequence.notes.pop();
            assert!(
                sequence.feedback_needed(),
                "deleting the last linked response reopens its request"
            );
        }
    }

    /// HS2-NVD36W: an unquoted details marker, one typed request, and its linked reply.
    #[test]
    fn hs2_nvd36w_answered_typed_request_settles_a_details_marker() {
        let mut ticket = Ticket {
            details: "FEEDBACK NEEDED is on this ticket.".into(),
            ..Ticket::default()
        };
        ticket.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA0",
            NoteKind::Activity,
            "2026-08-20T00:00:00Z",
        ));
        assert!(ticket.feedback_needed(), "details only: the marker decides");

        let mut request = note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA1",
            NoteKind::FeedbackNeeded,
            "2026-08-20T00:01:00Z",
        );
        request.feedback_request = true;
        request.kind_explicit = true;
        ticket.notes.push(request.clone());
        assert!(ticket.feedback_needed(), "typed request open");

        let mut reply = note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA2",
            NoteKind::Regular,
            "2026-08-20T00:02:00Z",
        );
        reply.response_to = Some(request.id);
        reply.text = "Option A".into();
        ticket.notes.push(reply);
        assert!(
            !ticket.feedback_needed(),
            "an answered typed request settles the details pointer"
        );

        let mut second = request.clone();
        second.id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FA3").unwrap();
        second.created_at = Timestamp::new("2026-08-20T00:03:00Z");
        ticket.notes.push(second.clone());
        assert!(ticket.feedback_needed(), "a second typed request opens");

        let mut dismissal = note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA4",
            NoteKind::Regular,
            "2026-08-20T00:04:00Z",
        );
        dismissal.response_to = Some(second.id);
        dismissal.kind_explicit = true;
        dismissal.text = "No response needed".into();
        ticket.notes.push(dismissal);
        assert!(!ticket.feedback_needed(), "dismissed second request");

        ticket.notes.pop();
        ticket.notes.pop();
        ticket.notes.pop();
        assert!(ticket.feedback_needed(), "deleting the reply reopens");
        ticket.notes.pop();
        assert!(
            ticket.feedback_needed(),
            "deleting the request returns control to the details marker"
        );
    }

    /// HS2-NVD36W: a details marker yields to any note exchange, typed or legacy; AI
    /// thumbs ratings and activity notes are not an exchange.
    #[test]
    fn hs2_nvd36w_details_marker_yields_only_to_exchange_notes() {
        let mut ticket = Ticket {
            details: "FEEDBACK NEEDED: pick one".into(),
            ..Ticket::default()
        };
        let mut rating = note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA1",
            NoteKind::Regular,
            "2026-08-20T00:00:00Z",
        );
        rating.feedback_for = Some(Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FA9").unwrap());
        ticket.notes.push(rating);
        assert!(
            ticket.feedback_needed(),
            "a thumbs rating is not an exchange"
        );

        let mut legacy = ticket.clone();
        legacy.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA2",
            NoteKind::FeedbackNeeded,
            "2026-08-20T00:01:00Z",
        ));
        assert!(legacy.feedback_needed(), "legacy request open");
        legacy.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA3",
            NoteKind::Regular,
            "2026-08-20T00:02:00Z",
        ));
        assert!(!legacy.feedback_needed(), "sequential reply answers it");

        // A lone reply whose request was deleted still counts as an exchange.
        let mut orphan = note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA4",
            NoteKind::Regular,
            "2026-08-20T00:03:00Z",
        );
        orphan.response_to = Some(Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FA8").unwrap());
        ticket.notes.push(orphan);
        assert!(!ticket.feedback_needed());

        // A quoted details marker never opens one.
        let quoted = Ticket {
            details: "> FEEDBACK NEEDED".into(),
            ..Ticket::default()
        };
        assert!(!quoted.feedback_needed());
    }

    #[test]
    fn hs2_c1cfsh_explicit_regular_marker_is_flagged_only_when_suppressed() {
        let suppressed = Note::explicit_kind_suppresses_feedback_marker;
        let prompt = "FEEDBACK NEEDED: choose\n\nCHOICE: A | B";
        assert!(suppressed(NoteKind::Regular, true, false, prompt));
        assert!(
            !suppressed(NoteKind::Regular, false, false, prompt),
            "omitted kind infers"
        );
        assert!(!suppressed(NoteKind::FeedbackNeeded, true, false, prompt));
        assert!(!suppressed(NoteKind::Activity, true, false, prompt));
        assert!(
            !suppressed(NoteKind::Regular, true, true, prompt),
            "a reply is regular"
        );
        assert!(!suppressed(
            NoteKind::Regular,
            true,
            false,
            "> FEEDBACK NEEDED: quoted"
        ));
        assert!(!suppressed(
            NoteKind::Regular,
            true,
            false,
            "feedback needed in prose"
        ));
        // HS2-RG6Z9H: a mid-line mention would not open a request without the explicit
        // kind either, so the kind suppresses nothing and the warning stays quiet.
        assert!(!suppressed(
            NoteKind::Regular,
            true,
            false,
            "The FEEDBACK NEEDED marker is now line-start only."
        ));
        assert!(suppressed(
            NoteKind::Regular,
            true,
            false,
            "IMMEDIATE FEEDBACK NEEDED: urgent"
        ));
    }

    #[test]
    fn ai_thumbs_ratings_do_not_answer_a_feedback_request() {
        let mut ticket = Ticket::default();
        let ask = note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA1",
            NoteKind::FeedbackNeeded,
            "2026-08-20T00:00:00Z",
        );
        let mut rating = note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA2",
            NoteKind::Regular,
            "2026-08-20T00:01:00Z",
        );
        rating.text = "AI feedback for note:01ARZ3NDEKTSV4RRFFQ69G5FA3: Helpful — keep suggestions like this.".into();
        ticket.notes.extend([ask, rating.clone()]);
        assert!(ticket.feedback_needed());
        rating.text = "Edited rating".into();
        rating.feedback_for = Some(Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FA3").unwrap());
        ticket.notes[1] = rating;
        assert!(ticket.feedback_needed());
        ticket.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA4",
            NoteKind::Regular,
            "2026-08-20T00:02:00Z",
        ));
        assert!(!ticket.feedback_needed());
    }

    #[test]
    fn ai_feedback_legacy_read_and_structured_withdrawal() {
        let mut rating = note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA2",
            NoteKind::Regular,
            "2026-08-20T00:01:00Z",
        );
        rating.text = "AI feedback for activity:run-1: Not helpful — stop suggestions like this.\n\nToo broad".into();
        assert_eq!(
            rating.ai_feedback_value().unwrap(),
            AiFeedback {
                target: "activity:run-1".into(),
                rating: Some(AiFeedbackRating::NotHelpful),
                explanation: Some("Too broad".into()),
            }
        );
        rating.ai_feedback = Some(AiFeedback {
            target: "activity:run-1".into(),
            rating: None,
            explanation: None,
        });
        assert_eq!(rating.ai_feedback_value().unwrap().rating, None);
    }

    #[test]
    fn legacy_feedback_prefix_participates_in_the_feedback_exchange() {
        let mut ticket = Ticket::default();
        let mut legacy = note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA1",
            NoteKind::Regular,
            "2026-08-20T00:00:00Z",
        );
        legacy.text = "  FEEDBACK NEEDED: which behavior should we use?".into();
        ticket.notes.push(legacy);
        assert!(ticket.feedback_needed());

        ticket.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA2",
            NoteKind::Activity,
            "2026-08-20T00:01:00Z",
        ));
        assert!(ticket.feedback_needed());

        ticket.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA3",
            NoteKind::Regular,
            "2026-08-20T00:02:00Z",
        ));
        assert!(!ticket.feedback_needed());
    }

    #[test]
    fn hs1_feedback_marker_keeps_hs1s_flexible_rule_for_import() {
        for text in [
            "FEEDBACK NEEDED: choose one",
            "Context first. FEEDBACK NEEDED: choose one",
            "FEEDBACK NEEDED choose one",
            "IMMEDIATE FEEDBACK NEEDED: choose one",
        ] {
            assert!(Note::hs1_text_requests_feedback(text), "{text:?}");
        }
        assert!(!Note::hs1_text_requests_feedback(
            "I think feedback needed from the user before continuing."
        ));
        assert!(!Note::hs1_text_requests_feedback(
            "> FEEDBACK NEEDED: quoted"
        ));
    }

    #[test]
    fn hs2_rg6z9h_notes_open_feedback_only_with_a_line_start_marker() {
        // Notes share the details case table; only HS1's urgent prefix differs.
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("details_feedback_marker_cases.json")).unwrap();
        let also: Vec<&str> = cases["notes_also_open"]
            .as_array()
            .unwrap()
            .iter()
            .map(|text| text.as_str().unwrap())
            .collect();
        assert!(!also.is_empty());
        for text in cases["opens"].as_array().unwrap() {
            let text = text.as_str().unwrap();
            assert!(Note::text_requests_feedback(text), "{text:?}");
        }
        for text in cases["never"].as_array().unwrap() {
            let text = text.as_str().unwrap();
            assert_eq!(
                Note::text_requests_feedback(text),
                also.contains(&text),
                "{text:?}"
            );
        }
        for text in &also {
            assert!(!Note::details_request_feedback(text), "{text:?}");
        }
    }

    #[test]
    fn hs2_rg6z9h_note_kind_transitions() {
        let mut n = note(
            "01ARZ3NDEKTSV4RRFFQ69G5FB1",
            NoteKind::Regular,
            "2026-11-06T00:00:00Z",
        );
        // Mid-line mention with an omitted kind: regular on append and on read.
        n.text = "Root cause: the FEEDBACK NEEDED rule matched mid-line.".into();
        assert_eq!(
            Note::infer_kind(NoteKind::Regular, false, &n.text),
            NoteKind::Regular
        );
        assert!(!n.is_feedback_needed_request());
        // Line-start marker with an omitted kind: a request.
        n.text = "Context.\n\nFEEDBACK NEEDED: which layout?".into();
        assert_eq!(
            Note::infer_kind(NoteKind::Regular, false, &n.text),
            NoteKind::FeedbackNeeded
        );
        assert!(n.is_feedback_needed_request());
        // A quoted line never opens one.
        n.text = "> FEEDBACK NEEDED: which layout?\n\nWide.".into();
        assert!(!n.is_feedback_needed_request());
        // An explicit kind wins over the marker in both directions.
        n.text = "FEEDBACK NEEDED: which layout?".into();
        n.kind_explicit = true;
        assert!(!n.is_feedback_needed_request());
        assert_eq!(
            Note::infer_kind(NoteKind::Regular, true, &n.text),
            NoteKind::Regular
        );
        n.kind = NoteKind::FeedbackNeeded;
        n.text = "Only a mid-line FEEDBACK NEEDED mention.".into();
        assert!(n.is_feedback_needed_request());
        // A stored request kind is never re-inferred on read, even when written before
        // this rule by the HS1 rule from a mid-line mention (the kind is not explicit).
        n.kind_explicit = false;
        assert!(n.is_feedback_needed_request());
        assert_eq!(
            Note::infer_kind(NoteKind::FeedbackNeeded, false, "no marker at all"),
            NoteKind::FeedbackNeeded
        );
    }

    #[test]
    fn hs2_4zc8vt_ai_choice_or_heading_marker_in_a_regular_note_is_flagged() {
        let flagged = |kind, explicit, responds, ai, text: &str| {
            Note::unflagged_feedback_prompt(kind, explicit, responds, ai, text)
        };
        // The HS2-MSQQVP shape, synthetic: the marker sits in a heading, not at line start,
        // so inference keeps it regular (HS2-RG6Z9H) and the prompt is surfaced instead.
        let heading = "## Plan (region plan) \u{2014} FEEDBACK NEEDED before building\n\n\
                       CHOICE: Which layout?\n- Wide\n- Narrow";
        assert_eq!(
            Note::infer_kind(NoteKind::Regular, false, heading),
            NoteKind::Regular
        );
        assert!(flagged(NoteKind::Regular, false, false, true, heading));
        let heading_only = "## Plan \u{2014} FEEDBACK NEEDED before building\n\nDetails.";
        assert!(flagged(NoteKind::Regular, false, false, true, heading_only));
        // The HS2-VPWB60 shape: an inline CHOICE group in an explicitly regular note.
        let inline = "Design v1 is attached.\n\nCHOICE 1: Which header?\n- Tall\n- Short\n\n\
                      CHOICE 2: Which accent?\n- Blue\n- Green";
        assert!(flagged(NoteKind::Regular, true, false, true, inline));
        assert!(flagged(NoteKind::Regular, false, false, true, inline));
        // Emphasised and colon labels count; a prose mention does not.
        assert!(flagged(
            NoteKind::Regular,
            false,
            false,
            true,
            "Plan. **FEEDBACK NEEDED** on A."
        ));
        assert!(flagged(
            NoteKind::Regular,
            false,
            false,
            true,
            "Before building, FEEDBACK NEEDED: A or B?"
        ));
        for silent in [
            "Root cause: the FEEDBACK NEEDED rule matched mid-line.",
            "Mentions `## FEEDBACK NEEDED` in inline code.",
            "> ## Old \u{2014} FEEDBACK NEEDED\n> CHOICE: A?\n> - A\n> - B\n\nWent with A.",
            "```\n## FEEDBACK NEEDED\nCHOICE: A?\n- A\n- B\n```",
            "Options considered:\n- A\n- B\n\nGoing with A.",
        ] {
            assert!(
                !flagged(NoteKind::Regular, false, false, true, silent),
                "{silent:?}"
            );
        }
        // Human or unattributed notes, linked replies, typed requests and line-start markers
        // (inferred, or already warned about by HS2-C1CFSH) are never flagged.
        assert!(!flagged(NoteKind::Regular, true, false, false, inline));
        assert!(!flagged(NoteKind::Regular, false, true, true, inline));
        assert!(!flagged(
            NoteKind::FeedbackNeeded,
            true,
            false,
            true,
            inline
        ));
        let line_start = "FEEDBACK NEEDED: which layout?\n\nCHOICE: A?\n- A\n- B";
        assert!(!flagged(NoteKind::Regular, false, false, true, line_start));
        assert!(!flagged(NoteKind::Regular, true, false, true, line_start));
        assert!(Note::explicit_kind_suppresses_feedback_marker(
            NoteKind::Regular,
            true,
            false,
            line_start
        ));
    }

    #[test]
    fn hs2_4zc8vt_feedback_text_citing_a_note_id_is_detected() {
        assert!(Note::text_cites_internal_id(
            "Answer the two choices from note 01M94BB8BA8WXZAC5235DYZTAV."
        ));
        assert!(Note::text_cites_internal_id(
            "(see 01ARZ3NDEKTSV4RRFFQ69G5FA9)"
        ));
        for text in [
            "CHOICE 1: Which header?\n- Tall\n- Short",
            "See HS2-4ZC8VT and HS2-VPWB60.",
            "ABCDEFGHJKMNPQRSTVWXYZABCD has no digit.",
            "01m94bb8ba8wxzac5235dyztav is lowercase.",
            "81M94BB8BA8WXZAC5235DYZTAV overflows a ULID.",
            "01M94BB8BA8WXZAC5235DYZTAVX is 27 characters.",
        ] {
            assert!(!Note::text_cites_internal_id(text), "{text:?}");
        }
    }

    #[test]
    fn hs2_ff9zms_details_open_feedback_only_with_a_line_start_marker() {
        // One case table for the core and the web client mirror, so they cannot drift.
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("details_feedback_marker_cases.json")).unwrap();
        for text in cases["opens"].as_array().unwrap() {
            let text = text.as_str().unwrap();
            assert!(Note::details_request_feedback(text), "{text:?}");
        }
        for text in cases["never"].as_array().unwrap() {
            let text = text.as_str().unwrap();
            assert!(!Note::details_request_feedback(text), "{text:?}");
        }
        // Notes follow the same line-start rule since HS2-RG6Z9H.
        assert!(!Note::text_requests_feedback(
            "Shows the FEEDBACK NEEDED state when a note asks."
        ));
    }

    #[test]
    fn hs2_ff9zms_new_ticket_details_prose_does_not_need_feedback() {
        let mut ticket = Ticket::new(
            Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FA9").unwrap(),
            "HS2-FF9ZMS",
            "Synthetic",
            "bug",
            "2026-11-06T00:00:00Z",
            "2026-11-06T00:00:00Z",
        );
        ticket.details =
            "Describes the derived FEEDBACK NEEDED state and needs-review flag.".into();
        assert!(!ticket.feedback_needed(), "prose mention on a new ticket");
        ticket.details = "FEEDBACK NEEDED: which layout?".into();
        assert!(
            ticket.feedback_needed(),
            "a line-start marker is still a request"
        );
        // Rewording back to prose clears it again, with no stored flag to reset.
        ticket.details = "No decision is pending; FEEDBACK NEEDED was answered.".into();
        assert!(!ticket.feedback_needed());
    }

    #[test]
    fn quoted_feedback_marker_does_not_open_a_new_request() {
        // A reply that quotes the original request back (the client's inline-reply
        // composer prefixes each quoted line with `> `) must not read as a new request
        // (HS2-HG7FZ0), while an unquoted marker the author adds still opens one.
        assert!(!Note::text_requests_feedback(
            "> Context. FEEDBACK NEEDED: choose one\n\nLet's go with option A."
        ));
        assert!(!Note::text_requests_feedback(
            ">> deeply quoted FEEDBACK NEEDED: choose one\n\nThanks, A works."
        ));
        assert!(Note::text_requests_feedback(
            "> quoting an old FEEDBACK NEEDED\n\nFEEDBACK NEEDED: which server?"
        ));
        let quoting_reply = Note {
            kind: NoteKind::Regular,
            text: "> FEEDBACK NEEDED: dev or packaged?\n\nThe dev server.".into(),
            ..note(
                "01ARZ3NDEKTSV4RRFFQ69G5FA3",
                NoteKind::Regular,
                "2026-08-20T00:00:00Z",
            )
        };
        assert!(!quoting_reply.is_feedback_needed_request());
    }

    #[test]
    fn quoting_reply_to_a_feedback_request_clears_feedback_needed() {
        // Regression for HS2-HG7FZ0: request -> user answers by quoting the request text
        // back -> the ticket must leave the feedback-needed state, not re-enter it.
        let mut ticket = Ticket::default();
        ticket.notes.push(Note {
            kind: NoteKind::FeedbackNeeded,
            text: "FEEDBACK NEEDED: dev server or packaged app?".into(),
            ..note(
                "01ARZ3NDEKTSV4RRFFQ69G5FB1",
                NoteKind::FeedbackNeeded,
                "2026-08-20T00:00:00Z",
            )
        });
        assert!(ticket.feedback_needed());
        ticket.notes.push(Note {
            kind: NoteKind::Regular,
            text: "> FEEDBACK NEEDED: dev server or packaged app?\n\nThe dev server.".into(),
            ..note(
                "01ARZ3NDEKTSV4RRFFQ69G5FB2",
                NoteKind::Regular,
                "2026-08-20T00:01:00Z",
            )
        });
        assert!(!ticket.feedback_needed());
    }

    #[test]
    fn marked_description_opens_feedback_until_a_regular_note_answers_it() {
        let mut ticket = Ticket {
            // HS2-FF9ZMS: details open a request only from a line-start marker.
            details: "Context.\n\nFEEDBACK NEEDED: choose a direction\n\nCHOICE:\n- A\n- B".into(),
            ..Ticket::default()
        };
        assert!(ticket.feedback_needed());
        ticket.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA1",
            NoteKind::Activity,
            "2026-08-20T00:00:00Z",
        ));
        assert!(ticket.feedback_needed());
        ticket.notes.push(note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA2",
            NoteKind::Regular,
            "2026-08-20T00:01:00Z",
        ));
        assert!(!ticket.feedback_needed());
    }

    #[test]
    fn media_annotation_validation_covers_batch_and_range_boundaries() {
        let annotation = MediaAnnotation {
            id: "one".into(),
            x: 9_999,
            y: 0,
            width: 1,
            height: 10_000,
            start_ms: Some(5),
            end_ms: Some(5),
            text: String::new(),
            shape: None,
            intents: Vec::new(),
        };
        assert!(validate_media_annotations(&[]).is_ok());
        assert!(validate_media_annotations(std::slice::from_ref(&annotation)).is_ok());
        let mut second = annotation.clone();
        second.id = "two".into();
        assert!(validate_media_annotations(&[annotation.clone(), second]).is_ok());
        assert!(validate_media_annotations(&[annotation.clone(), annotation.clone()]).is_err());
        for invalid in [
            MediaAnnotation {
                width: 0,
                ..annotation.clone()
            },
            MediaAnnotation {
                height: 0,
                ..annotation.clone()
            },
            MediaAnnotation {
                width: 2,
                ..annotation.clone()
            },
            MediaAnnotation {
                x: u32::MAX,
                ..annotation.clone()
            },
            MediaAnnotation {
                start_ms: None,
                ..annotation.clone()
            },
            MediaAnnotation {
                end_ms: None,
                ..annotation.clone()
            },
            MediaAnnotation {
                start_ms: Some(6),
                ..annotation
            },
        ] {
            assert!(validate_media_annotations(&[invalid]).is_err());
        }
    }

    #[test]
    fn media_annotation_shapes_validate_points_and_exact_bounding_boxes() {
        let point = |x, y| AnnotationPoint { x, y };
        let base = MediaAnnotation {
            id: "shape".into(),
            x: 1_000,
            y: 2_000,
            width: 5_000,
            height: 1,
            start_ms: None,
            end_ms: None,
            text: String::new(),
            shape: None,
            intents: Vec::new(),
        };
        let valid = [
            MediaAnnotation {
                shape: Some(AnnotationShape::Rect),
                ..base.clone()
            },
            MediaAnnotation {
                shape: Some(AnnotationShape::Strike),
                ..base.clone()
            },
            MediaAnnotation {
                shape: Some(AnnotationShape::Freehand {
                    points: vec![
                        point(1_000, 2_000),
                        point(6_000, 2_000),
                        point(3_000, 2_000),
                    ],
                    closed: true,
                }),
                ..base.clone()
            },
            MediaAnnotation {
                shape: Some(AnnotationShape::Arrow {
                    points: vec![point(1_000, 2_000), point(6_000, 2_000)],
                    start_head: AnnotationArrowHead::None,
                    end_head: AnnotationArrowHead::Closed,
                }),
                ..base.clone()
            },
            MediaAnnotation {
                x: 9_999,
                y: 9_999,
                width: 1,
                height: 1,
                shape: Some(AnnotationShape::Insertion {
                    point: point(10_000, 10_000),
                }),
                ..base.clone()
            },
        ];
        for annotation in valid {
            assert!(
                validate_media_annotations(std::slice::from_ref(&annotation)).is_ok(),
                "{annotation:?}"
            );
        }
        let invalid = [
            MediaAnnotation {
                shape: Some(AnnotationShape::Freehand {
                    points: vec![point(1_000, 2_000), point(6_000, 2_000)],
                    closed: false,
                }),
                ..base.clone()
            },
            MediaAnnotation {
                shape: Some(AnnotationShape::Arrow {
                    points: vec![point(1_000, 2_000)],
                    start_head: AnnotationArrowHead::None,
                    end_head: AnnotationArrowHead::Closed,
                }),
                ..base.clone()
            },
            MediaAnnotation {
                shape: Some(AnnotationShape::Arrow {
                    points: vec![point(1_000, 2_000), point(10_001, 2_000)],
                    start_head: AnnotationArrowHead::None,
                    end_head: AnnotationArrowHead::Closed,
                }),
                ..base.clone()
            },
            MediaAnnotation {
                width: 4_999,
                shape: Some(AnnotationShape::Arrow {
                    points: vec![point(1_000, 2_000), point(6_000, 2_000)],
                    start_head: AnnotationArrowHead::None,
                    end_head: AnnotationArrowHead::Closed,
                }),
                ..base.clone()
            },
            MediaAnnotation {
                x: 10_000,
                width: 0,
                shape: Some(AnnotationShape::Insertion {
                    point: point(10_000, 2_000),
                }),
                ..base.clone()
            },
        ];
        for annotation in invalid {
            assert!(
                validate_media_annotations(std::slice::from_ref(&annotation)).is_err(),
                "{annotation:?}"
            );
        }
    }

    #[test]
    fn annotation_intents_default_by_shape_preserve_unknown_values_and_choose_color() {
        let base = MediaAnnotation {
            id: "intent".into(),
            x: 100,
            y: 200,
            width: 300,
            height: 400,
            start_ms: None,
            end_ms: None,
            text: String::new(),
            shape: None,
            intents: Vec::new(),
        };
        assert_eq!(base.default_intent(), "comment");
        assert_eq!(base.primary_intent(), "comment");
        assert_eq!(base.primary_intent_color(), Some("blue"));
        for (shape, expected) in [
            (AnnotationShape::Strike, "remove"),
            (
                AnnotationShape::Arrow {
                    points: Vec::new(),
                    start_head: AnnotationArrowHead::None,
                    end_head: AnnotationArrowHead::Closed,
                },
                "move",
            ),
            (
                AnnotationShape::Arrow {
                    points: Vec::new(),
                    start_head: AnnotationArrowHead::Open,
                    end_head: AnnotationArrowHead::None,
                },
                "move",
            ),
            (
                AnnotationShape::Arrow {
                    points: Vec::new(),
                    start_head: AnnotationArrowHead::Flat,
                    end_head: AnnotationArrowHead::Closed,
                },
                "comment",
            ),
            (
                AnnotationShape::Arrow {
                    points: Vec::new(),
                    start_head: AnnotationArrowHead::None,
                    end_head: AnnotationArrowHead::OpenCircle,
                },
                "comment",
            ),
            (
                AnnotationShape::Insertion {
                    point: AnnotationPoint { x: 100, y: 200 },
                },
                "insert",
            ),
            (
                AnnotationShape::Freehand {
                    points: Vec::new(),
                    closed: true,
                },
                "comment",
            ),
        ] {
            let annotation = MediaAnnotation {
                shape: Some(shape),
                ..base.clone()
            };
            assert_eq!(annotation.default_intent(), expected);
            assert_eq!(annotation.primary_intent(), expected);
        }
        let colors = [
            ("comment", "blue"),
            ("bug", "red"),
            ("change", "orange"),
            ("insert", "green"),
            ("remove", "purple"),
            ("move", "teal"),
            ("question", "yellow"),
        ];
        for (intent, color) in colors {
            let annotation = MediaAnnotation {
                intents: vec!["comment".into(), intent.into()],
                ..base.clone()
            };
            assert_eq!(annotation.primary_intent_color(), Some(color));
        }
        let unknown = MediaAnnotation {
            intents: vec!["comment".into(), "future_focus".into()],
            ..base.clone()
        };
        assert_eq!(unknown.primary_intent(), "future_focus");
        assert_eq!(unknown.primary_intent_color(), None);
        let encoded = serde_json::to_string(&unknown).unwrap();
        assert_eq!(
            serde_json::from_str::<MediaAnnotation>(&encoded).unwrap(),
            unknown
        );
        assert!(validate_media_annotations(&[unknown]).is_ok());
        for intents in [
            vec!["".into()],
            vec![" ".into()],
            vec!["bug".into(), "bug".into()],
        ] {
            let invalid = MediaAnnotation {
                intents,
                ..base.clone()
            };
            assert!(validate_media_annotations(&[invalid]).is_err());
        }
    }

    #[test]
    fn hs2_sy15vs_safe_attachment_component_accepts_only_one_normal_component() {
        for ok in [
            "proof.png",
            "trace log.txt",
            "proof (2).png",
            ".hidden",
            "a..b",
            "...",
            "\u{e9}t\u{e9}.png",
        ] {
            assert_eq!(safe_attachment_component(ok), Ok(ok), "{ok:?}");
        }
        let long = "a".repeat(MAX_ATTACHMENT_FILENAME_BYTES + 1);
        for bad in [
            "",
            ".",
            "..",
            "../escape.txt",
            "../../../../etc/hosts",
            "sub/file.txt",
            "/etc/hosts",
            "/",
            "dir\\file.txt",
            "..\\escape.txt",
            "C:\\Windows\\win.ini",
            "nul\0byte",
            long.as_str(),
        ] {
            assert!(safe_attachment_component(bad).is_err(), "{bad:?}");
        }
        let max = "a".repeat(MAX_ATTACHMENT_FILENAME_BYTES);
        assert!(safe_attachment_component(&max).is_ok());
    }
}
