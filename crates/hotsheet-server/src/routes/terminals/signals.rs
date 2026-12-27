//! Terminal list/read/write/kill, questions, halts, AI connections, names, and
//! permission resolution.

use crate::api_error::ApiError;
use crate::codex_reply_attempts::{ReplyAttemptError, send_once};
use crate::events::ChangeEvent;
use crate::routes::terminals::{
    TerminalAiConnection, TerminalHalt, TerminalHookSource, TerminalInfo, TerminalQuestion,
    broker_err, broker_info, term_info, term_key,
};
use crate::{AppState, terminal_names};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use hotsheet_aitools::session_push::{PushMessage, SessionPush};
use hotsheet_sync::LockExt;
use hotsheet_ticketing::Settings;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// `GET /terminals` — the live terminals (id, alive, busy).
pub(crate) async fn list_terminals(State(state): State<AppState>) -> Json<Vec<TerminalInfo>> {
    let infos = live_terminal_infos(&state).await;
    // The full list knows exactly which terminals are alive, so a terminal that just closed
    // never stays primary while its registry entry is being removed (HS2-DB2FQ2).
    let live = infos
        .iter()
        .filter(|info| info.alive)
        .map(|info| info.id.clone())
        .collect::<std::collections::HashSet<_>>();
    Json(with_terminal_names(&state, infos, Some(&live)))
}

/// Every live terminal this server reports, before saved names are applied.
pub(crate) async fn live_terminal_infos(state: &AppState) -> Vec<TerminalInfo> {
    try_live_terminal_infos(state).await.unwrap_or_default()
}

/// Unlike the legacy terminal list, callers that report coverage must retain a
/// broker failure as unavailable rather than converting it to zero sessions.
pub(crate) async fn try_live_terminal_infos(state: &AppState) -> Result<Vec<TerminalInfo>, String> {
    let mut infos = if let Some(tb) = &state.terminal_broker {
        match tb.call(hotsheet_terminals::BrokerRequest::List).await {
            Ok(hotsheet_terminals::BrokerResponse::List { terminals }) => {
                terminals.into_iter().map(broker_info).collect()
            }
            Ok(response) => return Err(format!("terminal broker list unavailable: {response:?}")),
            Err(error) => return Err(format!("terminal broker list unavailable: {error}")),
        }
    } else {
        state
            .terminals
            .list()
            .into_iter()
            .filter_map(|key| state.terminals.get(&key).map(|t| term_info(&t, &key.1)))
            .collect::<Vec<_>>()
    };
    // HS2-2AN9C8: a Claude or Codex session's own turn reports are its busy state.
    let turns = state.terminal_hook_turns.lock_or_recover();
    for info in &mut infos {
        turns.overlay(&info.id, &mut info.busy, &mut info.idle_since_ms);
    }
    Ok(infos)
}

/// Apply the project's saved terminal names (HS2-89FPV1). An unreadable settings file leaves
/// every terminal unnamed rather than failing the terminal list.
fn with_terminal_names(
    state: &AppState,
    mut infos: Vec<TerminalInfo>,
    live: Option<&std::collections::HashSet<String>>,
) -> Vec<TerminalInfo> {
    let names = terminal_names::all(&Settings::new(state.store.root())).unwrap_or_default();
    let halts = state.terminal_halts.lock_or_recover().clone();
    let mut questions = state.terminal_questions.lock_or_recover();
    let connections = state.terminal_ai_connections.lock_or_recover().clone();
    let mut last_reports = state.terminal_ai_last_reports.lock_or_recover();
    let mcp = state.mcp_presence.lock_or_recover().clone();
    let roles = crate::routes::feedback_session::feedback_roles(state, live);
    // HS2-6MNMVB: sessions orchestrators started here, so the drawer can offer takeover.
    let hosted =
        hotsheet_ticketing::orchestration::HostedSessionRegistry::new(state.machine_home())
            .running()
            .unwrap_or_default();
    for info in &mut infos {
        info.orchestrator = hosted
            .iter()
            .find(|session| session.session_id == info.id)
            .map(|session| super::TerminalOrchestrator {
                checkout_id: session.checkout_id.clone(),
                operation_id: session.operation_id.clone(),
                project: session.origin.project.clone(),
                owner: session.owner,
                paused: session.paused,
            });
        if !info.alive {
            last_reports.remove(&info.id);
        }
        info.name = names.get(&info.id).cloned();
        info.halt = halts.get(&info.id).cloned();
        info.question = if info.alive {
            questions.get(&info.id).cloned()
        } else {
            questions.remove(&info.id);
            None
        };
        info.ai_connection = info
            .alive
            .then(|| connections.get(&info.id).cloned())
            .flatten();
        info.last_hook_report = last_reports.get(&info.id).cloned();
        info.mcp_connected = info.alive && mcp.terminal_connected(&info.id);
        info.feedback_primary = info.alive && roles.primaries.contains(&info.id);
        info.feedback_primary_chosen = info.feedback_primary && roles.chosen.contains(&info.id);
        info.feedback_eligible = info.alive && roles.eligible.contains(&info.id);
        // HS2-G2X7RT: the hosted answer's `tool_ready`, for the drawer tab.
        info.tool_ready = (info.orchestrator.is_some()
            && info.kind == hotsheet_terminals::TerminalKind::Ai
            && info.tool.as_deref().is_some_and(|tool| {
                hotsheet_orchestration::plugin_reports_start(tool, &state.plugin_dirs)
            }))
        .then(|| {
            hotsheet_orchestration::tool_ready(
                Some(info.alive),
                Some(&hotsheet_orchestration::HostSessionState {
                    session_id: info.id.clone(),
                    busy: info.busy,
                    idle_since_ms: info.idle_since_ms,
                    reported: Some(info.ai_connection.is_some() || info.last_hook_report.is_some()),
                }),
            )
        })
        .flatten();
    }
    infos
}

#[derive(Deserialize)]
pub(crate) struct TerminalQuestionReq {
    question: String,
    tool_use_id: String,
    session_id: Option<String>,
    #[serde(default)]
    questions: serde_json::Value,
}

/// A trusted Claude hook reports the question before the terminal waits for its answer.
pub(crate) async fn ask_terminal_question(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<TerminalQuestionReq>,
) -> Result<StatusCode, ApiError> {
    if !live_terminal_infos(&state)
        .await
        .iter()
        .any(|info| info.id == id)
    {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no such terminal"));
    }
    if body.tool_use_id.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "missing tool_use_id",
        ));
    }
    if state
        .terminal_ai_connections
        .lock_or_recover()
        .get(&id)
        .is_some_and(|connection| {
            connection.session_id.is_some() && connection.session_id != body.session_id
        })
    {
        return Ok(StatusCode::NO_CONTENT);
    }
    if forget_terminal_halt(&state, &id) {
        emit_terminal_halted(&state, &id, None);
    }
    let mut questions = state.terminal_questions.lock_or_recover();
    let same = questions.get(&id).is_some_and(|current| {
        current.tool_use_id == body.tool_use_id && current.session_id == body.session_id
    });
    if !same {
        questions.insert(
            id.clone(),
            TerminalQuestion {
                question: body.question.trim().chars().take(500).collect(),
                tool_use_id: body.tool_use_id,
                questions: body.questions,
                session_id: body.session_id,
                answer: None,
                delivery: None,
                structured_codex_reply: false,
                codex_home: None,
                at: OffsetDateTime::now_utc()
                    .format(&Rfc3339)
                    .unwrap_or_default(),
                agent: None,
            },
        );
    }
    drop(questions);
    if !same {
        emit_terminal_question(&state, &id);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(crate) struct TerminalQuestionIdentity {
    tool_use_id: String,
    session_id: Option<String>,
    /// Hold the poll up to this long for an answer (HS2-6D7454), capped at
    /// [`QUESTION_LONG_POLL_MAX`]. Absent: answer at once, as an older hook expects.
    #[serde(default)]
    wait_ms: Option<u64>,
}

/// The longest a question poll is held (HS2-6D7454).
const QUESTION_LONG_POLL_MAX: std::time::Duration = std::time::Duration::from_secs(25);

#[derive(Deserialize)]
pub(crate) struct TerminalQuestionAnswerReq {
    tool_use_id: String,
    at: String,
    #[serde(default)]
    answers: serde_json::Value,
    /// One answer per question in the order asked (HS2-56T9X6). A Codex prompt may repeat a
    /// title, which the title-keyed `answers` cannot represent; Codex identifies each question
    /// by its position, so this list is authoritative for a Codex question when present.
    #[serde(default)]
    answer_list: Option<Vec<String>>,
    #[serde(default)]
    native: bool,
}

/// The browser may answer only the exact live question in its asking session. A stale
/// notice cannot deliver text to a replacement question or a replacement terminal session.
pub(crate) async fn answer_terminal_question(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<TerminalQuestionAnswerReq>,
) -> Result<StatusCode, ApiError> {
    use hotsheet_aitools::session_push::PushError;
    // HS2-D0QTGB: a Codex answer still has to be queued to its session after the lock is gone.
    let Some((answer, identity)) = record_question_answer(&state, &id, body)? else {
        return Ok(StatusCode::NO_CONTENT);
    };
    let adapter = crate::routes::session_messages::adapter(&state, &id);
    let delivered = match (adapter, identity.session_id.as_deref()) {
        (Some(adapter), Some(session))
            if !session.is_empty() && adapter.session_id().as_deref() == Some(session) =>
        {
            let home = state.machine_home().to_owned();
            let session = session.to_owned();
            let item = identity.tool_use_id.clone();
            let at = identity.at.clone();
            let codex_home = identity.codex_home.clone();
            tokio::task::spawn_blocking(move || {
                if let Some(expected_home) = &codex_home {
                    let queue_home = adapter
                        .queue_home()
                        .and_then(|path| hotsheet_sync::paths::canonicalize(path).ok());
                    if queue_home.as_ref() != Some(expected_home) {
                        return Err(ReplyAttemptError::QueueHomeMismatch);
                    }
                }
                let text = answer.text(&*adapter, &item);
                send_once(&home, codex_home.as_deref(), &session, &item, &at, || {
                    adapter.message(&PushMessage::Prompt { text, banner: None })
                })
            })
            .await
            .unwrap_or_else(|_| {
                Err(ReplyAttemptError::Push(PushError::Unreachable(
                    "queue task interrupted".into(),
                )))
            })
        }
        _ => Err(ReplyAttemptError::Push(PushError::Unsupported(
            "the asking Codex session cannot receive messages".to_owned(),
        ))),
    };
    let uncertain = matches!(
        &delivered,
        Ok(receipt) if !receipt.confirmed
    ) || matches!(
        &delivered,
        Err(ReplyAttemptError::AlreadyAttempted | ReplyAttemptError::Storage(_))
            | Err(ReplyAttemptError::Push(
                PushError::Unreachable(_) | PushError::Held(_) | PushError::Rejected { .. }
            ))
    );
    // HS2-6CQ69H: a queued send can finish after a new question/session takes this terminal.
    // Neither success nor failure may mutate that replacement, even if its item ID is reused.
    let changed = {
        let mut questions = state.terminal_questions.lock_or_recover();
        if let Some(current) = questions.get_mut(&id).filter(|q| identity.matches(q)) {
            if uncertain {
                current.delivery = Some(super::QuestionDelivery::Uncertain);
            } else if delivered.is_ok() {
                questions.remove(&id);
            } else {
                current.answer = None;
                current.delivery = None;
            }
            true
        } else {
            false
        }
    };
    if changed {
        emit_terminal_question(&state, &id);
    }
    match delivered {
        Err(ReplyAttemptError::AlreadyAttempted) => Err(ApiError::new(
            StatusCode::CONFLICT,
            "An answer was already attempted for this question. Check the terminal.",
        )
        .with_code("codex_answer_already_attempted")),
        Err(ReplyAttemptError::Storage(error)) => {
            tracing::warn!(terminal = %id, kind = ?error.kind(), "could not retain Codex reply attempt");
            Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "Could not retain the answer attempt. Check the terminal.",
            )
            .with_code("codex_answer_attempt_unavailable"))
        }
        _ if uncertain => Ok(StatusCode::ACCEPTED),
        Ok(_) => Ok(StatusCode::NO_CONTENT),
        Err(_) => {
            tracing::warn!(terminal = %id, "Codex question answer was refused before delivery");
            Err(ApiError::new(
                StatusCode::BAD_GATEWAY,
                "Could not send the answer to Codex. Answer in the terminal instead.",
            )
            .with_code("question_delivery_refused"))
        }
    }
}

