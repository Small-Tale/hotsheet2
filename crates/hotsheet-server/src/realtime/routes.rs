//! `GET /rt/{channel}/ws` and `GET /rt/{channel}/poll` (HS2-78H260): one WebSocket, and one
//! genuine long poll with the same semantics for clients whose WebSocket cannot connect.
//!
//! Both authenticate the same way: the machine secret (query `secret` or the
//! `X-Hotsheet-Secret` header) from an allowed local peer, a device certificate, or a remote
//! browser session, which is rechecked while a socket stays open.

use super::checkout_scope::{self, CheckoutScope};
use super::{
    ChannelHub, ChannelName, ClientMessage, Cursor, Delta, REALTIME_PROTOCOL, ServerMessage,
    Topics, checkout_workers, host_notifications, host_permissions, orchestration_run_events,
    orchestration_target_lines, orchestration_timeline, systems_capacity,
};
use crate::{AppState, host_health, presence};
use axum::Extension;
use axum::Json;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade, close_code};
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use hotsheet_model::Ulid;
use serde::Serialize;
use std::collections::HashMap;
use std::time::Duration;

/// How long a new socket may take to send `hello`.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// The default and largest long-poll wait.
const POLL_DEFAULT_MS: u64 = 25_000;
const POLL_MAX_MS: u64 = 55_000;

/// Whether the caller is this machine (`true`) or a remote browser session (`false`).
fn authenticate(
    state: &AppState,
    peer: Option<std::net::SocketAddr>,
    certificate: bool,
    params: &[(String, String)],
    headers: &HeaderMap,
    socket: bool,
) -> Result<bool, Box<Response>> {
    let query_secret = params
        .iter()
        .find(|(key, _)| key == "secret")
        .map(|(_, value)| value.as_str());
    let header_secret = headers
        .get("x-hotsheet-secret")
        .and_then(|value| value.to_str().ok());
    let expected = Some(state.secret.expose());
    let local = certificate
        || ((query_secret == expected || header_secret == expected)
            && state.local_bearer_allowed(peer));
    if !local && crate::routes::remote_auth::session(state, headers, false, socket).is_err() {
        return Err(Box::new(
            (StatusCode::UNAUTHORIZED, "invalid remote session").into_response(),
        ));
    }
    Ok(local)
}

fn channel(name: &str) -> Result<ChannelName, Box<Response>> {
    ChannelName::parse(name).ok_or_else(|| {
        Box::new((StatusCode::NOT_FOUND, "unknown real-time channel").into_response())
    })
}

/// HS2-BR4TFX: the verified checkout scope a request names, or the response that refuses it.
async fn requested_checkout_scope(
    state: &AppState,
    channel: ChannelName,
    params: &[(String, String)],
) -> Result<Option<CheckoutScope>, Box<Response>> {
    checkout_scope::scope(state, channel, params)
        .await
        .map_err(|refusal| {
            let (status, code, error) = match refusal {
                checkout_scope::Refusal::Invalid(error) => {
                    (StatusCode::BAD_REQUEST, "invalid_checkout_scope", error)
                }
                checkout_scope::Refusal::Unknown => (
                    StatusCode::NOT_FOUND,
                    "unknown_checkout_scope",
                    "the checkout scope names no registered checkout",
                ),
            };
            Box::new(
                (
                    status,
                    Json(serde_json::json!({ "error": error, "code": code })),
                )
                    .into_response(),
            )
        })
}

/// Why a scoped delivery cannot go ahead.
enum ScopeEnd {
    /// The checkout is no longer registered under its id.
    Stale,
}

/// HS2-BR4TFX: withhold the store events a checkout-scoped connection may not receive. Membership
/// is reread before any store event is delivered or replayed, so a relink applies at once. A
/// remote caller also loses the gated kinds (see [`remote_kind_visible`]).
async fn scope_checkout_delta(
    state: &AppState,
    scope: Option<&CheckoutScope>,
    remote: Option<&HeaderMap>,
    websocket: bool,
    mut delta: Delta,
) -> Result<Delta, ScopeEnd> {
    let Some(scope) = scope else {
        return Ok(delta);
    };
    if !checkout_scope::has_store_events(&delta) {
        return Ok(delta);
    }
    let stores = checkout_scope::membership(state, &scope.checkout)
        .await
        .ok_or(ScopeEnd::Stale)?;
    checkout_scope::retain(&mut delta, &stores, |event| {
        remote.is_none_or(|headers| {
            crate::routes::remote_auth::kind_visible(
                state,
                headers,
                false,
                websocket,
                checkout_scope::kind(event),
            )
        })
    });
    Ok(delta)
}

/// HS2-C47C43: whether a remote caller may receive a mirrored change carrying `data`, by its kind
/// (pairing requests only for a device manager, code-plugin status only for a local device). A local caller, and data that names no kind, pass.
fn remote_kind_visible(
    state: &AppState,
    remote: Option<&HeaderMap>,
    websocket: bool,
    data: &serde_json::Value,
) -> bool {
    let Some(headers) = remote else {
        return true;
    };
    let kind = data
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    crate::routes::remote_auth::kind_visible(state, headers, false, websocket, kind)
}

/// HS2-C47C43: withhold from a remote caller the gated kinds, on every
/// connection, scoped or not, for must-deliver events and latest values alike. The cursor still
/// passes a withheld event. Returns the topics and versions of the latest values it withheld, which
/// a socket records as seen so they are not offered again.
fn withhold_remote_kinds(
    state: &AppState,
    remote: Option<&HeaderMap>,
    websocket: bool,
    delta: &mut Delta,
) -> Vec<(String, u64)> {
    if remote.is_none() {
        return Vec::new();
    }
    delta
        .events
        .retain(|event| remote_kind_visible(state, remote, websocket, &event.data));
    let mut withheld = Vec::new();
    delta.latest.retain(|latest| {
        let visible = remote_kind_visible(state, remote, websocket, &latest.data);
        if !visible {
            withheld.push((latest.topic.clone(), latest.version));
        }
        visible
    });
    withheld
}

