//! Native operator for the opt-in paired Git completion authority.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use clap::{Args, Subcommand};
use hotsheet_cli::coordination::batch::BatchLedger;
use hotsheet_cli::coordination::batch_replay::ReceiptFacts;
use hotsheet_cli::publication_ci::{GITHUB_API_ORIGIN, read_repository, read_run};
use hotsheet_extsync::{ConnectionRead, public_connection_access_token};
use hotsheet_model::{ProjectTicketRef, Ulid};
use hotsheet_sync::secret::SecretString;
use hotsheet_ticketing::actor::MutationActor;
use hotsheet_ticketing::checkouts::{Checkout, CheckoutRegistry};
use hotsheet_ticketing::claim_gate::ticket_gate_at;
use hotsheet_ticketing::managed_completion::{
    GithubCodeOrigin, GithubRun, PublicationCheck, ReceiptCycle, ReceiptRefusal, ReplayedReceipt,
    SerialCompletion, SerialCompletionError, SerialExecution, VerifiedCompletion,
};
use hotsheet_ticketing::{KeyRegistry, OsKeychain, ProviderConfigRegistry, ProviderConnection};
use hotsheet_ticketing::{ProviderIdentity, ProviderKind};
use serde_json::{Value, json};
use time::OffsetDateTime;

use super::Ctx;
use crate::now_ts;

#[cfg(test)]
#[path = "managed_completion_tests.rs"]
mod tests;

#[derive(Debug, Args)]
pub(crate) struct ManagedCompletionArgs {
    /// Exact ticket selector in @project/connection:ULID form.
    #[arg(long, value_parser = parse_ticket)]
    ticket: ProjectTicketRef,
    /// Full canonical Git ticket branch, such as refs/heads/main.
    #[arg(long)]
    ticket_branch: String,
    /// Immutable managed publication operation.
    #[arg(long)]
    operation: Ulid,
    /// Existing paired ticket owner epoch.
    #[arg(long)]
    owner: Ulid,
    /// Immutable numeric GitHub.com repository ID.
    #[arg(long)]
    repository_id: u64,
    /// Full code publication owner marker SHA.
    #[arg(long)]
    code_marker: String,
    /// Exact normal main CI run and attempt.
    #[arg(long)]
    run_id: u64,
    #[arg(long)]
    run_attempt: u32,
    /// Worker and exact Git-ref claim attempt that issued the publication.
    #[arg(long)]
    worker: String,
    #[arg(long)]
    claim_attempt: Ulid,
    /// Reviewed GitHub source for a new admission. Omit for a recovery-only invocation.
    #[arg(long)]
    github_connection: Option<String>,
    /// Finalize a batch member whose worker admitted this operation at handoff
    /// (HS2-H1CBM8): the admitted claim attempt replaces the released live claim.
    #[arg(long)]
    admitted: bool,
}

/// HS2-H1CBM8: a batch member's pending completion admission.
#[derive(Debug, Args)]
pub(crate) struct ManagedAdmissionArgs {
    /// Exact ticket selector in @project/connection:ULID form.
    #[arg(long, value_parser = parse_ticket)]
    ticket: ProjectTicketRef,
    /// Full canonical Git ticket branch, such as refs/heads/main.
    #[arg(long)]
    ticket_branch: String,
    /// The stable managed completion operation of this handoff.
    #[arg(long)]
    operation: Ulid,
    #[command(subcommand)]
    action: AdmissionAction,
}

#[derive(Debug, Subcommand)]
enum AdmissionAction {
    /// While the exact claim is live, admit the completion; then release the claim and
    /// record the handoff with `--completion-operation`. A replay returns the admission.
    Admit {
        #[arg(long)]
        worker: String,
        #[arg(long)]
        claim_attempt: Ulid,
    },
    /// Report the remote admission for the exact worker claim attempt.
    Show {
        #[arg(long)]
        worker: String,
        #[arg(long)]
        claim_attempt: Ulid,
    },
    /// Retire the admission of a member that leaves batch integration. Refused once a
    /// reservation or receipt exists.
    Abandon,
}

#[derive(Debug, Args)]
pub(crate) struct ManagedHandoverArgs {
    /// Exact linked Git ticket selector in @project/connection:ULID form.
    #[arg(long, value_parser = parse_ticket)]
    ticket: ProjectTicketRef,
    /// Full canonical Git ticket branch.
    #[arg(long)]
    ticket_branch: String,
    /// The stable local acquisition operation.
    #[arg(long)]
    operation: Ulid,
    /// The reviewed numeric GitHub.com repository ID.
    #[arg(long)]
    repository_id: u64,
    #[command(subcommand)]
    action: HandoverAction,
}

