import './worker-columns.css';

import { Badge } from '@kerfjs/ui/badge';
import { Button } from '@kerfjs/ui/button';
import { ColumnTrack } from '@kerfjs/ui/column-track';
import { px } from '@kerfjs/ui/css-values';
import { Disclosure } from '@kerfjs/ui/disclosure';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { Text } from '@kerfjs/ui/text';
import { Bot, CircleHelp, FolderX, GitBranch, History, MapPinOff, UserRound } from 'lucide';

import type { MilestoneSearchSummary, TicketRow as WireTicketRow } from '../api';
import {
  VIEWS_AND_SAVED_VIEWS_ACTIONS,
  VIEWS_AND_SAVED_VIEWS_TARGETS,
} from '../interaction-attrs/views-and-saved-views';
import { formatDuration } from '../stats-right-now';
import type { SystemJobColumn } from '../system-jobs';
import { workerBatchBanners } from '../worker-batches';
import { workerLocationLabel } from '../worker-location';
import { provisionalLines } from '../worker-provisional';
import { trainLines } from '../worker-train';
import {
  filterWorkerGroups,
  integrationStrategyLabel,
  mergeWorkerViews,
  pastWorkerCount,
  pastWorkerIds,
  qualifiedWorkerTicket,
  sortWorkerGroups,
  type WorkerCoverage,
  workerCoverage,
  type WorkerCoverageItem,
  type WorkerCoverageSource,
  workerGroups,
  workerPreferenceChips,
  workerRequestStatus,
  type WorkerSourceError,
  type WorkerTicketDetails,
  workerTicketOperationKey,
  type WorkerTrain,
  type WorkerView,
  workerWorkReason,
} from '../worker-view-model';
import { JobsList } from './jobs-list';
import { ProviderQueuePreview, type ProviderQueuePreviewProps } from './provider-queue-preview';
import { TicketRow, type TicketRowProps } from './ticket-row';
import type { WorkspaceSort, WorkspaceSortDirection } from './workspace-header';

export interface WorkerColumnsProps {
  views: readonly WorkerView[];
  details: WorkerTicketDetails;
  ticketRow: (ticket: WireTicketRow) => TicketRowProps;
  selectedQualifiedId?: string;
  loading: boolean;
  /** Git sources whose worker view failed to load. */
  sourceErrors: readonly WorkerSourceError[];
  /** The project's ticket sources; undefined while they are not loaded. */
  sources: readonly WorkerCoverageSource[] | undefined;
  /** Titles from the actual project registry; unknown titles fall back to their IDs. */
  focusMilestones?: readonly Pick<MilestoneSearchSummary, 'id' | 'title'>[];
  layout: 'grid' | 'paged';
  providerQueue?: ProviderQueuePreviewProps;
  systems?: readonly SystemJobColumn[];
  /** Orders the tickets inside each worker group; columns and groups keep their order (HS2-YCYXQ3). */
  sort?: WorkspaceSort;
  sortDirection?: WorkspaceSortDirection;
  /**
   * The source-qualified tickets an active search matched (HS2-N7T4HV); undefined shows every
   * ticket. Every worker column stays, with its own no-match state.
   */
  searchMatches?: ReadonlySet<string>;
  /**
   * HS2-CPBSG9: past workers are shown. The app owns it and flips it from the status strip's
   * `toggle-past-workers` action; while off, past rows a read still carries are left out.
   */
  showPast?: boolean;
}

const sourceCount = (count: number) => `${count} ${count === 1 ? 'source' : 'sources'}`;

/** One plain line per source: why its workers are not shown (HS2-7WE7CQ). */
function coverageLine(item: WorkerCoverageItem): string {
  if (item.reason === 'load_failed')
    return `${item.name}: ${(item.message ?? 'could not be loaded').replace(/[.\s]+$/u, '')}`;
  if (item.reason === 'failed_read') return `${item.name}: its settings could not be read`;
  if (item.reason === 'unobserved') return `${item.name}: not watched by this project's worker pool`;
  return `${item.name}: worker coordination is not available for this provider`;
}

