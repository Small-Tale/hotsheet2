//! Wire forms of the usage and transcript readers (HS2-K6GW4E): each typed row, signal and
//! cursor maps onto its `ai_drive` message and back without loss, so a read through the
//! plugin gives exactly what the in-process read gives.

use std::path::{Path, PathBuf};

use hotsheet_plugin_protocol::v1::{
    self, ai_drive_rollout_signal::Signal, ai_drive_rollout_signals, ai_drive_transcript_row,
    ai_drive_transcript_rows,
};
use hotsheet_ticketing::metrics::ClaudeTokenCategories;
use time::{OffsetDateTime, UtcOffset};

use crate::claude_transcript_usage::{
    PricingCounters, TranscriptMessage, TranscriptRead, TranscriptRow,
};
use crate::codex_rollout_watch::{
    AskedPrompt, AskedQuestion, ContextReading, ResponseUsage, RolloutRead, RolloutSignal,
    RolloutState,
};
use crate::codex_subagent_rollouts::ThreadLinkRead;
use hotsheet_aitools::ai_drive_plugin::wire::{io_error, io_kind_name};
use hotsheet_aitools::drive::Usage;

/// A path as the wire carries it; `None` when it is not UTF-8, which the host then reads
/// in process.
pub(crate) fn path_text(path: &Path) -> Option<String> {
    path.to_str().map(str::to_owned)
}

pub(crate) fn file_error(error: &std::io::Error) -> v1::AiDriveFileError {
    v1::AiDriveFileError {
        io_kind: io_kind_name(error.kind()),
        message: error.to_string(),
    }
}

pub(crate) fn io_failure(error: v1::AiDriveFileError) -> std::io::Error {
    io_error(&error.io_kind, error.message)
}

/// A moment as Unix nanoseconds; `None` outside the wire's range (after 2262).
pub(crate) fn unix_nanos(at: OffsetDateTime) -> Option<i64> {
    i64::try_from(at.unix_timestamp_nanos()).ok()
}

fn moment(nanos: i64, offset_seconds: i32) -> Result<OffsetDateTime, String> {
    let at = OffsetDateTime::from_unix_timestamp_nanos(i128::from(nanos))
        .map_err(|error| format!("bad rollout time: {error}"))?;
    let offset = UtcOffset::from_whole_seconds(offset_seconds)
        .map_err(|error| format!("bad rollout time offset: {error}"))?;
    Ok(at.to_offset(offset))
}

pub(crate) fn live_after(nanos: i64) -> Result<OffsetDateTime, String> {
    moment(nanos, 0)
}

fn categories_message(categories: &ClaudeTokenCategories) -> v1::AiDriveClaudeCategories {
    v1::AiDriveClaudeCategories {
        uncached_input: categories.uncached_input,
        cache_read: categories.cache_read,
        cache_write_5m: categories.cache_write_5m,
        cache_write_1h: categories.cache_write_1h,
        cache_write_unclassified: categories.cache_write_unclassified,
        output: categories.output,
    }
}

fn categories_from(categories: v1::AiDriveClaudeCategories) -> ClaudeTokenCategories {
    ClaudeTokenCategories {
        uncached_input: categories.uncached_input,
        cache_read: categories.cache_read,
        cache_write_5m: categories.cache_write_5m,
        cache_write_1h: categories.cache_write_1h,
        cache_write_unclassified: categories.cache_write_unclassified,
        output: categories.output,
    }
}

fn message(row: &TranscriptMessage) -> v1::AiDriveClaudeMessage {
    v1::AiDriveClaudeMessage {
        message_id: row.message_id.clone(),
        timestamp: row.timestamp.clone(),
        model: row.usage.model.clone(),
        tokens_in: row.usage.tokens_in,
        tokens_out: row.usage.tokens_out,
        cache_read_in: row.usage.cache_read_in,
        pricing: Some(v1::AiDriveClaudePricing {
            input: row.pricing.input,
            cache_read: row.pricing.cache_read,
            cache_write_5m: row.pricing.cache_write_5m,
            cache_write_1h: row.pricing.cache_write_1h,
            cache_creation: row.pricing.cache_creation,
            output: row.pricing.output,
        }),
        categories: row.categories.as_ref().map(categories_message),
        complete: row.complete,
    }
}

