//! The Ably adapter (HS2-BWJWWX, `docs/37` §37.9): a server-owned, blocking Ably Realtime
//! connection over a JSON WebSocket that attaches the bound channels and turns a GitHub push
//! payload delivered through an Ably incoming webhook into a remote-change hint.
//!
//! The credential is an Ably API key kept in the OS credential store. It never travels in a URL
//! (HS2-3FY66R): the adapter sends it only in the `Authorization` header of a REST
//! `requestToken` call, for a short-lived token whose capability is subscribe on exactly the
//! bound channels, and connects with that token. The token is renewed in place with an `AUTH`
//! message before it expires; a token the service no longer accepts is replaced on the next
//! connection, which resumes. Neither the key nor a token is printed: every error message has
//! them stripped. Give the key the narrowest capability too, subscribe on the bound channels.
//! The adapter reads only the repository, ref and tip of a push; the payload is never kept.
//!
//! Reconnection resumes (HS2-BWJWWX): the adapter remembers, per connection, Ably's connection
//! key and each channel's last `channelSerial`. A reconnect inside the connection's state TTL
//! asks the service to `resume` and re-attaches every channel from its serial, so messages
//! published during a short gap are replayed. Only when every channel attaches with the
//! `RESUMED` flag does it report `Connected { resumed: true }`; on any doubt it reports a gap,
//! and the hub rechecks every bound source.

use std::collections::{BTreeMap, HashMap};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hotsheet_sync::LockExt;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tungstenite::client::IntoClientRequest;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Connector, HandshakeError, Message, WebSocket, client_tls_with_config};

use super::github::{Mapped, Skip, map_push, map_value};
use super::model::{
    AdapterDescriptor, AdapterError, CONTRACT_VERSION, ChangeAdapter, ConnectionContext, Event,
    SettingSpec,
};

pub const ADAPTER_ID: &str = "ably";
/// Ably's realtime endpoint. A connection's `endpoint` setting overrides it (a private or
/// regional endpoint, or a loopback server in development).
pub const DEFAULT_ENDPOINT: &str = "wss://main.realtime.ably.net";

// ProtocolMessage actions (Ably protocol v2, JSON).
const HEARTBEAT: u8 = 0;
const CONNECTED: u8 = 4;
const DISCONNECT_ED: u8 = 6;
const CLOSE: u8 = 7;
const CLOSED: u8 = 8;
const ERROR: u8 = 9;
const ATTACH: u8 = 10;
const ATTACHED: u8 = 11;
const DETACHED: u8 = 13;
const PRESENCE: u8 = 14;
const MESSAGE: u8 = 15;
const AUTH: u8 = 17;

/// Ably's token error codes (40140–40149, 40142 "token expired"): the token is no longer
/// accepted, but the key may still issue another, so the connection is replaced, not stopped.
const TOKEN_ERRORS: std::ops::RangeInclusive<u32> = 40140..=40149;
/// The most of a token-request answer the adapter reads.
const MAX_TOKEN_RESPONSE_BYTES: u64 = 64 * 1024;
/// A path segment: everything but RFC 3986's unreserved characters is percent-encoded.
const PATH_SEGMENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'.')
    .remove(b'-')
    .remove(b'_')
    .remove(b'~');
/// The `ATTACHED` flag saying the channel's message continuity was kept (Ably `RESUMED`, 1 << 2).
const FLAG_RESUMED: u64 = 1 << 2;
/// Ably's defaults when `CONNECTED` omits `connectionDetails`: how long the service keeps a
/// dropped connection's state, and the longest it stays silent on a healthy one.
const DEFAULT_STATE_TTL: Duration = Duration::from_secs(120);
const DEFAULT_MAX_IDLE: Duration = Duration::from_secs(15);

const MAX_FRAME_BYTES: usize = 1024 * 1024;

#[derive(Debug, Deserialize)]
struct ErrorInfo {
    #[serde(default)]
    code: u32,
    #[serde(default, rename = "statusCode")]
    status_code: u32,
    #[serde(default)]
    message: String,
}

#[derive(Debug, Deserialize)]
struct WireMessage {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    data: Value,
}

#[derive(Debug, Default, Deserialize)]
struct ConnectionDetails {
    #[serde(default, rename = "connectionKey")]
    connection_key: Option<String>,
    #[serde(default, rename = "connectionStateTtl")]
    connection_state_ttl: Option<u64>,
    #[serde(default, rename = "maxIdleInterval")]
    max_idle_interval: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct Protocol {
    action: u8,
    #[serde(default)]
    channel: Option<String>,
    #[serde(default, rename = "channelSerial")]
    channel_serial: Option<String>,
    #[serde(default)]
    flags: u64,
    #[serde(default)]
    id: Option<String>,
    #[serde(default, rename = "connectionDetails")]
    connection_details: Option<ConnectionDetails>,
    #[serde(default)]
    messages: Vec<WireMessage>,
    #[serde(default)]
    error: Option<ErrorInfo>,
}

/// What one connection keeps between runs so a reconnect can resume (RTN15b, RTL15b). It
/// belongs to one endpoint and credential: a changed key or endpoint starts afresh.
#[derive(Debug, Clone)]
struct Resume {
    fingerprint: [u8; 32],
    connection_key: Option<String>,
    state_ttl: Duration,
    max_idle: Duration,
    last_activity: Instant,
    /// Each channel's last `channelSerial`, sent back on `ATTACH` (RTL4c1).
    serials: BTreeMap<String, String>,
}

impl Resume {
    fn fresh(fingerprint: [u8; 32]) -> Self {
        Self {
            fingerprint,
            connection_key: None,
            state_ttl: DEFAULT_STATE_TTL,
            max_idle: DEFAULT_MAX_IDLE,
            last_activity: Instant::now(),
            serials: BTreeMap::new(),
        }
    }

