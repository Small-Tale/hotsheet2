//! HS2-HPP3GV: publish only group entries when the checkout cannot push its HEAD.

use std::collections::{BTreeMap, BTreeSet};

use super::*;

type Entries = BTreeMap<String, String>;
type Changes = BTreeMap<String, Option<String>>;

#[derive(Default, Deserialize, Eq, PartialEq, Serialize)]
struct Receipt {
    published: String,
    entries: Acknowledgements,
}

type Receipts = BTreeMap<String, Receipt>;
type Acknowledgements = BTreeMap<String, Acknowledgement>;

#[derive(Deserialize, Eq, PartialEq, Serialize)]
struct Acknowledgement {
    local: Option<String>,
    upstream: Option<String>,
}

fn failed(detail: impl Into<String>) -> RegistrySyncStatus {
    RegistrySyncStatus::new(RegistrySyncState::Failed, detail)
}

fn blocked(detail: impl Into<String>) -> RegistrySyncStatus {
    RegistrySyncStatus::new(RegistrySyncState::Blocked, detail)
}

fn receipt_path(root: &Path) -> Option<PathBuf> {
    let git_dir = stdout(root, &["rev-parse", "--absolute-git-dir"])?;
    Some(Path::new(git_dir.trim()).join("hotsheet-group-publish.json"))
}

fn load_receipts(path: &Path) -> Result<Receipts, RegistrySyncStatus> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
            failed(format!(
                "could not read group publication receipts: {error}"
            ))
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Receipts::new()),
        Err(error) => Err(failed(format!(
            "could not read group publication receipts: {error}"
        ))),
    }
}

fn save_receipts(path: &Path, receipts: &Receipts) -> Result<(), RegistrySyncStatus> {
    let bytes = serde_json::to_vec(receipts).map_err(|error| {
        failed(format!(
            "could not encode group publication receipts: {error}"
        ))
    })?;
    crate::store::write_file_atomically(path, &bytes)
        .map_err(|error| failed(format!("could not record group publication: {error}")))
}

fn ancestor(root: &Path, older: &str, newer: &str) -> bool {
    succeeds(root, &["merge-base", "--is-ancestor", older, newer])
}

fn needs_projection(checkout: &Checkout, upstream: &Upstream, remembered: bool) -> bool {
    if remembered
        || pending_removals(&checkout.root, upstream).map_or(true, |entries| !entries.is_empty())
    {
        return true;
    }
    if !succeeds(
        &checkout.root,
        &["rev-parse", "--verify", &upstream.tracking],
    ) {
        return false;
    }
    let range = format!("{}..HEAD", upstream.tracking);
    if !ancestor(&checkout.root, &upstream.tracking, "HEAD") {
        return true;
    }
    let paths = stdout(
        &checkout.root,
        &["log", "--format=", "--name-only", "--no-renames", &range],
    );
    let merges = stdout(&checkout.root, &["rev-list", "--merges", &range]);
    !paths.is_some_and(|paths| checkout.only_registry_paths(&paths))
        || !merges.is_some_and(|merges| merges.trim().is_empty())
}

/// Keep the usual registry commit when this branch can publish that commit directly.
/// Otherwise create a new group-only commit on the actual upstream without checking
/// out that branch or staging against the user's index.
pub(super) fn publish(
    checkout: &Checkout,
    message: &str,
    fetched: Option<bool>,
    upstream_moved: bool,
) -> Option<RegistrySyncStatus> {
    let upstream = checkout.upstream()?;
    let receipt_path = receipt_path(&checkout.root)?;
    let key = upstream.scope();
    let saved = match load_receipts(&receipt_path) {
        Ok(saved) => saved,
        Err(status) => return Some(status),
    };
    if !upstream_moved && !needs_projection(checkout, &upstream, saved.contains_key(&key)) {
        return None;
    }
    Some(
        publish_projection(checkout, &upstream, message, &receipt_path, key, fetched)
            .unwrap_or_else(|status| status),
    )
}

