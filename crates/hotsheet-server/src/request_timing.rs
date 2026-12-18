//! Server-side API request timing budget (HS2-0DH8ZS).
//!
//! Everything the web client calls is local, so an ordinary API request should finish
//! well under [`API_BUDGET`]. The middleware times every routed request and logs a
//! `warn` with the method, matched route template, status, and duration when it
//! exceeds its class budget, so a slow note save (or anything else) is visible in the
//! server log instead of only as a stalled UI.
//!
//! Budget classes:
//! - [`RequestClass::Api`]: every ordinary JSON request, [`API_BUDGET`] (100 ms).
//! - [`RequestClass::Transfer`]: attachment uploads/downloads, media, and speech
//!   synthesis move file bodies, so they get [`TRANSFER_BUDGET`].
//! - [`RequestClass::Streaming`]: WebSocket upgrades, the long-poll event fallback, and
//!   terminal attach are intentionally long-lived and are never timed.
//! - [`RequestClass::LongWait`]: an ordinary request whose response waits for a human or an
//!   external event (a permission ask parks for up to 24 h; the GitHub device-auth wait parks
//!   until the person authorizes), and the cursor long polls whose wait is for the next event
//!   (target events, the live host-health frames). Never timed, and never offloaded
//!   (HS2-V3S89Q, HS2-PHTZ5Y). A policy test pins every source that reads a long-poll wait
//!   parameter to its classified routes.
//!
//! A route that serves both ordinary requests and long polls is classified per request
//! (HS2-EDX523): [`CONDITIONAL_LONG_WAITS`] names its method, template and wait signal
//! (`wait_ms` in the query or the JSON body, or a cursor). Only a request that asks to wait is
//! a [`RequestClass::LongWait`]; the same route without the wait stays a timed, offloaded API
//! request. [`time_request`] classifies once and stores the class on the request, so
//! [`crate::blocking_offload::offload`] always agrees with the timing.
//!
//! A request that had to wait for an API offload slot (the blocking pool was saturated) is
//! also reported, with a `queue` entry in `Server-Timing` and a warning naming the wait and
//! the slots in use (HS2-V3S89Q).

use crate::routes::remotes::CredentialAccessQuery;
use axum::{
    body::Body,
    extract::{MatchedPath, Query, Request},
    http::{HeaderName, HeaderValue, Method},
    middleware::Next,
    response::Response,
};
use std::time::{Duration, Instant};

const SERVER_TIMING: HeaderName = HeaderName::from_static("server-timing");

/// Budget for an ordinary local API request.
pub(crate) const API_BUDGET: Duration = Duration::from_millis(100);
/// Budget for a request that transfers a file body (attachments, media, speech).
pub(crate) const TRANSFER_BUDGET: Duration = Duration::from_millis(2_000);

/// How a route is timed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RequestClass {
    Api,
    Transfer,
    Streaming,
    LongWait,
}

impl RequestClass {
    /// The warning threshold for this class; `None` means the request is not timed.
    pub(crate) fn budget(self) -> Option<Duration> {
        match self {
            Self::Api => Some(API_BUDGET),
            Self::Transfer => Some(TRANSFER_BUDGET),
            Self::Streaming | Self::LongWait => None,
        }
    }
}

/// Route templates whose response waits on a human or an external event rather than on
/// local work (HS2-V3S89Q). Keep every such route here: an offloaded long wait would hold an
/// API slot and a pool thread for its whole wait.
pub(crate) const LONG_WAIT_ROUTES: &[&str] = &[
    // Parks until a person answers the prompt, up to `DEFAULT_PERMISSION_TIMEOUT` (24 h).
    "/permissions/ask",
    // `GET` parks until the person finishes GitHub device authorization.
    "/github-auth/device/{session_id}",
    // Park until a resource claim is released or lapses (HS2-FMHH9Y).
    "/resource-claims/{namespace}/{resource}/acquire",
    "/resource-claims/{namespace}/{resource}/wait",
    // HS2-DJY6D4: the same long polls on a checkout's project-scoped namespaces.
    "/checkouts/{reference}/resource-claims/{namespace}/{resource}/acquire",
    "/checkouts/{reference}/resource-claims/{namespace}/{resource}/wait",
    // Parks until the remote device list changes, up to 25 s (HS2-DXM0YN).
    "/remote-auth/owner/changes",
    // HS2-PHTZ5Y: parks until a followed checkout's next ticket change, up to the follower's
    // wait (8 s). Its store work already runs in its own `spawn_blocking`.
    "/checkouts/{checkout}/target-events",
    // HS2-PHTZ5Y: park until the host sampler publishes a newer frame (in-memory watch).
    "/host-health/cpu",
    "/host-health/hardware",
];

/// Classify a matched route template (for example `/checkouts/{reference}/tickets/{id}`).
pub(crate) fn classify(route: &str) -> RequestClass {
    if route.starts_with("/ws/") || route.starts_with("/rt/") || route.ends_with("/attach") {
        RequestClass::Streaming
    } else if LONG_WAIT_ROUTES.contains(&route) {
        RequestClass::LongWait
    } else if route.contains("attachments") || route.starts_with("/tts/") {
        RequestClass::Transfer
    } else {
        RequestClass::Api
    }
}