    /// Whether the service still holds the connection's state (RTN15g: not after
    /// `connectionStateTtl + maxIdleInterval` without activity).
    fn usable(&self, fingerprint: &[u8; 32]) -> bool {
        &self.fingerprint == fingerprint
            && self.last_activity.elapsed() < self.state_ttl + self.max_idle
    }

    /// Record a frame's channel serial (RTL15b) and forget a channel that left (RTL15b1).
    fn observe(&mut self, frame: &Protocol) {
        let Some(channel) = &frame.channel else {
            return;
        };
        match frame.action {
            MESSAGE | PRESENCE | ATTACHED => {
                if let Some(serial) = &frame.channel_serial {
                    self.serials.insert(channel.clone(), serial.clone());
                }
            }
            DETACHED | ERROR => {
                self.serials.remove(channel);
            }
            _ => {}
        }
    }
}

/// The identity a resume belongs to: the endpoint and a digest of the credential.
fn fingerprint(endpoint: &str, key: &str) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(endpoint.as_bytes());
    hash.update([0]);
    hash.update(key.as_bytes());
    hash.finalize().into()
}

/// What the adapter skipped, by reason. Counts only: a payload is never kept.
#[derive(Debug, Default)]
pub struct Stats {
    pub hints: AtomicU64,
    pub pings: AtomicU64,
    pub not_push: AtomicU64,
    pub ref_deleted: AtomicU64,
    pub oversized: AtomicU64,
    pub malformed: AtomicU64,
    pub missing_field: AtomicU64,
}

impl Stats {
    fn skipped(&self, skip: Skip) {
        let counter = match skip {
            Skip::Ping => &self.pings,
            Skip::NotAPush => &self.not_push,
            Skip::RefDeleted => &self.ref_deleted,
            Skip::Oversized => &self.oversized,
            Skip::Malformed => &self.malformed,
            Skip::MissingField(_) => &self.missing_field,
        };
        counter.fetch_add(1, Ordering::SeqCst);
    }

    /// A plain snapshot, for diagnostics.
    pub fn snapshot(&self) -> [(&'static str, u64); 7] {
        let get = |c: &AtomicU64| c.load(Ordering::SeqCst);
        [
            ("hints", get(&self.hints)),
            ("pings", get(&self.pings)),
            ("not_push", get(&self.not_push)),
            ("ref_deleted", get(&self.ref_deleted)),
            ("oversized", get(&self.oversized)),
            ("malformed", get(&self.malformed)),
            ("missing_field", get(&self.missing_field)),
        ]
    }
}

/// How long the adapter waits at each stage. The defaults suit the real service; tests shorten
/// them.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// The read timeout that lets a connection notice a stop request. A local wake only.
    pub tick: Duration,
    /// How long to wait for the service to confirm the connection and the attachments.
    pub handshake: Duration,
    /// How long a connection may be silent before it is treated as dead. Ably sends a
    /// heartbeat every 15 s, so a minute of silence is a lost connection.
    pub silence: Duration,
    /// The lifetime the adapter asks for each token (HS2-3FY66R). It renews a token at three
    /// quarters of the lifetime the service grants, so a connection sends one `AUTH` frame per
    /// renewal and nothing else on a schedule.
    pub token_ttl: Duration,
}

impl Timing {
    pub const DEFAULT: Timing = Timing {
        tick: Duration::from_secs(1),
        handshake: Duration::from_secs(15),
        silence: Duration::from_secs(60),
        token_ttl: Duration::from_secs(30 * 60),
    };
}

/// A token the service issued for one connection (HS2-3FY66R).
#[derive(Clone)]
struct Token {
    value: hotsheet_sync::secret::SecretString,
    /// The endpoint, key and channels it was issued for: anything else needs a new token.
    scope: [u8; 32],
    /// When the adapter asked for it: the start of its life on this machine's clock.
    issued: Instant,
    /// When to renew it: three quarters of the way through the lifetime the service granted.
    renew_at: Instant,
}

/// The secrets no error message may carry (HS2-3FY66R): the API key and its secret half, every
/// token, the resume key, and the percent-encoded form of each as a URL would carry it.
#[derive(Clone, Default)]
struct Secrets(Vec<String>);

impl Secrets {
    fn of_key(key: &str) -> Self {
        let mut secrets = Secrets::default();
        secrets.add(key);
        // The key's secret half alone is as sensitive as the whole.
        if let Some((_, secret)) = key.split_once(':') {
            secrets.add(secret);
        }
        secrets
    }

