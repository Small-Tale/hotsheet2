//! Source-scoped queue facts and semantic cursors (HS2-76VMYG).

use super::*;
use hotsheet_ticketing::ProviderIdentity;

impl Coordinator {
    pub fn snapshot(&self, now: i64) -> Result<Snapshot, CoordinationError> {
        self.snapshot_probed(now, None)
    }

    /// [`Self::snapshot`] with an injected gate probe for an enabled speculation
    /// policy; `None` uses the live probe of this pool's checkout (HS2-J77XJA).
    pub fn snapshot_probed(
        &self,
        now: i64,
        probe: Option<&dyn super::speculation_runtime::BaseProbe>,
    ) -> Result<Snapshot, CoordinationError> {
        // HS2-26JAEN: the pool, its batch ledger and its speculation ledger are read in
        // one lock session, so a reservation is never seen without its record.
        let (state, ledger, speculation_ledger, pr_ledger, starvation_ledger) = self
            .change_batches(|state, ledger| {
                Ok((
                    state.clone(),
                    ledger.clone(),
                    self.speculation_ledger_locked()?,
                    // HS2-SHA5NM: the pull request ledger shares the lock session too.
                    self.pull_requests_locked()?,
                    self.starvation_ledger_locked()?,
                ))
            })?;
        let settings = StrategyPolicy::settings_for_checkout(&self.project, &self.registry_home)?;
        let focus = settings
            .milestone_focus()
            .map_err(super::strategy::StrategyPolicyError::from)?;
        let starvation_delay_seconds = settings
            .starvation_delay_seconds()
            .map_err(super::strategy::StrategyPolicyError::from)?;
        let (policy, integration) =
            super::development_strategy::DevelopmentPolicy::read_pair(&settings)?;
        let selection = policy.resolve(&integration, None, None)?;
        let goal = selection.green_main_goal_minutes;
        let train = selection.custom.and_then(|custom| custom.release_train);
        // Serial-only pools still omit batch facts; configured Steady Main reports
        // its goal even before the first staged batch opens (HS2-0BJ1A3), and a
        // release train its next departure (HS2-RCKZSE).
        let mut batches = (goal.is_some()
            || train.is_some()
            || self.directory.join(super::batch::LEDGER_FILE).exists())
        .then(|| Self::batch_status(&state, &ledger));
        if let (Some(batches), Some(train)) = (&mut batches, &train) {
            // A departure changes the cursor once, at its instant, so a waiting
            // integrator wakes for it; nothing here counts elapsed time.
            batches.train = Some(super::release_train::train_status(&ledger, train, now));
        }
        if let (Some(batches), Some(goal)) = (&mut batches, goal) {
            let mut cadence = super::batch_staged::cadence_status(&ledger, goal, now);
            // A WorkerView cursor represents events, not elapsed wall time. The
            // browser derives age/due text locally from these durable timestamps.
            cadence.staging_age_seconds = None;
            cadence.correction_wall_seconds = None;
            cadence.missed_goal_reason = None;
            batches.cadence = Some(cadence);
        }
        let mut live_workers: Vec<String> = state
            .workers
            .values()
            .filter(|s| s.live(now) && state.active_assignment(&s.id).is_none())
            .map(|s| s.id.clone())
            .collect();
        let live_integrator = state.integrator.as_ref().is_some_and(|s| s.live(now));
        let live_dispatcher = state.dispatcher.as_ref().is_some_and(|s| s.live(now));
        let mut live_claims = Vec::new();
        let mut selected_connection = None;
        let mut selected_tickets = None;
        let mut excluded_queue_count = 0;
        let local_queue = if self
            .source
            .join(hotsheet_ticketing::STORE_METADATA_FILE)
            .exists()
        {
            let store = FsStore::open_without_maintenance(&self.source)?;
            let connection_id = git_connection_id(&store);
            selected_connection = Some(connection_id.clone());
            let now = hotsheet_model::Timestamp::from_datetime(
                time::OffsetDateTime::from_unix_timestamp(now)
                    .map_err(|error| CoordinationError::Conflict(error.to_string()))?,
            );
            let mut tickets = store.list_tickets()?;
            selected_tickets = Some(tickets.clone());
            live_claims = tickets
                .iter()
                .filter(|t| !ops::claim_available(t, &now))
                .filter_map(|t| {
                    let worker = t.claimed_by.as_ref()?;
                    let expiry = t.claim_lease_expires_at.as_ref()?.instant()?;
                    Some(contract::LiveClaim {
                        ticket: TicketRef {
                            connection_id: connection_id.clone(),
                            native_id: t.id.to_string(),
                        },
                        worker: worker.clone(),
                        expires_at: expiry.unix_timestamp() + i64::from(expiry.nanosecond() != 0),
                        started_phase: t.started_phase,
                        eta_at: t.claim_eta_at.as_ref().map(|at| at.as_str().to_owned()),
                    })
                })
                .collect();
            tickets.sort_by_key(|t| t.id);
            excluded_queue_count = tickets
                .iter()
                .filter(|t| {
                    t.up_next && ops::auto_selectable(t) && !focus.admits(t.milestone.as_deref())
                })
                .count();
            Some(
                tickets
                    .into_iter()
                    .filter(|t| t.up_next && ops::auto_selectable(t))
                    // Keep pending CI visible even when focus changes (HS2-T5E0XX).
                    .filter(|t| {
                        focus.admits(t.milestone.as_deref())
                            || t.started_phase == Some(hotsheet_model::StartedPhase::FinalTesting)
                    })
                    .map(|t| {
                        let claimed_by = if ops::claim_available(&t, &now) {
                            None
                        } else {
                            t.claimed_by.clone()
                        };
                        contract::QueueEntry {
                            ticket: TicketRef {
                                connection_id: connection_id.clone(),
                                native_id: t.id.to_string(),
                            },
                            slug: t.slug,
                            updated_at: t.updated_at.as_str().to_owned(),
                            phase: t.started_phase,
                            blocked: t
                                .blocked_reason
                                .as_ref()
                                .is_some_and(|r| !r.trim().is_empty()),
                            claimed_by,
                            claim_expires_at: t
                                .claim_lease_expires_at
                                .as_ref()
                                .and_then(|at| at.instant())
                                // Ceiling preserves fractional deadlines until this
                                // whole-second clock can observe their expiry.
                                .map(|at| at.unix_timestamp() + i64::from(at.nanosecond() != 0)),
                        }
                    })
                    .collect::<Vec<_>>(),
            )
        } else {
            None
        };
        live_claims.sort_by_key(|claim| claim.ticket.qualified());
        live_workers.retain(|worker| !live_claims.iter().any(|claim| &claim.worker == worker));
        let registry = checkouts::CheckoutRegistry::new(self.registry_home.join("checkouts.json"));
        let all_checkouts = registry.list()?;
        // HS2-7QPJ05: the provider registry is shared by every project on the machine, so
        // a source that only other projects' checkouts link is not this project's.
        let connections = super::source_support::project_connections(
            hotsheet_ticketing::ProviderConfigRegistry::for_store_in(
                &self.registry_home,
                &self.source,
            )
            .map_err(super::source_support::provider_registry_conflict)?
            .load()
            .map_err(super::source_support::provider_registry_conflict)?,
            &all_checkouts,
            &self.project_id,
        );
        let disabled: std::collections::HashSet<_> = connections
            .iter()
            .filter(|s| s.disabled)
            .map(|s| s.id.clone())
            .collect();
        let mut uncovered_sources: Vec<String> = connections
            .iter()
            .filter(|s| !s.disabled)
            .map(|s| s.id.clone())
            .collect();
        let checkouts: Vec<_> = all_checkouts
            .into_iter()
            .filter(|c| c.id == self.project_id)
            .collect();
        let external_facts = super::source_support::ExternalFacts::load(
            &self.registry_home,
            &self.project,
            &connections,
        );
        let source_support = super::source_support::reports_with(
            selected_connection.as_deref(),
            &self.source,
            &connections,
            &checkouts,
            &external_facts,
        );
        // Store-only links are named by their directory in the coverage gaps (HS2-83KFB5).
        let mut store_ids = std::collections::BTreeMap::new();
        for checkout in &checkouts {
            for source in &checkout.sources {
                if disabled.contains(&source.connection_id) {
                    continue;
                }
                if !(source.is_native_store()
                    && hotsheet_sync::paths::canonicalize(Path::new(&source.locator))
                        .ok()
                        .as_ref()
                        == Some(&self.source))
                {
                    uncovered_sources.push(source.connection_id.clone());
                }
            }
            for store in &checkout.stores {
                if hotsheet_sync::paths::canonicalize(Path::new(&store))
                    .ok()
                    .as_ref()
                    != Some(&self.source)
                {
                    let id = format!("{:x}", Sha256::digest(store.as_bytes()));
                    store_ids.insert(id.clone(), store.to_string());
                    uncovered_sources.push(id);
                }
            }
        }
        uncovered_sources.sort();
        uncovered_sources.dedup();
        // HS2-SFQ7C0: a source every coverage condition holds for is observed through
        // its verified delivery, bound claims and Up Next; `finish` reads it once.
        let covered = super::source_support::covered_external(&source_support);
        uncovered_sources.retain(|id| !covered.contains(id));
        let coverage_gaps = super::source_support::coverage_gaps(
            &uncovered_sources,
            &source_support,
            &connections,
            &checkouts,
            &store_ids,
        );
        let queue_support = if local_queue.is_some() {
            "selected_local_source_only; uncovered_sources require provider-specific query/claim/event adapters"
        } else {
            "provider_query_required; use provider-specific query/claim/event capabilities"
        }
        .to_owned();
        let mut dispatch_blockers =
            Self::dispatch_blockers(&state, now, &live_workers, local_queue.is_some());
        // HS2-J77XJA: with the project's opt-in, a dependency awaiting CI no longer holds
        // a plan row or a worker match back. Disabled, nothing here is read.
        let speculation_policy =
            hotsheet_ticketing::provisional::SpeculationPolicy::read(&settings)?;
        let provisional = match (&selected_tickets, speculation_policy.enabled) {
            (Some(tickets), true) => match probe {
                Some(probe) => self.provisional_ready(
                    &speculation_policy,
                    probe,
                    tickets,
                    speculation_ledger.as_ref(),
                )?,
                None => self.provisional_ready(
                    &speculation_policy,
                    &self.speculation_probe(&speculation_policy),
                    tickets,
                    speculation_ledger.as_ref(),
                )?,
            },
            _ => std::collections::BTreeSet::new(),
        };
        // HS2-X6FB9V: a red base gate's repair is offered first. Only a pool with a
        // speculation ledger can have one.
        let urgent: std::collections::BTreeSet<String> = speculation_ledger
            .as_ref()
            .map(|ledger| ledger.repair_first().into_iter().collect())
            .unwrap_or_default();
        let planned = state
            .next_plan
            .iter()
            .map(|entry| {
                let (reasons, provisional, stacks_on) = plan_reasons(
                    &state,
                    entry,
                    selected_connection.as_deref(),
                    selected_tickets.as_deref(),
                    &provisional,
                    now,
                    &focus,
                );
                contract::PlannedTicket {
                    entry: entry.clone(),
                    reasons,
                    provisional,
                    stacks_on,
                }
            })
            .collect::<Vec<_>>();
        let finished_assignments = finished_assignments(
            &state,
            selected_connection.as_deref(),
            selected_tickets.as_deref(),
        );
        let pending_worker_shipping = super::worker_shipping::pending_assignments(
            &self.project,
            self.directory
                .parent()
                .expect("coordination has a Git common directory"),
            &state,
            &ledger,
            selected_connection
                .as_deref()
                .zip(selected_tickets.as_deref()),
        );
        // HS2-6WFCZR: preference matches read ticket tags, category and priority, which
        // the queue entries omit, so they are part of the semantic cursor too.
        let claim_now = hotsheet_model::Timestamp::from_datetime(
            time::OffsetDateTime::from_unix_timestamp(now)
                .map_err(|error| CoordinationError::Conflict(error.to_string()))?,
        );
        let facts = selected_connection
            .as_deref()
            .zip(selected_tickets.as_deref())
            .map(|(connection_id, tickets)| super::preferences::QueueFacts {
                connection_id,
                tickets,
                now: &claim_now,
                provisional: &provisional,
                urgent: &urgent,
                focus: &focus,
            });
        let (worker_matches, unmatched_tickets) =
            super::preferences::project(&state, facts.as_ref(), &live_workers);
        let starvation = starvation_ledger.project(
            local_queue.as_deref(),
            &unmatched_tickets,
            &state,
            &live_workers,
            starvation_delay_seconds,
            now,
        );
        if !starvation.tickets.is_empty() {
            dispatch_blockers.push("starving_ticket".to_owned());
        }
        // A closing ticket changes the Workers view without changing the pool, so the
        // finished set is part of the semantic cursor (HS2-V9BXWF).
        let mut digest = Sha256::new();
        digest.update(serde_json::to_vec(&(
            Self::state_cursor(&state, now)?,
            &local_queue,
            &uncovered_sources,
            &live_claims,
            &source_support,
            &finished_assignments,
            &worker_matches,
            &unmatched_tickets,
            focus.ids(),
            excluded_queue_count,
            &planned,
        ))?);
        // A threshold changes the cursor once. Status age remains a time projection.
        if !starvation.cursor_facts.is_empty() {
            digest.update(serde_json::to_vec(&starvation.cursor_facts)?);
        }
        if !pending_worker_shipping.is_empty() {
            digest.update(serde_json::to_vec(&pending_worker_shipping)?);
        }
        // HS2-9G0M3V: batch facts wake waiters too; a pool without a ledger keeps its cursor.
        if let Some(batches) = &batches {
            digest.update(serde_json::to_vec(batches)?);
        }
        // HS2-2SJPCH: a gate result wakes waiters; a pool without provisional work keeps
        // its cursor and its serialized snapshot.
        let speculation = speculation_ledger.as_ref().map(|ledger| ledger.status());
        if let Some(speculation) = &speculation {
            digest.update(serde_json::to_vec(speculation)?);
        }
        // HS2-SHA5NM: a pull request state or webhook signal wakes the integrator; a pool
        // that never opened a pull request keeps its cursor and serialized snapshot.
        let pull_requests = pr_ledger
            .as_ref()
            .map(|ledger| self.pull_request_status(&state, ledger));
        if let Some(pull_requests) = &pull_requests {
            digest.update(serde_json::to_vec(pull_requests)?);
        }
        let cursor = format!("{:x}", digest.finalize());
        let integration_strategy = state
            .integrator
            .as_ref()
            .filter(|s| s.live(now))
            .map(|s| s.strategy);
        Ok(Snapshot {
            cursor,
            state,
            live_workers,
            live_integrator,
            live_dispatcher,
            dispatch_blockers,
            local_queue,
            focused_milestones: focus.ids().to_vec(),
            excluded_queue_count,
            queue_support,
            uncovered_sources,
            coverage_gaps,
            live_claims,
            source_support,
            planned,
            finished_assignments,
            pending_worker_shipping,
            integration_strategy,
            worker_matches,
            unmatched_tickets,
            starving_tickets: starvation.tickets,
            starvation_deadline: starvation.deadline,
            starvation_delay_seconds,
            batches,
            speculation,
            pull_requests,
        })
    }