#[derive(Debug, Subcommand)]
enum HandoverAction {
    /// Compare the exact reviewed Ready ref and retain the successor as Pending.
    Prepare {
        #[arg(long)]
        ready: String,
    },
    /// Transfer the exact code acquisition, then activate the exact Pending ref.
    Finish {
        #[arg(long)]
        pending: String,
    },
    /// Adopt the exact code acquisition already published on the reviewed origin.
    AdoptFirst {
        /// Reviewed public GitHub.com connection used to authenticate repository identity.
        #[arg(long)]
        github_connection: String,
        /// SHA-256 of the reviewed effective ticket origin URL, without a newline.
        #[arg(long)]
        ticket_origin_fingerprint: String,
    },
}

fn parse_ticket(value: &str) -> Result<ProjectTicketRef, &'static str> {
    ProjectTicketRef::from_qualified(value)
        .filter(|ticket| {
            Ulid::from_string(&ticket.native_id)
                .is_ok_and(|ulid| ulid.to_string() == ticket.native_id)
        })
        .ok_or("expected an exact @project/connection:ULID ticket reference")
}

pub(super) fn run(args: ManagedCompletionArgs, ctx: &Ctx) -> Result<()> {
    let actor = ctx
        .actor
        .as_ref()
        .context("managed completion requires explicit --actor-role")?;
    let home = hotsheet_plugins::hotsheet_home();
    let VerifiedCompletion { cycle, publication } = execute(
        &args,
        actor,
        &home,
        |checkout, source, repository, run_id| {
            reviewed_run(&home, checkout, source, repository, run_id)
        },
    )?;
    let (cycle, receipt) = match cycle {
        ReceiptCycle::Current(receipt) => ("current", receipt),
        ReceiptCycle::Historical(receipt) => ("historical", receipt),
    };
    println!(
        "{}",
        json!({ "cycle": cycle, "receipt": receipt, "publication": publication })
    );
    Ok(())
}

pub(super) fn run_admission(args: ManagedAdmissionArgs, ctx: &Ctx) -> Result<()> {
    ctx.actor
        .as_ref()
        .context("managed admission requires explicit --actor-role")?;
    let report = admission(&args, &hotsheet_plugins::hotsheet_home())?;
    println!("{report}");
    Ok(())
}

fn admission(args: &ManagedAdmissionArgs, home: &Path) -> Result<Value> {
    let checkout = reviewed_checkout(home, &args.ticket)?;
    let store = checkout.verified_git_source(&args.ticket.connection_id)?;
    let gate = ticket_gate_at(home, &store)?.ok_or(SerialCompletionError::Binding)?;
    let serial = SerialCompletion::bind(&checkout, &args.ticket, &gate, &args.ticket_branch)?;
    Ok(match &args.action {
        AdmissionAction::Admit {
            worker,
            claim_attempt,
        } => {
            let admission =
                serial.admit_handoff(worker, *claim_attempt, args.operation, &now_ts())?;
            json!({ "operation": args.operation, "admission": admission })
        }
        AdmissionAction::Show {
            worker,
            claim_attempt,
        } => {
            let admission = serial.admitted_handoff(worker, *claim_attempt, args.operation)?;
            json!({ "operation": args.operation, "admission": admission })
        }
        AdmissionAction::Abandon => {
            serial.abandon_admitted(args.operation)?;
            json!({ "operation": args.operation, "abandoned": true })
        }
    })
}

/// The handoff side of HS2-H1CBM8: before the pool records `operation`, the ticket remote
/// must hold this ticket's admission for the worker's exact claim attempt.
pub(super) fn require_admitted_handoff(
    project: &Path,
    ticket: &hotsheet_ticketing::TicketRef,
    ticket_branch: &str,
    worker: &str,
    claim_attempt: Ulid,
    operation: Ulid,
) -> Result<()> {
    let home = hotsheet_plugins::hotsheet_home();
    require_admitted_handoff_at(
        &home,
        project,
        ticket,
        ticket_branch,
        worker,
        claim_attempt,
        operation,
    )
}

