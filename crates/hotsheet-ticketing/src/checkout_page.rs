//! Source-agnostic bounded paging across every source of one checkout (HS2-JVF20F).
//!
//! A checkout can span several git stores and hosted-provider connections. This module
//! owns the batched value-keyset k-way merge, the continuation-cursor codec, and the
//! filter fingerprint that binds a cursor to its effective filter set, so the server
//! (over its SQLite indexes and provider adapters) and the serverless MCP backend (over
//! file scans) return the same `{items, next_cursor, counts}` page and accept each other's
//! cursors whenever their source sets match.
//!
//! Each caller supplies one fetch closure: given a source index, the last key already
//! fetched from that source, its provider resume hint, and a batch size, it returns a
//! bounded batch of rows strictly after that key in [`checkout_order::compare`] order.

use crate::checkout_order::{self, MergeKey};
use crate::provider::ProviderTicketSummary;
use crate::provider_kind::ProviderIdentity;
use crate::{SortKey, TicketQuery};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// The current checkout cursor version for sorts that depend on timestamps.
pub const CURSOR_VERSION: u8 = 3;
/// The prior value-keyset order still applies to ID-only sorts.
const ORIGINAL_KEYSET_VERSION: u8 = 2;

fn cursor_version(sort: SortKey) -> u8 {
    match sort {
        SortKey::Id => ORIGINAL_KEYSET_VERSION,
        _ => CURSOR_VERSION,
    }
}

/// Default page size when a caller asks for a page without naming one.
pub const DEFAULT_PAGE_SIZE: usize = 200;

/// Why a checkout page could not be produced.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CheckoutPageError {
    /// The cursor was computed for another format, source set, sort, direction, or filters.
    #[error("stale checkout ticket cursor")]
    StaleCursor,
    /// The cursor is not a checkout cursor at all.
    #[error("invalid checkout ticket cursor")]
    InvalidCursor,
    /// A source reported more rows but returned none, which would loop forever.
    #[error("provider returned a non-advancing keyset page")]
    NonAdvancing,
    /// `summary_days` was not eight ascending RFC 3339 boundaries.
    #[error("summary_days must contain eight ascending RFC 3339 day boundaries")]
    InvalidSummaryDays,
    /// `counts` was neither `true` nor `false`.
    #[error("counts must be true or false")]
    InvalidCounts,
    /// The clock or cursor could not be serialized.
    #[error("{0}")]
    Internal(String),
}

/// One source's continuation state. Positions are value keysets (HS2-74H84S): every source
/// resumes strictly after the cursor's `last` key, so `resume` is only a provider-owned hint
/// positioned at or before that key and `exhausted` skips sources that had no further rows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct SourceCursor {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<String>,
    #[serde(default)]
    pub exhausted: bool,
    /// HS2-EN7JHZ: set while this source lags the cursor's `last` key because a read of it
    /// failed. It then resumes strictly after `after`, its own position (from the top when
    /// `after` is absent), so no row of it that sorts before `last` is skipped. False for
    /// every source that is caught up.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lags: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<MergeKey>,
}

#[derive(Debug, Deserialize, Serialize)]
struct MergeCursor {
    version: u8,
    sort: String,
    descending: bool,
    /// Canonical fingerprint of the effective filter set the positions were computed for.
    #[serde(default)]
    filters: String,
    /// Sort-key values of the last emitted row (the global value keyset).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last: Option<MergeKey>,
    sources: Vec<SourceCursor>,
}

/// The cursor source key of a git store: `git:{connection id}`.
#[must_use]
pub fn git_source_key(connection_id: &str) -> String {
    format!("git:{connection_id}")
}

/// The cursor source key of a hosted-provider connection: `provider:{connection id}`.
#[must_use]
pub fn provider_source_key(connection_id: &str) -> String {
    format!("provider:{connection_id}")
}

#[must_use]
pub fn sort_name(sort: SortKey) -> &'static str {
    match sort {
        SortKey::Id => "id",
        SortKey::Created => "created",
        SortKey::Updated => "updated",
        SortKey::Priority => "priority",
        SortKey::Status => "status",
        SortKey::Title => "title",
        SortKey::Confidence => "confidence",
    }
}

/// Canonical fingerprint of a checkout page's effective filters (HS2-Z1TQ7Z).
///
/// Ordering fields (`sort`, `descending`) are bound separately, and paging fields
/// (`limit`, `page_after`, `after_key`) are excluded. Set-valued filters are sorted and
/// de-duplicated so equivalent query strings in a different parameter order share a
/// fingerprint.
#[must_use]
pub fn filter_fingerprint(query: &TicketQuery, has_commit: Option<bool>) -> String {
    use sha2::{Digest, Sha256};
    let mut canonical = query.clone();
    canonical.sort = SortKey::default();
    canonical.descending = false;
    canonical.limit = None;
    canonical.page_after = None;
    canonical.after_key = None;
    canonical.tags.sort();
    canonical.tags.dedup();
    canonical.attachment_patterns.sort();
    canonical.attachment_patterns.dedup();
    // HS2-M9F08J: each page is evaluated at its own read time, so the time is not a filter.
    canonical.lifecycle_now = None;
    canonical.expression_context = None;
    // HS2-27QCGC: the expression's text binds the cursor; its relative dates resolve per read.
    if let Some((source, _)) = canonical.expression.take() {
        canonical.text = Some(format!(
            "{}\u{1f}expr:{source}",
            canonical.text.unwrap_or_default()
        ));
    }
    canonical.lifecycles.sort();
    canonical.lifecycles.dedup();
    let text = format!("{canonical:?}|has_commit={has_commit:?}");
    format!("{:x}", Sha256::digest(text.as_bytes()))[..32].to_string()
}