pub(crate) async fn channel_socket(
    State(state): State<AppState>,
    Path(name): Path<String>,
    peer: Option<Extension<ConnectInfo<std::net::SocketAddr>>>,
    access: Option<Extension<crate::tls::CertificateAccess>>,
    Query(params): Query<Vec<(String, String)>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let channel = match channel(&name) {
        Ok(channel) => channel,
        Err(response) => return *response,
    };
    let local = match authenticate(
        &state,
        peer.map(|info| info.0.0),
        access
            .as_ref()
            .is_some_and(|Extension(access)| access.certified()),
        &params,
        &headers,
        true,
    ) {
        Ok(local) => local,
        Err(response) => return *response,
    };
    let access = access.map(|Extension(access)| access);
    // HS2-BR4TFX: an invalid, ambiguous or unknown checkout scope is refused before the upgrade.
    let checkout_scope = match requested_checkout_scope(&state, channel, &params).await {
        Ok(scope) => scope,
        Err(response) => return *response,
    };
    let capacity_scope = systems_capacity::scope(&state, channel, &params).await;
    // HS2-PYP3P1, HS2-MA5VQA: target lines and the timeline are machine-local, so only this
    // machine's secret follows them.
    let machine = local
        && !access
            .as_ref()
            .is_some_and(crate::tls::CertificateAccess::certified);
    let target_lines_scope = tickets_checkout_scope(&state, channel, &params, machine).await;
    // HS2-RK9DY5: the worker view is ordinary authenticated project data, so any caller that
    // names one registered checkout follows it; delivery rechecks the caller.
    let workers_scope = checkout_workers::scope(&state, channel, &params).await;
    ws.on_upgrade(move |socket| async move {
        let remote = (!local).then_some(headers);
        // HS2-KY2BV7: a device certificate's socket ends once it is revoked or denied.
        crate::tls::until_certificate_ends(access.clone(), false, async {
            Connection::new(
                socket,
                &state,
                channel,
                remote,
                Scopes {
                    capacity: capacity_scope,
                    target_lines: target_lines_scope,
                    workers: workers_scope,
                    checkout: checkout_scope,
                },
                access.as_ref(),
            )
            .run()
            .await;
        })
        .await;
    })
}

/// One channel WebSocket after its upgrade.
struct Connection<'a> {
    socket: WebSocket,
    state: &'a AppState,
    hub: &'a ChannelHub,
    /// A remote session's headers, rechecked while the socket is open.
    remote: Option<HeaderMap>,
    certificate: Option<&'a crate::tls::CertificateAccess>,
    cursor: Cursor,
    topics: Topics,
    hub_topics: Topics,
    capacity_scope: Option<String>,
    target_lines_scope: Option<orchestration_target_lines::Scope>,
    workers_scope: Option<checkout_workers::Scope>,
    /// HS2-BR4TFX: the explicit checkout scope and, once `hello` is accepted, its presence lease.
    checkout_scope: Option<CheckoutScope>,
    presence: Option<presence::PresenceGuard>,
    seen: HashMap<String, u64>,
}

/// The private checkout-bound scopes a connection's route verified.
struct Scopes {
    capacity: Option<String>,
    target_lines: Option<orchestration_target_lines::Scope>,
    workers: Option<checkout_workers::Scope>,
    checkout: Option<CheckoutScope>,
}

impl Drop for Connection<'_> {
    fn drop(&mut self) {
        // A closed socket wants nothing any more.
        self.hub.demand().release(self.hub_topics.iter());
    }
}

/// Why a connection ends.
enum End {
    /// The peer went away or a send failed; nothing more to say.
    Gone,
    /// Close with this reason.
    Close(String),
    /// A malformed or refused client message: send `error`, then close.
    Refuse(String),
}

impl<'a> Connection<'a> {
    fn new(
        socket: WebSocket,
        state: &'a AppState,
        channel: ChannelName,
        remote: Option<HeaderMap>,
        scopes: Scopes,
        certificate: Option<&'a crate::tls::CertificateAccess>,
    ) -> Self {
        let hub = state.realtime.hub(channel);
        Self {
            socket,
            state,
            hub,
            remote,
            certificate: certificate.filter(|access| access.certified()),
            cursor: hub.cursor(),
            topics: Topics::default(),
            hub_topics: Topics::default(),
            capacity_scope: scopes.capacity,
            target_lines_scope: scopes.target_lines,
            workers_scope: scopes.workers,
            checkout_scope: scopes.checkout,
            presence: None,
            seen: HashMap::new(),
        }
    }

    /// Follow `topics` from now on; producers see the change in the hub's demand.
    fn set_topics(&mut self, topics: Topics) {
        self.hub.demand().release(self.hub_topics.iter());
        self.hub_topics = checkout_hub_topics(
            scoped_topics(&topics, self.capacity_scope.as_deref()),
            &topics,
            self.target_lines_scope.as_ref(),
            self.workers_scope.as_ref(),
        );
        self.hub.demand().hold(self.hub_topics.iter());
        self.topics = topics;
    }

    async fn run(mut self) {
        let end = match self.serve().await {
            Ok(()) | Err(End::Gone) => return,
            Err(End::Close(reason)) => reason,
            Err(End::Refuse(message)) => {
                let _ = self // the peer may already be gone; the close follows either way
                    .send(&ServerMessage::Error {
                        message: message.clone(),
                    })
                    .await;
                message
            }
        };
        let _ = self // a closing socket whose peer left has nothing left to tell
            .socket
            .send(Message::Close(Some(CloseFrame {
                code: close_code::POLICY,
                reason: end.into(),
            })))
            .await;
    }

