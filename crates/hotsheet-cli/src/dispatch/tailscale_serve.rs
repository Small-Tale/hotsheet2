//! `hotsheet-cli remote serve`: serve the loopback browser host privately over tailnet HTTPS
//! through Tailscale Serve (HS2-747RTD).
//!
//! The host keeps listening on loopback only; Serve terminates TLS on the tailnet and proxies
//! to `http://127.0.0.1:<port>`. Serve connects from loopback, so the host must run with
//! `HOTSHEET_BROWSER_AUTH_MODE=remote`: a local-mode host would treat every tailnet browser as
//! this machine's own trusted browser. `start` refuses in that case.
//!
//! Hot Sheet adds only one HTTPS route and records it under
//! `${HOTSHEET_HOME}/remote-access/tailscale-serve.json`; `stop` removes only a route that
//! record names and that is still unchanged. Unrelated Serve configuration is never edited,
//! Funnel is never enabled, and nothing falls back to plaintext.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use std::time::Duration;

use anyhow::{Result, bail};
use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The browser host's default loopback port (`npm run prod` and `npm run dev`).
const DEFAULT_HOST_PORT: u16 = 4175;
const OWNERSHIP_FILE: &str = "tailscale-serve.json";
/// The Tailscale CLI override, for a non-standard install and for tests.
pub(crate) const TAILSCALE_BIN_ENV: &str = "HOTSHEET_TAILSCALE_BIN";
const MAC_APP_CLI: &str = "/Applications/Tailscale.app/Contents/MacOS/Tailscale";

#[derive(Subcommand)]
pub(crate) enum ServeCmd {
    /// Check Tailscale and the local browser host, then serve the host privately over tailnet
    /// HTTPS. Repeating it changes nothing; it prints the private URL.
    Start(ServeTarget),
    /// Report Tailscale readiness, the host's browser auth mode, the Serve route and whether
    /// Hot Sheet added it, with the next step for each problem. Changes nothing.
    Status(ServeTarget),
    /// Remove the Serve route `start` added. Routes Hot Sheet did not add, or that changed since,
    /// are left as they are. Repeating it changes nothing.
    Stop(ServeTarget),
}

#[derive(Args, Clone, Copy)]
pub(crate) struct ServeTarget {
    /// The loopback port the browser host listens on (`npm run prod` and `npm run dev` use 4175).
    #[arg(long, default_value_t = DEFAULT_HOST_PORT)]
    port: u16,
    /// The tailnet HTTPS port Serve listens on.
    #[arg(long, default_value_t = 443)]
    https_port: u16,
}

/// The Tailscale CLI, behind a seam so tests never touch the live tailnet configuration.
pub(crate) trait Tailscale {
    /// Run `tailscale <args>`; `Ok` carries stdout.
    fn run(&self, args: &[String]) -> Result<String, TailscaleError>;
}

#[derive(Debug)]
pub(crate) enum TailscaleError {
    /// No Tailscale CLI was found.
    Missing,
    /// The CLI ran and failed; the message is its trimmed stderr.
    Failed(String),
}

/// How the browser host on the chosen port answered its application document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum HostMode {
    /// Nothing answered on the port.
    Down,
    /// Something answered without Hot Sheet's browser auth stamp.
    NotHotSheet,
    /// A Hot Sheet host that trusts every loopback browser.
    Local,
    /// A Hot Sheet host that requires host-approved browser sessions.
    Remote,
}

/// The seams `start`, `status` and `stop` use.
pub(crate) struct ServeEnv<'a> {
    pub tailscale: &'a dyn Tailscale,
    pub probe_host: &'a dyn Fn(u16) -> HostMode,
    pub home: &'a Path,
}

pub(crate) fn run(command: ServeCmd, home: &Path) -> Result<Value> {
    let tailscale = SystemTailscale::locate();
    let env = ServeEnv {
        tailscale: &tailscale,
        probe_host: &probe_host,
        home,
    };
    match command {
        ServeCmd::Start(target) => start(&env, target),
        ServeCmd::Status(target) => Ok(serde_json::to_value(status(&env, target)?)?),
        ServeCmd::Stop(target) => stop(&env, target),
    }
}

// ---------------------------------------------------------------- Tailscale readiness

