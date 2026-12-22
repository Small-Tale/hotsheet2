//! The local server: serving, certificates, lifecycle, and live server-backed reads.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Subcommand;

use crate::{Cmd, urlencoding_component};
use hotsheet_cli::external_launch::HostScope;

use super::{Ctx, misrouted};

pub(super) fn run(cmd: Cmd, ctx: &Ctx) -> Result<()> {
    let path = &ctx.path;
    match cmd {
        Cmd::Processes => {
            let journal =
                hotsheet_process_journal::ProcessJournal::at(hotsheet_plugins::hotsheet_home());
            // HS2-3EZ1GR: one damaged record does not hide every other launch; stdout
            // keeps its record-array shape and stderr counts what could not be read.
            let inventory = journal.inventory()?;
            println!("{}", serde_json::to_string_pretty(&inventory.records)?);
            if inventory.unreadable > 0 {
                eprintln!(
                    "{} process record(s) could not be read; the next launch's sweep removes them",
                    inventory.unreadable
                );
            }
            Ok(())
        }
        Cmd::Commands { cmd } => cmd_commands(path, cmd),
        Cmd::Terminal { cmd } => cmd_terminal(path, cmd),
        Cmd::Lifecycle { cmd } => match cmd {
            LifecycleCmd::Status => print_host_json(path, "GET", "lifecycle/quiescence"),
            LifecycleCmd::Restart => print_host_json(path, "POST", "lifecycle/restart"),
        },
        Cmd::TicketFlow => print_store_server_json(path, "analytics/tickets"),
        Cmd::ProviderUsage { cmd: None } => {
            print_host_json(path, "GET", "host-health/provider-usage")
        }
        Cmd::ProviderUsage { cmd: Some(cmd) } => super::provider_usage::run(cmd, path),
        Cmd::ProviderBilling(args) => super::provider_billing::run(args),
        Cmd::LiveState { all } => cmd_live_state(path, all),
        Cmd::Ci { cmd } => cmd_ci(path, cmd),
        Cmd::LiveHistory { hours } => cmd_live_history(path, hours),
        Cmd::Activity {
            ticket,
            session,
            min_importance,
            limit,
        } => cmd_activity(path, ticket, session, min_importance, limit),
        Cmd::Notifications { cmd } => cmd_notifications(path, cmd),
        Cmd::Serve {
            bind,
            remote_transport,
            local_bind,
            secret,
            stop,
            kill_all_terminals,
            force,
            list,
        } => cmd_serve(
            path,
            &bind,
            remote_transport.as_deref(),
            local_bind.as_deref(),
            secret.map(hotsheet_sync::secret::SecretString::into_inner),
            ServeStop {
                stop,
                kill_all_terminals,
                force,
            },
            list,
        ),
        Cmd::Cert { cmd } => cmd_cert(path, &cmd),
        _ => misrouted("server"),
    }
}

/// The explicit-stop flags of `serve` (HS2-9AWEX5 adds `force`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ServeStop {
    pub stop: bool,
    pub kill_all_terminals: bool,
    pub force: bool,
}

/// List known servers, or run the installed server for a start or stop request.
/// Wait for the installed server child to exit and report an unsuccessful exit.
/// Detached and supervised starts are client-owned (HS2-59 / HS2-4072GM).
pub(crate) fn cmd_serve(
    path: &Path,
    bind: &str,
    remote_transport: Option<&str>,
    local_bind: Option<&str>,
    secret: Option<String>,
    stop: ServeStop,
    list: bool,
) -> Result<()> {
    if list {
        return cmd_list_servers();
    }
    let current = std::env::current_exe().context("could not locate hotsheet-cli")?;
    let exe = resolve_server_binary(&current, std::env::var_os("PATH").as_deref())?;
    verify_server_version(&exe)?;

    let mut cmd = hotsheet_ticketing::git::launch(&exe);
    cmd.args(server_args(
        path,
        bind,
        remote_transport,
        local_bind,
        secret.as_deref(),
        stop,
        (!stop.stop).then_some("cli"),
    ));
    let status = cmd.status().map_err(|e| {
        anyhow::anyhow!(
            "could not launch `{}`: {e} — is hotsheet-server installed alongside hotsheet-cli?",
            exe.display()
        )
    })?;
    if !status.success() {
        bail!("hotsheet-server exited with {status}");
    }
    Ok(())
}

/// Manage the project's Tier-1 mTLS material (HS2-VT3JMF): a per-project CA, per-device
/// client certs, and revocation. Lives under `${HOTSHEET_HOME}/tls/<project-id>/`.
pub(crate) fn cmd_cert(store_path: &Path, cmd: &CertCmd) -> Result<()> {
    let paths = hotsheet_tls::Paths::for_store(store_path);
    match cmd {
        CertCmd::Init { hosts } => {
            hotsheet_tls::init_ca(&paths, hosts)?;
            println!(
                "Initialized mTLS for this store under {}",
                paths.dir.display()
            );
            println!("  CA cert:     {}", paths.ca_cert().display());
            println!("  server cert: {}", paths.server_cert().display());
            print!("  server SANs: localhost, 127.0.0.1");
            for h in hosts {
                print!(", {h}");
            }
            println!();
            println!("Next: `hotsheet-cli cert issue <device-name>` to enroll a client, then");
            println!("bind the server off-loopback (e.g. `serve --bind 0.0.0.0:8787`).");
        }
        CertCmd::Issue {
            name,
            bundle: Some(bundle),
            origin,
            role,
            ..
        } => issue_pairing_bundle(&paths, name, bundle, origin.as_deref(), role.as_deref())?,
        // HS2-KQ8NEP: every input is checked before the certificate is issued.
        CertCmd::Issue {
            name,
            bundle: None,
            role,
            p12: p12 @ super::cert_p12::P12Args { p12: Some(_), .. },
            ..
        } => {
            let role = role.as_deref().map(device_role).transpose()?;
            let target = p12.prepare()?.context("--p12 names the package file")?;
            let device = hotsheet_tls::issue_device(&paths, name)?;
            if let Some(role) = role {
                hotsheet_tls::set_device_role(&paths, name, role)?;
            }
            super::cert_p12::write_package(&device, target, false, role)?;
        }
        CertCmd::Issue {
            name,
            bundle: None,
            role,
            ..
        } => {
            let role = role.as_deref().map(device_role).transpose()?;
            let dev = hotsheet_tls::issue_device(&paths, name)?;
            if let Some(role) = role {
                hotsheet_tls::set_device_role(&paths, name, role)?;
            }
            eprintln!(
                "Issued client cert for '{}' (fingerprint {}). Copy all three PEMs to the device:",
                dev.name, dev.fingerprint
            );
            println!("# ===== client certificate ({}.crt) =====", dev.name);
            print!("{}", dev.cert_pem);
            println!("# ===== client private key ({}.key) =====", dev.name);
            print!("{}", dev.key_pem.expose());
            println!("# ===== project CA (ca.crt — to verify the server) =====");
            print!("{}", dev.ca_pem);
        }
        CertCmd::Enroll {
            name,
            role,
            ttl_seconds,
            host,
        } => {
            let mut body = serde_json::json!({
                "name": name,
                "role": device_role(role)?,
                "ttl_seconds": ttl_seconds,
            });
            if let Some(host) = host {
                body["host"] = serde_json::json!(host);
            }
            // HS2-KQ8NEP: this one-time answer belongs only on stdout for the local owner.
            let enrollment = local_server_json_with_body(
                store_path,
                "POST",
                "remote-auth/owner/enrollment",
                Some(&body),
            )?;
            println!("{}", serde_json::to_string_pretty(&enrollment)?);
        }
        CertCmd::CancelEnrollment { id } => {
            let route = format!("remote-auth/owner/enrollment/{}", urlencoding_component(id));
            local_server_json(store_path, "DELETE", &route)?;
        }
        CertCmd::List { json } => cert_list(&paths, *json)?,
        // HS2-MSXYJN: the same approval as App Settings → Devices → Renew Certificate.
        CertCmd::Renew {
            name,
            bundle,
            origin,
            p12,
        } => {
            // HS2-KQ8NEP: the .p12 file and passphrase are checked before the approval.
            let target = p12.prepare()?;
            let renewed = hotsheet_tls::approve_renewal(&paths, name, unix_now())?;
            match (bundle, target) {
                (_, Some(target)) => {
                    super::cert_p12::export_renewal(&paths, name, target, unix_now())?;
                }
                (Some(bundle), None) => {
                    write_renewal_bundle(&paths, name, bundle, origin.as_deref())?;
                }
                (None, None) => println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "renewed": renewed,
                        "next": format!(
                            "the device collects its new certificate on its next connection (`hotsheet-cli remote session <binding>` or opening its remote tab). If its certificate already expired, run `hotsheet-cli cert export {name} --bundle <file>` (or `--p12 <file>` for a phone, Keychain Access or a browser) and copy the file privately"
                        ),
                    }))?
                ),
            }
        }
        CertCmd::Export {
            name,
            bundle,
            origin,
            p12,
        } => match (bundle, p12.prepare()?) {
            (_, Some(target)) => super::cert_p12::export_renewal(&paths, name, target, unix_now())?,
            (Some(bundle), None) => write_renewal_bundle(&paths, name, bundle, origin.as_deref())?,
            (None, None) => bail!("choose --bundle <file> or --p12 <file>"),
        },
        CertCmd::RenewHost => {
            let renewed = hotsheet_tls::renew_host(&paths, unix_now())?;
            println!(
                "Renewed the host certificate (fingerprint {}, expires {}). A running mTLS server uses it from its next connection; devices keep working.",
                renewed.fingerprint,
                format_unix(renewed.expires_at)
            );
        }
        CertCmd::Role { name, role } => {
            let role = device_role(role)?;
            let fpr = hotsheet_tls::set_device_role(&paths, name, role)?;
            println!("Set '{name}' ({fpr}) to {role:?}. This applies on the next request.");
        }
        CertCmd::Revoke { name } => {
            let fpr = hotsheet_tls::revoke_device(&paths, name)?;
            println!("Revoked '{name}' ({fpr}). This applies on the next TLS connection.");
        }
    }
    Ok(())
}