/**
 * HS2-7WE7CQ: real failures get a warning banner; sources that cannot be covered by design, and
 * explicit unknowns, sit in a collapsed disclosure. Neither says a worker is missing or that
 * ticket access failed: only that source's workers, claims and assignments are not shown.
 */
function WorkerCoverageSummary({ coverage }: { coverage: WorkerCoverage }) {
  const unknowns = [
    ...(coverage.sourcesUnknown ? ["Ticket sources haven't loaded, so coverage is unknown."] : []),
    ...(coverage.connectionUnknown ? ['Live connection status is unknown for some workers.'] : []),
  ];
  const notes = coverage.notes.map(coverageLine),
    hidden = coverage.notes.length;
  return (
    <div class="worker-columns__coverage" data-worker-coverage="">
      {coverage.problems.length > 0 && (
        <StateBanner
          tone="warning"
          urgency="status"
          copyLayout="stacked"
          title="Workers Not Shown for Some Sources"
          detail={`${coverage.problems.map(coverageLine).join('. ')}. Tickets are unaffected.`}
          rootAttributes={{ 'data-worker-coverage-problems': '' }}
        />
      )}
      {notes.length + unknowns.length > 0 && (
        <Disclosure
          title={hidden > 0 ? `Workers not shown for ${sourceCount(hidden)}` : 'Worker coverage unknown'}
          detail="Tickets are unaffected"
          rootAttributes={{ 'data-worker-coverage-notes': '' }}
        >
          <List gap="xs">
            {[...notes, ...unknowns].map((line) => (
              <Text variant="p" tone="quiet" size="compact" flush>
                {line}
              </Text>
            ))}
          </List>
        </Disclosure>
      )}
    </div>
  );
}

function workerAvailability(worker: ReturnType<typeof mergeWorkerViews>[number]): string {
  if (worker.availability === 'unresolved_claim_holder') return 'Unresolved claim holder';
  if (worker.availability === 'unbound_connection') return 'Connection unbound';
  if (worker.availability === 'disconnected') return 'Disconnected';
  if (worker.connection_available === false || worker.observed_alive === false) return 'Connection unavailable';
  if (worker.connection_available === null || worker.observed_alive === null || worker.process_busy === null)
    return 'Availability unknown';
  return worker.process_busy ? 'Working' : 'Available';
}