    fn add(&mut self, secret: &str) {
        if secret.is_empty() {
            return;
        }
        let encoded: String =
            percent_encoding::utf8_percent_encode(secret, percent_encoding::NON_ALPHANUMERIC)
                .collect();
        for value in [secret.to_owned(), encoded] {
            if !self.0.contains(&value) {
                self.0.push(value);
            }
        }
        // Replace the longest first, so a secret that contains another is removed whole.
        self.0.sort_by_key(|value| std::cmp::Reverse(value.len()));
    }

    fn scrub(&self, message: &str) -> String {
        let mut text = message.to_owned();
        for secret in &self.0 {
            text = text.replace(secret.as_str(), "<redacted>");
        }
        text.chars().filter(|c| !c.is_control()).take(300).collect()
    }
}

pub struct AblyAdapter {
    pub stats: Arc<Stats>,
    timing: Timing,
    /// Resume state per connection id, kept across the hub's reconnects.
    resume: Mutex<HashMap<String, Resume>>,
    /// The current token per connection id, reused by a reconnect inside its life.
    tokens: Mutex<HashMap<String, Token>>,
}

impl Default for AblyAdapter {
    fn default() -> Self {
        Self::new()
    }
}

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

fn now_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis()),
    )
    .unwrap_or(0)
}

/// An endpoint: `wss://host[:port]`, or plain `ws://` to a loopback address for development.
/// No credentials, path, query or fragment: the key is added to the query here, never read from
/// a setting.
pub fn validate_endpoint(endpoint: &str) -> Result<(), String> {
    let plain = endpoint.strip_prefix("ws://");
    // HS2-69T19N: plain ws:// only when the host is exactly a loopback name, never a host
    // that merely starts with one (`ws://localhost.example.net`), so the key never leaves
    // the machine without TLS.
    if !(endpoint.starts_with("wss://") || plain.is_some_and(is_loopback_authority)) {
        return Err("the endpoint must be wss:// (plain ws:// only to a loopback address)".into());
    }
    let rest = endpoint.split_once("://").map_or("", |(_, r)| r);
    let bare = !rest.is_empty()
        && !rest.contains(['@', '?', '#', '/'])
        && !endpoint
            .chars()
            .any(|c| c.is_control() || c.is_whitespace());
    if bare {
        Ok(())
    } else {
        Err(
            "the endpoint is a bare host (and port), without credentials, path, query or fragment"
                .into(),
        )
    }
}

