import { Badge } from '@kerfjs/ui/badge';
import { Chip } from '@kerfjs/ui/chip';
import { pct } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { Row } from '@kerfjs/ui/row';
import { Spacer } from '@kerfjs/ui/spacer';
import { Text } from '@kerfjs/ui/text';
import { Ellipsis, type IconNode, Timer } from 'lucide';

import {
  CI_PRESENTATION,
  ciClearAttributes,
  type CiClearTarget,
  ciClearTarget,
  ciRow,
  ciRunLabel,
  type CiRunNaming,
  ciRunNaming,
} from '../ci-presentation';
import type { HostGaugeReadings } from '../host-gauges';
import { SEARCH_AND_COMPOSER_ACTIONS } from '../interaction-attrs/search-and-composer';
import { TOKEN_RATE_LABEL } from '../live-state';
import { LIVE_STATE_ICONS } from '../live-state-icons';
import {
  formatGlanceDuration,
  type HostCallout,
  type LiveChip,
  liveChips,
  liveStateDescription,
  type ProjectLiveSummary,
} from '../project-live-summary';
import { GlanceGauge } from './glance-gauge';
import { HostCallouts } from './host-callouts';
import { HostResourceSummary } from './host-resource-summary';
import { liveCiClearItems } from './live-ci-context-menu';

export interface ProjectLiveSectionProps {
  /** The project's live numbers; absent until one of its stores reports. */
  summary?: ProjectLiveSummary;
  /** Host conditions past a threshold; each is a full-width callout in both modes. */
  callouts?: readonly HostCallout[];
  host?: HostGaugeReadings;
  /** Remote hosts retain a visible name even in the compact rail. */
  hostIsRemote?: boolean;
  /** The expanded detail rows (`m1`) instead of the compact line (`r3`, the default). */
  expanded?: boolean;
  /** The approved Project page supplies its host-resource visualization separately. */
  showGauges?: boolean;
}

function chipIcon(chip: LiveChip, summary: ProjectLiveSummary): { icon: IconNode; name: string } {
  switch (chip.kind) {
    case 'state':
      return LIVE_STATE_ICONS[summary.activity];
    case 'waiting':
      return LIVE_STATE_ICONS.waiting_on_you;
    case 'overrun':
      return { icon: Timer, name: 'timer' };
    case 'ci':
      return CI_PRESENTATION[(chip.ci ?? summary.ci).status];
    default:
      return chip.kind satisfies never;
  }
}

function gauges(summary: ProjectLiveSummary, expanded: boolean) {
  const variant = expanded ? 'full' : 'bare',
    size = expanded ? 'medium' : 'chip';
  return (
    <>
      <GlanceGauge
        value={summary.tokensPerMinute}
        peak={summary.tokensPeakPerMinute}
        label={TOKEN_RATE_LABEL}
        unit="tokens/min"
        variant={variant}
        size={size}
        tone="brand"
      />
      <GlanceGauge
        value={summary.ticketsUpdatedPerHour}
        peak={summary.ticketsPeakPerHour}
        label="Tickets updated"
        unit="tickets/h"
        variant={variant}
        size={size}
        tone="success"
      />
    </>
  );
}

/** One expanded detail row: glyph, label, and a quiet trailing value; extra attributes name a CI row's run. */
function detailRow(
  kind: string,
  icon: { icon: IconNode; name: string },
  label: string,
  trailing: string,
  attributes: Record<string, string> = {},
) {
  return (
    <Row gap="xs" vAlign="middle" rootAttributes={{ 'data-live-row': kind, ...attributes }}>
      <LucideIcon icon={icon.icon} name={icon.name} size="s" />
      <Text variant="span" size="compact" wrap="truncate">
        {label}
      </Text>
      <Spacer flex />
      <Text variant="span" size="compact" tone="quiet" wrap="nowrap">
        {trailing}
      </Text>
    </Row>
  );
}

/**
 * The project sidebar's Live section (HS2-F788GW, docs/34-glance-surfaces.md §34.6). Compact (the
 * default) flows the gauges, activity chips and CI runs side by side, wrapping only when needed
 * (HS2-T1N4H8). Expanded shows the `m1` detail rows. Both are passive: the Project sidebar shows the
 * compact line, and the compact/detail disclosure is retired (HS2-NJE8DW, HS2-D1QK9S). Explanations
 * live in titles and accessible names (§34.4), except that the CI chip names itself and its elapsed time (`CI · 1:05`, HS2-505PHC); host
 * conditions past a threshold keep a full-width callout in both modes (§34.1).
 */