function WorkerCard({ worker, past }: { worker: ReturnType<typeof mergeWorkerViews>[number]; past: boolean }) {
  const availability = workerAvailability(worker),
    kind = worker.role ?? worker.connection_kind ?? 'worker',
    requestStatus = workerRequestStatus(worker),
    idleReason = worker.availability === 'live' ? (worker.matching?.idle_reason ?? null) : null;
  return (
    <header class="worker-columns__card" data-worker-id={worker.id}>
      <div class="worker-columns__card-title">
        <LucideIcon
          icon={worker.role === 'integrator' ? UserRound : Bot}
          name={worker.role === 'integrator' ? 'user-round' : 'bot'}
        />
        <h2 title={worker.label}>{worker.label}</h2>
      </div>
      <div class="worker-columns__card-meta">
        <Badge size="compact" appearance="outline">
          {[worker.tool, kind].filter(Boolean).join(' · ') || 'Tool unknown'}
        </Badge>
        {past ? (
          // HS2-CPBSG9: one muted indicator replaces the Disconnected warning of an expected exit.
          <Badge size="compact" tone="neutral" appearance="quiet" rootAttributes={{ 'data-worker-past': '' }}>
            Past
          </Badge>
        ) : (
          <Badge
            size="compact"
            tone={availability === 'Working' ? 'info' : availability === 'Available' ? 'neutral' : 'warning'}
          >
            {availability}
          </Badge>
        )}
        {worker.role === 'integrator' && worker.integration_strategy && (
          <Badge
            size="compact"
            appearance="outline"
            rootAttributes={{ 'data-integration-strategy': worker.integration_strategy }}
          >
            {integrationStrategyLabel(worker.integration_strategy)}
          </Badge>
        )}
        {workerPreferenceChips(worker.preferences).map((chip) => (
          <Badge
            size="compact"
            appearance="outline"
            tone={chip.kind === 'prefer' ? 'neutral' : 'info'}
            rootAttributes={{ 'data-worker-preference': chip.kind, 'data-worker-filter': chip.filter }}
          >
            {chip.label}
          </Badge>
        ))}
      </div>
      {worker.location && (
        // HS2-F27PB6: the server-validated location; it opens the worker's scoped Git status dialog.
        // Branch first, so a narrow card ellipsizes the folder before the branch.
        <Button
          size="compact"
          emphasis="plain"
          fill
          icon={
            worker.location.state === 'checkout' ? (
              <LucideIcon icon={GitBranch} name="git-branch" />
            ) : worker.location.state === 'missing' ? (
              <LucideIcon icon={FolderX} name="folder-x" />
            ) : (
              <LucideIcon icon={MapPinOff} name="map-pin-off" />
            )
          }
          ariaHasPopup="dialog"
          title={`${workerLocationLabel(worker.location)}. Show Git status`}
          action={VIEWS_AND_SAVED_VIEWS_ACTIONS.openWorkerGitStatus.value}
          // HS2-10TFR7: the card header alone carries `data-worker-id` (one per worker); handlers read it via closest().
          rootAttributes={{ 'data-worker-location': worker.location.state }}
        >
          {`${workerLocationLabel(worker.location)}…`}
        </Button>
      )}
      {requestStatus && (
        <Text variant="p" tone={worker.preferences?.refusal ? 'danger' : 'quiet'} size="compact">
          {requestStatus}
        </Text>
      )}
      {idleReason && (
        <Text variant="p" tone="quiet" size="compact">
          Idle: {workerWorkReason(idleReason) ?? idleReason}
        </Text>
      )}
      {worker.parent && (
        <Text variant="p" tone="quiet" size="compact">
          Background agent of {worker.parent}
        </Text>
      )}
      {worker.availability === 'live' && worker.lease_expires_at !== null && (
        <Text variant="p" tone="quiet" size="compact">
          Lease until {new Date(worker.lease_expires_at * 1000).toLocaleTimeString()}
        </Text>
      )}
      {past && worker.lease_expires_at !== null && (
        // A running session renews its lease, so its expiry is the last time it was known live.
        <Text variant="p" tone="quiet" size="compact" rootAttributes={{ 'data-worker-last-seen': '' }}>
          Last seen {new Date(worker.lease_expires_at * 1000).toLocaleString()}
        </Text>
      )}
    </header>
  );
}

/**
 * HS2-15VJSS: one source's release train beside its green-main goal, in the cadence block's form. Depart Now asks
 * through the shared confirmation; it is offered only while no departure is open.
 */
function ReleaseTrainBlock({ source, train }: { source: string; train: WorkerTrain }) {
  const lines = trainLines(train, Date.now() / 1000, (seconds) => new Date(seconds * 1000).toLocaleString());
  return (
    <div
      class="worker-columns__train"
      data-train-source={source}
      data-train-open={train.open_departure ? 'true' : 'false'}
      data-train-blocked={lines.blocked ? train.blocked : undefined}
    >
      <strong>Release Train</strong>
      <span data-train-state="">{lines.state}</span>
      {lines.tip && <span data-train-tip="">Green tip: {lines.tip}</span>}
      <span data-train-pending="">{lines.pending}</span>
      {lines.blocked && <span data-train-blocked-reason="">{lines.blocked}</span>}
      {lines.last && <span data-train-last="">Last train: {lines.last}</span>}
      {lines.canDepart && (
        <div class="worker-columns__train-action">
          <Button
            size="compact"
            emphasis="secondary"
            ariaHasPopup="dialog"
            action={VIEWS_AND_SAVED_VIEWS_ACTIONS.departReleaseTrain.value}
            rootAttributes={{ 'data-train-depart': source }}
          >
            Depart Now…
          </Button>
        </div>
      )}
    </div>
  );
}