    pub(crate) fn state_cursor(state: &State, now: i64) -> Result<String, CoordinationError> {
        let mut semantic = state.clone();
        semantic.revision = 0;
        for session in semantic
            .integrator
            .iter_mut()
            .chain(semantic.dispatcher.iter_mut())
            .chain(semantic.workers.values_mut())
        {
            session.expires_at = i64::from(session.live(now));
        }
        Ok(format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&semantic)?)
        ))
    }
}

/// Non-done assignments on a closed ticket of the selected local source (HS2-V9BXWF).
/// Another source's ticket status is unknown here, so its records stay non-terminal.
pub(super) fn finished_assignments(
    state: &State,
    selected_connection: Option<&str>,
    selected_tickets: Option<&[hotsheet_model::Ticket]>,
) -> Vec<String> {
    let (Some(connection), Some(tickets)) = (selected_connection, selected_tickets) else {
        return Vec::new();
    };
    let closed: std::collections::HashSet<String> = tickets
        .iter()
        .filter(|ticket| !ops::is_open(ticket))
        .map(|ticket| ticket.id.to_string())
        .collect();
    state
        .assignments
        .values()
        .filter(|assignment| {
            assignment.phase.pending()
                && assignment.ticket.connection_id == connection
                && closed.contains(&assignment.ticket.native_id)
        })
        .map(|assignment| assignment.id.clone())
        .collect()
}

