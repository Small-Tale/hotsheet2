/**
 * Milestone focus in ticket views (HS2-HC6CVE, HS2-FTX6RC). The milestones a view focuses are a
 * default set, the three open milestones due soonest (HS2-P7VXRC), plus the viewer's eligible pinned
 * milestones (personal per project, HS2-VNQ4AS). Every ticket view (Queue, Backlog, Archive, Trash
 * and custom views) shows them in both layouts:
 *
 * - List View shows one lane per shown milestone, then an Other Milestones lane holding tickets in
 *   other milestones and tickets with no milestone.
 * - Both layouts show a focus strip above the board or lanes: All, Pinned (only when something is
 *   pinned), and one choice per shown milestone. Pinned is the union of the eligible pinned
 *   milestones only. In List View a choice keeps only its lanes; Other Milestones shows under All.
 *
 * Lanes and choices sort latest due date first; undated milestones come last, then by title
 * (maintainer answer 2026-12-07: "newest first" means the latest due date). A closed milestone can
 * stay pinned: Archive, Trash and custom views, which can hold finished tickets, show its lane,
 * while Queue and Backlog hide it and its tickets fall into Other Milestones. Each view remembers
 * its own choice (maintainer answers 2026-12-16).
 */
import type { MilestoneSearchSummary } from './api';
import { ALL_TICKETS_SCOPE, type TicketScope, type TicketView } from './ticket-views';

/** The ticket views milestones focus: every sidebar ticket view except the parsing-errors list. */
export type MilestoneFocusView = Exclude<TicketView, 'errors'>;

export const isMilestoneFocusView = (view: TicketScope): view is MilestoneFocusView =>
  view !== 'errors' && view !== ALL_TICKETS_SCOPE;

/** Queue and Backlog hold work still to do, so a closed pinned milestone gets no lane or choice there. */
const hidesClosedPins = (view: MilestoneFocusView) => view === 'all' || view === 'backlog';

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
 * lists are skipped; Queue and Backlog skip closed milestones, which the other views keep. The
 * parsing-errors list and the All Tickets search scope have no milestone focus.
 */
export function pinnedFocusMilestones(
  milestones: readonly FocusMilestone[],
  pinnedIds: readonly string[],
  view: TicketScope,
): FocusMilestone[] {
  if (!isMilestoneFocusView(view) || pinnedIds.length === 0) return [];
  const pinned = new Set(pinnedIds);
  return milestones
    .filter(({ id, state }) => pinned.has(id) && (!hidesClosedPins(view) || state !== 'closed'))
    .sort(compareFocusMilestones);
}

/** How many open milestones a view shows before any pin (HS2-P7VXRC). */
export const DEFAULT_FOCUS_MILESTONE_COUNT = 3;

/**
 * The default set (HS2-P7VXRC, maintainer rule 5): open milestones only, so unknown placeholders and
 * closed milestones never qualify. Dated milestones fill it first, earliest due date first; undated
 * ones fill only the slots fewer than three dated milestones leave, so an undated catch-all such as
 * Future Work never crowds out a dated milestone. Ties go by title, then id. Pin a milestone to show
 * it anyway.
 */
export function defaultFocusMilestones(milestones: readonly FocusMilestone[]): FocusMilestone[] {
  const open = milestones.filter(({ state }) => state === 'open'),
    byTitle = (a: FocusMilestone, b: FocusMilestone) =>
      titleOrder.compare(a.title, b.title) || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0),
    dated = open
      .filter(({ due_on }) => due_on)
      .sort((a, b) => (a.due_on! < b.due_on! ? -1 : a.due_on! > b.due_on! ? 1 : byTitle(a, b))),
    undated = open.filter(({ due_on }) => !due_on).sort(byTitle);
  return [...dated, ...undated].slice(0, DEFAULT_FOCUS_MILESTONE_COUNT);
}

/** The milestones a view shows, in lane order, and the eligible pinned ones among them. */
export interface FocusMilestones {
  shown: FocusMilestone[];
  pinned: FocusMilestone[];
}

