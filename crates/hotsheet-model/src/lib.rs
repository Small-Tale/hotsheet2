//! Hot Sheet 2 domain model + ticket file-format logic.
//!
//! This crate is **pure**: types, ID/slug logic, and (later) the Markdown+YAML
//! parse/serialize + the semantic merge. It performs **no I/O** and has no
//! Hot-Sheet-specific dependencies, so it links cheaply into every surface and into
//! the migrator's conformance test.
//!
//! The canonical field schema this crate implements is
//! `docs/17-ticket-file-format.md`.

pub mod enums;
pub mod feedback_choices;
pub mod format;
pub mod group;
pub mod ids;
pub mod milestone_link;
pub mod note_doctor;
pub mod orchestration_link;
pub mod ticket;
pub mod ticket_ref;
pub mod timestamp;

pub use enums::{CloseReason, NoteKind, Priority, ReviewKind, StartedPhase, Status};
pub use format::{
    ParseError, parse_file, parse_file_allowing_unsafe_attachment_names, to_file_string,
};
pub use group::{
    GROUP_ID_LEN, GROUP_NAME_MAX_CHARS, GroupNameError, GroupValue, group_filter_keys, group_key,
    group_key_of_input, group_placeholder_name, group_value_key, is_group_id, new_group_id,
    normalize_group_name, normalize_group_name_lossy,
};
pub use ids::{Ulid, derive_slug};
pub use milestone_link::{
    MilestoneLinkError, is_milestone_id, parse_due_on, validate_due_on, validate_milestone_id,
};
pub use orchestration_link::{OrchestrationLink, OrchestrationRelation};
pub use ticket::{
    AiFeedback, AiFeedbackRating, AnnotationArrowHead, AnnotationPoint, AnnotationShape,
    Attachment, AttachmentActor, AttachmentActorRole, AttachmentMetadata, AttachmentPurpose,
    ClaimEvent, ClaimEventKind, ClaimEventReason, Confidence, ConfidenceError, ExternalLink,
    INVALID_MEDIA_ANNOTATIONS, ImageCrop, MAX_ATTACHMENT_FILENAME_BYTES, MediaAnnotation, Note,
    NoteActor, OnBehalfOf, ReviewRequest, Ticket, safe_attachment_component,
    validate_media_annotations,
};
pub use ticket_ref::ProjectTicketRef;
pub use timestamp::Timestamp;

/// Frontmatter format version represented by the guarded `schema:` marker.
pub const SCHEMA_VERSION: u32 = 2;
/// Ticket guard required whenever an attachment contains shape geometry.
pub const SHAPE_SCHEMA_VERSION: u32 = 3;
/// Ticket guard required once an attachment contains explicit annotation intents.
pub const INTENT_SCHEMA_VERSION: u32 = 4;
/// Attachment crop metadata requires a stale-writer guard.
pub const CROP_SCHEMA_VERSION: u32 = 5;
/// Nonstandard arrow end styles require a stale-writer guard.
pub const ARROW_HEAD_SCHEMA_VERSION: u32 = 6;