fn publish_projection(
    checkout: &Checkout,
    upstream: &Upstream,
    message: &str,
    receipt_path: &Path,
    key: String,
    fetched: Option<bool>,
) -> Result<RegistrySyncStatus, RegistrySyncStatus> {
    // The alternate index never locks the checkout's index. Serialize only the
    // publication receipt in this worktree so a slow remote cannot hold up store writes.
    let lock = fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(receipt_path.with_extension("lock"))
        .map_err(|error| failed(error.to_string()))?;
    let _lock = crate::FileLock::acquire(lock).map_err(|error| failed(error.to_string()))?;
    let mut receipts = load_receipts(receipt_path)?;
    let local_head = rev(&checkout.root, "HEAD")?;
    if !head_matches(checkout, upstream, &local_head) {
        return Err(checkout_moved());
    }
    for attempt in 0..=PUSH_RACE_RETRIES {
        let fresh = if attempt == 0 {
            fetched.unwrap_or_else(|| checkout.fetch(upstream))
        } else {
            checkout.fetch(upstream)
        };
        let parent = rev(&checkout.root, &upstream.tracking)?;
        let base =
            stdout(&checkout.root, &["merge-base", &local_head, &parent]).ok_or_else(|| {
                blocked("the checkout and upstream have no shared group registry history")
            })?;
        let entries = |rev| {
            checkout
                .read_entries_at(rev)
                .ok_or_else(|| failed("could not read group registry history for publication"))
        };
        let base_entries = entries(base.trim())?;
        let head_entries = entries(&local_head)?;
        let remote_entries = entries(&parent)?;
        let receipt = receipts.get(&key);
        if receipt.is_some_and(|receipt| !ancestor(&checkout.root, &receipt.published, &parent)) {
            return Err(blocked(
                "the upstream no longer contains a published group update",
            ));
        }
        let pending = pending_removals(&checkout.root, upstream)
            .map_err(|error| failed(format!("could not read pending group deletions: {error}")))?;
        let observed = observe(checkout, &base_entries, &head_entries, &pending, receipt)?;
        let (changes, acknowledgement) = plan(
            checkout,
            History {
                base: &base_entries,
                head: &head_entries,
                remote: &remote_entries,
                tip: &parent,
            },
            observed,
            &pending,
            receipt,
        )?;
        let changed = !changes.is_empty();
        let published = if changed {
            if !fresh {
                return Err(failed(
                    "could not fetch the upstream branch to publish group changes",
                ));
            }
            let commit = build_commit(checkout, &parent, message, &changes)?;
            if !head_matches(checkout, upstream, &local_head) {
                return Err(checkout_moved());
            }
            match push(checkout, upstream, &commit)? {
                Push::Published => commit,
                Push::Moved if attempt < PUSH_RACE_RETRIES => continue,
                Push::Moved => {
                    return Err(blocked("the upstream kept moving during group publication"));
                }
            }
        } else {
            parent
        };
        if fresh && !pending.is_empty() {
            clear_removals(&checkout.root, upstream, |id, current| {
                pending.get(id) == Some(current)
                    && (changes.get(id) == Some(&None) || !remote_entries.contains_key(id))
            })
            .map_err(|error| {
                failed(format!(
                    "could not acknowledge the published group deletion: {error}"
                ))
            })?;
        }
        let next = (!acknowledgement.is_empty()).then_some(Receipt {
            published,
            entries: acknowledgement,
        });
        if receipts.get(&key) != next.as_ref() {
            match next {
                Some(receipt) => receipts.insert(key, receipt),
                None => receipts.remove(&key),
            };
            save_receipts(receipt_path, &receipts)?;
        }
        if fresh && (changed || fetched.is_none()) {
            checkout.refresh_overlay(upstream);
        }
        let mut status = RegistrySyncStatus::new(
            RegistrySyncState::Synced,
            if changed {
                "published a group-only commit"
            } else {
                "the group registry is published"
            },
        );
        status.committed = changed;
        return Ok(status);
    }
    Err(blocked("the upstream kept moving during group publication"))
}

