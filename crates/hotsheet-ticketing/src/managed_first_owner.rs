//! HS2-12BEFV: adopt an already published code acquisition for the first
//! paired ticket owner. This path can write only the ticket owner ref.
use sha2::{Digest, Sha256};

use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct FirstOwnerSeal {
    ticket: Ulid,
    store: String,
    ticket_origin: String,
    code_origin: String,
}

impl FirstOwnerSeal {
    pub(super) fn valid(&self) -> bool {
        !self.store.is_empty()
            && self.store.len() <= 128
            && [&self.ticket_origin, &self.code_origin]
                .iter()
                .all(|digest| {
                    digest.len() == 64
                        && digest
                            .bytes()
                            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
                })
    }
}

fn first_git_url(
    output: std::io::Result<std::process::Output>,
) -> Result<String, SerialCompletionError> {
    let output = output.map_err(|_| SerialCompletionError::Binding)?;
    if !output.status.success() || !output.stderr.is_empty() {
        return Err(SerialCompletionError::Binding);
    }
    let url = std::str::from_utf8(&output.stdout)
        .ok()
        .and_then(|stdout| stdout.strip_suffix('\n'))
        .filter(|url| !url.is_empty() && !url.contains(['\n', '\r', '\0']))
        .ok_or(SerialCompletionError::Binding)?;
    Ok(url.to_owned())
}

fn first_ticket_origin_fingerprint(ticket_origin: &str) -> Result<String, SerialCompletionError> {
    // A relative local URL would name different destinations in a new
    // checkout even if its spelling and resulting digest were identical.
    let network = url::Url::parse(ticket_origin).is_ok_and(|url| url.host_str().is_some());
    let scp = ticket_origin.split_once(':').is_some_and(|(host, path)| {
        host.split_once('@')
            .is_some_and(|(user, host)| !user.is_empty() && !host.is_empty() && !host.contains('/'))
            && !path.is_empty()
    });
    if !Path::new(ticket_origin).is_absolute() && !network && !scp {
        return Err(SerialCompletionError::Binding);
    }
    Ok(format!("{:x}", Sha256::digest(ticket_origin)))
}

