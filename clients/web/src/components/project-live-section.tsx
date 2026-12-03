import './project-live-section.css';

import { Badge } from '@kerfjs/ui/badge';
import { Chip } from '@kerfjs/ui/chip';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Row } from '@kerfjs/ui/row';
import { Spacer } from '@kerfjs/ui/spacer';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { Text } from '@kerfjs/ui/text';
import { BatteryWarning, Cpu, HardDrive, type IconNode, MemoryStick, Thermometer, Timer, WifiOff } from 'lucide';

import {
  CI_PRESENTATION,
  ciClearAttributes,
  type CiClearTarget,
  ciClearTarget,
  ciRow,
  ciRunLabel,
  ciRunNaming,
} from '../ci-presentation';
import type { HostGaugeReadings } from '../host-gauges';
import type { HostHealthSignalId } from '../host-health';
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
}

const CALLOUT_ICONS: Readonly<Record<HostHealthSignalId, { icon: IconNode; name: string }>> = {
  disk: { icon: HardDrive, name: 'hard-drive' },
  memory: { icon: MemoryStick, name: 'memory-stick' },
  cpu: { icon: Cpu, name: 'cpu' },
  power: { icon: BatteryWarning, name: 'battery-warning' },
  network: { icon: WifiOff, name: 'wifi-off' },
  thermal: { icon: Thermometer, name: 'thermometer' },
};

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
 * default) is one line of two bare gauges and glyph chips that appear only when they have something
 * to say; expanded shows the `m1` detail rows. Explanations live only in titles and accessible names
 * (§34.4), except that the CI chip names itself and its elapsed time (`CI · 1:05`, HS2-505PHC); host
 * conditions past a threshold keep a full-width callout in both modes (§34.1).
 */