    async fn serve(&mut self) -> Result<(), End> {
        let hello = tokio::select! {
            message = tokio::time::timeout(HELLO_TIMEOUT, self.socket.recv()) => message,
            () = self.state.stopping() => return Ok(()),
        };
        let Ok(Some(Ok(Message::Text(text)))) = hello else {
            return Err(refuse("expected hello".into()));
        };
        let ClientMessage::Hello {
            protocol,
            resume,
            topics,
            seen,
        } = serde_json::from_str(&text).map_err(|error| refuse(error.to_string()))?
        else {
            return Err(refuse("expected hello".into()));
        };
        if protocol != REALTIME_PROTOCOL {
            self.send(&ServerMessage::Incompatible {
                protocol: REALTIME_PROTOCOL,
            })
            .await?;
            return Err(End::Close("incompatible protocol".into()));
        }
        // The checkout-bound grants must still be current after waiting for hello.
        if self.capacity_scope.is_some() || self.workers_scope.is_some() {
            self.recheck_remote()?;
        }
        // HS2-BR4TFX: an accepted scoped hello holds the checkout's presence lease, under its
        // checkout and client key, until the socket closes. Opening (or reopening) the socket is
        // the one point that asks a stale watcher to verify its stream.
        if let Some(scope) = &self.checkout_scope {
            self.recheck_scoped_access()?;
            self.presence = Some(crate::routes::store_scoped::begin_presence(
                self.state,
                Some(&scope.checkout),
                Some(&scope.client),
                presence::Channel::Socket,
            ));
        }
        self.set_topics(Topics::new(topics).map_err(refuse)?);
        self.seen = checkout_hub_seen(
            scoped_seen(seen, self.capacity_scope.as_deref()),
            self.target_lines_scope.as_ref(),
            self.workers_scope.as_ref(),
        );
        // Subscribe before reading, so a publish in between wakes the loop below.
        let mut wake = self.hub.subscribe_wake();
        wake.mark_unchanged();
        let mut scoped_latest_wake = self.hub.subscribe_scoped_latest_wake();
        scoped_latest_wake.mark_unchanged();
        // HS2-X5ARXN: a checkout-scoped welcome names the change-ring position it was served at,
        // read together with the channel's sequence, so a ticket read stamped below it can be
        // reconciled from this channel.
        let (change_ring, delta) = if self.checkout_scope.is_some() {
            let (ring, delta) = self
                .state
                .at_change_ring(|| self.hub.delta(resume, &self.hub_topics, &self.seen));
            (Some(ring), delta)
        } else {
            (None, self.hub.delta(resume, &self.hub_topics, &self.seen))
        };
        let delta = self.filter_delta(delta).await?;
        let scoped_checkout = self
            .checkout_scope
            .as_ref()
            .map(|scope| scope.checkout.clone());
        self.send(&ServerMessage::Welcome {
            protocol: REALTIME_PROTOCOL,
            epoch: self.hub.epoch(),
            seq: delta.seq,
            heartbeat_ms: u64::try_from(self.state.realtime.heartbeat().as_millis())
                .unwrap_or(u64::MAX),
            available_topics: available_topics(
                self.capacity_scope.as_deref(),
                self.target_lines_scope.as_ref(),
                self.workers_scope.as_ref(),
            ),
            checkout_scope: scoped_checkout.as_deref(),
            change_ring: change_ring.as_ref(),
        })
        .await?;
        self.deliver(delta).await?;
        let every = self.state.realtime.heartbeat();
        let mut heartbeat = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        let mut recheck = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                changed = wake.changed() => {
                    if changed.is_err() {
                        return Ok(());
                    }
                    let delta = self.visible_delta(Some(self.cursor)).await?;
                    if !delta.is_empty() {
                        heartbeat.reset();
                    }
                    self.deliver(delta).await?;
                }
                changed = scoped_latest_wake.changed(), if wants_scoped_latest(&self.topics, self.capacity_scope.as_deref())
                    || wants_checkout_tickets(&self.topics, self.target_lines_scope.as_ref(), self.workers_scope.as_ref()) => {
                    if changed.is_err() {
                        return Ok(());
                    }
                    let delta = self.visible_delta(Some(self.cursor)).await?;
                    if !delta.is_empty() {
                        heartbeat.reset();
                        self.deliver(delta).await?;
                    }
                }
                message = self.socket.recv() => {
                    let Some(Ok(message)) = message else { return Err(End::Gone) };
                    match message {
                        Message::Text(text) => self.handle(&text).await?,
                        Message::Close(_) => return Err(End::Gone),
                        // Axum answers pings itself; binary frames carry nothing here.
                        _ => {}
                    }
                }
                _ = heartbeat.tick() => {
                    self.send(&ServerMessage::Heartbeat { seq: self.cursor.after }).await?;
                }
                _ = recheck.tick(), if self.remote.is_some() => {
                    self.recheck_remote()?;
                }
                () = self.state.stopping() => return Err(End::Close("server stopping".into())),
            }
        }
    }

    /// A subscription change after the handshake.
    async fn handle(&mut self, text: &str) -> Result<(), End> {
        match serde_json::from_str(text).map_err(|error| refuse(error.to_string()))? {
            ClientMessage::Hello { .. } => Err(refuse("hello was already sent".into())),
            ClientMessage::Subscribe { topics } => {
                // A (re)subscribed topic gets its current latest value again. HS2-JS45WK: `seen`
                // holds concrete topics, so a `prefix*` pattern clears every topic it covers.
                self.seen.retain(|seen, _| {
                    let wire = public_latest_topic(seen);
                    let wire = wire.as_deref().unwrap_or(seen);
                    !topics.iter().any(|pattern| {
                        if wire == seen {
                            super::demand::pattern_matches(pattern, seen)
                        } else {
                            pattern == wire
                        }
                    })
                });
                let mut wanted = self.topics.clone();
                wanted.add(topics).map_err(refuse)?;
                self.set_topics(wanted);
                let delta = self.visible_delta(Some(self.cursor)).await?;
                self.deliver(delta).await
            }
            ClientMessage::Unsubscribe { topics } => {
                let mut wanted = self.topics.clone();
                wanted.remove(topics);
                // A topic no remaining subscription covers is forgotten, as the client forgets it,
                // so a later subscribe sends its current value again (HS2-JS45WK).
                self.set_topics(wanted);
                self.seen.retain(|seen, _| self.hub_topics.matches(seen));
                Ok(())
            }
        }
    }

    fn recheck_remote(&self) -> Result<(), End> {
        if let Some(headers) = &self.remote
            && crate::routes::remote_auth::session(self.state, headers, false, true).is_err()
        {
            return Err(End::Close("remote session revoked".into()));
        }
        Ok(())
    }

    /// HS2-BR4TFX: the remote session or device certificate may still read.
    fn recheck_scoped_access(&self) -> Result<(), End> {
        self.recheck_remote()?;
        if self
            .certificate
            .is_some_and(|certificate| !certificate.allows(false))
        {
            return Err(End::Close("client certificate is not authorized".into()));
        }
        Ok(())
    }

    async fn visible_delta(&mut self, cursor: Option<Cursor>) -> Result<Delta, End> {
        let delta = self.hub.delta(cursor, &self.hub_topics, &self.seen);
        self.filter_delta(delta).await
    }

    /// Narrow a hub delta to what this connection may receive.
    async fn filter_delta(&mut self, delta: Delta) -> Result<Delta, End> {
        let delta = scope_ordered_events(self.state, self.capacity_scope.as_deref(), delta).await;
        // HS2-BR4TFX: recheck the caller and the checkout's membership before any store event
        // is delivered or replayed.
        if self.checkout_scope.is_some() && checkout_scope::has_store_events(&delta) {
            self.recheck_scoped_access()?;
        }
        let mut delta = scope_checkout_delta(
            self.state,
            self.checkout_scope.as_ref(),
            self.remote.as_ref(),
            true,
            delta,
        )
        .await
        .map_err(|ScopeEnd::Stale| End::Close("checkout scope is stale".into()))?;
        // HS2-C47C43: a withheld latest value counts as seen, so it is not offered again.
        for (topic, version) in
            withhold_remote_kinds(self.state, self.remote.as_ref(), true, &mut delta)
        {
            self.seen.insert(topic, version);
        }
        Ok(delta)
    }

    async fn deliver(&mut self, mut delta: Delta) -> Result<(), End> {
        orchestration_run_events::name_events_for_client(&mut delta.events);
        if delta.reset {
            self.send(&ServerMessage::Reset {
                epoch: self.hub.epoch(),
                seq: delta.seq,
            })
            .await?;
        }
        for event in &delta.events {
            let permission = matches!(
                event.topic.as_str(),
                host_permissions::TOPIC | host_permissions::MACHINE_TOPIC
            );
            if permission || event.topic == host_notifications::TOPIC {
                self.recheck_remote()?;
            }
            if permission
                && self
                    .certificate
                    .is_some_and(|certificate| !certificate.allows(false))
            {
                return Err(End::Close("client certificate is not authorized".into()));
            }
            self.send(&ServerMessage::Event(event)).await?;
        }
        for mut latest in delta.latest {
            let topic = latest.topic.clone();
            if topic == host_health::PRIVATE_SNAPSHOT_TOPIC
                && !current_checkout(self.state, checkout_id(self.capacity_scope.as_deref())).await
            {
                continue;
            }
            if public_latest_topic(&topic).is_some() {
                self.recheck_remote()?;
            }
            // HS2-RK9DY5: a worker view reaches only a certificate that may still read.
            if (topic == host_health::PRIVATE_SNAPSHOT_TOPIC
                || checkout_workers::is_private(&topic))
                && self
                    .certificate
                    .is_some_and(|certificate| !certificate.allows(false))
            {
                return Err(End::Close("client certificate is not authorized".into()));
            }
            name_for_client(&mut latest);
            self.send(&ServerMessage::Latest(&latest)).await?;
            self.seen.insert(topic, latest.version);
        }
        self.cursor = Cursor {
            epoch: self.hub.epoch(),
            after: delta.seq,
        };
        Ok(())
    }

    async fn send(&mut self, message: &ServerMessage<'_>) -> Result<(), End> {
        let text = serde_json::to_string(message).map_err(|_| End::Gone)?;
        self.socket
            .send(Message::Text(text.into()))
            .await
            .map_err(|_| End::Gone)
    }
}