/// How a request on a [`CONDITIONAL_LONG_WAITS`] route asks to wait (HS2-EDX523).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WaitSignal {
    /// A positive `wait_ms` query parameter.
    QueryWaitMs,
    /// A positive `wait_ms` field in the JSON body.
    BodyWaitMs,
    /// An `after` cursor in the query, with `wait_ms` absent (the route's default wait) or
    /// positive.
    QueryCursor,
    /// A valid credential status revision and a positive, explicitly requested wait.
    CredentialRevision,
}

/// A route whose requests are long polls only when they ask to wait.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ConditionalLongWait {
    pub(crate) method: &'static str,
    pub(crate) route: &'static str,
    pub(crate) signal: WaitSignal,
}

const fn conditional(
    method: &'static str,
    route: &'static str,
    signal: WaitSignal,
) -> ConditionalLongWait {
    ConditionalLongWait {
        method,
        route,
        signal,
    }
}

/// HS2-EDX523: long polls on routes that also serve ordinary requests. A waiting request is a
/// [`RequestClass::LongWait`] (untimed, never offloaded); without the wait it stays Api. Each
/// handler keeps its synchronous work in its own `spawn_blocking`, because a waiting request
/// runs on an async worker.
pub(crate) const CONDITIONAL_LONG_WAITS: &[ConditionalLongWait] = &[
    // Orchestration reads: `routes::orchestration::execute` runs the runtime, and with it the
    // bounded wait, in `spawn_blocking`.
    conditional(
        "GET",
        "/checkouts/{checkout}/target-resource-wait",
        WaitSignal::QueryWaitMs,
    ),
    conditional(
        "GET",
        "/checkouts/{checkout}/target-capacity",
        WaitSignal::QueryWaitMs,
    ),
    conditional(
        "GET",
        "/checkouts/{checkout}/target-deployments",
        WaitSignal::QueryWaitMs,
    ),
    conditional(
        "GET",
        "/checkouts/{checkout}/target-gates",
        WaitSignal::QueryWaitMs,
    ),
    conditional(
        "GET",
        "/checkouts/{checkout}/target-branch-head",
        WaitSignal::QueryWaitMs,
    ),
    conditional(
        "GET",
        "/checkouts/{checkout}/target-validations",
        WaitSignal::QueryWaitMs,
    ),
    conditional(
        "GET",
        "/checkouts/{owner}/orchestration/run-events",
        WaitSignal::QueryWaitMs,
    ),
    conditional(
        "GET",
        "/checkouts/{owner}/orchestration/timeline",
        WaitSignal::QueryWaitMs,
    ),
    conditional(
        "GET",
        "/checkouts/{owner}/orchestration/target-lines",
        WaitSignal::QueryWaitMs,
    ),
    conditional(
        "GET",
        "/remotes/{id}/checkouts/{checkout}/orchestration/target-lines",
        WaitSignal::QueryWaitMs,
    ),
    conditional(
        "GET",
        "/checkouts/{owner}/orchestration/targets/{target}/capacity",
        WaitSignal::QueryWaitMs,
    ),
    // The same capacity read for adapters that send the actor in a body (CLI, MCP).
    conditional(
        "POST",
        "/checkouts/{owner}/orchestration/targets/{target}/capacity",
        WaitSignal::BodyWaitMs,
    ),
    // The Workers view: an `after` cursor waits up to `wait_ms` (default 30 s). Its store
    // reads run in `spawn_blocking`.
    conditional(
        "GET",
        "/checkouts/{reference}/workers",
        WaitSignal::QueryCursor,
    ),
    // The hook's wait for a question answer (HS2-6D7454); in-memory only.
    conditional("GET", "/terminals/{id}/question", WaitSignal::QueryWaitMs),
    // Headless pairing waits for the host's approval (HS2-GQNA1G); its catalog file work runs
    // in `spawn_blocking`.
    conditional("POST", "/remote-auth/redeem", WaitSignal::BodyWaitMs),
    // HS2-70PY7W: the credential status watch waits on an in-memory revision, off the pool.
    conditional(
        "GET",
        "/remote-identity/credential-access",
        WaitSignal::CredentialRevision,
    ),
];

/// The largest body [`classify_incoming`] buffers to read a [`WaitSignal::BodyWaitMs`].
pub(crate) const PEEKED_BODY_LIMIT: usize = 16 * 1024;

/// The wait signal of a conditional long-wait route, if `method` and `route` name one.
pub(crate) fn conditional_wait(method: &str, route: &str) -> Option<WaitSignal> {
    CONDITIONAL_LONG_WAITS
        .iter()
        .find(|entry| entry.method == method && entry.route == route)
        .map(|entry| entry.signal)
}

/// The raw value of the first `key` parameter in a query string.
fn query_param<'a>(query: Option<&'a str>, key: &str) -> Option<&'a str> {
    query?.split('&').find_map(|pair| {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        (name == key).then_some(value)
    })
}

