//! External ticket-provider connections, provider-native tickets, keys, and accounts.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand};
use hotsheet_model::{Confidence, NoteKind, ReviewRequest, Status, Ulid};
use hotsheet_ticketing::advisory_claim::{
    AdvisoryClaimEvent, AdvisoryClaimEventKind, valid_write_event,
};
use hotsheet_ticketing::advisory_claim_ledger::{AdvisoryClaimLedger, ClaimReplayState, now_epoch};
use hotsheet_ticketing::checkouts::CheckoutRegistry;
use hotsheet_ticketing::completion_remote::{self, CommitClaim};
use hotsheet_ticketing::{
    FsStore, GitProvider, KeyRegistry, MutationContext, OsKeychain, ProviderConfigRegistry,
    ProviderDescriptor, ProviderDraft, ProviderPatch, ProviderRegistry, TicketProvider,
    TicketQuery, TicketRef, copy_between, git_connection_id, move_between, ops,
};
use hotsheet_ticketing::{ProviderIdentity, ProviderKind};
use time::OffsetDateTime;

use crate::{
    Cmd, confidence_change, feedback_synthesis, now_ts, parse_close_reason, parse_note_kind,
    parse_priority, parse_review_kind, parse_status_str, read_note_input, validate_note_modifiers,
};

use super::provider_billing::AdminProvider;
use super::{Ctx, misrouted};

pub(super) fn run(cmd: Cmd, ctx: &Ctx) -> Result<()> {
    let path = &ctx.path;
    let actor = ctx.actor.as_ref();
    match cmd {
        Cmd::Providers { json, linked } => {
            if linked {
                cmd_linked_providers(&ctx.cwd, json)
            } else {
                cmd_providers(path, json)
            }
        }
        Cmd::GithubSignIn { web_base } => cmd_github_sign_in(&web_base),
        Cmd::JiraSignIn(args) => cmd_jira_sign_in(args),
        Cmd::GitlabSignIn(args) => cmd_gitlab_sign_in(args),
        Cmd::GithubConnect(args) => cmd_github_connect(path, args),
        Cmd::GithubRecover(args) => cmd_github_recover(path, args),
        Cmd::GithubWebhookSetup {
            connection,
            secret_ref,
        } => cmd_github_webhook_setup(path, &connection, &secret_ref),
        Cmd::ProviderWebhookSetup {
            connection,
            secret_ref,
        } => cmd_provider_webhook_setup(path, &connection, &secret_ref),
        Cmd::ProviderConnect(args) => cmd_provider_connect(path, args),
        Cmd::ProviderAttachPlugin(args) => cmd_provider_attach_plugin(path, args),
        Cmd::ProviderAttach {
            connection,
            id,
            files,
        } => cmd_provider_attach(path, &connection, &id, &files),
        Cmd::ProviderLs { connection } => cmd_provider_ls(path, &connection),
        Cmd::ProviderGet {
            connection,
            id,
            checkout,
        } => cmd_provider_get(path, &connection, &id, checkout.as_deref()),
        Cmd::FeedbackSynthesis { command } => match command {
            FeedbackSynthesisCmd::Prepare { connections } => {
                cmd_feedback_synthesis_prepare(path, &connections)
            }
            FeedbackSynthesisCmd::Accept { reviewed } => {
                accept_feedback_synthesis(path, actor, reviewed)
            }
        },
        Cmd::ProviderDisable { connection } => cmd_provider_set_disabled(path, &connection, true),
        Cmd::ProviderEnable { connection } => cmd_provider_set_disabled(path, &connection, false),
        Cmd::ProviderRemove { connection, json } => cmd_provider_remove(path, &connection, json),
        Cmd::ProviderNew {
            connection,
            title,
            category,
            priority,
            details,
            tags,
            on_behalf_of,
        } => cmd_provider_new(
            path,
            &connection,
            ProviderDraft {
                group: None,
                title,
                category,
                priority: parse_priority(&priority)?,
                status: Status::NotStarted,
                details: details.unwrap_or_default(),
                tags,
                up_next: false,
                blocked_by: vec![],
                transfer: None,
                // The creating actor is recorded as the ticket's creator (HS2-9FPHWY), with
                // whom an AI acted for (HS2-BZQ5V6).
                created_by: creator(actor, on_behalf_of.as_deref())?,
                due_on: None,
                milestone: None,
            },
        ),
        Cmd::ProviderEdit {
            connection,
            id,
            title,
            details,
            status,
            expected_token,
            note,
            note_file,
            allow_literal_backslash_n,
            note_kind,
            note_summary,
            clear_note_summary,
            response_to,
            clear_response_to,
            note_confidence,
            clear_note_confidence,
            edit_note,
            commits,
            no_commit,
        } => {
            let note = read_note_input(note, note_file, allow_literal_backslash_n)?;
            let response_to = if clear_response_to {
                Some(None)
            } else {
                response_to.map(Some)
            };
            if edit_note.is_none()
                && response_to.is_some()
                && note.as_deref().is_none_or(str::is_empty)
            {
                anyhow::bail!("--response-to requires --note or --note-file");
            }
            let note_confidence = confidence_change(note_confidence, clear_note_confidence);
            let note_summary = if clear_note_summary {
                Some(None)
            } else {
                note_summary.map(Some)
            };
            validate_note_modifiers(
                &note,
                note_kind.as_ref(),
                note_summary.as_ref().map(Option::as_ref),
                note_confidence,
                edit_note.as_ref(),
                response_to.is_some(),
            )?;
            cmd_provider_edit(
                actor,
                path,
                &connection,
                &id,
                ProviderEditInput {
                    title,
                    details,
                    status,
                    expected_token,
                    note,
                    note_kind: note_kind.as_deref().map(parse_note_kind).transpose()?,
                    note_summary,
                    response_to,
                    note_confidence,
                    edit_note,
                    commit_claim: CommitClaim { commits, no_commit },
                },
            )
        }
        Cmd::ProviderClose {
            connection,
            id,
            reason,
            commits,
            no_commit,
        } => cmd_provider_close(
            actor,
            path,
            &connection,
            &id,
            &reason,
            &CommitClaim { commits, no_commit },
        ),
        Cmd::ProviderAssign {
            connection,
            id,
            to,
            clear,
            me,
            reviews,
            remove_reviews,
        } => cmd_provider_assign(
            path,
            &connection,
            &id,
            to,
            clear,
            me,
            ReviewChanges {
                add: reviews,
                remove: remove_reviews,
            },
        ),
        Cmd::ProviderAdvisoryClaim {
            checkout,
            connection,
            id,
            action,
            worker,
            operation,
            expires_ms,
            provisional,
        } => cmd_provider_advisory_claim(
            path,
            &checkout,
            &connection,
            &id,
            &action,
            worker,
            operation,
            expires_ms,
            provisional,
        ),
        Cmd::ProviderRestore { connection, id } => cmd_provider_restore(path, &connection, &id),
        Cmd::ProviderReportNotWorking {
            connection,
            id,
            note,
            note_file,
            evidence,
            expected_token,
            checkout,
        } => cmd_provider_report_not_working(
            path,
            &connection,
            checkout.as_deref(),
            &id,
            note,
            note_file,
            &evidence,
            expected_token,
        ),
        Cmd::ProviderDeleteNote {
            connection,
            id,
            note_id,
        } => cmd_provider_delete_note(path, &connection, &id, &note_id),
        Cmd::ProviderOutbox {
            connection,
            json,
            cmd,
        } => super::provider_outbox::run(path, &connection, json, cmd),
        Cmd::ProviderGroups {
            connection,
            checkout,
            json,
            cmd,
        } => super::provider_groups::run(path, &connection, checkout.as_deref(), json, cmd),
        Cmd::ProviderCopy {
            id,
            to,
            operation_id,
        } => cmd_provider_transfer(path, &id, &to, &operation_id, false),
        Cmd::ProviderMove {
            id,
            to,
            operation_id,
            yes,
        } => {
            if !yes {
                bail!("provider-move requires --yes");
            }
            cmd_provider_transfer(path, &id, &to, &operation_id, true)
        }
        Cmd::Key { cmd } => cmd_key(cmd),
        Cmd::Account { cmd } => cmd_account(cmd, path),
        Cmd::NativeAuthProfile { cmd } => super::native_auth_profile::run(cmd),
        _ => misrouted("providers"),
    }
}

fn accept_feedback_synthesis(
    path: &Path,
    actor: Option<&hotsheet_ticketing::actor::MutationActor>,
    reviewed: bool,
) -> Result<()> {
    if !reviewed {
        bail!("review the draft, then pass --reviewed to accept its source cursor");
    }
    if actor.map(|actor| actor.role) != Some(hotsheet_model::AttachmentActorRole::Human) {
        bail!("accepting AI feedback synthesis requires --actor-role human");
    }
    let dir = feedback_synthesis::state_dir(FsStore::open(path)?.root())?;
    let cursor = feedback_synthesis::accept_review(&dir)?;
    println!("Marked feedback reviewed through {cursor}. Repository guidance was not published.");
    Ok(())
}

pub(crate) fn cmd_providers(path: &Path, json: bool) -> Result<()> {
    let store = FsStore::open(path)?;
    let config = ProviderConfigRegistry::for_store(store.root())?;
    let connections = config.load()?;
    let external_default = connections.iter().any(|connection| connection.default);
    let descriptor = GitProvider::new(git_connection_id(&store), store.clone())
        .with_default(!external_default)
        .descriptor();
    let mut descriptors = vec![(descriptor, false)];
    for connection in connections {
        if connection.is_external_provider() {
            descriptors.push((
                hotsheet_extsync::descriptor(&connection)?,
                connection.disabled,
            ));
        }
    }
    print_provider_descriptors(descriptors, &config, json)
}

fn cmd_linked_providers(cwd: &Path, json: bool) -> Result<()> {
    let home = hotsheet_plugins::hotsheet_home();
    let registry = CheckoutRegistry::new(home.join("checkouts.json"));
    let cwd = hotsheet_sync::paths::canonicalize(cwd)?;
    let checkout = registry
        .list()?
        .into_iter()
        .filter(|checkout| cwd.starts_with(&checkout.root))
        .max_by_key(|checkout| Path::new(&checkout.root).components().count())
        .context("no registered checkout contains the current directory")?;
    let checkout = registry.resolve(&checkout.id)?;
    let config = ProviderConfigRegistry::for_machine(&home);
    let connections = config.load()?;
    let mut descriptors = Vec::with_capacity(checkout.sources.len());
    for source in &checkout.sources {
        let is_default = checkout.default_source.as_deref() == Some(source.connection_id.as_str());
        if source.is_native_store() {
            let store = FsStore::open_without_maintenance(&source.locator)?;
            let descriptor = GitProvider::new(source.connection_id.clone(), store)
                .with_default(is_default)
                .descriptor();
            descriptors.push((descriptor, false));
        } else {
            let connection = connections
                .iter()
                .find(|connection| {
                    connection.id == source.connection_id
                        && connection.provider == source.provider
                        && connection.locator == source.locator
                })
                .with_context(|| {
                    format!(
                        "linked provider '{}' has no matching configuration",
                        source.connection_id
                    )
                })?;
            let mut descriptor = hotsheet_extsync::descriptor(connection)?;
            descriptor.default = is_default;
            descriptors.push((descriptor, connection.disabled));
        }
    }
    print_provider_descriptors(descriptors, &config, json)
}

fn print_provider_descriptors(
    mut descriptors: Vec<(ProviderDescriptor, bool)>,
    config: &ProviderConfigRegistry,
    json: bool,
) -> Result<()> {
    // HS2-50WV61: queued Jira edits need the server's durable outbox. This serverless
    // process has none, so it never reports a write-behind route it cannot accept.
    for (descriptor, _) in &mut descriptors {
        descriptor.capabilities.write_behind = false;
    }
    descriptors.sort_by(|(a, _), (b, _)| a.connection_id.cmp(&b.connection_id));
    if json {
        let descriptors: Vec<_> = descriptors
            .into_iter()
            .map(|(descriptor, _)| descriptor)
            .collect();
        println!("{}", serde_json::to_string_pretty(&descriptors)?);
    } else {
        for (descriptor, disabled) in descriptors {
            println!(
                "{}  {}  {}  {}{}",
                descriptor.connection_id,
                descriptor.provider,
                if descriptor.default { "default" } else { "" },
                descriptor.locator,
                if disabled { "  (disabled)" } else { "" }
            );
        }
        // HS2-7QPJ05: the machine's one provider configuration, which the desktop app shares.
        println!("# configuration: {}", config.path().display());
    }
    Ok(())
}