fn message_from(row: v1::AiDriveClaudeMessage) -> TranscriptMessage {
    let pricing = row.pricing.unwrap_or_default();
    TranscriptMessage {
        message_id: row.message_id,
        timestamp: row.timestamp,
        usage: Usage {
            model: row.model,
            tokens_in: row.tokens_in,
            tokens_out: row.tokens_out,
            cache_read_in: row.cache_read_in,
            cost_usd: None,
            context: None,
        },
        pricing: PricingCounters {
            input: pricing.input,
            cache_read: pricing.cache_read,
            cache_write_5m: pricing.cache_write_5m,
            cache_write_1h: pricing.cache_write_1h,
            cache_creation: pricing.cache_creation,
            output: pricing.output,
        },
        categories: row.categories.map(categories_from),
        complete: row.complete,
    }
}

pub(crate) fn transcript_rows(read: &std::io::Result<TranscriptRead>) -> v1::AiDriveTranscriptRows {
    let result = match read {
        Ok(read) => ai_drive_transcript_rows::Result::Batch(v1::AiDriveTranscriptBatch {
            restarted: read.restarted,
            offset: read.offset,
            rows: read
                .rows
                .iter()
                .map(|(at, row)| v1::AiDriveTranscriptRow {
                    at: *at,
                    row: Some(match row {
                        TranscriptRow::Message(row) => {
                            ai_drive_transcript_row::Row::Message(message(row))
                        }
                        TranscriptRow::User { interrupt } => {
                            ai_drive_transcript_row::Row::User(v1::AiDriveClaudeUserRow {
                                interrupt: *interrupt,
                            })
                        }
                    }),
                })
                .collect(),
        }),
        Err(error) => ai_drive_transcript_rows::Result::Error(file_error(error)),
    };
    v1::AiDriveTranscriptRows {
        result: Some(result),
    }
}

/// The host's read, or why the plugin's reply is unusable (`Err(String)`, a protocol
/// failure the host answers by reading in process).
pub(crate) fn transcript_read(
    rows: v1::AiDriveTranscriptRows,
) -> Result<std::io::Result<TranscriptRead>, String> {
    let batch = match rows.result {
        Some(ai_drive_transcript_rows::Result::Batch(batch)) => batch,
        Some(ai_drive_transcript_rows::Result::Error(error)) => return Ok(Err(io_failure(error))),
        None => return Err("the transcript read carried no result".to_owned()),
    };
    let rows = batch
        .rows
        .into_iter()
        .map(|row| {
            let at = row.at;
            match row.row {
                Some(ai_drive_transcript_row::Row::Message(row)) => {
                    Ok((at, TranscriptRow::Message(Box::new(message_from(row)))))
                }
                Some(ai_drive_transcript_row::Row::User(user)) => Ok((
                    at,
                    TranscriptRow::User {
                        interrupt: user.interrupt,
                    },
                )),
                None => Err("a transcript row carried no kind".to_owned()),
            }
        })
        .collect::<Result<_, String>>()?;
    Ok(Ok(TranscriptRead {
        restarted: batch.restarted,
        offset: batch.offset,
        rows,
    }))
}

pub(crate) fn subagents(found: &[(String, PathBuf)]) -> v1::AiDriveSubagents {
    v1::AiDriveSubagents {
        subagents: found
            .iter()
            .filter_map(|(agent, path)| {
                Some(v1::AiDriveSubagent {
                    agent_id: agent.clone(),
                    path: path_text(path)?,
                })
            })
            .collect(),
    }
}