fn unix_now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

fn format_unix(seconds: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp(seconds)
        .ok()
        .and_then(|time| {
            time.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .unwrap_or_else(|| seconds.to_string())
}

/// HS2-MSXYJN: `cert list`: every device certificate and the host leaf with its expiry and
/// lifetime state. Reads PEMs only, never a key.
fn cert_list(paths: &hotsheet_tls::Paths, json: bool) -> Result<()> {
    let now = unix_now();
    let certificates = hotsheet_tls::list_certificates(paths, now)?;
    let host = hotsheet_tls::host_certificate(paths, now)?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "host_certificate": host,
                "certificates": certificates,
            }))?
        );
        return Ok(());
    }
    let Some(host) = host else {
        println!("mTLS is not initialized for this store; run `hotsheet-cli cert init`.");
        return Ok(());
    };
    let state = |state: hotsheet_tls::CertificateState, days: Option<i64>| match (state, days) {
        (hotsheet_tls::CertificateState::Reminder, Some(days)) => {
            format!("renew-soon ({days}d left)")
        }
        _ => serde_json::to_value(state)
            .ok()
            .and_then(|value| value.as_str().map(|state| state.replace('_', "-")))
            .unwrap_or_default(),
    };
    println!("{:<32} {:<12} {:<22} STATUS", "NAME", "ROLE", "EXPIRES");
    println!(
        "{:<32} {:<12} {:<22} {}",
        "(host certificate)",
        "-",
        format_unix(host.expires_at),
        state(host.state, host.reminder_days_left)
    );
    for certificate in certificates {
        let role = match certificate.role {
            Some(hotsheet_tls::DeviceRole::ReadOnly) => "read-only",
            Some(hotsheet_tls::DeviceRole::ReadWrite) => "read-write",
            Some(hotsheet_tls::DeviceRole::Deny) => "deny",
            None => "ca-member",
        };
        println!(
            "{:<32} {:<12} {:<22} {}",
            certificate.name,
            role,
            format_unix(certificate.expires_at),
            state(certificate.state, certificate.reminder_days_left)
        );
    }
    Ok(())
}

/// HS2-MSXYJN: the host-side fallback for a device whose certificate already expired: write
/// its approved renewal as the pairing bundle `remote review --credentials-file` (or the
/// desktop's Import Pairing Bundle) reads.
fn write_renewal_bundle(
    paths: &hotsheet_tls::Paths,
    name: &str,
    bundle: &Path,
    origin: Option<&str>,
) -> Result<()> {
    if let Some(origin) = origin {
        hotsheet_ticketing::remote_servers::normalize_remote_origin(origin)?;
    }
    let to_stdout = bundle == Path::new("-");
    if !to_stdout && bundle.exists() {
        bail!(
            "{} already exists; choose a new bundle file (it would hold a private key)",
            bundle.display()
        );
    }
    let identity = hotsheet_ticketing::remote_servers::server_identity(
        &hotsheet_plugins::hotsheet_home(),
        || ulid::Ulid::new().to_string(),
    )?;
    // HS2-6GZ1XX: the same one-time export App Settings → Devices → Download Renewal uses.
    let device = hotsheet_tls::export_renewal(paths, name, unix_now())?;
    let contents = serde_json::to_string_pretty(&hotsheet_remotes::pairing_bundle(
        &device,
        identity.server_id.clone(),
        origin,
    )?)?;
    if to_stdout {
        println!("{contents}");
        return Ok(());
    }
    write_private_new(bundle, contents.as_bytes())?;
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "device": device.name,
            "fingerprint": device.fingerprint,
            "server_id": identity.server_id,
            "bundle": bundle,
            "next": "copy the bundle privately to the device, run `hotsheet-cli remote review <binding> ... --credentials-file <bundle>` there (or Import Pairing Bundle on the desktop), then delete the file; its first connection retires the old certificate",
        }))?
    );
    Ok(())
}

fn device_role(role: &str) -> Result<hotsheet_tls::DeviceRole> {
    Ok(match role {
        "read-only" | "read_only" => hotsheet_tls::DeviceRole::ReadOnly,
        "read-write" | "read_write" => hotsheet_tls::DeviceRole::ReadWrite,
        "deny" => hotsheet_tls::DeviceRole::Deny,
        _ => bail!("role must be read-only, read-write, or deny"),
    })
}

/// The enrollment listener is short-lived; the wire contract holds whole seconds.
fn enrollment_ttl_seconds(value: &str) -> Result<u64, String> {
    let duration =
        hotsheet_resource_claims::parse_duration(value).map_err(|error| error.to_string())?;
    if duration.subsec_nanos() != 0 || !(1..=600).contains(&duration.as_secs()) {
        return Err("enrollment TTL must be between 1s and 10m in whole seconds".to_owned());
    }
    Ok(duration.as_secs())
}