/**
 * What `view` focuses (HS2-P7VXRC): the default set plus the viewer's eligible pins, in lane order.
 * `pinned` keeps only the eligible pins, for the strip's Pinned choice. Views without milestone
 * focus show nothing.
 */
export function focusMilestones(
  milestones: readonly FocusMilestone[],
  pinnedIds: readonly string[],
  view: TicketScope,
): FocusMilestones {
  if (!isMilestoneFocusView(view)) return { shown: [], pinned: [] };
  const pinned = pinnedFocusMilestones(milestones, pinnedIds, view),
    pinnedIdSet = new Set(pinned.map(({ id }) => id)),
    shown = [...pinned, ...defaultFocusMilestones(milestones).filter(({ id }) => !pinnedIdSet.has(id))];
  return { shown: shown.sort(compareFocusMilestones), pinned };
}

export const OTHER_MILESTONES_LANE_ID = 'milestone-other';
export const OTHER_MILESTONES_TITLE = 'Other Milestones';
export const milestoneLaneId = (milestoneId: string) => `milestone:${milestoneId}`;

export interface MilestoneLane<Ticket> {
  id: string;
  title: string;
  /** The shown milestone the lane holds; absent for Other Milestones. */
  milestoneId?: string;
  tickets: Ticket[];
}

/**
 * One lane per shown milestone in `shown` order, then Other Milestones, each keeping the tickets'
 * own order. With no milestone shown there are no lanes and the view stays a plain list.
 */