fn require_admitted_handoff_at(
    home: &Path,
    project: &Path,
    ticket: &hotsheet_ticketing::TicketRef,
    ticket_branch: &str,
    worker: &str,
    claim_attempt: Ulid,
    operation: Ulid,
) -> Result<()> {
    let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
        .describe(&project.to_string_lossy())
        .context("an admitted handoff needs this project registered as a checkout")?;
    let qualified = ProjectTicketRef {
        project_id: checkout.id.clone(),
        connection_id: ticket.connection_id.clone(),
        native_id: ticket.native_id.clone(),
    };
    let store = checkout.verified_git_source(&qualified.connection_id)?;
    let gate = ticket_gate_at(home, &store)?.ok_or(SerialCompletionError::Binding)?;
    let serial = SerialCompletion::bind(&checkout, &qualified, &gate, ticket_branch)?;
    serial
        .admitted_handoff(worker, claim_attempt, operation)?
        .with_context(|| {
            format!(
                "the ticket remote holds no admission of operation {operation}; run `hotsheet-cli managed-admission ... admit` while the claim is live, then release it"
            )
        })?;
    Ok(())
}

/// The canonical ticket branch a handoff's admission is bound to unless the command names
/// another (HS2-H1CBM8 `--ticket-branch` default).
pub(super) const DEFAULT_TICKET_BRANCH: &str = "refs/heads/main";

/// HS2-K3D6CP: the ticket-remote half of a review return. Called only after the pool
/// durably records the return, so a refused return never touches the admission, and a
/// replay of the same return repairs an abandonment the first attempt never reached.
/// Returns the report, or `None` when the assignment gave up no admission.
pub(super) fn abandon_left_admission(
    coordinator: &hotsheet_cli::coordination::Coordinator,
    project: &Path,
    assignment: &str,
    ticket_branch: &str,
) -> Result<Option<Value>> {
    abandon_left_admission_at(
        &hotsheet_plugins::hotsheet_home(),
        coordinator,
        project,
        assignment,
        ticket_branch,
    )
}

fn abandon_left_admission_at(
    home: &Path,
    coordinator: &hotsheet_cli::coordination::Coordinator,
    project: &Path,
    assignment: &str,
    ticket_branch: &str,
) -> Result<Option<Value>> {
    let state = coordinator.state()?;
    let a = state
        .assignments
        .get(assignment)
        .with_context(|| format!("unknown assignment {assignment}"))?;
    let Some(operation) = a.abandoned_admission() else {
        return Ok(None);
    };
    let operation = Ulid::from_string(operation)
        .with_context(|| format!("assignment {assignment} records an invalid operation"))?;
    let retire = || -> Result<bool> {
        let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
            .describe(&project.to_string_lossy())
            .context("this project must be registered as a checkout of its Git ticket source")?;
        let qualified = ProjectTicketRef {
            project_id: checkout.id.clone(),
            connection_id: a.ticket.connection_id.clone(),
            native_id: a.ticket.native_id.clone(),
        };
        let store = checkout.verified_git_source(&qualified.connection_id)?;
        let gate = ticket_gate_at(home, &store)?.ok_or(SerialCompletionError::Binding)?;
        let serial = SerialCompletion::bind(&checkout, &qualified, &gate, ticket_branch)?;
        Ok(serial.abandon_admitted_if_present(operation)?)
    };
    let abandoned = retire().with_context(|| {
        format!(
            "the review return of {assignment} is recorded but admission {operation} was not abandoned; repeat the same command to retry"
        )
    })?;
    Ok(Some(json!({
        "assignment": assignment,
        "completion_operation": operation,
        "admission": if abandoned { "abandoned" } else { "absent" },
    })))
}

pub(super) fn run_handover(args: ManagedHandoverArgs, ctx: &Ctx) -> Result<()> {
    ctx.actor
        .as_ref()
        .context("managed handover requires explicit --actor-role")?;
    let home = hotsheet_plugins::hotsheet_home();
    let checkout = reviewed_checkout(&home, &args.ticket)?;
    let store = checkout.verified_git_source(&args.ticket.connection_id)?;
    let gate = ticket_gate_at(&home, &store)?.ok_or(SerialCompletionError::Binding)?;
    let serial = SerialCompletion::bind(&checkout, &args.ticket, &gate, &args.ticket_branch)?;
    let code = GithubCodeOrigin::from_checkout(&checkout)?;
    let report = match args.action {
        HandoverAction::Prepare { ready } => {
            let pending = serial.prepare_paired_handover(
                &code,
                args.repository_id,
                args.operation,
                &ready,
            )?;
            json!({ "operation": args.operation, "pending": pending })
        }
        HandoverAction::Finish { pending } => {
            let ready = serial.finish_paired_handover(
                &code,
                args.repository_id,
                args.operation,
                &pending,
            )?;
            json!({ "operation": args.operation, "ready": ready })
        }
        HandoverAction::AdoptFirst {
            github_connection,
            ticket_origin_fingerprint,
        } => {
            let ready = serial.adopt_first_paired_owner(
                &code,
                args.repository_id,
                args.operation,
                &ticket_origin_fingerprint,
                |repository| {
                    read_reviewed_source(
                        &home,
                        &checkout,
                        &github_connection,
                        repository,
                        |token| {
                            read_repository(token, repository)
                                .map_err(|_| SerialCompletionError::ProviderUnavailable)
                        },
                    )
                },
            )?;
            json!({ "operation": args.operation, "ready": ready })
        }
    };
    println!("{report}");
    Ok(())
}