pub(crate) fn subagents_from(found: v1::AiDriveSubagents) -> Vec<(String, PathBuf)> {
    found
        .subagents
        .into_iter()
        .map(|subagent| (subagent.agent_id, PathBuf::from(subagent.path)))
        .collect()
}

/// HS2-R3Y8Z7: each path's thread link, in request order.
pub(crate) fn thread_links(paths: &[String], links: &[ThreadLinkRead]) -> v1::AiDriveThreadLinks {
    v1::AiDriveThreadLinks {
        links: paths
            .iter()
            .zip(links)
            .map(|(path, link)| {
                let (complete, thread_id, parent_thread_id) = match link {
                    ThreadLinkRead::Pending => (false, String::new(), None),
                    ThreadLinkRead::NotSession => (true, String::new(), None),
                    ThreadLinkRead::Thread {
                        thread_id,
                        parent_thread_id,
                    } => (true, thread_id.clone(), parent_thread_id.clone()),
                };
                v1::AiDriveThreadLink {
                    path: path.clone(),
                    complete,
                    thread_id,
                    parent_thread_id,
                }
            })
            .collect(),
    }
}

/// The links of [`thread_links`], checked to answer each of the `asked` paths.
pub(crate) fn thread_links_from(
    links: v1::AiDriveThreadLinks,
    asked: usize,
) -> Result<Vec<ThreadLinkRead>, String> {
    if links.links.len() != asked {
        return Err(format!(
            "{} thread links for {asked} rollouts",
            links.links.len()
        ));
    }
    Ok(links
        .links
        .into_iter()
        .map(|link| match (link.complete, link.thread_id.is_empty()) {
            (false, _) => ThreadLinkRead::Pending,
            (true, true) => ThreadLinkRead::NotSession,
            (true, false) => ThreadLinkRead::Thread {
                thread_id: link.thread_id,
                parent_thread_id: link.parent_thread_id,
            },
        })
        .collect())
}

pub(crate) fn rollout_state(state: &RolloutState) -> v1::AiDriveRolloutState {
    v1::AiDriveRolloutState {
        verified: state.verified,
        structured_question_replies: state.structured_question_replies,
        models: state.models.clone(),
    }
}

pub(crate) fn rollout_state_from(state: Option<v1::AiDriveRolloutState>) -> RolloutState {
    let state = state.unwrap_or_default();
    RolloutState {
        verified: state.verified,
        structured_question_replies: state.structured_question_replies,
        models: state.models,
    }
}

fn signal_message(signal: &RolloutSignal) -> Option<v1::AiDriveRolloutSignal> {
    let signal = match signal {
        RolloutSignal::Halted {
            error_type,
            message,
        } => Signal::Halted(v1::AiDriveRolloutHalt {
            error_type: error_type.clone(),
            message: message.clone(),
        }),
        RolloutSignal::Resumed => Signal::Resumed(v1::Empty {}),
        RolloutSignal::Usage(usage) => Signal::Usage(v1::AiDriveRolloutUsage {
            response_id: usage.response_id.clone(),
            model: usage.model.clone(),
            tokens_in: usage.tokens_in,
            tokens_out: usage.tokens_out,
            cache_read_in: usage.cache_read_in,
        }),
        RolloutSignal::Context(reading) => Signal::Context(v1::AiDriveRolloutContext {
            observed_at_ms: reading.observed_at_ms,
            used_tokens: reading.used_tokens,
            context_window_tokens: reading.context_window_tokens,
        }),
        RolloutSignal::Question(asked) => Signal::Question(v1::AiDriveRolloutQuestion {
            id: asked.id.clone(),
            at_unix_nanos: unix_nanos(asked.at)?,
            at_offset_seconds: asked.at.offset().whole_seconds(),
            questions: asked
                .questions
                .iter()
                .map(|prompt| v1::AiDriveRolloutPrompt {
                    title: prompt.title.clone(),
                    options: prompt.options.clone(),
                })
                .collect(),
            structured_reply: asked.structured_reply,
        }),
        RolloutSignal::UserInput => Signal::UserInput(v1::Empty {}),
        RolloutSignal::Activity(item) => Signal::ActivityJson(item.to_string()),
    };
    Some(v1::AiDriveRolloutSignal {
        signal: Some(signal),
    })
}

