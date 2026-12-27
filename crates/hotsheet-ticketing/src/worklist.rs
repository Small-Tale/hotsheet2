//! The **derived `worklist.md`** (`docs/03` §3.6, docs/05 §5.9, HS2-90). HS1 generates a
//! Markdown worklist that any AI tool can read *without* the API; HS2 keeps that as a
//! **derived output** — regenerated (debounced) from the tickets on change, never a second
//! source of truth. It lives at `<checkout>/.hotsheet2/worklist.md` and is **gitignored**.
//! A checkout may aggregate several stores; the stores sync normally while this local
//! projection is rebuilt from them.
//!
//! [`render`] is pure (tickets → Markdown) so it is unit-tested directly;
//! [`regenerate_checkout`] is the effectful writer used by clients and watchers.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use hotsheet_model::{Priority, Status, Ticket};

use crate::auto_context::{self, AutoContextEntry};
use crate::checkouts::Checkout;
use crate::git_discovery::{DiscoveryCache, Reuse, Watch};
use crate::ops::priority_rank;
use crate::provider_kind::ProviderIdentity;
use crate::settings::Settings;
use crate::store::{FsStore, StoreError};

/// The local derived file, relative to a code checkout.
pub const CHECKOUT_WORKLIST: &str = ".hotsheet2/worklist.md";

/// Render active Up Next tickets in worker priority order. The file deliberately omits the
/// rest of the backlog: it is an executable queue, not a second ticket browser.
pub fn render(tickets: &[Ticket]) -> String {
    render_with_auto_context(tickets, &auto_context::defaults())
}

/// Render with an already-resolved effective auto-context list.
pub fn render_with_auto_context(tickets: &[Ticket], entries: &[AutoContextEntry]) -> String {
    let mut up_next: Vec<&Ticket> = tickets
        .iter()
        .filter(|ticket| ticket.up_next && ticket.status.is_active())
        .collect();
    up_next.sort_by(|a, b| {
        priority_rank(a.priority)
            .cmp(&priority_rank(b.priority))
            .then(b.created_at.as_str().cmp(a.created_at.as_str()))
    });

    let mut out = String::new();
    out.push_str("# Hot Sheet — Up Next\n\n");
    out.push_str("_Local projection of the current priority queue. Regenerated automatically; do not edit._\n\n");
    out.push_str("## Workflow\n\n");
    out.push_str(
        "Work these tickets in priority order, where reasonable. Before starting, read \
         the ticket in full and set it to `started`. On git-backed tickets, record each \
         `started_phase` transition as it happens (`initial_testing` before running tests \
         or gates, `integrating` before merging or pushing, `final_testing` while CI runs). \
         Before completion, finish and verify \
         its scope, update required tests/coverage/docs, and scan for incomplete work. \
         Create every follow-up immediately, without asking: unfinished steps, open \
         questions, known gaps, out-of-scope work, and designed-but-unbuilt behavior each \
         get a ticket as soon as identified, never only a comment/TODO/note. Set the \
         current ticket to `completed` with a scannable Markdown note that leads with the \
         outcome and separates the result, verification, and follow-ups with short headings \
         and bullets when the note is substantial. Never leave a dense prose or raw-log \
         dump; keep simple updates brief and omit empty sections. Include every follow-up \
         slug. Then run the repository's required gates, commit the \
         coherent ticket-sized change, and push it before starting another ticket. Use \
         `FEEDBACK NEEDED` only when a user decision or unavailable external state blocks \
         the current ticket; leave it `started` and name the blocker. FEEDBACK NEEDED \
         never replaces follow-ups for independently describable work. Do not set \
         `verified`; that is reserved for human review.\n\n",
    );
    out.push_str("Use `hotsheet-cli show <slug>` and `hotsheet-cli edit <slug> --status started|completed --note \"…\"`, or the equivalent Hot Sheet MCP tools. If neither is available, report that status could not be updated rather than silently skipping it.\n\n");
    out.push_str("## Tickets\n\n");
    if up_next.is_empty() {
        out.push_str("_(nothing queued)_\n\n");
    } else {
        for t in &up_next {
            out.push_str(&entry(t, entries));
        }
    }
    out
}