/// Whether `authority` is `localhost`, `127.0.0.1` or `[::1]`, optionally with a `:port`.
fn is_loopback_authority(authority: &str) -> bool {
    let (host, port) = match authority.strip_prefix("[::1]") {
        Some(port) => ("[::1]", port),
        None => authority
            .find(':')
            .map_or((authority, ""), |i| authority.split_at(i)),
    };
    let port_ok = port.is_empty()
        || port.strip_prefix(':').is_some_and(|digits| {
            !digits.is_empty() && digits.len() <= 5 && digits.bytes().all(|b| b.is_ascii_digit())
        });
    port_ok && matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

fn auth_status(info: &ErrorInfo) -> bool {
    !token_error(info)
        && (matches!(info.status_code, 401 | 403)
            || (40100..40200).contains(&info.code)
            || (40300..40400).contains(&info.code))
}

/// Whether the service no longer accepts the token (it expired or was revoked), as opposed to
/// refusing the key itself.
fn token_error(info: &ErrorInfo) -> bool {
    TOKEN_ERRORS.contains(&info.code)
}

/// The REST origin beside a realtime endpoint: `wss://host` → `https://host`, and a loopback
/// `ws://host` → `http://host` in development. Ably serves both on the same domain.
fn rest_origin(endpoint: &str) -> String {
    match (
        endpoint.strip_prefix("wss://"),
        endpoint.strip_prefix("ws://"),
    ) {
        (Some(rest), _) => format!("https://{rest}"),
        (None, Some(rest)) => format!("http://{rest}"),
        _ => endpoint.to_owned(),
    }
}

/// The scope a token belongs to: the endpoint, a digest of the key, and the channels.
fn token_scope(endpoint: &str, key: &str, channels: &[String]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(fingerprint(endpoint, key));
    let mut sorted: Vec<&String> = channels.iter().collect();
    sorted.sort();
    for channel in sorted {
        hash.update([0]);
        hash.update(channel.as_bytes());
    }
    hash.finalize().into()
}

#[derive(Deserialize)]
struct TokenDetails {
    #[serde(default)]
    token: hotsheet_sync::secret::SecretString,
    #[serde(default)]
    issued: Option<u64>,
    #[serde(default)]
    expires: Option<u64>,
}

#[derive(Deserialize)]
struct ErrorBody {
    error: Option<ErrorInfo>,
}

impl AblyAdapter {
    pub fn new() -> Self {
        Self::with_timing(Timing::DEFAULT)
    }

    pub fn with_timing(timing: Timing) -> Self {
        Self {
            stats: Arc::new(Stats::default()),
            timing,
            resume: Mutex::new(HashMap::new()),
            tokens: Mutex::new(HashMap::new()),
        }
    }

    fn endpoint(context: &ConnectionContext) -> &str {
        context
            .settings
            .get("endpoint")
            .map_or(DEFAULT_ENDPOINT, String::as_str)
    }

    /// The TLS configuration for `wss`, built with an explicit crypto provider.
    pub fn tls_config() -> Result<Arc<rustls::ClientConfig>, AdapterError> {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        // The shared outgoing provider, aws-lc-rs (HS2-C51KNF).
        let config = rustls::ClientConfig::builder_with_provider(hotsheet_http::crypto_provider())
            .with_safe_default_protocol_versions()
            .map_err(|e| AdapterError::Config(format!("TLS setup: {e}")))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(Arc::new(config))
    }

    /// The stored key, checked for the `name:secret` shape of an Ably API key.
    fn key(context: &ConnectionContext) -> Result<&str, AdapterError> {
        let key = context
            .credential
            .as_ref()
            .map(hotsheet_sync::secret::SecretString::expose)
            .ok_or_else(|| {
                AdapterError::Config("no credential is stored for this connection".into())
            })?;
        let shaped = key
            .split_once(':')
            .is_some_and(|(name, secret)| !name.is_empty() && !secret.is_empty());
        if !shaped || key.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(AdapterError::Config(
                "the stored credential is not an Ably API key".into(),
            ));
        }
        Ok(key)
    }

    /// Ask the service for a token (HS2-3FY66R): `POST /keys/<name>/requestToken` with the key
    /// in the `Authorization` header only, for subscribe on exactly `channels` (the key's own
    /// capability when there are none, as for a connection test) and [`Timing::token_ttl`].
    fn request_token(
        &self,
        endpoint: &str,
        key: &str,
        channels: &[String],
        secrets: &Secrets,
    ) -> Result<Token, AdapterError> {
        validate_endpoint(endpoint).map_err(AdapterError::Config)?;
        let key_name = key.split_once(':').map_or(key, |(name, _)| name);
        let ttl_ms = u64::try_from(self.timing.token_ttl.as_millis()).unwrap_or(u64::MAX);
        let mut params = json!({ "keyName": key_name, "ttl": ttl_ms, "timestamp": now_ms() });
        if !channels.is_empty() {
            let capability: serde_json::Map<String, Value> = channels
                .iter()
                .map(|channel| (channel.clone(), json!(["subscribe"])))
                .collect();
            // Ably takes the capability as a JSON string.
            params["capability"] = json!(Value::Object(capability).to_string());
        }
        let url = format!(
            "{}/keys/{}/requestToken",
            rest_origin(endpoint),
            percent_encoding::utf8_percent_encode(key_name, PATH_SEGMENT)
        );
        let authorization = {
            use base64::Engine;
            format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(key.as_bytes())
            )
        };
        // No redirect: the key must reach only the host the endpoint names.
        let agent = hotsheet_http::build(
            hotsheet_http::config()
                .max_redirects(0)
                .http_status_as_error(false)
                .timeout_global(Some(self.timing.handshake)),
        );
        let sent = Instant::now();
        let body = params.to_string();
        let transient = |e: &dyn std::fmt::Display| {
            AdapterError::Transient(secrets.scrub(&format!("the token request failed: {e}")))
        };
        let mut response = hotsheet_http::run(
            &agent,
            "POST",
            &url,
            &[
                ("authorization", authorization.as_str()),
                ("content-type", "application/json"),
                ("accept", "application/json"),
            ],
            Some(body.as_bytes()),
        )
        .map_err(|e| transient(&e))?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(MAX_TOKEN_RESPONSE_BYTES)
            .read_to_string()
            .map_err(|e| transient(&e))?;
        if !(200..300).contains(&status) {
            let info = serde_json::from_str::<ErrorBody>(&text)
                .ok()
                .and_then(|body| body.error);
            let detail = info.as_ref().map_or_else(String::new, |info| {
                format!(": {} (code {})", secrets.scrub(&info.message), info.code)
            });
            let what = format!("the service refused the token request (HTTP {status}){detail}");
            return Err(
                if matches!(status, 401 | 403) || info.as_ref().is_some_and(auth_status) {
                    AdapterError::Auth(what)
                } else {
                    AdapterError::Transient(what)
                },
            );
        }
        let details: TokenDetails = serde_json::from_str(&text).map_err(|_| {
            AdapterError::Transient("the token request returned no token details".into())
        })?;
        let token = details.token.expose();
        let usable = !token.is_empty()
            && token.len() <= 4096
            && !token.chars().any(|c| c.is_control() || c.is_whitespace());
        if !usable {
            return Err(AdapterError::Transient(
                "the token request returned no usable token".into(),
            ));
        }
        // The lifetime the service granted, measured on its own clock so skew does not matter.
        let lifetime = match (details.issued, details.expires) {
            (Some(issued), Some(expires)) if expires > issued => {
                Duration::from_millis(expires - issued)
            }
            (_, Some(expires)) => Duration::from_millis(expires.saturating_sub(now_ms())),
            _ => self.timing.token_ttl,
        };
        Ok(Token {
            value: details.token,
            scope: token_scope(endpoint, key, channels),
            issued: sent,
            renew_at: sent + lifetime * 3 / 4,
        })
    }

    /// The connection's current token while it is fresh, else a new one.
    fn token_for(
        &self,
        context: &ConnectionContext,
        key: &str,
        channels: &[String],
        secrets: &Secrets,
    ) -> Result<Token, AdapterError> {
        let endpoint = Self::endpoint(context);
        let scope = token_scope(endpoint, key, channels);
        let cached = self
            .tokens
            .lock_or_recover()
            .remove(&context.connection)
            .filter(|token| token.scope == scope && Instant::now() < token.renew_at);
        match cached {
            Some(token) => Ok(token),
            None => self.request_token(endpoint, key, channels, secrets),
        }
    }

    /// Connect with a token and finish the WebSocket handshake. A refused handshake is an auth
    /// failure. The URL carries the token, never the key (HS2-3FY66R).
    fn open(
        &self,
        context: &ConnectionContext,
        token: &str,
        resume: Option<&str>,
        secrets: &Secrets,
    ) -> Result<Socket, AdapterError> {
        let endpoint = Self::endpoint(context);
        validate_endpoint(endpoint).map_err(AdapterError::Config)?;
        let encoded: String =
            percent_encoding::utf8_percent_encode(token, percent_encoding::NON_ALPHANUMERIC)
                .collect();
        let mut url = format!("{endpoint}/?accessToken={encoded}&format=json&v=2&heartbeats=true");
        // The resume key is as private as the connection: the caller scrubs it from errors too.
        if let Some(resume_key) = resume.filter(|k| !k.is_empty()) {
            url.push_str("&resume=");
            url.extend(percent_encoding::utf8_percent_encode(
                resume_key,
                percent_encoding::NON_ALPHANUMERIC,
            ));
        }
        let request = url
            .as_str()
            .into_client_request()
            .map_err(|e| AdapterError::Config(secrets.scrub(&e.to_string())))?;
        let uri = request.uri().clone();
        let tls = uri.scheme_str() == Some("wss");
        let host = uri
            .host()
            .ok_or_else(|| AdapterError::Config("the endpoint has no host".into()))?
            .to_owned();
        let port = uri.port_u16().unwrap_or(if tls { 443 } else { 80 });
        let transient =
            |e: &dyn std::fmt::Display| AdapterError::Transient(secrets.scrub(&e.to_string()));
        let addr = (host.as_str(), port)
            .to_socket_addrs()
            .map_err(|e| transient(&e))?
            .next()
            .ok_or_else(|| AdapterError::Transient(format!("{host} did not resolve")))?;
        let stream =
            TcpStream::connect_timeout(&addr, self.timing.handshake).map_err(|e| transient(&e))?;
        let _ = stream.set_read_timeout(Some(self.timing.handshake));
        let _ = stream.set_write_timeout(Some(self.timing.handshake));
        let _ = stream.set_nodelay(true);
        let connector = if tls {
            Connector::Rustls(Self::tls_config()?)
        } else {
            Connector::Plain
        };
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_FRAME_BYTES))
            .max_frame_size(Some(MAX_FRAME_BYTES));
        match client_tls_with_config(request, stream, Some(config), Some(connector)) {
            Ok((mut socket, _)) => {
                set_tick(&mut socket, self.timing.tick);
                Ok(socket)
            }
            Err(HandshakeError::Failure(tungstenite::Error::Http(response)))
                if matches!(response.status().as_u16(), 401 | 403) =>
            {
                Err(AdapterError::Auth(format!(
                    "the service refused the connection (HTTP {})",
                    response.status().as_u16()
                )))
            }
            Err(HandshakeError::Failure(e)) => Err(transient(&e)),
            Err(HandshakeError::Interrupted(_)) => Err(AdapterError::Transient(
                "the handshake was interrupted".into(),
            )),
        }
    }

    /// Read until the next protocol message, a stop, or `deadline`.
    fn read(
        &self,
        socket: &mut Socket,
        secrets: &Secrets,
    ) -> Result<Option<Protocol>, AdapterError> {
        match socket.read() {
            Ok(Message::Text(text)) => serde_json::from_str::<Protocol>(text.as_str())
                .map(Some)
                // A frame that is not a protocol message is skipped, never fatal.
                .or(Ok(None)),
            Ok(Message::Close(_)) => Err(AdapterError::Transient(
                "the service closed the connection".into(),
            )),
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(e)) if read_timed_out(&e) => Ok(None),
            Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                Err(AdapterError::Transient("the connection closed".into()))
            }
            Err(e) => Err(AdapterError::Transient(secrets.scrub(&e.to_string()))),
        }
    }

    /// The error for a refusing frame. A token error is transient (HS2-3FY66R): the key may
    /// still issue a token the service accepts.
    fn failure(info: Option<&ErrorInfo>, what: &str, secrets: &Secrets) -> AdapterError {
        match info {
            Some(info) if auth_status(info) => AdapterError::Auth(format!(
                "{what}: {} (code {}, HTTP {})",
                secrets.scrub(&info.message),
                info.code,
                info.status_code
            )),
            Some(info) => AdapterError::Transient(format!(
                "{what}: {} (code {})",
                secrets.scrub(&info.message),
                info.code
            )),
            None => AdapterError::Transient(what.to_owned()),
        }
    }

    /// Wait for the service to confirm the connection; `None` when a stop came first. A refusal
    /// of the token marks `live` so the token is not reused.
    fn await_connected(
        &self,
        socket: &mut Socket,
        live: &mut Live,
        stop: &AtomicBool,
    ) -> Result<Option<Protocol>, AdapterError> {
        let deadline = Instant::now() + self.timing.handshake;
        loop {
            if stop.load(Ordering::SeqCst) {
                return Ok(None);
            }
            match self.read(socket, &live.secrets)? {
                Some(p) if p.action == CONNECTED => return Ok(Some(p)),
                Some(p) if matches!(p.action, ERROR | DISCONNECT_ED | CLOSED) => {
                    live.note_refusal(p.error.as_ref());
                    return Err(Self::failure(
                        p.error.as_ref(),
                        "the service refused the connection",
                        &live.secrets,
                    ));
                }
                _ => {}
            }
            if Instant::now() >= deadline {
                return Err(AdapterError::Transient(
                    "the service did not confirm the connection in time".into(),
                ));
            }
        }
    }

    fn send(
        &self,
        socket: &mut Socket,
        value: &Value,
        secrets: &Secrets,
    ) -> Result<(), AdapterError> {
        socket
            .send(Message::text(value.to_string()))
            .map_err(|e| AdapterError::Transient(secrets.scrub(&e.to_string())))
    }

    /// Close politely: a `CLOSE` frame, then the WebSocket close.
    fn close(&self, socket: &mut Socket, secrets: &Secrets) {
        let _ = self.send(socket, &json!({ "action": CLOSE }), secrets); // best effort: the connection is ending either way
        let _ = socket.close(None); // best effort: a socket that already dropped needs no close
    }

    /// Turn the messages of one MESSAGE frame into hints.
    fn deliver(&self, frame: &Protocol, emit: &mut dyn FnMut(Event)) {
        let channel = frame.channel.clone().unwrap_or_default();
        for (index, message) in frame.messages.iter().enumerate() {
            let id = message
                .id
                .clone()
                .or_else(|| frame.id.as_ref().map(|id| format!("{id}:{index}")));
            let mapped = match &message.data {
                Value::String(text) => map_push(text, id.as_deref(), now_ms()),
                Value::Object(_) => {
                    if message.data.to_string().len() > super::github::MAX_PAYLOAD_BYTES {
                        Mapped::Skipped(Skip::Oversized)
                    } else {
                        map_value(&message.data, id.as_deref(), now_ms())
                    }
                }
                _ => Mapped::Skipped(Skip::Malformed),
            };
            match mapped {
                Mapped::Hint(hint) => {
                    self.stats.hints.fetch_add(1, Ordering::SeqCst);
                    emit(Event::Hint {
                        channel: channel.clone(),
                        hint,
                    });
                }
                Mapped::Skipped(skip) => self.stats.skipped(skip),
            }
        }
    }

    /// Renew the token in place (HS2-3FY66R, RTC8a): a new token from the REST API, sent in an
    /// `AUTH` message on the open connection. A transient failure keeps the current token and
    /// tries again halfway to its expiry, never sooner than a handshake's time; the service
    /// ends the connection if the token lapses first.
    fn renew(
        &self,
        run: &Session<'_>,
        socket: &mut Socket,
        live: &mut Live,
    ) -> Result<(), AdapterError> {
        let endpoint = Self::endpoint(run.context);
        match self.request_token(endpoint, run.key, run.channels, &live.secrets) {
            Ok(token) => {
                live.secrets.add(token.value.expose());
                let auth =
                    json!({ "action": AUTH, "auth": { "accessToken": token.value.expose() } });
                self.send(socket, &auth, &live.secrets)?;
                live.renew_due = token.renew_at;
                live.token = token;
                Ok(())
            }
            Err(AdapterError::Transient(_)) => {
                let now = Instant::now();
                let left = live.expires_estimate().saturating_duration_since(now);
                live.renew_due = now + (left / 2).max(self.timing.handshake);
                Ok(())
            }
            Err(other) => Err(other),
        }
    }
}

