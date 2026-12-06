import type { MilestoneHealth, MilestoneMember, MilestoneSignal, MilestoneSummary } from './api';
import type { TicketLinkMatch } from './ticket-link-resolution';

const healthDisplay = {
  done: { label: 'Done', badge: 'success', progress: 'success' },
  dropped: { label: 'Dropped', badge: 'neutral', progress: 'brand' },
  off_track: { label: 'Off Track', badge: 'danger', progress: 'danger' },
  at_risk: { label: 'At Risk', badge: 'warning', progress: 'warning' },
  unclear: { label: 'Needs Answers', badge: 'info', progress: 'brand' },
  on_track: { label: 'On Track', badge: 'success', progress: 'success' },
} as const satisfies Record<MilestoneHealth, { label: string; badge: string; progress: string }>;

export function milestoneHealth(milestone: MilestoneSummary) {
  return healthDisplay[milestone.rollup.health];
}

export function milestoneDate(date: string): string {
  const instant = new Date(`${date}T00:00:00Z`);
  if (!Number.isFinite(instant.getTime())) return date;
  return new Intl.DateTimeFormat(undefined, {
    weekday: 'short',
    month: 'short',
    day: 'numeric',
    timeZone: 'UTC',
  }).format(instant);
}

export function milestoneProgressText({ members, finished }: MilestoneSummary['rollup']['progress']): string {
  return members ? `${finished} of ${members} finished` : 'No tickets';
}

export function milestoneSignals(milestone: MilestoneSummary) {
  const { risk, clarity } = milestone.rollup;
  return {
    blocked: risk.filter((signal) => signal.code === 'blocked'),
    atRisk: risk.filter((signal) => signal.code !== 'blocked'),
    clarity,
  };
}

/** One inspector entry per ticket in a signal section, with every reason it carries (HS2-TB9YAR). */
export interface SignalTicket {
  ticket: MilestoneMember;
  key: string;
  codes: string[];
  /** The reasons in roll-up order, joined for one line. */
  detail: string;
  tone: 'warning' | 'danger' | 'neutral';
}

const SIGNAL_TONES: Readonly<Record<string, SignalTicket['tone']>> = {
  blocked: 'warning',
  stale: 'warning',
  low_confidence: 'warning',
  red_gate: 'danger',
  overdue: 'danger',
};

/**
 * Group a section's signals by ticket in first-seen order, so a ticket with several reasons shows
 * once (and the shared card keeps one key per ticket); the tone is the most severe reason's.
 */
export function signalTickets(signals: readonly MilestoneSignal[]): SignalTicket[] {
  const byKey = new Map<string, SignalTicket>(),
    rank = { neutral: 0, warning: 1, danger: 2 } as const;
  for (const { ticket, code, detail } of signals) {
    const key = `${ticket.connection_id}:${ticket.id}`,
      tone = SIGNAL_TONES[code] ?? 'neutral',
      entry = byKey.get(key);
    if (!entry) {
      byKey.set(key, { ticket, key, codes: [code], detail, tone });
      continue;
    }
    entry.codes.push(code);
    entry.detail = `${entry.detail} · ${detail}`;
    if (rank[tone] > rank[entry.tone]) entry.tone = tone;
  }
  return [...byKey.values()];
}

export function uniqueSignalTickets(signals: readonly MilestoneSignal[]): number {
  return new Set(signals.map(({ ticket }) => `${ticket.connection_id}:${ticket.id}`)).size;
}

export function splitMilestones(milestones: readonly MilestoneSummary[]) {
  const compare = (a: MilestoneSummary, b: MilestoneSummary) =>
    (a.due_on ?? '9999-99-99').localeCompare(b.due_on ?? '9999-99-99') ||
    a.title.localeCompare(b.title) ||
    a.id.localeCompare(b.id);
  return {
    open: milestones.filter((item) => item.state !== 'closed').sort(compare),
    closed: milestones.filter((item) => item.state === 'closed').sort(compare),
  };
}

/**
 * The ticket link a milestone inspector row opens (HS2-Q4BW16): the member's source-qualified identity in
 * the milestone's project, so the reader opens it whether or not the current ticket list has loaded it.
 */
export function milestoneMemberLink(project: { id: string; name: string }, member: MilestoneMember): TicketLinkMatch {
  return {
    projectId: project.id,
    projectName: project.name,
    ticketId: member.id,
    qualifiedId: `${member.connection_id}:${member.id}`,
    connectionId: member.connection_id,
    slug: member.slug,
    title: member.title,
  };
}