/// HS2-Z24GMK: every operation a carried ledger records, with its verified receipt facts,
/// read from the ticket remote of the member's Git source on this host before the pool
/// lock is taken.
///
/// A connection id names a store by its local path, so the old host's ids rarely exist
/// here. `sources` maps an old id to this checkout's; an unmapped id this checkout does not
/// register uses its only linked Git store. The receipt check then proves the store is
/// the same one: the retained evidence must name this source's store instance. Anything
/// else fails the command, because guessing could mark a member done from another store.
pub(super) fn batch_replay_receipts(
    home: &Path,
    ledger: &BatchLedger,
    project_id: &str,
    ticket_branch: &str,
    sources: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, Result<Option<ReceiptFacts>, ReceiptRefusal>>> {
    let mut receipts = BTreeMap::new();
    if !ledger.holds_completion_intent() {
        // Legacy members only: nothing to read, so no registered checkout is needed.
        return Ok(receipts);
    }
    let checkout = CheckoutRegistry::new(home.join("checkouts.json")).describe(project_id)?;
    let local = |carried: &str| -> Result<String> {
        if let Some(mapped) = sources.get(carried) {
            anyhow::ensure!(
                checkout.source(mapped).is_some(),
                "--source {carried}={mapped} names a connection this checkout does not link"
            );
            return Ok(mapped.clone());
        }
        if checkout.source(carried).is_some() {
            return Ok(carried.to_owned());
        }
        let native: Vec<_> = checkout
            .sources
            .iter()
            .filter(|source| source.is_native_store())
            .collect();
        match native.as_slice() {
            [only] => Ok(only.connection_id.clone()),
            _ => anyhow::bail!(
                "the carried ledger's ticket source {carried} is not linked to this checkout, which links {} Git stores; pass --source {carried}=<connection>",
                native.len()
            ),
        }
    };
    for member in ledger.batches.values().flat_map(|batch| &batch.tickets) {
        let Some(operation) = member.completion_operation.as_deref() else {
            continue;
        };
        if receipts.contains_key(operation) {
            continue;
        }
        let parsed = Ulid::from_string(operation)
            .ok()
            .filter(|ulid| ulid.to_string() == operation);
        let facts = match parsed {
            None => Err(ReceiptRefusal::Tampered),
            Some(ulid) => {
                let ticket = ProjectTicketRef {
                    project_id: project_id.to_owned(),
                    connection_id: local(&member.ticket.connection_id)?,
                    native_id: member.ticket.native_id.clone(),
                };
                replay_receipt(home, &ticket, ticket_branch, ulid)?.map(|receipt| {
                    receipt.map(|receipt| ReceiptFacts {
                        operation: receipt.operation.to_string(),
                        ticket: receipt.ticket.to_string(),
                        publication: receipt.code_head,
                    })
                })
            }
        };
        receipts.insert(operation.to_owned(), facts);
    }
    Ok(receipts)
}

/// HS2-Z24GMK: one operation's verified receipt for batch replay. The outer error is a
/// binding failure (no registered checkout, Git source or claim gate), which stops the
/// replay; the inner one a typed refusal of the receipt itself. Never writes.
fn replay_receipt(
    home: &Path,
    ticket: &ProjectTicketRef,
    ticket_branch: &str,
    operation: Ulid,
) -> Result<Result<Option<ReplayedReceipt>, ReceiptRefusal>> {
    let checkout = reviewed_checkout(home, ticket)?;
    let store = checkout.verified_git_source(&ticket.connection_id)?;
    let gate = ticket_gate_at(home, &store)?.ok_or(SerialCompletionError::Binding)?;
    let serial = SerialCompletion::bind(&checkout, ticket, &gate, ticket_branch)?;
    Ok(serial.replay_receipt(operation))
}

fn reviewed_checkout(home: &Path, ticket: &ProjectTicketRef) -> Result<Checkout> {
    let checkout =
        CheckoutRegistry::new(home.join("checkouts.json")).describe(&ticket.project_id)?;
    if checkout.id != ticket.project_id {
        return Err(SerialCompletionError::Binding.into());
    }
    Ok(checkout)
}

fn execute(
    args: &ManagedCompletionArgs,
    actor: &MutationActor,
    home: &Path,
    provider: impl FnOnce(&Checkout, &str, &str, u64) -> Result<GithubRun, SerialCompletionError>,
) -> Result<VerifiedCompletion> {
    let checkout = reviewed_checkout(home, &args.ticket)?;
    let store = checkout.verified_git_source(&args.ticket.connection_id)?;
    let gate = ticket_gate_at(home, &store)?.ok_or(SerialCompletionError::Binding)?;
    let serial = SerialCompletion::bind(&checkout, &args.ticket, &gate, &args.ticket_branch)?;
    let origin = GithubCodeOrigin::from_checkout(&checkout)?;
    let repository = format!("github.com:{}", args.repository_id);
    let operation = SerialExecution {
        owner: args.owner,
        operation: args.operation,
        code_repository: &repository,
        code_marker: &args.code_marker,
        run_id: args.run_id,
        run_attempt: args.run_attempt,
        worker: &args.worker,
        claim_attempt: args.claim_attempt,
        actor,
    };
    let check = PublicationCheck {
        operation: args.operation,
        code_marker: &args.code_marker,
        repository_id: args.repository_id,
        run_id: args.run_id,
        run_attempt: args.run_attempt,
    };
    let verify = || {
        serial.verify_publication(&origin, &check, |repository, run_id| {
            let source = args
                .github_connection
                .as_deref()
                .ok_or(SerialCompletionError::ProviderBinding)?;
            provider(&checkout, source, repository, run_id)
        })
    };
    Ok(if args.admitted {
        serial.finalize_admitted_paired_verified(&origin, &operation, verify, now_ts)?
    } else {
        serial.finalize_paired_verified(&origin, &operation, verify, now_ts)?
    })
}

fn reviewed_run(
    home: &Path,
    checkout: &Checkout,
    source: &str,
    repository: &str,
    run_id: u64,
) -> Result<GithubRun, SerialCompletionError> {
    read_reviewed_source(home, checkout, source, repository, |token| {
        read_run(token, repository, run_id).map_err(|_| SerialCompletionError::ProviderUnavailable)
    })
}

fn read_reviewed_source<T>(
    home: &Path,
    checkout: &Checkout,
    source: &str,
    repository: &str,
    read_provider: impl FnOnce(&SecretString) -> Result<T, SerialCompletionError>,
) -> Result<T, SerialCompletionError> {
    let registry = ProviderConfigRegistry::for_machine(home);
    let available = registry
        .load()
        .map_err(|_| SerialCompletionError::ProviderUnavailable)?;
    let connection = reviewed_source(checkout, &available, source, repository)?;
    let keys = KeyRegistry::new(home, OsKeychain::at(home));
    let read = ConnectionRead::capture(&registry, connection, &keys)
        .map_err(|_| SerialCompletionError::ProviderBinding)?;
    let token = public_connection_access_token(&read, OffsetDateTime::now_utc().unix_timestamp())
        .map_err(|_| SerialCompletionError::ProviderUnavailable)?;
    let result = read_provider(&token.into())?;
    read.check()
        .map_err(|_| SerialCompletionError::ProviderBinding)?;
    Ok(result)
}

fn reviewed_source<'a>(
    checkout: &Checkout,
    connections: &'a [ProviderConnection],
    source: &str,
    repository: &str,
) -> Result<&'a ProviderConnection, SerialCompletionError> {
    let binding = || SerialCompletionError::ProviderBinding;
    checkout
        .source(source)
        .filter(|link| {
            link.is_provider(ProviderKind::GitHub) && link.locator.eq_ignore_ascii_case(repository)
        })
        .ok_or_else(binding)?;
    connections
        .iter()
        .find(|connection| connection.id == source)
        .filter(|connection| {
            !connection.disabled
                && connection.is_provider(ProviderKind::GitHub)
                && connection.locator.eq_ignore_ascii_case(repository)
                && public_api(&connection.settings)
        })
        .ok_or_else(binding)
}

fn public_api(settings: &Value) -> bool {
    match settings.get("api_base") {
        None => true,
        Some(Value::String(api)) => api.trim().trim_end_matches('/') == GITHUB_API_ORIGIN,
        Some(_) => false,
    }
}
