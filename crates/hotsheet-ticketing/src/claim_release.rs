//! Durable release evidence for automatic cleanup of shared ticket claims.

use hotsheet_model::{Timestamp, Ulid};
use serde::{Deserialize, Serialize};

use crate::gitref_cas::{self, Acquired, CasError, GitRefCas, RefMarker};
use crate::{FsStore, StoreError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ClaimAttempt {
    store: Ulid,
    ticket: Ulid,
    attempt: Ulid,
}

impl ClaimAttempt {
    pub(crate) fn new(
        store: &FsStore,
        ticket: Ulid,
        attempt: Ulid,
    ) -> Result<Option<Self>, StoreError> {
        store
            .metadata()?
            .instance_id
            .map(|instance| {
                let store = Ulid::from_string(&instance).map_err(|_| {
                    std::io::Error::other("invalid Git store instance for claim release")
                })?;
                Ok(Self {
                    store,
                    ticket,
                    attempt,
                })
            })
            .transpose()
    }

    fn refname(self) -> String {
        format!(
            "refs/hotsheet/ticket-claim-attempts/{}/{}/{}",
            self.store, self.ticket, self.attempt
        )
    }

    fn claim_ref(self) -> String {
        GitRefCas::ticket_ref(&self.ticket)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseReceipt {
    pub(crate) event: Ulid,
    pub(crate) released_at: Timestamp,
    marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum AttemptState {
    Admitted,
    Released(ReleaseReceipt),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct AttemptRecord {
    version: u8,
    identity: ClaimAttempt,
    state: AttemptState,
}

impl AttemptRecord {
    fn new(identity: ClaimAttempt, state: AttemptState) -> Self {
        Self {
            version: 1,
            identity,
            state,
        }
    }
}

fn read_record(
    cas: &GitRefCas,
    identity: ClaimAttempt,
) -> Result<Option<(String, AttemptRecord)>, CasError> {
    let name = identity.refname();
    // HS2-3M2CQN: a record rewritten or removed between listing and fetching is listed again.
    let Some((oid, message)) = cas.read_message(&name)? else {
        return Ok(None);
    };
    let record: AttemptRecord = serde_json::from_str(&message)
        .map_err(|_| CasError::Git("invalid ticket claim attempt record".into()))?;
    if record.version != 1
        || record.identity != identity
        || matches!(&record.state, AttemptState::Released(receipt)
            if receipt.released_at.instant().is_none()
                || !matches!(receipt.marker.len(), 40 | 64)
                || !receipt.marker.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
                || receipt.marker.bytes().all(|byte| byte == b'0'))
    {
        return Err(CasError::Git(
            "ticket claim attempt record does not match".into(),
        ));
    }
    Ok(Some((oid, record)))
}

enum PairedUpdate {
    Applied,
    Unsupported,
}

fn atomic_capability_refused(exit_code: Option<i32>, stdout: &[u8], stderr: &[u8]) -> bool {
    if exit_code != Some(128) || !stdout.is_empty() {
        return false;
    }
    let Ok(stderr) = std::str::from_utf8(stderr) else {
        return false;
    };
    let mut lines = stderr.lines();
    // send-pack aborts before sending updates. A local receive-pack may report
    // the resulting EOF on the same stderr after the capability diagnostic.
    lines.next() == Some("fatal: the receiving end does not support --atomic push")
        && matches!(
            lines.next(),
            None | Some("fatal: the remote end hung up unexpectedly")
        )
        && lines.next().is_none()
}

fn update_refs(
    cas: &GitRefCas,
    names: [&str; 2],
    previous: [Option<&str>; 2],
    next: [Option<&str>; 2],
) -> Result<PairedUpdate, CasError> {
    let remote = cas.remote();
    let urls = |args: &[&str]| cas.git(args).ok().map(|output| output.stdout_lossy());
    let fetch_urls = urls(&["remote", "get-url", "--all", remote]);
    let push_urls = urls(&["remote", "get-url", "--push", "--all", remote]);
    let single = fetch_urls
        .as_ref()
        .is_some_and(|fetch| fetch.lines().count() == 1 && Some(fetch) == push_urls.as_ref());
    if !single {
        return Ok(PairedUpdate::Unsupported);
    }

    let [claim, attempt] = names;
    let [old_claim, old_attempt] = std::array::from_fn(|index| previous[index].unwrap_or_default());
    let [new_claim, new_attempt] = std::array::from_fn(|index| next[index].unwrap_or_default());
    let output = match crate::git::run(
        crate::git::command_in(cas.repository())
            .env("LC_ALL", "C")
            .args([
                "push",
                "--atomic",
                "--no-follow-tags",
                &format!("--force-with-lease={claim}:{old_claim}"),
                &format!("--force-with-lease={attempt}:{old_attempt}"),
                remote,
                &format!("{new_claim}:{claim}"),
                &format!("{new_attempt}:{attempt}"),
            ]),
    ) {
        Ok(_) => return Ok(PairedUpdate::Applied),
        Err(crate::git::GitError::Spawn { source, .. }) => {
            return Err(CasError::Unreachable(source.to_string()));
        }
        Err(crate::git::GitError::Exit { output, .. }) => output,
    };
    if atomic_capability_refused(output.status.code(), &output.stdout, &output.stderr) {
        return Ok(PairedUpdate::Unsupported);
    }
    Err(CasError::Unreachable(
        "ticket claim mutation was not confirmed".into(),
    ))
}

pub(crate) enum TicketAcquisition {
    Claim(Acquired),
    Retired(ReleaseReceipt),
    Missing,
    Unconfirmed,
}

/// HS2-24GVA4: the first pause before observing again after an update another in-flight update
/// refused; it doubles with each attempt (25, 50, 100 and 200 ms at most).
const CONTENDED_UPDATE_BACKOFF: std::time::Duration = std::time::Duration::from_millis(25);

pub(crate) fn acquire(
    cas: &GitRefCas,
    identity: ClaimAttempt,
    mut marker: RefMarker,
    now: u64,
    can_admit: bool,
) -> Result<TicketAcquisition, CasError> {
    let claim_ref = identity.claim_ref();
    for attempt in 0..gitref_cas::ATTEMPTS {
        let current = cas.read(&claim_ref)?;
        if let Some((_, holder)) = &current
            && (holder.claim_id == marker.claim_id || holder.is_live(now))
        {
            if let Some(result) =
                cas.acquire_observed(&claim_ref, &mut marker, now, current.as_ref())?
            {
                return Ok(TicketAcquisition::Claim(result));
            }
            continue;
        }
        match read_record(cas, identity)? {
            Some((
                _,
                AttemptRecord {
                    state: AttemptState::Released(receipt),
                    ..
                },
            )) => {
                return Ok(TicketAcquisition::Retired(receipt));
            }
            Some(_) => return Ok(TicketAcquisition::Missing),
            None if !can_admit => return Ok(TicketAcquisition::Missing),
            None => {}
        }
        marker.fencing = current.as_ref().map_or(now.max(1), |(_, previous)| {
            previous.fencing.saturating_add(1).max(now)
        });
        let next = gitref_cas::marker_commit(cas.repository(), &marker, &[])?;
        let record = AttemptRecord::new(identity, AttemptState::Admitted);
        let admitted = gitref_cas::marker_commit(cas.repository(), &record, &[])?;
        let update = update_refs(
            cas,
            [&claim_ref, &identity.refname()],
            [current.as_ref().map(|(oid, _)| oid.as_str()), None],
            [Some(&next), Some(&admitted)],
        );
        let attempted = match update {
            Ok(PairedUpdate::Applied) => {
                return Ok(TicketAcquisition::Claim(Acquired::Won(marker)));
            }
            Ok(PairedUpdate::Unsupported) => false,
            Err(_) => true,
        };

        // Reobserve both refs after a refusal or uncertain response. Only a
        // definitive lack of paired support permits ordinary admission.
        let state = cas
            .read(&claim_ref)
            .and_then(|current| read_record(cas, identity).map(|record| (current, record)));
        let (next_current, next_record) = match state {
            Ok(state) => state,
            Err(_) if attempted => return Ok(TicketAcquisition::Unconfirmed),
            Err(error) => return Err(error),
        };
        if let Some((oid, confirmed)) = &next_current
            && oid == &next
            && next_record
                .as_ref()
                .is_some_and(|(oid, _)| oid == &admitted)
        {
            return Ok(TicketAcquisition::Claim(Acquired::Won(confirmed.clone())));
        }
        if attempted {
            // HS2-24GVA4: a refused update that left both refs exactly as they were changed
            // nothing. It met another update in flight, typically a second clone's claim of
            // the same ticket still holding the remote ref lock. Observe again shortly, when
            // that update has either landed (and its holder refuses this claim) or gone,
            // rather than reporting an unverifiable update.
            let unchanged = next_record.is_none()
                && current.as_ref().map(|(oid, _)| oid)
                    == next_current.as_ref().map(|(oid, _)| oid);
            if unchanged {
                std::thread::sleep(CONTENDED_UPDATE_BACKOFF * (1u32 << attempt));
                continue;
            }
            if let Some((_, holder)) = next_current
                && holder.claim_id != marker.claim_id
                && holder.is_live(now)
            {
                return Ok(TicketAcquisition::Claim(Acquired::Held(holder)));
            }
            if let Some((
                _,
                AttemptRecord {
                    state: AttemptState::Released(receipt),
                    ..
                },
            )) = next_record
            {
                return Ok(TicketAcquisition::Retired(receipt));
            }
            return Ok(TicketAcquisition::Unconfirmed);
        }
        if current != next_current || next_record.is_some() {
            continue;
        }
        if let Some(result) =
            cas.acquire_observed(&claim_ref, &mut marker, now, current.as_ref())?
        {
            return Ok(TicketAcquisition::Claim(result));
        }
    }
    Err(CasError::Git(
        "ticket claim kept changing; try again".into(),
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RemoteRelease {
    Confirmed(ReleaseReceipt),
    Reserved,
    Replaced,
    Unverified,
}

fn observed_release(
    cas: &GitRefCas,
    identity: ClaimAttempt,
    current: Option<&RefMarker>,
    owns: &impl Fn(&str) -> bool,
) -> Result<RemoteRelease, CasError> {
    if let Some(marker) = current {
        if marker.claim_id != identity.attempt.to_string() || !owns(&marker.worker) {
            return Ok(RemoteRelease::Replaced);
        }
        if marker
            .metadata
            .contains_key(gitref_cas::COMPLETION_RESERVATION_KEY)
        {
            return Ok(RemoteRelease::Reserved);
        }
        return Ok(RemoteRelease::Unverified);
    }
    match read_record(cas, identity)? {
        Some((
            _,
            AttemptRecord {
                state: AttemptState::Released(receipt),
                ..
            },
        )) => Ok(RemoteRelease::Confirmed(receipt)),
        _ => Ok(RemoteRelease::Unverified),
    }
}

pub(crate) fn recover(
    cas: &GitRefCas,
    identity: ClaimAttempt,
    owns: impl Fn(&str) -> bool,
) -> Result<RemoteRelease, CasError> {
    let current = cas.read(&identity.claim_ref())?;
    observed_release(
        cas,
        identity,
        current.as_ref().map(|(_, marker)| marker),
        &owns,
    )
}

pub(crate) fn release(
    cas: &GitRefCas,
    identity: ClaimAttempt,
    now: &Timestamp,
    owns: impl Fn(&str) -> bool,
) -> Result<RemoteRelease, CasError> {
    if now.instant().is_none() {
        return Ok(RemoteRelease::Unverified);
    }
    let claim_ref = identity.claim_ref();
    let current = cas.read(&claim_ref)?;
    let claim_oid = match current.as_ref() {
        Some((oid, marker))
            if marker.claim_id == identity.attempt.to_string()
                && owns(&marker.worker)
                && !marker
                    .metadata
                    .contains_key(gitref_cas::COMPLETION_RESERVATION_KEY) =>
        {
            oid
        }
        _ => return observed_release(cas, identity, current.as_ref().map(|(_, m)| m), &owns),
    };
    let old = read_record(cas, identity)?;
    if matches!(
        old,
        Some((
            _,
            AttemptRecord {
                state: AttemptState::Released(_),
                ..
            }
        ))
    ) {
        // An older writer can republish a retired attempt, but cannot make
        // that contradictory holder eligible for automated cleanup.
        return Ok(RemoteRelease::Unverified);
    }
    let receipt = ReleaseReceipt {
        event: Ulid::new(),
        released_at: now.clone(),
        marker: claim_oid.clone(),
    };
    let record = AttemptRecord::new(identity, AttemptState::Released(receipt));
    let parent = old.as_ref().map(|(oid, _)| oid.as_str());
    let retired =
        gitref_cas::marker_commit(cas.repository(), &record, &[parent.unwrap_or(claim_oid)])?;
    // The exact observed claim OID protects a concurrently admitted reservation
    // even when that reservation uses the same worker and attempt.
    if matches!(
        update_refs(
            cas,
            [&claim_ref, &identity.refname()],
            [Some(claim_oid), parent],
            [None, Some(&retired)],
        ),
        Ok(PairedUpdate::Unsupported)
    ) {
        return Ok(RemoteRelease::Unverified);
    }
    let current = cas.read(&claim_ref)?;
    observed_release(
        cas,
        identity,
        current.as_ref().map(|(_, marker)| marker),
        &owns,
    )
}

#[cfg(test)]
mod tests {
    use super::atomic_capability_refused;

    #[test]
    fn hs2_xkamkg_only_a_complete_capability_refusal_allows_ordinary_claims() {
        let capability = "fatal: the receiving end does not support --atomic push";
        let eof = "fatal: the remote end hung up unexpectedly";
        for stderr in [
            format!("{capability}\n"),
            format!("{capability}\n{eof}\n"),
            format!("{capability}\r\n{eof}\r\n"),
        ] {
            assert!(atomic_capability_refused(Some(128), b"", stderr.as_bytes()));
        }
        for stderr in [
            format!("{eof}\n"),
            format!("{eof}\n{capability}\n"),
            format!("remote: {capability}\nremote: {eof}\n"),
            format!("{capability}\n{eof}\nerror: failed to push some refs\n"),
            format!("{capability}\nerror: failed to push some refs\n"),
        ] {
            assert!(!atomic_capability_refused(
                Some(128),
                b"",
                stderr.as_bytes()
            ));
        }
        assert!(!atomic_capability_refused(
            Some(1),
            b"",
            capability.as_bytes()
        ));
        assert!(!atomic_capability_refused(
            Some(128),
            b"push status",
            capability.as_bytes()
        ));
    }
}