/// Encode a continuation cursor as `v<version>.<hex JSON>`.
///
/// # Errors
/// [`CheckoutPageError::Internal`] only if JSON serialization fails.
pub fn encode_cursor(
    sources: &[SourceCursor],
    sort: SortKey,
    descending: bool,
    filters: &str,
    last: Option<&MergeKey>,
) -> Result<String, CheckoutPageError> {
    let version = cursor_version(sort);
    let bytes = serde_json::to_vec(&MergeCursor {
        version,
        sort: sort_name(sort).into(),
        descending,
        filters: filters.into(),
        last: last.cloned(),
        sources: sources.to_vec(),
    })
    .map_err(|error| CheckoutPageError::Internal(error.to_string()))?;
    Ok(format!(
        "v{version}.{}",
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    ))
}

/// Decode a checkout cursor into the last emitted key and every source's state. A cursor
/// from an older format, or one computed for another source set, sort, direction, or
/// filter set, is rejected as stale rather than silently reinterpreted.
///
/// # Errors
/// [`CheckoutPageError::StaleCursor`] or [`CheckoutPageError::InvalidCursor`].
pub fn decode_cursor(
    value: Option<&str>,
    source_keys: &[String],
    sort: SortKey,
    descending: bool,
    filters: &str,
) -> Result<(Option<MergeKey>, Vec<SourceCursor>), CheckoutPageError> {
    let Some(value) = value else {
        return Ok((
            None,
            source_keys
                .iter()
                .map(|key| SourceCursor {
                    key: key.clone(),
                    ..Default::default()
                })
                .collect(),
        ));
    };
    let (version, hex) = match value.split_once('.') {
        Some(("v1", _)) => return Err(CheckoutPageError::StaleCursor),
        Some(("v2", hex)) => (ORIGINAL_KEYSET_VERSION, hex),
        Some(("v3", hex)) => (CURSOR_VERSION, hex),
        _ => return Err(CheckoutPageError::InvalidCursor),
    };
    if hex.len() % 2 != 0 || !hex.is_ascii() {
        return Err(CheckoutPageError::InvalidCursor);
    }
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&hex[index..index + 2], 16))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| CheckoutPageError::InvalidCursor)?;
    let cursor = serde_json::from_slice::<MergeCursor>(&bytes)
        .map_err(|_| CheckoutPageError::InvalidCursor)?;
    if cursor.version != version
        || version != cursor_version(sort)
        || cursor.sort != sort_name(sort)
        || cursor.descending != descending
        || cursor.filters != filters
        || cursor.sources.len() != source_keys.len()
    {
        return Err(CheckoutPageError::StaleCursor);
    }
    // The HTTP and file-scan backends can enumerate the same stores in different
    // orders. Restore each provider hint and exhaustion flag by source identity.
    let mut positions = cursor
        .sources
        .into_iter()
        .map(|state| (state.key.clone(), state))
        .collect::<BTreeMap<_, _>>();
    let sources = source_keys
        .iter()
        .map(|key| positions.remove(key).ok_or(CheckoutPageError::StaleCursor))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((cursor.last, sources))
}

/// One fetched source row. `value` is `None` when a post-filter removed the row: it still
/// advances the source past `key`, but is never emitted.
#[derive(Debug, Clone)]
pub struct SourceRow {
    pub key: MergeKey,
    pub resume: Option<String>,
    pub value: Option<Value>,
}

/// One bounded source read, in checkout order, strictly after the requested key.
/// `exhausted` means no matching row exists after the last returned row.
#[derive(Debug, Clone, Default)]
pub struct SourceBatch {
    pub rows: Vec<SourceRow>,
    pub exhausted: bool,
    /// HS2-EN7JHZ: the source could not be read this time (a 5xx, a 429, a timeout). Its
    /// rows, if any, are ignored and it is not exhausted: the page carries on without it,
    /// the caller reports it as a source error, and the cursor resumes it from its own
    /// position on the next page.
    pub unavailable: bool,
}

/// One fetch request passed to a source's closure.
#[derive(Debug, Clone, Copy)]
pub struct SourceFetch<'a> {
    /// Index into the `source_keys` passed to [`merge_page`].
    pub source: usize,
    /// Return only rows strictly after this key (`None` = from the top).
    pub after: Option<&'a MergeKey>,
    /// The provider resume hint of the last row fetched from this source.
    pub resume: Option<&'a str>,
    /// The batch size wanted; fewer rows are allowed only when the source is exhausted.
    pub want: usize,
}

/// One merged page: at most `page_size` rows in the global order, plus the continuation
/// cursor when some source still has a row after the last one emitted.
#[derive(Debug, Clone, Default)]
pub struct MergedPage {
    pub items: Vec<Value>,
    pub next_cursor: Option<String>,
    /// A source still has a row after the page (HS2-EN7JHZ): `next_cursor` can also exist
    /// only to read an unavailable source again, which does not make a capped read short.
    pub truncated: bool,
}

struct Buffered {
    value: Value,
    key: MergeKey,
    resume: Option<String>,
}

struct SourceState {
    cursor: SourceCursor,
    fetch_after: Option<MergeKey>,
    fetch_resume: Option<String>,
    buffer: VecDeque<Buffered>,
    /// HS2-EN7JHZ: a read of this source failed on this page; it is not read again here.
    unavailable: bool,
    /// HS2-EN7JHZ: the source began this page behind the cursor's `last` key.
    lagging: bool,
    /// Where the source began this page, and the key of its last row emitted on it.
    start: Option<MergeKey>,
    emitted: Option<MergeKey>,
}

impl SourceState {
    /// The key this source must resume strictly after: past every row it has handed
    /// out. With rows still buffered, that is its last emitted row (or where it began);
    /// with none, every row it fetched was emitted or filtered out.
    fn position(&self) -> (Option<MergeKey>, Option<String>) {
        if self.buffer.is_empty() {
            (self.fetch_after.clone(), self.fetch_resume.clone())
        } else {
            (
                self.emitted.clone().or_else(|| self.start.clone()),
                self.cursor.resume.clone(),
            )
        }
    }
}