/// HS2-FZXXTG: issue a device certificate and write the pairing bundle the other machine
/// imports with `remote register --credentials-file`. Every input is checked before the
/// certificate is issued, so a refused call leaves no orphaned device behind.
fn issue_pairing_bundle(
    paths: &hotsheet_tls::Paths,
    name: &str,
    bundle: &Path,
    origin: Option<&str>,
    role: Option<&str>,
) -> Result<()> {
    let role = role.map(device_role).transpose()?;
    if let Some(origin) = origin {
        hotsheet_ticketing::remote_servers::normalize_remote_origin(origin)?;
    }
    let to_stdout = bundle == Path::new("-");
    if !to_stdout && bundle.exists() {
        bail!(
            "{} already exists; choose a new bundle file (it would hold a private key)",
            bundle.display()
        );
    }
    let identity = hotsheet_ticketing::remote_servers::server_identity(
        &hotsheet_plugins::hotsheet_home(),
        || ulid::Ulid::new().to_string(),
    )?;
    let device = hotsheet_tls::issue_device(paths, name)?;
    if let Some(role) = role {
        hotsheet_tls::set_device_role(paths, name, role)?;
    }
    let contents = serde_json::to_string_pretty(&hotsheet_remotes::pairing_bundle(
        &device,
        identity.server_id.clone(),
        origin,
    )?)?;
    if to_stdout {
        println!("{contents}");
        return Ok(());
    }
    write_private_new(bundle, contents.as_bytes())?;
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "device": device.name,
            "fingerprint": device.fingerprint,
            "server_id": identity.server_id,
            "bundle": bundle,
            "role": role,
            "next": "copy the bundle privately to the other machine, then run `hotsheet-cli remote register --label <label> --credentials-file <bundle>` there and delete the file",
        }))?
    );
    Ok(())
}

/// Create `path` (never replacing a file) readable by its owner only.
pub(super) fn write_private_new(path: &Path, contents: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .with_context(|| format!("could not create {}", path.display()))?;
    file.write_all(contents)?;
    file.sync_all()?;
    Ok(())
}

/// Command runs live in the server's checkout-scoped manager. Route the CLI through that
/// manager so the web client and CLI share history, cancellation, and secret authorization.
pub(crate) fn cmd_commands(store: &Path, cmd: CommandsCmd) -> Result<()> {
    let (method, route) = match cmd {
        CommandsCmd::Schedule { cmd } => return super::command_schedules::run(store, *cmd),
        CommandsCmd::List { checkout } => (
            "GET",
            format!("checkouts/{}/commands", urlencoding_component(&checkout)),
        ),
        CommandsCmd::Groups { checkout } => (
            "GET",
            format!(
                "checkouts/{}/command-groups",
                urlencoding_component(&checkout)
            ),
        ),
        CommandsCmd::Run {
            checkout,
            id,
            ticket,
        } => {
            let route = format!(
                "checkouts/{}/commands/{}/run",
                urlencoding_component(&checkout),
                urlencoding_component(&id)
            );
            // HS2-YT619Z: only an explicit qualified spawning ticket links a program
            // Job. Normal sidebar/headless runs never infer a ticket from UI selection.
            let body = super::job_report::ticket_link(ticket.as_deref())?
                .map(|ticket| serde_json::json!({"ticket": ticket}));
            let server = local_project_host(store)?;
            // A launch may already have started work. Never follow a redirect that
            // can repeat the mutation (also used by configured AI command actions).
            let agent = hotsheet_http::build(
                hotsheet_http::config()
                    .http_status_as_error(false)
                    .max_redirects(0),
            );
            let receipt = server_json_with_agent(&agent, &server, "POST", &route, body.as_ref())?;
            println!("{}", serde_json::to_string_pretty(&receipt)?);
            return Ok(());
        }
        CommandsCmd::AiRun { checkout, id } => {
            let route = format!(
                "checkouts/{}/commands/{}/ai-run",
                urlencoding_component(&checkout),
                urlencoding_component(&id)
            );
            let server = local_project_host(store)?;
            // This action can create a ticket before preparing delivery. Wait for its
            // receipt and never follow a redirect that could repeat the write.
            let agent = hotsheet_http::build(
                hotsheet_http::config()
                    .http_status_as_error(false)
                    .max_redirects(0),
            );
            let receipt = server_json_with_agent(&agent, &server, "POST", &route, None)?;
            println!("{}", serde_json::to_string_pretty(&receipt)?);
            return Ok(());
        }
        CommandsCmd::History { checkout } => (
            "GET",
            format!(
                "checkouts/{}/command-runs",
                urlencoding_component(&checkout)
            ),
        ),
        CommandsCmd::Get {
            checkout,
            id,
            after,
        } => (
            "GET",
            format!(
                "checkouts/{}/command-runs/{}?after={after}",
                urlencoding_component(&checkout),
                urlencoding_component(&id)
            ),
        ),
        CommandsCmd::Cancel { checkout, id } => (
            "POST",
            format!(
                "checkouts/{}/command-runs/{}/cancel",
                urlencoding_component(&checkout),
                urlencoding_component(&id)
            ),
        ),
    };
    print_local_server_json(store, method, &route)
}

pub(crate) fn cmd_terminal(store: &Path, cmd: TerminalCmd) -> Result<()> {
    match cmd {
        TerminalCmd::Open {
            tool,
            native_auth_profile,
            cwd,
        } => {
            let cwd = cwd.map(Ok).unwrap_or_else(std::env::current_dir)?;
            let body = serde_json::json!({ "connect": tool, "native_auth_profile": native_auth_profile, "cwd": cwd });
            let result = local_server_json_with_body(store, "POST", "terminals", Some(&body))?;
            println!("{}", serde_json::to_string_pretty(&result)?);
            Ok(())
        }
        TerminalCmd::Message { id, text } => {
            if text.trim().is_empty() {
                bail!("message text must not be empty");
            }
            let route = format!("connections/{}/message", urlencoding_component(&id));
            let body = serde_json::json!({ "text": text });
            let result = local_server_json_with_body(store, "POST", &route, Some(&body))?;
            println!("{}", serde_json::to_string_pretty(&result)?);
            Ok(())
        }
        TerminalCmd::FeedbackPrimary { id, clear } => {
            let route = feedback_primary_route(&id);
            if clear {
                local_server_json(store, "DELETE", &route)?;
                println!("Feedback notifications return to the project's oldest AI session.");
            } else {
                let result = local_server_json(store, "PUT", &route)?;
                println!("{}", serde_json::to_string_pretty(&result)?);
            }
            Ok(())
        }
    }
}

/// `terminals/{id}/feedback-primary` for one terminal id (HS2-H3S7YQ).
fn feedback_primary_route(id: &str) -> String {
    format!("terminals/{}/feedback-primary", urlencoding_component(id))
}

pub(crate) fn cmd_activity(
    store: &Path,
    ticket: Option<String>,
    session: Option<String>,
    min_importance: Option<String>,
    limit: Option<usize>,
) -> Result<()> {
    let mut filters = Vec::new();
    if let Some(value) = ticket {
        filters.push(("ticket", value));
    }
    if let Some(value) = session {
        filters.push(("session", value));
    }
    if let Some(value) = min_importance {
        filters.push(("min_importance", value));
    }
    if let Some(value) = limit {
        filters.push(("limit", value.to_string()));
    }
    print_store_server_json(store, &filtered_route("activity", &filters))
}

pub(crate) fn cmd_notifications(store: &Path, cmd: NotificationsCmd) -> Result<()> {
    let (method, route) = match cmd {
        NotificationsCmd::List {
            checkout,
            store,
            ticket,
            recipient,
        } => {
            let filters = [
                ("checkout", checkout),
                ("store", store),
                ("ticket", ticket),
                ("recipient", recipient),
            ]
            .into_iter()
            .filter_map(|(key, value)| value.map(|value| (key, value)))
            .collect::<Vec<_>>();
            ("GET", filtered_route("notifications", &filters))
        }
        NotificationsCmd::Ack { id } => (
            "POST",
            format!("notifications/{}/ack", urlencoding_component(&id)),
        ),
    };
    print_local_server_json(store, method, &route)
}