fn refuse(message: String) -> End {
    End::Refuse(message)
}

fn wants_capacity(topics: &Topics, scope: Option<&str>) -> bool {
    scope.is_some() && topics.iter().any(|topic| topic == systems_capacity::TOPIC)
}

fn wants_host_health(topics: &Topics, scope: Option<&str>) -> bool {
    scope.is_some()
        && topics
            .iter()
            .any(|topic| topic == host_health::SNAPSHOT_TOPIC)
}

fn wants_scoped_latest(topics: &Topics, scope: Option<&str>) -> bool {
    wants_capacity(topics, scope) || wants_host_health(topics, scope)
}

fn checkout_id(scope: Option<&str>) -> Option<&str> {
    scope.and_then(|topic| topic.strip_prefix(systems_capacity::PRIVATE_PREFIX))
}

const CHECKOUT_HOST_TOPICS: &[&str] = &[
    systems_capacity::TOPIC,
    host_notifications::TOPIC,
    host_permissions::TOPIC,
    host_health::SNAPSHOT_TOPIC,
    host_permissions::MACHINE_TOPIC,
];

/// What a verified checkout's `tickets` connection may follow (HS2-PYP3P1, HS2-MA5VQA,
/// HS2-MV2YGD).
const CHECKOUT_TICKETS_TOPICS: &[&str] = &[
    orchestration_target_lines::TOPIC,
    orchestration_target_lines::REMOTE_TOPIC,
    orchestration_timeline::TOPIC,
    orchestration_run_events::TOPIC,
    checkout_workers::TOPIC,
];