/// What `tailscale status --json` says about using Serve on this node.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Readiness {
    installed: bool,
    backend_state: Option<String>,
    /// This node's MagicDNS name, without the trailing dot.
    node: Option<String>,
    https_enabled: bool,
}

fn readiness(tailscale: &dyn Tailscale) -> Result<Readiness> {
    let output = match tailscale.run(&args(&["status", "--json"])) {
        Ok(output) => output,
        Err(TailscaleError::Missing) => {
            return Ok(Readiness {
                installed: false,
                backend_state: None,
                node: None,
                https_enabled: false,
            });
        }
        // A stopped daemon still answers `status --json`; a failure here is the daemon itself.
        Err(TailscaleError::Failed(message)) => {
            bail!("`tailscale status --json` failed: {message}")
        }
    };
    let status: Value = parse_json(&output, "tailscale status --json")?;
    let node = status
        .pointer("/Self/DNSName")
        .and_then(Value::as_str)
        .map(|name| name.trim_end_matches('.').to_owned())
        .filter(|name| !name.is_empty());
    let https_enabled = status
        .get("CertDomains")
        .and_then(Value::as_array)
        .is_some_and(|domains| !domains.is_empty());
    Ok(Readiness {
        installed: true,
        backend_state: status
            .get("BackendState")
            .and_then(Value::as_str)
            .map(str::to_owned),
        node,
        https_enabled,
    })
}

/// Each reason Serve cannot be used yet, as the exact next step to take.
fn readiness_problems(readiness: &Readiness) -> Vec<String> {
    if !readiness.installed {
        return vec![format!(
            "Install Tailscale (https://tailscale.com/download) and sign in, or set {TAILSCALE_BIN_ENV} to its CLI."
        )];
    }
    let mut problems = Vec::new();
    match readiness.backend_state.as_deref() {
        Some("Running") => {}
        Some("NeedsLogin") => problems.push("Sign in to Tailscale: run `tailscale login`.".into()),
        Some("NeedsMachineAuth") => {
            problems.push("Approve this machine in the Tailscale admin console (Machines).".into())
        }
        Some("Stopped") => problems.push("Connect Tailscale: run `tailscale up`.".into()),
        other => problems.push(format!(
            "Tailscale is not running (state {}); open Tailscale and connect.",
            other.unwrap_or("unknown")
        )),
    }
    if readiness.backend_state.as_deref() == Some("Running") {
        if readiness.node.is_none() {
            problems.push(
                "Turn on MagicDNS for the tailnet in the Tailscale admin console (DNS).".into(),
            );
        }
        if !readiness.https_enabled {
            problems.push(
                "Turn on HTTPS certificates for the tailnet in the Tailscale admin console (DNS → HTTPS Certificates)."
                    .into(),
            );
        }
    }
    problems
}

// ---------------------------------------------------------------- Serve routes

/// The one route Hot Sheet adds for `target`.
fn proxy_target(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// The live Serve configuration on one HTTPS port, as it bears on Hot Sheet's route.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum Route {
    /// Nothing serves this port.
    Absent,
    /// Exactly the route `start` would add.
    Served,
    /// Something else uses the port; the detail says what.
    Conflict { detail: String },
}

fn serve_config(tailscale: &dyn Tailscale) -> Result<Value> {
    match tailscale.run(&args(&["serve", "status", "--json"])) {
        Ok(output) if output.trim().is_empty() => Ok(Value::Object(Default::default())),
        Ok(output) => parse_json(&output, "tailscale serve status --json"),
        Err(TailscaleError::Missing) => bail!("the Tailscale CLI disappeared"),
        Err(TailscaleError::Failed(message)) => {
            bail!("`tailscale serve status --json` failed: {message}")
        }
    }
}