fn positive(value: Option<&str>) -> bool {
    value
        .and_then(|value| value.parse::<u64>().ok())
        .is_some_and(|ms| ms > 0)
}

impl WaitSignal {
    /// Whether a request with this query and (for a body signal) buffered body asks to wait.
    pub(crate) fn waits(self, query: Option<&str>, body: Option<&[u8]>) -> bool {
        match self {
            Self::QueryWaitMs => positive(query_param(query, "wait_ms")),
            Self::QueryCursor => {
                query_param(query, "after").is_some()
                    && query_param(query, "wait_ms").is_none_or(|wait| positive(Some(wait)))
            }
            Self::CredentialRevision => query
                .and_then(|query| format!("/?{query}").parse().ok())
                .and_then(|uri| Query::<CredentialAccessQuery>::try_from_uri(&uri).ok())
                .is_some_and(|Query(query)| query.wants_wait()),
            Self::BodyWaitMs => body
                .and_then(|body| serde_json::from_slice::<serde_json::Value>(body).ok())
                .and_then(|body| body.get("wait_ms").and_then(serde_json::Value::as_u64))
                .is_some_and(|ms| ms > 0),
        }
    }
}

/// Classify one request: its route template, then, on a [`CONDITIONAL_LONG_WAITS`] route,
/// whether it asks to wait (HS2-EDX523). `body` is the buffered body of a body-signal route.
pub(crate) fn classify_request(
    method: &str,
    route: &str,
    query: Option<&str>,
    body: Option<&[u8]>,
) -> RequestClass {
    let class = classify(route);
    match conditional_wait(method, route) {
        Some(signal) if class == RequestClass::Api && signal.waits(query, body) => {
            RequestClass::LongWait
        }
        _ => class,
    }
}

/// Classify an incoming request. On a [`WaitSignal::BodyWaitMs`] route a body known to be at
/// most [`PEEKED_BODY_LIMIT`] bytes is buffered, read and restored for the handler; a chunked
/// or larger body is left alone and the request stays Api.
pub(crate) async fn classify_incoming(request: Request, route: &str) -> (Request, RequestClass) {
    let method = request.method().as_str().to_owned();
    let body_signal = conditional_wait(&method, route) == Some(WaitSignal::BodyWaitMs);
    // A declared `Content-Length` (or an in-memory body) bounds the body before it is read.
    let bounded = axum::body::HttpBody::size_hint(request.body())
        .upper()
        .is_some_and(|length| length <= PEEKED_BODY_LIMIT as u64);
    if !body_signal || !bounded {
        let class = classify_request(&method, route, request.uri().query(), None);
        return (request, class);
    }
    let (parts, body) = request.into_parts();
    match axum::body::to_bytes(body, PEEKED_BODY_LIMIT).await {
        Ok(bytes) => {
            let class = classify_request(&method, route, parts.uri.query(), Some(&bytes));
            (Request::from_parts(parts, Body::from(bytes)), class)
        }
        // The client broke off its body; the handler rejects the empty body it now sees.
        Err(_) => (Request::from_parts(parts, Body::empty()), RequestClass::Api),
    }
}

/// A request that exceeded its budget.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SlowRequest {
    pub(crate) method: Method,
    pub(crate) route: String,
    pub(crate) status: u16,
    pub(crate) elapsed: Duration,
    pub(crate) budget: Duration,
}

/// The over-budget report for one finished request, if any.
pub(crate) fn evaluate(
    method: &Method,
    route: &str,
    class: RequestClass,
    status: u16,
    elapsed: Duration,
) -> Option<SlowRequest> {
    let budget = class.budget()?;
    (elapsed > budget).then(|| SlowRequest {
        method: method.clone(),
        route: route.to_string(),
        status,
        elapsed,
        budget,
    })
}

/// The `Server-Timing` entry for a handler duration, in milliseconds with microsecond precision.
pub(crate) fn server_timing(elapsed: Duration) -> String {
    format!("handler;dur={:.3}", elapsed.as_secs_f64() * 1_000.0)
}

/// How long a request waited for an API offload slot, and how many slots were in use when it
/// got one. [`crate::blocking_offload::offload`] attaches it to the response when the pool was
/// saturated; [`time_request`] reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SlotWait {
    pub(crate) waited: Duration,
    pub(crate) in_use: usize,
    pub(crate) capacity: usize,
}

/// The `Server-Timing` entry for an offload-slot wait.
pub(crate) fn queue_timing(waited: Duration) -> String {
    format!("queue;dur={:.3}", waited.as_secs_f64() * 1_000.0)
}