fn entry(ticket: &Ticket, entries: &[AutoContextEntry]) -> String {
    let mut out = line(ticket);
    for attachment in &ticket.attachments {
        if let Some(crop) = attachment.crop {
            out.push_str(&format!(
                "  > Image crop {}: {} × {} px at ({}, {}) of original; annotations use original coordinates\n",
                escape_inline_markdown(&attachment.filename),
                crop.width,
                crop.height,
                crop.x,
                crop.y,
            ));
        }
        for annotation in &attachment.annotations {
            let intents = if annotation.intents.is_empty() {
                annotation.default_intent().to_string()
            } else {
                annotation.intents.join(", ")
            };
            out.push_str(&format!(
                "  > Media annotation {} #{}: {} · {}\n",
                escape_inline_markdown(&attachment.filename),
                escape_inline_markdown(&annotation.id),
                annotation.shape_type(),
                escape_inline_markdown(&intents),
            ));
        }
    }
    for context in auto_context::resolve(ticket, entries) {
        for line in context.text.lines() {
            out.push_str("  > ");
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// One worklist row: `- [SLUG] Title · priority · status`.
fn line(t: &Ticket) -> String {
    format!(
        "- [{}] {} · {} · {}\n",
        t.slug,
        escape_inline_markdown(&t.title),
        priority_label(t.priority),
        status_label(t.status),
    )
}

/// Render user-authored text as one inert Markdown line. The ticket itself retains
/// the exact title; only this derived Markdown projection is escaped.
fn escape_inline_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\n' | '\r' => out.push(' '),
            '\\' | '`' | '*' | '_' | '{' | '}' | '[' | ']' | '(' | ')' | '#' | '+' | '-' | '.'
            | '!' | '|' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

fn priority_label(p: Priority) -> &'static str {
    match p {
        Priority::Highest => "highest",
        Priority::High => "high",
        Priority::Default => "default",
        Priority::Low => "low",
        Priority::Lowest => "lowest",
    }
}

fn status_label(s: Status) -> &'static str {
    match s {
        Status::NotStarted => "not_started",
        Status::Started => "started",
        Status::Completed => "completed",
        Status::Verified => "verified",
        Status::Backlog => "backlog",
        Status::Archive => "archive",
        Status::Deleted => "deleted",
        Status::Moved => "moved",
    }
}

/// Regenerate a worklist from one store without a code-project identity. This legacy,
/// store-only compatibility API intentionally reads legacy settings beside the store.
/// Project-aware callers should use [`regenerate_for_project`] or [`regenerate_checkout`].
pub fn regenerate_to(store: &FsStore, path: &Path) -> Result<usize, StoreError> {
    regenerate_with_settings(store, path, &Settings::new(store.root()))
}

/// Regenerate an ad-hoc checkout's local worklist from one store while reading settings
/// owned by the explicit code-project root. This avoids guessing when one store is shared
/// by several checkouts that have different project settings.
pub fn regenerate_for_project(
    store: &FsStore,
    project_root: &Path,
    path: &Path,
) -> Result<usize, StoreError> {
    // HS2-39CT3J: an unreadable ticket is reported by the corrupt listing, never by failing
    // the worklist projection (and with it checkout registration or a write).
    let tickets = store.list_tickets_resilient()?.tickets;
    regenerate_for_project_from_tickets(&tickets, path, project_root, [store.root()])
}

/// Regenerate an ad-hoc checkout from an already bounded ticket projection. This lets
/// index-owning callers avoid a second full store scan after a mutation.
pub fn regenerate_for_project_from_tickets<'a>(
    tickets: &[Ticket],
    path: &Path,
    project_root: &Path,
    legacy_stores: impl IntoIterator<Item = &'a Path>,
) -> Result<usize, StoreError> {
    regenerate_tickets_with_settings(
        tickets,
        path,
        &Settings::with_legacy_stores(project_root, legacy_stores),
    )
}

/// HS2-7WVW4B: the automatic refresh after a ticket write, for an ad-hoc checkout (no
/// registered checkout backs the store). Unlike an explicit regeneration it never recreates
/// a project or store root that is gone; it writes nothing then.
pub fn refresh_for_project_from_tickets<'a>(
    tickets: &[Ticket],
    path: &Path,
    project_root: &Path,
    legacy_stores: impl IntoIterator<Item = &'a Path>,
) -> Result<usize, StoreError> {
    regenerate_tickets_at(
        tickets,
        path,
        &Settings::with_legacy_stores(project_root, legacy_stores),
        Root::Existing,
    )
}

fn regenerate_with_settings(
    store: &FsStore,
    path: &Path,
    settings: &Settings,
) -> Result<usize, StoreError> {
    let tickets = store.list_tickets_resilient()?.tickets;
    regenerate_tickets_with_settings(&tickets, path, settings)
}

fn regenerate_tickets_with_settings(
    tickets: &[Ticket],
    path: &Path,
    settings: &Settings,
) -> Result<usize, StoreError> {
    regenerate_tickets_at(tickets, path, settings, Root::Create)
}

fn regenerate_tickets_at(
    tickets: &[Ticket],
    path: &Path,
    settings: &Settings,
    root: Root,
) -> Result<usize, StoreError> {
    let n = tickets
        .iter()
        .filter(|ticket| ticket.up_next && ticket.status.is_active())
        .count();
    let entries = auto_context::effective(settings)
        .map_err(|e| StoreError::Io(io::Error::new(io::ErrorKind::InvalidData, e)))?;
    let body = render_with_auto_context(tickets, &entries);
    write_worklist_at(path, &body, root)?;
    Ok(n)
}

/// Regenerate the one local worklist for a registered checkout by aggregating all of its
/// linked git ticket stores. The stores remain authoritative/syncable; this projection is
/// machine-local and lives under the code checkout.
pub fn regenerate_checkout(checkout: &Checkout) -> Result<usize, StoreError> {
    let mut by_id: BTreeMap<hotsheet_model::Ulid, Ticket> = BTreeMap::new();
    for source in checkout.sources.iter().filter(|source| {
        source.is_native_store()
            && checkout
                .store_instance_ids
                .contains_key(&source.connection_id)
    }) {
        // HS2-726EXJ: only an admitted ticket source contributes to the worklist.
        let store =
            FsStore::open_admitted(&source.locator, crate::store_git::StoreRole::TicketSource)?;
        for ticket in store.list_tickets_resilient()?.tickets {
            match by_id.get(&ticket.id) {
                Some(existing) if existing.status != Status::Moved => {}
                _ => {
                    by_id.insert(ticket.id, ticket);
                }
            }
        }
    }
    regenerate_checkout_from_tickets(checkout, &by_id.into_values().collect::<Vec<_>>())
}

