//! Metadata-only source diagnostics. Never resolve providers, credentials or tickets.
//!
//! HS2-SFQ7C0: an external source is **covered** only when every one of these holds,
//! and stays uncovered (fail-closed) when any is missing:
//!
//! 1. it is enabled, its descriptor validates and its checkout metadata agrees;
//! 2. it has an Up Next selector (`capabilities.up_next`: GitHub's label, a Jira
//!    source's per-source label; GitLab has none);
//! 3. it is bound to a claim backend, so process claims are real (HS2-3SJ8JX);
//! 4. a live server on this machine verified and re-read a signed delivery from this
//!    exact source (id, provider, locator and webhook key reference) during its current
//!    process (HS2-SGQ183, HS2-J3N1TR), published as a watch proof.
//!
//! A covered source leaves `uncovered_sources`; `finish drained` then reads its Up Next
//! and live claims once through [`super::ExternalQueueProbe`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use hotsheet_ticketing::watch_proofs::WatchProof;

use hotsheet_ticketing::{
    ProviderCapabilities, ProviderConnection, ProviderError, checkouts::Checkout,
};
use hotsheet_ticketing::{ProviderIdentity, ProviderKind};

use super::CoordinationError;
use super::contract::{CoverageGap, CoverageGapReason, SourceConfiguration, SourceSupport};

/// Keep the worker coordination contract for provider registry failures.
pub(super) fn provider_registry_conflict(error: ProviderError) -> CoordinationError {
    CoordinationError::Conflict(error.to_string())
}

impl super::Coordinator {
    /// Explain an existing foreign-source rejection without resolving its tickets or secrets.
    pub fn unsupported_source(&self, connection_id: &str) -> Result<String, CoordinationError> {
        let all_checkouts = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            self.registry_home.join("checkouts.json"),
        )
        .list()
        .map_err(|error| CoordinationError::Conflict(error.to_string()))?;
        let connections = project_connections(
            hotsheet_ticketing::ProviderConfigRegistry::for_store_in(
                &self.registry_home,
                &self.source,
            )
            .map_err(provider_registry_conflict)?
            .load()
            .map_err(provider_registry_conflict)?,
            &all_checkouts,
            &self.project_id,
        );
        let checkouts: Vec<_> = all_checkouts
            .into_iter()
            .filter(|c| c.id == self.project_id)
            .collect();
        let facts = ExternalFacts::load(&self.registry_home, &self.project, &connections);
        let reports = reports_with(None, &self.source, &connections, &checkouts, &facts);
        Ok(
            match reports.iter().find(|r| r.connection_id == connection_id) {
                Some(report) => format!(
                    "source '{connection_id}' ({}): {}; provider claim/handoff verification is unsupported (HS2-3ETJ26)",
                    report.provider,
                    if report.reasons.is_empty() {
                        // HS2-SFQ7C0: coverage fences drained; it does not admit mailbox work.
                        "covered for drained only".to_owned()
                    } else {
                        report.reasons.join(", ")
                    },
                ),
                None => format!(
                    "source '{connection_id}' is unknown to the configured source metadata; provider claim/handoff verification is unsupported (HS2-3ETJ26)"
                ),
            },
        )
    }
}

/// HS2-SFQ7C0: the runtime facts, beyond descriptor metadata, that can cover a source.
#[derive(Debug, Default)]
pub(super) struct ExternalFacts {
    /// Connections bound to a claim backend (the binding registry, metadata only).
    pub(super) bound: BTreeSet<String>,
    /// Live servers' watch proofs by connection id.
    pub(super) proofs: BTreeMap<String, Vec<WatchProof>>,
}

