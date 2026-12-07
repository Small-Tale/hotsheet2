import './project-live-section.css';

import { Badge } from '@kerfjs/ui/badge';
import { Chip } from '@kerfjs/ui/chip';
import { pct } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Row } from '@kerfjs/ui/row';
import { Spacer } from '@kerfjs/ui/spacer';
import { Text } from '@kerfjs/ui/text';
import type { SafeHtml } from 'kerfjs';
import { type IconNode, Timer } from 'lucide';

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
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import { SEARCH_AND_COMPOSER_ACTIONS } from '../interaction-attrs/search-and-composer';
import { LIVE_STATE_ICONS } from '../live-state-icons';
import {
  formatGlanceDuration,
  type HostCallout,
  lastProgressDescription,
  type LiveChip,
  liveChips,
  liveStateDescription,
  type ProjectLiveSummary,
} from '../project-live-summary';
import { GlanceGauge } from './glance-gauge';
import { HostCallouts } from './host-callouts';
import { HostGauges } from './host-gauges';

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
  /** Enable the Live disclosure in this composition. */
  interactive?: boolean;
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
        label="Token rate"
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
 * (HS2-T1N4H8). Expanded shows the `m1` detail rows. Explanations live in titles and accessible names
 * (§34.4), except that the CI chip names itself and its elapsed time (`CI · 1:05`, HS2-505PHC); host
 * conditions past a threshold keep a full-width callout in both modes (§34.1).
 */
export function ProjectLiveSection({
  summary,
  callouts = [],
  host,
  hostIsRemote = false,
  expanded = false,
  interactive = true,
  showGauges = true,
}: ProjectLiveSectionProps) {
  // A passive line with nothing to show takes no slot, so its parent list keeps one gap (HS2-NJE8DW).
  const empty =
    !interactive &&
    !expanded &&
    !showGauges &&
    !host &&
    callouts.length === 0 &&
    (!summary || liveChips(summary).length === 0);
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
        {summary &&
          (expanded
            ? interactive
              ? liveToggle(summary, true, expandedContent(summary))
              : expandedContent(summary)
            : compactContent(summary, interactive, showGauges))}
        {callouts.length > 0 && <HostCallouts callouts={callouts} />}
        {host && (
          <List textInsets="rl">
            <HostGauges
              readings={host}
              compact={!expanded}
              showHostName={expanded || hostIsRemote}
              showTrend={expanded}
            />
          </List>
        )}
      </List>
    </section>
  );
}

/** Kerf Chip does not take a title (KF-AYF812). The existing wrapper carries the hover hint without a box. */
function actionChipHint(chip: LiveChip, control: SafeHtml) {
  return (
    <span class="project-live-section__hint" title={chip.title} data-live-chip-hint={chip.kind}>
      {control}
    </span>
  );
}

function waitingChip(chip: LiveChip, summary: ProjectLiveSummary) {
  const icon = chipIcon(chip, summary);
  return actionChipHint(
    chip,
    <Chip
      action={SEARCH_AND_COMPOSER_ACTIONS.showNeedsYouTickets.value}
      actionLabel={`Show tickets waiting on you (${chip.text})`}
      tone={chip.tone}
      appearance="quiet"
      shape="pill"
      icon={<LucideIcon icon={icon.icon} name={icon.name} />}
      rootAttributes={{ 'data-live-chip': 'waiting' }}
    >
      {chip.text}
    </Chip>,
  );
}

function linkedCiChip(chip: LiveChip, ci: ProjectLiveSummary['ci'], naming: CiRunNaming) {
  const icon = CI_PRESENTATION[ci.status],
    glyph = <LucideIcon icon={icon.icon} name={icon.name} />,
    clear = ciClearTarget(ci, naming),
    label = chip.text ? { children: chip.text, truncate: true as const } : { children: glyph };
  return actionChipHint(
    chip,
    <Chip
      action={COMMANDS_AND_AI_ACTIONS.openLiveCiRun.value}
      actionLabel={`${chip.text || chip.title}: open the ${ciRunLabel(ci, naming)} run`}
      tone={chip.tone}
      appearance="quiet"
      shape="pill"
      {...(chip.text ? { icon: glyph } : {})}
      rootAttributes={{
        'data-live-chip': 'ci',
        ...ciRunKey(ci),
        'data-run-url': ci.runUrl,
        ...(clear ? ciClearAttributes(clear) : {}),
      }}
      {...label}
    />,
  );
}

/** The one compact/detail disclosure. Independent actions are always outside this button. */
function liveToggle(summary: ProjectLiveSummary, expanded: boolean, content: SafeHtml) {
  const action = expanded ? 'Show compact live summary' : 'Show live details';
  return (
    <button
      type="button"
      class="project-live-section__toggle"
      {...COMMANDS_AND_AI_ACTIONS.toggleLiveSection.attrs}
      aria-expanded={String(expanded)}
      aria-label={`${action}. ${liveStateDescription(summary)}, ${lastProgressDescription(summary)}`}
    >
      {content}
    </button>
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
 * HS2-T1N4H8: the compact pills are one wrapping flow. The gauges, passive badges and passive CI
 * runs, the Needs-you action chip, and each linked CI run sit side by side and wrap only when the
 * sidebar is too narrow (replacing HS2-JR5ADM's line per run). Action chips stay outside the
 * disclosure button, beside it in the same flow (HS2-6NWFWH).
 */
function compactContent(summary: ProjectLiveSummary, interactive: boolean, showGauges: boolean) {
  const chips = liveChips(summary),
    waiting = chips.find((chip) => chip.kind === 'waiting'),
    badges = chips.filter((chip) => chip.kind !== 'waiting' && chip.kind !== 'ci'),
    runs = chips.flatMap((chip) => (chip.ci ? [{ chip, ci: chip.ci }] : [])),
    naming = ciRunNaming(runs.map(({ ci }) => ci)),
    passiveRuns = runs.filter(({ ci }) => ci.runUrl === undefined),
    linkedRuns = runs.filter(({ ci }) => ci.runUrl !== undefined);
  // HS2-6NWFWH: independently clickable chips cannot provide the disclosure's hit area.
  const needsDisclosureLabel = interactive && !showGauges && badges.length === 0 && passiveRuns.length === 0;
  const passive = (
    <>
      {showGauges && gauges(summary, false)}
      {badges.map((chip) => compactBadge(chip, summary, naming))}
      {passiveRuns.map(({ chip }) => compactBadge(chip, summary, naming))}
      {needsDisclosureLabel && (
        <Text variant="span" size="compact">
          Show live details
        </Text>
      )}
    </>
  );
  // A passive line with nothing in it renders no row, whose insets would add an empty slot (HS2-CYA9RD).
  const empty = !showGauges && badges.length === 0 && passiveRuns.length === 0 && !needsDisclosureLabel;
  if (!interactive && empty && !waiting && linkedRuns.length === 0) return undefined;
  // Chips are bordered controls: their border lines up with the resource box above, so the one flow
  // row takes control insets, not text insets (HS2-CYA9RD).
  return (
    <Row gap="xs" vAlign="middle" wrap controlInsets="rl" rootAttributes={{ 'data-live-compact-row': '' }}>
      {interactive
        ? liveToggle(
            summary,
            false,
            <Row gap="xs" vAlign="middle" wrap {...(needsDisclosureLabel ? { controlInsets: 'tb' as const } : {})}>
              {passive}
            </Row>,
          )
        : passive}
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
