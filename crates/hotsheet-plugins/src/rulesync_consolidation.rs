//! Queue a human-reviewable Rulesync consolidation task after instruction changes.

use std::path::Path;

use hotsheet_model::{Priority, Status, Ticket, Timestamp, Ulid};
use hotsheet_ticketing::{
    ApiTicket, FsStore, MutationContext, NewTicket, ProviderDraft, ProviderError, TicketProvider,
    TicketQuery, ops,
};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;

/// A project identifier, not its machine-local path, appears in ticket tags.
pub const TITLE: &str = "Consolidate Rulesync project guidance";
pub const DETAILS: &str = "Review `AGENTS.md` and `.rulesync/rules/project-local.md` after the Rulesync switch or rule update. Compare generated guidance with the local rule, preserve unique project policy, remove redundant or stale text only after review, then regenerate and check the instruction files. Do not copy customer content into the ticket or delete guidance without checking its source.";

const KIND_TAG: &str = "rulesync-consolidation";

fn short_hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))[..16].to_owned()
}

/// The legacy per-checkout identity: a hash of the canonical checkout path. It still keys
/// the machine-local digest, and lookups accept it so path-keyed reviews created before
/// HS2-AGT3WT are reused rather than duplicated.
fn path_tag(project: &Path) -> String {
    let canonical =
        hotsheet_sync::paths::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
    format!(
        "rulesync-project-{}",
        short_hash(canonical.to_string_lossy().as_bytes())
    )
}

fn git_line(project: &Path, args: &[&str]) -> Option<String> {
    let output = hotsheet_ticketing::git::command_in(project)
        .args(args)
        .output()
        .ok()?;
    output.status.success().then(|| {
        String::from_utf8_lossy(&output.stdout)
            .trim_end_matches(['\n', '\r'])
            .to_owned()
    })
}

/// HS2-AGT3WT: one review identity per repository, shared by every clone, worktree and
/// machine: the root commit reached by following first parents from `HEAD` (later merges
/// of unrelated history do not move it) plus the project's path inside the repository, so
/// two projects in one repository stay distinct. Neither part is machine-local. A shallow
/// clone, an unborn `HEAD` or a project outside Git cannot prove its root and has none.
fn repository_tag(project: &Path) -> Option<String> {
    if git_line(project, &["rev-parse", "--is-shallow-repository"])? != "false" {
        return None;
    }
    let roots = git_line(
        project,
        &["rev-list", "--max-parents=0", "--first-parent", "HEAD"],
    )?;
    let root = roots.lines().next().filter(|root| !root.is_empty())?;
    let prefix = git_line(project, &["rev-parse", "--show-prefix"])?;
    Some(format!(
        "rulesync-repository-{}",
        short_hash(format!("{root}\0{prefix}").as_bytes())
    ))
}

/// The tags a new review task carries: the repository identity when the project has one,
/// otherwise the checkout path identity.
pub fn tags(project: &Path) -> Vec<String> {
    let identity = repository_tag(project).unwrap_or_else(|| path_tag(project));
    vec![KIND_TAG.into(), identity]
}

/// Every tag set that identifies an existing review of this project: the current identity
/// and, when it differs, the legacy path identity (HS2-AGT3WT).
fn lookup_tags(project: &Path) -> Vec<Vec<String>> {
    let current = tags(project);
    let legacy = vec![KIND_TAG.to_owned(), path_tag(project)];
    if current == legacy {
        vec![current]
    } else {
        vec![current, legacy]
    }
}

fn revision_path(project: &Path, home: &Path) -> std::path::PathBuf {
    home.join("rulesync-reviews")
        .join(format!("{}.sha256", path_tag(project)))
}

/// The project files whose content decides whether guidance needs a review.
const FINGERPRINTED: [(&str, &str); 2] = [("agents", "AGENTS.md"), ("lock", "rulesync.lock")];