/// Headless counterpart of `PUT /providers/{connection_id}/webhook`: both call the
/// same idempotent configuration workflow and retain only a key reference.
pub(crate) fn cmd_github_webhook_setup(
    path: &Path,
    connection_id: &str,
    secret_ref: &str,
) -> Result<()> {
    let store = FsStore::open(path)?;
    let registry = ProviderConfigRegistry::for_store(store.root())?;
    let keys = KeyRegistry::new(hotsheet_plugins::hotsheet_home(), OsKeychain);
    let connection =
        hotsheet_extsync::configure_webhook(&registry, &keys, connection_id, secret_ref)?
            .connection;
    println!(
        "Configured GitHub webhook key reference for {}.",
        connection.id
    );
    println!(
        "If this source is not linked to a checkout, run `hotsheet-cli checkout add-source <CHECKOUT> {} github {}`.",
        connection.id, connection.locator
    );
    println!(
        "1. Make this server reachable through HTTPS; forward only /webhooks/github/{} to its local listener.",
        connection.id
    );
    println!(
        "2. In the provider repository {} webhook settings, set the payload URL to that HTTPS origin plus /webhooks/github/{}.",
        connection.locator, connection.id
    );
    println!(
        "3. Select application/json, the issues and issue_comment events, and the secret stored under key reference {secret_ref}. Preserve the raw request body and GitHub signature, event, and delivery headers.",
    );
    println!(
        "For site handoffs, also select push when this source matches the home checkout's GitHub.com code origin."
    );
    println!(
        "For pr-review integration (HS2-SHA5NM), also select pull_request, pull_request_review and check_suite on that code origin, so a waiting integrator wakes to run `coordination pr-sync`."
    );
    println!(
        "4. Send a synthetic test delivery, then inspect GET /providers/{}/webhook with the local server bearer; active becomes true only after a signed delivery is verified and re-read.",
        connection.id
    );
    println!(
        "5. If a delivery fails, fix reachability or credentials and redeliver it from the provider's Recent Deliveries. GitHub does not retry failed deliveries automatically."
    );
    Ok(())
}

/// Headless counterpart of `PUT /providers/{connection_id}/webhook` for Jira and
/// GitLab (HS2-J3N1TR): both call `configure_provider_webhook`. Registering the
/// remote hook needs provider admin rights and a public HTTPS origin that Hot Sheet
/// cannot verify, so the remote step is printed rather than performed.
pub(crate) fn cmd_provider_webhook_setup(
    path: &Path,
    connection_id: &str,
    secret_ref: &str,
) -> Result<()> {
    let store = FsStore::open(path)?;
    let registry = ProviderConfigRegistry::for_store(store.root())?;
    if registry
        .load()?
        .iter()
        .any(|item| item.id == connection_id && item.is_provider(ProviderKind::GitHub))
    {
        return cmd_github_webhook_setup(path, connection_id, secret_ref);
    }
    let keys = KeyRegistry::new(hotsheet_plugins::hotsheet_home(), OsKeychain);
    let connection =
        hotsheet_extsync::configure_provider_webhook(&registry, &keys, connection_id, secret_ref)?
            .connection;
    let jira = connection.is_provider(ProviderKind::Jira);
    let (label, route) = if jira {
        ("Jira", "jira")
    } else {
        ("GitLab", "gitlab")
    };
    let id = &connection.id;
    println!("Configured {label} webhook key reference for {id}.");
    println!(
        "If this source is not linked to a checkout, run `hotsheet-cli checkout add-source <CHECKOUT> {id} {} {}`.",
        connection.provider, connection.locator
    );
    println!(
        "1. Make this server reachable through HTTPS; forward only /webhooks/{route}/{id} to its local listener."
    );
    if jira {
        println!(
            "2. As a Jira administrator, open System > WebHooks and create a webhook whose URL is that HTTPS origin plus /webhooks/jira/{id}.",
        );
        println!(
            "3. Set the secret to the value stored under key reference {secret_ref}, limit it with the JQL filter project = {}, and select issue created, updated and deleted plus comment created, updated and deleted.",
            connection.locator
        );
    } else {
        println!(
            "2. As a project Maintainer of {}, open Settings > Webhooks and add a webhook whose URL is that HTTPS origin plus /webhooks/gitlab/{id}.",
            connection.locator
        );
        println!(
            "3. Set the secret token to the value stored under key reference {secret_ref} and select the Issues, Confidential issues, Comments and Confidential comments triggers."
        );
    }
    println!(
        "4. Send a test delivery for an issue in this project, then inspect GET /providers/{id}/webhook with the local server bearer; active becomes true only after a verified delivery is re-read."
    );
    println!(
        "5. If a delivery fails, fix reachability or keys; the provider retries or lets you resend recent deliveries, and Hot Sheet ignores a delivery id it already accepted."
    );
    Ok(())
}

pub(crate) fn cmd_github_sign_in(web_base: &str) -> Result<()> {
    const BUNDLED_ID: &str = include_str!("../../../hotsheet-server/github-app-client-id.txt");
    const BUNDLED_SLUG: &str = include_str!("../../../hotsheet-server/github-app-slug.txt");
    let client_id =
        hotsheet_extsync::github_app_config::client_id_for_web_base(BUNDLED_ID, web_base)
            .map_err(anyhow::Error::msg)?;
    let web_base = web_base.trim_end_matches('/');
    let client = hotsheet_extsync::GitHubDeviceClient::live(&client_id, web_base);
    let authorization = client.start()?;
    println!("Open: {}", authorization.verification_uri);
    println!("Enter code: {}", authorization.user_code);
    match hotsheet_extsync::github_app_config::install_url_for_web_base(BUNDLED_SLUG, web_base) {
        Ok(url) => println!(
            "Install the Hot Sheet GitHub App on the account or organization that owns your repositories: {url}"
        ),
        Err(instructions) => println!("Installation setup: {instructions}"),
    }
    println!(
        "Choose the repositories to grant, then run github-connect with the printed credential reference after sign-in completes."
    );
    std::io::stdout().flush()?;
    let deadline =
        std::time::Instant::now() + std::time::Duration::from_secs(authorization.expires_in);
    let mut interval = authorization.interval.max(1);
    while let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) {
        if remaining.is_zero() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(interval).min(remaining));
        match client.poll(&authorization.device_code)? {
            hotsheet_extsync::DevicePoll::Pending => {}
            hotsheet_extsync::DevicePoll::SlowDown => interval = interval.saturating_add(5),
            hotsheet_extsync::DevicePoll::Expired => {
                bail!("GitHub device code expired; run github-sign-in again")
            }
            hotsheet_extsync::DevicePoll::Denied => bail!("GitHub sign-in was denied"),
            hotsheet_extsync::DevicePoll::Authorized(bundle) => {
                let login = client.current_login(bundle.access_token.expose()).ok();
                let reference = format!(
                    "github-app-{}",
                    Ulid::new().to_string().to_ascii_lowercase()
                );
                let keys = KeyRegistry::new(hotsheet_plugins::hotsheet_home(), OsKeychain);
                hotsheet_extsync::store_device_authorization(
                    &keys,
                    &reference,
                    &client_id,
                    web_base,
                    &bundle,
                    OffsetDateTime::now_utc().unix_timestamp(),
                )?;
                if let Some(login) = login {
                    let _ = keys.record_identity(&reference, &login);
                }
                println!("Credential reference: {reference}");
                return Ok(());
            }
        }
    }
    bail!("GitHub device code expired; run github-sign-in again")
}

/// The environment variable holding the registered Atlassian app's client id.
const ATLASSIAN_CLIENT_ID_ENV: &str = "HOTSHEET_ATLASSIAN_CLIENT_ID";
/// The environment variable holding the app's registered callback URL.
const ATLASSIAN_REDIRECT_URI_ENV: &str = "HOTSHEET_ATLASSIAN_REDIRECT_URI";
/// The default environment variable holding the app's client secret, when it has one.
const ATLASSIAN_CLIENT_SECRET_ENV: &str = "HOTSHEET_ATLASSIAN_CLIENT_SECRET";

#[derive(Args)]
pub(crate) struct JiraSignInArgs {
    /// Jira Cloud site to use, such as `https://acme.atlassian.net`; required when the
    /// sign-in grants access to more than one site.
    #[arg(long, value_name = "URL")]
    site: Option<String>,
    /// Client id of the registered Atlassian OAuth 2.0 (3LO) app (default: $HOTSHEET_ATLASSIAN_CLIENT_ID).
    #[arg(long)]
    client_id: Option<String>,
    /// Callback URL registered for the app (default: $HOTSHEET_ATLASSIAN_REDIRECT_URI).
    #[arg(long, value_name = "URL")]
    redirect_uri: Option<String>,
    /// Environment variable holding the app's client secret, read only when set. The secret
    /// is never accepted as an argument.
    #[arg(long, value_name = "NAME", default_value = ATLASSIAN_CLIENT_SECRET_ENV)]
    client_secret_env: String,
    /// Credential reference to store the sign-in under; reusing one replaces that sign-in.
    /// Defaults to a new `jira-oauth-<id>` reference.
    #[arg(long)]
    credential: Option<String>,
}

/// `jira-sign-in` (HS2-HP35HT): the headless Atlassian OAuth 2.0 (3LO) sign-in. The user
/// approves in any browser on any device and pastes the redirect URL (or its code) back.
pub(crate) fn cmd_jira_sign_in(args: JiraSignInArgs) -> Result<()> {
    let JiraSignInArgs {
        site,
        client_id,
        redirect_uri,
        client_secret_env,
        credential,
    } = args;
    let from_env = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let client_id = client_id
        .or_else(|| from_env(ATLASSIAN_CLIENT_ID_ENV))
        .with_context(|| {
            format!(
                "pass --client-id or set {ATLASSIAN_CLIENT_ID_ENV} to the client id of a registered Atlassian OAuth 2.0 (3LO) app (see docs/16-external-sync-interface.md)"
            )
        })?;
    let redirect_uri = redirect_uri
        .or_else(|| from_env(ATLASSIAN_REDIRECT_URI_ENV))
        .with_context(|| {
            format!("pass --redirect-uri or set {ATLASSIAN_REDIRECT_URI_ENV} to the app's registered callback URL")
        })?;
    let client_secret = from_env(&client_secret_env).map(hotsheet_sync::secret::SecretString::new);
    let app =
        hotsheet_extsync::jira_oauth::JiraOAuthApp::new(client_id, client_secret, redirect_uri);
    let pending = hotsheet_extsync::jira_oauth::PendingSignIn::start(&app)?;
    println!("Open this URL in any browser and approve access to your Jira site:");
    println!("{}", pending.authorization_url);
    println!("Then paste the full URL your browser was redirected to (or just its code):");
    std::io::stdout().flush()?;
    let mut pasted = String::new();
    std::io::stdin()
        .read_line(&mut pasted)
        .context("reading the authorization response")?;
    let reference = credential.unwrap_or_else(|| {
        format!(
            "jira-oauth-{}",
            Ulid::new().to_string().to_ascii_lowercase()
        )
    });
    let keys = KeyRegistry::new(hotsheet_plugins::hotsheet_home(), OsKeychain);
    let signed = hotsheet_extsync::jira_oauth::complete_sign_in(
        &hotsheet_extsync::jira_oauth::JiraOAuthClient::live(app),
        &pending,
        &pasted,
        site.as_deref(),
        &keys,
        &reference,
        OffsetDateTime::now_utc().unix_timestamp(),
    )?;
    println!(
        "Signed in to {} (cloud id {}).",
        signed.site, signed.cloud_id
    );
    println!("Credential reference: {}", signed.credential_reference);
    println!(
        "Connect a project with `hotsheet-cli provider-connect jira <PROJECT-KEY> --credential {}`.",
        signed.credential_reference
    );
    Ok(())
}

