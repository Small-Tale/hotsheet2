//! Scheduled project activity digests (HS2-0JTWR2, slice 2 of HS2-D33WPH).
//!
//! The notification router's existing minute tick calls [`send_due`]; there is no timer or
//! network polling of its own. For every hosted store and each checkout that links it with a
//! `digest.schedule`, a due digest is built from the store's index for `[last_sent, now)`
//! (`hotsheet_index::digest`) and dispatched as the `digest` notification event. A window
//! without activity sends nothing. `last_sent` and the last few digests are recorded in the
//! machine home, written before dispatch so a crash skips a digest rather than repeating it.

use std::path::{Path, PathBuf};

use hotsheet_notify::{DeliveryRecord, EventKind, Message, NotificationConfig};
use hotsheet_sync::LockExt;
use hotsheet_ticketing::Scope;
use hotsheet_ticketing::digest_schedule::{DIGEST_SCHEDULE_SETTING, Due, due, parse};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::AppState;

/// How many recent digests each checkout keeps for the Digest view (HS2-5C5JC6).
pub const RECENT_DIGESTS: usize = 10;

/// One checkout's digest record in the machine home.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestRecord {
    /// The end of the last window, RFC 3339; absent until the first baseline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_sent: Option<String>,
    /// Newest first: the digests that had activity and were sent.
    #[serde(default)]
    pub recent: Vec<hotsheet_index::digest::Digest>,
}

fn record_path(home: &Path, checkout: &str) -> PathBuf {
    home.join("digests").join(format!("{checkout}.json"))
}

/// A checkout's record; a missing or unreadable file reads as empty.
pub fn read_record(home: &Path, checkout: &str) -> DigestRecord {
    std::fs::read(record_path(home, checkout))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write_record(home: &Path, checkout: &str, record: &DigestRecord) -> std::io::Result<()> {
    let path = record_path(home, checkout);
    std::fs::create_dir_all(path.parent().unwrap_or(home))?;
    let bytes = serde_json::to_vec_pretty(record).map_err(std::io::Error::other)?;
    // HS2-13KK94: publish through the shared atomic helper.
    let mut staged = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(home))?;
    std::io::Write::write_all(&mut staged, &bytes)?;
    hotsheet_sync::files::persist(staged, &path).map(|_| ())
}

fn to_jiff(instant: OffsetDateTime) -> jiff::Timestamp {
    jiff::Timestamp::from_second(instant.unix_timestamp()).unwrap_or(jiff::Timestamp::UNIX_EPOCH)
}

fn rfc3339(instant: OffsetDateTime) -> String {
    instant.format(&Rfc3339).unwrap_or_default()
}

/// HS2-JK134R: the server's stored CI runs in the shape the digest reads.
fn cached_ci_runs(
    runs: &crate::ci_status::CiRunsByCheckout,
) -> hotsheet_index::digest::CachedCiRuns {
    runs.iter()
        .map(|(checkout, runs)| {
            let cached = runs
                .iter()
                .map(|run| hotsheet_index::digest::CachedCiRun {
                    status: serde_json::to_value(run.status)
                        .ok()
                        .and_then(|value| value.as_str().map(str::to_owned))
                        .unwrap_or_default(),
                    branch: run.branch.clone(),
                    sha: run.sha.clone(),
                    run_url: run.run_url.clone(),
                    workflow: run.workflow.clone(),
                    finished_at_ms: run.finished_at_ms,
                    reported_at_ms: run.reported_at_ms,
                })
                .collect();
            (checkout.clone(), cached)
        })
        .collect()
}

/// Send every digest due at `now`. Returns the deliveries, for tests and logs.
pub fn send_due(state: &AppState, now: OffsetDateTime) -> Vec<DeliveryRecord> {
    let home = state.machine_home().to_path_buf();
    let mut messages = Vec::new();
    for (store_id, root) in state.host.locations() {
        for checkout in crate::notification_router::linked(state, &root) {
            let settings = checkout.settings();
            let Ok(Some(value)) = settings.get(DIGEST_SCHEDULE_SETTING, Scope::Shared) else {
                continue;
            };
            let schedule = match parse(&value) {
                Ok(Some(schedule)) => schedule,
                Ok(None) => continue,
                Err(reason) => {
                    tracing::warn!(checkout = checkout.id, reason, "digest schedule is invalid");
                    continue;
                }
            };
            let zone = hotsheet_ticketing::project_time_zone::project_time_zone(&settings)
                .map(|zone| zone.zone)
                .unwrap_or(jiff::tz::TimeZone::UTC);
            let mut record = read_record(&home, &checkout.id);
            let last = record
                .last_sent
                .as_deref()
                .and_then(|raw| OffsetDateTime::parse(raw, &Rfc3339).ok());
            match due(schedule, last.map(to_jiff), to_jiff(now), &zone) {
                Due::No => continue,
                Due::Baseline => {
                    record.last_sent = Some(rfc3339(now));
                    if let Err(error) = write_record(&home, &checkout.id, &record) {
                        tracing::warn!(checkout = checkout.id, %error, "could not record digest baseline");
                    }
                    continue;
                }
                Due::Send => {}
            }
            let Some(since) = last else { continue };
            let Some(entry) = state.host.get(&store_id) else {
                continue;
            };
            let built = {
                let index = entry.index.lock_or_recover();
                hotsheet_index::digest::build(&index, &entry.store, since, now)
            };
            let mut digest = match built {
                Ok(digest) => digest,
                Err(error) => {
                    tracing::warn!(checkout = checkout.id, %error, "could not build the digest");
                    continue;
                }
            };
            // HS2-JK134R: main CI runs every checkout linking the store reported.
            let linked: Vec<String> = crate::notification_router::linked(state, &root)
                .into_iter()
                .map(|linked| linked.id)
                .collect();
            digest.main_ci = state.ci_reports.with_runs(&home, |runs| {
                hotsheet_index::digest::main_ci_runs(&cached_ci_runs(runs), &linked, since, now)
            });
            record.last_sent = Some(rfc3339(now));
            if !digest.is_empty() {
                record.recent.insert(0, digest.clone());
                record.recent.truncate(RECENT_DIGESTS);
            }
            // Written before dispatch: a crash after this skips one digest, never repeats it.
            if let Err(error) = write_record(&home, &checkout.id, &record) {
                tracing::warn!(checkout = checkout.id, %error, "could not record the digest; not sending it");
                continue;
            }
            if digest.is_empty() {
                continue;
            }
            let name = if checkout.alias.trim().is_empty() {
                root.file_name().map_or_else(
                    || checkout.id.clone(),
                    |name| name.to_string_lossy().into_owned(),
                )
            } else {
                checkout.alias.trim().to_owned()
            };
            let mut message = Message::new(EventKind::Digest, format!("Activity digest: {name}"));
            message.body = hotsheet_index::digest::render_text(&digest, &name);
            message.project = Some(checkout.id.clone());
            message.project_name = Some(name);
            message.store = Some(store_id.clone());
            message.checkouts = vec![checkout.id.clone()];
            message.dedupe_key = Some(format!("digest:{}:{}", checkout.id, digest.until));
            messages.push(message);
        }
    }
    if messages.is_empty() {
        return Vec::new();
    }
    match NotificationConfig::load(&home) {
        Ok(config) => crate::notification_router::deliver(state, &config, messages),
        Err(error) => {
            tracing::warn!(%error, "notification config is unreadable; digests were not sent");
            Vec::new()
        }
    }
}