fn head_matches(checkout: &Checkout, upstream: &Upstream, expected: &str) -> bool {
    Checkout::open(checkout.kind, &checkout.root).is_ok()
        && checkout
            .upstream()
            .is_some_and(|active| active.scope() == upstream.scope())
        && rev(&checkout.root, "HEAD").is_ok_and(|head| head == expected)
}

fn checkout_moved() -> RegistrySyncStatus {
    RegistrySyncStatus::new(
        RegistrySyncState::Waiting,
        "the checkout changed during group publication; the next sync will retry",
    )
}

fn rev(root: &Path, reference: &str) -> Result<String, RegistrySyncStatus> {
    stdout(root, &["rev-parse", "--verify", reference])
        .map(|sha| sha.trim().to_owned())
        .ok_or_else(|| failed("could not resolve the upstream branch for group publication"))
}

fn changed_id(path: &str) -> Option<String> {
    Path::new(path)
        .file_name()?
        .to_str()?
        .strip_suffix(".json")
        .filter(|id| is_group_id(id))
        .map(str::to_owned)
}

fn observe(
    checkout: &Checkout,
    base: &Entries,
    head: &Entries,
    removals: &PendingRemovals,
    receipt: Option<&Receipt>,
) -> Result<Changes, RegistrySyncStatus> {
    let edited = checkout
        .changed_paths()
        .iter()
        .filter_map(|path| changed_id(path))
        .collect::<BTreeSet<_>>();
    let mut ids = base
        .keys()
        .chain(head.keys())
        .filter(|id| base.get(*id) != head.get(*id))
        .cloned()
        .collect::<BTreeSet<_>>();
    ids.extend(edited.iter().cloned());
    ids.extend(removals.keys().cloned());
    if let Some(receipt) = receipt {
        ids.extend(receipt.entries.keys().cloned());
    }
    ids.into_iter()
        .map(|id| {
            let value = if edited.contains(&id) {
                working_blob(&checkout.root, &id, true)?
            } else {
                head.get(&id).cloned()
            };
            Ok((id, value))
        })
        .collect()
}

fn working_blob(root: &Path, id: &str, write: bool) -> Result<Option<String>, RegistrySyncStatus> {
    let relative = format!("{GROUP_REGISTRY_DIR}/{id}.json");
    match fs::symlink_metadata(root.join(&relative)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Ok(metadata) if metadata.is_file() => {}
        _ => return Err(failed(format!("could not read group entry {id}"))),
    }
    let mut args = vec!["hash-object"];
    if write {
        args.push("-w");
    }
    args.extend(["--path", &relative, "--", &relative]);
    stdout(root, &args)
        .map(|sha| Some(sha.trim().to_owned()))
        .ok_or_else(|| failed(format!("could not snapshot group entry {id}")))
}

struct History<'a> {
    base: &'a Entries,
    head: &'a Entries,
    remote: &'a Entries,
    tip: &'a str,
}

fn removal_still_matches(
    root: &Path,
    history: &History<'_>,
    id: &str,
    removal: &PendingRemoval,
) -> bool {
    let Some(remote) = history.remote.get(id) else {
        return true;
    };
    if remote != &removal.blob
        || !is_object_id(&removal.tip)
        || !ancestor(root, &removal.tip, history.tip)
    {
        return false;
    }
    let range = format!("{}..{}", removal.tip, history.tip);
    let path = format!("{GROUP_REGISTRY_DIR}/{id}.json");
    // An entry deleted and restored with the same blob is still a new change.
    stdout(
        root,
        &[
            "log",
            "--full-history",
            "--format=%H",
            "-1",
            &range,
            "--",
            &path,
        ],
    )
    .is_some_and(|history| history.trim().is_empty())
}