/// The fixed inputs of one connection attempt.
struct Session<'a> {
    context: &'a ConnectionContext,
    key: &'a str,
    channels: &'a [String],
    /// What the last connection left to resume from, if it is still usable.
    prior: Option<&'a Resume>,
}

/// What changes during one connection: its resume state, its token and what to scrub.
struct Live {
    state: Resume,
    token: Token,
    secrets: Secrets,
    /// When to renew next: the token's own renewal time, or a retry after a failed renewal.
    renew_due: Instant,
    /// Set when the service refused the token itself, so it is not reused.
    token_refused: bool,
}

impl Live {
    fn note_refusal(&mut self, info: Option<&ErrorInfo>) {
        if info.is_some_and(token_error) {
            self.token_refused = true;
        }
    }

    /// When the current token lapses, estimated from its renewal point: renewal is three
    /// quarters of the way through its life, so expiry lies a third of the time to renewal on.
    fn expires_estimate(&self) -> Instant {
        let issued_to_renew = self.token.issued_to_renew();
        self.token.renew_at + issued_to_renew / 3
    }
}

impl Token {
    /// The span from issue to renewal, recorded when the token was issued.
    fn issued_to_renew(&self) -> Duration {
        self.renew_at.saturating_duration_since(self.issued)
    }
}

