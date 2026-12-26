import { signal } from 'kerfjs';

import type { Api, MilestoneSearchSummary, SettingProvenance } from '../api';
import type { Project } from '../interactions/types';
import { errorText } from '../json-value';
import { isTicketGroupId } from '../ticket-groups';
import { milestoneSettingsKey } from './milestone-settings';

export const WORK_FOCUS_KEY = 'coordination.focused_milestones';
export const WORK_FOCUS_FIELD = 'milestone-work-focus';
type Target = Pick<Project, 'id' | 'apiPath'>;
type Client = Pick<Api, 'settingsProvenance' | 'saveSettingScope'>;

interface Selection {
  ids: string[];
  malformed: boolean;
  revision: string;
}
interface Draft {
  ids: string[];
  base: string;
}
interface FocusState {
  confirmed?: Selection;
  draft?: Draft;
  saving?: boolean;
  readError?: string;
  writeError?: string;
}

const sorted = (ids: readonly string[]) => [...new Set(ids)].sort();
const sameIds = (left: readonly string[], right: readonly string[]) =>
  left.length === right.length && left.every((id, index) => id === right[index]);

/** HS2-6HP49D: admission reads the Shared layer only. Legacy values in other scopes cannot
 * override it, and an ambiguous null from an invalid setting must not become unrestricted. */
function selection(entry: SettingProvenance | undefined): Selection {
  if (!entry || entry.key !== WORK_FOCUS_KEY || entry.scopes.length !== 1 || entry.scopes[0] !== 'shared')
    throw new Error('Shared AI work focus is unavailable on this host.');
  const shared = entry.layers.shared;
  const raw = shared === null && entry.source === null ? [] : shared;
  const ids = Array.isArray(raw)
    ? sorted(raw.filter((id): id is string => typeof id === 'string' && id.length > 0))
    : [];
  const malformed = !Array.isArray(raw) || ids.length !== raw.length || ids.some((id) => !isTicketGroupId(id));
  return { ids, malformed, revision: JSON.stringify(malformed ? [raw, entry.source] : ids) };
}

export interface WorkFocusView {
  applied?: readonly string[];
  draft: readonly string[];
  choices: readonly { value: string; label: string }[];
  appliedNames: readonly string[];
  unavailable: readonly string[];
  /** Titles of `unavailable`, with an ID fallback for a milestone the registry does not list. */
  unavailableNames: readonly string[];
  /** The staged set still holds a milestone that is not open. */
  draftUnavailable: boolean;
  malformed: boolean;
  loading: boolean;
  registryUnavailable: boolean;
  dirty: boolean;
  conflict: boolean;
  saving: boolean;
  canApply: boolean;
  readError?: string;
  writeError?: string;
}

/** An actual shared read and an explicitly staged change. Neither a bad setting nor a missing
 * registry entry is interpreted as an empty admission policy. */
export function workFocusView(
  state: FocusState,
  milestones: readonly MilestoneSearchSummary[] | undefined,
): WorkFocusView {
  const { confirmed, draft, readError, writeError } = state;
  const byId = new Map(milestones?.map((row) => [row.id, row]));
  const open = new Set(
    milestones?.filter((row) => row.state === 'open' && isTicketGroupId(row.id)).map((row) => row.id),
  );
  const draftIds = draft?.ids ?? confirmed?.ids ?? [];
  const unavailable = (confirmed?.ids ?? []).filter(
    (id) => !isTicketGroupId(id) || (milestones !== undefined && !open.has(id)),
  );
  const missing = draftIds.filter((id) => !open.has(id));
  const name = (id: string) => byId.get(id)?.title ?? `Milestone ${id}`;
  const dirty = Boolean(draft && confirmed && (confirmed.malformed || !sameIds(draft.ids, confirmed.ids)));
  const conflict = Boolean(draft && confirmed && draft.base !== confirmed.revision);
  return {
    applied: confirmed?.ids,
    draft: draftIds,
    choices: [
      ...(milestones ?? []).filter((row) => open.has(row.id)).map(({ id, title }) => ({ value: id, label: title })),
      // HS2-6HP49D: a retained unavailable ID stays an enabled, chosen choice. Kerf never shows a
      // disabled choice as chosen, so the closed control would read as Unrestricted. Once removed
      // from the staged set it leaves the choices, so it cannot be chosen again.
      ...missing.map((id) => ({ value: id, label: `${name(id)} (unavailable)` })),
    ],
    appliedNames: (confirmed?.ids ?? []).map(name),
    unavailable,
    unavailableNames: unavailable.map(name),
    draftUnavailable: missing.length > 0,
    malformed: confirmed?.malformed ?? false,
    loading: confirmed === undefined && !readError,
    registryUnavailable: milestones === undefined,
    dirty,
    conflict,
    saving: state.saving ?? false,
    canApply: dirty && !conflict && !state.saving && !readError && milestones !== undefined && missing.length === 0,
    readError,
    writeError,
  };
}