/// The environment variable holding the registered GitLab application's id.
const GITLAB_CLIENT_ID_ENV: &str = "HOTSHEET_GITLAB_CLIENT_ID";
/// The environment variable holding the application's registered redirect URI.
const GITLAB_REDIRECT_URI_ENV: &str = "HOTSHEET_GITLAB_REDIRECT_URI";
/// The default environment variable holding the application's secret, when it has one.
const GITLAB_CLIENT_SECRET_ENV: &str = "HOTSHEET_GITLAB_CLIENT_SECRET";

#[derive(Args)]
pub(crate) struct GitlabSignInArgs {
    /// GitLab instance to sign in to, such as `https://git.example.com` for a self-managed
    /// instance.
    #[arg(long, value_name = "URL", default_value = hotsheet_extsync::gitlab_oauth::GITLAB_COM)]
    instance: String,
    /// Application id of the GitLab OAuth application registered on that instance (default:
    /// $HOTSHEET_GITLAB_CLIENT_ID).
    #[arg(long)]
    client_id: Option<String>,
    /// Redirect URI registered for the application (default: $HOTSHEET_GITLAB_REDIRECT_URI).
    #[arg(long, value_name = "URL")]
    redirect_uri: Option<String>,
    /// Environment variable holding the application's secret, read only when set (a
    /// non-confidential application has none). The secret is never accepted as an argument.
    #[arg(long, value_name = "NAME", default_value = GITLAB_CLIENT_SECRET_ENV)]
    client_secret_env: String,
    /// Credential reference to store the sign-in under; reusing one replaces that sign-in.
    /// Defaults to a new `gitlab-oauth-<id>` reference.
    #[arg(long)]
    credential: Option<String>,
}

/// `gitlab-sign-in` (HS2-TQJBTF): the headless GitLab OAuth sign-in (authorization code with
/// PKCE). The user approves in any browser on any device and pastes the redirect URL (or its
/// code) back.
pub(crate) fn cmd_gitlab_sign_in(args: GitlabSignInArgs) -> Result<()> {
    let GitlabSignInArgs {
        instance,
        client_id,
        redirect_uri,
        client_secret_env,
        credential,
    } = args;
    let from_env = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let client_id = client_id
        .or_else(|| from_env(GITLAB_CLIENT_ID_ENV))
        .with_context(|| {
            format!(
                "pass --client-id or set {GITLAB_CLIENT_ID_ENV} to the application id of a GitLab OAuth application registered on {instance} with the `api` scope (see docs/16-external-sync-interface.md)"
            )
        })?;
    let redirect_uri = redirect_uri
        .or_else(|| from_env(GITLAB_REDIRECT_URI_ENV))
        .with_context(|| {
            format!("pass --redirect-uri or set {GITLAB_REDIRECT_URI_ENV} to the application's registered redirect URI")
        })?;
    let client_secret = from_env(&client_secret_env).map(hotsheet_sync::secret::SecretString::new);
    let app = hotsheet_extsync::gitlab_oauth::GitLabOAuthApp::new(
        client_id,
        client_secret,
        redirect_uri,
        &instance,
    );
    let pending = hotsheet_extsync::gitlab_oauth::PendingSignIn::start(&app)?;
    println!("Open this URL in any browser and authorize access to GitLab:");
    println!("{}", pending.authorization_url);
    println!("Then paste the full URL your browser was redirected to (or just its code):");
    std::io::stdout().flush()?;
    let mut pasted = String::new();
    std::io::stdin()
        .read_line(&mut pasted)
        .context("reading the authorization response")?;
    let reference = credential.unwrap_or_else(|| {
        format!(
            "gitlab-oauth-{}",
            Ulid::new().to_string().to_ascii_lowercase()
        )
    });
    let keys = KeyRegistry::new(hotsheet_plugins::hotsheet_home(), OsKeychain);
    let signed = hotsheet_extsync::gitlab_oauth::complete_sign_in(
        &hotsheet_extsync::gitlab_oauth::GitLabOAuthClient::live(app),
        &pending,
        &pasted,
        &keys,
        &reference,
        OffsetDateTime::now_utc().unix_timestamp(),
    )?;
    println!("Signed in to {} as {}.", signed.instance, signed.username);
    println!("Credential reference: {}", signed.credential_reference);
    println!(
        "Connect a project with `hotsheet-cli provider-connect gitlab <namespace/project> --credential {}`.",
        signed.credential_reference
    );
    Ok(())
}

pub(crate) fn cmd_github_connect(path: &Path, args: GithubConnectArgs) -> Result<()> {
    let GithubConnectArgs {
        locator,
        credential,
        name,
        id,
        default: make_default,
        checkout,
        attachment_repo,
        attachment_folder,
        attachment_branch,
        no_attachments,
        api_base: reviewed_api_base,
        public_api,
        group_labels,
    } = args;
    let (locator, credential) = (locator.as_str(), credential.as_str());
    let attachments = GitHubAttachmentChange::from_flags(
        attachment_repo,
        attachment_folder,
        attachment_branch,
        no_attachments,
    );
    let store = FsStore::open(path)?;
    let home = hotsheet_plugins::hotsheet_home();
    let keys = KeyRegistry::new(&home, OsKeychain);
    let raw = keys
        .get(credential)
        .with_context(|| format!("credential reference '{credential}' was not found"))?;
    let checkout_registry =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"));
    if let Some(reference) = &checkout {
        checkout_registry.resolve(reference)?;
    }
    let registry = ProviderConfigRegistry::for_store(store.root())?;
    let connections = registry.load()?;
    let existing = match id.as_deref() {
        Some(id) => connections.iter().find(|item| item.id == id),
        None => connections.iter().find(|item| {
            item.is_provider(ProviderKind::GitHub) && item.locator.eq_ignore_ascii_case(locator)
        }),
    };
    if existing.is_some_and(|item| !item.is_provider(ProviderKind::GitHub)) {
        bail!("connection id is already used by another provider");
    }
    if existing.is_some_and(|item| !item.locator.eq_ignore_ascii_case(locator)) {
        bail!(
            "an existing connection id cannot be retargeted to another repository; create a new connection"
        );
    }
    let connection_id = id.unwrap_or_else(|| {
        existing.map(|item| item.id.clone()).unwrap_or_else(|| {
            hotsheet_ticketing::generate_connection_id(&connections, "github", locator)
        })
    });
    use hotsheet_ticketing::github_endpoint::{Decision, Endpoint, Intent, Observation, State};
    // Provenance is selected before either registry write. Legacy endpoints whose
    // fixed value disagrees with a known site require an explicit review flag.
    let site = github_site_from_saved_credential(&raw)?;
    let durable_site = keys.list().ok().and_then(|entries| {
        entries
            .into_iter()
            .find(|entry| entry.provider == credential)
            .and_then(|entry| entry.site)
    });
    if let (Some(bundle_site), Some(metadata_site)) = (&site, &durable_site) {
        let normalized = hotsheet_ticketing::github_origin::normalize_web_base(metadata_site)
            .map_err(anyhow::Error::msg)?;
        if normalized != *bundle_site {
            bail!("GitHub sign-in site changed; review the endpoint before reconnecting");
        }
    }
    let inferred_endpoint = site
        .as_ref()
        .map(|site| hotsheet_ticketing::github_origin::api_base_for_web_origin(site))
        .transpose()
        .map_err(anyhow::Error::msg)?
        .flatten()
        .map_or(Endpoint::Public, Endpoint::Url);
    let state = existing.map(State::load).transpose()?.flatten();
    let (endpoint, intent) = if let Some(api_base) = reviewed_api_base {
        let endpoint = Endpoint::Url(api_base);
        (
            endpoint.clone(),
            Intent::Explicit {
                credential_ref: credential.into(),
                endpoint,
            },
        )
    } else if public_api {
        (
            Endpoint::Public,
            Intent::Explicit {
                credential_ref: credential.into(),
                endpoint: Endpoint::Public,
            },
        )
    } else if let Some(state) = &state {
        match &state.decision {
            Decision::Explicit { endpoint, .. } => (
                endpoint.clone(),
                Intent::Explicit {
                    credential_ref: credential.into(),
                    endpoint: endpoint.clone(),
                },
            ),
            Decision::Inferred {
                endpoint, origin, ..
            } => (
                endpoint.clone(),
                Intent::InferSite {
                    credential_ref: credential.into(),
                    endpoint: endpoint.clone(),
                    origin: origin.clone(),
                },
            ),
            Decision::LegacyUnknown { endpoint, .. } => {
                if site.is_some() && *endpoint != inferred_endpoint {
                    bail!(
                        "legacy GitHub endpoint needs review; rerun with --public-api or --api-base URL"
                    );
                }
                (endpoint.clone(), Intent::Legacy)
            }
        }
    } else if let Some(existing) = existing {
        let endpoint = Endpoint::from_record(existing)?;
        if site.is_some() && endpoint != inferred_endpoint {
            bail!("legacy GitHub endpoint needs review; rerun with --public-api or --api-base URL");
        }
        (endpoint, Intent::Legacy)
    } else if let Some(origin) = &site {
        if durable_site.is_some() {
            (
                inferred_endpoint.clone(),
                Intent::InferSite {
                    credential_ref: credential.into(),
                    endpoint: inferred_endpoint,
                    origin: origin.clone(),
                },
            )
        } else {
            (inferred_endpoint, Intent::Legacy)
        }
    } else {
        (Endpoint::Public, Intent::Legacy)
    };
    let observation =
        durable_site.map_or(Observation::Unavailable, |site| Observation::Available {
            credential_ref: credential.into(),
            site,
        });
    let mut settings = serde_json::json!({"credential":{"secret":credential}});
    if let Endpoint::Url(api_base) = endpoint {
        settings["api_base"] = api_base.into();
    }
    // A reconnect keeps the existing assets repository unless the flags change it.
    let attachment_repository = match attachments {
        GitHubAttachmentChange::Set {
            repository,
            folder,
            branch,
        } => Some(
            hotsheet_extsync::GitHubAttachmentRepository::new(
                &repository,
                folder.as_deref(),
                branch.as_deref(),
            )
            .map_err(anyhow::Error::msg)?,
        ),
        GitHubAttachmentChange::Remove => None,
        GitHubAttachmentChange::Keep => existing
            .map(|item| hotsheet_extsync::GitHubAttachmentRepository::from_settings(&item.settings))
            .transpose()
            .map_err(anyhow::Error::msg)?
            .flatten(),
    };
    if let Some(repository) = &attachment_repository {
        repository.write_settings(&mut settings);
    }
    if let Some(switch) = group_labels {
        switch.write(&mut settings);
    }
    let connection = hotsheet_ticketing::ProviderConnection {
        id: connection_id.clone(),
        provider: "github".into(),
        locator: locator.into(),
        name: Some(name.unwrap_or_else(|| {
            existing
                .and_then(|item| item.name.clone())
                .unwrap_or_else(|| "GitHub Issues".into())
        })),
        default: make_default || existing.is_some_and(|item| item.default),
        settings,
        disabled: existing.is_some_and(|item| item.disabled),
    };
    let connection = hotsheet_extsync::connect_github_source(
        &registry,
        connection,
        checkout
            .as_deref()
            .map(|reference| hotsheet_extsync::CheckoutLink {
                registry: &checkout_registry,
                reference,
                make_default,
            }),
        hotsheet_extsync::ConnectMode::Reconnect,
        intent,
        &observation,
    )?;
    println!("Connected GitHub Issues as '{}'.", connection.id);
    match attachment_repository {
        Some(repository) => println!(
            "Attachments: {} ({}/ on {})",
            repository.repository,
            if repository.folder.is_empty() {
                "."
            } else {
                repository.folder.as_str()
            },
            repository.branch
        ),
        None => println!("Attachments: off (configure with --attachment-repo OWNER/REPO)"),
    }
    println!("{}", group_labels_line(&connection));
    Ok(())
}