export function ProjectLiveSection({
  summary,
  callouts = [],
  host,
  hostIsRemote = false,
  expanded = false,
}: ProjectLiveSectionProps) {
  const chips = summary ? liveChips(summary) : [];
  // HS2-15TCAN, HS2-P46CQ5: the Needs-you chip and each CI chip whose run has a page act on their own, so
  // in compact mode they are sibling actions beside the toggle rather than part of it (a button cannot
  // hold another control). The rest stay inside the toggle.
  const actionChips = expanded ? [] : chips.filter(actsOnItsOwn),
    toggleChips = actionChips.length ? chips.filter((chip) => !actsOnItsOwn(chip)) : chips;
  return (
    <section
      class="project-live-section"
      data-component="project-live-section"
      data-mode={expanded ? 'expanded' : 'compact'}
      aria-label="Live"
    >
      {/* 16px between the gauges and badges and the host callouts (HS2-0EQMZZ); callouts stay 8px apart. */}
      <List gap="m">
        {summary && actionChips.length === 0 && liveToggle(summary, expanded, chips)}
        {summary && actionChips.length > 0 && (
          <Row gap="xs" vAlign="middle" wrap textInsets="rl" rootAttributes={{ 'data-live-compact-row': '' }}>
            {liveToggle(summary, expanded, toggleChips, false)}
            {actionChips.map((chip) => actionChip(chip, summary, chips))}
          </Row>
        )}
        {callouts.length > 0 && (
          <List gap="xs" rootAttributes={{ 'data-host-callouts': '' }}>
            {callouts.map((callout) => (
              <StateBanner
                title={callout.text}
                tone={callout.level === 'critical' ? 'danger' : 'warning'}
                urgency={callout.level === 'critical' ? 'alert' : 'status'}
                icon={
                  <LucideIcon icon={CALLOUT_ICONS[callout.signal].icon} name={CALLOUT_ICONS[callout.signal].name} />
                }
                rootAttributes={{ 'data-key': `host-callout:${callout.signal}`, 'data-host-callout': callout.signal }}
              />
            ))}
          </List>
        )}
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

/** Whether a compact chip is its own action (HS2-15TCAN, HS2-P46CQ5): Needs you, or a CI run with a page. */
function actsOnItsOwn(chip: LiveChip): boolean {
  return chip.kind === 'waiting' || (chip.kind === 'ci' && chip.ci?.runUrl !== undefined);
}

/**
 * A compact chip that acts on its own, beside the toggle: Needs you searches for the tickets it counts
 * (HS2-15TCAN), and a CI chip opens its run's page (HS2-P46CQ5) while keeping its Clear CI Status target.
 * Kerf `Chip` takes no `title` yet (KF-AYF812), so an app wrapper that adds no box carries the hover hint.
 */
function actionChip(chip: LiveChip, summary: ProjectLiveSummary, chips: readonly LiveChip[]) {
  return (
    <span class="project-live-section__hint" title={chip.title} data-live-chip-hint={chip.kind}>
      {actionChipControl(chip, summary, chips)}
    </span>
  );
}

function actionChipControl(chip: LiveChip, summary: ProjectLiveSummary, chips: readonly LiveChip[]) {
  const icon = chipIcon(chip, summary),
    glyph = <LucideIcon icon={icon.icon} name={icon.name} />;
  if (chip.kind === 'waiting')
    return (
      <Chip
        action={SEARCH_AND_COMPOSER_ACTIONS.showNeedsYouTickets.value}
        actionLabel={`Show tickets waiting on you (${chip.text})`}
        tone={chip.tone}
        appearance="quiet"
        shape="pill"
        icon={glyph}
        rootAttributes={{ 'data-live-chip': 'waiting' }}
      >
        {chip.text}
      </Chip>
    );
  const ci = chip.ci!,
    naming = ciRunNaming(chips.flatMap((each) => each.ci ?? [])),
    clear = ciClearTarget(ci, naming);
  return (
    <Chip
      action={COMMANDS_AND_AI_ACTIONS.openLiveCiRun.value}
      actionLabel={`${chip.text || chip.title}: open the ${ciRunLabel(ci, naming)} run`}
      tone={chip.tone}
      appearance="quiet"
      shape="pill"
      {...(chip.text ? { icon: glyph } : {})}
      rootAttributes={{
        'data-live-chip': 'ci',
        'data-key': `ci:${ci.branch}:${ci.workflow ?? ''}`,
        'data-run-url': ci.runUrl,
        ...(clear ? ciClearAttributes(clear) : {}),
      }}
    >
      {chip.text || glyph}
    </Chip>
  );
}

/** The compact/detail toggle: the gauges and every chip that does not act on its own (HS2-9J6PPR). */
function liveToggle(
  summary: ProjectLiveSummary,
  expanded: boolean,
  chips: readonly LiveChip[],
  // Beside action chips the outer row owns the text insets, so a wrapped chip aligns with the gauges and
  // no inset is counted twice (HS2-P46CQ5).
  insets = true,
) {
  return (
    <button
      type="button"
      class="project-live-section__toggle"
      {...COMMANDS_AND_AI_ACTIONS.toggleLiveSection.attrs}
      aria-expanded={String(expanded)}
      aria-label={`${liveToggleLabel(expanded)}. ${liveStateDescription(summary)}, ${lastProgressDescription(summary)}`}
    >
      {expanded ? expandedContent(summary) : compactContent(summary, chips, insets)}
    </button>
  );
}

/** The toggle's action, naming the mode a press switches to (HS2-9J6PPR). */
function liveToggleLabel(expanded: boolean): string {
  return expanded ? 'Show compact live summary' : 'Show live details';
}

/** Compact (`r3`): one line of two bare gauges and the chips that have something to say. */
function compactContent(summary: ProjectLiveSummary, chips: readonly LiveChip[], insets: boolean) {
  return (
    <Row gap="xs" vAlign="middle" wrap {...(insets ? { textInsets: 'rl' as const } : {})}>
      {gauges(summary, false)}
      {chips.map((chip) => {
        const icon = chipIcon(chip, summary),
          // HS2-7PSBHQ, HS2-D3JJ49: each CI chip names its run for Clear CI Status in the context menu.
          clear = chip.ci ? ciClearTarget(chip.ci, ciRunNaming(chips.flatMap((each) => each.ci ?? []))) : undefined;
        return (
          <Badge
            tone={chip.tone}
            appearance="quiet"
            shape="pill"
            title={chip.title}
            label={chip.title}
            rootAttributes={{
              'data-live-chip': chip.kind,
              ...(chip.ci ? { 'data-key': `ci:${chip.ci.branch}:${chip.ci.workflow ?? ''}` } : {}),
              ...(clear ? ciClearAttributes(clear) : {}),
            }}
            {...(chip.text ? { icon: <LucideIcon icon={icon.icon} name={icon.name} /> } : {})}
          >
            {chip.text || <LucideIcon icon={icon.icon} name={icon.name} />}
          </Badge>
        );
      })}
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