impl Resume {
    /// Take what a `CONNECTED` frame says about the connection (RTN21: a later one replaces it).
    fn adopt(&mut self, details: Option<ConnectionDetails>) {
        let details = details.unwrap_or_default();
        if details.connection_key.is_some() {
            self.connection_key = details.connection_key;
        }
        if let Some(ttl) = details.connection_state_ttl.filter(|ms| *ms > 0) {
            self.state_ttl = Duration::from_millis(ttl);
        }
        if let Some(idle) = details.max_idle_interval.filter(|ms| *ms > 0) {
            self.max_idle = Duration::from_millis(idle);
        }
        self.last_activity = Instant::now();
    }
}

impl AblyAdapter {
    /// One connection: connect (resuming when the prior state allows), attach every channel
    /// from its last serial, then read until a stop or a failure, renewing the token on the
    /// way. `live.state` tracks what a later reconnect may resume.
    fn session(
        &self,
        run: &Session<'_>,
        live: &mut Live,
        emit: &mut dyn FnMut(Event),
        stop: &AtomicBool,
    ) -> Result<(), AdapterError> {
        let resume_key = run.prior.and_then(|p| p.connection_key.as_deref());
        let mut socket = self.open(
            run.context,
            live.token.value.expose(),
            resume_key,
            &live.secrets,
        )?;
        let Some(connected) = self.await_connected(&mut socket, live, stop)? else {
            self.close(&mut socket, &live.secrets);
            return Ok(());
        };
        // A fresh connection's key replaces any earlier one; none means it cannot resume.
        live.state.connection_key = None;
        live.state.adopt(connected.connection_details);
        if let Some(key) = live.state.connection_key.clone() {
            live.secrets.add(&key);
        }
        // RTN23a: a healthy connection is never silent longer than `maxIdleInterval` plus a
        // request timeout; the configured threshold caps it.
        let silence = self
            .timing
            .silence
            .min(live.state.max_idle + self.timing.handshake);
        // Continuity is possible only if every channel goes back with a serial to resume from.
        let mut continuous = run.prior.is_some();
        live.state
            .serials
            .retain(|channel, _| run.channels.contains(channel));
        for channel in run.channels {
            let mut attach = json!({ "action": ATTACH, "channel": channel });
            match live.state.serials.get(channel) {
                Some(serial) => attach["channelSerial"] = json!(serial),
                None => continuous = false,
            }
            self.send(&mut socket, &attach, &live.secrets)?;
        }
        let mut pending: Vec<&String> = run.channels.iter().collect();
        let deadline = Instant::now() + self.timing.handshake;
        let mut announced = pending.is_empty();
        if announced {
            emit(Event::Connected { resumed: false });
        }
        loop {
            if stop.load(Ordering::SeqCst) {
                self.close(&mut socket, &live.secrets);
                return Ok(());
            }
            if Instant::now() >= live.renew_due {
                self.renew(run, &mut socket, live)?;
            }
            let Some(frame) = self.read(&mut socket, &live.secrets)? else {
                if !announced && Instant::now() >= deadline {
                    return Err(AdapterError::Transient(
                        "the channels were not attached in time".into(),
                    ));
                }
                if live.state.last_activity.elapsed() > silence {
                    return Err(AdapterError::Transient(format!(
                        "no traffic for {} ms",
                        silence.as_millis()
                    )));
                }
                continue;
            };
            live.state.last_activity = Instant::now();
            live.state.observe(&frame);
            match frame.action {
                ATTACHED => {
                    let resumed = frame.flags & FLAG_RESUMED != 0;
                    let channel = frame.channel.as_deref();
                    let was_pending = pending.iter().any(|c| Some(c.as_str()) == channel);
                    if was_pending {
                        continuous &= resumed;
                        pending.retain(|c| Some(c.as_str()) != channel);
                        if pending.is_empty() && !announced {
                            announced = true;
                            // A gap the service could not bridge asks for a check.
                            emit(Event::Connected {
                                resumed: continuous,
                            });
                        }
                    } else if announced && !resumed {
                        // RTL12: an unsolicited ATTACHED without RESUMED means the service
                        // lost the channel's continuity; messages may be missing.
                        emit(Event::Connected { resumed: false });
                    }
                }
                MESSAGE => self.deliver(&frame, emit),
                // RTN22: the service asks for a fresh token now.
                AUTH => live.renew_due = Instant::now(),
                // RTN24: the answer to an AUTH (or a service update) on the same connection.
                CONNECTED => {
                    live.state.adopt(frame.connection_details);
                    if let Some(key) = live.state.connection_key.clone() {
                        live.secrets.add(&key);
                    }
                }
                HEARTBEAT => {}
                ERROR | DETACHED | DISCONNECT_ED | CLOSED => {
                    let what = match (frame.action, &frame.channel) {
                        (DETACHED, Some(channel)) => format!("channel '{channel}' was detached"),
                        (ERROR, Some(channel)) => format!("channel '{channel}' failed"),
                        _ => "the service ended the connection".to_owned(),
                    };
                    if frame.channel.is_none() {
                        live.note_refusal(frame.error.as_ref());
                    }
                    if matches!(frame.action, ERROR | CLOSED) && frame.channel.is_none() {
                        // A connection-level ERROR or CLOSED ends the connection's state.
                        live.state.connection_key = None;
                    }
                    return Err(Self::failure(frame.error.as_ref(), &what, &live.secrets));
                }
                _ => {}
            }
        }
    }
}