#[derive(Subcommand)]
pub(crate) enum CertCmd {
    /// Create the per-project CA + server cert (refuses if one already exists). Pass `--host`
    /// once per IP/DNS the server will be reached at off-loopback; `localhost` + `127.0.0.1`
    /// are always covered.
    Init {
        #[arg(long = "host")]
        hosts: Vec<String>,
    },
    /// Issue a client (device) cert signed by the project CA, printing the cert + key + CA
    /// PEMs to copy to the device. `name` identifies it for later revocation. With
    /// `--bundle`, write instead the pairing bundle that `remote register
    /// --credentials-file` imports on the other machine (HS2-FZXXTG); with `--p12`, a
    /// password-protected PKCS#12 package for a phone, Keychain Access or a browser
    /// (HS2-KQ8NEP).
    Issue {
        name: String,
        /// Write a private pairing bundle (JSON: this machine's server id, the CA, the
        /// device certificate and key) to this new file, or `-` for stdout.
        #[arg(long, value_name = "FILE")]
        bundle: Option<PathBuf>,
        /// The origin the other machine should use, e.g. `https://site.local:8787`; recorded
        /// in the bundle as a default the importer may override.
        #[arg(long, requires = "bundle")]
        origin: Option<String>,
        /// Also set the device's ACL role (read-only, read-write or deny), like `cert role`.
        #[arg(long)]
        role: Option<String>,
        #[command(flatten)]
        p12: super::cert_p12::P12Args,
    },
    /// Create a short-lived, one-time .p12 enrollment on the running local host (HS2-KQ8NEP).
    /// Prints its enrollment URL and passphrase once; share them privately with the device.
    Enroll {
        name: String,
        /// The device's explicit access role.
        #[arg(long, value_parser = ["read-only", "read-write"])]
        role: String,
        /// How long the enrollment can be redeemed (1s to 10m).
        #[arg(long = "ttl", value_name = "DURATION", default_value = "10m", value_parser = enrollment_ttl_seconds)]
        ttl_seconds: u64,
        /// IP or DNS name the new device can reach.
        #[arg(long)]
        host: Option<String>,
    },
    /// Cancel an outstanding enrollment by id on the running local host.
    CancelEnrollment { id: String },
    /// List device certificates and the host certificate with their expiry and status
    /// (renew-soon, renewal-requested, awaiting-device, export-needed, expired, revoked).
    List {
        #[arg(long)]
        json: bool,
    },
    /// Approve a renewal of a device certificate, as App Settings → Devices → Renew
    /// Certificate does (HS2-MSXYJN): a fresh 90-day certificate with the same name and role.
    /// The device collects it over its still-valid certificate on its next connection, which
    /// then retires the old one. With `--bundle` or `--p12`, also export it now for a device
    /// whose certificate already expired.
    Renew {
        name: String,
        /// Also write the renewed certificate as a private pairing bundle to this new file,
        /// or `-` for stdout.
        #[arg(long, value_name = "FILE")]
        bundle: Option<PathBuf>,
        #[arg(long, requires = "bundle")]
        origin: Option<String>,
        #[command(flatten)]
        p12: super::cert_p12::P12Args,
    },
    /// Export an approved renewal as a private pairing bundle (`--bundle`) or a
    /// password-protected PKCS#12 package (`--p12`, HS2-KQ8NEP), for a device that cannot
    /// collect it itself because its certificate already expired. One export per approval in
    /// either format, as App Settings → Devices → Download Renewal (HS2-6GZ1XX); `cert renew`
    /// issues a fresh one and revokes the exported, unused certificate.
    #[command(group(clap::ArgGroup::new("export_output").required(true).args(["bundle", "p12"])))]
    Export {
        name: String,
        #[arg(long, value_name = "FILE")]
        bundle: Option<PathBuf>,
        #[arg(long, requires = "bundle")]
        origin: Option<String>,
        #[command(flatten)]
        p12: super::cert_p12::P12Args,
    },
    /// Re-sign the host (server) certificate with the same CA and names for another 397 days.
    /// Devices keep working; a running mTLS server uses it from its next connection.
    RenewHost,
    /// Set an issued device's explicit ACL role: read-only, read-write, or deny.
    Role { name: String, role: String },
    /// Revoke a previously-issued device by name (takes effect on the next TLS connection).
    Revoke { name: String },
}

#[derive(Subcommand)]
pub(crate) enum CommandsCmd {
    /// List saved command definitions for a checkout.
    List { checkout: String },
    /// List saved command groups, including empty groups.
    Groups { checkout: String },
    /// Start a saved command. Programs return a Job, other direct runs a legacy record.
    Run {
        checkout: String,
        id: String,
        /// Qualified connection_id:native_id of the ticket spawning a program Job.
        #[arg(long)]
        ticket: Option<String>,
    },
    /// Run an AI command's configured action and print its ticket and delivery receipt.
    AiRun { checkout: String, id: String },
    /// List legacy direct runs and shell/AI launches. Program runs are listed by job list.
    History { checkout: String },
    /// Get a legacy run (with optional output cursor) or a program Job snapshot.
    Get {
        checkout: String,
        id: String,
        #[arg(long, default_value_t = 0)]
        after: u64,
    },
    /// Cancel an active run in this checkout.
    Cancel { checkout: String, id: String },
    /// List, set, preview and delete AI command schedules (HS2-ZYWCKS), through the local
    /// server when one runs, else the checkout's settings with the same rules.
    Schedule {
        #[command(subcommand)]
        cmd: Box<super::command_schedules::ScheduleCmd>,
    },
}

#[derive(Subcommand)]
pub(crate) enum CiCmd {
    /// Report the latest run of a checkout's CI (normally its `main` branch) to the local
    /// server. A run that started before the stored one, or an in-progress report after the
    /// same run finished, is stale and leaves the stored run unchanged. Prints the server's
    /// answer: the checkout id, whether it applied, the stored run, and the hosted stores that
    /// show it.
    Report {
        #[arg(long, value_parser = ["queued", "in_progress", "success", "failure", "cancelled"])]
        status: String,
        /// A registered checkout id, alias, or root. Defaults to the checkout of the current
        /// directory that links the selected store.
        #[arg(long)]
        checkout: Option<String>,
        #[arg(long)]
        branch: Option<String>,
        /// The commit the run tested (7 to 64 hexadecimal characters).
        #[arg(long)]
        sha: Option<String>,
        /// An http or https link to the run.
        #[arg(long)]
        run_url: Option<String>,
        /// The workflow or pipeline name.
        #[arg(long)]
        workflow: Option<String>,
        /// When the run started, in Unix milliseconds.
        #[arg(long)]
        started_at_ms: Option<i64>,
        /// When the run finished, in Unix milliseconds (finished runs only).
        #[arg(long)]
        finished_at_ms: Option<i64>,
    },
    /// Forget CI runs stored for a checkout (HS2-7PSBHQ): every run, or only the ones the
    /// filters name (HS2-D3JJ49: one run is kept per branch and workflow). Idempotent;
    /// prints whether a run was cleared and the runs still stored. The next report stores
    /// a run again.
    Clear {
        /// A registered checkout id, alias, or root. Defaults to the checkout of the current
        /// directory that links the selected store.
        #[arg(long)]
        checkout: Option<String>,
        /// Clear only a run reported at this time (its `reported_at_ms`), so a newer report
        /// is kept.
        #[arg(long)]
        reported_at_ms: Option<i64>,
        /// Clear only runs of this branch.
        #[arg(long)]
        branch: Option<String>,
        /// Clear only runs of this workflow.
        #[arg(long)]
        workflow: Option<String>,
    },
}