fn classify_route(config: &Value, node: &str, https_port: u16, target: &str) -> Route {
    let port = https_port.to_string();
    let web_key = format!("{node}:{https_port}");
    let funnel = config
        .pointer(&format!("/AllowFunnel/{}", escape_pointer(&web_key)))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if funnel {
        return Route::Conflict {
            detail: format!(
                "Funnel publishes port {https_port} to the internet; Hot Sheet never manages a public route."
            ),
        };
    }
    let tcp = config.get("TCP").and_then(|tcp| tcp.get(&port));
    // Any web route on this port, for this node or a service name.
    let web: Vec<(&String, &Value)> = config
        .get("Web")
        .and_then(Value::as_object)
        .map(|web| {
            web.iter()
                .filter(|(key, _)| key.rsplit_once(':').is_some_and(|(_, p)| p == port))
                .collect()
        })
        .unwrap_or_default();
    if tcp.is_none() && web.is_empty() {
        return Route::Absent;
    }
    let https = tcp
        .and_then(|tcp| tcp.get("HTTPS"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let forward = tcp
        .and_then(|tcp| tcp.get("TCPForward"))
        .and_then(Value::as_str);
    if let Some(forward) = forward {
        return Route::Conflict {
            detail: format!("port {https_port} forwards raw TCP to {forward}"),
        };
    }
    if !https {
        return Route::Conflict {
            detail: format!("port {https_port} is served without HTTPS"),
        };
    }
    let ours = web.len() == 1
        && *web[0].0 == web_key
        && web[0]
            .1
            .get("Handlers")
            .and_then(Value::as_object)
            .is_some_and(|handlers| {
                handlers.len() == 1
                    && handlers
                        .get("/")
                        .and_then(|handler| handler.as_object())
                        .is_some_and(|handler| {
                            handler.len() == 1
                                && handler.get("Proxy").and_then(Value::as_str) == Some(target)
                        })
            });
    if ours {
        Route::Served
    } else {
        Route::Conflict {
            detail: format!(
                "port {https_port} already serves other content: {}",
                describe_web(&web)
            ),
        }
    }
}

fn describe_web(web: &[(&String, &Value)]) -> String {
    let mut parts = Vec::new();
    for (key, value) in web {
        let handlers = value
            .get("Handlers")
            .and_then(Value::as_object)
            .map(|handlers| {
                handlers
                    .iter()
                    .map(|(path, handler)| {
                        let to = handler
                            .get("Proxy")
                            .or_else(|| handler.get("Path"))
                            .and_then(Value::as_str)
                            .unwrap_or("text");
                        format!("{path} → {to}")
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        parts.push(format!("{key} ({handlers})"));
    }
    if parts.is_empty() {
        "a non-web listener".into()
    } else {
        parts.join("; ")
    }
}

fn escape_pointer(segment: &str) -> String {
    segment.replace('~', "~0").replace('/', "~1")
}

fn private_url(node: &str, https_port: u16) -> String {
    if https_port == 443 {
        format!("https://{node}/")
    } else {
        format!("https://{node}:{https_port}/")
    }
}

// ---------------------------------------------------------------- Ownership record

/// One route `start` added, so `stop` removes only what Hot Sheet created.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct OwnedRoute {
    https_port: u16,
    target: String,
    node: String,
    added_at: String,
}

#[derive(Debug, Default, Deserialize, Serialize)]
struct Ownership {
    #[serde(default)]
    routes: Vec<OwnedRoute>,
}

fn ownership_path(home: &Path) -> PathBuf {
    home.join("remote-access").join(OWNERSHIP_FILE)
}

fn read_ownership(home: &Path) -> Result<Ownership> {
    match std::fs::read(ownership_path(home)) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Ownership::default()),
        Err(error) => Err(error.into()),
    }
}

fn write_ownership(home: &Path, ownership: &Ownership) -> Result<()> {
    let path = ownership_path(home);
    if ownership.routes.is_empty() {
        match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
            _ => return Ok(()),
        }
    }
    let parent = path.parent().expect("ownership file has a parent");
    std::fs::create_dir_all(parent)?;
    let temporary = parent.join(format!("{OWNERSHIP_FILE}.{}.tmp", std::process::id()));
    std::fs::write(&temporary, serde_json::to_vec_pretty(ownership)?)?;
    hotsheet_sync::files::replace(&temporary, &path)?;
    Ok(())
}

fn owned(ownership: &Ownership, https_port: u16) -> Option<&OwnedRoute> {
    ownership
        .routes
        .iter()
        .find(|route| route.https_port == https_port)
}

// ---------------------------------------------------------------- Commands

#[derive(Debug, Serialize)]
pub(crate) struct ServeStatus {
    tailscale: Readiness,
    host: HostStatus,
    route: Option<RouteStatus>,
    /// The private tailnet URL when the route serves this host.
    url: Option<String>,
    /// Every problem, each as its next step; empty when the host is served.
    next_steps: Vec<String>,
}

#[derive(Debug, Serialize)]
struct HostStatus {
    port: u16,
    mode: HostMode,
}

#[derive(Debug, Serialize)]
struct RouteStatus {
    https_port: u16,
    target: String,
    #[serde(flatten)]
    route: Route,
    /// Whether Hot Sheet added this route (and so `stop` will remove it).
    added_by_hot_sheet: bool,
}

fn host_problem(mode: HostMode, port: u16) -> Option<String> {
    let port_argument = if port == DEFAULT_HOST_PORT {
        String::new()
    } else {
        format!(" -- --port {port}")
    };
    let relaunch = format!(
        "Start the browser host with remote sign-in: `HOTSHEET_BROWSER_AUTH_MODE=remote npm run prod{port_argument}` in clients/web."
    );
    match mode {
        HostMode::Remote => None,
        HostMode::Down => Some(format!(
            "No browser host answers on 127.0.0.1:{port}. {relaunch}"
        )),
        HostMode::NotHotSheet => Some(format!(
            "127.0.0.1:{port} is not a Hot Sheet browser host. Choose its port with --port."
        )),
        HostMode::Local => Some(format!(
            "The host on 127.0.0.1:{port} trusts every local browser, and Serve connects from this machine, so every tailnet device would act as this machine. Restart it in remote mode. {relaunch}"
        )),
    }
}

pub(crate) fn status(env: &ServeEnv, target: ServeTarget) -> Result<ServeStatus> {
    let ready = readiness(env.tailscale)?;
    let mut next_steps = readiness_problems(&ready);
    let mode = (env.probe_host)(target.port);
    next_steps.extend(host_problem(mode, target.port));
    let proxy = proxy_target(target.port);
    let mut route = None;
    let mut url = None;
    if let (Some(node), true) = (
        ready.node.as_deref(),
        ready.backend_state.as_deref() == Some("Running"),
    ) {
        let live = classify_route(
            &serve_config(env.tailscale)?,
            node,
            target.https_port,
            &proxy,
        );
        let record = read_ownership(env.home)?;
        let added = owned(&record, target.https_port)
            .is_some_and(|owned| owned.target == proxy && owned.node == node)
            && live == Route::Served;
        match &live {
            Route::Absent => next_steps.push(format!(
                "Serve the host: `hotsheet-cli remote serve start --port {} --https-port {}`.",
                target.port, target.https_port
            )),
            Route::Served => {
                if mode == HostMode::Remote {
                    url = Some(private_url(node, target.https_port));
                }
            }
            Route::Conflict { detail } => next_steps.push(format!(
                "Tailnet HTTPS port {} is in use: {detail}. Pick another with --https-port.",
                target.https_port
            )),
        }
        route = Some(RouteStatus {
            https_port: target.https_port,
            target: proxy,
            route: live,
            added_by_hot_sheet: added,
        });
    }
    Ok(ServeStatus {
        tailscale: ready,
        host: HostStatus {
            port: target.port,
            mode,
        },
        route,
        url,
        next_steps,
    })
}

pub(crate) fn start(env: &ServeEnv, target: ServeTarget) -> Result<Value> {
    let ready = readiness(env.tailscale)?;
    let mut problems = readiness_problems(&ready);
    problems.extend(host_problem((env.probe_host)(target.port), target.port));
    if !problems.is_empty() {
        bail!(
            "Hot Sheet did not change Tailscale Serve.\n- {}",
            problems.join("\n- ")
        );
    }
    let node = ready.node.expect("readiness requires a node name");
    let proxy = proxy_target(target.port);
    let url = private_url(&node, target.https_port);
    let mut record = read_ownership(env.home)?;
    let added_before = owned(&record, target.https_port)
        .is_some_and(|owned| owned.target == proxy && owned.node == node);
    match classify_route(
        &serve_config(env.tailscale)?,
        &node,
        target.https_port,
        &proxy,
    ) {
        Route::Served => {
            return Ok(serde_json::json!({
                "url": url,
                "https_port": target.https_port,
                "target": proxy,
                "changed": false,
                "added_by_hot_sheet": added_before,
            }));
        }
        Route::Conflict { detail } => bail!(
            "Hot Sheet did not change Tailscale Serve: tailnet HTTPS port {} is in use: {detail}. Pick another with --https-port.",
            target.https_port
        ),
        Route::Absent => {}
    }
    let https = format!("--https={}", target.https_port);
    env.tailscale
        .run(&args(&["serve", "--bg", "--yes", &https, &proxy]))
        .map_err(|error| anyhow::anyhow!("`tailscale serve` failed: {}", describe(&error)))?;
    // Record before verifying, so a route that did appear can always be removed by `stop`.
    record
        .routes
        .retain(|route| route.https_port != target.https_port);
    record.routes.push(OwnedRoute {
        https_port: target.https_port,
        target: proxy.clone(),
        node: node.clone(),
        added_at: jiff::Timestamp::now().to_string(),
    });
    write_ownership(env.home, &record)?;
    let live = classify_route(
        &serve_config(env.tailscale)?,
        &node,
        target.https_port,
        &proxy,
    );
    if live != Route::Served {
        bail!(
            "`tailscale serve` finished, but port {} does not serve the host ({live:?}). Run `hotsheet-cli remote serve status`.",
            target.https_port
        );
    }
    Ok(serde_json::json!({
        "url": url,
        "https_port": target.https_port,
        "target": proxy,
        "changed": true,
        "added_by_hot_sheet": true,
    }))
}

pub(crate) fn stop(env: &ServeEnv, target: ServeTarget) -> Result<Value> {
    let mut record = read_ownership(env.home)?;
    let Some(owned) = owned(&record, target.https_port).cloned() else {
        return Ok(serde_json::json!({
            "https_port": target.https_port,
            "changed": false,
            "detail": format!(
                "Hot Sheet added no Serve route on port {}; any route there is left as is. Remove one yourself with `tailscale serve --https={} off`.",
                target.https_port, target.https_port
            ),
        }));
    };
    let ready = readiness(env.tailscale)?;
    if ready.backend_state.as_deref() != Some("Running") {
        bail!(
            "Tailscale is not running, so the Serve route on port {} cannot be removed now.\n- {}",
            target.https_port,
            readiness_problems(&ready).join("\n- ")
        );
    }
    let live = classify_route(
        &serve_config(env.tailscale)?,
        &owned.node,
        owned.https_port,
        &owned.target,
    );
    let detail = match live {
        Route::Absent => "The route was already gone.".to_owned(),
        Route::Conflict { detail } => {
            format!("The route changed after Hot Sheet added it ({detail}), so it is left as is.")
        }
        Route::Served => {
            let https = format!("--https={}", owned.https_port);
            env.tailscale
                .run(&args(&["serve", &https, "off"]))
                .map_err(|error| {
                    anyhow::anyhow!("`tailscale serve off` failed: {}", describe(&error))
                })?;
            let after = classify_route(
                &serve_config(env.tailscale)?,
                &owned.node,
                owned.https_port,
                &owned.target,
            );
            if after != Route::Absent {
                bail!(
                    "`tailscale serve off` finished, but port {} still serves ({after:?}).",
                    owned.https_port
                );
            }
            record
                .routes
                .retain(|route| route.https_port != owned.https_port);
            write_ownership(env.home, &record)?;
            return Ok(serde_json::json!({
                "https_port": owned.https_port,
                "target": owned.target,
                "changed": true,
            }));
        }
    };
    record
        .routes
        .retain(|route| route.https_port != owned.https_port);
    write_ownership(env.home, &record)?;
    Ok(serde_json::json!({
        "https_port": owned.https_port,
        "target": owned.target,
        "changed": false,
        "detail": detail,
    }))
}

// ---------------------------------------------------------------- System seams

fn args(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_owned()).collect()
}

fn describe(error: &TailscaleError) -> String {
    match error {
        TailscaleError::Missing => "the Tailscale CLI was not found".into(),
        TailscaleError::Failed(message) => message.clone(),
    }
}

fn parse_json(output: &str, command: &str) -> Result<Value> {
    // Version-skew warnings go to stderr, but tolerate any prose before the document.
    let start = output.find('{').unwrap_or(output.len());
    serde_json::from_str(&output[start..])
        .map_err(|error| anyhow::anyhow!("`{command}` did not print JSON: {error}"))
}

pub(crate) struct SystemTailscale {
    binary: Option<PathBuf>,
}

impl SystemTailscale {
    fn locate() -> Self {
        Self {
            binary: locate_tailscale(
                std::env::var_os(TAILSCALE_BIN_ENV),
                std::env::var_os("PATH"),
                Path::new(MAC_APP_CLI),
            ),
        }
    }
}

/// The override when non-blank, else `tailscale` on PATH, else the macOS app's bundled CLI.
fn locate_tailscale(
    explicit: Option<std::ffi::OsString>,
    path: Option<std::ffi::OsString>,
    mac_app: &Path,
) -> Option<PathBuf> {
    if let Some(explicit) = explicit.filter(|value| !value.to_string_lossy().trim().is_empty()) {
        return Some(PathBuf::from(explicit));
    }
    let name = if cfg!(windows) {
        "tailscale.exe"
    } else {
        "tailscale"
    };
    path.iter()
        .flat_map(std::env::split_paths)
        .map(|directory| directory.join(name))
        .find(|candidate| candidate.is_file())
        .or_else(|| (cfg!(target_os = "macos") && mac_app.is_file()).then(|| mac_app.to_owned()))
}

impl Tailscale for SystemTailscale {
    fn run(&self, args: &[String]) -> Result<String, TailscaleError> {
        let binary = self.binary.as_ref().ok_or(TailscaleError::Missing)?;
        let output = hotsheet_ticketing::git::launch(binary)
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::NotFound => TailscaleError::Missing,
                _ => TailscaleError::Failed(error.to_string()),
            })?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let message = stderr
                .lines()
                .filter(|line| !line.starts_with("Warning: client version"))
                .collect::<Vec<_>>()
                .join(" ");
            Err(TailscaleError::Failed(message.trim().to_owned()))
        }
    }
}