/// Merge one bounded page across every checkout source (HS2-74H84S, HS2-BGZ0NY).
///
/// Each source is read in bounded batches strictly after the last key it fetched, so a page
/// costs at most a few source reads regardless of the checkout's size, and editing or
/// purging the last emitted row can neither end nor rewind a traversal.
///
/// # Errors
/// Cursor errors, a non-advancing source, or any error the fetch closure returns.
pub fn merge_page<E: From<CheckoutPageError>>(
    source_keys: &[String],
    cursor: Option<&str>,
    sort: SortKey,
    descending: bool,
    filters: &str,
    page_size: usize,
    mut fetch: impl FnMut(SourceFetch<'_>) -> Result<SourceBatch, E>,
) -> Result<MergedPage, E> {
    let (mut last, source_cursors) = decode_cursor(cursor, source_keys, sort, descending, filters)?;
    let mut fill = |index: usize, state: &mut SourceState, want: usize| -> Result<(), E> {
        while state.buffer.is_empty() && !state.cursor.exhausted && !state.unavailable {
            let batch = fetch(SourceFetch {
                source: index,
                after: state.fetch_after.as_ref(),
                resume: state.fetch_resume.as_deref(),
                want,
            })?;
            // HS2-EN7JHZ: a failed read keeps the source's position and its exhaustion
            // unknown, so a later page reads it again instead of skipping its rows.
            if batch.unavailable {
                state.unavailable = true;
                break;
            }
            if batch.rows.is_empty() && !batch.exhausted {
                return Err(CheckoutPageError::NonAdvancing.into());
            }
            state.cursor.exhausted = batch.exhausted;
            for row in batch.rows {
                state.fetch_after = Some(row.key.clone());
                state.fetch_resume.clone_from(&row.resume);
                if let Some(value) = row.value {
                    state.buffer.push_back(Buffered {
                        value,
                        key: row.key,
                        resume: row.resume,
                    });
                }
            }
        }
        Ok(())
    };
    let mut sources = source_cursors
        .into_iter()
        .map(|mut cursor| {
            // A source that fell behind resumes from its own position (HS2-EN7JHZ).
            let lagging = std::mem::take(&mut cursor.lags);
            let own = cursor.after.take();
            let start = if lagging { own } else { last.clone() };
            SourceState {
                fetch_after: start.clone(),
                fetch_resume: cursor.resume.clone(),
                cursor,
                buffer: VecDeque::new(),
                unavailable: false,
                lagging,
                start,
                emitted: None,
            }
        })
        .collect::<Vec<_>>();
    for (index, source) in sources.iter_mut().enumerate() {
        fill(index, source, page_size)?;
    }
    let mut items = Vec::with_capacity(page_size);
    while items.len() < page_size {
        let Some(index) = sources
            .iter()
            .enumerate()
            .filter_map(|(index, source)| source.buffer.front().map(|item| (index, item)))
            .min_by(|(_, left), (_, right)| {
                checkout_order::compare(&left.key, &right.key, sort, descending)
            })
            .map(|(index, _)| index)
        else {
            break;
        };
        let source = &mut sources[index];
        let Some(item) = source.buffer.pop_front() else {
            break;
        };
        source.cursor.resume = item.resume;
        source.emitted = Some(item.key.clone());
        // A lagging source's rows can sort before `last` (HS2-EN7JHZ); they never move the
        // keyset back. A caught-up source's row always becomes `last`, as before: its
        // order is the source's own, which `compare` need not reproduce on ties.
        let behind = (source.lagging || source.unavailable)
            && last.as_ref().is_some_and(|previous| {
                checkout_order::compare(&item.key, previous, sort, descending).is_lt()
            });
        if !behind {
            last = Some(item.key);
        }
        items.push(item.value);
        if source.buffer.is_empty() && items.len() < page_size {
            fill(index, source, page_size - items.len())?;
        }
    }
    // A continuation exists only when some source still has a row after `last`.
    for (index, source) in sources.iter_mut().enumerate() {
        fill(index, source, 1)?;
    }
    // HS2-EN7JHZ: an unavailable source keeps the traversal going so a later page reads it
    // again, but only while pages still make progress. An empty page that waits only on
    // unavailable sources ends here; its caller reports them, so the omission is not
    // silent, and a client paging to the end cannot spin on an outage.
    let retry = !items.is_empty() && sources.iter().any(|source| source.unavailable);
    let truncated = sources.iter().any(|source| !source.buffer.is_empty());
    let next_cursor = if retry || truncated {
        let behind = |position: &Option<MergeKey>| match (position, &last) {
            (Some(position), Some(last)) => {
                checkout_order::compare(position, last, sort, descending).is_lt()
            }
            (None, Some(_)) => true,
            _ => false,
        };
        let cursors = sources
            .iter()
            .map(|source| {
                if !(source.unavailable || source.lagging) {
                    return SourceCursor {
                        exhausted: source.buffer.is_empty(),
                        ..source.cursor.clone()
                    };
                }
                let (position, resume) = source.position();
                let lags = behind(&position);
                SourceCursor {
                    key: source.cursor.key.clone(),
                    resume: if lags {
                        resume
                    } else {
                        source.cursor.resume.clone()
                    },
                    exhausted: !source.unavailable && source.buffer.is_empty(),
                    lags,
                    after: if lags { position } else { None },
                }
            })
            .collect::<Vec<_>>();
        Some(encode_cursor(
            &cursors,
            sort,
            descending,
            filters,
            last.as_ref(),
        )?)
    } else {
        None
    };
    Ok(MergedPage {
        items,
        next_cursor,
        truncated,
    })
}

/// Checkout-wide navigation counts: the sum of every source's summary.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckoutTicketCounts {
    pub total: u64,
    pub queued: u64,
    pub backlog: u64,
    pub archive: u64,
    pub trash: u64,
    pub open: u64,
    pub up_next: u64,
    pub active: u64,
    /// Live claims on another host, excluded from this host’s tab ring (HS2-J5HH6J).
    #[serde(default)]
    pub remote_active: u64,
    pub started: u64,
    pub verified: u64,
    pub completed_today: u64,
    pub completion_trend: Vec<u64>,
    /// Each source's share of the completion numbers, so a view across projects that share
    /// only some sources can count each source once (HS2-AP1ZCS). Older servers omit it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceCompletion>,
}