/// Regenerate a registered checkout from an already deduplicated bounded projection.
pub fn regenerate_checkout_from_tickets(
    checkout: &Checkout,
    tickets: &[Ticket],
) -> Result<usize, StoreError> {
    regenerate_registered(checkout, tickets, || {})
}

/// [`regenerate_checkout_from_tickets`], running `after_root_check` once the root has been
/// found, so a test can remove it in exactly the window HS2-3B02AM describes.
fn regenerate_registered(
    checkout: &Checkout,
    tickets: &[Ticket],
    after_root_check: impl FnOnce(),
) -> Result<usize, StoreError> {
    let entries = auto_context::effective(&checkout.settings())
        .map_err(|e| StoreError::Io(io::Error::new(io::ErrorKind::InvalidData, e)))?;
    let n = tickets
        .iter()
        .filter(|ticket| ticket.up_next && ticket.status.is_active())
        .count();
    // HS2-HM0Y6X: a registered checkout's projection never recreates its deleted root.
    // Creating it resurrected removed temporary worktrees as folders holding only this
    // file, which then listed as live projects forever.
    let root = PathBuf::from(&checkout.root);
    if !root.is_dir() {
        return Ok(n);
    }
    after_root_check();
    let body = render_with_auto_context(tickets, &entries);
    // HS2-7WVW4B: a root removed after the check above is not recreated either.
    write_worklist_at(&root.join(CHECKOUT_WORKLIST), &body, Root::Existing)?;
    Ok(n)
}

/// Whether writing a checkout worklist may create its checkout root.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Root {
    /// An explicit target (`worklist --output`, a new project): create what is missing.
    Create,
    /// HS2-7WVW4B: an automatic refresh after a ticket write. Like a registered checkout
    /// (HS2-HM0Y6X), a checkout or ticket store that is gone is never recreated to hold its
    /// worklist. A refresh that opened the store just before it was deleted otherwise left a
    /// folder holding only this file.
    Existing,
}

fn write_worklist_at(path: &Path, body: &str, root: Root) -> io::Result<()> {
    if path.ends_with(CHECKOUT_WORKLIST) {
        let directory = path
            .parent()
            .expect("checkout worklist always has .hotsheet2 parent");
        let checkout = directory
            .parent()
            .expect("checkout worklist always has .hotsheet2 parent");
        if root == Root::Existing {
            // `create_dir` makes only `.hotsheet2`, so a root removed after this check
            // still fails instead of being resurrected.
            if !checkout.is_dir() {
                return Ok(());
            }
            match std::fs::create_dir(directory) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(error) => return Err(error),
            }
        } else {
            std::fs::create_dir_all(directory)?;
        }
        let Some((ignore, pattern)) = local_git_exclude(checkout) else {
            return std::fs::write(path, body);
        };
        let excluded = |contents: &str| contents.lines().any(|line| line.trim() == pattern);
        // The common case: the rule is already present and nothing is written.
        if !hotsheet_sync::files::read_to_string(&ignore).is_ok_and(|contents| excluded(&contents))
        {
            if let Some(parent) = ignore.parent() {
                if root == Root::Existing {
                    // HS2-070XT5: a refresh creates only `info/` inside a Git directory
                    // that still exists, so a checkout removed meanwhile stays removed.
                    crate::merge_driver::create_git_admin_dir(parent)?;
                } else {
                    std::fs::create_dir_all(parent)?;
                }
            }
            // HS2-2JEWJE: Git reads this file concurrently, so it is replaced atomically,
            // never truncated in place. No lock file is left in the Git directory; two
            // refreshes racing here append the same rule.
            let appended = crate::merge_driver::edit_git_admin_file(&ignore, |contents| {
                if excluded(contents) {
                    return None;
                }
                let mut contents = contents.to_owned();
                if !contents.is_empty() && !contents.ends_with('\n') {
                    contents.push('\n');
                }
                contents.push_str(&pattern);
                contents.push('\n');
                Some(contents)
            });
            match appended {
                Ok(_) => {}
                // An exclude file that is not UTF-8 text is the user's; it is left as it
                // is rather than replaced with only the worklist rule.
                Err(error) if error.kind() == io::ErrorKind::InvalidData => {}
                Err(error) => return Err(error),
            }
        }
        return std::fs::write(path, body);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, body)
}