/// Private identity of the question that accepted this send (HS2-6CQ69H).
struct CodexAnswerIdentity {
    session_id: Option<String>,
    codex_home: Option<std::path::PathBuf>,
    tool_use_id: String,
    at: String,
}

impl CodexAnswerIdentity {
    fn matches(&self, question: &TerminalQuestion) -> bool {
        question.session_id == self.session_id
            && question.codex_home == self.codex_home
            && question.tool_use_id == self.tool_use_id
            && question.at == self.at
    }
}

/// Validate and record an answer under the questions lock. `None` when nothing more is needed
/// (a Claude hook polls the answer, or the user answers natively); otherwise the text to queue
/// to a Codex session and its exact question identity (HS2-D0QTGB, HS2-6CQ69H).
fn record_question_answer(
    state: &AppState,
    id: &str,
    body: TerminalQuestionAnswerReq,
) -> Result<Option<(QueuedAnswer, CodexAnswerIdentity)>, ApiError> {
    let mut questions = state.terminal_questions.lock_or_recover();
    let current = questions
        .get_mut(id)
        .filter(|current| current.tool_use_id == body.tool_use_id && current.at == body.at)
        .ok_or_else(|| ApiError::new(StatusCode::CONFLICT, "question is no longer active"))?;
    if current.answer.is_some() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "question already answered",
        ));
    }
    if body.native {
        questions.remove(id);
        drop(questions);
        emit_terminal_question(state, id);
        return Ok(None);
    }
    let expected = current
        .questions
        .as_array()
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "question options unavailable"))?;
    let incomplete = || ApiError::new(StatusCode::BAD_REQUEST, "incomplete question answers");
    let usable = |answer: &str| !answer.trim().is_empty() && answer.len() <= 2000;
    if expected.is_empty() || expected.len() > 4 {
        return Err(incomplete());
    }
    // HS2-56T9X6: a Codex question takes its answers by position when the client sends them,
    // so two questions with the same title keep their own answers. A Claude hook reads the
    // title-keyed object, which stays required and validated as before.
    let ordered = match (&current.agent, &body.answer_list) {
        (Some(_), Some(list)) => {
            if list.len() != expected.len() || !list.iter().all(|answer| usable(answer)) {
                return Err(incomplete());
            }
            list.iter().map(|answer| answer.trim().to_owned()).collect()
        }
        _ => {
            let answers = body.answers.as_object().ok_or_else(|| {
                ApiError::new(StatusCode::BAD_REQUEST, "answers must be an object")
            })?;
            if answers.len() != expected.len() {
                return Err(incomplete());
            }
            expected
                .iter()
                .map(|question| {
                    question
                        .get("question")
                        .and_then(serde_json::Value::as_str)
                        .and_then(|text| answers.get(text))
                        .and_then(serde_json::Value::as_str)
                        .filter(|answer| usable(answer))
                        .map(|answer| answer.trim().to_owned())
                        .ok_or_else(incomplete)
                })
                .collect::<Result<Vec<_>, _>>()?
        }
    };
    // No hook waits on a Codex question; marking it answered first keeps a second submission
    // from queueing it twice.
    let queued = current.agent.is_some().then(|| {
        (
            QueuedAnswer::new(current, expected, &ordered),
            CodexAnswerIdentity {
                session_id: current.session_id.clone(),
                codex_home: current.codex_home.clone(),
                tool_use_id: current.tool_use_id.clone(),
                at: current.at.clone(),
            },
        )
    });
    // A Claude hook polls the title-keyed object; a Codex answer only needs to be marked, so it
    // keeps the positional answers it was delivered with.
    current.answer = Some(if current.agent.is_some() && body.answer_list.is_some() {
        serde_json::json!(ordered)
    } else {
        body.answers
    });
    if queued.is_some() {
        current.delivery = Some(super::QuestionDelivery::Pending);
    }
    drop(questions);
    // A Claude hook's long poll waits for this answer (HS2-6D7454).
    state.terminal_question_changed.notify_waiters();
    if queued.is_some() {
        emit_terminal_question(state, id);
    }
    Ok(queued)
}

/// The answers to queue for a Codex question (HS2-D0QTGB): each question's title with its
/// answer, in the order asked. `answers` holds one trimmed answer per question by position
/// (HS2-56T9X6), so a repeated title keeps its own answer.
struct QueuedAnswer {
    replies: Vec<(String, String)>,
    /// The session takes the tool's structured reply rather than prose.
    structured: bool,
}

impl QueuedAnswer {
    fn new(current: &TerminalQuestion, expected: &[serde_json::Value], answers: &[String]) -> Self {
        let replies = expected
            .iter()
            .zip(answers)
            .map(|(question, answer)| {
                let title = question
                    .get("question")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                (title.to_owned(), answer.clone())
            })
            .collect();
        Self {
            replies,
            structured: current.structured_codex_reply,
        }
    }

    /// The user input for `item_id`: the adapter's structured reply when the session takes
    /// one (HS2-1EWG1G: the adapter formats it, so the host names no tool), else prose.
    fn text(&self, adapter: &dyn SessionPush, item_id: &str) -> String {
        let pairs: Vec<(&str, &str)> = self
            .replies
            .iter()
            .map(|(title, answer)| (title.as_str(), answer.as_str()))
            .collect();
        if self.structured
            && let Some(reply) = adapter.question_reply(item_id, &pairs)
        {
            return reply;
        }
        let mut text = String::from("Answer from Hot Sheet to your question:");
        for (title, answer) in pairs {
            text.push_str(&format!("\n- {title}: {answer}"));
        }
        text
    }
}

/// A question a Codex session asked through `request_user_input_async`, read from its rollout
/// (HS2-D0QTGB). It takes the same shape as a Claude `AskUserQuestion`, so every client shows the
/// existing in-app prompt: one choice per question plus Other for free text.
pub(crate) fn record_codex_question(
    state: &AppState,
    id: &str,
    session_id: &str,
    codex_home: Option<&std::path::Path>,
    asked: hotsheet_aitools::session_follow::AskedQuestion,
) {
    let Ok(at) = asked.at.to_offset(time::UtcOffset::UTC).format(&Rfc3339) else {
        return;
    };
    let questions = asked
        .questions
        .iter()
        .map(|prompt| {
            serde_json::json!({
                "question": prompt.title,
                "options": prompt
                    .options
                    .iter()
                    .map(|label| serde_json::json!({ "label": label }))
                    .collect::<Vec<_>>(),
                "multiSelect": false,
            })
        })
        .collect::<Vec<_>>();
    let changed = {
        let mut current = state.terminal_questions.lock_or_recover();
        if current.get(id).is_some_and(|question| {
            question.tool_use_id == asked.id
                && question.session_id.as_deref() == Some(session_id)
                && question.codex_home.as_deref() == codex_home
                && question.at == at
        }) {
            false
        } else {
            current.insert(
                id.to_owned(),
                TerminalQuestion {
                    question: asked
                        .questions
                        .first()
                        .map(|prompt| prompt.title.clone())
                        .unwrap_or_default(),
                    tool_use_id: asked.id,
                    questions: serde_json::Value::Array(questions),
                    session_id: Some(session_id.to_owned()),
                    answer: None,
                    delivery: None,
                    structured_codex_reply: asked.structured_reply,
                    codex_home: codex_home.map(std::path::Path::to_path_buf),
                    at,
                    agent: Some("codex".to_owned()),
                },
            );
            true
        }
    };
    if changed {
        emit_terminal_question(state, id);
    }
}

/// User input reached a Codex session (typed in the terminal, or an answer Hot Sheet queued), so
/// its asked question is answered or superseded (HS2-D0QTGB). A Claude question is left alone.
pub(crate) fn clear_codex_question_on_input(state: &AppState, id: &str, session_id: &str) {
    let removed = {
        let mut questions = state.terminal_questions.lock_or_recover();
        let codex = questions.get(id).is_some_and(|question| {
            question.agent.is_some() && question.session_id.as_deref() == Some(session_id)
        });
        codex && questions.remove(id).is_some()
    };
    if removed {
        emit_terminal_question(state, id);
    }
}

/// The PreToolUse hook's wait for an answer, without exposing the answer in the terminal
/// snapshot. With `wait_ms` it is a long poll (HS2-6D7454): held until the question is
/// answered, removed or replaced, or the hold runs out, which answers `204` with
/// `X-Hotsheet-Long-Poll` so the hook renews at once. The question identity is the cursor:
/// repeated polls return the same answer until resolution, so a lost reply is replayed.
pub(crate) async fn poll_terminal_question_answer(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<TerminalQuestionIdentity>,
) -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse;
    let hold = query
        .wait_ms
        .map(|ms| std::time::Duration::from_millis(ms).min(QUESTION_LONG_POLL_MAX));
    let deadline = hold.map(|hold| tokio::time::Instant::now() + hold);
    loop {
        // Register for the next change before reading, so a change in between still wakes.
        let changed = state.terminal_question_changed.notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        {
            let questions = state.terminal_questions.lock_or_recover();
            let current = questions
                .get(&id)
                .filter(|current| {
                    current.tool_use_id == query.tool_use_id
                        && current.session_id == query.session_id
                })
                .ok_or_else(|| {
                    ApiError::new(StatusCode::CONFLICT, "question is no longer active")
                })?;
            if let Some(answer) = &current.answer {
                return Ok((
                    StatusCode::OK,
                    Json(serde_json::json!({ "answers": answer })),
                )
                    .into_response());
            }
        }
        let Some(deadline) = deadline else {
            return Ok(StatusCode::NO_CONTENT.into_response());
        };
        if tokio::time::timeout_at(deadline, changed).await.is_err() {
            return Ok((StatusCode::NO_CONTENT, [("x-hotsheet-long-poll", "1")]).into_response());
        }
    }
}

#[derive(Default, Deserialize)]
pub(crate) struct TerminalQuestionClearQuery {
    tool_use_id: Option<String>,
    session_id: Option<String>,
}

pub(crate) async fn resolve_terminal_question(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<TerminalQuestionClearQuery>,
) -> StatusCode {
    if forget_terminal_question_for_session(
        &state,
        &id,
        query.tool_use_id.as_deref(),
        query.session_id.as_deref(),
    ) {
        emit_terminal_question(&state, &id);
    }
    StatusCode::NO_CONTENT
}

fn forget_terminal_question(state: &AppState, id: &str, tool_use_id: Option<&str>) -> bool {
    forget_terminal_question_for_session(state, id, tool_use_id, None)
}

fn forget_terminal_question_for_session(
    state: &AppState,
    id: &str,
    tool_use_id: Option<&str>,
    session_id: Option<&str>,
) -> bool {
    let mut questions = state.terminal_questions.lock_or_recover();
    if tool_use_id.is_some_and(|expected| {
        questions
            .get(id)
            .is_none_or(|current| current.tool_use_id != expected)
    }) {
        return false;
    }
    if session_id.is_some_and(|expected| {
        questions
            .get(id)
            .is_none_or(|current| current.session_id.as_deref() != Some(expected))
    }) {
        return false;
    }
    questions.remove(id).is_some()
}

