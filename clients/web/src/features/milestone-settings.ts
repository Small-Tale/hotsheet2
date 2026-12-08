import { type ListReorderTarget, reorderListItems } from '@kerfjs/ui/wire-list-reorder';
import { signal } from 'kerfjs';

import type { Api, MilestoneOrderMove, MilestoneSettingsListing } from '../api';
import type { Project } from '../interactions/types';

type Target = Pick<Project, 'id' | 'apiPath'>;
type Client = Pick<Api, 'milestoneSettings' | 'setMilestonePin' | 'moveMilestoneOrder'>;
type Action = { kind: 'pin'; id: string; pinned: boolean } | { kind: 'move'; move: MilestoneOrderMove };
type Problem = { message: string; action?: Action };
interface State {
  confirmed?: MilestoneSettingsListing;
  pending: readonly Action[];
  problems: readonly Problem[];
  announcement?: string;
}

const empty: State = { pending: [], problems: [] };
export const milestoneSettingsKey = ({ id, apiPath }: Target) => JSON.stringify([id, apiPath]);
// Relative moves all edit the same shared order, while each personal pin is independent.
const intent = (action: Action) => (action.kind === 'move' ? 'order' : `pin:${action.id}`);
const otherWriteFailures = (problems: readonly Problem[], action: Action) =>
  problems.filter((problem) => problem.action && intent(problem.action) !== intent(action));

function apply(listing: MilestoneSettingsListing, action: Action): MilestoneSettingsListing {
  if (action.kind === 'move') {
    const { milestone_id, target_id, placement } = action.move;
    return {
      ...listing,
      milestones: reorderListItems(listing.milestones, ({ id }) => id, [milestone_id], {
        id: target_id,
        position: placement,
      }),
    };
  }
  const pins = new Set(listing.pinned_ids);
  if (action.pinned) pins.add(action.id);
  else pins.delete(action.id);
  return { ...listing, pinned_ids: [...pins] };
}

function message(action: Action, listing: MilestoneSettingsListing): string {
  if (action.kind === 'pin') {
    const title = listing.milestones.find(({ id }) => id === action.id)?.title;
    return title ? `${action.pinned ? 'Pinned' : 'Unpinned'} ${title}.` : 'Milestone pins updated.';
  }
  const index = listing.milestones.findIndex(({ id }) => id === action.move.milestone_id);
  const entry = listing.milestones.at(index);
  return index < 0 || !entry
    ? 'Milestone order updated.'
    : `${entry.title} moved to position ${index + 1} of ${listing.milestones.length}.`;
}

/**
 * A dragged or keyboard-moved group of cards as the server's single-milestone moves (HS2-V89JFR). Moving
 * each source beside the target in turn keeps the group in its current order: before the target in
 * order, or after it from the last source back.
 */
export function milestoneOrderMoves(sourceIds: readonly string[], target: ListReorderTarget): MilestoneOrderMove[] {
  const sources = sourceIds.filter((id) => id !== target.id);
  const ordered = target.position === 'before' ? sources : [...sources].reverse();
  return ordered.map((milestone_id) => ({ milestone_id, target_id: target.id, placement: target.position }));
}

/** A per-project persisted snapshot with immediate local actions, applied to the server in order. */
export function createMilestoneSettings(client: (target: Target) => Client) {
  const states = signal<Record<string, State>>({});
  const revisions = new Map<string, number>();
  const refreshAfterSave = new Set<string>();
  const current = (key: string) => states.peek()[key] ?? empty;
  const store = (key: string, value: State) => {
    states.value = { ...states.peek(), [key]: value };
  };
  function invalidate(key: string) {
    const revision = (revisions.get(key) ?? 0) + 1;
    revisions.set(key, revision);
    return revision;
  }
  function view(state: State) {
    return state.confirmed && state.pending.reduce(apply, state.confirmed);
  }
  async function refresh(target: Target) {
    const key = milestoneSettingsKey(target);
    if (current(key).pending.length) {
      refreshAfterSave.add(key);
      return;
    }
    const revision = invalidate(key);
    try {
      const confirmed = await client(target).milestoneSettings(target.id);
      if (revisions.get(key) !== revision) return;
      const state = current(key);
      store(key, { ...state, confirmed, problems: state.problems.filter((problem) => problem.action) });
    } catch (error) {
      if (revisions.get(key) !== revision) return;
      const state = current(key);
      store(key, {
        ...state,
        problems: [...state.problems.filter((problem) => problem.action), { message: String(error) }],
      });
    }
  }
  async function flush(target: Target, key: string) {
    let action = current(key).pending.at(0);
    while (action) {
      try {
        const api = client(target);
        const confirmed = await (action.kind === 'pin'
          ? api.setMilestonePin(target.id, action.id, action.pinned)
          : api.moveMilestoneOrder(target.id, action.move));
        const state = current(key);
        store(key, {
          ...state,
          confirmed,
          pending: state.pending.slice(1),
          problems: otherWriteFailures(state.problems, action),
          announcement: message(action, confirmed),
        });
      } catch (error) {
        const state = current(key);
        const pending = state.pending.slice(1);
        const failedIntent = intent(action);
        const problems = otherWriteFailures(state.problems, action);
        if (!pending.some((queued) => intent(queued) === failedIntent))
          problems.push({ message: String(error), action });
        store(key, { ...state, pending, problems });
        refreshAfterSave.add(key);
      }
      action = current(key).pending.at(0);
    }
    if (refreshAfterSave.delete(key)) await refresh(target);
  }
  function submit(target: Target, action: Action) {
    const key = milestoneSettingsKey(target);
    const state = current(key);
    const listing = view(state);
    if (!listing) return false;
    if (action.kind === 'pin') {
      if (!listing.milestones.some(({ id }) => id === action.id)) return false;
    } else {
      const { milestone_id, target_id } = action.move;
      if (
        milestone_id === target_id ||
        ![milestone_id, target_id].every((id) => listing.milestones.some((row) => row.id === id))
      )
        return false;
    }
    invalidate(key);
    store(key, {
      ...state,
      pending: [...state.pending, action],
      problems: otherWriteFailures(state.problems, action),
      announcement: undefined,
    });
    if (!state.pending.length) void flush(target, key);
    return true;
  }
  return {
    refresh,
    view(target: Target) {
      const projectKey = milestoneSettingsKey(target);
      const state = states.value[projectKey] ?? empty;
      return {
        projectKey,
        listing: view(state),
        problem: state.problems.at(0)?.message,
        announcement: state.announcement,
      };
    },
    pin(target: Target, id: string, pinned: boolean) {
      submit(target, { kind: 'pin', id, pinned });
    },
    move(target: Target, move: MilestoneOrderMove) {
      submit(target, { kind: 'move', move });
    },
    retry(target: Target) {
      const key = milestoneSettingsKey(target);
      const state = current(key);
      const problem = state.problems.at(0);
      if (problem?.action && submit(target, problem.action)) return;
      store(key, { ...state, problems: state.problems.slice(1) });
      void refresh(target);
    },
  };
}