fn is_object_id(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn plan(
    checkout: &Checkout,
    history: History<'_>,
    observed: Changes,
    removals: &PendingRemovals,
    receipt: Option<&Receipt>,
) -> Result<(Changes, Acknowledgements), RegistrySyncStatus> {
    let mut changes = Changes::new();
    let mut acknowledgement = Acknowledgements::new();
    for (id, current) in observed {
        let theirs = history.remote.get(&id);
        let prior = receipt.and_then(|receipt| receipt.entries.get(&id));
        if let Some(prior) =
            prior.filter(|prior| prior.local == current && !removals.contains_key(&id))
        {
            if history.base.get(&id) != prior.upstream.as_ref()
                || history.head.get(&id) != prior.upstream.as_ref()
                || prior.local != prior.upstream
            {
                acknowledgement.insert(
                    id,
                    Acknowledgement {
                        local: current,
                        upstream: prior.upstream.clone(),
                    },
                );
            }
            continue;
        }
        let (expected, desired) = match removals.get(&id) {
            Some(removal) => {
                if !removal_still_matches(&checkout.root, &history, &id, removal) {
                    return Err(conflict(&id));
                }
                (theirs, None)
            }
            None => (
                prior.map_or_else(|| history.base.get(&id), |prior| prior.upstream.as_ref()),
                current.clone(),
            ),
        };
        if expected == desired.as_ref() && theirs != desired.as_ref() {
            continue;
        }
        if theirs != desired.as_ref() {
            if theirs != expected {
                return Err(conflict(&id));
            }
            changes.insert(id.clone(), desired.clone());
        }
        if history.base.get(&id) != desired.as_ref()
            || history.head.get(&id) != desired.as_ref()
            || current != desired
        {
            acknowledgement.insert(
                id,
                Acknowledgement {
                    local: current,
                    upstream: desired,
                },
            );
        }
    }
    Ok((changes, acknowledgement))
}

fn conflict(id: &str) -> RegistrySyncStatus {
    blocked(format!(
        "group entry {id} also changed upstream; reconcile the two edits to publish"
    ))
}

/// Entries whose local files still have the values confirmed by a group-only push.
/// A later change upstream can flow through the overlay while the user is still on
/// the same checkout commit.
pub(super) fn acknowledged(checkout: &Checkout, upstream: &Upstream) -> BTreeSet<String> {
    let Some(path) = receipt_path(&checkout.root) else {
        return BTreeSet::new();
    };
    let Some(receipt) = load_receipts(&path)
        .ok()
        .and_then(|mut receipts| receipts.remove(&upstream.scope()))
        .filter(|receipt| ancestor(&checkout.root, &receipt.published, &upstream.tracking))
    else {
        return BTreeSet::new();
    };
    receipt
        .entries
        .into_iter()
        .filter_map(|(id, saved)| {
            (is_group_id(&id) && working_blob(&checkout.root, &id, false).ok() == Some(saved.local))
                .then_some(id)
        })
        .collect()
}

fn build_commit(
    checkout: &Checkout,
    parent: &str,
    message: &str,
    changes: &Changes,
) -> Result<String, RegistrySyncStatus> {
    let temporary = tempfile::tempdir().map_err(|error| failed(error.to_string()))?;
    let index = temporary.path().join("index");
    let top = stdout(&checkout.root, &["rev-parse", "--show-toplevel"])
        .ok_or_else(|| failed("could not resolve the repository for group publication"))?;
    let common = stdout(
        &checkout.root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .ok_or_else(|| failed("could not resolve the Git object store for group publication"))?;
    let worktree = Path::new(top.trim());
    // Hooks see the upstream parent and the alternate index. They must never
    // inspect staged code on the user's actual branch as part of this commit.
    fs::write(temporary.path().join("HEAD"), format!("{parent}\n"))
        .map_err(|error| failed(error.to_string()))?;
    let alternate = |args: &[&str]| {
        checked(
            completed(
                git(worktree)
                    .env("GIT_DIR", temporary.path())
                    .env("GIT_COMMON_DIR", common.trim())
                    .env("GIT_WORK_TREE", worktree)
                    .env("GIT_INDEX_FILE", &index)
                    .args(args),
            ),
            "could not build the group-only commit",
        )
    };
    alternate(&["read-tree", parent])?;
    let prefix = &checkout.registry_prefixes[0];
    for (id, object) in changes {
        let path = format!("{prefix}{id}.json");
        if let Some(object) = object {
            let entry = format!("100644,{object},{path}");
            alternate(&["update-index", "--add", "--cacheinfo", &entry])?;
        } else {
            alternate(&["update-index", "--force-remove", "--", &path])?;
        }
    }
    let mut args = Vec::new();
    if !stdout(worktree, &["config", "user.email"]).is_some_and(|email| !email.trim().is_empty()) {
        args.extend([
            "-c",
            "user.name=Hot Sheet",
            "-c",
            "user.email=hotsheet@localhost",
        ]);
    }
    args.extend(["commit", "--quiet", "-m", message]);
    alternate(&args)?;
    let commit = alternate(&["rev-parse", "--verify", "HEAD"])?;
    let commit = String::from_utf8_lossy(&commit.stdout).trim().to_owned();
    verify_commit(checkout, worktree, parent, &commit, changes)?;
    Ok(commit)
}

fn verify_commit(
    checkout: &Checkout,
    worktree: &Path,
    parent: &str,
    commit: &str,
    changes: &Changes,
) -> Result<(), RegistrySyncStatus> {
    let parents = stdout(worktree, &["rev-list", "--parents", "-1", commit]);
    let paths = stdout(
        worktree,
        &[
            "diff-tree",
            "--no-commit-id",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            "-r",
            "-z",
            parent,
            commit,
        ],
    )
    .and_then(|list| committed_changes(&list, &checkout.registry_prefixes[0]));
    if parents.as_deref().map(str::trim) == Some(format!("{commit} {parent}").as_str())
        && paths.as_ref() == Some(changes)
    {
        return Ok(());
    }
    Err(failed(
        "a commit hook changed the planned group-only commit",
    ))
}

fn committed_changes(list: &str, prefix: &str) -> Option<Changes> {
    let mut records = list.split_terminator('\0');
    let mut changes = Changes::new();
    while let Some(header) = records.next() {
        let path = records.next()?.strip_prefix(prefix)?;
        let mut fields = header.strip_prefix(':')?.split_ascii_whitespace();
        let mode = fields.nth(1)?;
        let object = fields.nth(1)?;
        let status = fields.next()?;
        let entry = match (mode, status) {
            ("000000", "D") => None,
            ("100644", "A" | "M" | "T") if is_object_id(object) => Some(object.to_owned()),
            _ => return None,
        };
        if path.contains('/') || changes.insert(changed_id(path)?, entry).is_some() {
            return None;
        }
    }
    Some(changes)
}

fn checked(output: Option<Output>, action: &str) -> Result<Output, RegistrySyncStatus> {
    let output = output.ok_or_else(|| failed(action))?;
    if output.status.success() {
        Ok(output)
    } else {
        Err(failed(format!("{action}: {}", tail(&output))))
    }
}

enum Push {
    Published,
    Moved,
}

fn push(
    checkout: &Checkout,
    upstream: &Upstream,
    commit: &str,
) -> Result<Push, RegistrySyncStatus> {
    let refspec = format!("{commit}:{}", upstream.remote_ref);
    let output = run(
        &checkout.root,
        &[
            "push",
            "--quiet",
            "--porcelain",
            "--no-follow-tags",
            &upstream.remote,
            &refspec,
        ],
    )
    .ok_or_else(|| failed("could not run git push"))?;
    if output.status.success() {
        if !checkout.fetch(upstream) || !ancestor(&checkout.root, commit, &upstream.tracking) {
            return Err(failed(
                "could not confirm the pushed group commit on the upstream branch",
            ));
        }
        return Ok(Push::Published);
    }
    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if lost_ref_race(&printed)
        || printed.contains("non-fast-forward")
        || printed.contains("(fetch first)")
    {
        return Ok(Push::Moved);
    }
    Err(failed(format!(
        "the group registry push failed: {}",
        tail(&output)
    )))
}
