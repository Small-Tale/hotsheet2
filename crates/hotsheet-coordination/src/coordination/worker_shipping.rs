//! Default-branch evidence for completed worker handoffs (HS2-59B0Z3).

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{Context, ensure};
use hotsheet_model::{CloseReason, ProjectTicketRef, Status, Ticket};
use serde::Deserialize;

use super::batch::{BatchLedger, BatchState};
use super::*;

const HISTORY_LIMIT: usize = 10_000;
const SOURCE_REF: &str = "refs/hotsheet/integration-source/";

/// The integration writer's durable mapping of an exact ticket and operation to
/// its source and published commits.
#[derive(Deserialize)]
pub struct IntegrationRecord {
    version: u8,
    pub ticket: ProjectTicketRef,
    pub operation: String,
    pub remote: String,
    pub branch: String,
    pub source_commits: Vec<String>,
    pub shipping_commits: Vec<String>,
    pub remote_tip: String,
    pub recorded_at: String,
}

fn canonical_sha(value: &str) -> bool {
    valid_full_sha(value) && !value.bytes().any(|byte| byte.is_ascii_uppercase())
}

/// Read the local integration journal for an exact project-qualified ticket.
/// Callers must separately verify refs and Git ancestry for their intended use.
pub fn read_integration_records(
    common_dir: &Path,
    ticket: &ProjectTicketRef,
) -> anyhow::Result<Vec<IntegrationRecord>> {
    let digest = format!("{:x}", Sha256::digest(ticket.qualified().as_bytes()));
    let directory = common_dir.join("hotsheet-integrations").join(digest);
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut records = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry
            .path()
            .extension()
            .is_none_or(|extension| extension != "json")
        {
            continue;
        }
        let bytes = fs::read(entry.path())?;
        let record: IntegrationRecord =
            serde_json::from_slice(&bytes).context("invalid integration record")?;
        ensure!(
            record.version == 1
                && record.ticket == *ticket
                && entry.file_name().to_string_lossy() == format!("{}.json", record.operation)
                && !record.remote.is_empty()
                && !record.branch.is_empty()
                && !record.recorded_at.is_empty()
                && canonical_sha(&record.remote_tip)
                && !record.source_commits.is_empty()
                && !record.shipping_commits.is_empty()
                && record.source_commits.iter().all(|sha| canonical_sha(sha))
                && record.shipping_commits.iter().all(|sha| canonical_sha(sha)),
            "invalid integration record identity or commits"
        );
        records.push(record);
    }
    records.sort_by(|left, right| left.operation.cmp(&right.operation));
    Ok(records)
}

fn git(project: &Path) -> Command {
    let mut command = hotsheet_ticketing::git::launch("git");
    command
        .arg("-C")
        .arg(project)
        .arg("--no-replace-objects")
        .stderr(Stdio::null());
    command
}

fn output(command: &mut Command) -> Option<String> {
    let response = command.output().ok()?;
    response
        .status
        .success()
        .then(|| String::from_utf8(response.stdout).ok())
        .flatten()
}

fn output_with_input(command: &mut Command, input: &str) -> Option<String> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let response = std::thread::scope(|scope| {
        // Git may write a response for each line before reading the next input.
        let writer = scope.spawn(move || stdin.write_all(input.as_bytes()));
        let response = child.wait_with_output().ok()?;
        writer.join().ok()?.ok()?;
        Some(response)
    })?;
    response
        .status
        .success()
        .then(|| String::from_utf8(response.stdout).ok())
        .flatten()
}

struct DefaultBranch {
    remote: String,
    branch: String,
    tip: String,
    retained: BTreeSet<String>,
}

impl DefaultBranch {
    fn observe(project: &Path) -> Option<Self> {
        let refs = output(git(project).args([
            "for-each-ref",
            "--format=%(refname)%09%(objectname)%09%(symref)",
            "refs/remotes",
            SOURCE_REF,
        ]))?;
        let mut defaults = Vec::new();
        let mut retained = BTreeSet::new();
        for line in refs.lines() {
            let Some((name, rest)) = line.split_once('\t') else {
                continue;
            };
            let Some((sha, target)) = rest.split_once('\t') else {
                continue;
            };
            if let Some(source) = name.strip_prefix(SOURCE_REF) {
                if source == sha {
                    retained.insert(source.to_owned());
                }
                continue;
            }
            let Some(remote) = name
                .strip_prefix("refs/remotes/")
                .and_then(|name| name.strip_suffix("/HEAD"))
            else {
                continue;
            };
            let prefix = format!("refs/remotes/{remote}/");
            let Some(branch) = target.strip_prefix(&prefix) else {
                continue;
            };
            if canonical_sha(sha) {
                defaults.push((remote, branch, sha));
            }
        }
        let (remote, branch, sha) = defaults
            .iter()
            .find(|(remote, _, _)| *remote == "origin")
            .or_else(|| (defaults.len() == 1).then(|| &defaults[0]))?;
        Some(Self {
            remote: (*remote).to_owned(),
            branch: (*branch).to_owned(),
            tip: (*sha).to_owned(),
            retained,
        })
    }