/// Resolve git's machine-local exclude file without changing committed `.gitignore`.
/// This also follows the gitdir/commondir indirection used by linked worktrees. Returns
/// the exclude file and the pattern that names this checkout's worklist in it.
fn local_git_exclude(checkout: &Path) -> Option<(PathBuf, String)> {
    let dot_git = checkout.join(".git");
    if !dot_git.exists() {
        return enclosing_git_exclude(checkout);
    }
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        let pointer = std::fs::read_to_string(dot_git).ok()?;
        let raw = pointer.strip_prefix("gitdir:")?.trim();
        let path = PathBuf::from(raw);
        if path.is_absolute() {
            path
        } else {
            checkout.join(path)
        }
    };
    let common = std::fs::read_to_string(git_dir.join("commondir"))
        .ok()
        .map(|value| {
            let path = PathBuf::from(value.trim());
            if path.is_absolute() {
                path
            } else {
                git_dir.join(path)
            }
        })
        .unwrap_or(git_dir);
    Some((common.join("info/exclude"), CHECKOUT_WORKLIST.to_owned()))
}

/// A checkout directory inside an enclosing work tree, such as a designated ticket-store
/// root used as its own checkout (HS2-V6JEBR). Its worklist is excluded by an anchored
/// pattern in the enclosing repository, so a store-scoped commit never records it.
///
/// The answer depends only on where the checkout sits, so it is reused while the
/// checkout and every `.git` on its path are unchanged (HS2-CBZV9W); a checkout outside
/// any repository is the common case and is reused as well.
fn enclosing_git_exclude(checkout: &Path) -> Option<(PathBuf, String)> {
    static ENCLOSING: LazyLock<DiscoveryCache<Option<(PathBuf, String)>>> =
        LazyLock::new(DiscoveryCache::new);
    ENCLOSING.get_or_probe(checkout, Watch::Location, probe_enclosing_git_exclude)
}