export function ProjectLiveSection({
  summary,
  callouts = [],
  host,
  hostIsRemote = false,
  expanded = false,
  showGauges = true,
}: ProjectLiveSectionProps) {
  // A line with nothing to show takes no slot, so its parent list keeps one gap (HS2-NJE8DW).
  const empty =
    !expanded && !showGauges && !host && callouts.length === 0 && (!summary || liveChips(summary).length === 0);
  return (
    <section
      class="project-live-section"
      data-component="project-live-section"
      data-mode={expanded ? 'expanded' : 'compact'}
      aria-label="Live"
      hidden={empty}
    >
      {/* 16px between the gauges and badges and the host callouts (HS2-0EQMZZ); callouts stay 8px apart. */}
      <List gap="m">
        {summary && (expanded ? expandedContent(summary) : compactContent(summary, showGauges))}
        {callouts.length > 0 && <HostCallouts callouts={callouts} />}
        {/* HS2-X4CCDQ: host readings render only through HostResourceSummary (or HostStatsPage); the
            expanded variant and a remote host keep the host's name above the readout. */}
        {host && (
          <List gap="xs" rootAttributes={{ 'data-live-host': '' }}>
            {(expanded || hostIsRemote) && (
              <List textInsets="rl">
                <Text variant="span" size="compact" tone="quiet" wrap="truncate" title={host.hostName}>
                  {host.hostName}
                </Text>
              </List>
            )}
            <HostResourceSummary readings={host} summary={summary} />
          </List>
        )}
      </List>
    </section>
  );
}

/**
 * The run's web page, or `undefined`. Only an http(s) page becomes a link; the server refuses other
 * schemes, and an older remote server's report is checked here too (HS2-AS98S9).
 */
function runPage(ci: ProjectLiveSummary['ci']) {
  return ci.runUrl !== undefined && /^https?:\/\//u.test(ci.runUrl) ? ci.runUrl : undefined;
}

// HS2-AS98S9: both chips carry their hover hint as Kerf Chip's native `title` (KF-AYF812).
function waitingChip(chip: LiveChip, summary: ProjectLiveSummary) {
  const icon = chipIcon(chip, summary);
  return (
    <Chip
      action={SEARCH_AND_COMPOSER_ACTIONS.showNeedsYouTickets.value}
      actionLabel={`Show tickets waiting on you (${chip.text})`}
      title={chip.title}
      tone={chip.tone}
      appearance="quiet"
      shape="pill"
      icon={<LucideIcon icon={icon.icon} name={icon.name} />}
      rootAttributes={{ 'data-live-chip': 'waiting' }}
    >
      {chip.text}
    </Chip>
  );
}

function linkedCiChip(chip: LiveChip, ci: ProjectLiveSummary['ci'], naming: CiRunNaming) {
  const icon = CI_PRESENTATION[ci.status],
    glyph = <LucideIcon icon={icon.icon} name={icon.name} />,
    clear = ciClearTarget(ci, naming),
    label = chip.text ? { children: chip.text, truncate: true as const } : { children: glyph };
  // HS2-AS98S9: the run's page is a native link opened in a new tab; the desktop shell sends it to the
  // system browser (HS2-0A7FWS). Its name keeps the visible text first, for speech input.
  return (
    <Chip
      href={runPage(ci)!}
      external
      ariaLabel={`${chip.text || chip.title}: open the ${ciRunLabel(ci, naming)} run`}
      title={chip.title}
      tone={chip.tone}
      appearance="quiet"
      shape="pill"
      {...(chip.text ? { icon: glyph } : {})}
      rootAttributes={{
        'data-live-chip': 'ci',
        ...ciRunKey(ci),
        ...(clear ? ciClearAttributes(clear) : {}),
      }}
      {...label}
    />
  );
}

function compactBadge(chip: LiveChip, summary: ProjectLiveSummary, naming: CiRunNaming) {
  const icon = chipIcon(chip, summary),
    glyph = <LucideIcon icon={icon.icon} name={icon.name} />,
    clear = chip.ci ? ciClearTarget(chip.ci, naming) : undefined;
  return (
    <Badge
      tone={chip.tone}
      appearance="quiet"
      shape="pill"
      title={chip.title}
      label={chip.title}
      rootAttributes={{
        'data-live-chip': chip.kind,
        ...(chip.ci ? ciRunKey(chip.ci) : {}),
        ...(clear ? ciClearAttributes(clear) : {}),
      }}
      {...(chip.kind === 'ci' ? { maxWidth: pct(100) } : {})}
      {...(chip.text ? { icon: glyph } : {})}
    >
      {chip.text || glyph}
    </Badge>
  );
}

/** A CI run's chip keeps its node while its clock text changes (HS2-JR5ADM). */
function ciRunKey(ci: ProjectLiveSummary['ci']) {
  return { 'data-key': `ci:${ci.branch}:${ci.workflow ?? ''}` };
}