    fn shipped(&self, project: &Path, candidates: &BTreeSet<String>) -> BTreeSet<String> {
        let requested = candidates.iter().cloned().collect::<Vec<_>>().join("\n") + "\n";
        let Some(objects) =
            output_with_input(git(project).args(["cat-file", "--batch-check"]), &requested)
        else {
            return BTreeSet::new();
        };
        let known = objects
            .lines()
            .filter_map(|line| {
                let mut parts = line.split_whitespace();
                let sha = parts.next()?;
                (parts.next() == Some("commit") && candidates.contains(sha)).then_some(sha)
            })
            .collect::<BTreeSet<_>>();
        if known.is_empty() {
            return BTreeSet::new();
        }
        // Exclude the observed default tip from all candidate histories in one walk.
        // A stopped/truncated walk cannot establish that an omitted candidate shipped.
        let revisions =
            known.iter().copied().collect::<Vec<_>>().join("\n") + "\n^" + &self.tip + "\n";
        let limit = format!("--max-count={}", HISTORY_LIMIT + 1);
        let Some(unshipped) = output_with_input(
            git(project).args(["rev-list", "--stdin", &limit, "--"]),
            &revisions,
        ) else {
            return BTreeSet::new();
        };
        let unshipped = unshipped.lines().collect::<BTreeSet<_>>();
        if unshipped.len() > HISTORY_LIMIT {
            return BTreeSet::new();
        }
        known
            .difference(&unshipped)
            .map(|sha| (*sha).to_owned())
            .collect()
    }
}

fn code_commit(assignment: &Assignment) -> Option<&str> {
    match assignment.handoff.as_ref() {
        Some(HandoffEvidence::Code { commit, .. }) => Some(commit.as_str()),
        Some(HandoffEvidence::Findings { .. }) => None,
        None => assignment.commit.as_deref(),
    }
    .filter(|sha| valid_full_sha(sha))
}

fn completed_ticket(ticket: &Ticket) -> bool {
    matches!(
        ticket.status,
        Status::Completed | Status::Verified | Status::Archive
    ) && matches!(ticket.close_reason, None | Some(CloseReason::Completed))
}