#[derive(Subcommand)]
pub(crate) enum TerminalCmd {
    /// Open an AI terminal using an explicitly registered native authentication profile.
    Open {
        #[arg(long)]
        tool: String,
        #[arg(long)]
        native_auth_profile: String,
        #[arg(long)]
        cwd: Option<PathBuf>,
    },
    /// Deliver a prompt to a live terminal AI session.
    Message {
        /// Terminal connection id.
        id: String,
        /// Message text to deliver; quote it to preserve spaces.
        #[arg(long)]
        text: String,
    },
    /// Choose a live AI terminal as its project's feedback-primary session, the one that
    /// receives human ticket feedback no live claim routes elsewhere (HS2-H3S7YQ). The choice
    /// lasts while the terminal lives; `--clear` returns the project to the oldest session.
    FeedbackPrimary {
        /// Terminal id, as `GET /terminals` lists it.
        id: String,
        /// Forget the choice instead of making it.
        #[arg(long)]
        clear: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum LifecycleCmd {
    /// Print whether the server is quiescing and which active work would block a restart.
    Status,
    /// Ask the server to restart once all server-owned work is quiescent. A busy server
    /// refuses and keeps its work; repeating the request is safe.
    Restart,
}

#[derive(Subcommand)]
pub(crate) enum NotificationsCmd {
    /// List notifications, optionally filtering by target or recipient.
    List {
        #[arg(long)]
        checkout: Option<String>,
        #[arg(long)]
        store: Option<String>,
        #[arg(long)]
        ticket: Option<String>,
        #[arg(long)]
        recipient: Option<String>,
    },
    /// Acknowledge one notification by its stable id.
    Ack { id: String },
}

#[derive(Clone, Debug, serde::Deserialize, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct RegisteredServer {
    pid: u32,
    url: String,
    store_path: String,
    started_at: String,
    /// Launch identity recorded by newer servers (HS2-GWFEAA); absent in legacy records.
    #[serde(default)]
    launcher: Option<String>,
    #[serde(default)]
    build_revision: Option<String>,
    #[serde(default)]
    executable: Option<String>,
    /// HS2-QPJQ7A: the remote listener beside the loopback `url`, when there is one.
    #[serde(default)]
    remote_url: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct RegistryRecord {
    source: PathBuf,
    server: Option<RegisteredServer>,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct ServerIdentity {
    pid: u32,
    url: String,
    started_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ServerInventoryEntry {
    identity: ServerIdentity,
    status: &'static str,
    stores: Vec<String>,
    /// Launch identity from the registration (HS2-GWFEAA); `None` for legacy records.
    launcher: Option<String>,
    build_revision: Option<String>,
    executable: Option<String>,
    /// HS2-QPJQ7A: the remote listener beside the loopback URL, when there is one.
    remote_url: Option<String>,
}

pub(crate) fn cmd_list_servers() -> Result<()> {
    let directory = hotsheet_plugins::hotsheet_home().join("instances");
    let records = read_registry_records(&directory)?;
    let agent = inventory_probe_agent();
    let inventory = server_inventory(records, process_is_alive, |url| {
        inventory_health_ok(&agent, url)
    });
    let pruned = prune_stale_records(&inventory.stale_records);
    print!("{}", render_server_inventory(&inventory, pruned));
    Ok(())
}

/// Connect budget for the `serve --list` health probe.
pub(crate) const INVENTORY_PROBE_CONNECT: std::time::Duration = std::time::Duration::from_secs(1);
/// Whole-request budget for the `serve --list` health probe (HS2-H4CBZ5).
///
/// `/health` may itself wait up to 250 ms for its ticket scan, and a loaded host adds
/// scheduling delay on top, so the earlier 500 ms read window labeled live servers
/// `unhealthy` on busy machines. This matches the web bridge's patient first probe
/// (HS2-TANE0V); a genuinely hung server still resolves within it.
pub(crate) const INVENTORY_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

pub(crate) fn inventory_probe_agent() -> ureq::Agent {
    hotsheet_http::build(
        hotsheet_http::config()
            .user_agent("hotsheet2-server-inventory")
            .timeout_connect(Some(INVENTORY_PROBE_CONNECT))
            .timeout_global(Some(INVENTORY_PROBE_TIMEOUT)),
    )
}

/// One health probe: `GET /health` answered with `"status": "ok"`.
pub(crate) fn inventory_health_ok(agent: &ureq::Agent, url: &str) -> bool {
    agent
        .get(&format!("{}/health", url.trim_end_matches('/')))
        .call()
        .ok()
        .and_then(|mut response| response.body_mut().read_to_string().ok())
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .is_some_and(|value| value.get("status").and_then(|status| status.as_str()) == Some("ok"))
}

pub(crate) fn read_registry_records(directory: &Path) -> Result<Vec<RegistryRecord>> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).context("could not read server instance registry"),
    };
    let mut records = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .map(|source| RegistryRecord {
            server: std::fs::read_to_string(&source)
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok()),
            source,
        })
        .collect::<Vec<_>>();
    records.sort_by(|left, right| left.source.cmp(&right.source));
    Ok(records)
}

/// The registry inventory: live and stale servers, unparseable records, and the files of
/// dead registrations that `serve --list` prunes (HS2-GWFEAA).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ServerInventory {
    pub(crate) servers: Vec<ServerInventoryEntry>,
    pub(crate) invalid: Vec<PathBuf>,
    /// Registration files whose recorded pid is no longer alive.
    pub(crate) stale_records: Vec<PathBuf>,
}

#[derive(Default)]
struct GroupedRegistration {
    stores: BTreeSet<String>,
    sources: Vec<PathBuf>,
    launcher: Option<String>,
    build_revision: Option<String>,
    executable: Option<String>,
    remote_url: Option<String>,
}

pub(crate) fn server_inventory(
    records: Vec<RegistryRecord>,
    is_alive: impl Fn(u32) -> bool,
    is_healthy: impl Fn(&str) -> bool,
) -> ServerInventory {
    let mut grouped = BTreeMap::<ServerIdentity, GroupedRegistration>::new();
    let mut invalid = Vec::new();
    for record in records {
        let Some(server) = record.server else {
            invalid.push(record.source);
            continue;
        };
        let identity = ServerIdentity {
            pid: server.pid,
            url: server.url,
            started_at: server.started_at,
        };
        let group = grouped.entry(identity).or_default();
        group.stores.insert(server.store_path);
        group.sources.push(record.source);
        group.launcher = group.launcher.take().or(server.launcher);
        group.build_revision = group.build_revision.take().or(server.build_revision);
        group.executable = group.executable.take().or(server.executable);
        group.remote_url = group.remote_url.take().or(server.remote_url);
    }
    let mut stale_records = Vec::new();
    let mut servers = grouped
        .into_iter()
        .map(|(identity, group)| {
            let status = if !is_alive(identity.pid) {
                stale_records.extend(group.sources);
                "stale"
            } else if is_healthy(&identity.url) {
                "healthy"
            } else {
                "unhealthy"
            };
            ServerInventoryEntry {
                identity,
                status,
                stores: group.stores.into_iter().collect(),
                launcher: group.launcher,
                build_revision: group.build_revision,
                executable: group.executable,
                remote_url: group.remote_url,
            }
        })
        .collect::<Vec<_>>();
    servers.sort_by_key(|server| {
        (
            match server.status {
                "healthy" => 0,
                "unhealthy" => 1,
                _ => 2,
            },
            server.identity.pid,
        )
    });
    stale_records.sort();
    ServerInventory {
        servers,
        invalid,
        stale_records,
    }
}