/// One source's completion numbers within [`CheckoutTicketCounts`] (HS2-AP1ZCS).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceCompletion {
    /// Identifies the source across hosts: `instance:<store instance id>` for a Git store
    /// with one, `store:<id>` for legacy store metadata, or `connection:<id>` for a provider.
    pub source: String,
    pub started: u64,
    pub completed_today: u64,
    pub completion_trend: Vec<u64>,
}

impl CheckoutTicketCounts {
    /// Empty counts whose completion trend already has one zero bucket per day window, so
    /// every source kind (index or provider walk) reports the same trend length.
    #[must_use]
    pub fn for_days(day_starts: &[String]) -> Self {
        Self {
            completion_trend: vec![0; day_starts.len().saturating_sub(1)],
            ..Self::default()
        }
    }

    /// Add one source's summary, keeping its share under `source` (HS2-AP1ZCS).
    pub fn add_source(&mut self, source: impl Into<String>, summary: ProviderTicketSummary) {
        // Every share spans the counts' day window, as the summed trend does, whichever
        // summary (index or provider walk) produced it.
        let mut completion_trend = summary.completion_trend.clone();
        if completion_trend.len() < self.completion_trend.len() {
            completion_trend.resize(self.completion_trend.len(), 0);
        }
        self.sources.push(SourceCompletion {
            source: source.into(),
            started: summary.started,
            completed_today: summary.completed_today,
            completion_trend,
        });
        self.add(summary);
    }

    pub fn add(&mut self, summary: ProviderTicketSummary) {
        self.total += summary.total;
        self.queued += summary.queued;
        self.backlog += summary.backlog;
        self.archive += summary.archive;
        self.trash += summary.trash;
        self.open += summary.open;
        self.up_next += summary.up_next;
        self.active += summary.active;
        self.remote_active += summary.remote_active;
        self.started += summary.started;
        self.verified += summary.verified;
        self.completed_today += summary.completed_today;
        if self.completion_trend.len() < summary.completion_trend.len() {
            self.completion_trend
                .resize(summary.completion_trend.len(), 0);
        }
        for (index, count) in summary.completion_trend.into_iter().enumerate() {
            self.completion_trend[index] += count;
        }
    }
}

/// The paged checkout envelope shared by the server and the serverless MCP backend.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CheckoutTicketPage {
    pub items: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    /// Navigation counts, or an explicit `null` when the caller passed `counts=false`
    /// (HS2-VPEAM4): walkers that ignore counts skip a full summary read per page.
    pub counts: Option<CheckoutTicketCounts>,
    /// External sources omitted because their read failed. Healthy sources remain usable.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_errors: Vec<String>,
}

/// Parse the `counts` page parameter: absent or `true` computes counts, `false` omits them.
///
/// # Errors
/// [`CheckoutPageError::InvalidCounts`] for any other value.
pub fn wants_counts(value: Option<&str>) -> Result<bool, CheckoutPageError> {
    match value {
        None | Some("true") => Ok(true),
        Some("false") => Ok(false),
        Some(_) => Err(CheckoutPageError::InvalidCounts),
    }
}

/// The eight day boundaries (seven local days plus tomorrow's start) the completion trend
/// buckets use: the caller's `summary_days`, or the last seven UTC days.
///
/// # Errors
/// [`CheckoutPageError::InvalidSummaryDays`] for a malformed `summary_days`.
pub fn completion_day_starts(
    value: Option<&str>,
    now: OffsetDateTime,
) -> Result<Vec<String>, CheckoutPageError> {
    if let Some(value) = value {
        let starts = value.split(',').map(str::to_owned).collect::<Vec<_>>();
        if starts.len() != 8
            || starts
                .iter()
                .any(|start| OffsetDateTime::parse(start, &Rfc3339).is_err())
            || starts.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(CheckoutPageError::InvalidSummaryDays);
        }
        return Ok(starts);
    }
    let today = now.replace_time(time::Time::MIDNIGHT);
    (0..=7)
        .map(|index| {
            (today - time::Duration::days(6 - index))
                .format(&Rfc3339)
                .map_err(|error| CheckoutPageError::Internal(error.to_string()))
        })
        .collect()
}

/// The hosted-provider sources a checkout-wide read merges, in link order: every non-git
/// source unless the caller restricted the read to git (`source=git`), and never a
/// disabled connection, which is left out of the merged view rather than failing it
/// (HS2-SF6W34). The server and the serverless MCP backend both select through here, so
/// their cursor source sets (and therefore cursors) agree (HS2-DX78E7).
///
/// # Errors
/// Whatever `disabled` returns for an unreadable connection registry.
pub fn merged_external_sources<E>(
    checkout: &crate::checkouts::Checkout,
    git_only: bool,
    mut disabled: impl FnMut(&str) -> Result<bool, E>,
) -> Result<Vec<&crate::checkouts::TicketSource>, E> {
    let mut sources = Vec::new();
    for source in checkout
        .sources
        .iter()
        .filter(|source| source.is_external_provider() && !git_only)
    {
        if !disabled(&source.connection_id)? {
            sources.push(source);
        }
    }
    Ok(sources)
}

/// One `source_errors` entry: the omitted connection id and a sanitized reason.
#[must_use]
pub fn source_error(connection_id: &str, message: &str) -> String {
    format!("{connection_id}: {message}")
}

/// Response header on an unpaged checkout array read naming the sources it omitted:
/// the same `source_errors` entries a paged envelope carries, as a JSON array of
/// strings (HS2-2MHFEB). The array body stays unchanged for older clients.
pub const SOURCE_ERRORS_HEADER: &str = "x-hotsheet-source-errors";

/// Longest entry, in characters, the header carries; a longer reason is cut and ends
/// with `...` so one verbose provider message cannot exceed proxy header limits.
pub const SOURCE_ERRORS_HEADER_ENTRY_MAX_CHARS: usize = 512;