pub(super) fn pending_assignments(
    project: &Path,
    common: &Path,
    state: &State,
    ledger: &BatchLedger,
    selected: Option<(&str, &[Ticket])>,
) -> Vec<String> {
    let Some((connection, tickets)) = selected else {
        return Vec::new();
    };
    let completed = tickets
        .iter()
        .filter(|ticket| completed_ticket(ticket))
        .map(|ticket| ticket.id.to_string())
        .collect::<BTreeSet<_>>();
    let pending_batches = ledger
        .batches
        .values()
        .filter(|batch| {
            matches!(
                batch.state,
                BatchState::Integrating | BatchState::Ci | BatchState::Red
            ) || (batch.state == BatchState::Green && batch.staging.is_some())
        })
        .flat_map(|batch| {
            batch
                .tickets
                .iter()
                .map(|member| member.assignment.as_str())
        })
        .collect::<BTreeSet<_>>();
    let candidates = state
        .assignments
        .values()
        .filter(|assignment| {
            assignment.ticket.connection_id == connection
                && completed.contains(&assignment.ticket.native_id)
                && !assignment.returned_for_review()
        })
        .filter_map(|assignment| Some((assignment, code_commit(assignment)?.to_ascii_lowercase())))
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return Vec::new();
    }
    let Some(default) = DefaultBranch::observe(project) else {
        return candidates
            .iter()
            .map(|(assignment, _)| assignment.id.clone())
            .collect();
    };
    let settled_batches = ledger
        .batches
        .values()
        .filter(|batch| {
            batch.state == BatchState::Promoted
                || (batch.state == BatchState::Green && batch.staging.is_none())
        })
        .filter_map(|batch| {
            Some((
                batch,
                batch
                    .main_commit
                    .as_deref()
                    .filter(|sha| canonical_sha(sha))?,
            ))
        })
        .flat_map(|(batch, tip)| batch.tickets.iter().map(move |ticket| (ticket, tip)))
        .collect::<Vec<_>>();
    let mut mappings = BTreeMap::new();
    let mut commits = BTreeSet::new();
    for (assignment, source) in &candidates {
        commits.insert(source.clone());
        let ticket = ProjectTicketRef {
            project_id: state.project_id.clone(),
            connection_id: assignment.ticket.connection_id.clone(),
            native_id: assignment.ticket.native_id.clone(),
        };
        let serial = read_integration_records(common, &ticket)
            .unwrap_or_default()
            .into_iter()
            .filter(|record| {
                record.operation == assignment.id
                    && record.remote == default.remote
                    && record.branch == default.branch
                    && record.source_commits.iter().any(|sha| sha == source)
                    && record
                        .source_commits
                        .iter()
                        .all(|sha| default.retained.contains(sha))
            })
            .map(|record| (record.shipping_commits, record.remote_tip));
        let batch = settled_batches
            .iter()
            .filter(|(member, _)| {
                member.assignment == assignment.id
                    && member.ticket == assignment.ticket
                    && member.source_commit == *source
                    && !member.shipping_commits.is_empty()
                    && member.shipping_commits.iter().all(|sha| canonical_sha(sha))
            })
            .map(|(member, tip)| (member.shipping_commits.clone(), (*tip).to_owned()));
        let matching = serial
            .chain(batch)
            .map(|(mut shipping, tip)| {
                shipping.push(tip);
                commits.extend(shipping.iter().cloned());
                shipping
            })
            .collect::<Vec<_>>();
        mappings.insert(assignment.id.as_str(), matching);
    }
    let shipped = default.shipped(project, &commits);
    candidates
        .into_iter()
        .filter(|(assignment, source)| {
            assignment.phase == Phase::Ci
                || pending_batches.contains(assignment.id.as_str())
                || !(shipped.contains(source)
                    || mappings[assignment.id.as_str()]
                        .iter()
                        .any(|commits| commits.iter().all(|sha| shipped.contains(sha))))
        })
        .map(|(assignment, _)| assignment.id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordination::tests::{NOW, assignment, fixture};
    use hotsheet_model::{Timestamp, Ulid};
    use hotsheet_ticketing::NewTicket;

    fn run_git(project: &Path, args: &[&str]) -> String {
        output(
            git(project)
                .args([
                    "-c",
                    "user.name=Synthetic",
                    "-c",
                    "user.email=synthetic@example.invalid",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args),
        )
        .unwrap_or_else(|| panic!("git {args:?}"))
        .trim()
        .into()
    }

    #[test]
    fn hs2_59b0z3_git_batch_drains_output_while_writing_large_input() {
        let (_root, coordinator) = fixture();
        let sha = "0".repeat(40);
        let input = format!("{sha}\n").repeat(4096);
        let response = output_with_input(
            git(coordinator.project()).args(["cat-file", "--batch-check"]),
            &input,
        )
        .unwrap();
        assert_eq!(response, format!("{sha} missing\n").repeat(4096));
    }

    #[test]
    fn hs2_59b0z3_closed_handoff_requires_exact_default_branch_evidence() {
        let (_root, coordinator) = fixture();
        let project = coordinator.project();
        let store = FsStore::open_without_maintenance(&coordinator.source).unwrap();
        let mut ticket = ops::create(
            &store,
            Ulid::new(),
            "HS",
            Timestamp::from_datetime(time::OffsetDateTime::from_unix_timestamp(NOW).unwrap()),
            NewTicket {
                title: "Synthetic handoff".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let connection = git_connection_id(&store);
        run_git(project, &["symbolic-ref", "HEAD", "refs/heads/trunk"]);
        run_git(project, &["commit", "--allow-empty", "-m", "Base"]);
        let base = run_git(project, &["rev-parse", "HEAD"]);
        run_git(project, &["update-ref", "refs/remotes/origin/trunk", &base]);
        run_git(
            project,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/trunk",
            ],
        );
        run_git(project, &["switch", "-c", "work"]);
        run_git(project, &["commit", "--allow-empty", "-m", "Worker source"]);
        let source = run_git(project, &["rev-parse", "HEAD"]);
        run_git(
            project,
            &[
                "update-ref",
                "refs/remotes/origin/merge-pending/HS-1",
                &source,
            ],
        );
        let mut operation = assignment("work-op", "worker", &ticket.id.to_string());
        operation.ticket.connection_id = connection.clone();
        operation.phase = Phase::Done;
        operation.handoff = Some(HandoffEvidence::Code {
            commit: source.clone(),
            completion_operation: None,
        });
        let mut state = coordinator.state().unwrap();
        state.assignments.insert(operation.id.clone(), operation);
        let common = coordinator.directory.parent().unwrap();
        let ledger = BatchLedger::default();
        let pending = |state: &State, ticket: &Ticket| {
            pending_assignments(
                project,
                common,
                state,
                &ledger,
                Some((&connection, std::slice::from_ref(ticket))),
            )
        };
        ticket.status = Status::Completed;
        assert_eq!(pending(&state, &ticket), ["work-op"]);
        ticket.close_reason = Some(CloseReason::Obsolete);
        assert!(pending(&state, &ticket).is_empty());
        ticket.close_reason = Some(CloseReason::Completed);

        // Reachability from a local branch or a parked remote branch is not shipping.
        run_git(project, &["update-ref", "refs/heads/trunk", &source]);
        assert_eq!(pending(&state, &ticket), ["work-op"]);
        run_git(
            project,
            &["update-ref", "refs/remotes/origin/trunk", &source],
        );
        assert!(pending(&state, &ticket).is_empty());
        state.assignments.get_mut("work-op").unwrap().phase = Phase::Ci;
        assert_eq!(pending(&state, &ticket), ["work-op"]);
        state.assignments.get_mut("work-op").unwrap().phase = Phase::Done;

        // The reviewed mapping can prove a rewritten commit once the default
        // branch contains it and Git retains the named original source.
        run_git(project, &["switch", "-c", "integrator", &base]);
        run_git(
            project,
            &["commit", "--allow-empty", "-m", "Reviewed shipping commit"],
        );
        let mapped = run_git(project, &["rev-parse", "HEAD"]);
        run_git(
            project,
            &["update-ref", "refs/remotes/origin/trunk", &mapped],
        );
        let reference = ProjectTicketRef {
            project_id: state.project_id.clone(),
            connection_id: connection.clone(),
            native_id: ticket.id.to_string(),
        };
        let digest = format!("{:x}", Sha256::digest(reference.qualified().as_bytes()));
        let directory = common.join("hotsheet-integrations").join(digest);
        fs::create_dir_all(&directory).unwrap();
        let record = serde_json::json!({
            "version": 1,
            "ticket": reference,
            "operation": "work-op",
            "remote": "origin",
            "branch": "trunk",
            "source_commits": [source],
            "shipping_commits": [mapped],
            "remote_tip": mapped,
            "recorded_at": "2027-01-15T08:00:00Z",
        });
        fs::write(directory.join("work-op.json"), record.to_string()).unwrap();
        assert_eq!(pending(&state, &ticket), ["work-op"]);
        run_git(
            project,
            &["update-ref", &format!("{SOURCE_REF}{source}"), &source],
        );
        assert!(pending(&state, &ticket).is_empty());
        run_git(project, &["update-ref", "refs/remotes/origin/trunk", &base]);
        assert_eq!(pending(&state, &ticket), ["work-op"]);

        // A batch's exact qualified mapping follows its gate as well as its
        // publication. The branch alone cannot retire a failed batch.
        fs::remove_file(directory.join("work-op.json")).unwrap();
        run_git(
            project,
            &["update-ref", "refs/remotes/origin/trunk", &mapped],
        );
        let mut batch: BatchLedger = serde_json::from_value(serde_json::json!({
            "version": 1,
            "batches": {
                "batch": {
                    "id": "batch",
                    "integrator": "synthetic",
                    "generation": "g1",
                    "state": "red",
                    "opened_at": NOW,
                    "main_commit": mapped,
                    "tickets": [{
                        "assignment": "work-op",
                        "ticket": state.assignments["work-op"].ticket,
                        "slug": ticket.slug,
                        "source_commit": source,
                        "paths": [],
                        "shipping_commits": [mapped],
                    }],
                }
            }
        }))
        .unwrap();
        let pending_batch = |batch: &BatchLedger| {
            pending_assignments(
                project,
                common,
                &state,
                batch,
                Some((&connection, std::slice::from_ref(&ticket))),
            )
        };
        assert_eq!(pending_batch(&batch), ["work-op"]);
        batch.batches.get_mut("batch").unwrap().state = BatchState::Green;
        assert!(pending_batch(&batch).is_empty());
    }
}