impl CompletionStore<'_> {
    pub(super) fn capture_first_ticket_origin(
        &self,
        reviewed: &str,
    ) -> Result<crate::sync_managed::RemoteSnapshot, SerialCompletionError> {
        let exact = self.exact_first_ticket_endpoint()?;
        let origin = self.pin_reviewed_ticket_endpoint(&exact, reviewed)?;
        self.require_first_ticket_origin(reviewed)?;
        Ok(origin)
    }

    pub(super) fn pin_reviewed_ticket_endpoint(
        &self,
        captured: &str,
        reviewed: &str,
    ) -> Result<crate::sync_managed::RemoteSnapshot, SerialCompletionError> {
        if first_ticket_origin_fingerprint(captured)? != reviewed {
            return Err(SerialCompletionError::Binding);
        }
        let origin = crate::sync_managed::remote_snapshot(self.repository)
            .map_err(|_| SerialCompletionError::Binding)?
            .pin_endpoint(captured);
        let pinned = self.with_first_origin(&origin);
        if first_git_url(
            pinned
                .authority_command()
                .args(["ls-remote", "--get-url", pinned.remote_name()])
                .output(),
        )? != captured
        {
            return Err(SerialCompletionError::Binding);
        }
        Ok(origin)
    }

    fn exact_first_ticket_endpoint(&self) -> Result<String, SerialCompletionError> {
        require_authority_history(self.repository)?;
        let resolve = |remote: &str, push: bool| {
            let mut command = crate::git::command_in(self.repository);
            command.args(["--no-replace-objects", "remote", "get-url", "--all"]);
            if push {
                command.arg("--push");
            }
            first_git_url(command.arg(remote).output())
        };
        let endpoint = resolve("origin", false)?;
        if resolve("origin", true)? != endpoint
            || (self.remote != "origin"
                && (resolve(self.remote, false)? != endpoint
                    || resolve(self.remote, true)? != endpoint))
        {
            return Err(SerialCompletionError::Binding);
        }
        Ok(endpoint)
    }

    pub(super) fn with_first_origin<'snapshot>(
        &'snapshot self,
        origin: &'snapshot crate::sync_managed::RemoteSnapshot,
    ) -> CompletionStore<'snapshot> {
        CompletionStore {
            repository: self.repository,
            remote: self.remote,
            branch: self.branch,
            first_origin: Some(origin),
        }
    }

    pub(super) fn require_first_canonical_branch(&self) -> Result<(), SerialCompletionError> {
        if self.first_origin.is_none() {
            return Err(SerialCompletionError::Binding);
        }
        let local = stdout(self.graph_git(&["symbolic-ref", "--quiet", "HEAD"]))
            .ok_or(SerialCompletionError::Binding)?;
        let local = local.trim_end();
        let tracking = stdout(self.graph_git(&[
            "for-each-ref",
            "--format=%(refname)%00%(upstream)%00%(upstream:remotename)%00%(upstream:remoteref)",
            local,
        ]))
        .ok_or(SerialCompletionError::Binding)?;
        let parts: Vec<_> = tracking.trim_end().split('\0').collect();
        let [resolved, tracking_ref, "origin", branch] = parts.as_slice() else {
            return Err(SerialCompletionError::Binding);
        };
        if *resolved != local || tracking_ref.is_empty() || *branch != self.branch {
            return Err(SerialCompletionError::Binding);
        }

        // The owner reference is store-global. A local sibling tracking its
        // own origin branch must not adopt a separate first owner.
        let head = stdout(self.git(&["ls-remote", "--symref", self.remote_name(), "HEAD"]))
            .ok_or(SerialCompletionError::Binding)?;
        let mut lines = head.lines();
        let expected = format!("ref: {}\tHEAD", self.branch);
        let head_oid = lines
            .next()
            .filter(|line| *line == expected)
            .and_then(|_| lines.next().and_then(|line| line.strip_suffix("\tHEAD")));
        if !head_oid.is_some_and(valid_oid) || lines.next().is_some() {
            return Err(SerialCompletionError::Binding);
        }
        Ok(())
    }

    pub(super) fn adopt_first_owner(
        &self,
        code: &GithubCodeOrigin,
        repository_id: u64,
        operation: Ulid,
        ticket: Ulid,
        store: &str,
        reviewed_ticket_origin: &str,
    ) -> Result<String, SerialCompletionError> {
        self.require_first_canonical_branch()?;
        let seal = self.first_owner_seal(code, ticket, store)?;
        if seal.ticket_origin != reviewed_ticket_origin {
            return Err(SerialCompletionError::Binding);
        }
        let current = match self.refs(&[OWNER_REF])?.remove(OWNER_REF) {
            Some(current) => current,
            None => self.begin_first_owner(code, repository_id, operation, &seal)?,
        };
        let owner = self.read_first_owner(&current, operation, &seal)?;
        let binding = owner.paired.as_ref().ok_or(CompletionError::OwnerChanged)?;
        self.check_first_owner(code, repository_id, &current, binding, &seal)?;
        self.require_no_completion_history()?;
        match owner.state {
            OwnerState::Ready => {
                self.confirm_first_ready(code, repository_id, operation, &current, binding, &seal)
            }
            OwnerState::Pending => {
                self.require_first_root(&current)?;
                let ready = self.marker(&owner.clone().advance(OwnerState::Ready), &[&current])?;
                self.check_first_owner(code, repository_id, &current, binding, &seal)?;
                let pushed = self.push(&[RefUpdate::change(OWNER_REF, &current, &ready)]);
                // A failed acknowledgement can still leave this exact Ready
                // current. Re-read its parent and both remotes before success.
                if self.require_owner_marker(&ready).is_err() {
                    return Err(pushed
                        .err()
                        .unwrap_or(CompletionError::RemoteUnconfirmed)
                        .into());
                }
                self.confirm_first_ready(code, repository_id, operation, &ready, binding, &seal)
            }
            OwnerState::Reserved(_) => Err(CompletionError::OwnerBusy.into()),
        }
    }

    pub(super) fn require_first_ticket_origin(
        &self,
        reviewed: &str,
    ) -> Result<(), SerialCompletionError> {
        if self.first_ticket_origin()? != reviewed {
            return Err(SerialCompletionError::Binding);
        }
        Ok(())
    }

    pub(super) fn first_ticket_origin(&self) -> Result<String, SerialCompletionError> {
        first_ticket_origin_fingerprint(&self.exact_first_ticket_endpoint()?)
    }

    pub(super) fn first_owner_seal(
        &self,
        code: &GithubCodeOrigin,
        ticket: Ulid,
        store: &str,
    ) -> Result<FirstOwnerSeal, SerialCompletionError> {
        let seal = FirstOwnerSeal {
            ticket,
            store: store.to_owned(),
            ticket_origin: self.first_ticket_origin()?,
            code_origin: format!("{:x}", Sha256::digest(code.reviewed_first_owner_origin()?)),
        };
        if !seal.valid() {
            return Err(SerialCompletionError::Binding);
        }
        Ok(seal)
    }

    pub(super) fn begin_first_owner(
        &self,
        code: &GithubCodeOrigin,
        repository_id: u64,
        operation: Ulid,
        seal: &FirstOwnerSeal,
    ) -> Result<String, SerialCompletionError> {
        self.require_first_canonical_branch()?;
        let acquisition = code.prepared_acquisition(operation)?;
        let mut binding = code.pair_prepared(repository_id, &acquisition)?;
        binding.first_admission = Some(seal.clone());
        self.require_no_completion_history()?;
        code.require_first_owner_acquisition(&binding, repository_id)?;
        if self.first_owner_seal(code, seal.ticket, &seal.store)? != *seal {
            return Err(SerialCompletionError::Binding);
        }
        let owner = Owner {
            version: PAIRED_OWNER_VERSION,
            paired: Some(binding.clone()),
            ..Owner::new(self.branch, acquisition.epoch(), OwnerState::Pending)
        };
        let next = self.marker(&owner, &[])?;
        self.require_first_canonical_branch()?;
        let pushed = self.push(&[RefUpdate::create(OWNER_REF, &next)]);
        let current = self
            .refs(&[OWNER_REF])?
            .remove(OWNER_REF)
            .ok_or_else(|| pushed.err().unwrap_or(CompletionError::RemoteUnconfirmed))?;
        // Confirm only the same immutable proposal, including when a
        // cooperating exact retry already advanced it after our CAS.
        let observed = self.read_first_owner(&current, operation, seal)?;
        if observed.paired.as_ref() != Some(&binding) {
            return Err(CompletionError::OperationConflict.into());
        }
        self.check_first_owner(code, repository_id, &current, &binding, seal)?;
        Ok(current)
    }

    fn read_first_owner(
        &self,
        marker: &str,
        operation: Ulid,
        seal: &FirstOwnerSeal,
    ) -> Result<Owner, SerialCompletionError> {
        let owner = self.read_owner(marker)?;
        if matches!(owner.state, OwnerState::Reserved(_)) {
            return Err(CompletionError::OwnerBusy.into());
        }
        let binding = owner.paired.as_ref().ok_or(CompletionError::OwnerChanged)?;
        if binding.operation != operation || binding.first_admission.as_ref() != Some(seal) {
            return Err(CompletionError::OperationConflict.into());
        }
        Ok(owner)
    }

    fn check_first_owner(
        &self,
        code: &GithubCodeOrigin,
        repository_id: u64,
        marker: &str,
        binding: &publication::PairedOwnerBinding,
        seal: &FirstOwnerSeal,
    ) -> Result<(), SerialCompletionError> {
        code.require_first_owner_acquisition(binding, repository_id)?;
        if self.first_owner_seal(code, seal.ticket, &seal.store)? != *seal {
            return Err(SerialCompletionError::Binding);
        }
        self.require_first_canonical_branch()?;
        self.require_owner_marker(marker)?;
        Ok(())
    }

    fn confirm_first_ready(
        &self,
        code: &GithubCodeOrigin,
        repository_id: u64,
        operation: Ulid,
        ready: &str,
        binding: &publication::PairedOwnerBinding,
        seal: &FirstOwnerSeal,
    ) -> Result<String, SerialCompletionError> {
        let owner = self.read_first_owner(ready, operation, seal)?;
        if owner.state != OwnerState::Ready || owner.paired.as_ref() != Some(binding) {
            return Err(CompletionError::OwnerChanged.into());
        }
        let parents = stdout(self.graph_git(&["show", "-s", "--format=%P", ready]))
            .ok_or(CompletionError::OwnerChanged)?;
        let pending = parents.trim();
        if !valid_oid(pending) {
            return Err(CompletionError::OwnerChanged.into());
        }
        let predecessor = self.read_first_owner(pending, operation, seal)?;
        if predecessor.state != OwnerState::Pending
            || predecessor.identity != owner.identity
            || predecessor.paired != owner.paired
        {
            return Err(CompletionError::OwnerChanged.into());
        }
        self.require_first_root(pending)?;
        self.check_first_owner(code, repository_id, ready, binding, seal)?;
        Ok(ready.to_owned())
    }

    fn require_first_root(&self, marker: &str) -> Result<(), CompletionError> {
        let parents = stdout(self.graph_git(&["show", "-s", "--format=%P", marker]));
        if parents.is_none_or(|parents| !parents.trim().is_empty()) {
            return Err(CompletionError::OwnerChanged);
        }
        Ok(())
    }

    /// A missing owner with surviving completion artifacts is inconsistent,
    /// not a new store. Git exit status 2 is the only proven no-match result.
    fn require_no_completion_history(&self) -> Result<(), CompletionError> {
        let history = require_authority_history(self.repository)?;
        let output = self
            .authority_command()
            .args([
                "ls-remote",
                "--exit-code",
                "--refs",
                self.remote_name(),
                "refs/hotsheet/completion-reservations/*",
                "refs/hotsheet/completion-receipts/*",
            ])
            .output()
            .map_err(|_| CompletionError::RemoteUnconfirmed)?;
        if !crate::git::has_complete_managed_history(&history) {
            return Err(CompletionError::IncompleteHistory);
        }
        match output.status.code() {
            Some(2) if output.stdout.is_empty() && output.stderr.is_empty() => Ok(()),
            Some(0) if !output.stdout.is_empty() => Err(CompletionError::OwnerBusy),
            _ => Err(CompletionError::RemoteUnconfirmed),
        }
    }
}