/// Encode `source_errors` for [`SOURCE_ERRORS_HEADER`]. The value is JSON with every
/// character outside printable ASCII escaped as `\uXXXX`, so it is always a legal
/// header value and decodes to the original (capped) entries.
#[must_use]
pub fn encode_source_errors_header(source_errors: &[String]) -> String {
    use std::fmt::Write as _;
    let capped: Vec<String> = source_errors
        .iter()
        .map(|entry| {
            if entry.chars().count() <= SOURCE_ERRORS_HEADER_ENTRY_MAX_CHARS {
                entry.clone()
            } else {
                let mut cut: String = entry
                    .chars()
                    .take(SOURCE_ERRORS_HEADER_ENTRY_MAX_CHARS - 3)
                    .collect();
                cut.push_str("...");
                cut
            }
        })
        .collect();
    let json = serde_json::to_string(&capped).unwrap_or_else(|_| "[]".to_owned());
    let mut out = String::with_capacity(json.len());
    for character in json.chars() {
        if (' '..='~').contains(&character) {
            out.push(character);
        } else {
            let mut units = [0_u16; 2];
            for unit in character.encode_utf16(&mut units) {
                let _ = write!(out, "\\u{unit:04x}"); // writing to a String cannot fail
            }
        }
    }
    out
}

