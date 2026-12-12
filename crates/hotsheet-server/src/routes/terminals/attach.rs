//! The live terminal attach WebSocket and its control-frame protocol.

use crate::AppState;
use crate::api_error::ApiError;
use crate::dto::WsParams;
use crate::routes::terminals::replay::{ReplayKind, ReplayOptions, ReplayParams, replay_messages};
use crate::routes::terminals::term_key;
use axum::Extension;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use hotsheet_terminals::{
    PendingOutput, SizeClaimOwner, VIEWER_QUEUE_FRAMES, ViewerFrame, pump_viewer_output,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};

#[derive(Deserialize)]
pub(crate) struct AttachParams {
    #[serde(flatten)]
    ws: WsParams,
    #[serde(flatten)]
    replay: ReplayParams,
}

/// `GET /terminals/{id}/attach?secret=…` — the **live** terminal attach (HS2-XTTTMV): a
/// WebSocket that first replays the scrollback (one binary frame), then streams each new PTY
/// output chunk as a binary frame and forwards any binary/text the viewer sends as PTY input.
/// The socket closes when the terminal's child exits or the viewer disconnects. A terminal that
/// ended (its child exited and its output drained, or it was killed) closes it once, after the
/// last output, with [`TERMINAL_ENDED_CLOSE_CODE`], so the viewer stops reconnecting
/// (HS2-QWT94V); attaching to an exited terminal replays it and then closes the same way.
pub(crate) async fn attach_terminal(
    State(state): State<AppState>,
    peer: Option<Extension<ConnectInfo<std::net::SocketAddr>>>,
    access: Option<Extension<crate::tls::CertificateAccess>>,
    Path(id): Path<String>,
    Query(params): Query<AttachParams>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let replay = ReplayOptions::from(&params.replay);
    let local = access
        .as_ref()
        .is_some_and(|Extension(access)| access.certified())
        || (params
            .ws
            .secret
            .as_ref()
            .map(hotsheet_sync::secret::SecretString::expose)
            == Some(state.secret.expose())
            && state.local_bearer_allowed(peer.map(|info| info.0.0)));
    if !local && crate::routes::remote_auth::session(&state, &headers, true, true).is_err() {
        return (StatusCode::UNAUTHORIZED, "missing or invalid secret").into_response();
    }
    let access = access.map(|Extension(access)| access);
    // Broker mode: the PTY lives in the detached broker. Confirm the terminal exists (clean
    // 404) before upgrading, then bridge the WebSocket to a streaming broker connection
    // (HS2-ERT00F item 4). The size self-heal on disconnect happens broker-side.
    if let Some(tb) = &state.terminal_broker {
        match tb.info(&id).await {
            Ok(Some(_)) => {}
            Ok(None) => {
                return (StatusCode::NOT_FOUND, "no such terminal").into_response();
            }
            Err(e) => {
                return ApiError::terminal_broker(&e).into_response();
            }
        }
        let socket_path = tb.socket.clone();
        let remote = (!local).then_some((state.clone(), headers.clone()));
        return ws.on_upgrade(move |socket| async move {
            if let Some((check, headers)) = remote {
                tokio::select! {
                    () = broker_attach_loop(socket, socket_path, id, state, replay) => {},
                    () = remote_session_ended(check, headers) => {},
                }
            } else {
                // HS2-KY2BV7: an attach writes to the PTY, so it needs a read-write
                // certificate for as long as it lasts.
                crate::tls::until_certificate_ends(
                    access,
                    true,
                    broker_attach_loop(socket, socket_path, id, state, replay),
                )
                .await;
            }
        });
    }
    let Some(term) = state.terminals.get(&term_key(&state, &id)) else {
        return (StatusCode::NOT_FOUND, "no such terminal").into_response();
    };
    let remote = (!local).then_some((state.clone(), headers));
    ws.on_upgrade(move |socket| async move {
        if let Some((check, headers)) = remote {
            tokio::select! {
                () = terminal_attach_loop(socket, term, state, id, replay) => {},
                () = remote_session_ended(check, headers) => {},
            }
        } else {
            // HS2-KY2BV7: as above, a read-write certificate for the whole attach.
            crate::tls::until_certificate_ends(
                access,
                true,
                terminal_attach_loop(socket, term, state, id, replay),
            )
            .await;
        }
    })
}