/**
 * HS2-CZ0NY7: a passive CI run's badge is not focusable, so the line ends its passive runs with a "…" menu listing
 * Clear CI Status for each shown run, the context menu's items (Kerf's "…" menu convention). Only a line with a
 * clearable passive run shows it; a linked run's chip already takes focus and the context-menu key.
 */
function ciActionsMenu(runs: readonly { ci: ProjectLiveSummary['ci'] }[], naming: CiRunNaming) {
  const passive = runs.some(({ ci }) => runPage(ci) === undefined && ciClearTarget(ci, naming));
  if (!passive) return undefined;
  const targets = runs.flatMap(({ ci }) => ciClearTarget(ci, naming) ?? []);
  return (
    <PopupMenu
      label="Live Actions"
      icon={<LucideIcon icon={Ellipsis} name="ellipsis" />}
      caret={false}
      size="compact"
      rootAttributes={{ 'data-live-ci-menu': '' }}
      items={liveCiClearItems(targets)}
    />
  );
}

/**
 * HS2-T1N4H8: the compact pills are one wrapping flow. The gauges, passive badges and passive CI
 * runs, the Needs-you action chip, and each linked CI run sit side by side and wrap only when the
 * sidebar is too narrow (replacing HS2-JR5ADM's line per run).
 */
function compactContent(summary: ProjectLiveSummary, showGauges: boolean) {
  const chips = liveChips(summary),
    waiting = chips.find((chip) => chip.kind === 'waiting'),
    badges = chips.filter((chip) => chip.kind !== 'waiting' && chip.kind !== 'ci'),
    runs = chips.flatMap((chip) => (chip.ci ? [{ chip, ci: chip.ci }] : [])),
    naming = ciRunNaming(runs.map(({ ci }) => ci)),
    passiveRuns = runs.filter(({ ci }) => runPage(ci) === undefined),
    linkedRuns = runs.filter(({ ci }) => runPage(ci) !== undefined);
  // A line with nothing in it renders no row, whose insets would add an empty slot (HS2-CYA9RD).
  const empty = !showGauges && badges.length === 0 && passiveRuns.length === 0;
  if (empty && !waiting && linkedRuns.length === 0) return undefined;
  // Chips are bordered controls: their border lines up with the resource box above, so the one flow
  // row takes control insets, not text insets (HS2-CYA9RD).
  return (
    <Row gap="xs" vAlign="middle" wrap controlInsets="rl" rootAttributes={{ 'data-live-compact-row': '' }}>
      {showGauges && gauges(summary, false)}
      {badges.map((chip) => compactBadge(chip, summary, naming))}
      {passiveRuns.map(({ chip }) => compactBadge(chip, summary, naming))}
      {ciActionsMenu(runs, naming)}
      {waiting && waitingChip(waiting, summary)}
      {linkedRuns.map(({ chip, ci }) => linkedCiChip(chip, ci, naming))}
    </Row>
  );
}

/** Expanded (`m1`): two full gauges and the detail rows that have something to say. */
function expandedContent(summary: ProjectLiveSummary) {
  return (
    <List gap="xs" textInsets="rl">
      <Row gap="m" vAlign="middle" hAlign="center" rootAttributes={{ 'data-live-gauges': '' }}>
        {gauges(summary, true)}
      </Row>
      {detailRow(
        'state',
        LIVE_STATE_ICONS[summary.activity],
        liveStateDescription(summary),
        summary.activityProgressAgeMs === undefined ? '' : `${formatGlanceDuration(summary.activityProgressAgeMs)} ago`,
      )}
      {summary.waiting > 0 &&
        detailRow('waiting', LIVE_STATE_ICONS.waiting_on_you, 'Needs you', String(summary.waiting))}
      {summary.overrun &&
        detailRow(
          'overrun',
          { icon: Timer, name: 'timer' },
          `${summary.overrun.slug} past ETA`,
          `+${formatGlanceDuration(summary.overrun.ms)}`,
        )}
      {ciRows(summary.ciRuns)}
    </List>
  );
}

/**
 * One expanded row per shown CI run (HS2-57BYEA, HS2-D3JJ49), each naming its run for Clear CI Status. A run
 * nothing can verify has no row.
 */
function ciRows(runs: readonly ProjectLiveSummary['ci'][]) {
  const naming = ciRunNaming(runs);
  return runs.map((ci) => {
    const row = ciRow(ci, naming),
      clear: CiClearTarget | undefined = ciClearTarget(ci, naming);
    return detailRow('ci', CI_PRESENTATION[ci.status], row.label, row.trailing, {
      'data-key': `ci:${ci.branch}:${ci.workflow ?? ''}`,
      ...(clear ? ciClearAttributes(clear) : {}),
    });
  });
}