pub(crate) fn render_server_inventory(inventory: &ServerInventory, pruned: usize) -> String {
    let ServerInventory {
        servers, invalid, ..
    } = inventory;
    if servers.is_empty() && invalid.is_empty() {
        return "no registered Hot Sheet servers\n".into();
    }
    let mut output = String::new();
    for server in servers {
        output.push_str(&format!(
            "{:<9} pid={} url={} started={} launcher={} build={}\n",
            server.status,
            server.identity.pid,
            server.identity.url,
            server.identity.started_at,
            server.launcher.as_deref().unwrap_or("unknown"),
            server.build_revision.as_deref().unwrap_or("unknown"),
        ));
        if let Some(remote_url) = &server.remote_url {
            output.push_str(&format!("  remote listener: {remote_url}\n"));
        }
        if let Some(executable) = &server.executable {
            output.push_str(&format!("  executable: {executable}\n"));
        }
        for store in &server.stores {
            output.push_str(&format!("  store: {store}\n"));
        }
    }
    for path in invalid {
        output.push_str(&format!(
            "stale     invalid registry record: {}\n",
            path.display()
        ));
    }
    if pruned > 0 {
        output.push_str(&format!(
            "pruned {pruned} stale registration file(s) whose server process is gone\n"
        ));
    }
    output
}

/// Remove the registration files of dead servers (HS2-GWFEAA). Live and unparseable
/// records are never touched; a file that disappears meanwhile counts as pruned.
pub(crate) fn prune_stale_records(stale_records: &[PathBuf]) -> usize {
    stale_records
        .iter()
        .filter(|path| match std::fs::remove_file(path) {
            Ok(()) => true,
            Err(error) => error.kind() == std::io::ErrorKind::NotFound,
        })
        .count()
}

/// Whether a registered server's process still runs, natively on every platform
/// (HS2-W7E2MJ: this once answered "dead" for every Windows server).
pub(crate) fn process_is_alive(pid: u32) -> bool {
    hotsheet_cli::process_liveness::pid_alive(pid)
}

pub(crate) fn resolve_server_binary(
    current_exe: &Path,
    path: Option<&std::ffi::OsStr>,
) -> Result<PathBuf> {
    let sibling = current_exe
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("hotsheet-server{}", std::env::consts::EXE_SUFFIX));
    if sibling.is_file() {
        return Ok(sibling);
    }
    if let Some(found) = path.and_then(|paths| {
        std::env::split_paths(paths)
            .map(|dir| dir.join(format!("hotsheet-server{}", std::env::consts::EXE_SUFFIX)))
            .find(|candidate| candidate.is_file())
    }) {
        return Ok(found);
    }
    bail!(
        "hotsheet-server is not installed: expected it beside hotsheet-cli at {} or on PATH",
        sibling.display()
    )
}

pub(crate) fn verify_server_version(exe: &Path) -> Result<()> {
    let output = hotsheet_ticketing::git::launch(exe)
        .arg("--version")
        .output()
        .with_context(|| format!("could not run {} --version", exe.display()))?;
    if !output.status.success() {
        bail!("{} --version exited with {}", exe.display(), output.status);
    }
    let reported = String::from_utf8_lossy(&output.stdout);
    let version = reported.split_whitespace().next_back().unwrap_or_default();
    if version != env!("CARGO_PKG_VERSION") {
        bail!(
            "hotsheet-cli {} cannot launch hotsheet-server {} at {}; install matching binaries",
            env!("CARGO_PKG_VERSION"),
            if version.is_empty() {
                "(unknown)"
            } else {
                version
            },
            exe.display()
        );
    }
    Ok(())
}

pub(crate) fn server_args(
    path: &Path,
    bind: &str,
    remote_transport: Option<&str>,
    local_bind: Option<&str>,
    secret: Option<&str>,
    stop: ServeStop,
    launcher: Option<&str>,
) -> Vec<std::ffi::OsString> {
    let mut args = vec![
        "-C".into(),
        path.as_os_str().to_owned(),
        "--bind".into(),
        bind.into(),
    ];
    if let Some(mode) = remote_transport {
        args.extend(["--remote-transport".into(), mode.into()]);
    }
    if let Some(local_bind) = local_bind {
        args.extend(["--local-bind".into(), local_bind.into()]);
    }
    if let Some(secret) = secret {
        args.extend(["--secret".into(), secret.into()]);
    }
    if stop.stop {
        args.push("--stop".into());
    }
    if stop.kill_all_terminals {
        args.push("--kill-all-terminals".into());
    }
    if stop.force {
        args.push("--force".into());
    }
    if let Some(launcher) = launcher {
        args.extend(["--launcher".into(), launcher.into()]);
    }
    args
}

pub(crate) fn filtered_route(base: &str, filters: &[(&str, String)]) -> String {
    if filters.is_empty() {
        return base.to_owned();
    }
    let query = filters
        .iter()
        .map(|(key, value)| format!("{key}={}", urlencoding_component(value)))
        .collect::<Vec<_>>()
        .join("&");
    format!("{base}?{query}")
}

/// Print the local server's live state (HS2-JTTQMY): the selected store's snapshot, or
/// every hosted store's with `all`. The server owns the claim tracker, so there is no
/// serverless form; with no server running this fails like the other server reads.
fn cmd_live_state(store: &Path, all: bool) -> Result<()> {
    let body = local_server_json(store, "GET", "live-state")?;
    if all {
        println!("{}", serde_json::to_string_pretty(&body)?);
        return Ok(());
    }
    let wanted = hotsheet_sync::paths::canonicalize(store).unwrap_or_else(|_| store.to_path_buf());
    let found = body["stores"].as_array().and_then(|stores| {
        stores.iter().find(|entry| {
            entry["root"].as_str().is_some_and(|root| {
                let root = Path::new(root);
                hotsheet_sync::paths::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
                    == wanted
            })
        })
    });
    match found {
        Some(entry) => {
            println!("{}", serde_json::to_string_pretty(entry)?);
            Ok(())
        }
        None => bail!(
            "the local server does not host {}; open the project, or pass --all",
            store.display()
        ),
    }
}

/// Report a CI run (HS2-M8HHEA) through the same `POST /checkouts/{reference}/ci-status`
/// route any other reporter uses; the server validates it and pushes it in the live state.
/// `ci clear` (HS2-7PSBHQ) forgets the stored run through `DELETE` on the same route.
fn cmd_ci(store: &Path, cmd: CiCmd) -> Result<()> {
    let (checkout, method, body, query) = match cmd {
        CiCmd::Report {
            status,
            checkout,
            branch,
            sha,
            run_url,
            workflow,
            started_at_ms,
            finished_at_ms,
        } => (
            checkout,
            "POST",
            Some(serde_json::json!({
                "status": status,
                "branch": branch,
                "sha": sha,
                "run_url": run_url,
                "workflow": workflow,
                "started_at_ms": started_at_ms,
                "finished_at_ms": finished_at_ms,
            })),
            String::new(),
        ),
        // HS2-7PSBHQ: the headless form of the sidebar's Clear CI Status.
        CiCmd::Clear {
            checkout,
            reported_at_ms,
            branch,
            workflow,
        } => {
            // HS2-D3JJ49: the filters name one run among the checkout's runs.
            let mut query: Vec<String> = Vec::new();
            if let Some(at) = reported_at_ms {
                query.push(format!("reported_at_ms={at}"));
            }
            for (name, value) in [("branch", branch), ("workflow", workflow)] {
                if let Some(value) = value {
                    query.push(format!("{name}={}", urlencoding_component(&value)));
                }
            }
            let query = if query.is_empty() {
                String::new()
            } else {
                format!("?{}", query.join("&"))
            };
            (checkout, "DELETE", None, query)
        }
    };
    let checkout = match checkout {
        Some(checkout) => checkout,
        None => {
            let cwd = std::env::current_dir()?;
            let root = super::groups::checkout_root_for(store, &cwd).with_context(|| {
                format!(
                    "{} is not inside a checkout of {}; pass --checkout <id|alias|root>",
                    cwd.display(),
                    store.display()
                )
            })?;
            hotsheet_sync::paths::canonicalize(&root)
                .unwrap_or(root)
                .to_string_lossy()
                .into_owned()
        }
    };
    let answer = local_server_json_with_body(
        store,
        method,
        &format!(
            "checkouts/{}/ci-status{query}",
            urlencoding_component(&checkout)
        ),
        body.as_ref(),
    )?;
    println!("{}", serde_json::to_string_pretty(&answer)?);
    Ok(())
}