/** Production Workers workspace: source-qualified tickets retain the shared ticket-summary contract. */
export function WorkerColumns({
  views,
  details,
  ticketRow,
  selectedQualifiedId,
  loading,
  sourceErrors,
  sources,
  focusMilestones,
  layout,
  providerQueue,
  systems = [],
  sort = 'updated',
  sortDirection = 'descending',
  searchMatches,
  showPast = false,
}: WorkerColumnsProps) {
  // HS2-KX87JC: do not render stale availability from a source that failed after its last snapshot.
  const failedSources = new Set(sourceErrors.map((error) => error.connectionId)),
    currentViews = views.filter((view) => !failedSources.has(view.source_id)),
    past = pastWorkerIds(currentViews),
    pastCount = pastWorkerCount(currentViews),
    workers = mergeWorkerViews(currentViews).filter((worker) => showPast || !past.has(worker.id)),
    coverage = workerCoverage(currentViews, sources, sourceErrors),
    coverageIncomplete =
      coverage.problems.length > 0 ||
      coverage.notes.length > 0 ||
      coverage.sourcesUnknown ||
      coverage.connectionUnknown,
    cadenceViews = currentViews.filter((view) => view.cadence),
    trainViews = currentViews.flatMap((view) => (view.train ? [{ source: view.source_id, train: view.train }] : [])),
    // HS2-JXQJKR: the authority's report is per source; do not infer starvation from idle cards.
    starvationBanners = currentViews.flatMap((view) => {
      const tickets = view.starving_tickets ?? [];
      if (!tickets.length) return [];
      const name = sources?.find((source) => source.connectionId === view.source_id)?.name;
      return [
        {
          source: view.source_id,
          title: `${tickets.length === 1 ? 'Starving Ticket' : 'Starving Tickets'}${name ? ` · ${name}` : ''}`,
          detail: `No matching idle worker. ${tickets.map((ticket) => `${ticket.slug} unmatched for ${formatDuration(ticket.age_seconds * 1000)}`).join(' · ')}`,
        },
      ];
    }),
    // HS2-6HP49D: use only confirmed source facts. Older hosts omit them, and a
    // failing source cannot advertise its last known restriction or count.
    focusBanners = currentViews.flatMap((view) => {
      if (!view.focused_milestones?.length || view.excluded_queue_count === undefined) return [];
      const name = sources?.find((source) => source.connectionId === view.source_id)?.name;
      const milestones = view.focused_milestones.map(
        (id) => focusMilestones?.find((row) => row.id === id)?.title ?? `Milestone ${id}`,
      );
      const excluded = view.excluded_queue_count;
      return [
        {
          source: view.source_id,
          title: `AI Work Focus${name ? ` · ${name}` : ''}`,
          detail: `${milestones.join(', ')}. ${excluded} Up Next ${excluded === 1 ? 'ticket is' : 'tickets are'} outside focus.`,
        },
      ];
    }),
    // HS2-S76HW1: a tripped circuit breaker and every unfinished batch, per source.
    batchBanners = currentViews.flatMap((view) =>
      workerBatchBanners(view.batches, (seconds) => new Date(seconds * 1000).toLocaleString()).map((banner) => ({
        ...banner,
        key: `${view.source_id}:${banner.key}`,
        source: view.source_id,
      })),
    ),
    // HS2-N8H97X: work built ahead of a prerequisite's CI, on the shared TicketRow orchestration line.
    provisional = provisionalLines(currentViews.map((view) => view.speculation));
  const hasColumns = workers.length > 0 || systems.length > 0;
  // HS2-CPBSG9: the strip's last item; shown only while the server reports past workers.
  const pastToggle = pastCount > 0 && (
    <div class="worker-columns__past">
      <Button
        size="compact"
        emphasis="plain"
        pressed={showPast}
        icon={<LucideIcon icon={History} name="history" />}
        ariaLabel={`Show ${pastCount} Past ${pastCount === 1 ? 'Worker' : 'Workers'}`}
        action={VIEWS_AND_SAVED_VIEWS_ACTIONS.togglePastWorkers.value}
        rootAttributes={{ 'data-past-workers-toggle': String(pastCount) }}
      >
        {`${pastCount} Past`}
      </Button>
    </div>
  );
  const workerStatus = workers.length === 0 && (
    <div class="worker-columns__zero" role="status">
      {loading
        ? 'Loading workers…'
        : coverageIncomplete
          ? 'Worker availability is unknown.'
          : pastCount > 0
            ? 'No current workers for this project.'
            : 'No workers are registered for this project.'}
    </div>
  );
  const columns = (
    <section
      class="worker-columns"
      data-component="ticket-board"
      data-worker-view="true"
      data-layout={layout}
      {...VIEWS_AND_SAVED_VIEWS_TARGETS.ticketSelectionRoot.attrs}
      role="group"
      aria-label="Project Workers"
    >
      {(coverageIncomplete ||
        cadenceViews.length > 0 ||
        trainViews.length > 0 ||
        batchBanners.length > 0 ||
        starvationBanners.length > 0 ||
        focusBanners.length > 0 ||
        pastToggle ||
        (hasColumns && workerStatus)) && (
        <div class="worker-columns__status">
          {coverageIncomplete && <WorkerCoverageSummary coverage={coverage} />}
          {focusBanners.map((banner) => (
            <StateBanner
              tone="neutral"
              urgency="status"
              title={banner.title}
              detail={banner.detail}
              copyLayout="stacked"
              rootAttributes={{ 'data-key': `work-focus:${banner.source}`, 'data-worker-work-focus': banner.source }}
            />
          ))}
          {starvationBanners.map((banner) => (
            <StateBanner
              tone="warning"
              urgency="status"
              title={banner.title}
              detail={banner.detail}
              copyLayout="stacked"
              rootAttributes={{
                'data-key': `starvation:${banner.source}`,
                'data-worker-starvation': banner.source,
              }}
            />
          ))}
          {batchBanners.map((banner) => (
            <StateBanner
              tone={banner.tone}
              title={banner.title}
              detail={banner.detail}
              copyLayout="stacked"
              rootAttributes={{
                'data-key': banner.key,
                'data-worker-batch': banner.key,
                'data-batch-source': banner.source,
              }}
            />
          ))}
          {cadenceViews.map((view) => {
            const cadence = view.cadence!;
            const target = cadence.next_target_at;
            const due = target !== null && Date.now() >= target * 1000;
            return (
              <div class="worker-columns__cadence" data-cadence-source={view.source_id} data-cadence-due={due}>
                <strong>Green main goal · {cadence.goal_minutes} min</strong>
                <span>
                  Last green promotion:{' '}
                  {cadence.last_green_main_at === null
                    ? 'Not recorded yet'
                    : new Date(cadence.last_green_main_at * 1000).toLocaleString()}
                </span>
                <span>
                  Next target: {target === null ? 'After first promotion' : new Date(target * 1000).toLocaleString()}
                </span>
                <span>
                  {cadence.ready_batch
                    ? 'Green staged CI passed; verify main before promotion'
                    : cadence.action === 'attribute_and_restage'
                      ? 'Red staging needs attribution and correction'
                      : cadence.action === 'await_exact_sha_ci'
                        ? 'Staging CI in progress'
                        : 'No staged work ready'}
                </span>
                {due && (
                  <span>
                    Goal missed:{' '}
                    {cadence.missed_goal_reason ??
                      (cadence.ready_batch ? 'green batch awaiting promotion' : cadence.action.replaceAll('_', ' '))}
                  </span>
                )}
              </div>
            );
          })}
          {trainViews.map(({ source, train }) => (
            <ReleaseTrainBlock source={source} train={train} />
          ))}
          {hasColumns && workerStatus}
          {pastToggle}
        </div>
      )}
      {hasColumns ? (
        <ColumnTrack
          layout={layout === 'grid' ? 'scroll' : 'paged'}
          minColumnWidth={px(250)}
          peek={px(24)}
          rootAttributes={{ 'data-key': 'workers:column-track' }}
        >
          {systems.map((system) => (
            <List
              fill
              landmark="region"
              ariaLabel={`${system.label} System Column`}
              rootAttributes={{
                'data-system-column': system.id,
                'data-column-id': `system:${system.id}`,
                'data-key': `system:${system.id}`,
              }}
            >
              <Text variant="h2" size="medium">
                {system.label} System
              </Text>
              <List
                scrollable
                flex="auto"
                scrollClearance="block-end"
                gap="m"
                rootAttributes={{ 'data-system-scroll-owner': system.id, 'data-key': `system-scroll:${system.id}` }}
              >
                {system.projects.map((project) => (
                  <List gap="xs" rootAttributes={{ 'data-key': `system-project:${project.projectId}` }}>
                    {system.projects.length > 1 && (
                      <Text variant="h3" size="compact" tone="quiet">
                        {project.name}
                      </Text>
                    )}
                    <JobsList {...project} presentation="card" />
                    {!project.state.loading &&
                      !project.state.error &&
                      !project.state.page?.jobs.length &&
                      !project.state.page?.unreadable.length && (
                        <Text variant="p" tone="quiet" size="compact">
                          No Jobs
                        </Text>
                      )}
                  </List>
                ))}
              </List>
            </List>
          ))}
          {/* Mapped, not a keyed each(): bounded by the plan cap, measured HS2-SXAJFJ (HS2-7PRNC5). */}
          {workers.map((worker) => {
            const assigned = sortWorkerGroups(
                workerGroups(worker, Date.now() / 1000, details),
                details,
                sort,
                sortDirection,
              ),
              groups = searchMatches ? filterWorkerGroups(assigned, searchMatches) : assigned;
            return (
              <section
                class="worker-columns__column"
                data-key={`worker-column:${worker.id}`}
                data-worker-column={worker.id}
                data-worker-past={past.has(worker.id) ? 'true' : undefined}
                aria-label={`${worker.label} Worker Column`}
              >
                <WorkerCard worker={worker} past={past.has(worker.id)} />
                <div
                  class="worker-columns__tickets"
                  data-key={`worker-scroll:${worker.id}`}
                  data-ticket-scroll-owner={`worker:${worker.id}`}
                  role="listbox"
                  aria-multiselectable="false"
                  aria-label={`${worker.label} tickets`}
                >
                  {groups.length === 0 && (
                    <Text
                      variant="p"
                      tone="quiet"
                      size="compact"
                      rootAttributes={assigned.length ? { 'data-worker-no-matches': '' } : undefined}
                    >
                      {assigned.length ? 'No matching tickets' : 'No assigned or planned tickets'}
                    </Text>
                  )}
                  {groups.map((group) => (
                    <section
                      class="worker-columns__group"
                      data-key={`${worker.id}:${group.kind}`}
                      aria-label={`${group.label} Tickets`}
                    >
                      <h3>
                        {group.label} · {group.tickets.length}
                      </h3>
                      {group.tickets.map((item) => {
                        const qualified = qualifiedWorkerTicket(item.ref),
                          detail = details[qualified];
                        return (
                          <div
                            class="worker-columns__ticket"
                            data-key={`${worker.id}:${item.assignment ? workerTicketOperationKey(item.assignment) : `plan:${item.plan?.entry.operation ?? qualified}`}`}
                            data-worker-ticket={qualified}
                          >
                            {detail ? (
                              <TicketRow
                                {...ticketRow(detail)}
                                {...(provisional[qualified] ? { contextLine: provisional[qualified] } : {})}
                                qualifiedId={qualified}
                                selected={selectedQualifiedId === qualified}
                                presentation="column"
                                busy={group.kind === 'working'}
                                agentName={worker.label}
                                upNextEligible={false}
                                draggable={false}
                              />
                            ) : (
                              <div class="worker-columns__unavailable">
                                <LucideIcon icon={CircleHelp} name="circle-help" />
                                <span>{item.slug}: ticket details unavailable</span>
                              </div>
                            )}
                            {item.plan && (
                              <Text variant="p" tone="quiet" size="compact">
                                {item.plan.reasons.length
                                  ? `Cannot dispatch: ${item.plan.reasons.map((reason) => workerWorkReason(reason) ?? reason).join('; ')}`
                                  : 'Tentative plan; no claim'}
                              </Text>
                            )}
                            {item.assignment?.eta_at && group.kind === 'working' && (
                              <Text variant="p" tone="quiet" size="compact">
                                ETA {new Date(item.assignment.eta_at).toLocaleString()}
                              </Text>
                            )}
                          </div>
                        );
                      })}
                    </section>
                  ))}
                </div>
              </section>
            );
          })}
        </ColumnTrack>
      ) : (
        workerStatus
      )}
    </section>
  );
  return providerQueue ? (
    <div class="worker-columns-workspace">
      <ProviderQueuePreview {...providerQueue} />
      {columns}
    </div>
  ) : (
    columns
  );
}