impl ExternalFacts {
    /// Read bindings and live watch proofs for `connections`' external sources. Reads
    /// local files only: no provider, credential or network access.
    pub(super) fn load(
        registry_home: &Path,
        project: &Path,
        connections: &[ProviderConnection],
    ) -> Self {
        let external: Vec<&ProviderConnection> = connections
            .iter()
            .filter(|c| !c.disabled && c.is_external_provider())
            .collect();
        if external.is_empty() {
            return Self::default();
        }
        // An unreadable binding registry binds nothing.
        let bound =
            hotsheet_ticketing::claim_backends::Registries::load(registry_home, Some(project))
                .map(|registries| {
                    external
                        .iter()
                        .filter(|c| {
                            registries
                                .source(std::slice::from_ref(&c.id))
                                .is_ok_and(|resolved| resolved.is_some())
                        })
                        .map(|c| c.id.clone())
                        .collect()
                })
                .unwrap_or_default();
        let live: BTreeSet<u32> = hotsheet_launch::external_launch::running_servers(registry_home)
            .into_iter()
            .map(|server| server.pid)
            .collect();
        let proofs =
            hotsheet_ticketing::watch_proofs::live_proofs(registry_home, |pid| live.contains(&pid));
        Self { bound, proofs }
    }

    /// Whether a live proof matches the connection as it is configured now. A changed
    /// locator or webhook key reference lapses an earlier proof.
    fn watch_live(&self, connection: &ProviderConnection) -> bool {
        let Some(secret_ref) = connection
            .settings
            .pointer("/webhook/secret")
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.is_empty())
        else {
            return false;
        };
        self.proofs.get(&connection.id).is_some_and(|proofs| {
            proofs.iter().any(|proof| {
                proof.provider == connection.provider
                    && proof.locator == connection.locator
                    && proof.secret_ref == secret_ref
            })
        })
    }
}

/// The machine's provider connections that belong to `project_id` (HS2-7QPJ05): every
/// connection except one that only other projects' checkouts link. A connection no
/// checkout links stays, so an unowned source still fences a project's drain.
pub(super) fn project_connections(
    connections: Vec<ProviderConnection>,
    checkouts: &[Checkout],
    project_id: &str,
) -> Vec<ProviderConnection> {
    let linked = |id: &str, own: bool| {
        checkouts.iter().any(|checkout| {
            (checkout.id == project_id) == own
                && checkout
                    .sources
                    .iter()
                    .any(|source| source.connection_id == id)
        })
    };
    connections
        .into_iter()
        .filter(|connection| linked(&connection.id, true) || !linked(&connection.id, false))
        .collect()
}

fn describe(connection: &ProviderConnection, facts: &ExternalFacts) -> SourceSupport {
    let descriptor = hotsheet_extsync::descriptor(connection);
    let mut report = SourceSupport {
        connection_id: connection.id.clone(),
        provider: connection.provider.clone(),
        configuration: SourceConfiguration::Ready,
        // Write-behind depends on the host's outbox, which this report cannot see; `/providers`
        // reports the effective value (HS2-15RTJ9, the HS2-50WV61 serverless rule).
        capabilities: descriptor.ok().map(|d| ProviderCapabilities {
            write_behind: false,
            ..d.capabilities
        }),
        native_query: false,
        evidence_read: false,
        queue_observed: false,
        claim_verification: false,
        event_subscription: false,
        reasons: Vec::new(),
        up_next_label: None,
    };
    if let Some(capabilities) = &report.capabilities {
        report.native_query = true;
        report.evidence_read = capabilities.notes;
        if capabilities.up_next {
            // HS2-W95F5Z: the label that queues an issue, read from metadata alone.
            report.up_next_label = hotsheet_extsync::up_next_label(connection);
        } else {
            report.reasons.push("up_next_unsupported".into());
        }
        // HS2-SFQ7C0: process claims come from a bound claim backend (HS2-3SJ8JX).
        report.claim_verification = capabilities.claims || facts.bound.contains(&connection.id);
        if !report.claim_verification {
            report.reasons.push("native_claims_unsupported".into());
        }
        report.event_subscription = facts.watch_live(connection);
        if !report.event_subscription {
            report
                .reasons
                .push("coordination_events_unavailable".into());
        }
    } else {
        report.configuration = SourceConfiguration::Invalid;
        report
            .reasons
            .push("provider_descriptor_unavailable".into());
    }
    if connection.disabled {
        report.configuration = SourceConfiguration::Disabled;
        report.reasons.insert(0, "source_disabled".into());
    }
    report
}

