//! HS2-67N8SJ: a pool's `project_id` and `source_id` are derived from paths, so moving the
//! checkout or its ticket store changes them. The pool may follow the move only when the
//! machine's checkout registry proves both stored ids name this checkout and store:
//! the project by the durable registry id `relocate()` preserves, the source by following
//! the checkout's retained `sourceAliases` to a store it links today. Anything else is
//! refused, and nothing ever force-rebinds a pool.
//!
//! HS2-M9AYEA: the same proof also moves each record's ticket reference. A pool whose ids
//! followed a store move (or were edited by hand before this repair existed) otherwise kept
//! every assignment on the old connection id, so retirement, overlap and status checks
//! treated its own tickets as another source's.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::checkouts::{Checkout, CheckoutRegistry, SourceAliases};
use serde::Serialize;

use super::{CoordinationError, Coordinator, State};

/// Appended once per migration, beside `state.json`; the pool schema is unchanged.
pub(super) const MIGRATION_LOG: &str = "identity-migrations.log";

/// Length of a Git connection id: the hex prefix of sha256(canonical store path).
const CONNECTION_ID_LEN: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentityStatus {
    /// No pool exists yet; the next open creates it with the current ids.
    Absent,
    /// The stored ids already equal the recomputed ones.
    Current,
    /// The registry proves the stored ids name this checkout and store.
    Equivalent,
    /// No proof; the pool is left unchanged.
    Refused,
}

/// What `coordination repair-identity` reports; also the basis of the automatic migration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct IdentityReport {
    pub status: IdentityStatus,
    pub stored_project_id: Option<String>,
    pub stored_source_id: Option<String>,
    pub current_project_id: String,
    pub current_source_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_evidence: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_evidence: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refusal: Option<String>,
    pub dry_run: bool,
    /// True only when this call rewrote the pool's ids or ticket references.
    pub migrated: bool,
    /// HS2-M9AYEA: each proven alias chain from a stale ticket connection to today's store.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ticket_ref_evidence: Vec<String>,
    /// Ticket references in the pool and batch ledger that name a proven older connection
    /// of this store: rewritten, or in a dry run, that would be.
    pub ticket_refs_migrated: usize,
    /// Ticket connections no registry alias chain links to this store; left unchanged.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unresolved_ticket_connections: Vec<String>,
}

/// HS2-M9AYEA: stale ticket connections the registry proves name today's store.
#[derive(Default)]
struct RefProof {
    renames: BTreeMap<String, String>,
    evidence: Vec<String>,
    unresolved: Vec<String>,
}

/// Rewrite every ticket reference (an object with `connection_id` and `native_id`) whose
/// connection is renamed; returns how many changed.
fn rewrite_refs(value: &mut serde_json::Value, renames: &BTreeMap<String, String>) -> usize {
    match value {
        serde_json::Value::Object(map) => {
            let renamed = if map.contains_key("native_id") {
                match map.get_mut("connection_id") {
                    Some(serde_json::Value::String(connection)) => {
                        renames.get(connection.as_str()).map(|to| {
                            connection.clone_from(to);
                        })
                    }
                    _ => None,
                }
            } else {
                None
            };
            usize::from(renamed.is_some())
                + map
                    .values_mut()
                    .map(|child| rewrite_refs(child, renames))
                    .sum::<usize>()
        }
        serde_json::Value::Array(items) => items
            .iter_mut()
            .map(|child| rewrite_refs(child, renames))
            .sum(),
        _ => 0,
    }
}

/// Follow `aliases` from `start` until a connection in `current`; the chain, or why not.
fn follow_aliases<'a>(
    aliases: &'a SourceAliases,
    start: &'a str,
    current: &BTreeSet<String>,
    checkout: &str,
) -> Result<Vec<&'a str>, String> {
    let mut chain = vec![start];
    let mut visited = BTreeSet::from([start]);
    let mut at = start;
    loop {
        let Some(next) = aliases.get(at).map(String::as_str) else {
            return Err(format!(
                "source alias chain {} for checkout {checkout} does not reach the current store's connection id",
                chain.join(" -> "),
            ));
        };
        chain.push(next);
        if current.contains(next) {
            return Ok(chain);
        }
        if !visited.insert(next) {
            return Err(format!(
                "source alias cycle {} in checkout {checkout}",
                chain.join(" -> "),
            ));
        }
        at = next;
    }
}

