/**
 * Milestone focus in ticket views (HS2-HC6CVE). A person's pinned milestones (personal per project,
 * HS2-VNQ4AS) save focus in two places:
 *
 * - Queue, Backlog and Archive in List View show one lane per eligible pinned milestone, then an
 *   Other Milestones lane holding tickets in unpinned milestones and tickets with no milestone.
 * - Queue in Columns View shows a focus strip: All, Pinned, and one choice per eligible pinned
 *   milestone. Pinned is the union of the milestones the strip shows.
 *
 * Pinned lanes and choices sort latest due date first; undated milestones come last, then by title
 * (maintainer answer 2026-12-07: "newest first" means the latest due date). A closed milestone can
 * stay pinned: Archive shows its lane, while Queue and Backlog hide it and its tickets fall into
 * Other Milestones.
 */
import type { MilestoneSearchSummary } from './api';
import type { TicketScope } from './ticket-views';

/** The ticket views pinned milestones focus: Queue (`all`), Backlog, and Archive. */
export type MilestoneFocusView = 'all' | 'backlog' | 'archive';

export const isMilestoneFocusView = (view: TicketScope): view is MilestoneFocusView =>
  view === 'all' || view === 'backlog' || view === 'archive';

export type FocusMilestone = Pick<MilestoneSearchSummary, 'id' | 'title' | 'due_on' | 'state'>;

const titleOrder = new Intl.Collator('en', { sensitivity: 'base', numeric: true });

/** Latest due date first, undated last, then title, then id so equal entries keep one order. */
export function compareFocusMilestones(a: FocusMilestone, b: FocusMilestone): number {
  if (a.due_on !== b.due_on) {
    if (!a.due_on) return 1;
    if (!b.due_on) return -1;
    return a.due_on < b.due_on ? 1 : -1;
  }
  return titleOrder.compare(a.title, b.title) || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
}

/**
 * The pinned milestones `view` focuses, in lane order. Pins whose milestone the registry no longer
 * lists are skipped; Queue and Backlog skip closed milestones, which Archive keeps. Any other view
 * (a custom view, Trash, All Tickets search) has no milestone focus.
 */
export function pinnedFocusMilestones(
  milestones: readonly FocusMilestone[],
  pinnedIds: readonly string[],
  view: TicketScope,
): FocusMilestone[] {
  if (!isMilestoneFocusView(view) || pinnedIds.length === 0) return [];
  const pinned = new Set(pinnedIds);
  return milestones
    .filter(({ id, state }) => pinned.has(id) && (view === 'archive' || state !== 'closed'))
    .sort(compareFocusMilestones);
}

export const OTHER_MILESTONES_LANE_ID = 'milestone-other';
export const OTHER_MILESTONES_TITLE = 'Other Milestones';
export const milestoneLaneId = (milestoneId: string) => `milestone:${milestoneId}`;

export interface MilestoneLane<Ticket> {
  id: string;
  title: string;
  /** The pinned milestone the lane holds; absent for Other Milestones. */
  milestoneId?: string;
  tickets: Ticket[];
}

/**
 * One lane per pinned milestone in `pinned` order, then Other Milestones, each keeping the tickets'
 * own order. Without eligible pins there are no lanes and the view stays a plain list.
 */
export function milestoneLanes<Ticket extends { milestone?: string }>(
  tickets: readonly Ticket[],
  pinned: readonly FocusMilestone[],
): MilestoneLane<Ticket>[] {
  if (pinned.length === 0) return [];
  const lanes = pinned.map(({ id, title }): MilestoneLane<Ticket> => ({
    id: milestoneLaneId(id),
    title,
    milestoneId: id,
    tickets: [],
  }));
  const byMilestone = new Map(lanes.map((lane) => [lane.milestoneId, lane]));
  const other: MilestoneLane<Ticket> = { id: OTHER_MILESTONES_LANE_ID, title: OTHER_MILESTONES_TITLE, tickets: [] };
  for (const ticket of tickets) ((ticket.milestone && byMilestone.get(ticket.milestone)) || other).tickets.push(ticket);
  return [...lanes, other];
}