/// What any authenticated caller naming one registered checkout may follow on `tickets`
/// (HS2-RK9DY5): a remote session or device certificate gets only the worker views.
const AUTHENTICATED_TICKETS_TOPICS: &[&str] = &[checkout_workers::TOPIC];

fn available_topics(
    scope: Option<&str>,
    target_lines: Option<&orchestration_target_lines::Scope>,
    workers: Option<&checkout_workers::Scope>,
) -> Option<&'static [&'static str]> {
    scope
        .map(|_| CHECKOUT_HOST_TOPICS)
        .or_else(|| target_lines.map(|_| CHECKOUT_TICKETS_TOPICS))
        .or_else(|| workers.map(|_| AUTHENTICATED_TICKETS_TOPICS))
}

/// HS2-PYP3P1's verified checkout scope on the `tickets` channel, which the target lines, the
/// orchestration timeline (HS2-MA5VQA) and the run events (HS2-MV2YGD) share. A verified scope
/// starts their demand-driven producers; each reads only while a follower wants one of its
/// private topics.
async fn tickets_checkout_scope(
    state: &AppState,
    channel: ChannelName,
    params: &[(String, String)],
    machine: bool,
) -> Option<orchestration_target_lines::Scope> {
    let scope = orchestration_target_lines::scope(state, channel, params, machine).await?;
    orchestration_timeline::ensure_producer(state);
    orchestration_run_events::ensure_producer(state);
    Some(scope)
}

/// Whether the wire `topics` follow any of the verified checkout's private `tickets` topics, or
/// (HS2-RK9DY5) any worker view of the authenticated checkout scope.
fn wants_checkout_tickets(
    topics: &Topics,
    scope: Option<&orchestration_target_lines::Scope>,
    workers: Option<&checkout_workers::Scope>,
) -> bool {
    orchestration_target_lines::wanted(topics, scope)
        || orchestration_timeline::wanted(topics, scope)
        || orchestration_run_events::wanted(topics, scope)
        || checkout_workers::wanted(topics, workers)
}

/// The hub topics for wire `topics` under the verified checkout `scope`: each followed target-lines,
/// timeline or run-events topic, and each worker view under `workers`, becomes its private one.
fn checkout_hub_topics(
    authorized: Topics,
    wire: &Topics,
    scope: Option<&orchestration_target_lines::Scope>,
    workers: Option<&checkout_workers::Scope>,
) -> Topics {
    let topics = orchestration_target_lines::hub_topics(authorized, wire, scope);
    let topics = orchestration_timeline::hub_topics(topics, wire, scope);
    let topics = orchestration_run_events::hub_topics(topics, wire, scope);
    checkout_workers::hub_topics(topics, wire, workers)
}

/// The `seen` versions keyed by the verified checkout's private topics; forged private keys drop.
fn checkout_hub_seen(
    seen: HashMap<String, u64>,
    scope: Option<&orchestration_target_lines::Scope>,
    workers: Option<&checkout_workers::Scope>,
) -> HashMap<String, u64> {
    let seen = orchestration_target_lines::hub_seen(seen, scope);
    let seen = orchestration_timeline::hub_seen(seen, scope);
    let seen = orchestration_run_events::hub_seen(seen, scope);
    checkout_workers::hub_seen(seen, workers)
}

async fn scope_ordered_events(state: &AppState, scope: Option<&str>, delta: Delta) -> Delta {
    let checkout = checkout_id(scope);
    let delta = host_notifications::scope_delta(state, checkout, delta).await;
    host_permissions::scope_delta(state, checkout, delta).await
}

async fn scope_poll_delta(state: &AppState, scope: Option<&str>, delta: Delta) -> Delta {
    let mut delta = scope_ordered_events(state, scope, delta).await;
    if delta
        .latest
        .iter()
        .any(|latest| latest.topic == host_health::PRIVATE_SNAPSHOT_TOPIC)
        && !current_checkout(state, checkout_id(scope)).await
    {
        delta
            .latest
            .retain(|latest| latest.topic != host_health::PRIVATE_SNAPSHOT_TOPIC);
    }
    delta
}

async fn current_checkout(state: &AppState, checkout: Option<&str>) -> bool {
    let Some(checkout) = checkout.map(str::to_owned) else {
        return false;
    };
    let registry = state.checkout_registry.clone();
    tokio::task::spawn_blocking(move || {
        registry
            .describe(&checkout)
            .is_ok_and(|registered| registered.id == checkout)
    })
    .await
    .unwrap_or(false)
}

