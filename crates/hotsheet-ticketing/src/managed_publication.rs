//! Native verification of managed publication evidence and guarded owner handover.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use hotsheet_model::{ProjectTicketRef, Ulid};
use serde::{Deserialize, Deserializer, Serialize};

use super::{
    CompletionError, CompletionStore, PublicationEvidence, PublicationRun, SerialCompletionError,
    authority_git, authority_graph_git, authority_marker, authority_refs, fetch_authority_commit,
    single_matching_url, stdout, valid_oid,
};
use crate::checkouts::Checkout;

const MAIN: &str = "refs/heads/main";
const CODE_OWNER: &str = "refs/hotsheet/integration-owner";
const LOCAL_OWNER: &str = "refs/hotsheet/local-integration-owner";
const LOCAL_ACQUISITIONS: &str = "refs/hotsheet/local-completion-acquisitions";
const ORIGIN: &str = "origin";
const WORKFLOW: &str = ".github/workflows/ci.yml";
const WORKFLOW_MAIN: &str = ".github/workflows/ci.yml@refs/heads/main";
pub(super) const READY_HISTORY_LIMIT: usize = 64;

/// The code repository rooted in the registered checkout and its reviewed GitHub origin.
#[derive(Debug, Clone)]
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

    fn require_managed_origin(&self) -> Result<(), SerialCompletionError> {
        super::require_authority_history(&self.root)?;
        let value = stdout(authority_git(
            &self.root,
            &[
                "config",
                "--local",
                "--type=bool",
                "--get-all",
                "hotsheet.managedPublication",
            ],
        ));
        if value.is_none_or(|value| value.trim() != "true")
            || matching_remote(&self.root, ORIGIN)? != self.origin
        {
            return Err(SerialCompletionError::Binding);
        }
        Ok(())
    }

    /// Read the exact Git objects retained by local acquisition preparation.
    /// A prepared object can exist before any ticket or code owner changes.
    pub fn prepared_acquisition(
        &self,
        operation: Ulid,
    ) -> Result<CodeOwnerAcquisition, SerialCompletionError> {
        self.require_managed_origin()?;
        let anchor = format!("{LOCAL_ACQUISITIONS}/{operation}");
        let symbolic =
            crate::git::completed(crate::git::run(crate::git::command_in(&self.root).args([
                "symbolic-ref",
                "--quiet",
                "--no-recurse",
                &anchor,
            ])))
            .map_err(|_| SerialCompletionError::Evidence)?;
        if symbolic.status.code() != Some(1)
            || !symbolic.stdout.is_empty()
            || !symbolic.stderr.is_empty()
        {
            return Err(SerialCompletionError::Evidence);
        }
        let acquired = stdout(authority_git(
            &self.root,
            &["rev-parse", "--verify", &anchor],
        ))
        .ok_or(SerialCompletionError::Evidence)?;
        let oid = acquired.trim();
        let object = self.acquisition_object(oid)?;
        if object.owner != self.local_owner()? {
            return Err(SerialCompletionError::Evidence);
        }
        Ok(CodeOwnerAcquisition {
            operation,
            origin: self.origin.clone(),
            oid: oid.to_owned(),
            object,
        })
    }

    fn local_owner(&self) -> Result<String, SerialCompletionError> {
        let owner = stdout(authority_git(
            &self.root,
            &["cat-file", "blob", LOCAL_OWNER],
        ))
        .ok_or(SerialCompletionError::Evidence)?;
        let owner = owner.trim();
        if uuid_bits(owner).is_none() {
            return Err(SerialCompletionError::Evidence);
        }
        Ok(owner.to_owned())
    }

    fn owner_predecessor(&self, oid: &str) -> Result<Option<String>, SerialCompletionError> {
        let parents = stdout(authority_graph_git(
            &self.root,
            &["show", "-s", "--format=%P", oid],
        ))
        .ok_or(SerialCompletionError::Evidence)?;
        let parent = parents.trim();
        if !parent.is_empty() && !valid_oid(parent) {
            return Err(SerialCompletionError::Evidence);
        }
        Ok((!parent.is_empty()).then(|| parent.to_owned()))
    }

    fn acquisition_object(&self, oid: &str) -> Result<AcquisitionObject, SerialCompletionError> {
        if !valid_oid(oid) {
            return Err(SerialCompletionError::Evidence);
        }
        let kind = stdout(authority_git(&self.root, &["cat-file", "-t", oid]));
        if kind.is_none_or(|kind| kind.trim() != "commit") {
            return Err(SerialCompletionError::Evidence);
        }
        let marker: AcquisitionMarker = authority_marker(&self.root, oid)?;
        if marker.version != 1 || uuid_bits(&marker.owner).is_none() {
            return Err(SerialCompletionError::Evidence);
        }
        let generation = uuid_bits(&marker.generation).ok_or(SerialCompletionError::Evidence)?;
        Ok(AcquisitionObject {
            owner: marker.owner,
            predecessor: self.owner_predecessor(oid)?,
            epoch: Ulid::from(generation),
        })
    }

    /// Independently observe the exact prepared acquisition on code origin. This
    /// does not grant ticket-side authority or establish that a server ran a hook.
    pub fn confirm_acquisition(
        &self,
        expected: &CodeOwnerAcquisition,
    ) -> Result<(), SerialCompletionError> {
        self.require_managed_origin()?;
        let refs = authority_refs(&self.root, ORIGIN, &[CODE_OWNER])?;
        if refs.get(CODE_OWNER) != Some(&expected.oid)
            || self.prepared_acquisition(expected.operation)? != *expected
            || authority_refs(&self.root, ORIGIN, &[CODE_OWNER])? != refs
        {
            return Err(SerialCompletionError::Evidence);
        }
        Ok(())
    }

    pub(super) fn pair_prepared(
        &self,
        repository_id: u64,
        acquisition: &CodeOwnerAcquisition,
    ) -> Result<PairedOwnerBinding, SerialCompletionError> {
        if repository_id == 0 || self.prepared_acquisition(acquisition.operation)? != *acquisition {
            return Err(SerialCompletionError::Evidence);
        }
        Ok(PairedOwnerBinding {
            repository_id,
            slug: self.slug.to_ascii_lowercase(),
            code_branch: MAIN.to_owned(),
            operation: acquisition.operation,
            acquisition: acquisition.oid.clone(),
            object: acquisition.object.clone(),
            first_admission: None,
        })
    }

    pub(super) fn require_predecessor(
        &self,
        acquisition: &CodeOwnerAcquisition,
    ) -> Result<(), SerialCompletionError> {
        self.require_managed_origin()?;
        let refs = authority_refs(&self.root, ORIGIN, &[CODE_OWNER])?;
        if refs.get(CODE_OWNER).map(String::as_str) != acquisition.predecessor() {
            return Err(SerialCompletionError::Evidence);
        }
        self.require_managed_origin()
    }

    pub(super) fn paired_acquisition_is_current(
        &self,
        binding: &PairedOwnerBinding,
        repository_id: u64,
    ) -> Result<bool, SerialCompletionError> {
        self.require_reviewed_pair(binding, repository_id)?;
        let refs = authority_refs(&self.root, ORIGIN, &[CODE_OWNER])?;
        let current = refs.get(CODE_OWNER).map(String::as_str);
        if current == Some(binding.acquisition.as_str()) {
            return Ok(true);
        }
        if current == binding.object.predecessor.as_deref() {
            return Ok(false);
        }
        Err(SerialCompletionError::Evidence)
    }

    pub(super) fn publish_prepared_acquisition(
        &self,
        acquisition: &CodeOwnerAcquisition,
    ) -> Result<(), SerialCompletionError> {
        self.require_predecessor(acquisition)?;
        self.require_transfer_hook()?;
        if self.prepared_acquisition(acquisition.operation)? != *acquisition {
            return Err(SerialCompletionError::Evidence);
        }
        let previous = acquisition.predecessor();
        let zero = "0".repeat(acquisition.oid().len());
        let lease = format!(
            "--force-with-lease={CODE_OWNER}:{}",
            previous.unwrap_or_default()
        );
        let update = format!("{}:{CODE_OWNER}", acquisition.oid());
        let authorization = format!("{}:{}", previous.unwrap_or(&zero), acquisition.oid());
        super::require_authority_history(&self.root)?;
        let result = crate::git::run(
            crate::git::command_in(&self.root)
                .args([
                    "--no-replace-objects",
                    "push",
                    "--atomic",
                    "--no-follow-tags",
                    &lease,
                    "--",
                    &self.origin,
                    &update,
                ])
                .env_remove("HOTSHEET_MAIN_WINDOW_TOKEN")
                .env("HOTSHEET_PUBLICATION_CLAIM", authorization)
                .env("HOTSHEET_PAIRED_HANDOVER_ORIGIN", &self.origin),
        );
        if result.is_ok() {
            return Ok(());
        }
        // A transport failure can arrive after the exact code ref was accepted.
        self.confirm_acquisition(acquisition)
            .map_err(|_| CompletionError::RemoteUnconfirmed.into())
    }

    pub(super) fn require_transfer_hook(&self) -> Result<(), SerialCompletionError> {
        let hooks_path = stdout(authority_git(
            &self.root,
            &["config", "--path", "--get-all", "core.hooksPath"],
        ))
        .ok_or(SerialCompletionError::TransferHook)?;
        let hooks_path = Path::new(hooks_path.trim());
        let hooks = self.root.join(".githooks");
        if (hooks_path != Path::new(".githooks") && hooks_path != hooks)
            || !crate::git::is_executable_file(&hooks.join("pre-push"))
        {
            return Err(SerialCompletionError::TransferHook);
        }
        Ok(())
    }

    pub(super) fn recover_paired_acquisition(
        &self,
        binding: &PairedOwnerBinding,
        repository_id: u64,
    ) -> Result<(), SerialCompletionError> {
        self.require_reviewed_pair(binding, repository_id)?;
        let refs = authority_refs(&self.root, ORIGIN, &[CODE_OWNER])?;
        if refs.get(CODE_OWNER) != Some(&binding.acquisition) {
            // HS2-09V69C: the predecessor still in place means the code CAS never ran; any other
            // value is a conflicting owner. Both fail closed, but only the first is recoverable
            // by an operator, so they are reported apart.
            return Err(
                if refs.get(CODE_OWNER).map(String::as_str) == binding.object.predecessor.as_deref()
                {
                    SerialCompletionError::UnpublishedAcquisition
                } else {
                    SerialCompletionError::Evidence
                },
            );
        }
        fetch_authority_commit(&self.root, ORIGIN, CODE_OWNER, &binding.acquisition)?;
        if self.acquisition_object(&binding.acquisition)? != binding.object
            || authority_refs(&self.root, ORIGIN, &[CODE_OWNER])? != refs
        {
            return Err(SerialCompletionError::Evidence);
        }
        self.require_managed_origin()
    }

    pub(super) fn reviewed_first_owner_origin(&self) -> Result<&str, SerialCompletionError> {
        self.require_managed_origin()?;
        Ok(&self.origin)
    }

    pub(super) fn verify_first_owner_repository(
        &self,
        expected: u64,
        verify: impl FnOnce(&str) -> Result<GithubRepository, SerialCompletionError>,
    ) -> Result<(), SerialCompletionError> {
        self.require_managed_origin()?;
        let reviewed = verify(&self.slug)?;
        if expected == 0
            || reviewed.id != expected
            || !reviewed.full_name.eq_ignore_ascii_case(&self.slug)
        {
            return Err(SerialCompletionError::ProviderBinding);
        }
        self.require_managed_origin()
    }

    pub(super) fn require_first_owner_acquisition(
        &self,
        binding: &PairedOwnerBinding,
        repository_id: u64,
    ) -> Result<(), SerialCompletionError> {
        if self.local_owner()? != binding.object.owner {
            return Err(SerialCompletionError::Evidence);
        }
        self.recover_paired_acquisition(binding, repository_id)?;

        // The sealed Pending can recover when its local anchor is absent.
        // An extant conflicting, broken or symbolic anchor is evidence of a
        // different intent and must never be treated as absence.
        let anchor = format!("{LOCAL_ACQUISITIONS}/{}", binding.operation);
        let symbolic =
            crate::git::completed(crate::git::run(crate::git::command_in(&self.root).args([
                "symbolic-ref",
                "--quiet",
                "--no-recurse",
                &anchor,
            ])))
            .map_err(|_| SerialCompletionError::Evidence)?;
        // Listed cleanly: a successful run that printed no warning.
        let exact = authority_git(
            &self.root,
            &["for-each-ref", "--format=%(refname)", &anchor],
        )
        .ok()
        .filter(|listed| listed.stderr.is_empty())
        .map(|listed| listed.stdout_lossy());
        if symbolic.status.code() != Some(1)
            || !symbolic.stdout.is_empty()
            || !symbolic.stderr.is_empty()
        {
            return Err(SerialCompletionError::Evidence);
        }
        let exact = exact.ok_or(SerialCompletionError::Evidence)?;
        if !exact.is_empty() {
            if exact.trim_end() != anchor {
                return Err(SerialCompletionError::Evidence);
            }
            let local = self.prepared_acquisition(binding.operation)?;
            if local.oid != binding.acquisition || local.object != binding.object {
                return Err(SerialCompletionError::Evidence);
            }
        }
        if self.local_owner()? != binding.object.owner {
            return Err(SerialCompletionError::Evidence);
        }
        self.require_managed_origin()
    }

    pub(super) fn confirm_paired_history(
        &self,
        binding: &PairedOwnerBinding,
        repository_id: u64,
    ) -> Result<(), SerialCompletionError> {
        self.require_reviewed_pair(binding, repository_id)?;
        self.observe_paired_history(binding)?;
        Ok(())
    }

    fn require_reviewed_pair(
        &self,
        binding: &PairedOwnerBinding,
        repository_id: u64,
    ) -> Result<(), SerialCompletionError> {
        if binding.repository_id != repository_id {
            return Err(SerialCompletionError::Binding);
        }
        self.require_paired_origin(binding)
    }

    pub(super) fn observe_paired_owner(
        &self,
        binding: &PairedOwnerBinding,
    ) -> Result<ReadyCodeOwner, SerialCompletionError> {
        self.require_paired_origin(binding)?;
        if self.local_owner()? != binding.object.owner {
            return Err(SerialCompletionError::Evidence);
        }
        let current = self.observe_paired_history(binding)?;
        if self.local_owner()? != binding.object.owner {
            return Err(SerialCompletionError::Evidence);
        }
        Ok(current)
    }

    pub(super) fn require_paired_predecessor(
        &self,
        predecessor: &PairedOwnerBinding,
        successor: &PairedOwnerBinding,
    ) -> Result<(), SerialCompletionError> {
        if predecessor.repository_id != successor.repository_id
            || !predecessor.slug.eq_ignore_ascii_case(&successor.slug)
            || predecessor.code_branch != successor.code_branch
        {
            return Err(SerialCompletionError::Binding);
        }
        self.require_paired_origin(predecessor)?;
        let current = self.observe_paired_history(predecessor)?;
        if successor.object.predecessor.as_deref() != Some(&current.marker) {
            return Err(SerialCompletionError::Evidence);
        }
        Ok(())
    }

    fn require_paired_origin(
        &self,
        binding: &PairedOwnerBinding,
    ) -> Result<(), SerialCompletionError> {
        if !binding.slug.eq_ignore_ascii_case(&self.slug) {
            return Err(SerialCompletionError::Binding);
        }
        self.require_managed_origin()
    }

    fn observe_paired_history(
        &self,
        binding: &PairedOwnerBinding,
    ) -> Result<ReadyCodeOwner, SerialCompletionError> {
        let names = [CODE_OWNER, MAIN];
        let refs = authority_refs(&self.root, ORIGIN, &names)?;
        let marker = refs
            .get(CODE_OWNER)
            .ok_or(SerialCompletionError::Evidence)?;
        let head = refs.get(MAIN).map(String::as_str);
        fetch_authority_commit(&self.root, ORIGIN, CODE_OWNER, marker)?;
        if let Some(head) = head {
            fetch_authority_commit(&self.root, ORIGIN, MAIN, head)?;
        }
        self.require_ready_acquisition(binding, marker, head)?;
        if authority_refs(&self.root, ORIGIN, &names)? != refs {
            return Err(SerialCompletionError::Evidence);
        }
        self.require_managed_origin()?;
        Ok(ReadyCodeOwner {
            marker: marker.clone(),
            head: head.map(str::to_owned),
        })
    }

    pub(super) fn require_paired_publication(
        &self,
        binding: &PairedOwnerBinding,
        current: &ReadyCodeOwner,
        evidence: &PublicationEvidence,
    ) -> Result<(), SerialCompletionError> {
        if evidence.code_repository != format!("github.com:{}", binding.repository_id())
            || !ancestor(&self.root, &evidence.code_marker, &current.marker)
        {
            return Err(SerialCompletionError::Evidence);
        }
        let marker = self.ready_marker(&evidence.code_marker, &binding.object.owner)?;
        if !marker.publication.is_some_and(|publication| {
            publication.head == evidence.code_head
                && publication.completion_intent.is_some_and(|intent| {
                    intent.operation == evidence.operation && intent.intent == evidence.intent
                })
        }) {
            return Err(SerialCompletionError::Evidence);
        }
        self.require_ready_acquisition(binding, &evidence.code_marker, current.head.as_deref())
    }

    fn require_ready_acquisition(
        &self,
        binding: &PairedOwnerBinding,
        marker: &str,
        code_head: Option<&str>,
    ) -> Result<(), SerialCompletionError> {
        let mut current = marker.to_owned();
        let mut read_limit = READY_HISTORY_LIMIT;
        let mut read = 0;
        while read < read_limit {
            read += 1;
            let record = self.ready_marker(&current, &binding.object.owner)?;
            let Some(published) = record.publication else {
                if current == binding.acquisition
                    && self.acquisition_object(&current)? == binding.object
                {
                    return Ok(());
                }
                return Err(SerialCompletionError::Evidence);
            };
            if published.target != binding.code_branch
                || !valid_oid(&published.head)
                || !code_head.is_some_and(|head| ancestor(&self.root, &published.head, head))
            {
                return Err(SerialCompletionError::Evidence);
            }
            let parent = self
                .owner_predecessor(&current)?
                .ok_or(SerialCompletionError::Evidence)?;
            if let Some(acquisition) = published.acquisition {
                if acquisition != binding.acquisition {
                    return Err(SerialCompletionError::Evidence);
                }
                let previous = self.ready_marker(&parent, &binding.object.owner)?;
                if previous
                    .publication
                    .and_then(|publication| publication.acquisition)
                    .as_deref()
                    == Some(acquisition.as_str())
                {
                    // The guarded writer checks the pointer against the exact
                    // predecessor before each CAS. The referenced acquisition
                    // must still be a matching immutable ancestor.
                    self.owner_predecessor(&parent)?;
                    if ancestor(&self.root, &acquisition, &parent)
                        && self.acquisition_object(&acquisition)? == binding.object
                    {
                        return Ok(());
                    }
                    return Err(SerialCompletionError::Evidence);
                }
                if read == 1 {
                    // Permit the first pointer-bearing marker above a legacy chain.
                    read_limit += 1;
                }
            }
            current = parent;
        }
        Err(SerialCompletionError::ReadyHistoryLimit)
    }

    fn ready_marker(&self, oid: &str, owner: &str) -> Result<CodeMarker, SerialCompletionError> {
        let record: CodeMarker = authority_marker(&self.root, oid)?;
        if record.version != 1 || record.owner != owner || uuid_bits(&record.generation).is_none() {
            return Err(SerialCompletionError::Evidence);
        }
        Ok(record)
    }

    #[cfg(test)]
    pub(super) fn fixture(root: PathBuf) -> Self {
        Self::fixture_with_slug(root, "example/widget")
    }

    #[cfg(test)]
    pub(super) fn fixture_with_slug(root: PathBuf, slug: &str) -> Self {
        Self {
            origin: matching_remote(&root, ORIGIN).unwrap(),
            root,
            slug: slug.into(),
        }
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct ReadyCodeOwner {
    pub(super) marker: String,
    pub(super) head: Option<String>,
}

/// Exact local evidence, constructed from Git rather than a caller assertion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeOwnerAcquisition {
    operation: Ulid,
    origin: String,
    oid: String,
    object: AcquisitionObject,
}

