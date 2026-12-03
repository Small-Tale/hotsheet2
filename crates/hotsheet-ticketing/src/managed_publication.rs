//! Native, read-only verification of the guarded writer's immutable evidence.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use hotsheet_model::{ProjectTicketRef, Ulid};
use serde::Deserialize;

use super::{
    CompletionStore, PublicationEvidence, PublicationRun, SerialCompletionError, authority_git,
    authority_marker, authority_refs, fetch_authority_commit, valid_oid,
};
use crate::checkouts::Checkout;

const MAIN: &str = "refs/heads/main";
const CODE_OWNER: &str = "refs/hotsheet/integration-owner";
const ORIGIN: &str = "origin";
const WORKFLOW: &str = ".github/workflows/ci.yml";
const WORKFLOW_MAIN: &str = ".github/workflows/ci.yml@refs/heads/main";

/// The code repository rooted in the registered checkout and its reviewed GitHub origin.
pub struct GithubCodeOrigin {
    root: PathBuf,
    origin: String,
    slug: String,
}

impl GithubCodeOrigin {
    /// Only GitHub.com is supported here. An enterprise host needs its own trusted API binding.
    pub fn from_checkout(checkout: &Checkout) -> Result<Self, SerialCompletionError> {
        let root = PathBuf::from(&checkout.root);
        let origin = matching_remote(&root, ORIGIN)?;
        let registered = checkout
            .repository
            .as_deref()
            .and_then(github_slug)
            .ok_or(SerialCompletionError::Binding)?;
        let slug = github_slug(&origin)
            .filter(|slug| slug.eq_ignore_ascii_case(&registered))
            .ok_or(SerialCompletionError::Binding)?;
        Ok(Self { root, origin, slug })
    }