pub(crate) fn cmd_github_recover(path: &Path, args: GithubRecoverArgs) -> Result<()> {
    let store = FsStore::open(path)?;
    let home = hotsheet_plugins::hotsheet_home();
    let providers = ProviderConfigRegistry::for_store(store.root())?;
    let checkouts =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"));
    let action = if args.compensate {
        hotsheet_extsync::RecoverGithubLink::Compensate
    } else {
        hotsheet_extsync::RecoverGithubLink::Resume
    };
    match hotsheet_extsync::recover_github_link(&providers, &checkouts, &args.connection, action)? {
        hotsheet_extsync::GithubLinkRecovery::Finalized(connection) => {
            println!("Completed GitHub source '{}' checkout link.", connection.id);
        }
        hotsheet_extsync::GithubLinkRecovery::Compensated(
            hotsheet_ticketing::github_endpoint::Compensation::Restored(connection),
        ) => {
            println!(
                "Restored GitHub source '{}' before its pending link.",
                connection.id
            );
        }
        hotsheet_extsync::GithubLinkRecovery::Compensated(
            hotsheet_ticketing::github_endpoint::Compensation::Removed,
        ) => {
            println!("Removed the unlinked GitHub source '{}'.", args.connection);
        }
        hotsheet_extsync::GithubLinkRecovery::Compensated(
            hotsheet_ticketing::github_endpoint::Compensation::Retained(_),
        ) => {
            bail!("GitHub source changed during recovery; inspect it again");
        }
    }
    Ok(())
}

#[cfg(test)]
fn github_api_base_from_saved_credential(raw: &str) -> Result<Option<String>> {
    let Some(stored) = serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .filter(|value| {
            value.get("kind").and_then(serde_json::Value::as_str) == Some("github_app")
        })
    else {
        return Ok(None);
    };
    let Some(web_base) = stored.get("web_base") else {
        // Older bundles without site metadata retain the existing default/fallback.
        return Ok(None);
    };
    let web_base = web_base
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("GitHub web base must be an origin string"))?;
    hotsheet_ticketing::github_origin::api_base_for_web_origin(web_base).map_err(anyhow::Error::msg)
}

fn github_site_from_saved_credential(raw: &str) -> Result<Option<String>> {
    let Some(stored) = serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .filter(|value| {
            value.get("kind").and_then(serde_json::Value::as_str) == Some("github_app")
        })
    else {
        return Ok(None);
    };
    let Some(web_base) = stored.get("web_base") else {
        return Ok(None);
    };
    let web_base = web_base
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("GitHub web base must be an origin string"))?;
    Ok(Some(
        hotsheet_ticketing::github_origin::normalize_web_base(web_base)
            .map_err(anyhow::Error::msg)?,
    ))
}

pub(crate) fn cmd_provider_attach(
    path: &Path,
    connection: &str,
    id: &str,
    files: &[PathBuf],
) -> Result<()> {
    let provider = configured_provider(path, connection)?;
    if !provider.descriptor().capabilities.attachments {
        bail!(
            "provider connection '{connection}' does not support attachments{}",
            if provider.descriptor().is_provider(ProviderKind::GitHub) {
                "; configure an assets repository with `github-connect --attachment-repo OWNER/REPO`"
            } else {
                ""
            }
        );
    }
    let batch_id = hotsheet_model::Ulid::new().to_string();
    let mut ticket = None;
    for file in files {
        let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
        let filename = file
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| anyhow::anyhow!("{} has no UTF-8 file name", file.display()))?
            .to_string();
        ticket = Some(
            provider.add_attachment(
                id,
                hotsheet_ticketing::wire::ApiAttachment {
                    id: hotsheet_model::Ulid::new().to_string(),
                    filename,
                    created_at: OffsetDateTime::now_utc()
                        .format(&time::format_description::well_known::Rfc3339)?,
                    batch_id: (files.len() > 1).then(|| batch_id.clone()),
                    batch_label: None,
                    actor: None,
                    purpose: None,
                    annotations: vec![],
                    crop: None,
                    revision: None,
                },
                bytes,
            )?,
        );
    }
    println!("{}", serde_json::to_string_pretty(&ticket)?);
    Ok(())
}

pub(crate) fn cmd_provider_ls(path: &Path, connection: &str) -> Result<()> {
    let tickets = configured_provider(path, connection)?.query(&TicketQuery::default())?;
    println!("{}", serde_json::to_string_pretty(&tickets)?);
    Ok(())
}

pub(crate) fn cmd_provider_get(
    path: &Path,
    connection: &str,
    id: &str,
    checkout: Option<&str>,
) -> Result<()> {
    let ticket = if let Some(checkout) = checkout {
        with_installed_sources(path, |sources| {
            Ok(sources.read(checkout, connection, |provider| provider.get(id))?)
        })?
    } else {
        configured_provider(path, connection)?.get(id)?
    };
    println!("{}", serde_json::to_string_pretty(&ticket)?);
    Ok(())
}

#[derive(Args)]
pub(crate) struct InstalledProviderAttachArgs {
    /// Machine-installed code plugin id.
    package: String,
    /// Provider-native project locator.
    locator: String,
    /// An existing checkout id, alias, or root.
    #[arg(long)]
    checkout: String,
    /// JSON file with manifest-declared settings and scoped credential references.
    #[arg(long)]
    settings: Option<PathBuf>,
    /// Emit the resulting connection id as JSON.
    #[arg(long)]
    json: bool,
}

fn cmd_provider_attach_plugin(path: &Path, args: InstalledProviderAttachArgs) -> Result<()> {
    let values = match args.settings {
        Some(path) => serde_json::from_slice(&std::fs::read(path)?)
            .map_err(|_| anyhow::anyhow!("invalid installed ticket-source settings JSON"))?,
        None => hotsheet_extsync::InstalledSourceSettings::default(),
    };
    let row = with_installed_sources(path, |sources| {
        Ok(sources.attach(&args.checkout, &args.package, &args.locator, values)?)
    })?;
    if args.json {
        println!(
            "{}",
            serde_json::json!({"connection_id": row.id, "disabled": row.disabled})
        );
    } else {
        println!("Attached '{}' to checkout '{}'.", row.id, args.checkout);
    }
    Ok(())
}

pub(crate) fn with_installed_sources<T>(
    path: &Path,
    run: impl FnOnce(&hotsheet_extsync::InstalledTicketSources<'_, OsKeychain>) -> Result<T>,
) -> Result<T> {
    let store = FsStore::open(path)?;
    let home = hotsheet_plugins::hotsheet_home();
    let providers = ProviderConfigRegistry::for_store_in(&home, store.root())?;
    let checkouts = CheckoutRegistry::new(home.join("checkouts.json"));
    let keys = KeyRegistry::new(&home, OsKeychain);
    run(&hotsheet_extsync::InstalledTicketSources::new(
        &home,
        &providers,
        &checkouts,
        &keys,
        "hotsheet-cli",
        env!("CARGO_PKG_VERSION"),
    ))
}

pub(crate) fn cmd_feedback_synthesis_prepare(path: &Path, connections: &[String]) -> Result<()> {
    let store = FsStore::open(path)?;
    let git_id = git_connection_id(&store);
    let configs = ProviderConfigRegistry::for_store(store.root())?.load()?;
    let mut selected = connections.to_vec();
    selected.sort();
    selected.dedup();
    let mut rows = Vec::new();
    let mut errors = Vec::new();
    for connection in &selected {
        let result = (|| -> Result<Vec<hotsheet_ticketing::AiFeedbackRecord>> {
            if connection != &git_id {
                let config = configs
                    .iter()
                    .find(|item| item.id == *connection)
                    .ok_or_else(|| {
                        anyhow::anyhow!("provider connection '{connection}' was not found")
                    })?;
                if config.disabled {
                    bail!("provider connection '{connection}' is disabled");
                }
                if !hotsheet_extsync::descriptor(config)?
                    .capabilities
                    .ai_feedback
                {
                    bail!(
                        "provider connection '{connection}' does not support AI feedback retrieval"
                    );
                }
            }
            Ok(configured_provider(store.root(), connection)?.ai_feedback_records()?)
        })();
        match result {
            Ok(mut records) => rows.append(&mut records),
            Err(error) => errors.push((connection.clone(), error.to_string())),
        }
    }
    if errors.len() == selected.len() {
        for (connection, error) in &errors {
            eprintln!("{connection}: {error}");
        }
        bail!("no selected provider could supply AI feedback");
    }
    let dir = feedback_synthesis::state_dir(store.root())?;
    match feedback_synthesis::prepare(&dir, &selected, rows, &errors)? {
        Some(draft) => println!("Review draft: {}", draft.display()),
        None if errors.is_empty() => println!("No new AI feedback for the selected providers."),
        None => println!(
            "No new readable AI feedback; {} provider(s) unavailable.",
            errors.len()
        ),
    }
    for (connection, error) in errors {
        eprintln!("{connection}: {error}");
    }
    Ok(())
}

pub(crate) fn cmd_provider_set_disabled(
    path: &Path,
    connection: &str,
    disabled: bool,
) -> Result<()> {
    let store = FsStore::open(path)?;
    ProviderConfigRegistry::for_store(store.root())?
        .set_disabled(connection, disabled)?
        .ok_or_else(|| anyhow::anyhow!("provider connection '{connection}' was not found"))?;
    println!(
        "Provider connection '{connection}' is {}.",
        if disabled { "disabled" } else { "enabled" }
    );
    Ok(())
}

pub(crate) fn cmd_provider_remove(path: &Path, connection: &str, json: bool) -> Result<()> {
    let store = FsStore::open(path)?;
    if connection == git_connection_id(&store) {
        anyhow::bail!(
            "'{connection}' is this store's git ticket source, not an external provider connection"
        );
    }
    let home = hotsheet_plugins::hotsheet_home();
    let report = hotsheet_ticketing::connection_removal::remove_provider_connection(
        &ProviderConfigRegistry::for_store(store.root())?,
        &hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json")),
        connection,
    )?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    if report.removed_connection {
        println!("Removed provider connection '{connection}'.");
    } else {
        println!("Provider connection '{connection}' was already removed.");
    }
    for checkout in &report.unlinked_checkouts {
        println!("Unlinked it from checkout {checkout}.");
    }
    if let Some(credential) = &report.kept_credential {
        println!(
            "Account '{credential}' stays signed in; sign out with `hotsheet account sign-out {credential}`."
        );
    }
    Ok(())
}

pub(crate) fn cmd_provider_new(path: &Path, connection: &str, draft: ProviderDraft) -> Result<()> {
    let ticket = configured_provider(path, connection)?.create(
        MutationContext {
            now: now_ts(),
            generated_id: Ulid::new(),
        },
        draft,
    )?;
    println!("{}", serde_json::to_string_pretty(&ticket)?);
    Ok(())
}

pub(crate) fn cmd_provider_edit(
    actor: Option<&hotsheet_ticketing::actor::MutationActor>,
    path: &Path,
    connection: &str,
    id: &str,
    input: ProviderEditInput,
) -> Result<()> {
    let provider = configured_provider(path, connection)?;
    if input.edit_note.is_some()
        && input.note_kind.is_some()
        && !provider.descriptor().capabilities.note_kind_edit
    {
        bail!("provider connection '{connection}' does not support note_kind_edit");
    }
    if input.edit_note.is_some()
        && input.note_summary.is_some()
        && !provider.descriptor().capabilities.note_kind_edit
    {
        bail!("provider connection '{connection}' does not support note_summary_edit");
    }
    // HS2-J4G9GB: name the precise missing capability before the general note-edit one.
    if input.edit_note.is_some()
        && input.response_to.is_some()
        && !provider.descriptor().capabilities.note_response_link
    {
        bail!("provider connection '{connection}' does not support note_response_link");
    }
    if input.edit_note.is_some() && !provider.supports_note_edit() {
        bail!("provider connection '{connection}' does not support note editing");
    }
    let status = input.status.as_deref().map(parse_status_str).transpose()?;
    let remote = if actor.is_some_and(hotsheet_ticketing::actor::MutationActor::is_ai)
        && status == Some(hotsheet_model::Status::Completed)
    {
        let current = provider.get(id)?;
        let scores_now = match &input.edit_note {
            Some(_) => matches!(input.note_confidence, Some(Some(_))),
            None => input.note.is_some() && input.note_confidence.flatten().is_some(),
        };
        let completes = hotsheet_ticketing::actor::completes(current.status, status);
        hotsheet_ticketing::actor::check_completion(
            actor,
            &current.slug,
            completes,
            scores_now || hotsheet_ticketing::actor::api_scored_in_current_cycle(&current),
        )?;
        check_remote_commits(
            actor,
            completes,
            &current.slug,
            path,
            connection,
            &input.commit_claim,
        )?
    } else {
        completion_remote::Outcome::NotApplicable
    };
    let now = now_ts();
    let mut ticket = provider.update(
        id,
        now.clone(),
        ProviderPatch {
            expected_token: input.expected_token,
            title: input.title,
            details: input.details,
            status,
            actor: hotsheet_ticketing::actor::note_actor(actor),
            ..Default::default()
        },
    )?;
    let mut marker_warning = Vec::new();
    if let Some(note_id) = input.edit_note {
        let edit = ops::NoteEditInput {
            kind: input.note_kind,
            text: input.note,
            summary: input.note_summary,
            confidence: input.note_confidence,
            actor: hotsheet_ticketing::actor::note_actor(actor),
            allow_feedback_prompt_edit: false,
            response_to: input.response_to,
        };
        if !edit.is_empty() {
            ticket = provider.edit_note_with_metadata(id, &note_id, now, edit)?;
            marker_warning =
                hotsheet_ticketing::wire::api_note_feedback_marker_warning(&ticket, &note_id);
        }
    } else if let Some(note) = input.note {
        marker_warning = ops::note_feedback_warnings(
            input.note_kind.unwrap_or(NoteKind::Regular),
            input.note_kind.is_some(),
            matches!(input.response_to, Some(Some(_))),
            actor.is_some_and(hotsheet_ticketing::actor::MutationActor::is_ai),
            &note,
        );
        ticket = provider.add_note_with_metadata(
            id,
            MutationContext {
                now,
                generated_id: Ulid::new(),
            },
            input.note_kind.unwrap_or(NoteKind::Regular),
            ops::NoteMetadataInput {
                kind_explicit: input.note_kind.is_some(),
                human_edited: false,
                summary: input.note_summary.flatten(),
                confidence: input.note_confidence.flatten(),
                actor: hotsheet_ticketing::actor::note_actor(actor),
                ai_feedback: None,
                response_to: input.response_to.flatten(),
            },
            note,
        )?;
    }
    if let Some(recorded) =
        completion_remote::record_provider(provider.as_ref(), id, now_ts(), actor, &remote)?
    {
        ticket = recorded;
    }
    // HS2-C1CFSH: an explicit regular note never opens a request; HS2-4ZC8VT: an AI
    // question stored as regular, or a request citing a note id. Say so on stderr and in
    // the JSON result.
    for warning in marker_warning {
        eprintln!("warning: {warning}");
        ticket.warnings.push(warning);
    }
    ticket.warnings.extend(remote.warning().map(str::to_owned));
    println!("{}", serde_json::to_string_pretty(&ticket)?);
    Ok(())
}

/// Close a provider-native ticket. An AI `completed` close needs a scored completion cycle
/// (HS2-RD4M29) and its commits on the remote (HS2-Z0VYZ5), as `close` does for a Git store.
pub(crate) fn cmd_provider_close(
    actor: Option<&hotsheet_ticketing::actor::MutationActor>,
    path: &Path,
    connection: &str,
    id: &str,
    reason: &str,
    commit_claim: &CommitClaim,
) -> Result<()> {
    let reason = parse_close_reason(reason)?;
    let provider = configured_provider(path, connection)?;
    let remote = if actor.is_some_and(hotsheet_ticketing::actor::MutationActor::is_ai) {
        let current = provider.get(id)?;
        let completes = hotsheet_ticketing::actor::close_completes(current.status, reason);
        hotsheet_ticketing::actor::check_completion(
            actor,
            &current.slug,
            completes,
            hotsheet_ticketing::actor::api_scored_in_current_cycle(&current),
        )?;
        check_remote_commits(
            actor,
            completes,
            &current.slug,
            path,
            connection,
            commit_claim,
        )?
    } else {
        completion_remote::Outcome::NotApplicable
    };
    let mut ticket = provider.close(id, now_ts(), reason, None)?;
    if let Some(recorded) =
        completion_remote::record_provider(provider.as_ref(), id, now_ts(), actor, &remote)?
    {
        ticket = recorded;
    }
    ticket.warnings.extend(remote.warning().map(str::to_owned));
    println!("{}", serde_json::to_string_pretty(&ticket)?);
    Ok(())
}

/// HS2-Z0VYZ5: an AI completion of a provider ticket must have its commits on the remote.
/// The code checkout is a registered checkout linking `connection` (or, for this store's
/// Git connection, linked to the store), preferring the one containing the working
/// directory; without one the check is skipped with a warning.
fn check_remote_commits(
    actor: Option<&hotsheet_ticketing::actor::MutationActor>,
    completes: bool,
    slug: &str,
    store_path: &Path,
    connection: &str,
    claim: &CommitClaim,
) -> Result<completion_remote::Outcome> {
    if !completes || !actor.is_some_and(hotsheet_ticketing::actor::MutationActor::is_ai) {
        return Ok(completion_remote::Outcome::NotApplicable);
    }
    let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
        hotsheet_ticketing::machine_home::hotsheet_home().join("checkouts.json"),
    );
    let store_root = FsStore::open(store_path)
        .ok()
        .filter(|store| git_connection_id(store) == connection)
        .map(|store| store.root().to_path_buf());
    let mut candidates = completion_remote::provider_checkout_candidates(
        &registry,
        connection,
        store_root.as_deref(),
        None,
    );
    if let Ok(cwd) = std::env::current_dir() {
        let cwd = hotsheet_sync::paths::canonicalize(&cwd).unwrap_or(cwd);
        candidates.sort_by_key(|root| {
            !hotsheet_sync::paths::canonicalize(root).is_ok_and(|root| cwd.starts_with(root))
        });
    }
    let repo = completion_remote::provider_code_checkout_from(&candidates, store_root.as_deref());
    let outcome = completion_remote::check(actor, completes, slug, repo.as_deref(), claim, true)?;
    if let Some(warning) = outcome.warning() {
        eprintln!("warning: {warning}");
    }
    Ok(outcome)
}