impl CodeOwnerAcquisition {
    pub fn oid(&self) -> &str {
        &self.oid
    }

    pub fn predecessor(&self) -> Option<&str> {
        self.object.predecessor.as_deref()
    }

    pub fn epoch(&self) -> Ulid {
        self.object.epoch
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AcquisitionObject {
    owner: String,
    predecessor: Option<String>,
    epoch: Ulid,
}

/// Durable binding of one Pending ticket epoch. No local paths or credentials.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PairedOwnerBinding {
    repository_id: u64,
    slug: String,
    code_branch: String,
    pub(super) operation: Ulid,
    pub(super) acquisition: String,
    object: AcquisitionObject,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) first_admission: Option<super::first_owner::FirstOwnerSeal>,
}

impl PairedOwnerBinding {
    pub(super) fn repository_id(&self) -> u64 {
        self.repository_id
    }

    pub(super) fn valid_for(&self, identity: Ulid) -> bool {
        self.repository_id > 0
            && github_slug(&format!("https://github.com/{}", self.slug)).as_deref()
                == Some(self.slug.as_str())
            && self.code_branch == MAIN
            && self.object.epoch == identity
            && uuid_bits(&self.object.owner).is_some()
            && valid_oid(&self.acquisition)
            && self.object.predecessor.as_deref().is_none_or(valid_oid)
            && self
                .first_admission
                .as_ref()
                .is_none_or(super::first_owner::FirstOwnerSeal::valid)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AcquisitionMarker {
    version: u8,
    owner: String,
    generation: String,
    #[serde(rename = "publication")]
    _publication: (),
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

/// A fresh publication checked against the reviewed remote Git refs and exact CI run.
/// Only the verifier can construct it. Receipt data alone cannot admit a new write.
#[derive(Debug, Clone)]
pub struct VerifiedPublication {
    code: GithubCodeOrigin,
    main: String,
    evidence: PublicationEvidence,
}

impl VerifiedPublication {
    pub fn evidence(&self) -> &PublicationEvidence {
        &self.evidence
    }

    /// Require the shipping commit and its CI head in the same canonical main
    /// history just verified. A changed tip requires a new proof.
    pub(super) fn check_remote_commits(
        self,
        checkout_root: &str,
    ) -> Result<PublicationEvidence, SerialCompletionError> {
        self.code.require_checkout_root(checkout_root)?;
        self.code.require_managed_origin()?;
        let current = authority_refs(&self.code.root, ORIGIN, &[MAIN])?;
        let run_head = &self.evidence.gate.head;
        if current.get(MAIN) != Some(&self.main)
            || !ancestor(&self.code.root, &self.evidence.code_head, run_head)
            || !ancestor(&self.code.root, run_head, &self.main)
        {
            return Err(SerialCompletionError::Evidence);
        }
        Ok(self.evidence)
    }
}

/// The repository identity read through the authenticated reviewed GitHub route.
#[derive(Deserialize)]
pub struct GithubRepository {
    id: u64,
    full_name: String,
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
    #[serde(default, deserialize_with = "present_acquisition")]
    acquisition: Option<String>,
    #[serde(default, deserialize_with = "present_intent")]
    completion_intent: Option<IntentBinding>,
}

fn present_acquisition<'de, D: Deserializer<'de>>(value: D) -> Result<Option<String>, D::Error> {
    let oid = String::deserialize(value)?;
    if !valid_oid(&oid) {
        return Err(serde::de::Error::custom("invalid publication acquisition"));
    }
    Ok(Some(oid))
}

fn present_intent<'de, D: Deserializer<'de>>(value: D) -> Result<Option<IntentBinding>, D::Error> {
    IntentBinding::deserialize(value).map(Some)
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

pub(super) fn matching_remote(
    repository: &Path,
    remote: &str,
) -> Result<String, SerialCompletionError> {
    if remote.is_empty() || remote.starts_with('-') {
        return Err(SerialCompletionError::Binding);
    }
    let fetch = stdout(authority_git(
        repository,
        &["remote", "get-url", "--all", remote],
    ));
    let push = stdout(authority_git(
        repository,
        &["remote", "get-url", "--push", "--all", remote],
    ));
    single_matching_url(fetch, push)
        .map(|url| url.trim_end().to_owned())
        .ok_or(SerialCompletionError::Binding)
}

fn ancestor(repository: &Path, older: &str, newer: &str) -> bool {
    authority_graph_git(repository, &["merge-base", "--is-ancestor", older, newer]).is_ok()
}

fn marker_id(value: &str) -> bool {
    value.split('-').map(str::len).eq([8, 4, 4, 4, 12])
        && value
            .bytes()
            .all(|byte| byte == b'-' || byte.is_ascii_hexdigit())
}

fn uuid_bits(value: &str) -> Option<u128> {
    if !marker_id(value) || value.bytes().any(|byte| byte.is_ascii_uppercase()) {
        return None;
    }
    u128::from_str_radix(&value.replace('-', ""), 16).ok()
}

pub(super) fn verify(
    store: &CompletionStore<'_>,
    ticket: Ulid,
    instance: &str,
    ticket_base: &str,
    code: &GithubCodeOrigin,
    check: &PublicationCheck<'_>,
    provider: impl FnOnce(&str, u64) -> Result<GithubRun, SerialCompletionError>,
) -> Result<VerifiedPublication, SerialCompletionError> {
    let invalid = || SerialCompletionError::Evidence;
    code.require_managed_origin()?;
    let ticket_remote = matching_remote(store.repository, store.remote)?;
    if ticket_remote != matching_remote(store.repository, ORIGIN)? {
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
    let binding = published.completion_intent.ok_or_else(invalid)?;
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
        // HS2-WKEN4X: main's full CI run is dispatched by the `CI quick` cadence job.
        || !matches!(run.event.as_str(), "push" | "workflow_dispatch")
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
    let evidence = PublicationEvidence {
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
    };
    Ok(VerifiedPublication {
        code: code.clone(),
        main: main.clone(),
        evidence,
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