/// Why a plan row cannot be dispatched now, and whether it is dispatchable only
/// provisionally (HS2-J77XJA).
fn plan_reasons(
    state: &State,
    entry: &contract::NextPlanEntry,
    selected_connection: Option<&str>,
    selected_tickets: Option<&[hotsheet_model::Ticket]>,
    provisional: &std::collections::BTreeSet<hotsheet_model::Ulid>,
    now: i64,
    focus: &hotsheet_ticketing::settings::MilestoneFocus,
) -> (Vec<String>, bool, Vec<String>) {
    let mut dependencies = RowDependencies::default();
    let mut reasons = plan_reasons_inner(
        state,
        entry,
        selected_connection,
        selected_tickets,
        provisional,
        now,
        &mut dependencies,
    );
    if focus.restricted()
        && selected_connection == Some(entry.ticket.connection_id.as_str())
        && let Some(tickets) = selected_tickets
        && let Some(ticket) = tickets
            .iter()
            .find(|t| t.id.to_string() == entry.ticket.native_id)
    {
        if !focus.admits(ticket.milestone.as_deref()) {
            reasons.push("outside_focused_milestones".into());
        }
        if reasons
            .iter()
            .any(|reason| reason == "dependency_open_or_unknown")
            && tickets.iter().any(|dependency| {
                ticket.blocked_by.contains(&dependency.id)
                    && ops::is_open(dependency)
                    && !focus.admits(dependency.milestone.as_deref())
            })
        {
            reasons.push("dependency_outside_focused_milestones".into());
        }
    }
    (reasons, dependencies.waits, dependencies.stacks)
}