/// The review-request changes of one `provider-assign` (HS2-GWT24J): `email:kind` requests
/// to add and selectors (request id or email) to remove first.
pub(crate) struct ReviewChanges {
    pub(crate) add: Vec<String>,
    pub(crate) remove: Vec<String>,
}

pub(crate) fn cmd_provider_assign(
    path: &Path,
    connection: &str,
    id: &str,
    to: Vec<String>,
    clear: bool,
    me: bool,
    reviews: ReviewChanges,
) -> Result<()> {
    let ReviewChanges {
        add: review,
        remove: remove_reviews,
    } = reviews;
    let provider = configured_provider(path, connection)?;
    let capabilities = provider.descriptor().capabilities;
    if !capabilities.assignment {
        bail!("provider connection '{connection}' does not support assignment");
    }
    if me {
        let ticket = provider.assign_current_user(id)?;
        println!("{}", serde_json::to_string_pretty(&ticket)?);
        return Ok(());
    }
    if (!review.is_empty() || !remove_reviews.is_empty()) && !capabilities.review_requests {
        bail!("provider connection '{connection}' does not support review requests");
    }
    if !clear && to.is_empty() && review.is_empty() && remove_reviews.is_empty() {
        bail!("provide --to, --clear, --me, --review, or --remove-review");
    }
    let assignees = if clear {
        Some(Vec::new())
    } else if to.is_empty() {
        None
    } else {
        Some(to)
    };
    let at = now_ts();
    let reviews = review
        .iter()
        .map(|spec| {
            let (who, kind) = spec
                .split_once(':')
                .with_context(|| format!("--review expects email:kind, got '{spec}'"))?;
            Ok(ReviewRequest {
                who: who.to_owned(),
                kind: parse_review_kind(kind)?,
                by: Ulid::new(),
                at: at.clone(),
                requested_by: None,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let ticket = provider.assign_changes(id, at, assignees, reviews, remove_reviews)?;
    println!("{}", serde_json::to_string_pretty(&ticket)?);
    Ok(())
}

#[allow(clippy::too_many_arguments)] // HS2-BPKM76: CLI arguments remain explicit for headless replay.
pub(crate) fn cmd_provider_advisory_claim(
    path: &Path,
    checkout_ref: &str,
    connection: &str,
    id: &str,
    action: &str,
    worker: Option<String>,
    operation: Option<String>,
    expires_ms: Option<i64>,
    provisional: bool,
) -> Result<()> {
    let home = hotsheet_plugins::hotsheet_home();
    let checkout =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"))
            .resolve(checkout_ref)?;
    if !checkout
        .sources
        .iter()
        .any(|source| source.connection_id == connection && source.is_provider(ProviderKind::Jira))
    {
        bail!(
            "Jira source '{connection}' is not linked to checkout '{}'",
            checkout.id
        );
    }
    let provider = configured_provider(path, connection)?;
    if !provider.descriptor().capabilities.advisory_claims {
        bail!("provider connection '{connection}' does not support advisory claims");
    }
    let ticket = TicketRef {
        connection_id: connection.into(),
        native_id: id.into(),
    };
    let now_ms = now_epoch().saturating_mul(1000);
    let mut ledger =
        AdvisoryClaimLedger::open(home.join("advisory_claims").join("provisional.sqlite"))?;
    if action == "status" {
        if provisional || worker.is_some() || operation.is_some() || expires_ms.is_some() {
            bail!("status takes no claim mutation options");
        }
        let queued = ledger.for_ticket(&checkout.id, connection, id)?;
        for entry in queued.into_iter().take(16) {
            if entry.created_at.saturating_add(7 * 24 * 60 * 60) < now_epoch()
                || matches!(&entry.event.kind, AdvisoryClaimEventKind::Claim { expires_unix_ms } if *expires_unix_ms <= now_ms)
            {
                ledger.settle(&entry, ClaimReplayState::Expired)?;
                continue;
            }
            let before = match provider.advisory_claims(id, now_ms, 60_000) {
                Ok(value) => value,
                Err(_) => break,
            };
            let own = before.claims.iter().any(|claim| {
                claim.worker == entry.event.worker && claim.operation_id == entry.event.operation_id
            });
            if entry.state == ClaimReplayState::NeedsAttention {
                if own && !before.conflicted {
                    ledger.settle(&entry, ClaimReplayState::Confirmed)?;
                }
                continue;
            }
            let state = if own {
                Some(ClaimReplayState::Confirmed)
            } else if before.conflicted || !before.claims.is_empty() {
                Some(ClaimReplayState::NeedsAttention)
            } else {
                match provider.append_advisory_claim_event(id, &entry.event, now_ms, 60_000) {
                    Ok(after)
                        if !after.conflicted
                            && after.claims.iter().any(|claim| {
                                claim.worker == entry.event.worker
                                    && claim.operation_id == entry.event.operation_id
                            }) =>
                    {
                        Some(ClaimReplayState::Confirmed)
                    }
                    Ok(_) | Err(hotsheet_ticketing::ProviderError::Conflict { .. }) => {
                        Some(ClaimReplayState::NeedsAttention)
                    }
                    Err(_) => None,
                }
            };
            if let Some(state) = state {
                ledger.settle(&entry, state)?;
            }
        }
    } else {
        let worker = worker.context("--worker is required")?;
        let operation_id = operation.context("--operation is required")?;
        let kind = match action {
            "claim" => AdvisoryClaimEventKind::Claim {
                expires_unix_ms: expires_ms.context("--expires-ms is required")?,
            },
            "renew" => AdvisoryClaimEventKind::Renew {
                expires_unix_ms: expires_ms.context("--expires-ms is required")?,
            },
            "release" => {
                if expires_ms.is_some() {
                    bail!("release takes no --expires-ms");
                }
                AdvisoryClaimEventKind::Release
            }
            _ => bail!("unknown advisory claim action"),
        };
        let event = AdvisoryClaimEvent {
            ticket,
            worker,
            operation_id,
            provider_order: 0,
            kind,
        };
        if !valid_write_event(&event, &event.ticket, now_ms) {
            bail!("invalid advisory claim event");
        }
        if provisional {
            if !matches!(event.kind, AdvisoryClaimEventKind::Claim { .. }) {
                bail!("only a claim can be provisional");
            }
            ledger.admit(&checkout.id, &event, now_epoch())?;
        } else {
            if !ledger.for_ticket(&checkout.id, connection, id)?.is_empty() {
                bail!("unresolved provisional claim; reconcile before writing");
            }
            provider.append_advisory_claim_event(id, &event, now_ms, 60_000)?;
        }
    }
    let pending = ledger.for_ticket(&checkout.id, connection, id)?;
    let remote = provider.advisory_claims(id, now_ms, 60_000);
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "project_scope": checkout.id,
            "ticket": format!("{connection}:{id}"),
            "provisional": !pending.is_empty(),
            "automatic_handoff_safe": pending.is_empty() && remote.as_ref().is_ok_and(|value| !value.conflicted),
            "pending_operation_ids": pending.iter().map(|entry| &entry.event.operation_id).collect::<Vec<_>>(),
            "remote_projection": remote.ok(),
        }))?
    );
    Ok(())
}