fn emit_terminal_question(state: &AppState, id: &str) {
    state.terminal_question_changed.notify_waiters();
    state.emit(ChangeEvent {
        live: None,
        cursor: None,
        store: String::new(),
        kind: "terminal_question".into(),
        id: id.to_owned(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
}

/// Body for `POST /terminals/{id}/halt`, sent by the AI tool's hook adapter in that terminal.
#[derive(Deserialize)]
pub(crate) struct TerminalHaltReq {
    #[serde(default)]
    error_type: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    agent: Option<String>,
}

/// `POST /terminals/{id}/halt` — record that the terminal's AI session stopped on an API error
/// (Claude Code's `StopFailure` hook, HS2-HJ4D1H) and announce it with a `terminal_halted` change
/// event (`message` = the error message) so every client marks the tab. Repeating the same report
/// is not re-announced.
pub(crate) async fn halt_terminal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<TerminalHaltReq>,
) -> Result<StatusCode, ApiError> {
    if !live_terminal_infos(&state)
        .await
        .iter()
        .any(|info| info.id == id)
    {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no such terminal"));
    }
    record_terminal_halt(&state, &id, body.error_type, body.message, body.agent);
    Ok(StatusCode::NO_CONTENT)
}

/// Record and announce a halt for terminal `id`: the hook route above, and the Codex rollout
/// watch that sees a turn complete with an error (HS2-CYHAWB).
pub(crate) fn record_terminal_halt(
    state: &AppState,
    id: &str,
    error_type: Option<String>,
    message: Option<String>,
    agent: Option<String>,
) {
    if forget_terminal_question(state, id, None) {
        emit_terminal_question(state, id);
    }
    let clean = |value: Option<String>, fallback: &str| {
        let value = value.unwrap_or_default();
        let value = value.trim();
        let value = if value.is_empty() { fallback } else { value };
        value.chars().take(500).collect::<String>()
    };
    let halt = TerminalHalt {
        error_type: clean(error_type, "unknown"),
        message: clean(message, "The AI session stopped on an error."),
        agent: agent
            .map(|agent| agent.trim().to_owned())
            .filter(|agent| !agent.is_empty()),
        at: OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .unwrap_or_default(),
    };
    let changed = {
        let mut halts = state.terminal_halts.lock_or_recover();
        let same = halts.get(id).is_some_and(|current| {
            current.error_type == halt.error_type && current.message == halt.message
        });
        // Identical reports belong to the same active episode. Clients dedupe prompts by `at`.
        if !same {
            halts.insert(id.to_owned(), halt.clone());
        }
        !same
    };
    if changed {
        // HS2-AHG7HW: a usage or rate limit is also a capacity signal for its tool, and
        // HS2-PFHRS9 for the account the session was started for.
        crate::tool_capacity_signals::record(
            state,
            crate::tool_capacity_signals::attributed(
                state,
                id,
                halt.agent.as_deref().and_then(|tool| {
                    crate::tool_capacity_signals::halt_signal(
                        tool,
                        &halt.error_type,
                        &halt.message,
                        OffsetDateTime::now_utc(),
                    )
                }),
            ),
        );
        emit_terminal_halted(state, id, Some(halt.message));
    }
}

/// Clear terminal `id`'s halt because its Codex session started a new turn (HS2-CYHAWB).
pub(crate) fn clear_terminal_halt_on_resume(state: &AppState, id: &str) {
    if let Some(halt) = take_terminal_halt_if(state, id, None) {
        note_capacity_recovered(state, id, &halt);
        emit_terminal_halted(state, id, None);
    }
}

/// HS2-AHG7HW: a session halted on a usage or rate limit took a new turn, so its tool is
/// no longer known to be limited. Ending or dismissing a halted session proves nothing
/// and records nothing.
fn note_capacity_recovered(state: &AppState, id: &str, halt: &TerminalHalt) {
    if crate::stuck_causes::is_usage_limit(&halt.error_type) {
        crate::tool_capacity_signals::record(
            state,
            crate::tool_capacity_signals::attributed(
                state,
                id,
                halt.agent.as_deref().and_then(|tool| {
                    crate::tool_capacity_signals::recovered_signal(tool, OffsetDateTime::now_utc())
                }),
            ),
        );
    }
}

#[derive(Default, Deserialize)]
pub(crate) struct TerminalHaltClearQuery {
    /// A manual clear applies only to the episode the user saw; hooks omit this to clear on resume.
    at: Option<String>,
}

/// `DELETE /terminals/{id}/halt` — the session resumed or the user cleared its stopped state.
/// An optional `at` makes a manual clear safe if a newer failure arrived meanwhile.
pub(crate) async fn clear_terminal_halt(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<TerminalHaltClearQuery>,
) -> StatusCode {
    if forget_terminal_question(&state, &id, None) {
        emit_terminal_question(&state, &id);
    }
    if let Some(halt) = take_terminal_halt_if(&state, &id, query.at.as_deref()) {
        // A hook's clear (no `at`) is the session resuming; a dated clear is the user
        // dismissing the stopped state, which says nothing about the tool's limit.
        if query.at.is_none() {
            note_capacity_recovered(&state, &id, &halt);
        }
        emit_terminal_halted(&state, &id, None);
    }
    StatusCode::NO_CONTENT
}

fn forget_terminal_halt(state: &AppState, id: &str) -> bool {
    take_terminal_halt_if(state, id, None).is_some()
}

fn take_terminal_halt_if(state: &AppState, id: &str, at: Option<&str>) -> Option<TerminalHalt> {
    let mut halts = state.terminal_halts.lock_or_recover();
    if at.is_some_and(|expected| halts.get(id).is_none_or(|halt| halt.at != expected)) {
        return None;
    }
    halts.remove(id)
}

/// Body for `POST /terminals/{id}/ai-connection`, sent by the AI tool's `SessionStart` hook and
/// reused by an authenticated interactive permission ask.
#[derive(Deserialize)]
pub(crate) struct TerminalAiConnectionReq {
    #[serde(default)]
    pub(crate) agent: Option<String>,
    /// Registered checkout id supplied by an integrated tool or headless hook.
    #[serde(default)]
    pub(crate) checkout_id: Option<String>,
    #[serde(default)]
    pub(crate) session_id: Option<String>,
    /// The Codex session's `CODEX_HOME`, when set (HS2-FKM97G).
    #[serde(default)]
    pub(crate) codex_home: Option<String>,
    #[serde(default)]
    pub(crate) source: TerminalHookSource,
    /// Claude's `CLAUDE_CODE_MESSAGING_SOCKET`, when the session has an inbox (HS2-M15CHN).
    #[serde(default)]
    pub(crate) messaging_socket: Option<String>,
    /// Claude's per-session `CLAUDE_CODE_MESSAGING_TOKEN`; kept in memory only.
    #[serde(default)]
    pub(crate) messaging_token: Option<hotsheet_sync::secret::SecretString>,
    /// The reporting tool's version, for the inbox adapter's version check.
    #[serde(default)]
    pub(crate) tool_version: Option<String>,
}

/// `POST /terminals/{id}/ai-connection` — an AI session in the terminal started with Hot Sheet's
/// hooks active (HS2-EV1XK3), announced with a `terminal_ai_connection` change event (`message` =
/// the agent) so every client shows the tab as connected. Repeating the same agent is not
/// re-announced.
pub(crate) async fn connect_terminal_ai(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<TerminalAiConnectionReq>,
) -> Result<StatusCode, ApiError> {
    let Some(terminal_dir) = live_terminal_infos(&state)
        .await
        .into_iter()
        .find(|info| info.id == id)
        .map(|info| info.cwd)
    else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no such terminal"));
    };
    // A new or resumed AI session in this terminal cannot inherit an earlier session's halt.
    if forget_terminal_halt(&state, &id) {
        emit_terminal_halted(&state, &id, None);
    }
    let agent = body
        .agent
        .map(|agent| agent.trim().chars().take(64).collect::<String>())
        .filter(|agent| !agent.is_empty());
    // Codex's permission hook names no session. Its ask is still the same agent's session, so
    // it keeps the session (and with it the home, inbox, and rollout watch) its SessionStart
    // reported; replacing it with none stopped that session's usage recording (HS2-SSMDQ1).
    // After a server restart no connection exists, but a resumed rollout watch still names
    // the Codex session; the ask reconnects it rather than stopping the watch (HS2-H8BZGY).
    let permission_ask = body.source == TerminalHookSource::PermissionRequest;
    let resumed_codex = (permission_ask && agent.as_deref() == Some("codex"))
        .then(|| super::codex_watch::watched_session(&state, &id))
        .flatten();
    let known_session = permission_ask
        .then(|| {
            state
                .terminal_ai_connections
                .lock_or_recover()
                .get(&id)
                .filter(|previous| previous.agent == agent)
                .and_then(|previous| previous.session_id.clone())
        })
        .flatten()
        .or_else(|| resumed_codex.as_ref().map(|(session, _)| session.clone()));
    // HS2-HSFVHC: only SessionStart names the terminal's session. A permission ask runs inside
    // it, so an ask naming another session (a hook run by hand in the terminal, which inherits
    // its id) never replaces it: that stopped the Codex rollout watch, and with it the session's
    // questions, halts, and usage.
    let continuing = known_session.is_some();
    let session_id = known_session.or_else(|| body.session_id.filter(|id| !id.is_empty()));
    // A Codex question is asynchronous and the turn keeps running, so a permission ask of the
    // same session leaves it open; a new or resumed session cannot inherit it (HS2-HSFVHC).
    if !continuing && forget_terminal_question(&state, &id, None) {
        emit_terminal_question(&state, &id);
    }
    let checkout_id = match body.checkout_id {
        Some(id) => {
            let checkout = state
                .checkout_registry
                .resolve(&id)
                .map_err(|_| ApiError::new(StatusCode::NOT_FOUND, "checkout is not registered"))?;
            if checkout.id != id {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "use a registered checkout id",
                ));
            }
            Some(id)
        }
        None => state
            .terminal_ai_connections
            .lock_or_recover()
            .get(&id)
            .filter(|previous| session_id.is_some() && previous.session_id == session_id)
            .and_then(|previous| previous.checkout_id.clone()),
    };
    // A permission ask does not carry the home; keep the one the same session's SessionStart
    // reported, so messaging and halt detection still reach it (HS2-FKM97G, HS2-CYHAWB).
    let codex_home = body
        .codex_home
        .filter(|home| !home.trim().is_empty())
        .or_else(|| {
            state
                .terminal_ai_connections
                .lock_or_recover()
                .get(&id)
                .filter(|previous| session_id.is_some() && previous.session_id == session_id)
                .and_then(|previous| previous.codex_home.clone())
        })
        .or_else(|| {
            resumed_codex
                .filter(|(session, _)| session_id.as_deref() == Some(session.as_str()))
                .map(|(_, home)| home.to_string_lossy().into_owned())
        });
    // Likewise the Claude inbox (HS2-M15CHN): only SessionStart reports it.
    let claude_inbox = body
        .messaging_socket
        .map(|socket| socket.trim().to_owned())
        .filter(|socket| !socket.is_empty())
        .map(|socket| super::ClaudeInbox {
            socket,
            token: body.messaging_token.filter(|token| !token.is_empty()),
            tool_version: body
                .tool_version
                .map(|version| version.trim().chars().take(32).collect::<String>())
                .filter(|version| !version.is_empty()),
        })
        .or_else(|| {
            state
                .terminal_ai_connections
                .lock_or_recover()
                .get(&id)
                .filter(|previous| session_id.is_some() && previous.session_id == session_id)
                .and_then(|previous| previous.claude_inbox.clone())
        });
    // Usage belongs to the terminal's project, never the server's primary store (HS2-B4EQ87).
    let usage_checkout = checkout_id.clone().or_else(|| {
        terminal_dir.and_then(|dir| {
            super::usage_store::checkout_containing(&state, std::path::Path::new(&dir))
                .map(|checkout| checkout.id)
        })
    });
    let connection = TerminalAiConnection {
        agent: agent.clone(),
        checkout_id,
        usage_checkout,
        at: OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .unwrap_or_default(),
        session_id,
        codex_home,
        claude_inbox,
        source: body.source,
    };
    let started_from_shell = terminal_foreground_command(&state, &id).await == Some(true);
    let reported_at = connection.at.clone();
    state
        .terminal_ai_last_reports
        .lock_or_recover()
        // Report history only; the inbox credential lives on the live connection.
        .insert(
            id.clone(),
            TerminalAiConnection {
                claude_inbox: None,
                ..connection.clone()
            },
        );
    let (watch_session, watch_home, watch_checkout) = (
        connection.session_id.clone(),
        connection.codex_home.clone(),
        connection.usage_checkout.clone(),
    );
    let reported = super::reported_session(&connection);
    let changed = {
        let mut connections = state.terminal_ai_connections.lock_or_recover();
        let previous = connections.insert(id.clone(), connection);
        // HS2-1BK0TS: with no previous connection, a reading can only have come from a Codex
        // watch restored after a restart; it stays only for that same Codex session.
        let restored_kept = || {
            super::codex_watch::watched_binding(&state, &id).is_some_and(|binding| {
                agent.as_deref() == Some(binding.provider)
                    && watch_session.as_deref() == Some(binding.session_id.as_str())
            })
        };
        if previous.as_ref().map_or_else(
            || !restored_kept(),
            |previous| previous.agent != agent || previous.session_id != watch_session,
        ) {
            super::provider_usage::forget(&state, &id);
        }
        previous.is_none_or(|previous| previous.agent != agent)
    };
    // Follow a Codex session's own rollout for failed turns and usage (HS2-CYHAWB).
    super::codex_watch::sync_codex_session_watch(
        &state,
        &id,
        agent.as_deref(),
        watch_session.as_deref(),
        watch_home.as_deref(),
        &reported_at,
        watch_checkout.as_deref(),
    );
    // Make the session reachable by `POST /connections/{id}/message` (HS2-FKM97G).
    crate::routes::session_messages::register_reported(&state, &id, agent.as_deref(), &reported);
    // HS2-2DPGDY: the tool can take messages now; a pending role prompt is retried.
    // HS2-5RYXNN: and a hosted session's tool got past any first-run question, so its
    // checkout's views read whether it is ready again (`orchestration_session`).
    crate::routes::orchestration_sessions::note_session_change(&state, &id);
    state.emit(ChangeEvent {
        live: None,
        cursor: None,
        store: String::new(),
        kind: "terminal_hook_report".into(),
        id: id.clone(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
    if changed {
        emit_terminal_ai_connection(&state, &id, Some(agent.unwrap_or_default()));
    }
    if started_from_shell {
        watch_shell_ai_session_exit(&state, id, reported_at);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Whether a command the user started from the terminal's shell holds its foreground; `None`
/// when the terminal is gone or the platform cannot tell.
async fn terminal_foreground_command(state: &AppState, id: &str) -> Option<bool> {
    if let Some(tb) = &state.terminal_broker {
        // Polled every 500 ms by the shell AI exit watch: never fetch the scrollback (HS2-7RRAA8).
        return match tb.info(id).await {
            Ok(Some(info)) if info.alive => info.foreground_command,
            _ => None,
        };
    }
    let term = state.terminals.get(&term_key(state, id))?;
    term.is_alive()
        .then(|| term.foreground_command_running())
        .flatten()
}

/// An AI session started from the terminal's shell has ended once the shell takes its
/// foreground back, even when its SessionEnd hook never ran (a crash, a killed process, or a
/// failed hook). Clear that connection then, so the tab stops claiming a live session
/// (HS2-Z1W068). The watch ends as soon as a newer report replaces this one or it is cleared.
fn watch_shell_ai_session_exit(state: &AppState, id: String, reported_at: String) {
    let state = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            let current = || {
                state
                    .terminal_ai_connections
                    .lock_or_recover()
                    .get(&id)
                    .is_some_and(|connection| connection.at == reported_at)
            };
            if !current() {
                return;
            }
            match terminal_foreground_command(&state, &id).await {
                Some(true) => continue,
                None => return,
                Some(false) => {}
            }
            let removed = {
                let mut connections = state.terminal_ai_connections.lock_or_recover();
                let matches = connections
                    .get(&id)
                    .is_some_and(|connection| connection.at == reported_at);
                matches && connections.remove(&id).is_some()
            };
            if removed {
                super::codex_watch::stop_codex_session_watch(&state, &id);
                super::forget_hook_turn(&state, &id);
                crate::routes::session_messages::unregister_reported(&state, &id);
                if forget_terminal_halt(&state, &id) {
                    emit_terminal_halted(&state, &id, None);
                }
                if forget_terminal_question(&state, &id, None) {
                    emit_terminal_question(&state, &id);
                }
                emit_terminal_ai_connection(&state, &id, None);
            }
            return;
        }
    });
}

/// `DELETE /terminals/{id}/ai-connection` — the terminal's AI session ended (`SessionEnd`). A
/// terminal that was not connected is a no-op without an event.
pub(crate) async fn disconnect_terminal_ai(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<TerminalAiConnectionEndQuery>,
) -> StatusCode {
    let Some(removed) = forget_terminal_ai_connection_if(&state, &id, query.session_id.as_deref())
    else {
        return StatusCode::NO_CONTENT;
    };
    if forget_terminal_halt(&state, &id) {
        emit_terminal_halted(&state, &id, None);
    }
    if forget_terminal_question(&state, &id, None) {
        emit_terminal_question(&state, &id);
    }
    if removed {
        emit_terminal_ai_connection(&state, &id, None);
    }
    StatusCode::NO_CONTENT
}

#[derive(Default, Deserialize)]
pub(crate) struct TerminalAiConnectionEndQuery {
    session_id: Option<String>,
}

fn forget_terminal_ai_connection(state: &AppState, id: &str) -> bool {
    forget_terminal_ai_connection_if(state, id, None).unwrap_or(false)
}

/// `None` means this end belongs to a different session; `Some(false)` means no report exists.
fn forget_terminal_ai_connection_if(
    state: &AppState,
    id: &str,
    session_id: Option<&str>,
) -> Option<bool> {
    let mut connections = state.terminal_ai_connections.lock_or_recover();
    if session_id.is_some_and(|expected| {
        connections
            .get(id)
            .and_then(|connection| connection.session_id.as_deref())
            != Some(expected)
    }) {
        return None;
    }
    let removed = connections.remove(id).is_some();
    super::provider_usage::forget(state, id);
    drop(connections);
    super::codex_watch::stop_codex_session_watch(state, id);
    super::claude_usage::forget_claude_turn(state, id);
    crate::routes::session_messages::unregister_reported(state, id);
    Some(removed)
}

fn emit_terminal_ai_connection(state: &AppState, id: &str, message: Option<String>) {
    state.emit(ChangeEvent {
        live: None,
        cursor: None,
        store: String::new(),
        kind: "terminal_ai_connection".into(),
        id: id.to_owned(),
        slug: String::new(),
        message,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
}

fn emit_terminal_halted(state: &AppState, id: &str, message: Option<String>) {
    state.emit(ChangeEvent {
        live: None,
        cursor: None,
        store: String::new(),
        kind: "terminal_halted".into(),
        id: id.to_owned(),
        slug: String::new(),
        message,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
}

/// Body for `PUT /terminals/{id}/name`; an absent, null, or blank name clears the rename.
#[derive(Deserialize)]
pub(crate) struct TerminalNameReq {
    #[serde(default)]
    name: Option<String>,
}

/// Response for `PUT /terminals/{id}/name`.
#[derive(Serialize)]
pub(crate) struct TerminalNameResp {
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
}

/// `PUT /terminals/{id}/name` `{name}` — save (or clear) a live terminal's tab name in the
/// project's machine-local settings and announce it with a `terminal_renamed` change event
/// (`id` = terminal id, `message` = the new name, absent when cleared) so every connected
/// client retitles the tab without a reload (HS2-89FPV1).
pub(crate) async fn rename_terminal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<TerminalNameReq>,
) -> Result<Json<TerminalNameResp>, ApiError> {
    let name = terminal_names::normalize(body.name.as_deref())
        .map_err(|message| ApiError::new(StatusCode::BAD_REQUEST, message))?;
    if !live_terminal_infos(&state)
        .await
        .iter()
        .any(|info| info.id == id)
    {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no such terminal"));
    }
    let changed = terminal_names::set(&Settings::new(state.store.root()), &id, name.as_deref())
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    if changed {
        emit_terminal_renamed(&state, &id, name.clone());
    }
    Ok(Json(TerminalNameResp { id, name }))
}

fn emit_terminal_renamed(state: &AppState, id: &str, name: Option<String>) {
    state.emit(ChangeEvent {
        live: None,
        cursor: None,
        store: String::new(),
        kind: "terminal_renamed".into(),
        id: id.to_owned(),
        slug: String::new(),
        message: name,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
}

/// `PUT /terminals/{id}/feedback-primary` (HS2-H3S7YQ): a person chooses this live terminal as
/// its project's feedback-primary session, so proactive feedback with no live claim goes here
/// instead of to the oldest terminal. Only a live terminal whose AI session accepts pushed
/// messages is eligible. The choice lives in memory while the terminal lives; choosing the
/// current choice again is a no-op without an event.
pub(crate) async fn choose_feedback_primary(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<FeedbackPrimaryResp>, ApiError> {
    let live = live_terminal_infos(&state)
        .await
        .into_iter()
        .filter(|info| info.alive)
        .map(|info| info.id)
        .collect::<std::collections::HashSet<_>>();
    if !live.contains(&id) {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no such terminal"));
    }
    let Some(terminal) =
        crate::routes::feedback_session::push_capable_terminals(&state, Some(&live))
            .into_iter()
            .find(|terminal| terminal.id == id)
    else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "this terminal's session cannot receive pushed messages, so it cannot receive \
             feedback notifications",
        )
        .with_code(FEEDBACK_PRIMARY_INELIGIBLE_CODE));
    };
    let previous = state
        .feedback_primary_choices
        .lock_or_recover()
        .insert(terminal.project.clone(), id.clone());
    if previous.as_deref() != Some(id.as_str()) {
        emit_feedback_primary(&state, &id);
    }
    Ok(Json(FeedbackPrimaryResp {
        id,
        project: terminal.project,
        feedback_primary: true,
    }))
}

/// The `code` of the 409 refusing a terminal that cannot receive pushed messages (HS2-H3S7YQ).
pub(crate) const FEEDBACK_PRIMARY_INELIGIBLE_CODE: &str = "feedback_primary_ineligible";

#[derive(Serialize)]
pub(crate) struct FeedbackPrimaryResp {
    id: String,
    /// The checkout root whose feedback-primary session this terminal now is.
    project: String,
    feedback_primary: bool,
}

/// `DELETE /terminals/{id}/feedback-primary` (HS2-H3S7YQ): forget the person's choice, so the
/// derived oldest-terminal rule applies again. Clearing a terminal that is not chosen is a
/// no-op without an event.
pub(crate) async fn clear_feedback_primary(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> StatusCode {
    forget_feedback_primary(&state, &id);
    StatusCode::NO_CONTENT
}

/// Forget a terminal's feedback-primary choice and tell every client, which refetches its
/// terminals to move the primary indicator without polling (HS2-H3S7YQ).
pub(crate) fn forget_feedback_primary(state: &AppState, id: &str) {
    if crate::routes::feedback_session::forget_primary_choice(state, id) {
        emit_feedback_primary(state, id);
    }
}

fn emit_feedback_primary(state: &AppState, id: &str) {
    state.emit(ChangeEvent {
        live: None,
        cursor: None,
        store: String::new(),
        kind: "terminal_feedback_primary".into(),
        id: id.to_owned(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
}

/// A killed terminal's id can be reused by a later terminal, which must not inherit the old
/// tab name.
fn forget_terminal_name(state: &AppState, id: &str) {
    if let Err(error) = terminal_names::set(&Settings::new(state.store.root()), id, None) {
        tracing::warn!(terminal = id, %error, "forgetting terminal name failed");
    }
}

/// A terminal's current scrollback + state (`GET /terminals/{id}`). The scrollback is what a
/// re-attaching viewer replays; it's returned as lossy UTF-8 text.
#[derive(Serialize)]
pub(crate) struct TerminalRead {
    #[serde(flatten)]
    pub(crate) info: TerminalInfo,
    scrollback: String,
}

pub(crate) fn named_terminal_info(state: &AppState, info: TerminalInfo) -> TerminalInfo {
    with_terminal_names(state, vec![info], None)
        .pop()
        .expect("one terminal in, one out")
}

pub(crate) async fn read_terminal(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TerminalRead>, ApiError> {
    if let Some(tb) = &state.terminal_broker {
        let resp = tb
            .call(hotsheet_terminals::BrokerRequest::Read {
                id: id.clone(),
                // A broker older than HS2-9R751Y ignores this and answers with an array.
                bytes: hotsheet_terminals::BytesEncoding::Base64,
            })
            .await
            .map_err(|e| ApiError::terminal_broker(&e))?;
        return match resp {
            hotsheet_terminals::BrokerResponse::Read { info, scrollback } => {
                Ok(Json(TerminalRead {
                    info: named_terminal_info(&state, broker_info(info)),
                    scrollback: String::from_utf8_lossy(&scrollback).into_owned(),
                }))
            }
            other => Err(broker_err(other)),
        };
    }
    let term = state
        .terminals
        .get(&term_key(&state, &id))
        .ok_or_else(|| ApiError::not_found(&id))?;
    Ok(Json(TerminalRead {
        info: named_terminal_info(&state, term_info(&term, &id)),
        scrollback: String::from_utf8_lossy(&term.scrollback()).into_owned(),
    }))
}

/// Body for `POST /terminals/{id}/input`.
#[derive(Deserialize)]
pub(crate) struct TerminalInput {
    /// Bytes to write to the PTY (as text — includes any control chars like `\n`).
    data: String,
}

pub(crate) async fn write_terminal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<TerminalInput>,
) -> Result<StatusCode, ApiError> {
    if let Some(tb) = &state.terminal_broker {
        let resp = tb
            .call(hotsheet_terminals::BrokerRequest::Input {
                id: id.clone(),
                data: body.data.into_bytes(),
            })
            .await
            .map_err(|e| ApiError::terminal_broker(&e))?;
        return match resp {
            hotsheet_terminals::BrokerResponse::Ok => Ok(StatusCode::NO_CONTENT),
            other => Err(broker_err(other)),
        };
    }
    let term = state
        .terminals
        .get(&term_key(&state, &id))
        .ok_or_else(|| ApiError::not_found(&id))?;
    term.write_async(body.data.into_bytes())
        .await
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /terminals/{id}/clear` — clear a terminal for every viewer, like Command-K in macOS
/// Terminal but shared (HS2-HA0Z3A). The replay ring keeps only the cursor's line, so a reload,
/// another client, or a remounted viewport no longer replays the cleared output, and every
/// attached viewer receives a replacement snapshot. The shell is not told. `204` on success,
/// `404` for an unknown terminal, and `501` when the detached broker predates the op (the
/// terminal is unchanged; the caller's own view clear still stands).
pub(crate) async fn clear_terminal(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    if let Some(tb) = &state.terminal_broker {
        let resp = tb
            .call(hotsheet_terminals::BrokerRequest::ClearReplay { id: id.clone() })
            .await
            .map_err(|e| ApiError::terminal_broker(&e))?;
        return match resp {
            hotsheet_terminals::BrokerResponse::Ok => Ok(StatusCode::NO_CONTENT),
            unsupported if unsupported.is_unsupported_request() => {
                Err(ApiError::terminal_broker_unsupported(
                    "the running terminal broker predates the shared clear; it applies after the \
                     broker restarts",
                ))
            }
            other => Err(broker_err(other)),
        };
    }
    let term = state
        .terminals
        .get(&term_key(&state, &id))
        .ok_or_else(|| ApiError::not_found(&id))?;
    term.clear_replay();
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn kill_terminal(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    if let Some(tb) = &state.terminal_broker {
        let resp = tb
            .call(hotsheet_terminals::BrokerRequest::Kill { id: id.clone() })
            .await
            .map_err(|e| ApiError::terminal_broker(&e))?;
        return match resp {
            hotsheet_terminals::BrokerResponse::Ok
            | hotsheet_terminals::BrokerResponse::NotFound => {
                forget_terminal_name(&state, &id);
                forget_feedback_primary(&state, &id);
                if forget_terminal_halt(&state, &id) {
                    emit_terminal_halted(&state, &id, None);
                }
                if forget_terminal_question(&state, &id, None) {
                    emit_terminal_question(&state, &id);
                }
                forget_terminal_ai_connection(&state, &id);
                state.terminal_ai_last_reports.lock_or_recover().remove(&id);
                // HS2-95SWQ4: an orchestrator's scheduler learns its session is gone.
                crate::routes::orchestration_sessions::note_session_change(&state, &id);
                Ok(StatusCode::NO_CONTENT)
            }
            other => Err(broker_err(other)),
        };
    }
    // On Windows the kill waits for the child to exit, so the 204 means its working directory is
    // released (HS2-Q7YWC2); that wait runs off the async workers.
    let (terminals, key) = (state.terminals.clone(), term_key(&state, &id));
    tokio::task::spawn_blocking(move || terminals.kill(&key))
        .await
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    forget_terminal_name(&state, &id);
    forget_feedback_primary(&state, &id);
    if forget_terminal_halt(&state, &id) {
        emit_terminal_halted(&state, &id, None);
    }
    if forget_terminal_question(&state, &id, None) {
        emit_terminal_question(&state, &id);
    }
    forget_terminal_ai_connection(&state, &id);
    state.terminal_ai_last_reports.lock_or_recover().remove(&id);
    // HS2-95SWQ4: an orchestrator's scheduler learns its session is gone.
    crate::routes::orchestration_sessions::note_session_change(&state, &id);
    Ok(StatusCode::NO_CONTENT)
}

/// Body for `POST /permissions/{id}`: the human's answer.
#[derive(Deserialize)]
pub(crate) struct PermissionAnswer {
    decision: hotsheet_aitools::PermissionDecision,
    /// `once` | `chat` | `session` | `always` (default `once`). `chat` remembers the answer
    /// for the raising connection only, in memory (HS2-JNHAYB).
    #[serde(default = "default_scope")]
    scope: hotsheet_aitools::PermissionScope,
    /// Optional user-selected category for a remembered Bash answer. Free text is rejected.
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    pattern: Option<hotsheet_aitools::PermissionPattern>,
    /// Keep the original request available for a reviewed Always rule after Allow Once.
    #[serde(default)]
    continue_review: bool,
}

fn default_scope() -> hotsheet_aitools::PermissionScope {
    hotsheet_aitools::PermissionScope::Once
}

/// The ack a resolve returns: who it was routed back to + the decision applied.
#[derive(Serialize)]
pub(crate) struct PermissionResolved {
    connection: String,
    decision: hotsheet_aitools::PermissionDecision,
    /// Whether an `Always` rule was persisted durably.
    persisted: bool,
    /// Other pending ids the remembered answer resolved too (HS2-JNHAYB).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    also_resolved: Vec<u64>,
}

/// `POST /permissions/{id}` `{decision, scope}` — answer a pending request. Wakes the
/// blocked tool, and on `always` persists the rule so the answer survives a restart. 404
/// if the id isn't pending (already answered / never existed).
pub(crate) async fn resolve_permission(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Json(body): Json<PermissionAnswer>,
) -> Result<Json<PermissionResolved>, ApiError> {
    // HS2-K99RB5: a project-open setup refresh request has no waiter either; allowing it
    // applies the refresh it showed.
    if let Some(request) =
        crate::routes::setup_refresh_permissions::pending_setup_refresh(&state, id)
    {
        if body.description.is_some() || body.pattern.is_some() {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "an AI tool setup refresh has no rule to review",
            ));
        }
        let connection = crate::routes::setup_refresh_permissions::resolve(
            &state,
            request,
            body.decision,
            body.scope,
            body.continue_review,
        )
        .await?;
        return Ok(Json(PermissionResolved {
            connection,
            decision: body.decision,
            persisted: false,
            also_resolved: Vec::new(),
        }));
    }
    // HS2-XHQ1EH: an orchestrator request has no waiter and no bridge rule; its answer
    // goes to the orchestration runtime.
    if let Some(request) =
        crate::routes::orchestration_permissions::pending_orchestrator(&state, id)
    {
        if body.description.is_some() || body.pattern.is_some() {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "an orchestrator request has no rule to review",
            ));
        }
        let (connection, persisted, also_resolved) =
            crate::routes::orchestration_permissions::resolve(
                &state,
                request,
                body.decision,
                body.scope,
                body.continue_review,
            )
            .await?;
        return Ok(Json(PermissionResolved {
            connection,
            decision: body.decision,
            persisted,
            also_resolved,
        }));
    }
    if body.continue_review
        && (body.decision != hotsheet_aitools::PermissionDecision::Allow
            || body.scope != hotsheet_aitools::PermissionScope::Once)
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "rule review continuation requires Allow Once",
        ));
    }
    let review_request = body
        .continue_review
        .then(|| {
            state
                .permissions
                .pending()
                .into_iter()
                .find(|request| request.id == id)
        })
        .flatten();
    if let Some(description) = body.description.as_deref() {
        let matching_bash_request = state
            .permissions
            .pending()
            .iter()
            .any(|request| request.id == id && request.tool.eq_ignore_ascii_case("bash"));
        if body.scope == hotsheet_aitools::PermissionScope::Once
            || !matching_bash_request
            || !hotsheet_aitools::valid_user_bash_description(description)
        {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "choose a recognized Bash description for a remembered answer",
            ));
        }
    }
    let event_decision = match body.decision {
        hotsheet_aitools::PermissionDecision::Allow => "allow",
        hotsheet_aitools::PermissionDecision::Deny => "deny",
    };
    let event_scope = match body.scope {
        hotsheet_aitools::PermissionScope::Once => "once",
        hotsheet_aitools::PermissionScope::Chat => "chat",
        hotsheet_aitools::PermissionScope::Session => "session",
        hotsheet_aitools::PermissionScope::Always => "always",
    };
    let persisted = body.scope == hotsheet_aitools::PermissionScope::Always;
    let resolved = if persisted {
        let project = state
            .permissions
            .pending()
            .iter()
            .find(|request| request.id == id)
            .map(|request| request.project.clone())
            .ok_or_else(|| {
                ApiError::new(StatusCode::NOT_FOUND, format!("no pending request {id}"))
            })?;
        if !project.starts_with("checkout:")
            && state
                .permission_rules_loading
                .load(std::sync::atomic::Ordering::Acquire)
        {
            return Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "permission-rule store still loading",
            ));
        }
        let path = state
            .permission_rule_paths
            .lock_or_recover()
            .get(&project)
            .cloned()
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "permission-rule store unavailable",
                )
            })?;
        state
            .permissions
            .resolve_persisted_with_pattern(
                id,
                body.decision,
                body.description.as_deref(),
                body.pattern,
                &path,
            )
            .map_err(|error| {
                tracing::warn!(%error, "permission-rule persistence failed");
                if error.kind() == std::io::ErrorKind::InvalidInput {
                    return ApiError::new(StatusCode::BAD_REQUEST, error.to_string());
                }
                ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "permission-rule store unavailable",
                )
            })?
            .ok_or_else(|| {
                ApiError::new(StatusCode::NOT_FOUND, format!("no pending request {id}"))
            })?
    } else {
        state
            .permissions
            .resolve_with_reviewed_pattern(
                id,
                body.decision,
                body.scope,
                body.description.as_deref(),
                body.pattern,
            )
            .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?
            .ok_or_else(|| {
                ApiError::new(StatusCode::NOT_FOUND, format!("no pending request {id}"))
            })?
    };
    if let Some(request) = review_request {
        let mut continuations = state.permission_rule_continuations.lock_or_recover();
        let now = std::time::Instant::now();
        continuations.retain(|_, (_, created)| {
            now.duration_since(*created) < std::time::Duration::from_secs(3600)
        });
        if continuations.len() >= 64
            && let Some(oldest) = continuations
                .iter()
                .min_by_key(|(_, (_, created))| *created)
                .map(|(id, _)| *id)
        {
            continuations.remove(&oldest);
        }
        continuations.insert(id, (request, now));
    }
    // Resolution can happen through another client or transport. Publish a replayable
    // nudge so every notification inbox reconciles the now-absent request into history.
    state.emit(ChangeEvent {
        live: None,
        cursor: None,
        store: resolved.project.clone(),
        kind: "permission_resolved".to_string(),
        id: id.to_string(),
        slug: String::new(),
        message: Some(format!("{event_decision}:{event_scope}")),
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
    // A chat, session, or always answer is now a remembered rule: other clients' Settings →
    // Permissions lists follow it without polling (HS2-KYK1S7).
    if body.scope != hotsheet_aitools::PermissionScope::Once {
        emit_permission_rules_changed(&state, &resolved.project);
    }
    // Identical asks the new rule answered resolve the same way (HS2-JNHAYB); each gets its
    // own nudge so every client records it with the decision instead of as external.
    for cascaded in &resolved.cascaded {
        let decision = match cascaded.decision {
            hotsheet_aitools::PermissionDecision::Allow => "allow",
            hotsheet_aitools::PermissionDecision::Deny => "deny",
        };
        state.emit(ChangeEvent {
            live: None,
            cursor: None,
            store: cascaded.project.clone(),
            kind: "permission_resolved".to_string(),
            id: cascaded.id.to_string(),
            slug: String::new(),
            message: Some(format!("{decision}:{event_scope}")),
            activity: None,
            assignment: None,
            turn: None,
            milestone: None,
        });
    }
    Ok(Json(PermissionResolved {
        connection: resolved.connection,
        decision: resolved.decision,
        persisted,
        also_resolved: resolved
            .cascaded
            .iter()
            .map(|cascaded| cascaded.id)
            .collect(),
    }))
}

#[derive(Deserialize)]
pub(crate) struct RememberAfterAllow {
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    pattern: Option<hotsheet_aitools::PermissionPattern>,
}

/// Finish a reviewed Always rule after the original request was allowed once.
pub(crate) async fn remember_permission_after_allow(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Json(body): Json<RememberAfterAllow>,
) -> Result<StatusCode, ApiError> {
    let mut continuations = state.permission_rule_continuations.lock_or_recover();
    let now = std::time::Instant::now();
    continuations.retain(|_, (_, created)| {
        now.duration_since(*created) < std::time::Duration::from_secs(3600)
    });
    let request = continuations
        .get(&id)
        .map(|(request, _)| request.clone())
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "no active permission rule review"))?;
    if !request.project.starts_with("checkout:")
        && state
            .permission_rules_loading
            .load(std::sync::atomic::Ordering::Acquire)
    {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "permission-rule store still loading",
        ));
    }
    if let Some(description) = body.description.as_deref()
        && (!request.tool.eq_ignore_ascii_case("bash")
            || !hotsheet_aitools::valid_user_bash_description(description))
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "choose a recognized Bash description for a remembered answer",
        ));
    }
    let path = state
        .permission_rule_paths
        .lock_or_recover()
        .get(&request.project)
        .cloned()
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "permission-rule store unavailable",
            )
        })?;
    let cascaded = state
        .permissions
        .remember_allowed_request(&request, body.description.as_deref(), body.pattern, &path)
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::InvalidInput {
                ApiError::new(StatusCode::BAD_REQUEST, error.to_string())
            } else {
                ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "permission-rule store unavailable",
                )
            }
        })?;
    continuations.remove(&id);
    drop(continuations);
    emit_permission_rules_changed(&state, &request.project);
    for answered in cascaded {
        state.emit(ChangeEvent {
            live: None,
            cursor: None,
            store: answered.project,
            kind: "permission_resolved".to_string(),
            id: answered.id.to_string(),
            slug: String::new(),
            message: Some("allow:always".to_string()),
            activity: None,
            assignment: None,
            turn: None,
            milestone: None,
        });
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Publish a replayable `permission_rules_changed` nudge for `project` (HS2-KYK1S7): a rule
/// was remembered or forgotten, so every client showing that project's remembered answers
/// refetches them once.
pub(crate) fn emit_permission_rules_changed(state: &AppState, project: &str) {
    state.emit(ChangeEvent {
        live: None,
        cursor: None,
        store: project.to_string(),
        kind: "permission_rules_changed".to_string(),
        id: String::new(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
}

/// `GET /permissions/rules` — every remembered answer (HS2-JNHAYB): chat rules (this server
/// run, one connection), session rules, and durable `always` rules, for Settings to list and
/// revoke. Durable rules are also seeded under the legacy empty project; those duplicates
/// are omitted.
pub(crate) async fn list_permission_rules(
    State(state): State<AppState>,
    Query(query): Query<PermissionRulesQuery>,
) -> Result<Json<Vec<hotsheet_aitools::PermissionRuleInfo>>, ApiError> {
    // HS2-4K43DK: the orchestrator's rules live in its own ledger, so they stay listed
    // (and forgettable) while the AI permission vault is locked or still loading, when
    // the full list below answers 503.
    match query.source.as_deref() {
        None => {}
        Some("orchestrator") => {
            return Ok(Json(
                crate::routes::orchestration_permissions::rules(&state).await,
            ));
        }
        Some(_) => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "source must be orchestrator",
            ));
        }
    }
    let mut rules = bridge_permission_rules(&state)?;
    // HS2-XHQ1EH: remembered orchestrator rules are listed with the other rules.
    rules.extend(crate::routes::orchestration_permissions::rules(&state).await);
    Ok(Json(rules))
}

/// `GET /permissions/rules?source=orchestrator` lists only the orchestrator's rules.
#[derive(Deserialize)]
pub(crate) struct PermissionRulesQuery {
    #[serde(default)]
    source: Option<String>,
}

fn bridge_permission_rules(
    state: &AppState,
) -> Result<Vec<hotsheet_aitools::PermissionRuleInfo>, ApiError> {
    let state = state.clone();
    if state
        .permission_rules_loading
        .load(std::sync::atomic::Ordering::Acquire)
    {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "permission-rule store still loading",
        ));
    }
    for checkout in state.checkout_registry.list().unwrap_or_default() {
        state.register_checkout_permission_rules(&checkout.permission_identity());
    }
    let mut legacy_unavailable = false;
    if state.permissions.durable_rules_locked() {
        let path = state
            .permission_rule_paths
            .lock_or_recover()
            .get("")
            .cloned();
        let restored = path
            .filter(|path| path.is_file())
            .and_then(|path| hotsheet_aitools::load_permission_rules_with_key(&path).ok());
        if let Some((key, stored)) = restored {
            let project = state.store.root().display().to_string();
            let mut rules = stored.clone();
            for rule in &mut rules {
                rule.project.clear();
            }
            rules.extend(stored.into_iter().map(|mut rule| {
                rule.project = project.clone();
                rule
            }));
            state.permissions.restore_durable_rules_with_key(key, rules);
            emit_permission_rules_changed(&state, &project);
        } else {
            state.permissions.drop_legacy_durable_rules();
            legacy_unavailable = true;
        }
    }
    if let Some(path) = state
        .permission_rule_paths
        .lock_or_recover()
        .get("")
        .cloned()
    {
        let has_durable_rules = state
            .permissions
            .rules()
            .iter()
            .any(|rule| rule.scope == hotsheet_aitools::PermissionScope::Always);
        if (has_durable_rules && !path.is_file())
            || hotsheet_aitools::permission_rules_health(&path).is_err()
        {
            state.permissions.drop_legacy_durable_rules();
            legacy_unavailable = true;
        }
    }
    if legacy_unavailable {
        let checkout_paths = state
            .permission_rule_paths
            .lock_or_recover()
            .iter()
            .filter(|(project, _)| project.starts_with("checkout:"))
            .map(|(_, path)| path.clone())
            .collect::<Vec<_>>();
        let healthy_checkout = checkout_paths
            .iter()
            .any(|path| path.is_file() && hotsheet_aitools::permission_rules_health(path).is_ok());
        if !healthy_checkout {
            return Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "permission-rule store locked or unavailable",
            ));
        }
    }
    Ok(state
        .permissions
        .rules()
        .into_iter()
        .filter(|rule| !rule.project.is_empty())
        .collect())
}

/// Body for `DELETE /permissions/rules`: the exact remembered slot to forget.
#[derive(Deserialize)]
pub(crate) struct RevokePermissionRule {
    project: String,
    #[serde(default)]
    connection: Option<String>,
    tool: String,
    action: String,
}

/// Body for `PATCH /permissions/rules`: change one exact slot's decision or its
/// project-wide session/always lifetime.
#[derive(Deserialize)]
pub(crate) struct UpdatePermissionRule {
    project: String,
    #[serde(default)]
    connection: Option<String>,
    tool: String,
    action: String,
    #[serde(default)]
    decision: Option<hotsheet_aitools::PermissionDecision>,
    #[serde(default)]
    scope: Option<hotsheet_aitools::PermissionScope>,
    /// Present when the user replaces the match expression; `"exact"` restores exact matching.
    #[serde(default)]
    pattern: Option<PermissionPatternChange>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum PermissionPatternChange {
    Exact(String),
    Pattern(hotsheet_aitools::PermissionPattern),
}

pub(crate) async fn update_permission_rule(
    State(state): State<AppState>,
    Json(body): Json<UpdatePermissionRule>,
) -> Result<StatusCode, ApiError> {
    // HS2-XHQ1EH: a remembered orchestrator rule is kept or forgotten, nothing else.
    if body.tool == hotsheet_aitools::ORCHESTRATOR_TOOL && body.action.starts_with("orchestrator:")
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "an orchestrator rule can only be forgotten",
        ));
    }
    if state
        .permission_rules_loading
        .load(std::sync::atomic::Ordering::Acquire)
    {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "permission-rule store still loading",
        ));
    }
    let (path, mirror_legacy) = {
        let paths = state.permission_rule_paths.lock_or_recover();
        let path = paths.get(&body.project).cloned();
        let mirror_legacy = path
            .as_ref()
            .is_some_and(|path| paths.get("") == Some(path));
        (path, mirror_legacy)
    };
    let updated = match (body.decision, body.scope) {
        (None, None) if body.pattern.is_some() => {
            let pattern = match body.pattern {
                Some(PermissionPatternChange::Exact(value)) if value == "exact" => None,
                Some(PermissionPatternChange::Pattern(pattern)) => Some(pattern),
                _ => {
                    return Err(ApiError::new(
                        StatusCode::BAD_REQUEST,
                        "invalid permission pattern",
                    ));
                }
            };
            state.permissions.update_pattern(
                &body.project,
                body.connection.as_deref(),
                &body.tool,
                &body.action,
                pattern,
                path.as_deref(),
            )
        }
        (Some(decision), None) if body.pattern.is_none() => state.permissions.update_decision(
            &body.project,
            body.connection.as_deref(),
            &body.tool,
            &body.action,
            decision,
            path.as_deref(),
        ),
        (None, Some(hotsheet_aitools::PermissionScope::Session)) if body.pattern.is_none() => {
            state.permissions.update_scope(
                &body.project,
                body.connection.as_deref(),
                &body.tool,
                &body.action,
                false,
                path.as_deref().map(|path| (path, mirror_legacy)),
            )
        }
        (None, Some(hotsheet_aitools::PermissionScope::Always)) if body.pattern.is_none() => {
            state.permissions.update_scope(
                &body.project,
                body.connection.as_deref(),
                &body.tool,
                &body.action,
                true,
                path.as_deref().map(|path| (path, mirror_legacy)),
            )
        }
        _ => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "change one decision or lifetime",
            ));
        }
    }
    .map_err(|error| {
        let status = if error.kind() == std::io::ErrorKind::InvalidInput {
            StatusCode::BAD_REQUEST
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        };
        ApiError::new(
            status,
            if status == StatusCode::BAD_REQUEST {
                "invalid permission rule change"
            } else {
                "permission-rule store locked or unavailable"
            },
        )
    })?;
    updated.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "no such remembered rule"))?;
    emit_permission_rules_changed(&state, &body.project);
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /permissions/rules` — forget one remembered answer (HS2-JNHAYB). A durable rule
/// is also removed from the store's rule file so it does not return after a restart. 404
/// when no such rule is remembered.
pub(crate) async fn revoke_permission_rule(
    State(state): State<AppState>,
    Json(body): Json<RevokePermissionRule>,
) -> Result<StatusCode, ApiError> {
    // HS2-XHQ1EH: the orchestration runtime stores orchestrator rules.
    if body.tool == hotsheet_aitools::ORCHESTRATOR_TOOL && body.action.starts_with("orchestrator:")
    {
        crate::routes::orchestration_permissions::forget(&state, &body.project, &body.action)
            .await?;
        return Ok(StatusCode::NO_CONTENT);
    }
    if state
        .permission_rules_loading
        .load(std::sync::atomic::Ordering::Acquire)
    {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "permission-rule store still loading",
        ));
    }
    let path = state
        .permission_rule_paths
        .lock_or_recover()
        .get(&body.project)
        .cloned();
    state
        .permissions
        .revoke_with_storage(
            &body.project,
            body.connection.as_deref(),
            &body.tool,
            &body.action,
            path.as_deref(),
        )
        .map_err(|_| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "permission-rule store locked or unavailable",
            )
        })?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "no such remembered rule"))?;
    emit_permission_rules_changed(&state, &body.project);
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod codex_question_tests {
    //! HS2-D0QTGB: Codex questions read from a rollout, answered in the app or the terminal.
    use super::*;
    use hotsheet_ai_drive::codex_rollout_watch::{AskedPrompt, AskedQuestion};
    use hotsheet_aitools::session_push::{PushError, PushMessage, PushReceipt, SessionPush};
    use std::sync::{Arc, Mutex};

    struct FakePush {
        sent: Arc<Mutex<Vec<String>>>,
        fail: bool,
        session: Option<String>,
        home: Option<std::path::PathBuf>,
    }

    impl SessionPush for FakePush {
        fn mechanism(&self) -> &'static str {
            "codex-queue"
        }
        fn session_id(&self) -> Option<String> {
            self.session.clone()
        }
        fn queue_home(&self) -> Option<std::path::PathBuf> {
            self.home.clone()
        }
        fn question_reply(&self, item_id: &str, answers: &[(&str, &str)]) -> Option<String> {
            // The real Codex queue's format (HS2-1EWG1G: the adapter now owns it).
            hotsheet_ai_drive::session_push::codex_question_reply(item_id, answers.iter().copied())
        }
        fn message(&self, message: &PushMessage) -> Result<PushReceipt, PushError> {
            if self.fail {
                return Err(PushError::NotStarted("synthetic".into()));
            }
            if let PushMessage::Prompt { text, .. } = message {
                self.sent.lock().unwrap().push(text.clone());
            }
            Ok(PushReceipt {
                mechanism: "codex-queue",
                session_id: None,
                confirmed: true,
            })
        }
    }

    fn state(root: &std::path::Path) -> AppState {
        AppState::new(
            hotsheet_ticketing::FsStore::init(
                root.join("s.hs2"),
                &hotsheet_ticketing::StoreMetadata::new("HS"),
            )
            .unwrap(),
            "secret".into(),
        )
        .unwrap()
        .with_machine_home(root.join("home"))
    }

    fn asked(id: &str) -> AskedQuestion {
        AskedQuestion {
            id: id.into(),
            at: OffsetDateTime::UNIX_EPOCH,
            structured_reply: false,
            questions: vec![
                AskedPrompt {
                    title: "Synthetic choice?".into(),
                    options: vec!["Alpha".into(), "Beta".into()],
                },
                AskedPrompt {
                    title: "Synthetic detail?".into(),
                    options: vec![],
                },
            ],
        }
    }

    fn push(state: &AppState, terminal: &str, fail: bool) -> Arc<Mutex<Vec<String>>> {
        push_in_home(state, terminal, fail, None)
    }

    fn push_in_home(
        state: &AppState,
        terminal: &str,
        fail: bool,
        home: Option<std::path::PathBuf>,
    ) -> Arc<Mutex<Vec<String>>> {
        let sent = Arc::new(Mutex::new(Vec::new()));
        state.session_pushes.lock_or_recover().insert(
            terminal.into(),
            Arc::new(FakePush {
                sent: sent.clone(),
                fail,
                session: Some("session-1".into()),
                home,
            }),
        );
        sent
    }

    fn current(state: &AppState, terminal: &str) -> Option<TerminalQuestion> {
        state
            .terminal_questions
            .lock_or_recover()
            .get(terminal)
            .cloned()
    }

    async fn answer(
        state: &AppState,
        terminal: &str,
        question: &TerminalQuestion,
        answers: serde_json::Value,
        native: bool,
    ) -> Result<StatusCode, ApiError> {
        answer_terminal_question(
            State(state.clone()),
            Path(terminal.to_owned()),
            Json(TerminalQuestionAnswerReq {
                tool_use_id: question.tool_use_id.clone(),
                at: question.at.clone(),
                answers,
                answer_list: None,
                native,
            }),
        )
        .await
    }

    /// An in-app answer with the positional list a current client sends (HS2-56T9X6).
    async fn answer_list(
        state: &AppState,
        terminal: &str,
        question: &TerminalQuestion,
        answers: serde_json::Value,
        list: &[&str],
    ) -> Result<StatusCode, ApiError> {
        answer_terminal_question(
            State(state.clone()),
            Path(terminal.to_owned()),
            Json(TerminalQuestionAnswerReq {
                tool_use_id: question.tool_use_id.clone(),
                at: question.at.clone(),
                answers,
                answer_list: Some(list.iter().map(|answer| (*answer).to_owned()).collect()),
                native: false,
            }),
        )
        .await
    }

    #[test]
    fn hs2_d0qtgb_a_rollout_question_takes_the_in_app_prompt_shape_once() {
        let root = tempfile::tempdir().unwrap();
        let state = state(root.path());
        record_codex_question(&state, "t1", "session-1", None, asked("item_1"));
        let question = current(&state, "t1").unwrap();
        let wire = serde_json::to_value(&question).unwrap();
        assert_eq!(wire["agent"], "codex");
        assert_eq!(wire["question"], "Synthetic choice?");
        assert_eq!(
            wire["questions"],
            serde_json::json!([
                {"question":"Synthetic choice?","options":[{"label":"Alpha"},{"label":"Beta"}],"multiSelect":false},
                {"question":"Synthetic detail?","options":[],"multiSelect":false},
            ])
        );
        // The rollout is re-read after a restart or a settle read: the same item is not new.
        record_codex_question(&state, "t1", "session-1", None, asked("item_1"));
        assert_eq!(current(&state, "t1").unwrap().at, question.at);
        // Questions stay per terminal.
        record_codex_question(&state, "t2", "session-2", None, asked("item_2"));
        assert_eq!(current(&state, "t1").unwrap().tool_use_id, "item_1");
        assert_eq!(current(&state, "t2").unwrap().tool_use_id, "item_2");
    }

    #[tokio::test]
    async fn hs2_d0qtgb_an_in_app_answer_is_queued_to_the_session_once() {
        let root = tempfile::tempdir().unwrap();
        let state = state(root.path());
        let sent = push(&state, "t1", false);
        record_codex_question(&state, "t1", "session-1", None, asked("item_1"));
        let question = current(&state, "t1").unwrap();
        let answers =
            serde_json::json!({"Synthetic choice?":"Beta","Synthetic detail?":" Free text "});
        assert!(
            answer(
                &state,
                "t1",
                &question,
                serde_json::json!({"Synthetic choice?":"Beta"}),
                false
            )
            .await
            .is_err(),
            "every question needs an answer"
        );
        assert_eq!(
            answer(&state, "t1", &question, answers.clone(), false)
                .await
                .unwrap(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            sent.lock().unwrap().as_slice(),
            [
                "Answer from Hot Sheet to your question:\n- Synthetic choice?: Beta\n- Synthetic detail?: Free text"
            ]
        );
        assert!(
            current(&state, "t1").is_none(),
            "an answered question is cleared"
        );
        // A stale second submission cannot queue it again.
        assert!(
            answer(&state, "t1", &question, answers, false)
                .await
                .is_err()
        );
        assert_eq!(sent.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn hs2_56t9x6_repeated_codex_titles_keep_their_own_answers_by_position() {
        let root = tempfile::tempdir().unwrap();
        let state = state(root.path());
        let sent = push(&state, "t1", false);
        let mut repeated = asked("item_1");
        repeated.questions[1].title = "Synthetic choice?".into();
        repeated.structured_reply = true;
        record_codex_question(&state, "t1", "session-1", None, repeated);
        let question = current(&state, "t1").unwrap();
        // The title-keyed object cannot hold both answers, so it alone is refused.
        assert!(
            answer(
                &state,
                "t1",
                &question,
                serde_json::json!({"Synthetic choice?":"Beta"}),
                false
            )
            .await
            .is_err()
        );
        // A list of the wrong length or with an empty answer is refused, and nothing is queued.
        for list in [&["Beta"][..], &["Beta", "  "], &["Beta", "x", "y"]] {
            assert!(
                answer_list(&state, "t1", &question, serde_json::json!({}), list)
                    .await
                    .is_err(),
                "{list:?} must be refused"
            );
        }
        assert!(sent.lock().unwrap().is_empty());
        assert_eq!(
            answer_list(
                &state,
                "t1",
                &question,
                serde_json::json!({"Synthetic choice?":" Second "}),
                &["Beta", " Second "]
            )
            .await
            .unwrap(),
            StatusCode::NO_CONTENT
        );
        let sent = sent.lock().unwrap();
        assert_eq!(sent.len(), 1);
        let reply = sent[0]
            .strip_prefix("<send_user_message_question_reply>\n")
            .and_then(|rest| rest.strip_suffix("\n</send_user_message_question_reply>"))
            .expect("a structured Codex reply");
        let reply: serde_json::Value = serde_json::from_str(reply).unwrap();
        assert_eq!(
            reply,
            serde_json::json!([
                {"questionItemId":"[\"request_user_input_async\",\"item_1\",0]","question":"Synthetic choice?","answer":"Beta"},
                {"questionItemId":"[\"request_user_input_async\",\"item_1\",1]","question":"Synthetic choice?","answer":"Second"},
            ])
        );
    }

    #[tokio::test]
    async fn hs2_56t9x6_a_claude_question_keeps_its_title_keyed_answers() {
        let root = tempfile::tempdir().unwrap();
        let state = state(root.path());
        record_codex_question(&state, "t1", "session-1", None, asked("item_1"));
        // A Claude question has no agent: its hook reads the title-keyed object.
        state
            .terminal_questions
            .lock_or_recover()
            .get_mut("t1")
            .unwrap()
            .agent = None;
        let question = current(&state, "t1").unwrap();
        // The list never replaces a Claude question's object, which must still be complete.
        assert!(
            answer_list(
                &state,
                "t1",
                &question,
                serde_json::json!({"Synthetic choice?":"Beta"}),
                &["Beta", "Detail"]
            )
            .await
            .is_err()
        );
        let answers = serde_json::json!({"Synthetic choice?":"Beta","Synthetic detail?":"Detail"});
        assert_eq!(
            answer_list(
                &state,
                "t1",
                &question,
                answers.clone(),
                &["Beta", "Detail"]
            )
            .await
            .unwrap(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(current(&state, "t1").unwrap().answer, Some(answers));
    }

    #[tokio::test]
    async fn hs2_d0qtgb_an_unreachable_session_keeps_the_question_for_the_terminal() {
        let root = tempfile::tempdir().unwrap();
        let state = state(root.path());
        record_codex_question(&state, "t1", "session-1", None, asked("item_1"));
        let question = current(&state, "t1").unwrap();
        let answers = serde_json::json!({"Synthetic choice?":"Alpha","Synthetic detail?":"x"});
        // No adapter, then a failing one: the question stays open and can be retried.
        assert!(
            answer(&state, "t1", &question, answers.clone(), false)
                .await
                .is_err()
        );
        push(&state, "t1", true);
        assert!(
            answer(&state, "t1", &question, answers.clone(), false)
                .await
                .is_err()
        );
        assert!(current(&state, "t1").unwrap().answer.is_none());
        let sent = push(&state, "t1", false);
        assert!(
            answer(&state, "t1", &question, answers, false)
                .await
                .is_ok()
        );
        assert_eq!(sent.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn hs2_8hdtgs_duplicate_thread_ids_are_bound_to_the_asking_codex_home() {
        let root = tempfile::tempdir().unwrap();
        let state = state(root.path());
        let homes = ["codex-one", "codex-two"].map(|name| {
            let path = root.path().join(name);
            std::fs::create_dir(&path).unwrap();
            hotsheet_sync::paths::canonicalize(path).unwrap()
        });
        record_codex_question(&state, "t1", "session-1", Some(&homes[0]), asked("item_1"));
        let first = current(&state, "t1").unwrap();
        let misplaced = push_in_home(&state, "t1", false, Some(homes[1].clone()));
        assert_eq!(http_answer(&state, &first).await, StatusCode::BAD_GATEWAY);
        assert!(misplaced.lock().unwrap().is_empty());
        let correct = push_in_home(&state, "t1", false, Some(homes[0].clone()));
        assert_eq!(http_answer(&state, &first).await, StatusCode::NO_CONTENT);
        assert_eq!(correct.lock().unwrap().len(), 1);

        // A second home can ask the same item at the same time as the first.
        record_codex_question(&state, "t1", "session-1", Some(&homes[1]), asked("item_1"));
        let second = current(&state, "t1").unwrap();
        let correct = push_in_home(&state, "t1", false, Some(homes[1].clone()));
        assert_eq!(first.at, second.at);
        assert_eq!(http_answer(&state, &second).await, StatusCode::NO_CONTENT);
        assert_eq!(correct.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn hs2_d0qtgb_terminal_answers_clear_only_that_sessions_codex_question() {
        let root = tempfile::tempdir().unwrap();
        let state = state(root.path());
        let sent = push(&state, "t1", false);
        record_codex_question(&state, "t1", "session-1", None, asked("item_1"));
        // Answer in terminal: the notice goes away and nothing is queued.
        let question = current(&state, "t1").unwrap();
        assert!(
            answer(&state, "t1", &question, serde_json::Value::Null, true)
                .await
                .is_ok()
        );
        assert!(current(&state, "t1").is_none());
        assert!(sent.lock().unwrap().is_empty());
        // User input from another session, then from the asking session.
        record_codex_question(&state, "t1", "session-1", None, asked("item_2"));
        clear_codex_question_on_input(&state, "t1", "session-other");
        assert!(current(&state, "t1").is_some());
        clear_codex_question_on_input(&state, "t1", "session-1");
        assert!(current(&state, "t1").is_none());
        // Empty then refill: a new question after input is shown again.
        record_codex_question(&state, "t1", "session-1", None, asked("item_3"));
        assert_eq!(current(&state, "t1").unwrap().tool_use_id, "item_3");
        // A Claude hook question is never cleared by Codex input.
        state.terminal_questions.lock_or_recover().insert(
            "t2".into(),
            TerminalQuestion {
                question: "Claude?".into(),
                tool_use_id: "tool-1".into(),
                questions: serde_json::json!([]),
                session_id: Some("session-1".into()),
                answer: None,
                delivery: None,
                structured_codex_reply: false,
                codex_home: None,
                at: "2026-11-12T00:00:00Z".into(),
                agent: None,
            },
        );
        clear_codex_question_on_input(&state, "t2", "session-1");
        assert!(current(&state, "t2").is_some());
    }

    struct OutcomePush {
        outcome: Result<PushReceipt, PushError>,
        calls: std::sync::atomic::AtomicUsize,
    }

    impl SessionPush for OutcomePush {
        fn mechanism(&self) -> &'static str {
            "codex-queue"
        }
        fn session_id(&self) -> Option<String> {
            Some("session-1".into())
        }
        fn message(&self, _: &PushMessage) -> Result<PushReceipt, PushError> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.outcome.clone()
        }
    }

    #[tokio::test]
    async fn hs2_m6vhw4_uncertain_delivery_survives_snapshot_and_refuses_duplicates() {
        for outcome in [
            Ok(PushReceipt {
                mechanism: "codex-queue",
                session_id: Some("session-1".into()),
                confirmed: false,
            }),
            Err(PushError::Unreachable("synthetic interrupted send".into())),
            Err(PushError::Held("synthetic retained send".into())),
            Err(PushError::Rejected {
                status: 500,
                body: "synthetic ambiguous queue response".into(),
            }),
        ] {
            let root = tempfile::tempdir().unwrap();
            let state = state(root.path());
            record_codex_question(&state, "t1", "session-1", None, asked("item_1"));
            let question = current(&state, "t1").unwrap();
            let adapter = Arc::new(OutcomePush {
                outcome,
                calls: std::sync::atomic::AtomicUsize::new(0),
            });
            state
                .session_pushes
                .lock_or_recover()
                .insert("t1".into(), adapter.clone());
            assert_eq!(http_answer(&state, &question).await, StatusCode::ACCEPTED);
            let retained = current(&state, "t1").expect("unconfirmed is not delivered");
            let snapshot = serde_json::to_value(&retained).unwrap();
            assert_eq!(snapshot["delivery"], "uncertain");
            assert!(
                snapshot.get("answer").is_none(),
                "answers never enter snapshots"
            );
            assert_eq!(http_answer(&state, &question).await, StatusCode::CONFLICT);
            assert!(
                answer(&state, "t1", &question, serde_json::Value::Null, true)
                    .await
                    .is_err()
            );
            assert_eq!(adapter.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
            record_codex_question(&state, "t1", "session-1", None, asked("item_1"));
            assert_eq!(
                serde_json::to_value(current(&state, "t1").unwrap()).unwrap()["delivery"],
                "uncertain"
            );
            clear_codex_question_on_input(&state, "t1", "session-other");
            assert!(current(&state, "t1").is_some());
            clear_codex_question_on_input(&state, "t1", "session-1");
            assert!(current(&state, "t1").is_none());
            record_codex_question(&state, "t1", "session-1", None, asked("item_2"));
            assert!(current(&state, "t1").unwrap().answer.is_none());
        }
    }

    #[tokio::test]
    async fn hs2_m6vhw4_known_refusal_reopens_only_the_same_question() {
        for refusal in [
            PushError::Unsupported("synthetic unsupported send".into()),
            PushError::Invalid("synthetic invalid send".into()),
            PushError::NotStarted("synthetic command did not start".into()),
        ] {
            let root = tempfile::tempdir().unwrap();
            let state = state(root.path());
            record_codex_question(&state, "t1", "session-1", None, asked("item_1"));
            let question = current(&state, "t1").unwrap();
            state.session_pushes.lock_or_recover().insert(
                "t1".into(),
                Arc::new(OutcomePush {
                    outcome: Err(refusal),
                    calls: std::sync::atomic::AtomicUsize::new(0),
                }),
            );
            assert_eq!(
                http_answer(&state, &question).await,
                StatusCode::BAD_GATEWAY
            );
            let retained = current(&state, "t1").unwrap();
            assert!(retained.answer.is_none());
            assert!(retained.delivery.is_none());
            let sent = push(&state, "t1", false);
            assert_eq!(http_answer(&state, &question).await, StatusCode::NO_CONTENT);
            assert_eq!(sent.lock().unwrap().len(), 1);
            assert!(current(&state, "t1").is_none());
        }
    }

    async fn http_answer(state: &AppState, question: &TerminalQuestion) -> StatusCode {
        use tower::ServiceExt;
        let body = serde_json::json!({
            "tool_use_id": question.tool_use_id,
            "at": question.at,
            "answers": {"Synthetic choice?": "Alpha", "Synthetic detail?": "Synthetic reply"},
        });
        axum::Router::new()
            .route(
                "/terminals/{id}/question/answer",
                axum::routing::post(answer_terminal_question),
            )
            .with_state(state.clone())
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/terminals/t1/question/answer")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn hs2_6cq69h_replacement_or_unknown_adapter_never_receives_the_answer() {
        for (session, asking_session) in [
            (Some("session-2"), Some("session-1")),
            (None, Some("session-1")),
            (Some("session-1"), None),
            (Some(""), Some("")),
        ] {
            let root = tempfile::tempdir().unwrap();
            let state = state(root.path());
            record_codex_question(&state, "t1", "session-1", None, asked("item_1"));
            state
                .terminal_questions
                .lock_or_recover()
                .get_mut("t1")
                .unwrap()
                .session_id = asking_session.map(str::to_owned);
            let question = current(&state, "t1").unwrap();
            let sent = Arc::new(Mutex::new(Vec::new()));
            state.session_pushes.lock_or_recover().insert(
                "t1".into(),
                Arc::new(FakePush {
                    sent: sent.clone(),
                    fail: false,
                    session: session.map(str::to_owned),
                    home: None,
                }),
            );
            assert_eq!(
                http_answer(&state, &question).await,
                StatusCode::BAD_GATEWAY
            );
            assert!(
                sent.lock().unwrap().is_empty(),
                "the replacement must receive nothing"
            );
            assert!(current(&state, "t1").unwrap().answer.is_none());
            state
                .terminal_questions
                .lock_or_recover()
                .get_mut("t1")
                .unwrap()
                .session_id = Some("session-1".into());
            let valid = push(&state, "t1", false);
            assert_eq!(http_answer(&state, &question).await, StatusCode::NO_CONTENT);
            assert_eq!(valid.lock().unwrap().len(), 1);
            assert!(current(&state, "t1").is_none());
        }
    }

    struct BlockedPush {
        entered: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
        finish: Mutex<std::sync::mpsc::Receiver<Option<bool>>>,
    }

    impl SessionPush for BlockedPush {
        fn mechanism(&self) -> &'static str {
            "codex-queue"
        }
        fn session_id(&self) -> Option<String> {
            Some("session-1".into())
        }
        fn message(&self, _: &PushMessage) -> Result<PushReceipt, PushError> {
            self.entered
                .lock()
                .unwrap()
                .take()
                .unwrap()
                .send(())
                .unwrap();
            match self
                .finish
                .lock()
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap()
            {
                Some(false) => Err(PushError::NotStarted("synthetic refusal".into())),
                confirmed => Ok(PushReceipt {
                    mechanism: "codex-queue",
                    session_id: Some("session-1".into()),
                    confirmed: confirmed == Some(true),
                }),
            }
        }
    }

    #[tokio::test]
    async fn hs2_6cq69h_late_completion_cannot_remove_or_reopen_a_replacement() {
        for success in [Some(true), Some(false), None] {
            for (replacement_session, replacement_item) in [
                ("session-1", "item_1"),
                ("session-2", "item_1"),
                ("session-1", "item_2"),
            ] {
                let root = tempfile::tempdir().unwrap();
                let state = state(root.path());
                record_codex_question(&state, "t1", "session-1", None, asked("item_1"));
                let question = current(&state, "t1").unwrap();
                let (entered, waiting) = tokio::sync::oneshot::channel();
                let (finish, release) = std::sync::mpsc::channel();
                state.session_pushes.lock_or_recover().insert(
                    "t1".into(),
                    Arc::new(BlockedPush {
                        entered: Mutex::new(Some(entered)),
                        finish: Mutex::new(release),
                    }),
                );
                let running_state = state.clone();
                let running_question = question.clone();
                let pending =
                    tokio::spawn(
                        async move { http_answer(&running_state, &running_question).await },
                    );
                tokio::time::timeout(std::time::Duration::from_secs(10), waiting)
                    .await
                    .unwrap()
                    .unwrap();
                // HS2-M6VHW4: a reconnect sees the in-flight state before the adapter finishes.
                assert_eq!(
                    serde_json::to_value(current(&state, "t1").unwrap()).unwrap()["delivery"],
                    "pending"
                );
                assert_eq!(
                    http_answer(&state, &question).await,
                    StatusCode::CONFLICT,
                    "a pending submission cannot send a duplicate"
                );
                if replacement_session == "session-1" {
                    clear_codex_question_on_input(&state, "t1", "session-1");
                }
                record_codex_question(
                    &state,
                    "t1",
                    replacement_session,
                    None,
                    asked(replacement_item),
                );
                {
                    let mut questions = state.terminal_questions.lock_or_recover();
                    let replacement = questions.get_mut("t1").unwrap();
                    assert_eq!(replacement.session_id.as_deref(), Some(replacement_session));
                    // Each identity component is independently necessary: reuse the original
                    // timestamp when only the session or item changed.
                    replacement.at =
                        if replacement_session == "session-1" && replacement_item == "item_1" {
                            "2026-12-15T00:00:00Z".into()
                        } else {
                            question.at.clone()
                        };
                    replacement.answer =
                        Some(serde_json::json!({"synthetic": "replacement answer"}));
                }
                let replacement = current(&state, "t1").unwrap();
                finish.send(success).unwrap();
                assert_eq!(
                    pending.await.unwrap(),
                    match success {
                        Some(true) => StatusCode::NO_CONTENT,
                        Some(false) => StatusCode::BAD_GATEWAY,
                        None => StatusCode::ACCEPTED,
                    }
                );
                let preserved =
                    current(&state, "t1").expect("late delivery cannot clear the replacement");
                assert_eq!(preserved.session_id, replacement.session_id);
                assert_eq!(preserved.tool_use_id, replacement.tool_use_id);
                assert_eq!(preserved.at, replacement.at);
                assert_eq!(
                    preserved.answer, replacement.answer,
                    "late failure cannot reopen the replacement"
                );
            }
        }
    }
}