/// Read the browser host's application document on loopback and its auth-mode stamp.
fn probe_host(port: u16) -> HostMode {
    let agent = hotsheet_http::build(
        hotsheet_http::config()
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(3)))
            .timeout_global(Some(Duration::from_secs(10))),
    );
    let Ok(mut response) = agent.get(format!("http://127.0.0.1:{port}/")).call() else {
        return HostMode::Down;
    };
    let Ok(html) = response
        .body_mut()
        .with_config()
        .limit(4 * 1024 * 1024)
        .read_to_string()
    else {
        return HostMode::NotHotSheet;
    };
    browser_auth_mode(&html)
}

/// The `hotsheet-browser-auth` meta stamp both the production and the dev host write.
pub(crate) fn browser_auth_mode(html: &str) -> HostMode {
    let attributes = |tag: &str| -> BTreeMap<String, String> {
        let mut found = BTreeMap::new();
        let mut rest = tag;
        while let Some(equals) = rest.find('=') {
            let name = rest[..equals]
                .rsplit(|c: char| c.is_whitespace())
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            let value = rest[equals + 1..].trim_start();
            let Some(quote) = value.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                break;
            };
            let Some(end) = value[1..].find(quote) else {
                break;
            };
            found.insert(name, value[1..1 + end].to_owned());
            rest = &value[end + 2..];
        }
        found
    };
    let lower = html.to_ascii_lowercase();
    let mut offset = 0;
    while let Some(index) = lower[offset..].find("<meta") {
        let start = offset + index;
        let end = lower[start..]
            .find('>')
            .map_or(lower.len(), |end| start + end);
        let found = attributes(&html[start + 5..end]);
        if found.get("name").map(String::as_str) == Some("hotsheet-browser-auth") {
            return match found.get("content").map(String::as_str) {
                Some("remote") => HostMode::Remote,
                Some("local") => HostMode::Local,
                _ => HostMode::NotHotSheet,
            };
        }
        offset = end;
    }
    HostMode::NotHotSheet
}

#[cfg(test)]
#[path = "tailscale_serve_tests.rs"]
mod tests;