fn scoped_topics(topics: &Topics, scope: Option<&str>) -> Topics {
    let mut authorized = topics.clone();
    if let Some(scope) = scope {
        if wants_capacity(topics, Some(scope)) {
            authorized = authorized.with_private_topic(systems_capacity::TOPIC, scope);
        }
        if wants_host_health(topics, Some(scope)) {
            authorized = authorized.with_private_topic(
                host_health::SNAPSHOT_TOPIC,
                host_health::PRIVATE_SNAPSHOT_TOPIC,
            );
        }
        if topics
            .iter()
            .any(|topic| topic == host_notifications::TOPIC)
        {
            authorized = authorized
                .with_private_topic(host_notifications::TOPIC, host_notifications::PRIVATE_TOPIC);
        }
        if let Some(checkout) = checkout_id(Some(scope))
            && topics.iter().any(|topic| topic == host_permissions::TOPIC)
        {
            authorized = authorized
                .with_private_topic(host_permissions::TOPIC, &host_permissions::topic(checkout));
        }
        // HS2-5Z8HY5: the machine-wide permission nudges need the same verified checkout.
        if checkout_id(Some(scope)).is_some()
            && topics
                .iter()
                .any(|topic| topic == host_permissions::MACHINE_TOPIC)
        {
            authorized = authorized.with_private_topic(
                host_permissions::MACHINE_TOPIC,
                host_permissions::MACHINE_PRIVATE_TOPIC,
            );
        }
    }
    authorized
}

fn scoped_seen(mut seen: HashMap<String, u64>, scope: Option<&str>) -> HashMap<String, u64> {
    seen.retain(|topic, _| {
        !topic.starts_with(systems_capacity::PRIVATE_PREFIX)
            && topic != host_health::PRIVATE_SNAPSHOT_TOPIC
    });
    if let Some(scope) = scope
        && let Some(version) = seen.remove(systems_capacity::TOPIC)
    {
        seen.insert(scope.to_owned(), version);
    }
    if scope.is_some()
        && let Some(version) = seen.remove(host_health::SNAPSHOT_TOPIC)
    {
        seen.insert(host_health::PRIVATE_SNAPSHOT_TOPIC.to_owned(), version);
    }
    seen
}

fn public_latest_topic(private_topic: &str) -> Option<String> {
    if private_topic.starts_with(systems_capacity::PRIVATE_PREFIX) {
        Some(systems_capacity::TOPIC.to_owned())
    } else if orchestration_timeline::is_private(private_topic) {
        Some(orchestration_timeline::TOPIC.to_owned())
    } else if orchestration_run_events::is_private(private_topic) {
        Some(orchestration_run_events::TOPIC.to_owned())
    } else if private_topic == host_health::PRIVATE_SNAPSHOT_TOPIC {
        Some(host_health::SNAPSHOT_TOPIC.to_owned())
    } else if checkout_workers::is_private(private_topic) {
        checkout_workers::public_topic(private_topic)
    } else {
        orchestration_target_lines::public_topic(private_topic)
    }
}

fn name_for_client(latest: &mut super::LatestEvent) {
    if let Some(topic) = public_latest_topic(&latest.topic) {
        latest.topic = topic;
    }
}

/// One long-poll reply: what the client had not seen, and where to resume.
#[derive(Debug, Serialize)]
struct PollReply {
    protocol: u32,
    epoch: Ulid,
    seq: u64,
    reset: bool,
    events: Vec<super::MustEvent>,
    latest: Vec<super::LatestEvent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    available_topics: Option<&'static [&'static str]>,
    /// The checkout a `scope=checkout` poll serves (HS2-BR4TFX).
    #[serde(skip_serializing_if = "Option::is_none")]
    checkout_scope: Option<String>,
    /// The change-ring position a scoped reply was served at (HS2-X5ARXN).
    #[serde(skip_serializing_if = "Option::is_none")]
    change_ring: Option<crate::events::ChangeRingPosition>,
}

impl PollReply {
    fn new(
        hub: &ChannelHub,
        mut delta: Delta,
        scope: Option<&str>,
        target_lines: Option<&orchestration_target_lines::Scope>,
        workers: Option<&checkout_workers::Scope>,
    ) -> Self {
        delta.latest.iter_mut().for_each(name_for_client);
        orchestration_run_events::name_events_for_client(&mut delta.events);
        Self {
            protocol: REALTIME_PROTOCOL,
            epoch: hub.epoch(),
            seq: delta.seq,
            reset: delta.reset,
            events: delta.events,
            latest: delta.latest,
            available_topics: available_topics(scope, target_lines, workers),
            checkout_scope: None,
            change_ring: None,
        }
    }
}

/// The long poll's request, from repeated query keys: `protocol`, `epoch` and `after` (the
/// cursor; both or neither), `topic` (repeated), `seen` as `<version>:<topic>` (repeated), and
/// `wait_ms`.
struct PollRequest {
    protocol: Option<u32>,
    cursor: Option<Cursor>,
    topics: Topics,
    seen: HashMap<String, u64>,
    wait: Duration,
    /// HS2-X5ARXN: `ring_epoch` and `ring_after` (both or neither, without a channel cursor) ask a
    /// checkout-scoped tickets poll for the mirrored events after a change-ring position.
    ring_replay: Option<RingReplay>,
}

/// A change-ring span a client asks the scoped tickets channel to replay (HS2-X5ARXN).
struct RingReplay {
    epoch: String,
    after: u64,
}