pub(crate) fn cmd_provider_restore(path: &Path, connection: &str, id: &str) -> Result<()> {
    let store = FsStore::open(path)?;
    let git_id = git_connection_id(&store);
    if connection != git_id {
        // GitHub Issues (GH-5), GitLab (HS2-DBKM89), and Jira (HS2-73Z1R8) restore from their
        // own Trash; other providers refuse by capability name.
        let restored = configured_provider(path, connection)?.restore(id, now_ts())?;
        println!("{}", serde_json::to_string_pretty(&restored)?);
        return Ok(());
    }
    let ticket =
        ops::resolve(&store, id)?.ok_or_else(|| anyhow::anyhow!("no ticket matching '{id}'"))?;
    ops::restore(&store, &ticket.id, now_ts())?;
    let restored = GitProvider::new(git_id, store).get(id)?;
    println!("{}", serde_json::to_string_pretty(&restored)?);
    Ok(())
}

#[allow(clippy::too_many_arguments)] // reason: one argument per CLI flag (HS2-9953F3)
pub(crate) fn cmd_provider_report_not_working(
    path: &Path,
    connection: &str,
    checkout: Option<&str>,
    id: &str,
    note: Option<String>,
    note_file: Option<PathBuf>,
    files: &[PathBuf],
    expected_token: Option<String>,
) -> Result<()> {
    let ticket = super::provider_groups::with_connection(path, connection, checkout, |provider| {
        if !provider.descriptor().capabilities.not_working_report {
            bail!(
                "provider connection '{connection}' does not support an atomic Not Working report"
            );
        }
        let note = read_note_input(note, note_file, false)?
            .and_then(|text| (!text.trim().is_empty()).then(|| (Ulid::new(), text)));
        if note.is_none() && files.is_empty() {
            bail!("a Not Working report requires a note or at least one evidence attachment");
        }
        let at = now_ts();
        let evidence = files
            .iter()
            .map(|file| {
                let filename = file
                    .file_name()
                    .and_then(|name| name.to_str())
                    .with_context(|| format!("invalid evidence filename {}", file.display()))?;
                Ok(hotsheet_ticketing::ProviderEvidence {
                    id: Ulid::new(),
                    filename: filename.to_owned(),
                    created_at: at.clone(),
                    bytes: std::fs::read(file)
                        .with_context(|| format!("reading evidence {}", file.display()))?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(provider.report_not_working(
            id,
            at,
            hotsheet_ticketing::NotWorkingReport {
                expected_token,
                note,
                evidence,
            },
        )?)
    })?;
    println!("{}", serde_json::to_string_pretty(&ticket)?);
    Ok(())
}

pub(crate) fn cmd_provider_transfer(
    src_path: &Path,
    id: &str,
    to: &Path,
    operation_id: &str,
    move_source: bool,
) -> Result<()> {
    let source_store = FsStore::open(src_path)?;
    let destination_store =
        FsStore::open(to).with_context(|| format!("opening destination store {}", to.display()))?;
    let source_id = git_connection_id(&source_store);
    let destination_id = git_connection_id(&destination_store);
    let source_ticket = ops::resolve(&source_store, id)?
        .ok_or_else(|| anyhow::anyhow!("no ticket matching '{id}'"))?;
    let registry = ProviderRegistry::default();
    registry.register(Arc::new(GitProvider::new(source_id.clone(), source_store)))?;
    registry.register(Arc::new(GitProvider::new(
        destination_id.clone(),
        destination_store,
    )))?;
    let source = TicketRef {
        connection_id: source_id,
        native_id: source_ticket.id.to_string(),
    };
    let outcome = if move_source {
        move_between(&registry, source, &destination_id, operation_id, now_ts())?
    } else {
        copy_between(&registry, source, &destination_id, operation_id, now_ts())?
    };
    println!(
        "{} {} -> {} (operation {})",
        if move_source { "Moved" } else { "Copied" },
        outcome.source.qualified(),
        outcome.destination.qualified(),
        outcome.operation_id
    );
    Ok(())
}

pub(crate) fn cmd_provider_delete_note(
    path: &Path,
    connection: &str,
    id: &str,
    note_id: &str,
) -> Result<()> {
    let provider = configured_provider(path, connection)?;
    if !provider.supports_note_delete() {
        bail!("provider connection '{connection}' does not support note deletion");
    }
    let ticket = provider.delete_note(id, note_id, now_ts())?;
    println!("{}", serde_json::to_string_pretty(&ticket)?);
    Ok(())
}

/// `hotsheet account …` (HS2-SM9PM8): the same account listing and sign-out as App
/// Settings → Accounts, over the -C store's providers.json and the machine checkout registry.
pub(crate) fn cmd_account(cmd: AccountCmd, path: &Path) -> Result<()> {
    use hotsheet_ticketing::accounts;
    let home = hotsheet_plugins::hotsheet_home();
    let keys = KeyRegistry::new(&home, OsKeychain);
    let connections =
        ProviderConfigRegistry::for_store_in(&home, FsStore::open(path)?.root())?.load()?;
    let checkouts =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json")).list()?;
    match cmd {
        AccountCmd::List { json } => {
            // Records the site of sign-ins stored before keys.json kept one (HS2-16MYXN).
            let credentials = hotsheet_extsync::credentials_with_sites(&keys)?;
            let list = accounts::list_accounts(&connections, &checkouts, &credentials);
            if json {
                println!("{}", serde_json::to_string_pretty(&list)?);
                return Ok(());
            }
            if list.is_empty() {
                println!("(no accounts)");
            }
            for account in list {
                let host = if account.host.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", account.host)
                };
                println!("{} ({}{host})", account.id, account.provider);
                // What a new source reusing this account needs besides its own locator.
                if let Some(identity) = &account.identity {
                    println!("  account: {identity}");
                }
                if let Some(base_url) = &account.base_url {
                    println!("  endpoint: {base_url}");
                }
                if account.sources.is_empty() {
                    println!("  not used by any ticket source");
                }
                for source in account.sources {
                    let projects = source
                        .projects
                        .iter()
                        .map(|project| project.alias.as_str())
                        .collect::<Vec<_>>();
                    println!(
                        "  {} [{}] {} — {}",
                        source.name,
                        source.connection_id,
                        source.locator,
                        if projects.is_empty() {
                            "used by no project".to_owned()
                        } else {
                            format!("used by {}", projects.join(", "))
                        }
                    );
                }
            }
        }
        AccountCmd::BackfillLogins { limit, after } => {
            if !(1..=10).contains(&limit) {
                bail!("--limit must be between 1 and 10");
            }
            let credentials = hotsheet_extsync::credentials_with_sites(&keys)?;
            let missing = accounts::list_accounts(&connections, &checkouts, &credentials)
                .into_iter()
                .filter(|account| {
                    account.is_provider(ProviderKind::GitHub)
                        && account.managed
                        && account.identity.is_none()
                })
                .filter(|account| {
                    after
                        .as_ref()
                        .is_none_or(|after| account.id.as_str() > after.as_str())
                })
                .take(limit)
                .collect::<Vec<_>>();
            if missing.is_empty() {
                println!("No managed GitHub logins need backfilling.");
            }
            let mut failed = 0;
            for account in &missing {
                let result = (|| -> Result<String> {
                    let raw = keys.get(&account.id)?;
                    let stored: serde_json::Value = serde_json::from_str(&raw)
                        .context("managed GitHub credential is not a token bundle")?;
                    if stored.get("kind").and_then(serde_json::Value::as_str) != Some("github_app")
                    {
                        bail!("credential is not a managed GitHub App sign-in");
                    }
                    let client_id = stored
                        .get("client_id")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default();
                    let web_base = stored
                        .get("web_base")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("https://github.com");
                    let token = hotsheet_extsync::access_token_from_raw(
                        &raw,
                        &keys,
                        &account.id,
                        OffsetDateTime::now_utc().unix_timestamp(),
                    )?;
                    let login = hotsheet_extsync::GitHubDeviceClient::live(client_id, web_base)
                        .current_login(&token)?;
                    keys.record_identity(&account.id, &login)?;
                    Ok(login)
                })();
                match result {
                    Ok(login) => println!("{}: {login}", account.id),
                    Err(error) => {
                        failed += 1;
                        eprintln!("{}: {error}", account.id);
                    }
                }
            }
            if failed > 0 {
                bail!("{failed} of {} login backfills failed", missing.len());
            }
        }
        AccountCmd::SignOut { account } => {
            accounts::sign_out(&connections, &checkouts, &keys, &account)?;
            println!("Signed out of {account}.");
        }
    }
    Ok(())
}

pub(crate) fn cmd_key(cmd: KeyCmd) -> Result<()> {
    use std::io::IsTerminal;

    use hotsheet_ticketing::{KeyRegistry, OsKeychain};

    let registry = KeyRegistry::new(hotsheet_plugins::hotsheet_home(), OsKeychain);
    match cmd {
        KeyCmd::Set { provider } => {
            let stdin = std::io::stdin();
            let secret = read_key_secret(&provider, stdin.is_terminal(), stdin.lock(), |prompt| {
                rpassword::prompt_password(prompt).map_err(Into::into)
            })?;
            registry.set(&provider, &secret)?;
            println!("Stored encrypted key for {provider} in the machine secret store");
        }
        KeyCmd::Get { provider } => println!("{}", registry.get(&provider)?),
        KeyCmd::SetOpenaiAdmin { reference } => {
            super::provider_billing::store_admin_key(AdminProvider::OpenAi, &reference)?;
        }
        KeyCmd::DeleteOpenaiAdmin { reference } => {
            super::provider_billing::delete_admin_key(AdminProvider::OpenAi, &reference)?;
        }
        KeyCmd::SetAnthropicAdmin { reference } => {
            super::provider_billing::store_admin_key(AdminProvider::Anthropic, &reference)?;
        }
        KeyCmd::DeleteAnthropicAdmin { reference } => {
            super::provider_billing::delete_admin_key(AdminProvider::Anthropic, &reference)?;
        }
        KeyCmd::List => {
            let keys = registry.list()?;
            if keys.is_empty() {
                println!("(no registered keys)");
            }
            for key in keys {
                // HS2-67SP63: name an unfinished change where the key is listed.
                let fenced = registry.recovery_required(&key.provider).unwrap_or(true);
                println!(
                    "{} (fallback: {}){}",
                    key.provider,
                    key.env,
                    if fenced { " [recovery required]" } else { "" }
                );
            }
        }
        KeyCmd::Delete { provider } => {
            if registry.delete(&provider)? {
                println!("Deleted key for {provider}");
            } else {
                println!("No registered key for {provider}");
            }
        }
        KeyCmd::Recover {
            provider,
            reenter,
            delete,
        } => {
            use hotsheet_ticketing::{KeyRecovery, KeyRecoveryOutcome, SecretError};
            let stdin = std::io::stdin();
            let terminal = stdin.is_terminal();
            let read = || {
                read_key_secret(&provider, terminal, stdin.lock(), |prompt| {
                    rpassword::prompt_password(prompt).map_err(Into::into)
                })
            };
            let outcome = if delete {
                registry.recover(&provider, KeyRecovery::Delete)?
            } else if reenter {
                if !registry.recovery_required(&provider)? {
                    println!("No unfinished change for {provider}");
                    return Ok(());
                }
                let secret = read()?;
                registry.recover(&provider, KeyRecovery::Reenter(&secret))?
            } else {
                match registry.recover(&provider, KeyRecovery::Recorded) {
                    // Only a terminal is asked implicitly; scripts choose --reenter or --delete.
                    Err(SecretError::RecoverySecretRequired(_)) if terminal => {
                        eprintln!(
                            "The last change to {provider} did not finish. Enter the key again to recover it."
                        );
                        let secret = read()?;
                        registry.recover(&provider, KeyRecovery::Reenter(&secret))?
                    }
                    result => result?,
                }
            };
            match outcome {
                KeyRecoveryOutcome::NothingPending => {
                    println!("No unfinished change for {provider}");
                }
                KeyRecoveryOutcome::AlreadyPublished => {
                    println!("The unfinished change to {provider} had already completed");
                }
                KeyRecoveryOutcome::Recovered => {
                    let stored = registry.list()?.iter().any(|key| key.provider == provider);
                    if stored {
                        println!("Recovered {provider}; its key is stored");
                    } else {
                        println!("Recovered {provider}; its key is deleted");
                    }
                }
            }
        }
        KeyCmd::MasterExport { output } => {
            use std::io::Write;
            let encoded = OsKeychain.export_machine_master()?;
            let parent = output
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| std::path::Path::new("."));
            let mut staged = tempfile::NamedTempFile::new_in(parent)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                staged
                    .as_file()
                    .set_permissions(std::fs::Permissions::from_mode(0o600))?;
            }
            writeln!(staged, "{encoded}")?;
            staged.as_file().sync_all()?;
            staged
                .persist_noclobber(&output)
                .map_err(|error| error.error)?;
            println!(
                "Wrote an owner-only machine master backup. Keep this file secure; it opens every local encrypted secret."
            );
        }
        KeyCmd::MasterRestore { input } => {
            let encoded = std::fs::read_to_string(input)?;
            OsKeychain.restore_machine_master(&encoded)?;
            println!("Restored the machine master after verifying an encrypted secret.");
        }
        KeyCmd::MasterRotate => {
            OsKeychain.rotate_machine_master()?;
            println!("Rotated and verified the machine master.");
        }
        KeyCmd::MasterResume => {
            if OsKeychain.resume_machine_master_rotation()? {
                println!("Completed the interrupted machine master rotation.");
            } else {
                println!("No machine master rotation is pending.");
            }
        }
        KeyCmd::MasterCleanupLegacy { backup } => {
            let encoded = std::fs::read_to_string(backup)?;
            let count = OsKeychain.cleanup_legacy_machine_items(&encoded)?;
            println!("Removed {count} migrated legacy credential-store items.");
        }
        KeyCmd::NativeItems { accounts } => super::key_native::items(accounts)?,
        KeyCmd::NativePrune { family, delete } => super::key_native::prune(family, delete)?,
    }
    Ok(())
}

#[derive(Args)]
pub(crate) struct GithubConnectArgs {
    /// Owner/repository reachable by the Hot Sheet GitHub App.
    locator: String,
    /// Credential reference printed by `github-sign-in` or created with `key set`.
    #[arg(long)]
    credential: String,
    /// Display name (defaults to GitHub Issues).
    #[arg(long)]
    name: Option<String>,
    /// Explicit connection id; otherwise use the existing locator or generate an id.
    #[arg(long)]
    id: Option<String>,
    /// Make this connection the default for its store and, with --checkout, that checkout.
    #[arg(long)]
    default: bool,
    /// Also link the connection to this registered checkout (id, alias, or path).
    #[arg(long)]
    checkout: Option<String>,
    /// Enable attachments by committing files to this `owner/repo` assets repository
    /// and linking them from issue comments (HS2-HSA64D). Kept on a later reconnect.
    #[arg(long, value_name = "OWNER/REPO", conflicts_with = "no_attachments")]
    attachment_repo: Option<String>,
    /// Folder inside the assets repository (default `hotsheet-attachments`).
    #[arg(long, requires = "attachment_repo")]
    attachment_folder: Option<String>,
    /// Branch uploads are committed to (default `main`).
    #[arg(long, requires = "attachment_repo")]
    attachment_branch: Option<String>,
    /// Remove the assets repository; the connection then reports no attachment support.
    #[arg(long)]
    no_attachments: bool,
    /// Explicitly review and use this complete GitHub API endpoint.
    #[arg(long, value_name = "URL", conflicts_with = "public_api")]
    api_base: Option<String>,
    /// Explicitly review and use the public GitHub API endpoint.
    #[arg(long, conflicts_with = "api_base")]
    public_api: bool,
    /// Store ticket groups as `hs-group:<id>` issue labels (HS2-PQ4A2C). Off by default; a
    /// reconnect without it keeps the source's current choice.
    #[arg(long, value_name = "on|off")]
    group_labels: Option<GroupLabels>,
}

/// The `--group-labels` switch (HS2-PQ4A2C).
#[derive(Clone, Copy, PartialEq, Eq, Debug, clap::ValueEnum)]
pub(crate) enum GroupLabels {
    On,
    Off,
}

impl GroupLabels {
    /// Record the switch in connection settings.
    fn write(self, settings: &mut serde_json::Value) {
        settings[hotsheet_extsync::group_label::GROUP_LABELS_SETTING] = (self == Self::On).into();
    }
}

/// The line `github-connect` and `provider-connect` print about ticket groups.
fn group_labels_line(connection: &hotsheet_ticketing::ProviderConnection) -> &'static str {
    match hotsheet_extsync::group_label::enabled(&connection.id, &connection.settings) {
        Ok(true) => "Groups: hs-group:<id> labels",
        _ => "Groups: off (turn on with --group-labels on)",
    }
}