/// What a plan row's open dependencies allow: waiting provisionally (HS2-J77XJA) or
/// stacking on handed-off commits (HS2-P92BEM).
#[derive(Default)]
struct RowDependencies {
    waits: bool,
    stacks: Vec<String>,
}

fn plan_reasons_inner(
    state: &State,
    entry: &contract::NextPlanEntry,
    selected_connection: Option<&str>,
    selected_tickets: Option<&[hotsheet_model::Ticket]>,
    provisional: &std::collections::BTreeSet<hotsheet_model::Ulid>,
    now: i64,
    dependencies: &mut RowDependencies,
) -> Vec<String> {
    let mut reasons = Vec::new();
    match state.workers.get(&entry.worker) {
        None => reasons.push("worker_departed".into()),
        Some(session) if session.generation != entry.generation => {
            reasons.push("worker_replaced".into())
        }
        Some(session) if !session.live(now) => reasons.push("worker_disconnected".into()),
        _ => {}
    }
    if state.active_assignment(&entry.worker).is_some() {
        reasons.push("worker_has_active_assignment".into());
    }
    if state.assignments.values().any(|assignment| {
        assignment.ticket == entry.ticket
            && assignment.phase.pending()
            && !assignment.returned_for_review()
    }) {
        reasons.push("ticket_already_assigned".into());
    }
    if selected_connection != Some(entry.ticket.connection_id.as_str()) {
        reasons.push("source_capability_or_availability_unknown".into());
        return reasons;
    }
    let Some(tickets) = selected_tickets else {
        reasons.push("source_unavailable".into());
        return reasons;
    };
    let Some(ticket) = tickets
        .iter()
        .find(|ticket| ticket.id.to_string() == entry.ticket.native_id)
    else {
        reasons.push("ticket_missing".into());
        return reasons;
    };
    if !ticket.up_next {
        reasons.push("not_up_next".into());
    }
    if !ops::is_open(ticket) {
        reasons.push("ticket_closed".into());
    }
    if ticket.slug != entry.slug {
        reasons.push("ticket_slug_changed".into());
    }
    if ticket
        .blocked_reason
        .as_ref()
        .is_some_and(|reason| !reason.trim().is_empty())
    {
        reasons.push("ticket_blocked".into());
    }
    if entry
        .priority_at_plan
        .is_some_and(|priority| priority != ticket.priority)
    {
        reasons.push("priority_changed".into());
    }
    let at = hotsheet_model::Timestamp::from_datetime(
        time::OffsetDateTime::from_unix_timestamp(now).expect("valid snapshot time"),
    );
    if !ops::claim_available(ticket, &at) {
        reasons.push("ticket_claim_held".into());
    }
    if tickets.iter().any(|candidate| {
        candidate.claimed_by.as_deref() == Some(&entry.worker)
            && !ops::claim_available(candidate, &at)
    }) {
        reasons.push("worker_claim_held".into());
    }
    // HS2-P92BEM: an open prerequisite handed off as code is stackable; the row names its
    // commits and dispatch checks the base contains them. Any other open one holds the row.
    for dependency in &ticket.blocked_by {
        if tickets
            .iter()
            .find(|candidate| candidate.id == *dependency)
            .is_some_and(|candidate| !ops::is_open(candidate))
        {
            continue;
        }
        let commits: Vec<String> =
            super::eligibility::stackable_commits(state, &entry.ticket.connection_id, *dependency)
                .map(str::to_owned)
                .collect();
        if commits.is_empty() {
            dependencies.stacks.clear();
            if provisional.contains(&ticket.id) {
                dependencies.waits = true;
            } else {
                reasons.push("dependency_open_or_unknown".into());
            }
            break;
        }
        dependencies.stacks.extend(commits);
    }
    if state.authority == Authority::Dispatcher {
        match &state.integration {
            None => reasons.push("safe_base_unpublished".into()),
            Some(report) => {
                if !state.integrator.as_ref().is_some_and(|session| {
                    session.id == report.integrator && session.generation == report.generation
                }) {
                    reasons.push("safe_base_stale".into());
                }
                if report.blocked.contains(&entry.ticket) {
                    reasons.push("integrator_blocked".into());
                }
                if entry.scope.is_empty() {
                    reasons.push("scope_missing".into());
                }
                if entry.scope.iter().any(|path| {
                    report
                        .in_flight
                        .iter()
                        .any(|held| scope::scopes_overlap(path, held))
                }) {
                    reasons.push("scope_in_flight".into());
                }
            }
        }
        if entry.scope.iter().any(|path| {
            state
                .assignments
                .values()
                .filter(|assignment| {
                    assignment.phase.pending() && !assignment.returned_for_review()
                })
                .any(|assignment| {
                    assignment
                        .scope
                        .iter()
                        .any(|held| scope::scopes_overlap(path, held))
                })
        }) {
            reasons.push("scope_assigned".into());
        }
        if entry.scope.iter().any(|path| {
            state
                .next_plan
                .iter()
                .filter(|other| other.operation != entry.operation && other.worker != entry.worker)
                .any(|other| {
                    other
                        .scope
                        .iter()
                        .any(|held| scope::scopes_overlap(path, held))
                })
        }) {
            reasons.push("scope_planned_elsewhere".into());
        }
    }
    reasons
}