/// Print the selected store's overnight timeline (HS2-9AN4DN) straight from its files, the same
/// segments and completion ticks `GET /live-history` serves for it.
fn cmd_live_history(store: &Path, hours: u32) -> Result<()> {
    use hotsheet_ticketing::live_history::{
        completions_between, history_path, read_records, segments,
    };
    let until = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis(),
    )?;
    let since = until - i64::from(hours) * 60 * 60 * 1000;
    let records = read_records(&history_path(store))?;
    let tickets = hotsheet_ticketing::FsStore::open(store)?
        .list_tickets_resilient()?
        .tickets;
    let body = serde_json::json!({
        "since_ms": since,
        "until_ms": until,
        "segments": segments(&records, since, until),
        "completions": completions_between(&tickets, since, until),
    });
    println!("{}", serde_json::to_string_pretty(&body)?);
    Ok(())
}

pub(crate) fn print_local_server_json(store: &Path, method: &str, route: &str) -> Result<()> {
    let body = local_server_json(store, method, route)?;
    println!("{}", serde_json::to_string_pretty(&body)?);
    Ok(())
}

pub(crate) fn local_server_json(
    store: &Path,
    method: &str,
    route: &str,
) -> Result<serde_json::Value> {
    local_server_json_with_body(store, method, route, None)
}

/// A project-scoped request: the host anchored on `store`, else the machine host, which
/// serves every registered project (HS2-VG3E8N).
pub(crate) fn local_server_json_with_body(
    store: &Path,
    method: &str,
    route: &str,
    body: Option<&serde_json::Value>,
) -> Result<serde_json::Value> {
    let server = local_host(store, HostScope::Project)?;
    server_json_with_body(&server, method, route, body)
}

/// A host-wide request (browser sessions, lifecycle): the machine host, else a host started
/// on `store` with `hotsheet-cli serve` (HS2-VG3E8N).
pub(crate) fn host_json_with_body(
    store: &Path,
    method: &str,
    route: &str,
    body: Option<&serde_json::Value>,
) -> Result<serde_json::Value> {
    let server = local_host(store, HostScope::Machine)?;
    server_json_with_body(&server, method, route, body)
}

fn print_host_json(store: &Path, method: &str, route: &str) -> Result<()> {
    let body = host_json_with_body(store, method, route, None)?;
    println!("{}", serde_json::to_string_pretty(&body)?);
    Ok(())
}

/// A read of one project store (`analytics/tickets`, `activity`) through the store-scoped
/// route, so the machine host, anchored on its empty bootstrap store, reads the project's
/// store rather than its own; the host answers 404 for a store it does not serve
/// (HS2-82A7A7).
fn print_store_server_json(store: &Path, route: &str) -> Result<()> {
    let route = store_route(store, route)?;
    let body = local_server_json(store, "GET", &route)?;
    println!("{}", serde_json::to_string_pretty(&body)?);
    Ok(())
}

/// `stores/{id}/{route}` for the selected store, `id` being the host's path-derived store id.
fn store_route(store: &Path, route: &str) -> Result<String> {
    let opened = hotsheet_ticketing::FsStore::open(store)
        .with_context(|| format!("{} is not a Hot Sheet store", store.display()))?;
    Ok(format!(
        "stores/{}/{route}",
        urlencoding_component(&hotsheet_ticketing::git_connection_id(&opened))
    ))
}

/// The host serving `store`'s projects, or an error when none runs (HS2-ZYWCKS).
pub(crate) fn local_project_host(
    store: &Path,
) -> Result<hotsheet_cli::external_launch::ServerInstance> {
    local_host(store, HostScope::Project)
}

fn local_host(
    store: &Path,
    scope: HostScope,
) -> Result<hotsheet_cli::external_launch::ServerInstance> {
    hotsheet_cli::external_launch::discover_local_host(
        store,
        &hotsheet_plugins::hotsheet_home(),
        scope,
    )
}

pub(crate) fn server_json_with_body(
    server: &hotsheet_cli::external_launch::ServerInstance,
    method: &str,
    route: &str,
    body: Option<&serde_json::Value>,
) -> Result<serde_json::Value> {
    // HS2-9ABVDW: an error status is read here, for the server's own message.
    let agent = hotsheet_http::build(
        hotsheet_http::config()
            .http_status_as_error(false)
            .timeout_global(Some(std::time::Duration::from_secs(10))),
    );
    server_json_with_agent(&agent, server, method, route, body)
}