    pub(super) fn require_checkout_root(&self, root: &str) -> Result<(), SerialCompletionError> {
        let canonical = |root: &Path| {
            hotsheet_sync::paths::canonicalize(root).map_err(|_| SerialCompletionError::Binding)
        };
        if canonical(&self.root)? != canonical(Path::new(root))? {
            return Err(SerialCompletionError::Binding);
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn fixture(root: PathBuf) -> Self {
        Self {
            origin: matching_remote(&root, ORIGIN).unwrap(),
            root,
            slug: "example/widget".into(),
        }
    }
}

fn github_slug(input: &str) -> Option<String> {
    let url = if let Some(path) = input.strip_prefix("git@github.com:") {
        url::Url::parse(&format!("ssh://git@github.com/{path}")).ok()?
    } else {
        url::Url::parse(input).ok()?
    };
    if url.host_str() != Some("github.com")
        || !matches!(
            (url.scheme(), url.username()),
            ("https", "") | ("ssh", "git")
        )
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let (owner, repository) = url.path().strip_prefix('/')?.split_once('/')?;
    let repository = repository.strip_suffix(".git").unwrap_or(repository);
    [owner, repository]
        .into_iter()
        .all(|part| {
            !part.is_empty()
                && !matches!(part, "." | "..")
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        })
        .then(|| format!("{owner}/{repository}"))
}

/// Exact selectors for a read. These values cannot authorize a terminal write.
pub struct PublicationCheck<'a> {
    pub operation: Ulid,
    pub code_marker: &'a str,
    pub repository_id: u64,
    pub run_id: u64,
    pub run_attempt: u32,
}

/// The minimal GitHub Actions response consumed by the reviewed read path.
#[derive(Deserialize)]
pub struct GithubRun {
    id: u64,
    run_attempt: u32,
    name: String,
    path: String,
    event: String,
    status: String,
    conclusion: String,
    head_branch: String,
    head_sha: String,
    repository: GithubRunRepository,
}

#[derive(Deserialize)]
struct GithubRunRepository {
    id: u64,
    full_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CodeMarker {
    version: u8,
    owner: String,
    generation: String,
    publication: Option<CodePublication>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodePublication {
    target: String,
    head: String,
    completion_intent: IntentBinding,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IntentBinding {
    intent: String,
    operation: Ulid,
    ticket: String,
    source: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IntentRecord {
    version: u8,
    operation: Ulid,
    ticket: String,
    store_instance: String,
    ticket_branch: String,
    code_repository: String,
    code_head: String,
    source: Vec<String>,
}

fn matching_remote(repository: &Path, remote: &str) -> Result<String, SerialCompletionError> {
    if remote.is_empty() || remote.starts_with('-') {
        return Err(SerialCompletionError::Binding);
    }
    let (fetch_ok, fetch, _) = authority_git(repository, &["remote", "get-url", "--all", remote]);
    let (push_ok, push, _) = authority_git(
        repository,
        &["remote", "get-url", "--push", "--all", remote],
    );
    if !fetch_ok || !push_ok || fetch.lines().count() != 1 || fetch != push {
        return Err(SerialCompletionError::Binding);
    }
    Ok(fetch.trim_end().to_owned())
}

fn ancestor(repository: &Path, older: &str, newer: &str) -> bool {
    authority_git(repository, &["merge-base", "--is-ancestor", older, newer]).0
}

fn marker_id(value: &str) -> bool {
    value.split('-').map(str::len).eq([8, 4, 4, 4, 12])
        && value
            .bytes()
            .all(|byte| byte == b'-' || byte.is_ascii_hexdigit())
}

pub(super) fn verify(
    store: &CompletionStore<'_>,
    ticket: Ulid,
    instance: &str,
    ticket_base: &str,
    code: &GithubCodeOrigin,
    check: &PublicationCheck<'_>,
    provider: impl FnOnce(&str, u64) -> Result<GithubRun, SerialCompletionError>,
) -> Result<PublicationEvidence, SerialCompletionError> {
    let invalid = || SerialCompletionError::Evidence;
    let (enabled, value, _) = authority_git(
        &code.root,
        &[
            "config",
            "--local",
            "--type=bool",
            "--get-all",
            "hotsheet.managedPublication",
        ],
    );
    let ticket_remote = matching_remote(store.repository, store.remote)?;
    if !enabled
        || value.trim() != "true"
        || matching_remote(&code.root, ORIGIN)? != code.origin
        || ticket_remote != matching_remote(store.repository, ORIGIN)?
    {
        return Err(SerialCompletionError::Binding);
    }
    if !valid_oid(check.code_marker)
        || check.repository_id == 0
        || check.run_id == 0
        || check.run_attempt == 0
    {
        return Err(invalid());
    }
    let code_names = [MAIN, CODE_OWNER];
    let code_refs = authority_refs(&code.root, ORIGIN, &code_names)?;
    let main = code_refs.get(MAIN).ok_or_else(invalid)?;
    let owner = code_refs.get(CODE_OWNER).ok_or_else(invalid)?;
    fetch_authority_commit(&code.root, ORIGIN, MAIN, main)?;
    fetch_authority_commit(&code.root, ORIGIN, CODE_OWNER, owner)?;
    if !ancestor(&code.root, check.code_marker, owner) {
        return Err(invalid());
    }
    let marker: CodeMarker = authority_marker(&code.root, check.code_marker)?;
    let published = marker.publication.ok_or_else(invalid)?;
    let binding = published.completion_intent;
    let source = &binding.source;
    let qualified = ProjectTicketRef::from_qualified(&binding.ticket).ok_or_else(invalid)?;
    if marker.version != 1
        || !marker_id(&marker.owner)
        || !marker_id(&marker.generation)
        || published.target != MAIN
        || !valid_oid(&published.head)
        || !ancestor(&code.root, &published.head, main)
        || !valid_oid(&binding.intent)
        || binding.operation != check.operation
        || qualified.native_id != ticket.to_string()
        || source.is_empty()
        || !source.iter().all(|oid| valid_oid(oid))
        || source.iter().collect::<BTreeSet<_>>().len() != source.len()
    {
        return Err(invalid());
    }
    let intent_ref = format!("refs/hotsheet/completion-intents/{}", check.operation);
    let ticket_names = [store.branch, intent_ref.as_str()];
    let ticket_refs = store.refs(&ticket_names)?;
    if ticket_refs.get(store.branch).map(String::as_str) != Some(ticket_base)
        || ticket_refs.get(&intent_ref) != Some(&binding.intent)
    {
        return Err(invalid());
    }
    let intent: IntentRecord = store.read_marker(&intent_ref, &binding.intent)?;
    let code_repository = format!("github.com:{}", check.repository_id);
    if intent.version != 1
        || intent.operation != check.operation
        || intent.ticket != binding.ticket
        || intent.store_instance != instance
        || intent.ticket_branch != store.branch
        || intent.code_repository != code_repository
        || intent.code_head != published.head
        || &intent.source != source
    {
        return Err(invalid());
    }
    let run = provider(&code.slug, check.run_id)?;
    if run.id != check.run_id
        || run.run_attempt != check.run_attempt
        || run.repository.id != check.repository_id
        || !run.repository.full_name.eq_ignore_ascii_case(&code.slug)
        || run.name != "CI"
        || !matches!(run.path.as_str(), WORKFLOW | WORKFLOW_MAIN)
        || run.event != "push"
        || run.status != "completed"
        || run.conclusion != "success"
        || run.head_branch != "main"
        || !valid_oid(&run.head_sha)
        || !ancestor(&code.root, &published.head, &run.head_sha)
        || !ancestor(&code.root, &run.head_sha, main)
        || matching_remote(&code.root, ORIGIN)? != code.origin
        || matching_remote(store.repository, store.remote)? != ticket_remote
        || authority_refs(&code.root, ORIGIN, &code_names)? != code_refs
        || store.refs(&ticket_names)? != ticket_refs
    {
        return Err(invalid());
    }
    Ok(PublicationEvidence {
        version: 1,
        operation: check.operation,
        ticket,
        store_instance: instance.to_owned(),
        ticket_branch: store.branch.to_owned(),
        ticket_base: ticket_base.to_owned(),
        code_repository,
        code_marker: check.code_marker.to_owned(),
        code_head: published.head,
        intent: binding.intent,
        gate: PublicationRun {
            run_id: run.id,
            attempt: run.run_attempt,
            head: run.head_sha,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::github_slug;

    #[test]
    fn hs2_ydf0p6_derives_the_provider_route_from_the_registered_public_github_origin() {
        for github in [
            "https://github.com/example/widget.git",
            "git@github.com:example/widget.git",
            "ssh://git@github.com/example/widget",
        ] {
            assert_eq!(github_slug(github).as_deref(), Some("example/widget"));
        }
        for other in [
            "https://alternate.example.test/example/widget",
            "http://github.com/example/widget",
            "https://github.com/example/widget/extra",
            "/tmp/example/widget.git",
            "https://github.com/example/widget?route=other",
        ] {
            assert_eq!(github_slug(other), None, "{other}");
        }
    }
}