fn local(connection_id: String, selected: bool) -> SourceSupport {
    SourceSupport {
        connection_id,
        provider: "git".into(),
        configuration: SourceConfiguration::Ready,
        capabilities: Some(ProviderCapabilities::git()),
        native_query: true,
        evidence_read: true,
        queue_observed: selected,
        claim_verification: selected,
        event_subscription: selected,
        reasons: if selected {
            Vec::new()
        } else {
            vec!["additional_local_source_not_observed".into()]
        },
        up_next_label: None,
    }
}

/// Reuse the exact enumeration inputs used for uncovered-source fencing. No store is
/// opened here; selected-source facts already came from the existing local snapshot.
#[cfg(test)]
pub(super) fn reports(
    selected: Option<&str>,
    source_path: &Path,
    connections: &[ProviderConnection],
    checkouts: &[Checkout],
) -> Vec<SourceSupport> {
    reports_with(
        selected,
        source_path,
        connections,
        checkouts,
        &ExternalFacts::default(),
    )
}

/// [`reports`] with the runtime facts that can cover an external source (HS2-SFQ7C0).
pub(super) fn reports_with(
    selected: Option<&str>,
    source_path: &Path,
    connections: &[ProviderConnection],
    checkouts: &[Checkout],
    facts: &ExternalFacts,
) -> Vec<SourceSupport> {
    let mut reports: BTreeMap<String, SourceSupport> = connections
        .iter()
        .map(|c| (c.id.clone(), describe(c, facts)))
        .collect();
    for checkout in checkouts {
        for source in &checkout.sources {
            if let Some(report) = reports.get_mut(&source.connection_id) {
                if report.configuration != SourceConfiguration::Disabled
                    && connections.iter().any(|c| {
                        c.id == source.connection_id
                            && (c.provider != source.provider || c.locator != source.locator)
                    })
                {
                    report.configuration = SourceConfiguration::Reconfigured;
                    report
                        .reasons
                        .push("checkout_source_metadata_mismatch".into());
                }
            } else if source.is_native_store() {
                let exists = hotsheet_sync::paths::canonicalize(Path::new(&source.locator)).is_ok();
                let mut report = local(source.connection_id.clone(), false);
                if !exists {
                    report.configuration = SourceConfiguration::Missing;
                    report.reasons.push("local_source_path_unavailable".into());
                }
                reports.insert(source.connection_id.clone(), report);
            } else {
                reports.insert(
                    source.connection_id.clone(),
                    SourceSupport {
                        connection_id: source.connection_id.clone(),
                        provider: source.provider.clone(),
                        configuration: SourceConfiguration::Missing,
                        capabilities: None,
                        native_query: false,
                        evidence_read: false,
                        queue_observed: false,
                        claim_verification: false,
                        event_subscription: false,
                        reasons: vec!["connection_metadata_missing".into()],
                        up_next_label: None,
                    },
                );
            }
        }
        for path in &checkout.stores {
            if hotsheet_sync::paths::canonicalize(Path::new(path))
                .ok()
                .as_deref()
                != Some(source_path)
            {
                use sha2::{Digest, Sha256};
                let id = format!("{:x}", Sha256::digest(path.as_bytes()));
                reports.entry(id.clone()).or_insert_with(|| {
                    let mut report = local(id, false);
                    if hotsheet_sync::paths::canonicalize(Path::new(path)).is_err() {
                        report.configuration = SourceConfiguration::Missing;
                        report.reasons.push("local_source_path_unavailable".into());
                    }
                    report
                });
            }
        }
    }
    if let Some(selected) = selected {
        let mut report = local(selected.to_owned(), true);
        if reports.get(selected).is_some_and(|previous| {
            previous.is_external_provider() || previous.configuration != SourceConfiguration::Ready
        }) {
            report.configuration = SourceConfiguration::Reconfigured;
            report
                .reasons
                .push("selected_source_metadata_conflict".into());
        }
        reports.insert(selected.to_owned(), report);
    }
    // HS2-SFQ7C0: only a source every coverage condition holds for is observed; a
    // disabled, mismatched or otherwise reasoned source stays uncovered.
    for report in reports.values_mut() {
        if report.is_external_provider() {
            report.queue_observed = report.configuration == SourceConfiguration::Ready
                && report.reasons.is_empty()
                && report.capabilities.as_ref().is_some_and(|c| c.up_next)
                && report.claim_verification
                && report.event_subscription;
        }
    }
    reports.into_values().collect()
}