fn server_json_with_agent(
    agent: &ureq::Agent,
    server: &hotsheet_cli::external_launch::ServerInstance,
    method: &str,
    route: &str,
    body: Option<&serde_json::Value>,
) -> Result<serde_json::Value> {
    let endpoint = format!("{}/{}", server.url.trim_end_matches('/'), route);
    let body = body.map(serde_json::to_string).transpose()?;
    let mut headers = vec![("X-Hotsheet-Secret", server.secret.expose())];
    if body.is_some() {
        headers.push(("Content-Type", "application/json"));
    }
    let mut response = hotsheet_http::run(
        agent,
        method,
        &endpoint,
        &headers,
        body.as_deref().map(str::as_bytes),
    )?;
    let status = response.status().as_u16();
    if response.status().is_redirection() && agent.config().max_redirects() == 0 {
        bail!("Hot Sheet server request returned an unexpected redirect (HTTP {status})");
    }
    if status >= 400 {
        let body = response.body_mut().read_to_string().unwrap_or_default();
        let message = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|body| body["error"].as_str().map(str::to_owned))
            .unwrap_or_else(|| format!("server returned HTTP {status}"));
        bail!("Hot Sheet server request failed: {message}");
    }
    let text = response.body_mut().read_to_string()?;
    Ok(if text.trim().is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_str(&text)?
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_h3s7yq_feedback_primary_route_encodes_the_terminal_id() {
        assert_eq!(
            feedback_primary_route("term 1/x"),
            "terminals/term%201%2Fx/feedback-primary"
        );
    }

    #[test]
    fn hs2_82a7a7_project_reads_name_the_selected_store() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("project.hs2");
        let store = hotsheet_ticketing::FsStore::init(
            &path,
            &hotsheet_ticketing::StoreMetadata::new(hotsheet_ticketing::DEFAULT_TICKET_PREFIX),
        )
        .unwrap();
        let id = hotsheet_ticketing::git_connection_id(&store);
        assert_eq!(
            store_route(&path, "analytics/tickets").unwrap(),
            format!("stores/{id}/analytics/tickets")
        );
        assert_eq!(
            store_route(&path, "activity?limit=5").unwrap(),
            format!("stores/{id}/activity?limit=5")
        );
        let missing = store_route(&root.path().join("missing"), "activity")
            .unwrap_err()
            .to_string();
        assert!(missing.contains("is not a Hot Sheet store"), "{missing}");
    }

    #[test]
    fn sibling_server_wins_over_path_and_arguments_are_forwarded_exactly() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let cli = bin.join(format!("hotsheet-cli{}", std::env::consts::EXE_SUFFIX));
        let sibling = bin.join(format!("hotsheet-server{}", std::env::consts::EXE_SUFFIX));
        let path_server =
            elsewhere.join(format!("hotsheet-server{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&sibling, "").unwrap();
        std::fs::write(&path_server, "").unwrap();

        assert_eq!(
            resolve_server_binary(&cli, Some(elsewhere.as_os_str())).unwrap(),
            sibling
        );
        assert_eq!(
            server_args(
                Path::new("store path"),
                "127.0.0.1:0",
                None,
                None,
                Some("secret"),
                ServeStop {
                    stop: true,
                    kill_all_terminals: true,
                    force: false,
                },
                None
            ),
            [
                "-C",
                "store path",
                "--bind",
                "127.0.0.1:0",
                "--secret",
                "secret",
                "--stop",
                "--kill-all-terminals"
            ]
            .map(std::ffi::OsString::from)
        );
        // HS2-9AWEX5: a forced stop forwards --force so the server stops a pinned owner.
        assert_eq!(
            server_args(
                Path::new("s"),
                "127.0.0.1:0",
                None,
                None,
                None,
                ServeStop {
                    stop: true,
                    kill_all_terminals: false,
                    force: true,
                },
                None
            ),
            ["-C", "s", "--bind", "127.0.0.1:0", "--stop", "--force"].map(std::ffi::OsString::from)
        );
        // HS2-GWFEAA: a launch names its launcher so the registration can say who owns it.
        assert_eq!(
            server_args(
                Path::new("s"),
                "127.0.0.1:0",
                None,
                None,
                None,
                ServeStop::default(),
                Some("cli")
            ),
            ["-C", "s", "--bind", "127.0.0.1:0", "--launcher", "cli"].map(std::ffi::OsString::from)
        );
        assert_eq!(
            server_args(
                Path::new("s"),
                "0.0.0.0:8787",
                Some("http"),
                None,
                None,
                ServeStop::default(),
                Some("cli")
            ),
            [
                "-C",
                "s",
                "--bind",
                "0.0.0.0:8787",
                "--remote-transport",
                "http",
                "--launcher",
                "cli"
            ]
            .map(std::ffi::OsString::from)
        );
        // HS2-QPJQ7A: an explicit local listener address reaches the server.
        assert_eq!(
            server_args(
                Path::new("s"),
                "0.0.0.0:8787",
                Some("mtls"),
                Some("127.0.0.1:18790"),
                None,
                ServeStop::default(),
                None
            ),
            [
                "-C",
                "s",
                "--bind",
                "0.0.0.0:8787",
                "--remote-transport",
                "mtls",
                "--local-bind",
                "127.0.0.1:18790"
            ]
            .map(std::ffi::OsString::from)
        );
    }

    /// Serves one `/health` request after `delay`, answering `body`.
    fn slow_health_stub(delay: std::time::Duration, body: &'static str) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request);
            // The stub models a slow server: a busy host or a /health scan that waits out
            // its own budget, not the test waiting for state.
            std::thread::sleep(delay);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
        });
        url
    }

    #[test]
    fn hs2_h4cbz5_inventory_probe_waits_out_a_slow_but_live_server() {
        // The old 500 ms read window labeled a live server answering in ~0.8 s unhealthy.
        assert!(INVENTORY_PROBE_TIMEOUT >= std::time::Duration::from_secs(3));
        assert!(INVENTORY_PROBE_CONNECT >= std::time::Duration::from_secs(1));
        let agent = inventory_probe_agent();
        let slow = slow_health_stub(std::time::Duration::from_millis(800), r#"{"status":"ok"}"#);
        assert!(inventory_health_ok(&agent, &format!("{slow}/")));
        let wrong = slow_health_stub(std::time::Duration::ZERO, r#"{"status":"starting"}"#);
        assert!(!inventory_health_ok(&agent, &wrong));
        let refused = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed = format!("http://{}", refused.local_addr().unwrap());
        drop(refused);
        assert!(!inventory_health_ok(&agent, &closed));
    }

    #[test]
    fn server_inventory_deduplicates_stores_checks_health_and_omits_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let records = [
            (
                "one.json",
                r#"{"pid":42,"url":"http://127.0.0.1:8787","secret":"never-print-me","store_path":"/stores/one","started_at":"2026-09-10T01:00:00Z","launcher":"local-host-snapshot","build_revision":"source-sha256:abc","executable":"/tmp/snapshot/bin/hotsheet-server"}"#,
            ),
            (
                "two.json",
                r#"{"pid":42,"url":"http://127.0.0.1:8787","secret":"never-print-me","store_path":"/stores/two","started_at":"2026-09-10T01:00:00Z","remote_url":"https://0.0.0.0:18787"}"#,
            ),
            (
                "stale.json",
                r#"{"pid":99,"url":"http://127.0.0.1:9999","secret":"also-private","store_path":"/stores/old","started_at":"2026-09-09T01:00:00Z"}"#,
            ),
            ("broken.json", "not json"),
        ];
        for (name, contents) in records {
            std::fs::write(dir.path().join(name), contents).unwrap();
        }
        let health_checks = std::cell::Cell::new(0);
        let inventory = server_inventory(
            read_registry_records(dir.path()).unwrap(),
            |pid| pid == 42,
            |url| {
                health_checks.set(health_checks.get() + 1);
                url.ends_with(":8787")
            },
        );
        let servers = &inventory.servers;
        assert_eq!(servers.len(), 2, "two registrations share one live server");
        assert_eq!(health_checks.get(), 1, "stale processes are not probed");
        assert_eq!(servers[0].status, "healthy");
        assert_eq!(servers[0].stores, ["/stores/one", "/stores/two"]);
        // HS2-GWFEAA: identity fields come from whichever registration carries them.
        assert_eq!(servers[0].launcher.as_deref(), Some("local-host-snapshot"));
        assert_eq!(
            servers[0].build_revision.as_deref(),
            Some("source-sha256:abc")
        );
        assert_eq!(servers[1].status, "stale");
        assert_eq!(servers[1].launcher, None, "legacy records have no launcher");
        assert_eq!(inventory.invalid, [dir.path().join("broken.json")]);
        assert_eq!(inventory.stale_records, [dir.path().join("stale.json")]);
        let rendered = render_server_inventory(&inventory, 0);
        assert!(rendered.contains("healthy   pid=42"));
        assert!(rendered.contains("launcher=local-host-snapshot build=source-sha256:abc"));
        assert!(rendered.contains("  executable: /tmp/snapshot/bin/hotsheet-server"));
        // HS2-QPJQ7A: the health check uses the loopback URL; the remote listener is shown.
        assert!(rendered.contains("  remote listener: https://0.0.0.0:18787"));
        assert!(rendered.contains("stale     pid=99"));
        assert!(rendered.contains("launcher=unknown build=unknown"));
        assert!(rendered.contains("invalid registry record"));
        assert!(!rendered.contains("pruned"));
        assert!(!rendered.contains("never-print-me"));
        assert!(!rendered.contains("also-private"));
        assert!(!rendered.contains("secret"));

        // HS2-GWFEAA: listing prunes only the dead server's files; live and invalid stay.
        let pruned = prune_stale_records(&inventory.stale_records);
        assert_eq!(pruned, 1);
        assert!(!dir.path().join("stale.json").exists());
        assert!(dir.path().join("one.json").exists());
        assert!(dir.path().join("two.json").exists());
        assert!(dir.path().join("broken.json").exists());
        assert!(
            render_server_inventory(&inventory, pruned).contains("pruned 1 stale registration")
        );
        assert_eq!(
            prune_stale_records(&inventory.stale_records),
            1,
            "a vanished file still counts"
        );
        let again = server_inventory(
            read_registry_records(dir.path()).unwrap(),
            |pid| pid == 42,
            |_| true,
        );
        assert_eq!(again.servers.len(), 1);
        assert!(again.stale_records.is_empty());
    }

    #[test]
    fn path_fallback_and_missing_binary_are_explicit() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let cli = bin.join("hotsheet-cli");
        let path_server =
            elsewhere.join(format!("hotsheet-server{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&path_server, "").unwrap();
        assert_eq!(
            resolve_server_binary(&cli, Some(elsewhere.as_os_str())).unwrap(),
            path_server
        );

        let error = resolve_server_binary(&cli, None).unwrap_err().to_string();
        assert!(error.contains("hotsheet-server is not installed"));
        assert!(error.contains("beside hotsheet-cli"));
    }
}