fn content_fingerprint(project: &Path) -> std::io::Result<Option<String>> {
    let mut digest = Sha256::new();
    let mut present = false;
    for (label, file) in FINGERPRINTED {
        digest.update(label.as_bytes());
        match std::fs::read(project.join(file)) {
            Ok(bytes) => {
                present = true;
                digest.update([1]);
                digest.update(bytes.len().to_le_bytes());
                digest.update(bytes);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => digest.update([0]),
            Err(error) => return Err(error),
        }
    }
    Ok(present.then(|| format!("{:x}", digest.finalize())))
}

/// Detect a direct Rulesync update the next time Hot Sheet reads guidance.
pub fn needs_review(project: &Path, home: &Path) -> std::io::Result<bool> {
    let Some(current) = content_fingerprint(project)? else {
        return Ok(false);
    };
    match std::fs::read_to_string(revision_path(project, home)) {
        Ok(previous) => Ok(previous.trim() != current),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error),
    }
}

/// Remember only a digest after a review ticket was queued successfully.
pub fn mark_reviewed(project: &Path, home: &Path) -> std::io::Result<()> {
    let Some(current) = content_fingerprint(project)? else {
        return Ok(());
    };
    let path = revision_path(project, home);
    std::fs::create_dir_all(path.parent().unwrap())?;
    let mut staged = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    use std::io::Write;
    writeln!(staged, "{current}")?;
    hotsheet_sync::files::persist(staged, &path)?;
    Ok(())
}

/// What a review request resolved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewOutcome {
    /// An open review task, reused or newly created, covers the current guidance.
    Queued(String),
    /// A completed review already covers the committed guidance: the change is that
    /// review's own regeneration (HS2-2QG2DR), so no new task is created.
    Covered,
}

/// When the fingerprinted guidance last settled in Git: the committer time of the latest
/// commit touching it. `None` while any of it is uncommitted or untracked, when no commit
/// touches it, or outside a Git checkout, so only shared, committed history counts.
fn guidance_committed_at(project: &Path) -> Option<OffsetDateTime> {
    let files = FINGERPRINTED.map(|(_, file)| file);
    let status = hotsheet_ticketing::git::command_in(project)
        .args(["status", "--porcelain", "--untracked-files=all", "--"])
        .args(files)
        .output()
        .ok()?;
    if !status.status.success() || !status.stdout.is_empty() {
        return None;
    }
    let log = hotsheet_ticketing::git::command_in(project)
        .args(["log", "-1", "--format=%ct", "--"])
        .args(files)
        .output()
        .ok()?;
    if !log.status.success() {
        return None;
    }
    let seconds = String::from_utf8_lossy(&log.stdout).trim().parse().ok()?;
    OffsetDateTime::from_unix_timestamp(seconds).ok()
}

/// The parts of an existing review task that decide what a new request resolves to.
struct ReviewRow<'a> {
    slug: &'a str,
    status: Status,
    closed: bool,
    finished: [Option<&'a str>; 3],
}

impl<'a> ReviewRow<'a> {
    fn git(ticket: &'a Ticket) -> Self {
        Self {
            slug: &ticket.slug,
            status: ticket.status,
            closed: ticket.close_reason.is_some(),
            finished: [&ticket.completed_at, &ticket.verified_at, &ticket.closed_at]
                .map(|at| at.as_ref().map(Timestamp::as_str)),
        }
    }

    fn provider(ticket: &'a ApiTicket) -> Self {
        Self {
            slug: &ticket.slug,
            status: ticket.status,
            closed: ticket.close_reason.is_some(),
            finished: [&ticket.completed_at, &ticket.verified_at, &ticket.closed_at]
                .map(Option::as_deref),
        }
    }

    /// The same unclosed-work rule as an `open_only` query.
    fn open(&self) -> bool {
        !self.closed
            && !matches!(
                self.status,
                Status::Completed
                    | Status::Verified
                    | Status::Deleted
                    | Status::Archive
                    | Status::Moved
            )
    }

    /// When a completed or verified review finished; other outcomes never cover a change.
    fn finished_at(&self) -> Option<OffsetDateTime> {
        if !matches!(self.status, Status::Completed | Status::Verified) {
            return None;
        }
        self.finished
            .iter()
            .flatten()
            .find_map(|at| Timestamp::new(*at).instant())
    }
}