impl PollRequest {
    fn parse(params: &[(String, String)]) -> Result<Self, String> {
        let value = |key: &str| {
            params
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.as_str())
        };
        let number = |key: &str| {
            value(key)
                .map(|raw| raw.parse::<u64>().map_err(|_| format!("invalid {key}")))
                .transpose()
        };
        let protocol = number("protocol")?
            .map(|protocol| u32::try_from(protocol).map_err(|_| "invalid protocol".to_owned()))
            .transpose()?;
        let cursor = match (value("epoch"), number("after")?) {
            (Some(epoch), Some(after)) => Some(Cursor {
                epoch: epoch.parse().map_err(|_| "invalid epoch".to_owned())?,
                after,
            }),
            (None, None) => None,
            _ => return Err("epoch and after go together".into()),
        };
        let topics = Topics::new(
            params
                .iter()
                .filter(|(key, _)| key == "topic")
                .map(|(_, topic)| topic.clone()),
        )?;
        let mut seen = HashMap::new();
        for (_, raw) in params.iter().filter(|(key, _)| key == "seen") {
            let (version, topic) = raw
                .split_once(':')
                .and_then(|(version, topic)| Some((version.parse::<u64>().ok()?, topic)))
                .ok_or_else(|| format!("invalid seen '{raw}'"))?;
            seen.insert(topic.to_owned(), version);
        }
        let wait = Duration::from_millis(
            number("wait_ms")?
                .unwrap_or(POLL_DEFAULT_MS)
                .min(POLL_MAX_MS),
        );
        let ring_replay = match (value("ring_epoch"), number("ring_after")?) {
            (Some(epoch), Some(after)) => Some(RingReplay {
                epoch: epoch.to_owned(),
                after,
            }),
            (None, None) => None,
            _ => return Err("ring_epoch and ring_after go together".into()),
        };
        if ring_replay.is_some() && cursor.is_some() {
            return Err("a ring replay takes no channel cursor".into());
        }
        Ok(Self {
            protocol,
            cursor,
            topics,
            seen,
            wait,
            ring_replay,
        })
    }
}

#[derive(Debug, Serialize)]
struct ProtocolMismatch {
    error: &'static str,
    code: &'static str,
    protocol: u32,
}

fn poll_denial(
    state: &AppState,
    headers: &HeaderMap,
    local: bool,
    access: Option<&Extension<crate::tls::CertificateAccess>>,
) -> Option<Response> {
    if !local && crate::routes::remote_auth::session(state, headers, false, false).is_err() {
        return Some((StatusCode::UNAUTHORIZED, "remote session revoked").into_response());
    }
    if access.is_some_and(|Extension(access)| !access.allows(false)) {
        return Some(
            (
                StatusCode::FORBIDDEN,
                "client certificate is not authorized",
            )
                .into_response(),
        );
    }
    None
}