enum Proof {
    Current,
    Equivalent { project: String, source: String },
    Refused(String),
}

/// One provenance line for migrated ticket references.
fn ref_line(via: &str, renamed: usize, evidence: &[String]) -> String {
    format!(
        "{} HS2-M9AYEA {via} ticket reference migration: {renamed} reference(s) moved to the current store's connection ({})\n",
        time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default(),
        evidence.join("; "),
    )
}

/// The exact headless recovery command named by every identity refusal.
pub(super) fn repair_command(project: &Path, source: &Path) -> String {
    format!(
        "hotsheet-cli -C '{}' coordination --project '{}' repair-identity --dry-run",
        source.display(),
        project.display()
    )
}

impl Coordinator {
    /// HS2-67N8SJ: report, and unless `dry_run` migrate, a pool whose ids predate a proven
    /// checkout or store move. Never creates a pool and never rebinds an unproven one.
    pub fn repair_identity(
        project: &Path,
        source: &Path,
        registry_home: std::path::PathBuf,
        dry_run: bool,
    ) -> Result<IdentityReport, CoordinationError> {
        let this = Self::locate(project, source, registry_home)?;
        let _lock = this.lock()?;
        let path = this.directory.join("state.json");
        let mut report = IdentityReport {
            status: IdentityStatus::Absent,
            stored_project_id: None,
            stored_source_id: None,
            current_project_id: this.project_id.clone(),
            current_source_id: this.source_id.clone(),
            project_evidence: None,
            source_evidence: None,
            refusal: None,
            dry_run,
            migrated: false,
            ticket_ref_evidence: Vec::new(),
            ticket_refs_migrated: 0,
            unresolved_ticket_connections: Vec::new(),
        };
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(report),
            Err(error) => return Err(error.into()),
        };
        let mut state = serde_json::from_slice::<State>(&bytes)?;
        if !matches!(
            state.version,
            1..=super::contract::COMPLETION_ADMISSION_SCHEMA
        ) {
            return Err(CoordinationError::UnsupportedVersion(format!(
                "incompatible coordination state: pool schema {} is not supported by this executable; upgrade hotsheet-cli on this machine before using this pool",
                state.version,
            )));
        }
        report.stored_project_id = Some(state.project_id.clone());
        report.stored_source_id = Some(state.source_id.clone());
        let mut log = String::new();
        match this.prove(&state) {
            Proof::Current => report.status = IdentityStatus::Current,
            Proof::Refused(reason) => {
                report.status = IdentityStatus::Refused;
                report.refusal = Some(reason);
                return Ok(report);
            }
            Proof::Equivalent {
                project: project_evidence,
                source: source_evidence,
            } => {
                report.status = IdentityStatus::Equivalent;
                log.push_str(&this.migrate(
                    &mut state,
                    &project_evidence,
                    &source_evidence,
                    "repair",
                ));
                report.project_evidence = Some(project_evidence);
                report.source_evidence = Some(source_evidence);
            }
        }
        let refs = this.prove_refs(&state);
        let mut pool_refs = 0;
        if !refs.renames.is_empty() {
            pool_refs = Self::rename_refs(&mut state, &refs.renames)?;
        }
        // The batch ledger shares the pool's lock and holds the same ticket references.
        let ledger_path = this.directory.join(super::batch::LEDGER_FILE);
        let mut ledger = None;
        if !refs.renames.is_empty()
            && let Ok(bytes) = std::fs::read(&ledger_path)
        {
            let mut value = serde_json::from_slice::<serde_json::Value>(&bytes)?;
            let renamed = rewrite_refs(&mut value, &refs.renames);
            if renamed > 0 {
                ledger = Some((value, renamed));
            }
        }
        report.ticket_refs_migrated = pool_refs + ledger.as_ref().map_or(0, |(_, n)| *n);
        report.ticket_ref_evidence = refs.evidence;
        report.unresolved_ticket_connections = refs.unresolved;
        if report.ticket_refs_migrated > 0 {
            log.push_str(&ref_line(
                "repair",
                report.ticket_refs_migrated,
                &report.ticket_ref_evidence,
            ));
        }
        if dry_run || log.is_empty() {
            return Ok(report);
        }
        state.revision += 1;
        this.persist_pool_json(&state, &path)?;
        if let Some((value, _)) = ledger {
            this.persist_pool_json(&value, &ledger_path)?;
        }
        this.record_migration(&log)?;
        report.migrated = true;
        Ok(report)
    }

    /// HS2-M9AYEA: rewrite the pool's ticket references through `renames`.
    fn rename_refs(
        state: &mut State,
        renames: &BTreeMap<String, String>,
    ) -> Result<usize, CoordinationError> {
        let mut value = serde_json::to_value(&*state)?;
        let renamed = rewrite_refs(&mut value, renames);
        if renamed > 0 {
            *state = serde_json::from_value(value)?;
        }
        Ok(renamed)
    }

    /// HS2-M9AYEA: the record ticket connections that are not this store's, each either
    /// proven by the registry's alias chain for the checkout at this root or unresolved.
    /// Reads the registry only when a stale connection exists.
    fn prove_refs(&self, state: &State) -> RefProof {
        let current = self
            .source_id
            .get(..CONNECTION_ID_LEN)
            .unwrap_or_default()
            .to_owned();
        let stale: BTreeSet<&str> = state
            .assignments
            .values()
            .map(|a| a.ticket.connection_id.as_str())
            .filter(|connection| *connection != current)
            .collect();
        let mut proof = RefProof::default();
        if stale.is_empty() {
            return proof;
        }
        let links = self.registry_links();
        for connection in stale {
            match &links {
                Ok((checkout, aliases, linked)) => {
                    match follow_aliases(aliases, connection, linked, &checkout.id) {
                        Ok(chain) => {
                            let target = chain.last().copied().unwrap_or_default().to_owned();
                            proof.evidence.push(format!(
                                "source alias chain {} for checkout {}",
                                chain.join(" -> "),
                                checkout.id
                            ));
                            proof.renames.insert(connection.to_owned(), target);
                        }
                        Err(_) => proof.unresolved.push(connection.to_owned()),
                    }
                }
                Err(_) => proof.unresolved.push(connection.to_owned()),
            }
        }
        proof
    }

    /// The checkout registered at this root, its source aliases, and the Git connection
    /// ids it links to the current ticket store.
    fn registry_links(&self) -> Result<(Checkout, SourceAliases, BTreeSet<String>), String> {
        let registry = CheckoutRegistry::new(self.registry_home.join("checkouts.json"));
        let (checkout, aliases) = registry
            .checkout_identity_at_root(&self.project)
            .map_err(|error| format!("the checkout registry is unreadable: {error}"))?
            .ok_or_else(|| "no checkout is registered at this root".to_owned())?;
        let canonical = self.source.to_string_lossy();
        let linked: BTreeSet<String> = checkout
            .sources
            .iter()
            .filter(|source| {
                source.is_native_store()
                    && hotsheet_sync::paths::canonicalize(Path::new(&source.locator))
                        .map_or(source.locator == canonical, |path| {
                            path.to_string_lossy() == canonical
                        })
            })
            .map(|source| source.connection_id.clone())
            .collect();
        if linked.is_empty() {
            return Err(format!(
                "checkout {} does not link the current ticket store",
                checkout.id
            ));
        }
        Ok((checkout, aliases, linked))
    }

    /// Inside `change()`, under the state lock: follow a proven move, or refuse naming the
    /// repair command. A pool that already matches is untouched. Returns the provenance
    /// line to record once the migrated state is persisted.
    pub(super) fn reconcile_identity(
        &self,
        state: &mut State,
    ) -> Result<Option<String>, CoordinationError> {
        let mut log = match self.prove(state) {
            Proof::Current => String::new(),
            Proof::Equivalent { project, source } => {
                self.migrate(state, &project, &source, "automatic")
            }
            Proof::Refused(reason) => {
                let hint = repair_command(&self.project, &self.source);
                let message = if state.project_id == self.project_id {
                    format!(
                        "coordination pool is bound to another source; use the same explicit -C source as the integrator ({reason}). If this checkout or its ticket store moved, run `{hint}`"
                    )
                } else {
                    format!(
                        "incompatible coordination state: {reason}. If this checkout or its ticket store moved, run `{hint}`"
                    )
                };
                return Err(CoordinationError::Conflict(message));
            }
        };
        let refs = self.prove_refs(state);
        if !refs.renames.is_empty() {
            let renamed = Self::rename_refs(state, &refs.renames)?;
            if renamed > 0 {
                log.push_str(&ref_line("automatic", renamed, &refs.evidence));
            }
        }
        Ok((!log.is_empty()).then_some(log))
    }

    /// Append one provenance line after the migrated pool was persisted.
    pub(super) fn record_migration(&self, line: &str) -> Result<(), CoordinationError> {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.directory.join(MIGRATION_LOG))?
            .write_all(line.as_bytes())?;
        Ok(())
    }

    /// Rewrite only the two ids, keeping every other field; returns the provenance line.
    fn migrate(
        &self,
        state: &mut State,
        project_evidence: &str,
        source_evidence: &str,
        via: &str,
    ) -> String {
        let line = format!(
            "{} HS2-67N8SJ {via} identity migration: project_id {} -> {} ({project_evidence}); source_id {} -> {} ({source_evidence})\n",
            time::OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default(),
            state.project_id,
            self.project_id,
            state.source_id,
            self.source_id,
        );
        state.project_id.clone_from(&self.project_id);
        state.source_id.clone_from(&self.source_id);
        line
    }

    fn prove(&self, state: &State) -> Proof {
        if state.project_id == self.project_id && state.source_id == self.source_id {
            return Proof::Current;
        }
        let registry = CheckoutRegistry::new(self.registry_home.join("checkouts.json"));
        let entry = match registry.checkout_identity_at_root(&self.project) {
            Ok(entry) => entry,
            Err(error) => {
                return Proof::Refused(format!("the checkout registry is unreadable: {error}"));
            }
        };
        let project = if state.project_id == self.project_id {
            "current checkout id".to_owned()
        } else {
            match &entry {
                Some((checkout, _)) if checkout.id == state.project_id => {
                    "durable checkout registry id of the checkout registered at this root"
                        .to_owned()
                }
                Some((checkout, _)) => {
                    return Proof::Refused(format!(
                        "stored project id {} is neither this checkout's id {} nor the registry id {} of the checkout registered here",
                        state.project_id, self.project_id, checkout.id
                    ));
                }
                None => {
                    return Proof::Refused(format!(
                        "stored project id {} is not this checkout's id {} and no checkout is registered at this root",
                        state.project_id, self.project_id
                    ));
                }
            }
        };
        if state.source_id == self.source_id {
            return Proof::Equivalent {
                project,
                source: "current source id".to_owned(),
            };
        }
        let Some((checkout, aliases)) = entry else {
            return Proof::Refused(
                "stored source id differs and no checkout registered at this root records source aliases".to_owned(),
            );
        };
        if state.source_id.len() != 64 || !state.source_id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Proof::Refused("stored source id is not a store path hash".to_owned());
        }
        let canonical = self.source.to_string_lossy();
        let current: BTreeSet<&str> = checkout
            .sources
            .iter()
            .filter(|source| {
                source.is_native_store()
                    && hotsheet_sync::paths::canonicalize(Path::new(&source.locator))
                        .map_or(source.locator == canonical, |path| {
                            path.to_string_lossy() == canonical
                        })
            })
            .map(|source| source.connection_id.as_str())
            .collect();
        if current.is_empty() {
            return Proof::Refused(format!(
                "checkout {} does not link the current ticket store",
                checkout.id
            ));
        }
        let start = &state.source_id[..CONNECTION_ID_LEN];
        if current.contains(start) {
            // Same connection id but a different full hash: not a move this proof explains.
            return Proof::Refused(format!(
                "stored source id shares connection id {start} with the current store but differs from its hash"
            ));
        }
        let current: BTreeSet<String> = current.into_iter().map(str::to_owned).collect();
        match follow_aliases(&aliases, start, &current, &checkout.id) {
            Ok(chain) => Proof::Equivalent {
                project,
                source: format!("source alias chain {}", chain.join(" -> ")),
            },
            Err(reason) => Proof::Refused(reason),
        }
    }
}