/// Reuse an open review, or report that a completed review covers guidance committed no
/// later than its completion. Anything committed afterwards, or not committed at all, is a
/// genuine change needing a new review (HS2-2QG2DR).
fn resolve_existing(reviews: &[ReviewRow<'_>], project: &Path) -> Option<ReviewOutcome> {
    if let Some(open) = reviews.iter().find(|row| row.open()) {
        return Some(ReviewOutcome::Queued(open.slug.to_owned()));
    }
    let finished: Vec<OffsetDateTime> = reviews.iter().filter_map(ReviewRow::finished_at).collect();
    if finished.is_empty() {
        return None;
    }
    guidance_committed_at(project)
        .is_some_and(|settled| finished.iter().any(|done| settled <= *done))
        .then_some(ReviewOutcome::Covered)
}

/// Reuse an open review task for this project; a later change after completion creates
/// a new task unless it is the completed review's own committed regeneration
/// (HS2-2QG2DR). This only writes to the supplied, already selected Git ticket store.
pub fn ensure_ticket(
    store: &FsStore,
    project: &Path,
) -> Result<ReviewOutcome, hotsheet_ticketing::StoreError> {
    store.with_ticket_transaction(|| {
        let mut existing: Vec<Ticket> = Vec::new();
        let identities = lookup_tags(project);
        for tags in &identities {
            for ticket in ops::query(
                store,
                &TicketQuery {
                    tags: tags.clone(),
                    ..TicketQuery::default()
                },
            )? {
                if !existing.iter().any(|seen| seen.slug == ticket.slug) {
                    existing.push(ticket);
                }
            }
        }
        if let Some(outcome) = resolve_existing(
            &existing.iter().map(ReviewRow::git).collect::<Vec<_>>(),
            project,
        ) {
            return Ok(outcome);
        }
        let prefix = store.metadata()?.ticket_prefix;
        let ticket = ops::create(
            store,
            Ulid::new(),
            &prefix,
            Timestamp::from_datetime(time::OffsetDateTime::now_utc()),
            NewTicket {
                group: None,
                title: TITLE.into(),
                category: "task".into(),
                priority: Priority::Default,
                status: Status::NotStarted,
                details: DETAILS.into(),
                tags: identities[0].clone(),
                up_next: true,
                blocked_by: vec![],
                due_on: None,
                milestone: None,
            },
        )?;
        Ok(ReviewOutcome::Queued(ticket.slug))
    })
}

/// The same open-ticket rule for an external project source.
pub fn ensure_provider_ticket(
    provider: &dyn TicketProvider,
    project: &Path,
) -> Result<ReviewOutcome, ProviderError> {
    let mut existing: Vec<ApiTicket> = Vec::new();
    let identities = lookup_tags(project);
    for tags in &identities {
        for ticket in provider.query(&TicketQuery {
            tags: tags.clone(),
            ..TicketQuery::default()
        })? {
            if !existing.iter().any(|seen| seen.slug == ticket.slug) {
                existing.push(ticket);
            }
        }
    }
    if let Some(outcome) = resolve_existing(
        &existing.iter().map(ReviewRow::provider).collect::<Vec<_>>(),
        project,
    ) {
        return Ok(outcome);
    }
    let ticket = provider.create(
        MutationContext {
            now: Timestamp::from_datetime(time::OffsetDateTime::now_utc()),
            generated_id: Ulid::new(),
        },
        ProviderDraft {
            group: None,
            title: TITLE.into(),
            category: "task".into(),
            priority: Priority::Default,
            status: Status::NotStarted,
            details: DETAILS.into(),
            tags: identities[0].clone(),
            up_next: true,
            blocked_by: vec![],
            transfer: None,
            created_by: None,
            due_on: None,
            milestone: None,
        },
    )?;
    Ok(ReviewOutcome::Queued(ticket.slug))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_ticketing::{GitProvider, StoreMetadata};

    #[test]
    fn hs2_34s102_reuses_open_ticket_and_creates_after_completion() {
        let project = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        let store = FsStore::init(source.path(), &StoreMetadata::new("TEST")).unwrap();
        let first = ensure_ticket(&store, project.path()).unwrap();
        assert_eq!(ensure_ticket(&store, project.path()).unwrap(), first);
        let mut ticket = ops::query(&store, &TicketQuery::default())
            .unwrap()
            .into_iter()
            .find(|ticket| ReviewOutcome::Queued(ticket.slug.clone()) == first)
            .unwrap();
        assert_eq!(ticket.status, Status::NotStarted);
        assert!(ticket.up_next);
        assert!(ticket.details.contains("project-local.md"));
        assert!(
            !ticket
                .details
                .contains(&project.path().display().to_string())
        );
        ticket.status = Status::Completed;
        ticket.up_next = false;
        store.write_ticket_committing(&ticket).unwrap();
        let second = ensure_ticket(&store, project.path()).unwrap();
        assert_ne!(second, first);
        assert_eq!(ensure_ticket(&store, project.path()).unwrap(), second);
        let another_project = tempfile::tempdir().unwrap();
        assert_ne!(
            ensure_ticket(&store, another_project.path()).unwrap(),
            second,
            "projects sharing one store get distinct review tasks"
        );
    }

    #[test]
    fn hs2_34s102_provider_source_uses_same_review_contract() {
        let project = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        let store = FsStore::init(source.path(), &StoreMetadata::new("TEST")).unwrap();
        let provider = GitProvider::new("linked-git", store);
        let first = ensure_provider_ticket(&provider, project.path()).unwrap();
        assert_eq!(
            ensure_provider_ticket(&provider, project.path()).unwrap(),
            first
        );
        let rows = provider
            .query(&TicketQuery {
                tags: tags(project.path()),
                open_only: true,
                ..TicketQuery::default()
            })
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].details, DETAILS);
    }

    #[test]
    fn hs2_34s102_interleaved_git_requests_share_one_follow_up() {
        let project = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        let store = FsStore::init(source.path(), &StoreMetadata::new("TEST")).unwrap();
        let slugs = std::thread::scope(|scope| {
            (0..4)
                .map(|_| scope.spawn(|| ensure_ticket(&store, project.path()).unwrap()))
                .collect::<Vec<_>>()
                .into_iter()
                .map(|thread| thread.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert!(slugs.iter().all(|slug| slug == &slugs[0]));
        assert_eq!(store.list_tickets().unwrap().len(), 1);
    }

    #[test]
    fn hs2_34s102_direct_rulesync_revision_detection_tracks_both_outputs() {
        let project = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        assert!(!needs_review(project.path(), home.path()).unwrap());
        std::fs::write(project.path().join("AGENTS.md"), "first").unwrap();
        assert!(needs_review(project.path(), home.path()).unwrap());
        mark_reviewed(project.path(), home.path()).unwrap();
        assert!(!needs_review(project.path(), home.path()).unwrap());
        std::fs::write(project.path().join("rulesync.lock"), "lock-v2").unwrap();
        assert!(needs_review(project.path(), home.path()).unwrap());
        mark_reviewed(project.path(), home.path()).unwrap();
        assert!(!needs_review(project.path(), home.path()).unwrap());
        std::fs::write(project.path().join("AGENTS.md"), "second").unwrap();
        assert!(needs_review(project.path(), home.path()).unwrap());
    }

    const T0: i64 = 1_800_000_000;

    fn git(dir: &Path, args: &[&str], at: i64) {
        let date = format!("@{at} +0000");
        let output = hotsheet_ticketing::git::command_in(dir)
            .args(args)
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    fn commit(dir: &Path, files: &[(&str, &str)], at: i64) {
        for (file, text) in files {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
            git(dir, &["add", "--", file], at);
        }
        git(dir, &["commit", "-q", "-m", "guidance"], at);
    }

    fn complete(store: &Path, slug: &str, at: i64) {
        let store = FsStore::open(store).unwrap();
        let mut ticket = ops::query(&store, &TicketQuery::default())
            .unwrap()
            .into_iter()
            .find(|ticket| ticket.slug == slug)
            .unwrap();
        ticket.status = Status::Completed;
        ticket.up_next = false;
        ticket.completed_at = Some(Timestamp::from_datetime(
            OffsetDateTime::from_unix_timestamp(at).unwrap(),
        ));
        store.write_ticket_committing(&ticket).unwrap();
    }

    /// One guidance read, as the CLI and server callers run it.
    fn read(store: &FsStore, project: &Path, home: &Path) -> Option<ReviewOutcome> {
        if !needs_review(project, home).unwrap() {
            return None;
        }
        let outcome = ensure_ticket(store, project).unwrap();
        mark_reviewed(project, home).unwrap();
        assert!(!needs_review(project, home).unwrap());
        Some(outcome)
    }

    fn review_count(store: &FsStore) -> usize {
        store.list_tickets().unwrap().len()
    }

    #[test]
    fn hs2_2qg2dr_review_regeneration_never_queues_another_review() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let (home, second_home) = (root.path().join("home"), root.path().join("home-2"));
        let source = root.path().join("store");
        std::fs::create_dir_all(&project).unwrap();
        let store = FsStore::init(&source, &StoreMetadata::new("TEST")).unwrap();
        git(&project, &["init", "-q"], T0);

        // A Rulesync change queues the review.
        commit(&project, &[("AGENTS.md", "generated v1\n")], T0);
        let Some(ReviewOutcome::Queued(first)) = read(&store, &project, &home) else {
            panic!("the first change queues a review");
        };
        assert_eq!(read(&store, &project, &home), None);

        // The review edits the local rule and regenerates; no guidance read happens
        // before it is completed, as in the observed incident.
        commit(
            &project,
            &[
                (".rulesync/rules/project-local.md", "consolidated\n"),
                ("AGENTS.md", "generated v2\n"),
            ],
            T0 + 100,
        );
        complete(&source, &first, T0 + 200);
        assert!(needs_review(&project, &home).unwrap());
        assert_eq!(read(&store, &project, &home), Some(ReviewOutcome::Covered));
        assert_eq!(read(&store, &project, &home), None);
        assert_eq!(review_count(&store), 1);

        // A second home (another machine user, or a reset home) has no stored digest, but
        // the completed review in the shared source covers the committed history.
        assert_eq!(
            read(&store, &project, &second_home),
            Some(ReviewOutcome::Covered)
        );
        assert_eq!(review_count(&store), 1);

        // A genuine later change, committed after completion, queues a new review.
        commit(&project, &[("rulesync.lock", "lock v2\n")], T0 + 300);
        let Some(ReviewOutcome::Queued(second)) = read(&store, &project, &home) else {
            panic!("a later Rulesync update queues a review");
        };
        assert_ne!(second, first);
        assert_eq!(
            read(&store, &project, &second_home),
            Some(ReviewOutcome::Queued(second.clone())),
            "the second home reuses the open review"
        );
        assert_eq!(review_count(&store), 2);

        // An uncommitted hand edit after completion is never attributed to the review.
        complete(&source, &second, T0 + 400);
        std::fs::write(project.join("AGENTS.md"), "hand edit\n").unwrap();
        let Some(ReviewOutcome::Queued(third)) = read(&store, &project, &home) else {
            panic!("an uncommitted change queues a review");
        };
        assert_ne!(third, second);
        assert_eq!(review_count(&store), 3);
    }

    #[test]
    fn hs2_2qg2dr_provider_source_skips_completed_review_output() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let home = root.path().join("home");
        let source = root.path().join("store");
        std::fs::create_dir_all(&project).unwrap();
        let provider = GitProvider::new(
            "linked-git",
            FsStore::init(&source, &StoreMetadata::new("TEST")).unwrap(),
        );
        git(&project, &["init", "-q"], T0);
        commit(&project, &[("AGENTS.md", "generated v1\n")], T0);
        let ReviewOutcome::Queued(first) = ensure_provider_ticket(&provider, &project).unwrap()
        else {
            panic!("the first change queues a review");
        };
        mark_reviewed(&project, &home).unwrap();
        commit(&project, &[("AGENTS.md", "generated v2\n")], T0 + 100);
        // Not yet completed: the open review is reused.
        assert_eq!(
            ensure_provider_ticket(&provider, &project).unwrap(),
            ReviewOutcome::Queued(first.clone())
        );
        complete(&source, &first, T0 + 200);
        assert_eq!(
            ensure_provider_ticket(&provider, &project).unwrap(),
            ReviewOutcome::Covered
        );
        commit(&project, &[("rulesync.lock", "lock v2\n")], T0 + 300);
        assert!(matches!(
            ensure_provider_ticket(&provider, &project).unwrap(),
            ReviewOutcome::Queued(slug) if slug != first
        ));
    }

    #[test]
    fn hs2_agt3wt_second_checkout_reuses_the_repository_review() {
        let root = tempfile::tempdir().unwrap();
        let (a, b) = (
            root.path().join("checkout-a"),
            root.path().join("machine-b"),
        );
        let (home_a, home_b) = (root.path().join("home-a"), root.path().join("home-b"));
        let source = root.path().join("store");
        std::fs::create_dir_all(&a).unwrap();
        let store = FsStore::init(&source, &StoreMetadata::new("TEST")).unwrap();
        git(&a, &["init", "-q"], T0);
        commit(&a, &[("AGENTS.md", "generated v1\n")], T0);

        // Checkout A queues, regenerates, and completes the review, then shares it.
        let Some(ReviewOutcome::Queued(first)) = read(&store, &a, &home_a) else {
            panic!("the first change queues a review");
        };
        commit(&a, &[("AGENTS.md", "generated v2\n")], T0 + 100);
        complete(&source, &first, T0 + 200);
        assert_eq!(read(&store, &a, &home_a), Some(ReviewOutcome::Covered));

        // Checkout B: another path and home, same store, holding A's regeneration.
        git(
            root.path(),
            &["clone", "-q", a.to_str().unwrap(), b.to_str().unwrap()],
            T0 + 250,
        );
        assert_eq!(tags(&a), tags(&b), "clones share one review identity");
        assert!(tags(&b).iter().all(|tag| !tag.contains("machine-b")));
        assert_eq!(read(&store, &b, &home_b), Some(ReviewOutcome::Covered));
        assert_eq!(read(&store, &b, &home_b), None);
        assert_eq!(review_count(&store), 1);

        // A later genuine change still queues exactly one review that both checkouts reuse.
        commit(&a, &[("rulesync.lock", "lock v2\n")], T0 + 300);
        let Some(ReviewOutcome::Queued(second)) = read(&store, &a, &home_a) else {
            panic!("a later Rulesync update queues a review");
        };
        assert_ne!(second, first);
        git(&b, &["pull", "-q", "--ff-only"], T0 + 350);
        assert_eq!(
            read(&store, &b, &home_b),
            Some(ReviewOutcome::Queued(second))
        );
        assert_eq!(review_count(&store), 2);
    }

    #[test]
    fn hs2_agt3wt_path_keyed_review_is_reused_and_projects_stay_distinct() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let nested = project.join("tools");
        let source = root.path().join("store");
        std::fs::create_dir_all(&nested).unwrap();
        let store = FsStore::init(&source, &StoreMetadata::new("TEST")).unwrap();
        git(&project, &["init", "-q"], T0);
        commit(&project, &[("AGENTS.md", "generated v1\n")], T0);
        assert!(tags(&project)[1].starts_with("rulesync-repository-"));
        assert_ne!(tags(&nested), tags(&project), "projects in one repository");

        // An open review created before HS2-AGT3WT carries only the path tag.
        let legacy = ops::create(
            &store,
            Ulid::new(),
            "TEST",
            Timestamp::from_datetime(OffsetDateTime::now_utc()),
            NewTicket {
                group: None,
                title: TITLE.into(),
                category: "task".into(),
                priority: Priority::Default,
                status: Status::NotStarted,
                details: DETAILS.into(),
                tags: vec![KIND_TAG.into(), path_tag(&project)],
                up_next: true,
                blocked_by: vec![],
                due_on: None,
                milestone: None,
            },
        )
        .unwrap();
        assert_eq!(
            ensure_ticket(&store, &project).unwrap(),
            ReviewOutcome::Queued(legacy.slug.clone())
        );
        let provider = GitProvider::new("linked-git", FsStore::open(&source).unwrap());
        assert_eq!(
            ensure_provider_ticket(&provider, &project).unwrap(),
            ReviewOutcome::Queued(legacy.slug)
        );
        assert_eq!(review_count(&store), 1);

        // Before the first commit, or outside Git, the path identity remains.
        let unborn = root.path().join("unborn");
        std::fs::create_dir_all(&unborn).unwrap();
        git(&unborn, &["init", "-q"], T0);
        assert_eq!(tags(&unborn)[1], path_tag(&unborn));
    }
}