/// `GET /rt/{channel}/poll`: returns at once with anything the client has not seen, or with the
/// handshake (no cursor yet); otherwise waits up to `wait_ms` for the next publish. A stopping
/// server ends the wait with an empty reply.
pub(crate) async fn channel_poll(
    State(state): State<AppState>,
    Path(name): Path<String>,
    peer: Option<Extension<ConnectInfo<std::net::SocketAddr>>>,
    certificate: Option<Extension<crate::tls::CertificateAuthenticated>>,
    access: Option<Extension<crate::tls::CertificateAccess>>,
    Query(params): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let channel = match channel(&name) {
        Ok(channel) => channel,
        Err(response) => return *response,
    };
    let local = match authenticate(
        &state,
        peer.map(|info| info.0.0),
        certificate.is_some(),
        &params,
        &headers,
        false,
    ) {
        Ok(local) => local,
        Err(response) => return *response,
    };
    let request = match PollRequest::parse(&params) {
        Ok(request) => request,
        Err(error) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": error })),
            )
                .into_response();
        }
    };
    if request.protocol != Some(REALTIME_PROTOCOL) {
        return (
            StatusCode::CONFLICT,
            Json(ProtocolMismatch {
                error: "the client speaks another real-time protocol version",
                code: "realtime_protocol_mismatch",
                protocol: REALTIME_PROTOCOL,
            }),
        )
            .into_response();
    }
    let hub = state.realtime.hub(channel);
    // HS2-BR4TFX: an invalid, ambiguous or unknown checkout scope is refused.
    let checkout_scope = match requested_checkout_scope(&state, channel, &params).await {
        Ok(scope) => scope,
        Err(response) => return *response,
    };
    // HS2-X5ARXN: only a checkout-scoped connection pairs channel events with the change ring.
    if request.ring_replay.is_some() && checkout_scope.is_none() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "a ring replay needs the checkout scope",
                "code": "ring_replay_needs_checkout_scope",
            })),
        )
            .into_response();
    }
    let capacity_scope = systems_capacity::scope(&state, channel, &params).await;
    let machine = local && certificate.is_none();
    let target_lines_scope = tickets_checkout_scope(&state, channel, &params, machine).await;
    let workers_scope = checkout_workers::scope(&state, channel, &params).await;
    let workers = workers_scope.as_ref();
    if (capacity_scope.is_some() || workers.is_some() || checkout_scope.is_some())
        && let Some(denial) = poll_denial(&state, &headers, local, access.as_ref())
    {
        return denial;
    }
    // HS2-BR4TFX: a validated scoped poll holds the checkout's presence lease for its wait, under
    // the same key as a scoped socket; the reconnect gap then covers the pause until the next poll. A
    // poll never asks a watcher to verify its stream.
    let _presence = checkout_scope.as_ref().map(|scope| {
        crate::routes::store_scoped::begin_presence(
            &state,
            Some(&scope.checkout),
            Some(&scope.client),
            presence::Channel::Poll,
        )
    });
    let remote = (!local).then_some(&headers);
    let stale = || {
        (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "error": "the checkout scope names no registered checkout",
                "code": "unknown_checkout_scope",
            })),
        )
            .into_response()
    };
    let scope = capacity_scope.as_deref();
    let wants_capacity = wants_capacity(&request.topics, scope);
    let target_lines = target_lines_scope.as_ref();
    let wants_scoped_latest = wants_scoped_latest(&request.topics, scope)
        || wants_checkout_tickets(&request.topics, target_lines, workers);
    let topics = checkout_hub_topics(
        scoped_topics(&request.topics, scope),
        &request.topics,
        target_lines,
        workers,
    );
    let seen = checkout_hub_seen(scoped_seen(request.seen, scope), target_lines, workers);
    // A long poll has no connection between requests: its topics stay wanted for its wait.
    hub.demand().touch(request.topics.iter(), request.wait);
    let _capacity_demand = capacity_scope
        .as_ref()
        .filter(|_| wants_capacity)
        .map(|topic| systems_capacity::PollDemand::hold(hub.demand(), topic));
    // HS2-PYP3P1, HS2-MA5VQA, HS2-MV2YGD, HS2-RK9DY5: each followed target-lines, timeline,
    // run-events or worker-view topic keeps its reader for this poll plus the linger.
    let checkout_topics: Vec<String> = orchestration_target_lines::private_topics(&topics)
        .into_iter()
        .chain(
            topics
                .iter()
                .filter(|topic| {
                    orchestration_timeline::is_private(topic)
                        || orchestration_run_events::is_private(topic)
                        || checkout_workers::is_private(topic)
                })
                .cloned(),
        )
        .collect();
    let _checkout_demand: Vec<_> = checkout_topics
        .iter()
        .map(|topic| systems_capacity::PollDemand::hold(hub.demand(), topic))
        .collect();
    let mut wake = hub.subscribe_wake();
    wake.mark_unchanged();
    let mut scoped_latest_wake = hub.subscribe_scoped_latest_wake();
    scoped_latest_wake.mark_unchanged();
    let wants_private_events = topics.iter().any(|topic| {
        topic == host_notifications::PRIVATE_TOPIC || host_permissions::is_private(topic)
    });
    // HS2-BR4TFX: a scoped poll keeps waiting past publishes it withholds (another store's events).
    let scoped = checkout_scope.as_ref();
    let mut cursor = request.cursor;
    // HS2-X5ARXN: a scoped reply names the change-ring position it was served at, read together
    // with the channel's sequence; a ring replay answers at once with the span it asked for.
    let read = |cursor: Option<Cursor>| {
        if let Some(replay) = &request.ring_replay {
            let (ring, delta) = state.at_change_ring(|| {
                hub.ring_replay(
                    &state.change_ring_epoch(),
                    &replay.epoch,
                    replay.after,
                    &topics,
                )
            });
            (Some(ring), delta)
        } else if scoped.is_some() {
            let (ring, delta) = state.at_change_ring(|| hub.delta(cursor, &topics, &seen));
            (Some(ring), delta)
        } else {
            (None, hub.delta(cursor, &topics, &seen))
        }
    };
    let (mut change_ring, delta) = read(cursor);
    let delta = scope_poll_delta(&state, scope, delta).await;
    let Ok(mut delta) = scope_checkout_delta(&state, scoped, remote, false, delta).await else {
        return stale();
    };
    // HS2-C47C43: a withheld latest value is nothing new, so the poll still waits.
    withhold_remote_kinds(&state, remote, false, &mut delta);
    let waited = cursor.is_some() && delta.is_empty() && !request.wait.is_zero();
    if waited {
        tracing::trace!("caught-up channel poll is waiting");
        let until = tokio::time::sleep(request.wait);
        tokio::pin!(until);
        loop {
            cursor = Some(Cursor {
                epoch: hub.epoch(),
                after: delta.seq,
            });
            let done = tokio::select! {
                () = &mut until => true,
                _ = wake.changed() => false,
                _ = scoped_latest_wake.changed(), if wants_scoped_latest => false,
                () = state.stopping() => true,
            };
            let (ring, next) = read(cursor);
            change_ring = ring;
            let next = scope_poll_delta(&state, scope, next).await;
            let Ok(mut next) = scope_checkout_delta(&state, scoped, remote, false, next).await
            else {
                return stale();
            };
            withhold_remote_kinds(&state, remote, false, &mut next);
            delta = next;
            if done
                || !(wants_scoped_latest || wants_private_events || scoped.is_some())
                || !delta.is_empty()
            {
                break;
            }
        }
    }
    // Recheck after a wait or an audience lookup before sending any checkout-bound data.
    if (waited || scope.is_some() || workers.is_some() || scoped.is_some())
        && let Some(denial) = poll_denial(&state, &headers, local, access.as_ref())
    {
        return denial;
    }
    let mut reply = PollReply::new(hub, delta, scope, target_lines, workers);
    reply.checkout_scope = scoped.map(|scope| scope.checkout.clone());
    reply.change_ring = change_ring;
    Json(reply).into_response()
}

#[cfg(test)]
mod poll_request_tests {
    use super::*;

    fn params(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn parses_cursor_topics_seen_and_caps_the_wait() {
        let epoch = Ulid::new().to_string();
        let request = PollRequest::parse(&params(&[
            ("protocol", "1"),
            ("epoch", &epoch),
            ("after", "7"),
            ("topic", "cpu"),
            ("topic", "checkout:a/*"),
            ("seen", "3:cpu"),
            ("seen", "9:with:colon"),
            ("wait_ms", "999999"),
        ]))
        .unwrap();
        assert_eq!(request.protocol, Some(1));
        assert_eq!(request.cursor.unwrap().after, 7);
        assert!(request.topics.matches("cpu") && request.topics.matches("checkout:a/x"));
        assert_eq!(request.seen.get("cpu"), Some(&3));
        assert_eq!(request.seen.get("with:colon"), Some(&9));
        assert_eq!(request.wait, Duration::from_millis(POLL_MAX_MS));
        assert_eq!(
            PollRequest::parse(&params(&[("protocol", "1")]))
                .unwrap()
                .wait,
            Duration::from_millis(POLL_DEFAULT_MS)
        );
    }

    #[test]
    fn refuses_half_cursors_and_malformed_values() {
        for bad in [
            params(&[("after", "1")]),
            params(&[("epoch", "nope"), ("after", "1")]),
            params(&[("protocol", "x")]),
            params(&[("seen", "cpu")]),
            params(&[("topic", "a*b")]),
            params(&[("topic", "")]),
        ] {
            assert!(PollRequest::parse(&bad).is_err(), "{bad:?}");
        }
    }
}