export function milestoneLanes<Ticket extends { milestone?: string }>(
  tickets: readonly Ticket[],
  shown: readonly FocusMilestone[],
): MilestoneLane<Ticket>[] {
  if (shown.length === 0) return [];
  const lanes = shown.map(({ id, title }): MilestoneLane<Ticket> => ({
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

/** A view's focus: every ticket, the pinned union, or one shown milestone. */
export type MilestoneFocus = 'all' | 'pinned' | `milestone:${string}`;

export const ALL_MILESTONES_FOCUS = 'all' satisfies MilestoneFocus;

export function parseMilestoneFocus(value: unknown): MilestoneFocus | undefined {
  if (value === 'all' || value === 'pinned') return value;
  return typeof value === 'string' && value.startsWith('milestone:') && value.length > 'milestone:'.length
    ? (value as MilestoneFocus)
    : undefined;
}

/**
 * The focus actually shown: a remembered choice whose milestone is no longer shown (out of the
 * default set and unpinned, closed in Queue, or deleted), or Pinned with nothing eligible pinned,
 * falls back to All. The remembered choice returns once its milestone or a pin does.
 */
export function effectiveMilestoneFocus(
  focus: MilestoneFocus | undefined,
  { shown, pinned }: FocusMilestones,
): MilestoneFocus {
  if (!focus || focus === 'all') return ALL_MILESTONES_FOCUS;
  if (focus === 'pinned') return pinned.length ? focus : ALL_MILESTONES_FOCUS;
  const id = focus.slice('milestone:'.length);
  return shown.some((milestone) => milestone.id === id) ? focus : ALL_MILESTONES_FOCUS;
}

export interface MilestoneFocusChoice {
  value: MilestoneFocus;
  label: string;
  title?: string;
}

/**
 * The focus strip's choices: All, Pinned only when something eligible is pinned (HS2-P7VXRC), then
 * each shown milestone. None when no milestone is shown, and the strip is hidden.
 */
export function milestoneFocusChoices({ shown, pinned }: FocusMilestones): MilestoneFocusChoice[] {
  if (shown.length === 0) return [];
  return [
    { value: 'all', label: 'All', title: 'Show every ticket' },
    ...(pinned.length
      ? [{ value: 'pinned' as const, label: 'Pinned', title: 'Show tickets in any pinned milestone' }]
      : []),
    ...shown.map(({ id, title }) => ({ value: `milestone:${id}` as const, label: title })),
  ];
}

/**
 * The List View lanes `focus` keeps (HS2-FTX6RC): every lane under All, the pinned milestones' lanes
 * under Pinned, or the one chosen milestone's lane. Other Milestones shows only under All.
 */
export function focusedMilestoneLanes<Lane extends { milestoneId?: string }>(
  lanes: readonly Lane[],
  focus: MilestoneFocus,
  { pinned }: Pick<FocusMilestones, 'pinned'>,
): Lane[] {
  if (focus === 'all') return [...lanes];
  return lanes.filter(({ milestoneId }) =>
    milestoneId === undefined
      ? false
      : focus === 'pinned'
        ? pinned.some(({ id }) => id === milestoneId)
        : focus === `milestone:${milestoneId}`,
  );
}

/** Whether `ticket` belongs in the board under `focus`, already resolved by effectiveMilestoneFocus. */
export function matchesMilestoneFocus(
  ticket: { milestone?: string },
  focus: MilestoneFocus,
  { pinned }: Pick<FocusMilestones, 'pinned'>,
): boolean {
  if (focus === 'all') return true;
  if (!ticket.milestone) return false;
  if (focus === 'pinned') return pinned.some(({ id }) => id === ticket.milestone);
  return focus === `milestone:${ticket.milestone}`;
}

const FOCUS_STORAGE_KEY = 'hotsheet.milestone-focus';

/** Each project's remembered focus per view (HS2-FTX6RC): project id, then view, then the choice. */
export type RememberedMilestoneFocus = Partial<Record<string, Partial<Record<MilestoneFocusView, MilestoneFocus>>>>;

const isRecord = (value: unknown): value is Record<string, unknown> =>
  !!value && typeof value === 'object' && !Array.isArray(value);

/**
 * Each project's remembered focus per view, so a reload keeps it (HS2-HC6CVE). Before HS2-FTX6RC a
 * project kept one choice, made in Queue's Columns View, so a bare choice is read as Queue's.
 */
export function loadMilestoneFocus(storage: Pick<Storage, 'getItem'>): RememberedMilestoneFocus {
  let stored: unknown;
  try {
    stored = JSON.parse(storage.getItem(FOCUS_STORAGE_KEY) ?? '{}');
  } catch {
    return {};
  }
  if (!isRecord(stored)) return {};
  const remembered: RememberedMilestoneFocus = {};
  for (const [projectId, value] of Object.entries(stored)) {
    const views: Partial<Record<MilestoneFocusView, MilestoneFocus>> = {};
    for (const [view, choice] of isRecord(value) ? Object.entries(value) : [['all', value] as const]) {
      const parsed = parseMilestoneFocus(choice);
      if (parsed && parsed !== 'all' && isMilestoneFocusView(view as TicketScope))
        views[view as MilestoneFocusView] = parsed;
    }
    if (Object.keys(views).length) remembered[projectId] = views;
  }
  return remembered;
}

/** The remembered focus with `projectId`'s `view` set to `focus`; All is the default and is not stored. */
export function withMilestoneFocus(
  remembered: Readonly<RememberedMilestoneFocus>,
  projectId: string,
  view: MilestoneFocusView,
  focus: MilestoneFocus,
): RememberedMilestoneFocus {
  const views = Object.fromEntries(
    Object.entries(remembered[projectId] ?? {}).filter(([key]) => key !== view),
  ) as Partial<Record<MilestoneFocusView, MilestoneFocus>>;
  if (focus !== 'all') views[view] = focus;
  const others = Object.entries(remembered).filter(([id]) => id !== projectId);
  return Object.fromEntries(Object.keys(views).length ? [...others, [projectId, views]] : others);
}

export function saveMilestoneFocus(
  storage: Pick<Storage, 'setItem'>,
  remembered: Readonly<RememberedMilestoneFocus>,
): void {
  try {
    storage.setItem(FOCUS_STORAGE_KEY, JSON.stringify(remembered));
  } catch {
    // The live focus still applies; a later choice retries the write.
  }
}
