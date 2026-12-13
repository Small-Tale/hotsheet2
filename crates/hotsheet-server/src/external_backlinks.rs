//! Short-lived external duplicate reads. Hosted Git uses its own reverse index.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::http::StatusCode;
use hotsheet_model::CloseReason;
use hotsheet_sync::LockExt;
use hotsheet_ticketing::{ProviderError, wire::ApiTicket};

use crate::api_error::ApiError;

const BACKLINK_TTL: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum BacklinkScope {
    Injected,
    Native(String),
    Installed { binding: String, package: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BacklinkFailure {
    Authentication,
    RateLimited,
    Unavailable,
    SourceAdmission,
    Query,
}

impl BacklinkFailure {
    pub(crate) fn admission(error: ApiError) -> Self {
        match error.status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Self::Authentication,
            StatusCode::TOO_MANY_REQUESTS => Self::RateLimited,
            StatusCode::SERVICE_UNAVAILABLE => Self::Unavailable,
            _ => Self::SourceAdmission,
        }
    }

    pub(crate) fn query(error: ProviderError) -> Self {
        match error {
            ProviderError::Authentication { .. } => Self::Authentication,
            ProviderError::RateLimited { .. } => Self::RateLimited,
            ProviderError::Unavailable { .. } => Self::Unavailable,
            _ => Self::Query,
        }
    }
}

pub(crate) struct ExternalDuplicate {
    pub(crate) duplicate_of: String,
    pub(crate) connection_id: String,
    pub(crate) native_id: String,
    pub(crate) qualified_id: String,
    pub(crate) slug: String,
    pub(crate) title: String,
}

impl ExternalDuplicate {
    pub(crate) fn from_ticket(ticket: ApiTicket) -> Option<Self> {
        if ticket.close_reason != Some(CloseReason::Duplicate) {
            return None;
        }
        Some(Self {
            duplicate_of: ticket.duplicate_of?,
            connection_id: ticket.connection_id,
            native_id: ticket.native_id,
            qualified_id: ticket.qualified_id,
            slug: ticket.slug,
            title: ticket.title,
        })
    }
}

type Backlinks = Arc<[ExternalDuplicate]>;
type Slot = Arc<Mutex<Option<Cached>>>;

enum CachedValue {
    Rows(BacklinkScope, Backlinks),
    Failed(BacklinkFailure),
}

struct Cached {
    stored: Instant,
    value: CachedValue,
}

#[derive(Default)]
pub(crate) struct ExternalBacklinks {
    slots: Mutex<HashMap<String, Slot>>,
}

impl ExternalBacklinks {
    pub(crate) fn invalidate(&self, connection_id: &str) {
        // A fill already reading the old slot may finish, but it cannot populate the new slot.
        self.slots.lock_or_recover().remove(connection_id);
    }

    pub(crate) fn read<P>(
        &self,
        connection_id: &str,
        admit: impl FnOnce() -> Result<(P, Option<BacklinkScope>), BacklinkFailure>,
        query: impl FnOnce(P) -> Result<Vec<ExternalDuplicate>, BacklinkFailure>,
    ) -> Result<Backlinks, BacklinkFailure> {
        self.read_at(connection_id, admit, query, Instant::now)
    }

    fn read_at<P>(
        &self,
        connection_id: &str,
        admit: impl FnOnce() -> Result<(P, Option<BacklinkScope>), BacklinkFailure>,
        query: impl FnOnce(P) -> Result<Vec<ExternalDuplicate>, BacklinkFailure>,
        now: impl Fn() -> Instant,
    ) -> Result<Backlinks, BacklinkFailure> {
        let slot = self
            .slots
            .lock_or_recover()
            .entry(connection_id.to_owned())
            .or_default()
            .clone();
        let mut entry = slot.lock_or_recover();
        if entry
            .as_ref()
            .is_some_and(|cached| now().duration_since(cached.stored) >= BACKLINK_TTL)
        {
            *entry = None;
        }
        if let Some(Cached {
            value: CachedValue::Failed(failure),
            ..
        }) = entry.as_ref()
        {
            return Err(*failure);
        }
        // Only a currently admitted binding may reuse rows. Failures hold no source content.
        let result = admit().and_then(|(provider, scope)| {
            if let Some(Cached {
                value: CachedValue::Rows(cached_scope, rows),
                stored,
            }) = entry.as_ref()
                && Some(cached_scope) == scope.as_ref()
                && now().duration_since(*stored) < BACKLINK_TTL
            {
                return Ok(rows.clone());
            }
            let rows: Backlinks = query(provider)?.into();
            *entry = scope.map(|scope| Cached {
                stored: now(),
                value: CachedValue::Rows(scope, rows.clone()),
            });
            Ok(rows)
        });
        if let Err(failure) = result {
            tracing::warn!(%connection_id, error_class = ?failure, "external duplicate backlink query failed");
            *entry = Some(Cached {
                stored: now(),
                value: CachedValue::Failed(failure),
            });
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::mpsc;

    fn row(title: &str) -> ExternalDuplicate {
        ExternalDuplicate {
            duplicate_of: "test-connection:7".into(),
            connection_id: "test-connection".into(),
            native_id: "8".into(),
            qualified_id: "test-connection:8".into(),
            slug: "EX-8".into(),
            title: title.into(),
        }
    }

    #[test]
    fn hs2_4y06pa_reuses_rows_until_expiry_write_or_binding_change() {
        let cache = ExternalBacklinks::default();
        let time = Cell::new(Instant::now());
        let queries = Cell::new(0);
        let read = |source: &str, binding: &str, title: &str| {
            cache
                .read_at(
                    source,
                    || Ok(((), Some(BacklinkScope::Native(binding.into())))),
                    |()| {
                        queries.set(queries.get() + 1);
                        Ok(vec![row(title)])
                    },
                    || time.get(),
                )
                .unwrap()
        };

        assert_eq!(read("one", "old", "original")[0].title, "original");
        assert_eq!(read("two", "old", "other")[0].title, "other");
        time.set(time.get() + BACKLINK_TTL - Duration::from_nanos(1));
        assert_eq!(read("one", "old", "changed")[0].title, "original");
        assert_eq!(queries.get(), 2);
        let at_expiry = cache
            .read_at(
                "one",
                || {
                    time.set(time.get() + Duration::from_nanos(1));
                    Ok(((), Some(BacklinkScope::Native("old".into()))))
                },
                |()| {
                    queries.set(queries.get() + 1);
                    Ok(vec![row("changed")])
                },
                || time.get(),
            )
            .unwrap();
        assert_eq!(at_expiry[0].title, "changed");
        assert_eq!(
            read("two", "old", "other refreshed")[0].title,
            "other refreshed"
        );
        assert_eq!(queries.get(), 4);
        cache.invalidate("one");
        assert_eq!(read("one", "old", "written")[0].title, "written");
        assert_eq!(
            read("two", "old", "other ignored")[0].title,
            "other refreshed"
        );
        assert_eq!(
            read("one", "new", "credential changed")[0].title,
            "credential changed"
        );
        assert_eq!(queries.get(), 6);
    }

    #[test]
    fn hs2_4y06pa_negative_cache_logs_only_a_safe_class_once_per_window() {
        let cache = ExternalBacklinks::default();
        let time = Cell::new(Instant::now());
        let admissions = Cell::new(0);
        let output = Arc::new(Mutex::new(Vec::new()));
        struct Capture(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Capture {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock_or_recover().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let capture = output.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_writer(move || Capture(capture.clone()))
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            let read = || {
                cache.read_at(
                    "synthetic-source",
                    || {
                        admissions.set(admissions.get() + 1);
                        Ok(((), Some(BacklinkScope::Injected)))
                    },
                    |()| {
                        Err(BacklinkFailure::query(ProviderError::Authentication {
                            connection_id: "synthetic-source".into(),
                            message: "synthetic secret that must stay out of logs".into(),
                        }))
                    },
                    || time.get(),
                )
            };
            assert!(matches!(read(), Err(BacklinkFailure::Authentication)));
            assert!(matches!(read(), Err(BacklinkFailure::Authentication)));
            assert_eq!(admissions.get(), 1);
            time.set(time.get() + BACKLINK_TTL);
            assert!(matches!(read(), Err(BacklinkFailure::Authentication)));
            assert_eq!(admissions.get(), 2);
        });
        let buffer = output.lock_or_recover();
        let logs = std::str::from_utf8(&buffer).unwrap();
        assert_eq!(
            logs.matches("external duplicate backlink query failed")
                .count(),
            2,
            "{logs}"
        );
        assert_eq!(logs.matches("Authentication").count(), 2, "{logs}");
        assert_eq!(logs.matches("synthetic-source").count(), 2, "{logs}");
        assert!(!logs.contains("synthetic secret"));
    }

    #[test]
    fn hs2_4y06pa_invalidating_in_flight_fill_cannot_repopulate_current_slot() {
        let cache = ExternalBacklinks::default();
        std::thread::scope(|scope| {
            let (started, pending) = mpsc::channel();
            let (finished, release) = mpsc::channel();
            let cache = &cache;
            let previous = scope.spawn(move || {
                cache
                    .read(
                        "source",
                        || Ok(((), Some(BacklinkScope::Injected))),
                        |()| {
                            started.send(()).unwrap();
                            release.recv_timeout(Duration::from_secs(10)).unwrap();
                            Ok(vec![row("old")])
                        },
                    )
                    .unwrap()
            });
            pending.recv_timeout(Duration::from_secs(10)).unwrap();
            cache.invalidate("source");
            let get = |title| {
                cache
                    .read(
                        "source",
                        || Ok(((), Some(BacklinkScope::Injected))),
                        |()| Ok(vec![row(title)]),
                    )
                    .unwrap()
            };
            assert_eq!(get("after write")[0].title, "after write");
            finished.send(()).unwrap();
            assert_eq!(previous.join().unwrap()[0].title, "old");
            assert_eq!(get("must not refetch")[0].title, "after write");
        });
    }
}