fn signal_from(signal: v1::AiDriveRolloutSignal) -> Result<RolloutSignal, String> {
    Ok(
        match signal
            .signal
            .ok_or_else(|| "a rollout signal carried no kind".to_owned())?
        {
            Signal::Halted(halt) => RolloutSignal::Halted {
                error_type: halt.error_type,
                message: halt.message,
            },
            Signal::Resumed(_) => RolloutSignal::Resumed,
            Signal::Usage(usage) => RolloutSignal::Usage(ResponseUsage {
                response_id: usage.response_id,
                model: usage.model,
                tokens_in: usage.tokens_in,
                tokens_out: usage.tokens_out,
                cache_read_in: usage.cache_read_in,
            }),
            Signal::Context(reading) => RolloutSignal::Context(ContextReading {
                observed_at_ms: reading.observed_at_ms,
                used_tokens: reading.used_tokens,
                context_window_tokens: reading.context_window_tokens,
            }),
            Signal::Question(asked) => RolloutSignal::Question(AskedQuestion {
                id: asked.id,
                at: moment(asked.at_unix_nanos, asked.at_offset_seconds)?,
                questions: asked
                    .questions
                    .into_iter()
                    .map(|prompt| AskedPrompt {
                        title: prompt.title,
                        options: prompt.options,
                    })
                    .collect(),
                structured_reply: asked.structured_reply,
            }),
            Signal::UserInput(_) => RolloutSignal::UserInput,
            Signal::ActivityJson(item) => RolloutSignal::Activity(
                serde_json::from_str(&item)
                    .map_err(|error| format!("bad rollout activity: {error}"))?,
            ),
        },
    )
}

/// The plugin's reply to a rollout read. A signal the wire cannot carry (a question dated
/// after 2262) fails the whole read, so the host reads it in process instead.
pub(crate) fn rollout_signals(read: &std::io::Result<RolloutRead>) -> v1::AiDriveRolloutSignals {
    let result = match read {
        Ok(read) => match read
            .signals
            .iter()
            .map(signal_message)
            .collect::<Option<Vec<_>>>()
        {
            Some(signals) => ai_drive_rollout_signals::Result::Batch(v1::AiDriveRolloutBatch {
                signals,
                offset: read.offset,
                state: Some(rollout_state(&read.state)),
            }),
            None => return v1::AiDriveRolloutSignals { result: None },
        },
        Err(error) => ai_drive_rollout_signals::Result::Error(file_error(error)),
    };
    v1::AiDriveRolloutSignals {
        result: Some(result),
    }
}