/// The external sources [`reports_with`] found covered (HS2-SFQ7C0).
pub(super) fn covered_external(reports: &[SourceSupport]) -> BTreeSet<String> {
    reports
        .iter()
        .filter(|report| report.is_external_provider() && report.queue_observed)
        .map(|report| report.connection_id.clone())
        .collect()
}

fn provider_label(provider: &str) -> String {
    ProviderKind::from_name(provider)
        .label()
        .map_or_else(|| provider.to_owned(), str::to_owned)
}

fn last_component(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .map_or_else(|| path.to_owned(), str::to_owned)
}

/// One entry per uncovered source, in `uncovered` order (HS2-83KFB5). Names come from the
/// connection's own name, else its provider descriptor (`GitHub owner/repo`), else the
/// provider and locator; an unlinked local store is named by its directory. Metadata only.
pub(super) fn coverage_gaps(
    uncovered: &[String],
    reports: &[SourceSupport],
    connections: &[ProviderConnection],
    checkouts: &[Checkout],
    store_ids: &BTreeMap<String, String>,
) -> Vec<CoverageGap> {
    uncovered
        .iter()
        .map(|id| {
            if let Some(store) = store_ids.get(id) {
                return CoverageGap {
                    connection_id: id.clone(),
                    name: last_component(store),
                    provider: "git".into(),
                    reason: CoverageGapReason::Unobserved,
                    details: vec!["additional_local_store_not_observed".into()],
                };
            }
            let report = reports.iter().find(|report| &report.connection_id == id);
            let connection = connections.iter().find(|connection| &connection.id == id);
            let source = checkouts
                .iter()
                .flat_map(|checkout| &checkout.sources)
                .find(|source| &source.connection_id == id);
            let provider = report
                .map(|report| report.provider.clone())
                .or_else(|| connection.map(|c| c.provider.clone()))
                .or_else(|| source.map(|s| s.provider.clone()))
                .unwrap_or_else(|| "unknown".into());
            let name = connection
                .and_then(|c| c.name.clone().filter(|name| !name.trim().is_empty()))
                .or_else(|| {
                    connection
                        .and_then(|c| hotsheet_extsync::descriptor(c).ok())
                        .map(|descriptor| descriptor.display_name)
                })
                .or_else(|| {
                    let locator = connection
                        .map(|c| &c.locator)
                        .or(source.map(|s| &s.locator))?;
                    Some(if provider.is_native_store() {
                        last_component(locator)
                    } else {
                        format!("{} {locator}", provider_label(&provider))
                    })
                })
                .unwrap_or_else(|| id.clone());
            let reason = match report {
                Some(report)
                    if matches!(
                        report.configuration,
                        SourceConfiguration::Missing
                            | SourceConfiguration::Invalid
                            | SourceConfiguration::Reconfigured
                    ) =>
                {
                    CoverageGapReason::FailedRead
                }
                Some(report) if report.is_native_store() => CoverageGapReason::Unobserved,
                Some(_) => CoverageGapReason::Unsupported,
                None => CoverageGapReason::Unobserved,
            };
            CoverageGap {
                connection_id: id.clone(),
                name,
                provider,
                reason,
                details: report.map_or_else(
                    || vec!["source_metadata_unknown".into()],
                    |report| report.reasons.clone(),
                ),
            }
        })
        .collect()
}