#[derive(Args)]
pub(crate) struct GithubRecoverArgs {
    /// Connection id with a saved pending checkout link.
    connection: String,
    /// Restore the prior source or remove a new unlinked source instead of resuming.
    #[arg(long)]
    compensate: bool,
}

/// A provider `provider-connect` creates (GitHub has `github-connect`, which also owns its
/// sign-in and assets repository).
#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum ConnectProvider {
    Gitlab,
    Jira,
}

impl ConnectProvider {
    fn id(self) -> &'static str {
        match self {
            Self::Gitlab => "gitlab",
            Self::Jira => "jira",
        }
    }
}

#[derive(Args)]
pub(crate) struct ProviderConnectArgs {
    /// The ticket provider.
    #[arg(value_enum)]
    provider: ConnectProvider,
    /// GitLab `namespace/project` path, or the Jira project key.
    locator: String,
    /// Credential reference holding the GitLab token or Jira API token (see `key set`).
    #[arg(long, required_unless_present = "account")]
    credential: Option<String>,
    /// Reuse an account from `account list`: fills the credential, the Jira email, and the
    /// Jira site or GitLab API base. Explicit flags still win.
    #[arg(long)]
    account: Option<String>,
    /// Self-managed GitLab API base (default `https://gitlab.com/api/v4`).
    #[arg(long, value_name = "URL")]
    api_base: Option<String>,
    /// Jira site URL, such as `https://acme.atlassian.net`.
    #[arg(long, value_name = "URL")]
    site: Option<String>,
    /// Jira account email the API token belongs to.
    #[arg(long)]
    email: Option<String>,
    /// Jira label that marks an issue as Up Next (default `up-next`, like GitHub). A
    /// reconnect without it keeps the label the source already has (HS2-W95F5Z).
    #[arg(long, value_name = "LABEL")]
    up_next_label: Option<String>,
    /// Store ticket groups as `hs-group:<id>` issue labels (HS2-PQ4A2C). Off by default; a
    /// reconnect without it keeps the source's current choice.
    #[arg(long, value_name = "on|off")]
    group_labels: Option<GroupLabels>,
    /// Display name (defaults to GitLab Issues or Jira Cloud).
    #[arg(long)]
    name: Option<String>,
    /// Explicit connection id; otherwise reuse the matching source or generate an id.
    #[arg(long)]
    id: Option<String>,
    /// Make this the default source: of the checkout with --checkout, otherwise of the store.
    #[arg(long)]
    default: bool,
    /// Also link the source to this registered checkout (id, alias, or path).
    #[arg(long)]
    checkout: Option<String>,
}

/// `provider-connect`: create or refresh a GitLab or Jira ticket source headlessly through
/// the same validated workflow as `POST /checkouts/{ref}/provider-connections` (HS2-65KYVP).
pub(crate) fn cmd_provider_connect(path: &Path, args: ProviderConnectArgs) -> Result<()> {
    let ProviderConnectArgs {
        provider,
        locator,
        credential,
        account,
        api_base,
        site,
        email,
        up_next_label,
        group_labels,
        name,
        id,
        default: make_default,
        checkout,
    } = args;
    let store = FsStore::open(path)?;
    let home = hotsheet_plugins::hotsheet_home();
    let keys = KeyRegistry::new(&home, OsKeychain);
    let registry = ProviderConfigRegistry::for_store(store.root())?;
    let checkout_registry =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"));
    let reused = match &account {
        Some(account) => Some(reused_account(
            &registry,
            &checkout_registry,
            &keys,
            account,
            provider,
        )?),
        None => None,
    };
    let credential = credential
        .or_else(|| reused.as_ref().map(|account| account.id.clone()))
        .context("--credential or --account is required")?;
    let stored = keys
        .get(&credential)
        .with_context(|| format!("credential reference '{credential}' was not found"))?;
    let reused_base = reused.as_ref().and_then(|account| account.base_url.clone());
    let mut settings = serde_json::json!({"credential":{"secret":credential}});
    match provider {
        ConnectProvider::Gitlab => {
            if site.is_some() || email.is_some() || up_next_label.is_some() {
                bail!("--site, --email, and --up-next-label apply to Jira; GitLab uses --api-base");
            }
            // HS2-TQJBTF: a `gitlab-sign-in` credential carries its instance's API root and
            // authenticates with a bearer token.
            if let Some(oauth) = hotsheet_extsync::gitlab_oauth::connection_settings(&stored) {
                let oauth = oauth?;
                if let Some(api_base) = &api_base
                    && !api_base
                        .trim_end_matches('/')
                        .eq_ignore_ascii_case(&oauth.api_base)
                {
                    bail!(
                        "credential '{credential}' was signed in for {}, not {api_base}; run gitlab-sign-in --instance <url> for that instance",
                        oauth.api_base
                    );
                }
                settings["api_base"] = oauth.api_base.into();
                settings[hotsheet_extsync::gitlab_oauth::AUTH_SETTING] =
                    hotsheet_extsync::gitlab_oauth::OAUTH_AUTH.into();
            } else if let Some(api_base) = api_base.or(reused_base) {
                settings["api_base"] = api_base.trim_end_matches('/').into();
            }
        }
        ConnectProvider::Jira => {
            if api_base.is_some() {
                bail!("--api-base applies to GitLab; Jira uses --site");
            }
            // HS2-HP35HT: a `jira-sign-in` credential carries its site and cloud id, and
            // authenticates with a bearer token instead of the account email.
            if let Some(oauth) = hotsheet_extsync::jira_oauth::connection_settings(&stored) {
                let oauth = oauth?;
                if email.is_some() {
                    bail!(
                        "--email applies to pasted Jira API tokens, not to a jira-sign-in credential"
                    );
                }
                if let Some(site) = &site
                    && !site.trim_end_matches('/').eq_ignore_ascii_case(&oauth.site)
                {
                    bail!(
                        "credential '{credential}' was signed in for {}, not {site}; run jira-sign-in --site {site}",
                        oauth.site
                    );
                }
                settings["base_url"] = oauth.site.into();
                settings[hotsheet_extsync::jira::CLOUD_ID_SETTING] = oauth.cloud_id.into();
                settings[hotsheet_extsync::jira::API_BASE_SETTING] = oauth.api_base.into();
            } else {
                let site = site
                    .or(reused_base)
                    .context("Jira needs --site (or --account with a known site)")?;
                let email = email
                    .or_else(|| reused.as_ref().and_then(|account| account.identity.clone()))
                    .context("Jira needs --email (or --account with a known email)")?;
                settings["base_url"] = site.trim_end_matches('/').into();
                settings["email"] = email.into();
            }
            if let Some(label) = up_next_label {
                hotsheet_extsync::jira::up_next::validate_label(&label)
                    .map_err(anyhow::Error::msg)?;
                settings[hotsheet_extsync::jira::up_next::UP_NEXT_LABEL_SETTING] = label.into();
            }
        }
    }
    if let Some(switch) = group_labels {
        switch.write(&mut settings);
    }
    if let Some(reference) = &checkout {
        checkout_registry.resolve(reference)?;
    }
    let connection = hotsheet_ticketing::ProviderConnection {
        id: id.unwrap_or_default(),
        provider: provider.id().into(),
        locator: locator.clone(),
        name,
        default: make_default,
        settings,
        disabled: false,
    };
    let connection = hotsheet_extsync::connect_source(
        &registry,
        connection,
        checkout
            .as_deref()
            .map(|reference| hotsheet_extsync::CheckoutLink {
                registry: &checkout_registry,
                reference,
                make_default,
            }),
        hotsheet_extsync::ConnectMode::Reconnect,
    )?;
    if let Some(reference) = &checkout {
        let linked = checkout_registry.resolve(reference)?;
        super::setup::retry_pending_consolidation(path, Path::new(&linked.root));
    }
    println!(
        "Connected {} '{}' as '{}'.",
        connection.name.as_deref().unwrap_or(provider.id()),
        connection.locator,
        connection.id
    );
    if provider == ConnectProvider::Jira
        && let Some(label) = hotsheet_extsync::up_next_label(&connection)
    {
        println!("Issues labeled '{label}' are Up Next.");
    }
    println!("{}", group_labels_line(&connection));
    Ok(())
}