/** The Columns View focus: every ticket, the pinned union, or one pinned milestone. */
export type MilestoneFocus = 'all' | 'pinned' | `milestone:${string}`;

export const ALL_MILESTONES_FOCUS = 'all' satisfies MilestoneFocus;

export function parseMilestoneFocus(value: unknown): MilestoneFocus | undefined {
  if (value === 'all' || value === 'pinned') return value;
  return typeof value === 'string' && value.startsWith('milestone:') && value.length > 'milestone:'.length
    ? (value as MilestoneFocus)
    : undefined;
}

/**
 * The focus actually shown: a remembered choice whose milestone is no longer eligible (unpinned,
 * closed in Queue, or deleted), or Pinned with nothing pinned, falls back to All.
 */
export function effectiveMilestoneFocus(
  focus: MilestoneFocus | undefined,
  pinned: readonly FocusMilestone[],
): MilestoneFocus {
  if (!focus || pinned.length === 0) return ALL_MILESTONES_FOCUS;
  if (focus === 'all' || focus === 'pinned') return focus;
  const id = focus.slice('milestone:'.length);
  return pinned.some((milestone) => milestone.id === id) ? focus : ALL_MILESTONES_FOCUS;
}

export interface MilestoneFocusChoice {
  value: MilestoneFocus;
  label: string;
  title?: string;
}

/** The focus strip's choices, or none when nothing eligible is pinned and the strip is hidden. */
export function milestoneFocusChoices(pinned: readonly FocusMilestone[]): MilestoneFocusChoice[] {
  if (pinned.length === 0) return [];
  return [
    { value: 'all', label: 'All', title: 'Show every ticket' },
    { value: 'pinned', label: 'Pinned', title: 'Show tickets in any pinned milestone' },
    ...pinned.map(({ id, title }) => ({ value: `milestone:${id}` as const, label: title })),
  ];
}

/** Whether `ticket` belongs in the board under `focus`, already resolved by effectiveMilestoneFocus. */
export function matchesMilestoneFocus(
  ticket: { milestone?: string },
  focus: MilestoneFocus,
  pinned: readonly FocusMilestone[],
): boolean {
  if (focus === 'all') return true;
  if (!ticket.milestone) return false;
  if (focus === 'pinned') return pinned.some(({ id }) => id === ticket.milestone);
  return focus === `milestone:${ticket.milestone}`;
}

const FOCUS_STORAGE_KEY = 'hotsheet.milestone-focus';

/** Each project's remembered Columns View focus, so a reload keeps it (HS2-HC6CVE). */
export function loadMilestoneFocus(storage: Pick<Storage, 'getItem'>): Record<string, MilestoneFocus> {
  let stored: unknown;
  try {
    stored = JSON.parse(storage.getItem(FOCUS_STORAGE_KEY) ?? '{}');
  } catch {
    return {};
  }
  if (!stored || typeof stored !== 'object' || Array.isArray(stored)) return {};
  const focus: Record<string, MilestoneFocus> = {};
  for (const [projectId, value] of Object.entries(stored)) {
    const parsed = parseMilestoneFocus(value);
    if (parsed && parsed !== 'all') focus[projectId] = parsed;
  }
  return focus;
}

/** The remembered focus with `projectId` set to `focus`; All is the default and is not stored. */
export function withMilestoneFocus(
  remembered: Readonly<Record<string, MilestoneFocus>>,
  projectId: string,
  focus: MilestoneFocus,
): Record<string, MilestoneFocus> {
  const others = Object.entries(remembered).filter(([id]) => id !== projectId);
  return Object.fromEntries(focus === 'all' ? others : [...others, [projectId, focus]]);
}

export function saveMilestoneFocus(
  storage: Pick<Storage, 'setItem'>,
  remembered: Readonly<Record<string, MilestoneFocus>>,
): void {
  try {
    storage.setItem(FOCUS_STORAGE_KEY, JSON.stringify(remembered));
  } catch {
    // The live focus still applies; a later choice retries the write.
  }
}