pub(crate) fn probe_enclosing_git_exclude(checkout: &Path) -> (Option<(PathBuf, String)>, Reuse) {
    let output = match crate::git::run_at(
        checkout,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-common-dir",
            "--show-prefix",
        ],
    ) {
        Ok(output) => output,
        Err(crate::git::GitError::Spawn { .. }) => return (None, Reuse::Never),
        Err(error) => {
            let outside = error.stderr().contains("not a git repository");
            return (
                None,
                if outside {
                    Reuse::WhileUnchanged
                } else {
                    Reuse::Never
                },
            );
        }
    };
    let parsed = String::from_utf8(output.stdout).ok().and_then(|stdout| {
        let mut lines = stdout.lines();
        let common = PathBuf::from(lines.next()?);
        let prefix = lines.next().unwrap_or_default();
        Some((
            common.join("info/exclude"),
            format!("/{prefix}{CHECKOUT_WORKLIST}"),
        ))
    });
    let reuse = if parsed.is_some() {
        Reuse::WhileUnchanged
    } else {
        Reuse::Never
    };
    (parsed, reuse)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::{NewTicket, TicketPatch, create, update};
    use hotsheet_model::{
        AnnotationPoint, AnnotationShape, Attachment, MediaAnnotation, Timestamp, Ulid,
    };

    fn ts(s: &str) -> Timestamp {
        Timestamp::new(format!("2026-08-22T00:00:0{s}Z"))
    }

    fn store() -> (tempfile::TempDir, FsStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init_git(dir.path(), &crate::store::StoreMetadata::new("HS")).unwrap();
        (dir, store)
    }

    /// HS2-39CT3J: one unreadable ticket never fails the worklist projection. Checkout
    /// registration regenerates it, so a strict read made such a project impossible to open
    /// and its repair impossible to reach.
    #[test]
    fn hs2_39ct3j_worklist_skips_an_unreadable_ticket() {
        let (dir, store) = store();
        let healthy = create(
            &store,
            Ulid::new(),
            "HS",
            ts("1"),
            NewTicket {
                title: "Healthy queued work".into(),
                up_next: true,
                ..NewTicket::default()
            },
        )
        .unwrap();
        let broken = store.ticket_path(&Ulid::new());
        std::fs::create_dir_all(broken.parent().unwrap()).unwrap();
        std::fs::write(&broken, "---\nnot a ticket\n").unwrap();
        assert_eq!(store.list_tickets_resilient().unwrap().corrupt.len(), 1);
        let project = dir.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let path = project.join(CHECKOUT_WORKLIST);
        assert_eq!(regenerate_for_project(&store, &project, &path).unwrap(), 1);
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains(&healthy.slug)
        );
    }

    #[test]
    fn render_includes_only_active_up_next_tickets() {
        let mk = |id: &str, title: &str, pri: Priority, up_next: bool, status: Status| {
            let mut t = Ticket::new(
                Ulid::from_string(id).unwrap(),
                format!("HS-{}", &id[..4]),
                title,
                "task",
                ts("0"),
                ts("0"),
            );
            t.priority = pri;
            t.up_next = up_next;
            t.status = status;
            t
        };
        let tickets = vec![
            mk(
                "01ARZ3NDEKTSV4RRFFQ69G5AAA",
                "low open",
                Priority::Low,
                false,
                Status::NotStarted,
            ),
            mk(
                "01ARZ3NDEKTSV4RRFFQ69G5BBB",
                "high queued",
                Priority::High,
                true,
                Status::Started,
            ),
            mk(
                "01ARZ3NDEKTSV4RRFFQ69G5CCC",
                "done",
                Priority::High,
                false,
                Status::Completed,
            ),
            mk(
                "01ARZ3NDEKTSV4RRFFQ69G5DDD",
                "default open",
                Priority::Default,
                false,
                Status::NotStarted,
            ),
            mk(
                "01ARZ3NDEKTSV4RRFFQ69G5EEE",
                "stale backlog flag",
                Priority::Highest,
                true,
                Status::Backlog,
            ),
        ];
        let md = render(&tickets);

        assert!(md.contains("## Workflow"));
        assert!(md.contains("## Tickets"));
        assert!(!md.contains("done"), "terminal statuses excluded");
        assert!(md.contains("high queued"));
        assert!(!md.contains("default open"));
        assert!(!md.contains("low open"));
        assert!(!md.contains("stale backlog flag"));
        assert!(!md.contains("## Open"));
    }

    #[test]
    fn queued_annotation_shape_and_intents_are_visible_to_ai_worklist_readers() {
        let mut ticket = Ticket::new(
            Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5AAA").unwrap(),
            "HS-QUEUE",
            "Review capture",
            "task",
            ts("0"),
            ts("0"),
        );
        ticket.up_next = true;
        ticket.attachments.push(Attachment {
            id: Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5AAB").unwrap(),
            filename: "proof.png".into(),
            created_at: ts("0"),
            batch_id: None,
            batch_label: None,
            actor: None,
            purpose: None,
            annotations: vec![
                MediaAnnotation {
                    id: "remove".into(),
                    x: 100,
                    y: 200,
                    width: 300,
                    height: 400,
                    start_ms: None,
                    end_ms: None,
                    text: "Remove this".into(),
                    shape: Some(AnnotationShape::Strike),
                    intents: Vec::new(),
                },
                MediaAnnotation {
                    id: "move".into(),
                    x: 100,
                    y: 200,
                    width: 300,
                    height: 1,
                    start_ms: None,
                    end_ms: None,
                    text: "Move here".into(),
                    shape: Some(AnnotationShape::Arrow {
                        points: vec![
                            AnnotationPoint { x: 100, y: 200 },
                            AnnotationPoint { x: 400, y: 200 },
                        ],
                        start_head: hotsheet_model::AnnotationArrowHead::None,
                        end_head: hotsheet_model::AnnotationArrowHead::Closed,
                    }),
                    intents: vec!["move".into(), "bug".into(), "future_focus".into()],
                },
            ],
            crop: Some(hotsheet_model::ImageCrop {
                x: 12,
                y: 8,
                width: 128,
                height: 96,
            }),
        });
        let md = render(&[ticket]);
        assert!(md.contains("Image crop proof\\.png: 128 × 96 px at (12, 8) of original"));
        assert!(md.contains("Media annotation proof\\.png #remove: strike · remove"));
        assert!(
            md.contains("Media annotation proof\\.png #move: arrow · move, bug, future\\_focus")
        );
        assert!(
            !md.contains("Remove this"),
            "the worklist keeps note text in the full ticket"
        );
    }

    #[test]
    fn render_requires_immediate_follow_ups_and_reserves_feedback_for_blockers() {
        let md = render(&[]);

        assert!(md.contains("Create every follow-up immediately, without asking"));
        assert!(md.contains("every follow-up slug"));
        assert!(md.contains("`FEEDBACK NEEDED` only when"));
        assert!(md.contains("FEEDBACK NEEDED never replaces follow-ups"));
    }

    #[test]
    fn render_requires_live_started_phase_transitions() {
        let md = render(&[]);

        assert!(md.contains("record each `started_phase` transition as it happens"));
        assert!(md.contains("`initial_testing` before running tests"));
    }

    #[test]
    fn render_requires_scannable_markdown_completion_notes() {
        let md = render(&[]);

        assert!(md.contains("scannable Markdown note"));
        assert!(md.contains("separates the result, verification, and follow-ups"));
        assert!(md.contains("Never leave a dense prose or raw-log dump"));
        assert!(md.contains("keep simple updates brief and omit empty sections"));
    }

    #[test]
    fn regenerate_to_writes_a_checkout_local_projection() {
        let (checkout, store) = store();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5EEE").unwrap();
        create(
            &store,
            id,
            "HS",
            ts("0"),
            NewTicket {
                title: "alpha".into(),
                up_next: true,
                ..Default::default()
            },
        )
        .unwrap();

        let output = checkout.path().join("project/.hotsheet2/worklist.md");
        regenerate_to(&store, &output).unwrap();
        let body = std::fs::read_to_string(&output).unwrap();
        assert!(body.contains("alpha"));
        assert!(!store.root().join("worklist.md").exists());

        // Closing the ticket drops it from the regenerated worklist.
        update(
            &store,
            &id,
            ts("1"),
            TicketPatch {
                status: Some(Status::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        regenerate_to(&store, &output).unwrap();
        let body2 = std::fs::read_to_string(&output).unwrap();
        assert!(!body2.contains("alpha"), "dropped from the queue");
    }

    /// HS2-V6JEBR: a checkout directory inside an enclosing work tree (a designated
    /// store root used as its own checkout) has no `.git` of its own. Its worklist is
    /// excluded by a pattern anchored to that directory, so a store-scoped commit never
    /// records machine-local state and the enclosing status stays clean.
    #[test]
    fn hs2_v6jebr_a_nested_checkout_worklist_is_excluded_in_the_enclosing_repository() {
        let root = tempfile::tempdir().unwrap();
        let status = crate::git::command_in(root.path())
            .args(["init", "-q", "-b", "main"])
            .status()
            .unwrap();
        assert!(status.success());
        let nested = root.path().join("tickets");
        write_worklist_at(
            &nested.join(CHECKOUT_WORKLIST),
            "# Worklist\n",
            Root::Create,
        )
        .unwrap();
        write_worklist_at(
            &nested.join(CHECKOUT_WORKLIST),
            "# Worklist\n",
            Root::Create,
        )
        .unwrap();
        let exclude = std::fs::read_to_string(root.path().join(".git/info/exclude")).unwrap();
        let anchored = format!("/tickets/{CHECKOUT_WORKLIST}");
        assert_eq!(
            exclude.lines().filter(|line| *line == anchored).count(),
            1,
            "{exclude}"
        );
        let porcelain = crate::git::command_in(root.path())
            .args(["status", "--porcelain", "--untracked-files=all"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&porcelain.stdout), "");
    }

    #[test]
    fn regenerate_checkout_aggregates_all_registered_stores_locally() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let first = FsStore::init_git(
            root.path().join("first.hs2"),
            &crate::store::StoreMetadata::new("ONE"),
        )
        .unwrap();
        let second = FsStore::init_git(
            root.path().join("second.hs2"),
            &crate::store::StoreMetadata::new("TWO"),
        )
        .unwrap();
        for (store, id, title) in [
            (&first, "01ARZ3NDEKTSV4RRFFQ69G5AAA", "from first"),
            (&second, "01ARZ3NDEKTSV4RRFFQ69G5BBB", "from second"),
        ] {
            create(
                store,
                Ulid::from_string(id).unwrap(),
                store.metadata().unwrap().ticket_prefix.as_str(),
                ts("0"),
                NewTicket {
                    title: title.into(),
                    category: "task".into(),
                    up_next: true,
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let sources = vec![
            crate::checkouts::TicketSource::git(first.root()),
            crate::checkouts::TicketSource::git(second.root()),
        ];
        let store_instance_ids = [(&sources[0], &first), (&sources[1], &second)]
            .into_iter()
            .map(|(source, store)| {
                (
                    source.connection_id.clone(),
                    store.metadata().unwrap().instance_id.unwrap(),
                )
            })
            .collect();
        let checkout = Checkout {
            id: "project-test".into(),
            root: project.to_string_lossy().into_owned(),
            alias: "project".into(),
            repository: None,
            stores: vec![
                first.root().to_string_lossy().into_owned(),
                second.root().to_string_lossy().into_owned(),
            ],
            sources,
            store_instance_ids,
            unverified_store_sources: Default::default(),
            source_colors: Default::default(),
            default_source: None,
            default_source_cleared: false,
            permission_vault_registered: false,
        };

        assert_eq!(regenerate_checkout(&checkout).unwrap(), 2);
        let body = std::fs::read_to_string(project.join(CHECKOUT_WORKLIST)).unwrap();
        assert!(body.contains("from first"));
        assert!(body.contains("from second"));
        assert!(!first.root().join("worklist.md").exists());
        assert!(!second.root().join("worklist.md").exists());

        // HS2-HM0Y6X: after the checkout folder is deleted, refreshing still counts the
        // queue but never recreates the folder; then a recreated folder is written again.
        std::fs::remove_dir_all(&project).unwrap();
        assert_eq!(regenerate_checkout(&checkout).unwrap(), 2);
        assert!(
            !project.exists(),
            "a deleted checkout must not be resurrected"
        );
        std::fs::create_dir(&project).unwrap();
        assert_eq!(regenerate_checkout(&checkout).unwrap(), 2);
        assert!(project.join(CHECKOUT_WORKLIST).is_file());
    }

    /// HS2-3B02AM: a registered checkout's root removed after `regenerate_checkout_from_tickets`
    /// found it (the window before its `.hotsheet2` write) stays removed. The refresh still
    /// counts the queue, writes nothing, and a root that comes back gets its worklist again.
    #[test]
    fn hs2_3b02am_a_registered_root_removed_after_its_check_stays_removed() {
        let parent = tempfile::tempdir().unwrap();
        let project = parent.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let checkout = Checkout {
            id: "project-3b02am".into(),
            root: project.to_string_lossy().into_owned(),
            alias: "project".into(),
            repository: None,
            stores: Vec::new(),
            sources: Vec::new(),
            store_instance_ids: Default::default(),
            unverified_store_sources: Default::default(),
            source_colors: Default::default(),
            default_source: None,
            default_source_cleared: false,
            permission_vault_registered: false,
        };
        let mut queued = Ticket::new(
            Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5AAA").unwrap(),
            "HS-3B02",
            "synthetic queued work",
            "task",
            ts("0"),
            ts("0"),
        );
        queued.up_next = true;
        let tickets = [queued];

        let mut checked = false;
        let count = regenerate_registered(&checkout, &tickets, || {
            checked = true;
            std::fs::remove_dir_all(&project).unwrap();
        })
        .unwrap();
        assert!(checked, "the root was found before it was removed");
        assert_eq!(count, 1, "the queue is still counted");
        assert!(!project.exists(), "a removed root must not be resurrected");
        assert_eq!(std::fs::read_dir(parent.path()).unwrap().count(), 0);

        std::fs::create_dir(&project).unwrap();
        assert_eq!(
            regenerate_checkout_from_tickets(&checkout, &tickets).unwrap(),
            1
        );
        let body = std::fs::read_to_string(project.join(CHECKOUT_WORKLIST)).unwrap();
        assert!(body.contains("synthetic queued work"), "{body}");
    }

    /// HS2-7WVW4B: an ad-hoc refresh (no registered checkout, so the worklist goes under the
    /// store or project root itself) that runs after that root was deleted writes nothing.
    /// Browser fixtures were left holding only `tickets/.hotsheet2/worklist.md` when the dev
    /// bridge's `setup --refresh` finished after the fixture removed its directory.
    #[test]
    fn hs2_7wvw4b_an_ad_hoc_worklist_never_recreates_a_deleted_root() {
        let parent = tempfile::tempdir().unwrap();
        let gone = parent.path().join("tickets");
        std::fs::create_dir(&gone).unwrap();
        let path = gone.join(CHECKOUT_WORKLIST);
        assert_eq!(
            refresh_for_project_from_tickets(&[], &path, &gone, [gone.as_path()]).unwrap(),
            0
        );
        assert!(path.is_file(), "an existing root gets its worklist");
        std::fs::remove_dir_all(&gone).unwrap();
        assert_eq!(
            refresh_for_project_from_tickets(&[], &path, &gone, [gone.as_path()]).unwrap(),
            0
        );
        assert!(!gone.exists(), "a deleted root must not be resurrected");
        assert_eq!(std::fs::read_dir(parent.path()).unwrap().count(), 0);
    }

    /// HS2-7WVW4B with HS2-070XT5: a refresh resolves the checkout's Git directory before it
    /// writes the exclude rule. A Git directory removed in between is not rebuilt to hold
    /// `info/exclude`; an explicit regeneration still creates it.
    #[test]
    fn hs2_7wvw4b_a_refresh_never_recreates_a_removed_git_directory() {
        let parent = tempfile::tempdir().unwrap();
        let checkout = parent.path().join("checkout");
        std::fs::create_dir(&checkout).unwrap();
        let git_dir = parent.path().join("gone.git");
        std::fs::write(
            checkout.join(".git"),
            format!("gitdir: {}\n", git_dir.display()),
        )
        .unwrap();
        let path = checkout.join(CHECKOUT_WORKLIST);
        assert!(write_worklist_at(&path, "# Worklist\n", Root::Existing).is_err());
        assert!(
            !git_dir.exists(),
            "a removed Git directory must stay removed"
        );
        write_worklist_at(&path, "# Worklist\n", Root::Create).unwrap();
        assert!(git_dir.join("info/exclude").is_file());
    }

    /// HS2-2JEWJE: Git reads `.git/info/exclude` while a worklist refresh adds its rule. An
    /// in-place write exposed an empty or partial file, and a concurrent `git status` died
    /// with "cannot use .git/info/exclude as an exclude file". Many readers race repeated
    /// refreshes; every read is the whole file before the rule or the whole file after it.
    /// Readers open through `hotsheet_sync::files::read_to_string`, as Hot Sheet's own
    /// readers do, because Windows can refuse an open during the rename (HS2-WYDE4Y).
    #[test]
    fn hs2_2jewje_readers_never_see_a_partial_exclude_file_during_refreshes() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let parent = tempfile::tempdir().unwrap();
        let checkout = parent.path().join("checkout");
        std::fs::create_dir_all(checkout.join(".git/info")).unwrap();
        let exclude = checkout.join(".git/info/exclude");
        // Large enough that a truncating write is visible to a reader mid-write.
        let old: String = (0..20_000)
            .map(|line| format!("/synthetic-user-rule-{line}\n"))
            .collect();
        let new = format!("{old}{CHECKOUT_WORKLIST}\n");
        crate::store::write_file_atomically(&exclude, old.as_bytes()).unwrap();
        let path = checkout.join(CHECKOUT_WORKLIST);
        let done = AtomicBool::new(false);
        let reads = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    while !done.load(Ordering::Relaxed) {
                        // HS2-WYDE4Y: Windows may refuse the open while a rename replaces
                        // the file; readers retry that refusal, never a partial read.
                        let seen = hotsheet_sync::files::read_to_string(&exclude).unwrap();
                        assert!(
                            seen == old || seen == new,
                            "a reader saw a partial exclude file ({} of {} or {} bytes)",
                            seen.len(),
                            old.len(),
                            new.len()
                        );
                        reads.fetch_add(1, Ordering::Relaxed);
                    }
                });
            }
            for _ in 0..200 {
                write_worklist_at(&path, "# Worklist\n", Root::Existing).unwrap();
                assert_eq!(std::fs::read_to_string(&exclude).unwrap(), new);
                // The refresh writes only when the rule is missing; restore the old file.
                crate::store::write_file_atomically(&exclude, old.as_bytes()).unwrap();
            }
            done.store(true, Ordering::Relaxed);
        });
        assert!(reads.load(Ordering::Relaxed) > 0);
        // A refresh leaves nothing else in the user's Git directory, such as a lock file.
        let mut entries: Vec<_> = std::fs::read_dir(checkout.join(".git/info"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        entries.sort();
        assert_eq!(entries, ["exclude"]);
    }

    /// HS2-2JEWJE: locked writers of one Git admin file (`info/attributes` registration)
    /// serialize on its lock and re-read under it, so no writer's line is lost.
    #[test]
    fn hs2_2jewje_concurrent_git_admin_edits_keep_every_line() {
        let dir = tempfile::tempdir().unwrap();
        let exclude = dir.path().join("exclude");
        std::thread::scope(|scope| {
            for writer in 0..8 {
                let exclude = &exclude;
                scope.spawn(move || {
                    for line in 0..25 {
                        let rule = format!("/writer-{writer}-rule-{line}");
                        crate::merge_driver::edit_git_admin_file_locked(exclude, |text| {
                            Some(format!("{text}{rule}\n"))
                        })
                        .unwrap();
                    }
                });
            }
        });
        let text = std::fs::read_to_string(&exclude).unwrap();
        assert_eq!(text.lines().count(), 200);
        for writer in 0..8 {
            for line in 0..25 {
                let rule = format!("/writer-{writer}-rule-{line}");
                assert!(text.lines().any(|existing| existing == rule), "{rule}");
            }
        }
    }

    /// HS2-2JEWJE: an exclude file that is not UTF-8 text belongs to the user. A refresh
    /// leaves it byte-identical instead of replacing it with only the worklist rule, and
    /// still writes the worklist.
    #[test]
    fn hs2_2jewje_a_refresh_leaves_a_non_utf8_exclude_file_unchanged() {
        let parent = tempfile::tempdir().unwrap();
        let checkout = parent.path().join("checkout");
        std::fs::create_dir_all(checkout.join(".git/info")).unwrap();
        let exclude = checkout.join(".git/info/exclude");
        let bytes = b"/synthetic-\xff-rule\n".to_vec();
        std::fs::write(&exclude, &bytes).unwrap();
        let path = checkout.join(CHECKOUT_WORKLIST);
        write_worklist_at(&path, "# Worklist\n", Root::Existing).unwrap();
        assert_eq!(std::fs::read(&exclude).unwrap(), bytes);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# Worklist\n");
    }

    #[test]
    fn explicit_project_worklists_do_not_leak_across_a_shared_store() {
        let root = tempfile::tempdir().unwrap();
        let store = FsStore::init_git(
            root.path().join("shared.hs2"),
            &crate::store::StoreMetadata::new("HS"),
        )
        .unwrap();
        create(
            &store,
            Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5AAF").unwrap(),
            "HS",
            ts("0"),
            NewTicket {
                title: "shared ticket".into(),
                category: "issue".into(),
                up_next: true,
                ..Default::default()
            },
        )
        .unwrap();
        let first = root.path().join("first");
        let second = root.path().join("second");
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(&second).unwrap();
        for (project, text) in [(&first, "first guidance"), (&second, "second guidance")] {
            Settings::for_project(project)
                .set(
                    "auto_context",
                    serde_json::json!([{
                        "type":"category",
                        "key":"issue",
                        "text":text
                    }]),
                    crate::Scope::Shared,
                )
                .unwrap();
        }

        let first_path = first.join(CHECKOUT_WORKLIST);
        let second_path = second.join(CHECKOUT_WORKLIST);
        regenerate_for_project(&store, &first, &first_path).unwrap();
        regenerate_for_project(&store, &second, &second_path).unwrap();

        let first_body = std::fs::read_to_string(first_path).unwrap();
        let second_body = std::fs::read_to_string(second_path).unwrap();
        assert!(first_body.contains("first guidance"));
        assert!(!first_body.contains("second guidance"));
        assert!(second_body.contains("second guidance"));
        assert!(!second_body.contains("first guidance"));
        assert!(!store.root().join(".hotsheet2/settings.json").exists());
    }

    #[test]
    fn render_escapes_user_authored_titles() {
        let mut ticket = Ticket::new(
            Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5EEF").unwrap(),
            "HS-SAFE",
            "[link](javascript:x) <script>\n# heading",
            "bug",
            ts("0"),
            ts("0"),
        );
        ticket.up_next = true;
        let rendered = render(&[ticket]);
        assert!(rendered.contains("\\[link\\]\\(javascript:x\\) &lt;script&gt; \\# heading"));
        assert!(!rendered.contains("<script>"));
        assert!(!rendered.contains("[link](javascript:x)"));
    }

    #[test]
    fn render_injects_default_and_tag_context_under_each_ticket() {
        let mut ticket = Ticket::new(
            Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5EFG").unwrap(),
            "HS-CONTEXT",
            "fix it",
            "bug",
            ts("0"),
            ts("0"),
        );
        ticket.up_next = true;
        ticket.tags = vec!["Security".into()];
        let mut entries = auto_context::defaults();
        entries.push(AutoContextEntry {
            source: crate::auto_context::AutoContextSource::Tag,
            key: "security".into(),
            text: "Threat model first.".into(),
        });
        let rendered = render_with_auto_context(&[ticket], &entries);
        assert!(rendered.contains("  > Reproduce the bug first"));
        assert!(rendered.contains("  > Threat model first."));
    }
}