/** Per exact checkout and route, keep an unsaved scope change separate from the authoritative
 * read. A concurrent change is shown before writing; no transient empty scope is published. */
export function createMilestoneWorkFocus(client: (target: Target) => Client, saved: () => void) {
  const states = signal<Record<string, FocusState>>({});
  const revisions = new Map<string, number>();
  const refreshAfterSave = new Set<string>();
  const keyOf = milestoneSettingsKey;
  const current = (key: string) => states.peek()[key] ?? {};
  const store = (key: string, value: FocusState) => {
    states.value = { ...states.peek(), [key]: value };
  };
  const invalidate = (key: string) => {
    const revision = (revisions.get(key) ?? 0) + 1;
    revisions.set(key, revision);
    return revision;
  };
  const read = async (target: Target) =>
    selection((await client(target).settingsProvenance(target.id, [WORK_FOCUS_KEY])).at(0));

  async function refresh(target: Target) {
    const key = keyOf(target);
    if (current(key).saving) {
      refreshAfterSave.add(key);
      return;
    }
    const revision = invalidate(key);
    try {
      const confirmed = await read(target);
      if (revisions.get(key) !== revision) return;
      const previous = current(key);
      // A late shared observation may confirm a save whose response was lost.
      const draft =
        previous.draft && !confirmed.malformed && sameIds(previous.draft.ids, confirmed.ids)
          ? undefined
          : previous.draft;
      store(key, {
        ...previous,
        confirmed,
        draft,
        readError: undefined,
        writeError: draft ? previous.writeError : undefined,
      });
    } catch (error) {
      if (revisions.get(key) === revision) store(key, { ...current(key), readError: errorText(error) });
    }
  }
  function edit(target: Target, ids: readonly string[]) {
    const key = keyOf(target),
      state = current(key);
    if (
      !state.confirmed ||
      state.saving ||
      state.readError ||
      (state.draft && state.draft.base !== state.confirmed.revision)
    )
      return;
    const next = sorted(ids);
    store(key, {
      ...state,
      draft:
        !state.confirmed.malformed && sameIds(next, state.confirmed.ids)
          ? undefined
          : { ids: next, base: state.confirmed.revision },
      writeError: undefined,
    });
  }
  async function apply(target: Target, milestones: readonly MilestoneSearchSummary[] | undefined) {
    const key = keyOf(target),
      state = current(key),
      draft = state.draft;
    if (!draft || !workFocusView(state, milestones).canApply) return;
    invalidate(key);
    store(key, { ...state, saving: true, writeError: undefined });
    try {
      const fresh = await read(target);
      if (fresh.revision !== draft.base) {
        store(key, { ...current(key), confirmed: fresh, saving: false });
        return;
      }
      const confirmed = selection(
        await client(target).saveSettingScope(target.id, WORK_FOCUS_KEY, 'shared', draft.ids),
      );
      if (confirmed.malformed || !sameIds(confirmed.ids, draft.ids))
        throw new Error('The saved focus could not be confirmed.');
      store(key, { confirmed });
      saved();
    } catch (error) {
      store(key, { ...current(key), saving: false, writeError: errorText(error) });
      refreshAfterSave.add(key);
    } finally {
      if (refreshAfterSave.delete(key)) await refresh(target);
    }
  }
  return {
    refresh,
    edit,
    apply,
    repair(target: Target, milestones: readonly MilestoneSearchSummary[] | undefined) {
      if (!milestones) return;
      const view = workFocusView(current(keyOf(target)), milestones);
      edit(
        target,
        view.draft.filter((id) =>
          milestones.some((row) => row.id === id && row.state === 'open' && isTicketGroupId(id)),
        ),
      );
    },
    discard(target: Target) {
      const key = keyOf(target),
        state = current(key);
      if (!state.saving) store(key, { ...state, draft: undefined, writeError: undefined });
    },
    view(target: Target, milestones: readonly MilestoneSearchSummary[] | undefined) {
      return workFocusView(states.value[keyOf(target)] ?? {}, milestones);
    },
  };
}