pub(crate) fn rollout_read(
    signals: v1::AiDriveRolloutSignals,
) -> Result<std::io::Result<RolloutRead>, String> {
    let batch = match signals.result {
        Some(ai_drive_rollout_signals::Result::Batch(batch)) => batch,
        Some(ai_drive_rollout_signals::Result::Error(error)) => return Ok(Err(io_failure(error))),
        None => return Err("the rollout read carried no result".to_owned()),
    };
    Ok(Ok(RolloutRead {
        signals: batch
            .signals
            .into_iter()
            .map(signal_from)
            .collect::<Result<_, _>>()?,
        offset: batch.offset,
        state: rollout_state_from(batch.state),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::format_description::well_known::Rfc3339;

    #[test]
    fn hs2_k6gw4e_every_rollout_signal_round_trips() {
        let at = OffsetDateTime::parse("2026-11-05T01:02:03.456789+02:00", &Rfc3339).unwrap();
        let signals = vec![
            RolloutSignal::Halted {
                error_type: "usage_limit_exceeded".into(),
                message: "limit".into(),
            },
            RolloutSignal::Resumed,
            RolloutSignal::Usage(ResponseUsage {
                response_id: "resp-1".into(),
                model: Some("gpt-test".into()),
                tokens_in: 10,
                tokens_out: 2,
                cache_read_in: 4,
            }),
            RolloutSignal::Usage(ResponseUsage {
                response_id: "resp-2".into(),
                model: None,
                tokens_in: 0,
                tokens_out: 1,
                cache_read_in: 0,
            }),
            RolloutSignal::Context(ContextReading {
                observed_at_ms: 1,
                used_tokens: 2,
                context_window_tokens: None,
            }),
            RolloutSignal::Question(AskedQuestion {
                id: "q".into(),
                at,
                questions: vec![AskedPrompt {
                    title: "Which?".into(),
                    options: vec!["a".into(), "b".into()],
                }],
                structured_reply: true,
            }),
            RolloutSignal::UserInput,
            RolloutSignal::Activity(serde_json::json!({"type": "turn_end"})),
        ];
        let state = RolloutState {
            verified: true,
            structured_question_replies: true,
            models: [("t1".to_owned(), "gpt-test".to_owned())].into(),
        };
        let read = RolloutRead {
            signals: signals.clone(),
            offset: 99,
            state: state.clone(),
        };
        let back = rollout_read(rollout_signals(&Ok(read.clone())))
            .unwrap()
            .unwrap();
        assert_eq!(back, read);
        let RolloutSignal::Question(asked) = &back.signals[5] else {
            panic!("question")
        };
        assert_eq!(asked.at.offset(), at.offset(), "the record's own offset");
        let missing = std::io::Error::new(std::io::ErrorKind::NotFound, "gone");
        let error = rollout_read(rollout_signals(&Err(missing)))
            .unwrap()
            .unwrap_err();
        assert_eq!(
            (error.kind(), error.to_string()),
            (std::io::ErrorKind::NotFound, "gone".into())
        );
        assert!(rollout_read(v1::AiDriveRolloutSignals { result: None }).is_err());
    }

    #[test]
    fn hs2_k6gw4e_every_transcript_row_round_trips() {
        let row = TranscriptMessage {
            message_id: "m".into(),
            timestamp: "2026-10-23T00:00:00Z".into(),
            usage: Usage {
                model: Some("claude-test".into()),
                tokens_in: 7,
                tokens_out: 2,
                cache_read_in: 3,
                cost_usd: None,
                context: None,
            },
            pricing: PricingCounters {
                input: 1,
                cache_read: 3,
                cache_write_5m: 1,
                cache_write_1h: 1,
                cache_creation: 3,
                output: 2,
            },
            categories: Some(ClaudeTokenCategories {
                uncached_input: 1,
                cache_read: 3,
                cache_write_5m: 1,
                cache_write_1h: 1,
                cache_write_unclassified: 1,
                output: 2,
            }),
            complete: true,
        };
        let read = TranscriptRead {
            restarted: true,
            offset: 42,
            rows: vec![
                (0, TranscriptRow::User { interrupt: false }),
                (5, TranscriptRow::Message(Box::new(row.clone()))),
                (
                    9,
                    TranscriptRow::Message(Box::new(TranscriptMessage {
                        categories: None,
                        complete: false,
                        usage: Usage {
                            model: None,
                            ..row.usage.clone()
                        },
                        ..row
                    })),
                ),
                (20, TranscriptRow::User { interrupt: true }),
            ],
        };
        assert_eq!(
            transcript_read(transcript_rows(&Ok(read.clone())))
                .unwrap()
                .unwrap(),
            read
        );
        let denied = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "no");
        let error = transcript_read(transcript_rows(&Err(denied)))
            .unwrap()
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(transcript_read(v1::AiDriveTranscriptRows { result: None }).is_err());
    }
}