/// A spawned attach task that is aborted when its owner is dropped. A remote attach races its
/// loop against [`remote_session_ended`]; cancelling the loop must also stop the tasks it
/// spawned, or the detached writer keeps the viewer's socket open and streaming PTY output to a
/// revoked session (HS2-PPHJMZ).
struct AttachTask<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AttachTask<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The viewport size claim an attached viewer holds, released when the attach ends however it
/// ends. A remote attach is cancelled mid-`await` when its session is revoked, so a release
/// written after the loop never runs and the revoked viewer would keep driving the PTY size
/// (HS2-3EDFG2). Dropping the claim lets the size recompute for the remaining viewers.
///
/// Claims are tagged with this connection's [`SizeClaimOwner`], so a late end of an older
/// connection never releases a viewport that reconnected under the same viewer id
/// (HS2-CCNRVW).
struct ViewerSizeClaim {
    term: std::sync::Arc<hotsheet_terminals::Terminal>,
    owner: SizeClaimOwner,
}

impl Drop for ViewerSizeClaim {
    fn drop(&mut self) {
        self.term.release_owner(self.owner, term_now_ms());
    }
}

async fn remote_session_ended(state: AppState, headers: HeaderMap) {
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
    loop {
        interval.tick().await;
        if crate::routes::remote_auth::session(&state, &headers, true, true).is_err() {
            break;
        }
    }
}

fn default_true() -> bool {
    true
}

/// An inbound control message on the terminal WS (a Text frame). Today: a **size claim**
/// (HS2-BD7Q74). Ordinary Text is raw PTY input so a simple client can type over the same
/// socket; malformed JSON carrying the reserved `resize` member is dropped (Binary is input).
#[derive(Deserialize)]
struct TermControl {
    #[serde(default)]
    resize: Option<ResizeClaim>,
    /// A viewer's liveness probe (HS2-51HQ3S), answered with `{"terminal_pong":n}`.
    #[serde(default)]
    terminal_ping: Option<u64>,
}

/// A viewport's leased size claim (HS2-BD7Q74).
#[derive(Deserialize)]
struct ResizeClaim {
    viewer_id: String,
    cols: u16,
    rows: u16,
    #[serde(default)]
    focus: bool,
    #[serde(default = "default_true")]
    visible: bool,
    /// This claim was driven by a genuine user interaction (tap/click/focus/keystroke) rather
    /// than a heartbeat; only interacting claims advance the size-arbiter recency (HS2-3ZBQDG).
    #[serde(default)]
    interacting: bool,
    /// This viewport's emulator can answer the program's terminal queries; a read-only preview
    /// sends `false` so it is never the answerer (HS2-0GZZHV). Older clients are assumed to.
    #[serde(default = "default_true")]
    answers_queries: bool,
}

enum TerminalText<'a> {
    Resize(ResizeClaim),
    Ping(u64),
    InvalidControl,
    Input(&'a str),
}

fn classify_terminal_text(value: &str) -> TerminalText<'_> {
    match serde_json::from_str(value) {
        Ok(TermControl {
            resize: Some(resize),
            ..
        }) => return TerminalText::Resize(resize),
        Ok(TermControl {
            terminal_ping: Some(seq),
            ..
        }) => return TerminalText::Ping(seq),
        _ => {}
    }
    if serde_json::from_str::<serde_json::Value>(value)
        .ok()
        .filter(|json| json.get("resize").is_some() || json.get("terminal_ping").is_some())
        .is_some()
    {
        return TerminalText::InvalidControl;
    }
    TerminalText::Input(value)
}

/// The size the server chose, pushed to every viewer on attach and whenever it changes.
#[derive(Serialize)]
struct SizeMsg<'a> {
    pty_size: PtySizeMsg,
    driven_by: Option<&'a str>,
    /// The one viewer whose emulator answers the program's terminal queries (HS2-0GZZHV).
    answered_by: Option<&'a str>,
    /// `"conpty"` on Windows, so viewers grow rows the way ConPTY repaints (HS2-X4RZA7). Absent
    /// for a Unix PTY.
    #[serde(skip_serializing_if = "Option::is_none")]
    pty_backend: Option<&'static str>,
}
#[derive(Serialize)]
struct PtySizeMsg {
    cols: u16,
    rows: u16,
}

