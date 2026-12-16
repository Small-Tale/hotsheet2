import './phase-report.css';

import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Row } from '@kerfjs/ui/row';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';
import { CircleAlert, Timer } from 'lucide';

import type { PhaseDistribution, PhaseReport as PhaseReportData, PhaseStats } from '../api';
import { PROJECT_LIFECYCLE_ACTIONS } from '../interaction-attrs/project-lifecycle';

/** The report's date range as the person picked it: inclusive `YYYY-MM-DD` days, blank for open-ended. */
export interface PhaseReportRange {
  from?: string;
  to?: string;
}

/** What the phase-duration panel shows (HS2-QYXMM7); `range` survives every state. */
export type PhaseReportState = { range: PhaseReportRange } & (
  { status: 'loading' } | { status: 'error'; message: string } | { status: 'ready'; report: PhaseReportData }
);

const DAY = /^\d{4}-\d{2}-\d{2}$/;

/**
 * The route's `since`/`until` for an inclusive day range: `until` is exclusive, so it is the day
 * after `to`. Days are UTC, as the CLI's `phase-report` documents; a malformed day is dropped.
 */
export function phaseReportQuery(range: PhaseReportRange): { since?: string; until?: string } {
  const query: { since?: string; until?: string } = {};
  if (range.from && DAY.test(range.from)) query.since = range.from;
  if (range.to && DAY.test(range.to)) {
    const next = new Date(`${range.to}T00:00:00Z`);
    if (!Number.isNaN(next.getTime())) {
      next.setUTCDate(next.getUTCDate() + 1);
      query.until = next.toISOString().slice(0, 10);
    }
  }
  return query;
}

/** A compact duration like the CLI's: `45s`, `12.5m`, `3.2h`. */
export function formatPhaseDuration(ms: number): string {
  const seconds = ms / 1000;
  if (seconds < 60) return `${Math.round(seconds)}s`;
  if (seconds < 3600) return `${(seconds / 60).toFixed(1)}m`;
  return `${(seconds / 3600).toFixed(1)}h`;
}

function DistributionCells({ distribution }: { distribution: PhaseDistribution }) {
  return (
    <>
      <td>{formatPhaseDuration(distribution.median_ms)}</td>
      <td>{formatPhaseDuration(distribution.p75_ms)}</td>
      <td>{formatPhaseDuration(distribution.p90_ms)}</td>
    </>
  );
}

function PhaseRow({ phase }: { phase: PhaseStats }) {
  return (
    <tr data-phase={phase.phase} data-key={`phase-report:${phase.phase}`}>
      <th scope="row">{phase.label}</th>
      <td>{phase.tickets}</td>
      <DistributionCells distribution={phase.wall} />
      <DistributionCells distribution={phase.active} />
    </tr>
  );
}

function RangeFields({ range }: { range: PhaseReportRange }) {
  // Each edit applies on change; there is no Save (HS2-QYXMM7).
  return (
    <form class="phase-report__range" {...PROJECT_LIFECYCLE_ACTIONS.setPhaseReportRange.attrs}>
      <Row wrap gap="m" vAlign="bottom">
        <TextField name="from" label="From" type="date" size="compact" value={range.from ?? ''} />
        <TextField name="to" label="To" type="date" size="compact" value={range.to ?? ''} />
      </Row>
    </form>
  );
}

function Body({ state }: { state: PhaseReportState }) {
  if (state.status === 'loading') return <EmptyState busy title="Loading Phase Durations" />;
  if (state.status === 'error')
    return (
      <StateBanner
        title="Phase durations are unavailable."
        detail={state.message}
        tone="danger"
        urgency="alert"
        copyLayout="stacked"
        icon={<LucideIcon icon={CircleAlert} name="circle-alert" />}
      />
    );
  const { report } = state;
  if (report.phases.length === 0)
    return (
      <EmptyState
        title="No Phase History"
        detail={
          report.completed_tickets === 0
            ? 'Phase durations appear once tickets in this range are completed.'
            : 'No completed ticket in this range recorded a started phase.'
        }
        icon={<LucideIcon icon={Timer} name="timer" />}
      />
    );
  return (
    <div class="phase-report__table-scroll">
      <table class="phase-report__table">
        <caption class="phase-report__caption">Time per started phase of completed tickets</caption>
        <thead>
          <tr>
            <th scope="col" rowSpan={2}>
              Phase
            </th>
            <th scope="col" rowSpan={2}>
              Tickets
            </th>
            <th scope="colgroup" colSpan={3}>
              Wall time
            </th>
            <th scope="colgroup" colSpan={3}>
              Active time
            </th>
          </tr>
          <tr>
            <th scope="col">Median</th>
            <th scope="col">p75</th>
            <th scope="col">p90</th>
            <th scope="col">Median</th>
            <th scope="col">p75</th>
            <th scope="col">p90</th>
          </tr>
        </thead>
        <tbody>
          {report.phases.map((phase) => (
            <PhaseRow phase={phase} />
          ))}
        </tbody>
      </table>
    </div>
  );
}

/**
 * Per-phase durations of a project's completed tickets (HS2-QYXMM7), from the checkout's
 * phase report (HS2-8N7QZ2): for each started phase, how many tickets recorded it and the
 * median, p75 and p90 of their wall time and their claimed (active) time.
 */
export function PhaseReport({ state }: { state: PhaseReportState }) {
  const completed = state.status === 'ready' ? state.report.completed_tickets : 0,
    summary =
      state.status === 'ready'
        ? `${completed} completed ${completed === 1 ? 'ticket' : 'tickets'}, ${state.report.tickets_with_phases} with phase history. Active time counts only while a worker held the claim.`
        : 'Active time counts only while a worker held the claim.';
  return (
    <section
      class="phase-report"
      data-component="phase-report"
      data-state={state.status}
      aria-labelledby="phase-report-title"
    >
      <List gap="l">
        <List gap="xs">
          <Text variant="h2" size="large" flush id="phase-report-title">
            Phase durations
          </Text>
          <Text variant="p" tone="quiet" flush>
            {summary}
          </Text>
        </List>
        <RangeFields range={state.range} />
        <Body state={state} />
      </List>
    </section>
  );
}