/// Axum middleware: time the request and warn when it exceeds its class budget. The
/// route template (never the concrete path) is logged so ticket ids and checkout paths
/// do not leak into logs and slow routes aggregate cleanly.
pub(crate) async fn time_request(request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let route = request.extensions().get::<MatchedPath>().map_or_else(
        || "<unmatched>".to_string(),
        |path| path.as_str().to_string(),
    );
    let started = Instant::now();
    // HS2-EDX523: classify this request once; the offload layer reads the same class.
    let (mut request, class) = classify_incoming(request, &route).await;
    request.extensions_mut().insert(class);
    let mut response = next.run(request).await;
    let elapsed = started.elapsed();
    // Expose the handler time so the web client's dev latency monitor can tell server time
    // from browser/proxy queueing (HS2-ZGBQ5Q). Streams are never timed.
    if class.budget().is_some()
        && let Ok(value) = HeaderValue::from_str(&server_timing(elapsed))
    {
        response.headers_mut().append(SERVER_TIMING, value);
    }
    if let Some(wait) = response.extensions().get::<SlotWait>().copied() {
        if let Ok(value) = HeaderValue::from_str(&queue_timing(wait.waited)) {
            response.headers_mut().append(SERVER_TIMING, value);
        }
        tracing::warn!(
            method = %method,
            route = %route,
            waited_ms = wait.waited.as_millis() as u64,
            in_use = wait.in_use,
            capacity = wait.capacity,
            "API request waited for an offload slot; the request pool is saturated"
        );
    }
    if let Some(slow) = evaluate(&method, &route, class, response.status().as_u16(), elapsed) {
        tracing::warn!(
            method = %slow.method,
            route = %slow.route,
            status = slow.status,
            elapsed_ms = slow.elapsed.as_millis() as u64,
            budget_ms = slow.budget.as_millis() as u64,
            "slow API request exceeded its budget"
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, body::Body, routing::get};
    use std::sync::{Arc, Mutex};
    use tower::ServiceExt;

    #[test]
    fn routes_are_classified_into_budgets() {
        for route in [
            "/checkouts/{reference}/tickets/{id}",
            "/tickets/{id}",
            "/checkouts",
            "/batch",
        ] {
            assert_eq!(classify(route), RequestClass::Api, "{route}");
            assert_eq!(classify(route).budget(), Some(API_BUDGET));
        }
        for route in [
            "/tickets/{id}/attachments",
            "/checkouts/{reference}/tickets/{id}/attachments/{attachment_id}/original",
            "/provider-attachments/copy",
            "/tts/synthesize",
        ] {
            assert_eq!(classify(route), RequestClass::Transfer, "{route}");
            assert_eq!(classify(route).budget(), Some(TRANSFER_BUDGET));
        }
        for route in ["/ws/sync", "/ws/poll", "/terminals/{id}/attach"] {
            assert_eq!(classify(route), RequestClass::Streaming, "{route}");
            assert_eq!(classify(route).budget(), None);
        }
        // Waits on a person are neither timed nor offloaded (HS2-V3S89Q).
        for route in [
            "/permissions/ask",
            "/github-auth/device/{session_id}",
            "/resource-claims/{namespace}/{resource}/acquire",
            "/resource-claims/{namespace}/{resource}/wait",
            "/checkouts/{reference}/resource-claims/{namespace}/{resource}/acquire",
            "/checkouts/{reference}/resource-claims/{namespace}/{resource}/wait",
            "/remote-auth/owner/changes",
            "/checkouts/{checkout}/target-events",
            "/host-health/cpu",
            "/host-health/hardware",
        ] {
            assert_eq!(classify(route), RequestClass::LongWait, "{route}");
            assert_eq!(classify(route).budget(), None);
        }
        for route in [
            "/permissions",
            "/permissions/{id}",
            "/github-auth/device",
            "/github-auth/device/{session_id}/repositories",
            "/resource-claims/{namespace}/{resource}",
            "/resource-claims/{namespace}/{resource}/renew",
            "/checkouts/{reference}/resource-claims/{namespace}",
            "/checkouts/{reference}/resource-claims/{namespace}/{resource}",
            "/checkouts/{reference}/resource-claims/{namespace}/{resource}/renew",
            "/checkouts/{reference}/resource-claims/{namespace}/{resource}/release",
            "/resource-claim-token/{action}",
            // HS2-PHTZ5Y: the snapshot reads beside the host-health long polls stay timed.
            "/host-health",
            "/host-health/provider-usage",
            "/checkouts/{checkout}/target-milestones",
        ] {
            assert_eq!(classify(route), RequestClass::Api, "{route}");
        }
    }

    /// One long poll: its method, route template, and a request that asks to wait.
    struct LongPoll {
        method: &'static str,
        route: &'static str,
        query: Option<&'static str>,
        body: Option<&'static str>,
    }

    /// A route that is a long poll on every request.
    const fn poll(route: &'static str) -> LongPoll {
        LongPoll {
            method: "GET",
            route,
            query: None,
            body: None,
        }
    }

    /// A GET long poll that waits only when its query asks to (HS2-EDX523).
    const fn waiting_get(route: &'static str, query: &'static str) -> LongPoll {
        LongPoll {
            method: "GET",
            route,
            query: Some(query),
            body: None,
        }
    }

    /// A POST long poll that waits only when its JSON body asks to (HS2-EDX523).
    const fn waiting_post(route: &'static str, body: &'static str) -> LongPoll {
        LongPoll {
            method: "POST",
            route,
            query: None,
            body: Some(body),
        }
    }

    /// A source that reads a long-poll wait parameter, and the long polls it serves.
    struct LongPollSource {
        /// Path relative to the `crates` directory.
        path: &'static str,
        /// Occurrences of the wait-parameter names in its non-test code.
        markers: usize,
        polls: &'static [LongPoll],
    }

    const WAIT: &str = "after=synthetic&wait_ms=20000";

    /// HS2-PHTZ5Y: every source that reads `wait_ms` or `timeout_ms`, pinned with its count so
    /// a new long poll (even in a listed file) fails here until its route is classified.
    const LONG_POLL_SOURCES: &[LongPollSource] = &[
        LongPollSource {
            path: "hotsheet-orchestration/src/orchestration/request.rs",
            markers: 21,
            // `orchestration/summary` reads no wait parameter; it is an ordinary read.
            polls: &[
                poll("/checkouts/{checkout}/target-events"),
                waiting_get("/checkouts/{checkout}/target-resource-wait", WAIT),
                waiting_get("/checkouts/{checkout}/target-capacity", WAIT),
                waiting_get("/checkouts/{checkout}/target-deployments", WAIT),
                waiting_get("/checkouts/{checkout}/target-gates", WAIT),
                waiting_get("/checkouts/{checkout}/target-branch-head", WAIT),
                waiting_get("/checkouts/{checkout}/target-validations", WAIT),
                waiting_get("/checkouts/{owner}/orchestration/run-events", WAIT),
                waiting_get("/checkouts/{owner}/orchestration/timeline", WAIT),
                waiting_get("/checkouts/{owner}/orchestration/target-lines", WAIT),
                waiting_get(
                    "/checkouts/{owner}/orchestration/targets/{target}/capacity",
                    WAIT,
                ),
                waiting_post(
                    "/checkouts/{owner}/orchestration/targets/{target}/capacity",
                    r#"{"after":"synthetic","wait_ms":20000}"#,
                ),
                waiting_get(
                    "/remotes/{id}/checkouts/{checkout}/orchestration/target-lines",
                    WAIT,
                ),
            ],
        },
        LongPollSource {
            path: "hotsheet-server/src/credential_access.rs",
            markers: 3,
            polls: &[], // In-memory watch used by the credential status route below.
        },
        LongPollSource {
            path: "hotsheet-server/src/host_health/live_cpu.rs",
            markers: 3,
            polls: &[poll("/host-health/cpu")],
        },
        LongPollSource {
            path: "hotsheet-server/src/host_health/live_hardware.rs",
            markers: 2,
            polls: &[poll("/host-health/hardware")],
        },
        // The `--ai-probe-timeout-ms` flag, not a request parameter.
        LongPollSource {
            path: "hotsheet-server/src/main.rs",
            markers: 2,
            polls: &[],
        },
        // HS2-EV11MK: the `tickets` channel producers (HS2-PYP3P1, HS2-MA5VQA) wait in process
        // through `routes::orchestration::read_value` on these conditional long polls.
        LongPollSource {
            path: "hotsheet-server/src/realtime/orchestration_target_lines.rs",
            markers: 1,
            polls: &[
                waiting_get("/checkouts/{owner}/orchestration/target-lines", WAIT),
                waiting_get(
                    "/remotes/{id}/checkouts/{checkout}/orchestration/target-lines",
                    WAIT,
                ),
            ],
        },
        LongPollSource {
            path: "hotsheet-server/src/realtime/orchestration_timeline.rs",
            markers: 1,
            polls: &[waiting_get(
                "/checkouts/{owner}/orchestration/timeline",
                WAIT,
            )],
        },
        LongPollSource {
            path: "hotsheet-server/src/realtime/routes.rs",
            markers: 3,
            polls: &[poll("/rt/{channel}/poll")],
        },
        // HS2-MV2YGD: the tickets channel's run-events reader waits through the run-events
        // route listed above; it serves no route of its own.
        LongPollSource {
            path: "hotsheet-server/src/realtime/orchestration_run_events.rs",
            markers: 1,
            polls: &[],
        },
        // The per-request classifier itself (HS2-EDX523).
        LongPollSource {
            path: "hotsheet-server/src/request_timing.rs",
            markers: 8,
            polls: &[],
        },
        // HS2-RK9DY5: `read_view` passes the tickets channel's worker-view wait to this route.
        LongPollSource {
            path: "hotsheet-server/src/routes/checkout_workers.rs",
            markers: 10,
            polls: &[waiting_get(
                "/checkouts/{reference}/workers",
                "connection_id=synthetic&after=synthetic-cursor&wait_ms=30000",
            )],
        },
        LongPollSource {
            path: "hotsheet-server/src/routes/orchestration.rs",
            markers: 3,
            polls: &[poll("/checkouts/{checkout}/target-events")],
        },
        LongPollSource {
            path: "hotsheet-server/src/routes/remote_auth.rs",
            markers: 3,
            polls: &[waiting_post(
                "/remote-auth/redeem",
                r#"{"id":"synthetic","challenge":"synthetic","wait_ms":8000}"#,
            )],
        },
        LongPollSource {
            path: "hotsheet-server/src/routes/remotes.rs",
            markers: 3,
            polls: &[waiting_get(
                "/remote-identity/credential-access",
                "after=0&wait_ms=25000",
            )],
        },
        LongPollSource {
            path: "hotsheet-server/src/routes/resource_claims.rs",
            markers: 1,
            polls: &[
                poll("/resource-claims/{namespace}/{resource}/acquire"),
                poll("/resource-claims/{namespace}/{resource}/wait"),
                poll("/checkouts/{reference}/resource-claims/{namespace}/{resource}/acquire"),
                poll("/checkouts/{reference}/resource-claims/{namespace}/{resource}/wait"),
            ],
        },
        LongPollSource {
            path: "hotsheet-server/src/routes/store_scoped.rs",
            markers: 4,
            polls: &[poll("/ws/poll")],
        },
        LongPollSource {
            path: "hotsheet-server/src/routes/terminals/signals.rs",
            markers: 3,
            polls: &[waiting_get(
                "/terminals/{id}/question",
                "tool_use_id=synthetic&wait_ms=25000",
            )],
        },
    ];

    /// Wait-parameter occurrences in a source's non-test code (an inline `mod tests` tail and
    /// whole test files are skipped).
    fn long_poll_markers(source: &str) -> usize {
        let code = source
            .find("#[cfg(test)]\nmod ")
            .map_or(source, |tail| &source[..tail]);
        code.matches("wait_ms").count() + code.matches("timeout_ms").count()
    }

    fn rust_sources(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name != "tests") {
                    rust_sources(&path, found);
                }
            } else if path.extension().is_some_and(|extension| extension == "rs")
                && !path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.ends_with("tests.rs"))
            {
                found.push(path);
            }
        }
    }

    /// HS2-PHTZ5Y: a long poll whose wait counts against the API budget floods the log with
    /// false slow warnings and, offloaded, holds an API slot for the whole wait. Every source
    /// reading a wait parameter is pinned to its long polls, and each waiting request is
    /// untimed (so also never offloaded). HS2-EDX523: on a route that also serves ordinary
    /// requests, the same request without its wait stays a timed API request.
    #[test]
    fn hs2_phtz5y_every_long_poll_route_is_untimed() {
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let mut sources = Vec::new();
        rust_sources(&crates.join("hotsheet-server/src"), &mut sources);
        sources.push(crates.join("hotsheet-orchestration/src/orchestration/request.rs"));
        let mut found = std::collections::BTreeMap::new();
        for path in sources {
            let markers = long_poll_markers(&std::fs::read_to_string(&path).unwrap());
            if markers > 0 {
                let relative = path.strip_prefix(crates).unwrap();
                found.insert(relative.to_string_lossy().replace('\\', "/"), markers);
            }
        }
        let pinned = LONG_POLL_SOURCES
            .iter()
            .map(|source| (source.path.to_string(), source.markers))
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(
            found, pinned,
            "a source's long-poll wait parameters changed: classify its routes in \
             LONG_WAIT_ROUTES, CONDITIONAL_LONG_WAITS or Streaming, then update LONG_POLL_SOURCES"
        );
        let registered =
            std::fs::read_to_string(crates.join("hotsheet-server/src/lib.rs")).unwrap();
        let mut long_polls = std::collections::BTreeSet::new();
        for poll in LONG_POLL_SOURCES.iter().flat_map(|source| source.polls) {
            let (method, route) = (poll.method, poll.route);
            assert!(
                registered.contains(&format!("\"{route}\"")),
                "{route} is not a registered route template"
            );
            long_polls.insert((method, route));
            let waiting = classify_request(method, route, poll.query, poll.body.map(str::as_bytes));
            assert_eq!(
                waiting.budget(),
                None,
                "{method} {route}: a waiting long poll must be untimed (LONG_WAIT_ROUTES or \
                 CONDITIONAL_LONG_WAITS)"
            );
            if conditional_wait(method, route).is_some() {
                let plain = classify_request(method, route, None, poll.body.map(|_| &b"{}"[..]));
                assert_eq!(
                    plain,
                    RequestClass::Api,
                    "{method} {route}: a request without the wait stays timed"
                );
            }
        }
        for entry in CONDITIONAL_LONG_WAITS {
            assert!(
                long_polls.contains(&(entry.method, entry.route)),
                "stale conditional long wait {} {}",
                entry.method,
                entry.route
            );
        }
    }

    #[test]
    fn hs2_70py7w_credential_status_waits_require_a_revision_and_explicit_wait() {
        let route = "/remote-identity/credential-access";
        for query in ["after=0&wait_ms=25000", "after=%30&wait_ms=%31"] {
            assert_eq!(
                classify_request("GET", route, Some(query), None),
                RequestClass::LongWait,
                "{query}"
            );
        }
        for query in [
            None,
            Some("after=0"),
            Some("after=0&wait_ms=0"),
            Some("wait_ms=1"),
            Some("after=bad&wait_ms=1"),
            Some("after=0&wait_ms=bad"),
            Some("after=0&after=1&wait_ms=1"),
        ] {
            assert_eq!(
                classify_request("GET", route, query, None),
                RequestClass::Api
            );
        }
        assert_eq!(
            classify_request("POST", route, Some("after=0&wait_ms=1"), None),
            RequestClass::Api
        );
    }

    /// HS2-EDX523: each wait signal decides per request, and a malformed or zero wait (which
    /// the handler answers at once) stays a timed request.
    #[test]
    fn hs2_edx523_conditional_long_waits_classify_per_request() {
        let gates = "/checkouts/{checkout}/target-gates";
        for (query, class) in [
            (Some("commit=abc&wait_ms=20000"), RequestClass::LongWait),
            (Some("wait_ms=1"), RequestClass::LongWait),
            (Some("commit=abc"), RequestClass::Api),
            (Some("wait_ms=0"), RequestClass::Api),
            (Some("wait_ms=soon"), RequestClass::Api),
            (Some("max_wait_ms=20000"), RequestClass::Api),
            (None, RequestClass::Api),
        ] {
            assert_eq!(
                classify_request("GET", gates, query, None),
                class,
                "{query:?}"
            );
        }
        // Only the method that waits: a POST to a long-poll GET template stays timed.
        assert_eq!(
            classify_request("POST", gates, Some("wait_ms=20000"), None),
            RequestClass::Api
        );
        // The Workers cursor waits by default; without a cursor it is a plain read.
        let workers = "/checkouts/{reference}/workers";
        for (query, class) in [
            (Some("after=c1"), RequestClass::LongWait),
            (Some("after=c1&wait_ms=25000"), RequestClass::LongWait),
            (Some("after=c1&wait_ms=0"), RequestClass::Api),
            (Some("connection_id=s&wait_ms=25000"), RequestClass::Api),
            (None, RequestClass::Api),
        ] {
            assert_eq!(
                classify_request("GET", workers, query, None),
                class,
                "{query:?}"
            );
        }
        // A body signal reads the buffered JSON body only.
        let redeem = "/remote-auth/redeem";
        for (body, class) in [
            (
                Some(&br#"{"id":"p","wait_ms":8000}"#[..]),
                RequestClass::LongWait,
            ),
            (Some(&br#"{"id":"p","wait_ms":0}"#[..]), RequestClass::Api),
            (Some(&br#"{"id":"p"}"#[..]), RequestClass::Api),
            (Some(&b"not json"[..]), RequestClass::Api),
            (None, RequestClass::Api),
        ] {
            assert_eq!(classify_request("POST", redeem, None, body), class);
        }
        assert_eq!(
            classify_request("POST", redeem, Some("wait_ms=8000"), None),
            RequestClass::Api,
            "redeem's wait travels in its body"
        );
        // A template long wait stays one whatever its query says.
        assert_eq!(
            classify_request("GET", "/host-health/cpu", None, None),
            RequestClass::LongWait
        );
    }

    /// HS2-EDX523: the timing layer buffers a small bounded body to read its wait, and the
    /// handler still receives the whole body. A body of unknown or oversized length is left
    /// unread and stays Api.
    #[tokio::test(flavor = "current_thread")]
    async fn hs2_edx523_body_wait_is_peeked_and_restored() {
        let route = "/remote-auth/redeem";
        let request = |body: Body| {
            Request::builder()
                .method(Method::POST)
                .uri(route)
                .body(body)
                .unwrap()
        };
        let waiting = r#"{"id":"p","challenge":"c","wait_ms":8000}"#;
        let (restored, class) = classify_incoming(request(Body::from(waiting)), route).await;
        assert_eq!(class, RequestClass::LongWait);
        let bytes = axum::body::to_bytes(restored.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(&bytes[..], waiting.as_bytes());
        // A chunked body has no known length.
        let chunked = Body::from_stream(futures_util::stream::iter([Ok::<_, std::io::Error>(
            axum::body::Bytes::from_static(waiting.as_bytes()),
        )]));
        let (unread, class) = classify_incoming(request(chunked), route).await;
        assert_eq!(
            class,
            RequestClass::Api,
            "an unbounded body is not buffered"
        );
        let bytes = axum::body::to_bytes(unread.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(&bytes[..], waiting.as_bytes());
        let oversized = format!(
            r#"{{"wait_ms":8000,"pad":"{}"}}"#,
            "x".repeat(PEEKED_BODY_LIMIT)
        );
        let (_, class) = classify_incoming(request(Body::from(oversized)), route).await;
        assert_eq!(
            class,
            RequestClass::Api,
            "an oversized body is not buffered"
        );
        let plain = r#"{"id":"p","challenge":"c"}"#;
        let (_, class) = classify_incoming(request(Body::from(plain)), route).await;
        assert_eq!(class, RequestClass::Api);
        // Another route's body is never read.
        let (_, class) = classify_incoming(request(Body::from(waiting)), "/tickets").await;
        assert_eq!(class, RequestClass::Api);
    }

    #[test]
    fn evaluate_reports_only_over_budget_requests() {
        let route = "/checkouts/{reference}/tickets/{id}";
        assert_eq!(
            evaluate(
                &Method::PATCH,
                route,
                classify(route),
                200,
                Duration::from_millis(100)
            ),
            None
        );
        let slow = evaluate(
            &Method::PATCH,
            route,
            classify(route),
            200,
            Duration::from_millis(101),
        )
        .unwrap();
        assert_eq!(slow.route, route);
        assert_eq!(slow.budget, API_BUDGET);
        // An upload gets the larger transfer budget.
        let upload = "/checkouts/{reference}/tickets/{id}/attachments";
        assert_eq!(
            evaluate(
                &Method::POST,
                upload,
                classify(upload),
                201,
                Duration::from_millis(1_500)
            ),
            None
        );
        assert!(
            evaluate(
                &Method::POST,
                upload,
                classify(upload),
                201,
                Duration::from_millis(2_001)
            )
            .is_some()
        );
        // Long-lived streams are never reported.
        assert_eq!(
            evaluate(
                &Method::GET,
                "/ws/poll",
                RequestClass::Streaming,
                200,
                Duration::from_secs(30)
            ),
            None
        );
    }

    #[test]
    fn server_timing_reports_milliseconds() {
        assert_eq!(
            server_timing(Duration::from_micros(12_345)),
            "handler;dur=12.345"
        );
    }

    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Capture {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Capture {
        type Writer = Self;
        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    /// End to end through a real router: a slow handler is logged with its route
    /// template and duration; a fast one and a slow long-poll are not.
    #[tokio::test(flavor = "current_thread")]
    async fn middleware_warns_for_slow_routes_only() {
        let capture = Capture::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(capture.clone())
            .with_ansi(false)
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let app = Router::new()
            .route(
                "/tickets/{id}",
                get(|| async {
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    "slow"
                }),
            )
            .route("/fast", get(|| async { "fast" }))
            .route(
                "/ws/poll",
                get(|| async {
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    "poll"
                }),
            )
            .layer(axum::middleware::from_fn(time_request));
        for uri in ["/fast", "/ws/poll", "/tickets/HS-1"] {
            let response = app
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), 200);
            // Timed routes expose their handler time; streams do not (HS2-ZGBQ5Q).
            let timing = response
                .headers()
                .get("server-timing")
                .map(|value| value.to_str().unwrap().to_string());
            if uri == "/ws/poll" {
                assert_eq!(timing, None);
            } else {
                assert!(timing.unwrap().starts_with("handler;dur="), "{uri}");
            }
        }
        let log = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
        let warnings = log
            .lines()
            .filter(|line| line.contains("slow API request"))
            .collect::<Vec<_>>();
        assert_eq!(warnings.len(), 1, "{log}");
        assert!(warnings[0].contains("route=/tickets/{id}"), "{log}");
        assert!(warnings[0].contains("method=GET"), "{log}");
        assert!(warnings[0].contains("budget_ms=100"), "{log}");
        assert!(
            !warnings[0].contains("HS-1"),
            "concrete ids stay out of logs: {log}"
        );
    }

    /// A response that carries a slot wait is reported with a `queue` timing and a
    /// saturation warning; one without is not (HS2-V3S89Q).
    #[tokio::test(flavor = "current_thread")]
    async fn middleware_reports_offload_slot_waits() {
        let capture = Capture::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(capture.clone())
            .with_ansi(false)
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let app = Router::new()
            .route(
                "/tickets/{id}",
                get(|| async {
                    let mut response = axum::response::IntoResponse::into_response("queued");
                    response.extensions_mut().insert(SlotWait {
                        waited: Duration::from_millis(42),
                        in_use: 256,
                        capacity: 256,
                    });
                    response
                }),
            )
            .route("/tickets", get(|| async { "fast" }))
            .layer(axum::middleware::from_fn(time_request));
        let queued = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/tickets/HS-1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let timing: Vec<_> = queued
            .headers()
            .get_all("server-timing")
            .iter()
            .map(|value| value.to_str().unwrap().to_string())
            .collect();
        assert!(
            timing.iter().any(|entry| entry == "queue;dur=42.000"),
            "{timing:?}"
        );
        let fast = app
            .oneshot(
                Request::builder()
                    .uri("/tickets")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(
            fast.headers()
                .get_all("server-timing")
                .iter()
                .all(|value| !value.to_str().unwrap().starts_with("queue")),
        );
        let log = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
        let warnings = log
            .lines()
            .filter(|line| line.contains("waited for an offload slot"))
            .collect::<Vec<_>>();
        assert_eq!(warnings.len(), 1, "{log}");
        assert!(warnings[0].contains("route=/tickets/{id}"), "{log}");
        assert!(warnings[0].contains("waited_ms=42"), "{log}");
        assert!(warnings[0].contains("in_use=256"), "{log}");
        assert!(!warnings[0].contains("HS-1"), "{log}");
    }
}