fn set_tick(socket: &mut Socket, tick: Duration) {
    match socket.get_mut() {
        MaybeTlsStream::Plain(stream) => {
            let _ = stream.set_read_timeout(Some(tick));
        }
        MaybeTlsStream::Rustls(stream) => {
            let _ = stream.sock.set_read_timeout(Some(tick));
        }
        _ => {}
    }
}

impl ChangeAdapter for AblyAdapter {
    fn descriptor(&self) -> AdapterDescriptor {
        AdapterDescriptor {
            id: ADAPTER_ID,
            display_name: "Ably Realtime",
            contract: CONTRACT_VERSION,
            settings: vec![SettingSpec {
                key: "endpoint",
                label: "Realtime endpoint",
                required: false,
                help: "wss://host[:port]; default wss://main.realtime.ably.net",
            }],
            credential: true,
            credential_help: "an Ably API key with only the subscribe capability on the bound channels",
        }
    }

    fn run(
        &self,
        context: &ConnectionContext,
        channels: &[String],
        emit: &mut dyn FnMut(Event),
        stop: &AtomicBool,
    ) -> Result<(), AdapterError> {
        let key = Self::key(context)?;
        let mut secrets = Secrets::of_key(key);
        let token = self.token_for(context, key, channels, &secrets)?;
        secrets.add(token.value.expose());
        let print = fingerprint(Self::endpoint(context), key);
        let prior = self
            .resume
            .lock_or_recover()
            .remove(&context.connection)
            .filter(|state| state.usable(&print));
        if let Some(resume_key) = prior.as_ref().and_then(|p| p.connection_key.as_deref()) {
            secrets.add(resume_key);
        }
        let session = Session {
            context,
            key,
            channels,
            prior: prior.as_ref(),
        };
        let mut live = Live {
            state: prior.clone().unwrap_or_else(|| Resume::fresh(print)),
            renew_due: token.renew_at,
            token,
            secrets,
            token_refused: false,
        };
        let result = self.session(&session, &mut live, emit, stop);
        // Only a connection that dropped may resume. A stop closes it on purpose, and a refused
        // credential or configuration starts afresh once it changes.
        if matches!(result, Err(AdapterError::Transient(_))) && live.state.connection_key.is_some()
        {
            self.resume
                .lock_or_recover()
                .insert(context.connection.clone(), live.state);
        }
        // A token the service still accepts serves the next connection; a refused one does not.
        if !live.token_refused && !matches!(result, Err(AdapterError::Auth(_))) {
            self.tokens
                .lock_or_recover()
                .insert(context.connection.clone(), live.token);
        }
        result
    }