/// The account `provider-connect --account` reuses, which must belong to `provider`.
fn reused_account(
    registry: &ProviderConfigRegistry,
    checkouts: &hotsheet_ticketing::checkouts::CheckoutRegistry,
    keys: &KeyRegistry<OsKeychain>,
    account: &str,
    provider: ConnectProvider,
) -> Result<hotsheet_ticketing::accounts::Account> {
    // keys.json metadata only, like the client's account picker: never reads the keychain.
    let accounts = hotsheet_ticketing::accounts::list_accounts(
        &registry.load()?,
        &checkouts.list()?,
        &keys.list()?,
    );
    let found = accounts
        .into_iter()
        .find(|item| item.id == account)
        .with_context(|| format!("no account named '{account}' (see `account list`)"))?;
    if found.provider != provider.id() {
        bail!(
            "account '{account}' signs in to {}, not {}",
            found.provider,
            provider.id()
        );
    }
    Ok(found)
}

#[derive(Subcommand)]
pub(crate) enum FeedbackSynthesisCmd {
    /// Read only the explicitly selected connections and prepare a private local draft.
    Prepare {
        #[arg(long = "connection", required = true)]
        connections: Vec<String>,
    },
    /// Advance the review ledger after a human has edited or rejected the draft.
    Accept {
        #[arg(long)]
        reviewed: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum AccountCmd {
    /// List provider sign-ins with the ticket sources and projects using each.
    List {
        /// Emit the accounts as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Resolve missing GitHub usernames for a bounded batch of older managed sign-ins.
    /// This may read the OS keychain and contact GitHub; plain `account list` never does so.
    BackfillLogins {
        /// Maximum accounts to try in this run (1-10; default 5).
        #[arg(long, default_value_t = 5)]
        limit: usize,
        /// Start after this credential reference to reach later accounts when earlier ones fail.
        #[arg(long)]
        after: Option<String>,
    },
    /// Sign out: delete the account's credential. Refused while a ticket source uses it.
    SignOut { account: String },
}

#[derive(Subcommand)]
pub(crate) enum KeyCmd {
    /// Store/replace a provider key. Prompts securely on a terminal or reads piped stdin.
    Set { provider: String },
    /// Print a provider key to stdout (explicit secret-reveal operation).
    Get { provider: String },
    /// List registered provider names and their read-only environment fallbacks.
    List,
    /// Delete a provider key from encrypted machine storage and the registry.
    Delete { provider: String },
    /// Finish or resolve a key change that did not complete (HS2-67SP63). Until then the
    /// key is not used and further changes are refused. A replacement whose outcome is
    /// unknown needs the key entered again (prompted on a terminal, or `--reenter` with
    /// piped stdin); `--delete` removes the key instead.
    Recover {
        provider: String,
        /// Enter the key again (hidden prompt on a terminal, otherwise piped stdin).
        #[arg(long, conflicts_with = "delete")]
        reenter: bool,
        /// Resolve by deleting the key.
        #[arg(long)]
        delete: bool,
    },
    /// Store/replace an OpenAI Admin billing key using a hidden prompt or piped stdin.
    SetOpenaiAdmin { reference: String },
    /// Remove a credential registered for OpenAI Admin billing.
    DeleteOpenaiAdmin { reference: String },
    /// Store a credential for Anthropic Admin billing reads (HS2-1JGQBW). Reads the key
    /// from stdin or a hidden prompt.
    SetAnthropicAdmin { reference: String },
    /// Remove a credential registered for Anthropic Admin billing.
    DeleteAnthropicAdmin { reference: String },
    /// Save the machine master to a new owner-only backup file.
    MasterExport {
        #[arg(long)]
        output: PathBuf,
    },
    /// Restore a backed-up master after checking it against existing encrypted data.
    MasterRestore {
        #[arg(long)]
        input: PathBuf,
    },
    /// Rotate the native master and re-encrypt all local secret envelopes.
    MasterRotate,
    /// Finish an interrupted master rotation without starting another.
    MasterResume,
    /// Remove migrated legacy OS items after verifying a backup of the current master.
    MasterCleanupLegacy {
        #[arg(long)]
        backup: PathBuf,
    },
    /// List this app's native credential-store items by family, from metadata only; no
    /// value is read (HS2-R7Y4H0). macOS only; other platforms print manual steps.
    NativeItems {
        /// Also print each item's account name.
        #[arg(long)]
        accounts: bool,
    },
    /// Preview, or with `--delete` remove, every native item of a legacy family
    /// (HS2-R7Y4H0). A v3 permission key opens only a v3 rules file, and every such file
    /// becomes v4 on its first load; deleting a key whose v3 file was never loaded since
    /// loses that file's remembered approvals.
    NativePrune {
        #[arg(long, value_enum)]
        family: super::key_native::PruneFamily,
        /// Remove the items instead of counting them.
        #[arg(long)]
        delete: bool,
    },
}

/// How `github-connect` changes a connection's attachment repository (HS2-HSA64D).
pub(crate) enum GitHubAttachmentChange {
    Keep,
    Set {
        repository: String,
        folder: Option<String>,
        branch: Option<String>,
    },
    Remove,
}

impl GitHubAttachmentChange {
    fn from_flags(
        repository: Option<String>,
        folder: Option<String>,
        branch: Option<String>,
        remove: bool,
    ) -> Self {
        match (repository, remove) {
            (Some(repository), _) => Self::Set {
                repository,
                folder,
                branch,
            },
            (None, true) => Self::Remove,
            (None, false) => Self::Keep,
        }
    }
}

pub(crate) fn configured_provider(
    path: &Path,
    connection_id: &str,
) -> Result<Arc<dyn TicketProvider>> {
    let store = FsStore::open(path)?;
    let git_id = git_connection_id(&store);
    if connection_id == git_id {
        // HS2-726EXJ: a GitProvider wraps only an admitted ticket source, never the
        // machine bootstrap anchor that merely holds provider configuration.
        hotsheet_ticketing::store_git::admit_store(
            store.root(),
            hotsheet_ticketing::store_git::StoreRole::TicketSource,
        )?;
        return Ok(Arc::new(GitProvider::new(git_id, store)));
    }
    let registry = ProviderConfigRegistry::for_store(store.root())?;
    let connection = registry
        .load()?
        .into_iter()
        .find(|connection| connection.id == connection_id)
        .ok_or_else(|| anyhow::anyhow!("provider connection '{connection_id}' was not found"))?;
    if connection.disabled {
        return Err(hotsheet_ticketing::ProviderError::Disabled {
            connection_id: connection_id.into(),
        }
        .into());
    }
    if hotsheet_extsync::is_installed_source(&connection.provider) {
        bail!("installed ticket sources require a checkout; use provider-get --checkout");
    }
    let home = hotsheet_plugins::hotsheet_home();
    let keys = KeyRegistry::new(&home, OsKeychain);
    let read = hotsheet_extsync::ConnectionRead::capture(&registry, &connection, &keys)?;
    let runtime =
        hotsheet_cli::code_plugin::trusted_packaged_ticket_source(&home, &connection.provider);
    let token = hotsheet_extsync::connection_access_token(
        &read,
        time::OffsetDateTime::now_utc().unix_timestamp(),
    )?;
    let provider: Arc<dyn TicketProvider> = match runtime {
        Some(host) => hotsheet_extsync::open_runtime_provider(host, read.connection(), token)?,
        None => hotsheet_extsync::live_provider(read.connection(), token)?,
    };
    read.check()?;
    Ok(provider)
}

pub(crate) struct ProviderEditInput {
    title: Option<String>,
    details: Option<String>,
    status: Option<String>,
    expected_token: Option<String>,
    note: Option<String>,
    note_kind: Option<NoteKind>,
    note_summary: Option<Option<String>>,
    /// `Some(None)` removes an existing note's link (HS2-J4G9GB).
    response_to: Option<Option<String>>,
    note_confidence: Option<Option<Confidence>>,
    edit_note: Option<String>,
    /// The completion's commits or no-commit opt-out (HS2-Z0VYZ5).
    commit_claim: CommitClaim,
}

pub(crate) fn read_key_secret(
    provider: &str,
    terminal: bool,
    mut reader: impl std::io::Read,
    prompt: impl FnOnce(&str) -> Result<String>,
) -> Result<String> {
    let value = if terminal {
        prompt(&format!("Key for {provider}: "))?
    } else {
        let mut value = String::new();
        reader.read_to_string(&mut value)?;
        value
    };
    let value = value.trim_end_matches(['\r', '\n']).to_owned();
    if value.is_empty() {
        bail!("refusing to store an empty key")
    }
    Ok(value)
}

/// The `created_by` a CLI create records (HS2-9FPHWY, HS2-BZQ5V6): the acting role plus an
/// optional `--on-behalf-of human`, refused unless the actor is an AI.
pub(crate) fn creator(
    actor: Option<&hotsheet_ticketing::actor::MutationActor>,
    on_behalf_of: Option<&str>,
) -> anyhow::Result<Option<hotsheet_model::NoteActor>> {
    let on_behalf_of = hotsheet_ticketing::actor::parse_on_behalf_of(on_behalf_of)
        .map_err(|violation| anyhow::anyhow!("{} ({})", violation.message, violation.code))?;
    hotsheet_ticketing::actor::creator(actor, on_behalf_of)
        .map_err(|violation| anyhow::anyhow!("{} ({})", violation.message, violation.code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_0he7e4_saved_bundle_origin_inference_preserves_pat_and_legacy_defaults() {
        assert!(
            github_api_base_from_saved_credential("synthetic-pat")
                .unwrap()
                .is_none()
        );
        assert!(
            github_api_base_from_saved_credential(r#"{"kind":"github_app"}"#)
                .unwrap()
                .is_none()
        );
        for (web_base, expected) in [
            (" HTTPS://GITHUB.COM/// ", None),
            (" HTTPS://GHE.TEST/// ", Some("https://ghe.test/api/v3")),
            (
                "https://github.com:443",
                Some("https://github.com:443/api/v3"),
            ),
        ] {
            let raw = serde_json::json!({"kind":"github_app","web_base":web_base}).to_string();
            assert_eq!(
                github_api_base_from_saved_credential(&raw)
                    .unwrap()
                    .as_deref(),
                expected
            );
        }
        for web_base in [
            serde_json::json!(""),
            serde_json::json!("https://ghe.test/path"),
            serde_json::json!(null),
            serde_json::json!(7),
        ] {
            let raw = serde_json::json!({"kind":"github_app","web_base":web_base}).to_string();
            assert!(github_api_base_from_saved_credential(&raw).is_err());
        }
    }

    #[test]
    fn key_input_prompts_on_a_terminal_and_reads_pipes_without_prompting() {
        let prompted = read_key_secret("github-live", true, "ignored".as_bytes(), |prompt| {
            assert_eq!(prompt, "Key for github-live: ");
            Ok("terminal-secret".into())
        })
        .unwrap();
        assert_eq!(prompted, "terminal-secret");

        let piped = read_key_secret("github-live", false, "pipe-secret\n".as_bytes(), |_| {
            panic!("non-terminal input must not prompt")
        })
        .unwrap();
        assert_eq!(piped, "pipe-secret");
        assert!(
            read_key_secret("github-live", false, "\n".as_bytes(), |_| unreachable!())
                .unwrap_err()
                .to_string()
                .contains("empty key")
        );
    }
}
