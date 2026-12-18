//! Native operator for the opt-in paired Git completion authority.

use std::path::Path;

use anyhow::{Context, Result};
use clap::{Args, Subcommand};
use hotsheet_cli::publication_ci::{GITHUB_API_ORIGIN, read_repository, read_run};
use hotsheet_extsync::{ConnectionRead, public_connection_access_token};
use hotsheet_model::{ProjectTicketRef, Ulid};
use hotsheet_sync::secret::SecretString;
use hotsheet_ticketing::actor::MutationActor;
use hotsheet_ticketing::checkouts::{Checkout, CheckoutRegistry};
use hotsheet_ticketing::claim_gate::ticket_gate_at;
use hotsheet_ticketing::managed_completion::{
    GithubCodeOrigin, GithubRun, PublicationCheck, ReceiptCycle, SerialCompletion,
    SerialCompletionError, SerialExecution, VerifiedCompletion,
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
    Ok(serial.finalize_paired_verified(
        &origin,
        &operation,
        || {
            serial.verify_publication(&origin, &check, |repository, run_id| {
                let source = args
                    .github_connection
                    .as_deref()
                    .ok_or(SerialCompletionError::ProviderBinding)?;
                provider(&checkout, source, repository, run_id)
            })
        },
        now_ts,
    )?)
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