/// The `{pty_size, driven_by, answered_by, pty_backend?}` text frame a viewer receives on attach
/// and on every change of the size or of the query answerer.
fn terminal_size_message(decision: &hotsheet_terminals::Decision) -> Message {
    let msg = SizeMsg {
        pty_size: PtySizeMsg {
            cols: decision.cols,
            rows: decision.rows,
        },
        driven_by: decision.driven_by.as_deref(),
        answered_by: decision.answered_by.as_deref(),
        pty_backend: hotsheet_terminals::PTY_BACKEND,
    };
    // Serializing two integers and optional strings cannot fail.
    Message::Text(serde_json::to_string(&msg).unwrap_or_default().into())
}

/// Sent first on every attach: this server answers `terminal_ping` probes (HS2-51HQ3S). A
/// viewer only sends probes after this frame, so an older server never sees one as PTY input,
/// and a viewer only treats a silent socket as dead once it knows pongs would arrive.
fn terminal_liveness_hello() -> Message {
    Message::Text(r#"{"terminal_liveness":1}"#.into())
}

/// The reply to a viewer's `{"terminal_ping":n}` probe. A half-open socket (a slept laptop, a
/// changed network, a restarted proxy) can stay OPEN in the browser while nothing flows; the
/// missing pong is how the viewer notices and reconnects (HS2-51HQ3S).
fn terminal_pong(seq: u64) -> Message {
    Message::Text(format!(r#"{{"terminal_pong":{seq}}}"#).into())
}

/// Monotonic-ish wall clock in ms for the size arbiter (real millis; the arbiter is
/// deterministic given it).
fn term_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// The WebSocket close code that tells a viewer its terminal ended (HS2-QWT94V): there is
/// nothing to reconnect to, so the viewer keeps what it shows and stops reattaching. Any other
/// close (a server restart, a dropped network) stays reconnectable.
pub(crate) const TERMINAL_ENDED_CLOSE_CODE: u16 = 4000;

/// The close frame for a terminal that ended.
fn terminal_ended_close() -> Message {
    Message::Close(Some(axum::extract::ws::CloseFrame {
        code: TERMINAL_ENDED_CLOSE_CODE,
        reason: "terminal ended".into(),
    }))
}

/// Pongs waiting for the writer. Probes arrive at most every few seconds, so this only fills
/// when the writer is stuck, and then a dropped pong is exactly the right signal.
const CONTROL_QUEUE: usize = 8;

/// One queued frame for a viewer's WebSocket writer.
enum Outbound {
    Frame(ViewerFrame),
    /// The attach's first replay, which the broker path receives after the attach starts, and
    /// its stream position when the broker reports one (HS2-K93QHA).
    Replay {
        data: Vec<u8>,
        position: Option<hotsheet_terminals::StreamPosition>,
    },
    /// The liveness hello, which the broker path sends after its replay-then-size preamble.
    LivenessHello,
    /// The terminal ended after everything queued before it (HS2-QWT94V): the writer closes
    /// the socket with [`TERMINAL_ENDED_CLOSE_CODE`].
    Ended,
}

impl From<ViewerFrame> for Outbound {
    fn from(frame: ViewerFrame) -> Self {
        Self::Frame(frame)
    }
}

/// The WebSocket messages for one queued frame, in order.
async fn outbound_messages(outbound: Outbound, replay: ReplayOptions) -> Vec<Message> {
    match outbound {
        Outbound::Frame(ViewerFrame::Output(data)) => vec![Message::Binary(data.into())],
        Outbound::Replay { data, position } => {
            replay_messages(replay, ReplayKind::Replay, data, position).await
        }
        Outbound::Frame(ViewerFrame::Replace { data, position }) => {
            replay_messages(replay, ReplayKind::Replace, data, position).await
        }
        Outbound::Frame(ViewerFrame::Size(d)) => vec![terminal_size_message(&d)],
        Outbound::LivenessHello => vec![terminal_liveness_hello()],
        Outbound::Ended => vec![terminal_ended_close()],
    }
}

struct DirectPreamble {
    snapshot: hotsheet_terminals::Replay,
    term: std::sync::Arc<hotsheet_terminals::Terminal>,
    written: watch::Sender<bool>,
}

/// Own a viewer's send half (HS2-J52ZJ7): write pongs ahead of queued output, so a liveness
/// probe is never stuck behind a backlog, then queued frames in order. Ends when the output
/// queue closes (the terminal ended; the socket is closed) or a send fails.
async fn write_viewer(
    mut sink: SplitSink<WebSocket, Message>,
    mut frames: mpsc::Receiver<Outbound>,
    mut control: mpsc::Receiver<Message>,
    replay: ReplayOptions,
    preamble: Option<DirectPreamble>,
) {
    if let Some(DirectPreamble {
        snapshot,
        term,
        written,
    }) = preamble
    {
        // The replay (including an empty replay) and the applied size precede the liveness
        // hello and any queued replies. Only the send half waits on this preamble (HS2-KKYBCD).
        for message in replay_messages(
            replay,
            ReplayKind::Replay,
            snapshot.data,
            Some(snapshot.position),
        )
        .await
        {
            if sink.send(message).await.is_err() {
                return;
            }
        }
        if let Some(current) = term.current_size()
            && sink.send(terminal_size_message(&current)).await.is_err()
        {
            return;
        }
        if sink.send(terminal_liveness_hello()).await.is_err() {
            return;
        }
        written.send_replace(true);
    }
    loop {
        let messages = tokio::select! {
            biased;
            Some(message) = control.recv() => vec![message],
            frame = frames.recv() => match frame {
                // The terminal ended: one close with the ended code, and nothing after it.
                Some(Outbound::Ended) => {
                    let _ = sink.send(terminal_ended_close()).await;
                    return;
                }
                Some(frame) => outbound_messages(frame, replay).await,
                None => break,
            },
        };
        for message in messages {
            if sink.send(message).await.is_err() {
                return;
            }
        }
    }
    let _ = sink.close().await;
}

/// Answer a probe through the writer's priority queue. `false` once the writer is gone. A full
/// queue drops the pong: the writer is stuck, and the viewer's missing pong reports that.
fn queue_pong(control: &mpsc::Sender<Message>, seq: u64) -> bool {
    !matches!(
        control.try_send(terminal_pong(seq)),
        Err(mpsc::error::TrySendError::Closed(_))
    )
}

/// Drive one attached viewer: the writer sends the attach preamble (replay, size, liveness
/// hello) and pumped output while this task reads the viewer's input and size claims, so input
/// reaches the PTY even when the viewer is blocked on the initial replay (HS2-KKYBCD).
/// When the attach ends, including a remote attach cancelled by revocation, the viewport's size
/// claim is dropped so the size self-heals (HS2-3EDFG2).
async fn terminal_attach_loop(
    socket: WebSocket,
    term: std::sync::Arc<hotsheet_terminals::Terminal>,
    state: AppState,
    terminal_id: String,
    replay: ReplayOptions,
) {
    // Snapshot and subscribe under one output boundary so concurrent PTY output lands exactly
    // once in either the replay or the live stream (HS2-5W0V9M).
    let (snapshot, rx) = term.subscribe_with_replay();
    let (_, mut notification_rx) = term.subscribe_with_scrollback();
    let size_rx = term.subscribe_size();
    // Declared before the output tasks so it is dropped after them on every exit path,
    // cancellation by revocation included (HS2-3EDFG2).
    let size_claim = ViewerSizeClaim {
        term: term.clone(),
        owner: SizeClaimOwner::next(),
    };

    let (sink, mut inbound) = socket.split();
    let (frames_tx, frames_rx) = mpsc::channel(VIEWER_QUEUE_FRAMES);
    let (control_tx, control_rx) = mpsc::channel(CONTROL_QUEUE);
    let (written, mut output_start) = watch::channel(false);
    let mut notification_start = output_start.clone();
    // The pump returns when the terminal's output ended (or the viewer is gone). Its frames go
    // first, then the end, so the viewer gets every last byte before the ended close
    // (HS2-QWT94V).
    let ended_tx = frames_tx.clone();
    let pump_term = term.clone();
    let pump = AttachTask(tokio::spawn(async move {
        if output_start.wait_for(|written| *written).await.is_err() {
            return;
        }
        pump_viewer_output::<Outbound>(pump_term, rx, size_rx, frames_tx).await;
        let _ = ended_tx.send(Outbound::Ended).await;
    }));
    let notification_pump = AttachTask(tokio::spawn(async move {
        if notification_start
            .wait_for(|written| *written)
            .await
            .is_err()
        {
            return;
        }
        let mut scanner = hotsheet_terminals::OscScanner::new();
        loop {
            match notification_rx.recv().await {
                Ok(bytes) => {
                    for message in scanner.feed(&bytes) {
                        state.publish_terminal_notification(&terminal_id, message);
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    scanner = hotsheet_terminals::OscScanner::new();
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    }));
    let mut writer = AttachTask(tokio::spawn(write_viewer(
        sink,
        frames_rx,
        control_rx,
        replay,
        Some(DirectPreamble {
            snapshot,
            term: term.clone(),
            written,
        }),
    )));

    loop {
        tokio::select! {
            _ = &mut writer.0 => break, // the terminal ended or the viewer stopped accepting output
            message = inbound.next() => match message {
                // An ended terminal's stream is closing: a late claim or keystroke reaches
                // nothing and is never answered (HS2-QWT94V).
                Some(Ok(Message::Binary(_) | Message::Text(_))) if term.output_ended() => {}
                // Input is queued for the terminal's writer thread, so a child that is not
                // reading stdin never parks this worker or stops control frames (HS2-FERD7N).
                // A write to an exited PTY is dropped; the exit is reported separately.
                Some(Ok(Message::Binary(b))) => { let _ = term.queue_input(b.to_vec()).await; }
                Some(Ok(Message::Text(t))) => {
                    match classify_terminal_text(&t) {
                        // A size claim: feed the arbiter (it resizes + broadcasts if the size changed).
                        TerminalText::Resize(r) => {
                            let now = term_now_ms();
                            term.claim_size_owned(
                                hotsheet_terminals::ViewportClaim {
                                    viewer_id: r.viewer_id,
                                    cols: r.cols,
                                    rows: r.rows,
                                    focus: r.focus,
                                    visible: r.visible,
                                    interacting: r.interacting,
                                    answers_queries: r.answers_queries,
                                    activity_at_ms: now,
                                },
                                size_claim.owner,
                                now,
                            );
                        }
                        TerminalText::Ping(seq) => {
                            if !queue_pong(&control_tx, seq) {
                                break;
                            }
                        }
                        // A malformed control frame is never terminal input: dropping it avoids
                        // echoing protocol JSON into the user's shell during transient layout.
                        TerminalText::InvalidControl => {}
                        TerminalText::Input(input) => { let _ = term.queue_input(input.as_bytes().to_vec()).await; }
                    }
                }
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(_)) => {} // ping/pong handled by axum
                Some(Err(_)) => break,
            },
        }
    }
    // Self-heal: stop the output tasks, then drop this viewport's claim so the PTY size
    // recomputes for the rest. The guard does the same when a revocation cancels this loop.
    drop((pump, notification_pump, writer));
    drop(size_claim);
}

/// Forward a broker attach's frames to a viewer's queue (HS2-J52ZJ7). It reads the broker
/// promptly and coalesces output while the viewer is slow; past
/// [`hotsheet_terminals::MAX_COALESCED_BYTES`] it stops reading, so the back-pressure moves to the broker, whose own pump coalesces and
/// resyncs from scrollback. The broker's first scrollback is the attach replay; a later one
/// replaces the viewer's state and supersedes any pending output.
async fn pump_broker_output(
    mut broker: hotsheet_terminals::BrokerStreamReader,
    frames: mpsc::Sender<Outbound>,
    state: AppState,
    terminal_id: String,
) {
    use hotsheet_terminals::StreamOut as S;
    let mut pending = PendingOutput::default();
    let mut received_initial_replay = false;
    let mut liveness_announced = false;
    let mut scanner = hotsheet_terminals::OscScanner::new();
    loop {
        tokio::select! {
            biased;
            permit = frames.reserve(), if !pending.is_empty() => {
                let Ok(permit) = permit else { return };
                if let Some(frame) = pending.take() {
                    permit.send(frame.into());
                }
            }
            frame = broker.next(), if !pending.over_cap() => match frame {
                Ok(Some(S::Scrollback { data, stream, end_offset })) => {
                    scanner = hotsheet_terminals::OscScanner::new();
                    // An older broker reports no position, which disables resume.
                    let position = stream.zip(end_offset).map(|(stream, end_offset)| {
                        hotsheet_terminals::StreamPosition { stream, end_offset }
                    });
                    if received_initial_replay {
                        pending.replace_with(data.into_vec(), position);
                    } else {
                        received_initial_replay = true;
                        // Nothing is pending before the first replay, so this keeps order.
                        let replay = Outbound::Replay { data: data.into_vec(), position };
                        if frames.send(replay).await.is_err() {
                            return;
                        }
                    }
                }
                Ok(Some(S::Output { data })) => {
                    for message in scanner.feed(&data) {
                        state.publish_terminal_notification(&terminal_id, message);
                    }
                    if pending.push(data.into_vec(), &frames).is_err() {
                        return;
                    }
                }
                Ok(Some(S::Size { cols, rows, driven_by, answered_by })) => {
                    let size = ViewerFrame::Size(hotsheet_terminals::Decision { cols, rows, driven_by, answered_by });
                    if pending.flush(&frames).await.is_err() || frames.send(size.into()).await.is_err() {
                        return;
                    }
                    // Announce liveness after the broker's replay-then-size preamble (HS2-51HQ3S).
                    if !liveness_announced {
                        liveness_announced = true;
                        if frames.send(Outbound::LivenessHello).await.is_err() {
                            return;
                        }
                    }
                }
                // The broker ended the stream because the terminal ended (or was already gone):
                // deliver what is pending, then the ended close (HS2-QWT94V).
                Ok(Some(S::NotFound)) | Ok(None) => {
                    if pending.flush(&frames).await.is_ok() {
                        let _ = frames.send(Outbound::Ended).await;
                    }
                    return;
                }
                // The attach failed or the broker connection broke: close without the ended
                // code, so the viewer reconnects.
                Ok(Some(S::Err { .. })) | Err(_) => break,
            },
        }
    }
    let _ = pending.flush(&frames).await;
}

/// Bridge one attached viewer to a terminal that lives in the **detached broker** (HS2-ERT00F
/// item 4): open a streaming broker connection, pump broker output/size frames to the
/// viewer's writer, and forward the viewer's input/size claims to the broker on this task, so
/// input never waits behind output (HS2-J52ZJ7). The broker replays the scrollback as its
/// first frame(s) and drops the size claim when this connection closes, so the size self-heal
/// holds even across a server restart.
async fn broker_attach_loop(
    socket: WebSocket,
    broker_socket: std::path::PathBuf,
    id: String,
    state: AppState,
    replay: ReplayOptions,
) {
    let stream = match hotsheet_terminals::BrokerStream::open(&broker_socket, &id).await {
        Ok(s) => s,
        Err(_) => return, // dropping the socket closes it
    };
    let (broker_out, mut broker_in) = stream.into_split();
    let (sink, mut inbound) = socket.split();
    let (frames_tx, frames_rx) = mpsc::channel(VIEWER_QUEUE_FRAMES);
    let (control_tx, control_rx) = mpsc::channel(CONTROL_QUEUE);
    let pump = AttachTask(tokio::spawn(pump_broker_output(
        broker_out,
        frames_tx,
        state,
        id.clone(),
    )));
    let mut writer = AttachTask(tokio::spawn(write_viewer(
        sink, frames_rx, control_rx, replay, None,
    )));

    loop {
        tokio::select! {
            _ = &mut writer.0 => break, // the terminal ended or the viewer stopped accepting output
            message = inbound.next() => match message {
                Some(Ok(Message::Binary(b))) => {
                    // Base64 once the broker proved it speaks it (HS2-9R751Y).
                    if broker_in.send_input(b.to_vec()).await.is_err() {
                        break;
                    }
                }
                Some(Ok(Message::Text(t))) => {
                    let sent = match classify_terminal_text(&t) {
                        // A size claim forwards as a Resize frame the broker feeds to its arbiter.
                        TerminalText::Resize(r) => {
                            broker_in
                                .send(&hotsheet_terminals::StreamIn::Resize {
                                    viewer_id: r.viewer_id,
                                    cols: r.cols,
                                    rows: r.rows,
                                    focus: r.focus,
                                    visible: r.visible,
                                    interacting: r.interacting,
                                    answers_queries: r.answers_queries,
                                })
                                .await
                        }
                        // The server answers liveness probes itself; the broker never sees them.
                        TerminalText::Ping(seq) => {
                            if !queue_pong(&control_tx, seq) {
                                break;
                            }
                            continue;
                        }
                        TerminalText::InvalidControl => continue,
                        TerminalText::Input(input) => {
                            broker_in.send_input(input.as_bytes().to_vec()).await
                        }
                    };
                    if sent.is_err() {
                        break;
                    }
                }
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(_)) => {} // ping/pong handled by axum
                Some(Err(_)) => break,
            },
        }
    }
    // Ending the pump drops the broker connection, so the broker self-heals the size claim;
    // ending the writer drops the WebSocket to the viewer.
    drop((pump, writer));
}

#[cfg(test)]
mod terminal_text_tests {
    use super::{
        TerminalText, classify_terminal_text, terminal_liveness_hello, terminal_pong,
        terminal_size_message,
    };
    use crate::routes::terminals::replay::terminal_replay_control;
    use axum::extract::ws::Message;

    /// HS2-X4RZA7: a Windows server names ConPTY in every size frame so viewers grow rows the way
    /// its resize repaint does; a Unix server's frame is unchanged.
    #[test]
    fn size_frames_name_the_conpty_backend_only_on_windows() {
        let decision = hotsheet_terminals::Decision {
            cols: 120,
            rows: 50,
            driven_by: Some("viewer".into()),
            answered_by: None,
        };
        let Message::Text(text) = terminal_size_message(&decision) else {
            panic!("a text frame");
        };
        let expected = if cfg!(windows) {
            r#"{"pty_size":{"cols":120,"rows":50},"driven_by":"viewer","answered_by":null,"pty_backend":"conpty"}"#
        } else {
            r#"{"pty_size":{"cols":120,"rows":50},"driven_by":"viewer","answered_by":null}"#
        };
        assert_eq!(text.as_str(), expected);
    }

    #[test]
    fn malformed_resize_controls_are_dropped_instead_of_becoming_pty_input() {
        assert!(matches!(
            classify_terminal_text(r#"{"resize":{"viewer_id":"viewer","cols":null,"rows":null}}"#),
            TerminalText::InvalidControl
        ));
        assert!(matches!(
            classify_terminal_text(r#"{"resize":{"viewer_id":"viewer","cols":80,"rows":24}}"#),
            TerminalText::Resize(_)
        ));
        assert!(matches!(
            classify_terminal_text("echo hello\n"),
            TerminalText::Input("echo hello\n")
        ));
    }

    #[test]
    fn liveness_probes_are_answered_and_never_become_pty_input() {
        assert!(matches!(
            classify_terminal_text(r#"{"terminal_ping":7}"#),
            TerminalText::Ping(7)
        ));
        // A malformed probe is dropped, not typed into the shell.
        assert!(matches!(
            classify_terminal_text(r#"{"terminal_ping":"x"}"#),
            TerminalText::InvalidControl
        ));
        assert!(matches!(
            terminal_pong(7),
            Message::Text(value) if value.as_str() == r#"{"terminal_pong":7}"#
        ));
        assert!(matches!(
            terminal_liveness_hello(),
            Message::Text(value) if value.as_str() == r#"{"terminal_liveness":1}"#
        ));
    }

    #[test]
    fn lag_resync_has_an_explicit_replacement_control() {
        assert!(matches!(
            terminal_replay_control(),
            Message::Text(value) if value.as_str() == r#"{"terminal_replay":"replace"}"#
        ));
    }
}

#[cfg(test)]
mod hs2_9zmc7n_tests {
    use super::AttachParams;
    use axum::extract::Query;
    use axum::http::Uri;

    /// HS2-9ZMC7N: the flattened `?secret=` still decodes to the same string beside the
    /// replay parameters, and an absent one stays `None`.
    #[test]
    fn hs2_9zmc7n_attach_query_secret_still_decodes_through_the_flatten() {
        let uri: Uri = "/terminals/t/attach?secret=syn%2Bthetic&replay_protocol=2"
            .parse()
            .unwrap();
        let Query(params) = Query::<AttachParams>::try_from_uri(&uri).unwrap();
        assert_eq!(
            params.ws.secret.as_ref().map(|s| s.expose()),
            Some("syn+thetic")
        );
        let printed = format!("{:?}", params.ws);
        assert!(!printed.contains("thetic"), "{printed}");

        let uri: Uri = "/terminals/t/attach?replay_protocol=2".parse().unwrap();
        let Query(params) = Query::<AttachParams>::try_from_uri(&uri).unwrap();
        assert!(params.ws.secret.is_none());
    }
}