    fn test(&self, context: &ConnectionContext) -> Result<(), AdapterError> {
        let key = Self::key(context)?;
        let mut secrets = Secrets::of_key(key);
        let token = self.request_token(Self::endpoint(context), key, &[], &secrets)?;
        secrets.add(token.value.expose());
        let mut socket = self.open(context, token.value.expose(), None, &secrets)?;
        let never = AtomicBool::new(false);
        let mut live = Live {
            state: Resume::fresh([0; 32]),
            renew_due: token.renew_at,
            token,
            secrets,
            token_refused: false,
        };
        self.await_connected(&mut socket, &mut live, &never)?;
        self.close(&mut socket, &live.secrets);
        Ok(())
    }
}

/// Windows' `ERROR_IO_PENDING` (HS2-SPTJJF).
const ERROR_IO_PENDING: i32 = 997;

/// Whether a failed read only means the tick's receive timeout expired. Windows reports an
/// expired `SO_RCVTIMEO` as `WSAETIMEDOUT`, but a Windows on Arm runner reported it as
/// `ERROR_IO_PENDING` (os error 997), which std leaves uncategorized (HS2-SPTJJF).
fn read_timed_out(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    ) || (cfg!(windows) && error.raw_os_error() == Some(ERROR_IO_PENDING))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_sptjjf_an_expired_read_timeout_is_a_tick_not_a_failure() {
        for kind in [std::io::ErrorKind::WouldBlock, std::io::ErrorKind::TimedOut] {
            assert!(read_timed_out(&std::io::Error::from(kind)), "{kind:?}");
        }
        assert_eq!(
            read_timed_out(&std::io::Error::from_raw_os_error(ERROR_IO_PENDING)),
            cfg!(windows),
            "ERROR_IO_PENDING is a tick on Windows only"
        );
        for kind in [
            std::io::ErrorKind::ConnectionReset,
            std::io::ErrorKind::BrokenPipe,
            std::io::ErrorKind::PermissionDenied,
        ] {
            assert!(!read_timed_out(&std::io::Error::from(kind)), "{kind:?}");
        }
    }
}