/// Decode a [`SOURCE_ERRORS_HEADER`] value; `None` when it is not a JSON string array,
/// so a malformed header degrades to an unnamed partial result.
#[must_use]
pub fn decode_source_errors_header(value: &str) -> Option<Vec<String>> {
    serde_json::from_str(value).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// HS2-M9F08J: each page reads leases at its own time, so the time is not a filter.
    #[test]
    fn hs2_m9f08j_lifecycle_time_is_not_part_of_the_filter_fingerprint() {
        let query = |now: Option<&str>| TicketQuery {
            lifecycles: vec![crate::TicketLifecycle::Active],
            lifecycle_now: now.and_then(|raw| hotsheet_model::Timestamp::new(raw).instant()),
            ..Default::default()
        };
        assert_eq!(
            filter_fingerprint(&query(Some("2026-12-03T12:00:00Z")), None),
            filter_fingerprint(&query(Some("2026-12-03T12:05:00Z")), None)
        );
        assert_eq!(
            filter_fingerprint(&query(None), None),
            filter_fingerprint(&query(Some("2026-12-03T12:00:00Z")), None)
        );
        assert_ne!(
            filter_fingerprint(&query(None), None),
            filter_fingerprint(&TicketQuery::default(), None)
        );
    }

    fn key(source: &str, id: &str) -> MergeKey {
        MergeKey {
            native_id: id.into(),
            qualified_id: format!("{source}:{id}"),
            title: id.into(),
            updated_at: "2026-09-01T00:00:00Z".into(),
            ..Default::default()
        }
    }

    /// An in-memory source: rows sorted by id, some marked filtered.
    struct Fake {
        source: &'static str,
        ids: Vec<(&'static str, bool)>,
    }

    impl Fake {
        fn fetch(&self, request: SourceFetch<'_>, calls: &mut usize) -> SourceBatch {
            *calls += 1;
            let rows = self
                .ids
                .iter()
                .map(|(id, keep)| (key(self.source, id), *keep))
                .filter(|(key, _)| {
                    request.after.is_none_or(|after| {
                        checkout_order::compare(key, after, SortKey::Id, false).is_gt()
                    })
                })
                .collect::<Vec<_>>();
            let exhausted = rows.len() <= request.want;
            SourceBatch {
                rows: rows
                    .into_iter()
                    .take(request.want)
                    .map(|(key, keep)| SourceRow {
                        value: keep.then(|| json!({ "id": key.qualified_id.clone() })),
                        resume: Some(format!("hint-{}", key.native_id)),
                        key,
                    })
                    .collect(),
                exhausted,
                ..Default::default()
            }
        }
    }

    /// HS2-EN7JHZ: walk to the end with the given (source, read number) reads answering
    /// `unavailable`, reads counted from 1 per source. Returns each page's ids and whether
    /// the page saw a failure.
    fn walk_flaky(
        sources: &[Fake],
        page_size: usize,
        failing: &[(usize, usize)],
        descending: bool,
    ) -> Vec<(Vec<String>, bool)> {
        let keys = sources
            .iter()
            .map(|source| provider_source_key(source.source))
            .collect::<Vec<_>>();
        let mut reads = vec![0usize; sources.len()];
        let mut cursor = None;
        let mut pages = Vec::new();
        for _ in 0..50 {
            let mut failed = false;
            let page = merge_page::<CheckoutPageError>(
                &keys,
                cursor.as_deref(),
                SortKey::Id,
                descending,
                "f",
                page_size,
                |request| {
                    reads[request.source] += 1;
                    if failing.contains(&(request.source, reads[request.source])) {
                        failed = true;
                        return Ok(SourceBatch {
                            unavailable: true,
                            ..Default::default()
                        });
                    }
                    Ok(sources[request.source].read(request, descending))
                },
            )
            .unwrap();
            pages.push((
                page.items
                    .iter()
                    .map(|item| item["id"].as_str().unwrap().to_owned())
                    .collect(),
                failed,
            ));
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => return pages,
            }
        }
        panic!("the walk did not end: {pages:?}");
    }

    impl Fake {
        /// [`Fake::fetch`] in either direction.
        fn read(&self, request: SourceFetch<'_>, descending: bool) -> SourceBatch {
            let mut rows = self
                .ids
                .iter()
                .map(|(id, keep)| (key(self.source, id), *keep))
                .filter(|(key, _)| {
                    request.after.is_none_or(|after| {
                        checkout_order::compare(key, after, SortKey::Id, descending).is_gt()
                    })
                })
                .collect::<Vec<_>>();
            rows.sort_by(|left, right| {
                checkout_order::compare(&left.0, &right.0, SortKey::Id, descending)
            });
            let exhausted = rows.len() <= request.want;
            SourceBatch {
                rows: rows
                    .into_iter()
                    .take(request.want)
                    .map(|(key, keep)| SourceRow {
                        value: keep.then(|| json!({ "id": key.qualified_id.clone() })),
                        resume: Some(format!("hint-{}", key.native_id)),
                        key,
                    })
                    .collect(),
                exhausted,
                ..Default::default()
            }
        }
    }

    fn flaky_sources() -> [Fake; 2] {
        [
            Fake {
                source: "local",
                ids: vec![("1", true), ("3", true), ("5", true), ("7", true)],
            },
            Fake {
                source: "jira",
                ids: vec![("2", true), ("4", true), ("6", true)],
            },
        ]
    }

    fn all_ids(pages: &[(Vec<String>, bool)]) -> Vec<String> {
        let mut ids = pages
            .iter()
            .flat_map(|(ids, _)| ids.clone())
            .collect::<Vec<_>>();
        ids.sort();
        ids
    }

    /// HS2-EN7JHZ: a source that fails once mid-traversal is not marked exhausted. The page
    /// carries on without it, and the next page resumes it from its own position, so every
    /// row still arrives exactly once and the walk ends complete after it recovers.
    #[test]
    fn hs2_en7jhz_a_source_that_fails_once_resumes_with_nothing_skipped() {
        let expected = all_ids(&walk_flaky(&flaky_sources(), 2, &[], false));
        assert_eq!(
            expected,
            [
                "jira:2", "jira:4", "jira:6", "local:1", "local:3", "local:5", "local:7"
            ]
        );
        // Each read of Jira a walk makes fails once in turn: the first read (from the
        // top), a mid-page refill, and the continuation probe; in either direction.
        for descending in [false, true] {
            for fail_at in 1..=4 {
                for page_size in [1, 2, 3] {
                    let pages =
                        walk_flaky(&flaky_sources(), page_size, &[(1, fail_at)], descending);
                    assert_eq!(
                        all_ids(&pages),
                        expected,
                        "read {fail_at}, page size {page_size}, descending {descending}: {pages:?}"
                    );
                    if let Some(page) = pages.iter().position(|(_, failed)| *failed) {
                        assert!(page + 1 < pages.len(), "a later page follows: {pages:?}");
                        assert!(!pages.last().unwrap().1, "the last page is complete");
                    }
                }
            }
        }
    }

    /// HS2-EN7JHZ: the cursor after a failed read keeps the source unexhausted at its own
    /// position, even from the very top, and a caught-up source carries no position.
    #[test]
    fn hs2_en7jhz_the_cursor_records_the_lagging_position() {
        let keys = vec![provider_source_key("local"), provider_source_key("jira")];
        let sources = flaky_sources();
        let page =
            merge_page::<CheckoutPageError>(&keys, None, SortKey::Id, false, "f", 2, |request| {
                if request.source == 1 {
                    return Ok(SourceBatch {
                        unavailable: true,
                        ..Default::default()
                    });
                }
                Ok(sources[0].read(request, false))
            })
            .unwrap();
        let next = page.next_cursor.expect("the failed source is read again");
        let (_, cursors) = decode_cursor(Some(&next), &keys, SortKey::Id, false, "f").unwrap();
        assert!(!cursors[0].lags && cursors[0].after.is_none());
        assert!(cursors[1].lags, "{cursors:?}");
        assert!(!cursors[1].exhausted);
        assert_eq!(cursors[1].after, None, "from the top");
    }

    /// HS2-EN7JHZ: a source that stays down does not make the walk spin: a page that could
    /// emit nothing but waits on it ends the traversal (its caller reports the source).
    #[test]
    fn hs2_en7jhz_a_persistent_outage_ends_the_walk_instead_of_spinning() {
        let failing = (1..=50).map(|read| (1, read)).collect::<Vec<_>>();
        let pages = walk_flaky(&flaky_sources(), 2, &failing, false);
        assert_eq!(
            all_ids(&pages),
            ["local:1", "local:3", "local:5", "local:7"],
            "the available source's rows all arrive"
        );
        assert!(pages.iter().all(|(_, failed)| *failed));
        // Alone, a failed source answers one empty page with no continuation.
        let pages = walk_flaky(&flaky_sources()[1..], 2, &[(0, 1)], false);
        assert_eq!(pages, [(Vec::<String>::new(), true)]);
    }

    fn walk(sources: &[Fake], page_size: usize) -> (Vec<Vec<String>>, usize) {
        let keys = sources
            .iter()
            .map(|source| git_source_key(source.source))
            .collect::<Vec<_>>();
        let mut cursor = None;
        let mut pages = Vec::new();
        let mut calls = 0;
        loop {
            let page = merge_page::<CheckoutPageError>(
                &keys,
                cursor.as_deref(),
                SortKey::Id,
                false,
                "f",
                page_size,
                |request| Ok(sources[request.source].fetch(request, &mut calls)),
            )
            .unwrap();
            pages.push(
                page.items
                    .iter()
                    .map(|item| item["id"].as_str().unwrap().to_owned())
                    .collect(),
            );
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        (pages, calls)
    }

    #[test]
    fn merge_page_interleaves_sources_and_resumes_across_pages() {
        let sources = [
            Fake {
                source: "a",
                ids: vec![("1", true), ("3", true), ("5", true)],
            },
            Fake {
                source: "b",
                ids: vec![("2", true), ("4", true)],
            },
        ];
        let (pages, _) = walk(&sources, 2);
        assert_eq!(pages, [vec!["a:1", "b:2"], vec!["a:3", "b:4"], vec!["a:5"]]);
    }

    #[test]
    fn filtered_rows_advance_the_source_without_being_emitted() {
        let sources = [Fake {
            source: "a",
            ids: vec![("1", false), ("2", false), ("3", true), ("4", false)],
        }];
        let (pages, _) = walk(&sources, 1);
        assert_eq!(
            pages,
            [vec!["a:3"]],
            "no empty trailing page for filtered tail"
        );
    }

    #[test]
    fn empty_sources_yield_one_empty_page() {
        let (pages, _) = walk(&[], 5);
        assert_eq!(pages, [Vec::<String>::new()]);
        let (pages, _) = walk(
            &[Fake {
                source: "a",
                ids: vec![],
            }],
            5,
        );
        assert_eq!(pages, [Vec::<String>::new()]);
    }

    #[test]
    fn a_non_advancing_source_fails_instead_of_looping() {
        let error = merge_page::<CheckoutPageError>(
            &[git_source_key("a")],
            None,
            SortKey::Id,
            false,
            "f",
            3,
            |_| Ok(SourceBatch::default()),
        )
        .unwrap_err();
        assert_eq!(error, CheckoutPageError::NonAdvancing);
    }

    #[test]
    fn exhausted_sources_are_not_refetched_on_later_pages() {
        let sources = [
            Fake {
                source: "a",
                ids: vec![("1", true)],
            },
            Fake {
                source: "b",
                ids: (2..40)
                    .map(|n| (Box::leak(format!("{n:02}").into_boxed_str()) as &str, true))
                    .collect(),
            },
        ];
        let (pages, calls) = walk(&sources, 10);
        assert_eq!(pages.iter().map(Vec::len).sum::<usize>(), 39);
        // `a` is read once; `b` about twice per page (page batch + continuation probe).
        assert!(calls <= 1 + 2 * pages.len(), "{calls} fetches");
    }

    #[test]
    fn merge_cursor_round_trips_every_source_and_rejects_a_changed_source_set() {
        let sources = vec![
            SourceCursor {
                key: "git:local".into(),
                resume: None,
                exhausted: false,
                ..Default::default()
            },
            SourceCursor {
                key: "provider:remote".into(),
                resume: Some("https://api.example/issues?page=3".into()),
                exhausted: true,
                ..Default::default()
            },
        ];
        let last = MergeKey {
            native_id: "01ARZ3NDEKTSV4RRFFQ69G5FAV".into(),
            qualified_id: "local:01ARZ3NDEKTSV4RRFFQ69G5FAV".into(),
            title: "Boundary".into(),
            updated_at: "2026-09-01T00:00:00Z".into(),
            ..Default::default()
        };
        let keys = ["git:local".to_string(), "provider:remote".to_string()];
        let encoded =
            encode_cursor(&sources, SortKey::Priority, true, "filters-a", Some(&last)).unwrap();
        assert!(encoded.starts_with("v3."));
        let (decoded_last, decoded) =
            decode_cursor(Some(&encoded), &keys, SortKey::Priority, true, "filters-a").unwrap();
        assert_eq!(
            decoded_last.as_ref(),
            Some(&last),
            "the value keyset round-trips"
        );
        assert_eq!(decoded, sources);
        let reversed_keys = [keys[1].clone(), keys[0].clone()];
        let (reversed_last, reversed) = decode_cursor(
            Some(&encoded),
            &reversed_keys,
            SortKey::Priority,
            true,
            "filters-a",
        )
        .unwrap();
        assert_eq!(reversed_last, decoded_last);
        assert_eq!(reversed, [sources[1].clone(), sources[0].clone()]);
        let stale = |result: Result<_, CheckoutPageError>| {
            assert_eq!(result.unwrap_err(), CheckoutPageError::StaleCursor);
        };
        stale(decode_cursor(
            Some(&encoded),
            &["git:local".into(), "provider:renamed".into()],
            SortKey::Priority,
            true,
            "filters-a",
        ));
        stale(decode_cursor(
            Some(&encoded),
            &[keys[0].clone(), keys[0].clone()],
            SortKey::Priority,
            true,
            "filters-a",
        ));
        stale(decode_cursor(
            Some(&encoded),
            &keys,
            SortKey::Priority,
            true,
            "filters-b",
        ));
        stale(decode_cursor(
            Some(&encoded),
            &keys,
            SortKey::Title,
            true,
            "filters-a",
        ));
        stale(decode_cursor(
            Some(&encoded),
            &keys,
            SortKey::Priority,
            false,
            "filters-a",
        ));
        // Row-identity cursors from before value keysets cannot be reinterpreted.
        stale(decode_cursor(
            Some("v1.7b7d"),
            &keys,
            SortKey::Priority,
            true,
            "filters-a",
        ));
        let old_order = serde_json::to_vec(&MergeCursor {
            version: ORIGINAL_KEYSET_VERSION,
            sort: "priority".into(),
            descending: true,
            filters: "filters-a".into(),
            last: Some(last),
            sources: sources.clone(),
        })
        .unwrap();
        let old_order = format!(
            "v2.{}",
            old_order
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        );
        // Even structurally valid value keys from the lexical order must restart.
        stale(decode_cursor(
            Some(&old_order),
            &keys,
            SortKey::Priority,
            true,
            "filters-a",
        ));
        let id_cursor = encode_cursor(&sources, SortKey::Id, false, "", None).unwrap();
        assert!(id_cursor.starts_with("v2."));
        assert!(decode_cursor(Some(&id_cursor), &keys, SortKey::Id, false, "").is_ok());
        for garbage in ["v3.zz", "v3.abc", "v3.7b7d", "v3.é0", "nonsense"] {
            assert_eq!(
                decode_cursor(Some(garbage), &keys, SortKey::Priority, true, "filters-a")
                    .unwrap_err(),
                CheckoutPageError::InvalidCursor,
                "{garbage}"
            );
        }
    }

    #[test]
    fn counts_parameter_is_an_explicit_boolean_and_omitted_counts_serialize_as_null() {
        assert_eq!(wants_counts(None), Ok(true));
        assert_eq!(wants_counts(Some("true")), Ok(true));
        assert_eq!(wants_counts(Some("false")), Ok(false));
        assert_eq!(
            wants_counts(Some("0")),
            Err(CheckoutPageError::InvalidCounts)
        );
        let page = serde_json::to_value(CheckoutTicketPage::default()).unwrap();
        assert_eq!(page, json!({ "items": [], "counts": null }));
    }

    #[test]
    fn hs2_ap1zcs_add_source_keeps_each_share_and_the_checkout_total() {
        let days = ["d0", "d1", "d2"].map(String::from);
        let mut counts = CheckoutTicketCounts::for_days(&days);
        counts.add_source(
            "instance:A",
            ProviderTicketSummary {
                started: 2,
                completed_today: 1,
                completion_trend: vec![1, 0],
                ..ProviderTicketSummary::default()
            },
        );
        counts.add_source(
            "connection:gh",
            ProviderTicketSummary {
                started: 1,
                completed_today: 3,
                completion_trend: vec![0, 3],
                ..ProviderTicketSummary::default()
            },
        );
        assert_eq!((counts.started, counts.completed_today), (3, 4));
        assert_eq!(counts.completion_trend, [1, 3]);
        counts.add_source("store:empty", ProviderTicketSummary::default());
        assert_eq!(
            counts.sources[2].completion_trend,
            [0, 0],
            "padded to the day window"
        );
        counts.sources.pop();
        let shares: Vec<_> = counts
            .sources
            .iter()
            .map(|share| (share.source.as_str(), share.started, share.completed_today))
            .collect();
        assert_eq!(shares, [("instance:A", 2, 1), ("connection:gh", 1, 3)]);
        // Counts without shares (an older peer's) still serialize as before.
        let plain = serde_json::to_value(CheckoutTicketCounts::default()).unwrap();
        assert!(plain.get("sources").is_none());
    }

    #[test]
    fn counts_sum_summaries_and_widen_the_trend() {
        let days = ["d0", "d1", "d2"].map(String::from);
        assert_eq!(
            CheckoutTicketCounts::for_days(&days).completion_trend,
            [0, 0]
        );
        let mut counts = CheckoutTicketCounts::for_days(&days);
        counts.add(ProviderTicketSummary {
            total: 2,
            active: 2,
            remote_active: 1,
            open: 1,
            completion_trend: vec![1, 0],
            ..Default::default()
        });
        counts.add(ProviderTicketSummary {
            total: 3,
            active: 3,
            remote_active: 2,
            trash: 1,
            completion_trend: vec![0, 2, 5],
            ..Default::default()
        });
        assert_eq!(counts.total, 5);
        // HS2-J5HH6J: aggregate both counts across sources without changing total activity.
        assert_eq!((counts.active, counts.remote_active), (5, 3));
        assert_eq!(counts.open, 1);
        assert_eq!(counts.trash, 1);
        assert_eq!(counts.completion_trend, [1, 2, 5]);
    }

    #[test]
    fn day_starts_default_to_seven_utc_days_and_validate_input() {
        let now = OffsetDateTime::parse("2026-09-25T13:00:00Z", &Rfc3339).unwrap();
        let starts = completion_day_starts(None, now).unwrap();
        assert_eq!(starts.len(), 8);
        assert_eq!(starts[6], "2026-09-25T00:00:00Z");
        assert_eq!(starts[7], "2026-09-26T00:00:00Z");
        let joined = starts.join(",");
        assert_eq!(completion_day_starts(Some(&joined), now).unwrap(), starts);
        for bad in [
            "",
            "2026-09-25T00:00:00Z",
            &starts.iter().rev().cloned().collect::<Vec<_>>().join(","),
        ] {
            assert_eq!(
                completion_day_starts(Some(bad), now).unwrap_err(),
                CheckoutPageError::InvalidSummaryDays
            );
        }
    }

    /// HS2-DX78E7: the server and the serverless backend select the same hosted sources,
    /// so their cursor source sets agree; disabled connections and `source=git` reads
    /// leave external sources out instead of reporting them as omitted.
    #[test]
    fn hs2_dx78e7_merged_external_sources_skip_git_disabled_and_git_only_reads() {
        let checkout: crate::checkouts::Checkout = serde_json::from_value(json!({
            "id": "project-0000",
            "root": "/synthetic/project",
            "alias": "project",
            "sources": [
                {"connection_id": "local", "provider": "git", "locator": "/synthetic/store"},
                {"connection_id": "gh-on", "provider": "github", "locator": "acme/one"},
                {"connection_id": "gh-off", "provider": "github", "locator": "acme/two"},
                {"connection_id": "jira-on", "provider": "jira", "locator": "ENG"}
            ]
        }))
        .unwrap();
        let disabled = |id: &str| Ok::<_, ()>(id == "gh-off");
        let ids = |sources: Vec<&crate::checkouts::TicketSource>| {
            sources
                .into_iter()
                .map(|source| source.connection_id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(merged_external_sources(&checkout, false, disabled).unwrap()),
            ["gh-on", "jira-on"]
        );
        assert!(
            merged_external_sources(&checkout, true, disabled)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            merged_external_sources(&checkout, false, |_| Err::<bool, _>("unreadable")),
            Err("unreadable")
        );
        assert_eq!(source_error("gh-on", "offline"), "gh-on: offline");
    }

    /// HS2-2MHFEB: the unpaged header round-trips `source_errors` as printable ASCII,
    /// caps a long entry, and rejects a malformed value.
    #[test]
    fn hs2_2mhfeb_source_errors_header_round_trips_as_ascii() {
        let entries = vec![
            source_error("gh-on", "rate limited \"quoted\" \\ path"),
            source_error("jira-é", "Zeitüberschreitung 🚫\ttab\u{7f}"),
        ];
        let encoded = encode_source_errors_header(&entries);
        assert!(
            encoded.chars().all(|c| (' '..='~').contains(&c)),
            "{encoded}"
        );
        assert_eq!(decode_source_errors_header(&encoded), Some(entries));
        assert_eq!(encode_source_errors_header(&[]), "[]");
        assert_eq!(decode_source_errors_header("[]"), Some(Vec::new()));

        let long = format!(
            "gh-on: {}",
            "é".repeat(SOURCE_ERRORS_HEADER_ENTRY_MAX_CHARS)
        );
        let decoded =
            decode_source_errors_header(&encode_source_errors_header(std::slice::from_ref(&long)))
                .unwrap();
        assert_eq!(
            decoded[0].chars().count(),
            SOURCE_ERRORS_HEADER_ENTRY_MAX_CHARS
        );
        assert!(decoded[0].ends_with("..."));
        assert!(long.starts_with(decoded[0].trim_end_matches("...")));
        let exact = "x".repeat(SOURCE_ERRORS_HEADER_ENTRY_MAX_CHARS);
        assert_eq!(
            decode_source_errors_header(&encode_source_errors_header(std::slice::from_ref(&exact))),
            Some(vec![exact])
        );

        for malformed in ["", "true", "{\"a\":1}", "[1]", "[\"open"] {
            assert_eq!(decode_source_errors_header(malformed), None, "{malformed}");
        }
    }
}
