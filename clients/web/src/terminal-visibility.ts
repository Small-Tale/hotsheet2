import type { TerminalDashboardGroup } from './components/terminal-dashboard';
import { isRecord, parseJson } from './json-value';

export const DEFAULT_TERMINAL_VISIBILITY_GROUP_ID = 'default';
export const DEFAULT_TERMINAL_VISIBILITY_GROUP_NAME = 'Default';
export const TERMINAL_VISIBILITY_STORAGE_KEY = 'hotsheet.terminals.visibility-groups';
export const TERMINAL_DASHBOARD_VISIBILITY_SCOPE = 'dashboard';
export type TerminalVisibilityType = 'shell' | 'ai' | 'chat';
export const TERMINAL_VISIBILITY_TYPES: readonly TerminalVisibilityType[] = ['shell', 'ai', 'chat'];

export interface TerminalVisibilityGroup {
  id: string;
  name: string;
  hiddenKeys: string[];
  hiddenTypes?: TerminalVisibilityType[];
  /** List and show minimized projects' items in this workspace; absent means off (HS2-W1XEH7). */
  showMinimized?: boolean;
}
export interface TerminalVisibilityState {
  groups: TerminalVisibilityGroup[];
  activeByScope: Record<string, string>;
}

export const terminalProjectVisibilityScope = (projectId: string) => `project:${projectId}`;
const defaultTerminalVisibilityGroup = (): TerminalVisibilityGroup => ({
  id: DEFAULT_TERMINAL_VISIBILITY_GROUP_ID,
  name: DEFAULT_TERMINAL_VISIBILITY_GROUP_NAME,
  hiddenKeys: [],
});

export function initialTerminalVisibilityState(): TerminalVisibilityState {
  return { groups: [defaultTerminalVisibilityGroup()], activeByScope: {} };
}

export function parseTerminalVisibilityState(raw: string | null): TerminalVisibilityState {
  if (!raw) return initialTerminalVisibilityState();
  try {
    const value = parseJson(raw);
    if (!isRecord(value) || !Array.isArray(value.groups)) return initialTerminalVisibilityState();
    const seen = new Set<string>(),
      groups: TerminalVisibilityGroup[] = [];
    for (const item of value.groups) {
      if (!isRecord(item)) continue;
      const candidate = item;
      if (
        typeof candidate.id !== 'string' ||
        !candidate.id ||
        seen.has(candidate.id) ||
        typeof candidate.name !== 'string' ||
        !candidate.name.trim()
      )
        continue;
      const hiddenKeys = Array.isArray(candidate.hiddenKeys)
        ? [...new Set(candidate.hiddenKeys.filter((key): key is string => typeof key === 'string' && Boolean(key)))]
        : [];
      seen.add(candidate.id);
      const hiddenTypes = Array.isArray(candidate.hiddenTypes)
        ? terminalVisibilityTypes(candidate.hiddenTypes.filter((type): type is string => typeof type === 'string'))
        : [];
      groups.push({
        id: candidate.id,
        name: candidate.name.trim(),
        hiddenKeys,
        hiddenTypes,
        ...(candidate.showMinimized === true ? { showMinimized: true } : {}),
      });
    }
    if (!groups.some((group) => group.id === DEFAULT_TERMINAL_VISIBILITY_GROUP_ID))
      groups.unshift({
        id: DEFAULT_TERMINAL_VISIBILITY_GROUP_ID,
        name: DEFAULT_TERMINAL_VISIBILITY_GROUP_NAME,
        hiddenKeys: [],
      });
    const activeByScope: Record<string, string> = {},
      valid = new Set(groups.map((group) => group.id));
    if (value.activeByScope && typeof value.activeByScope === 'object' && !Array.isArray(value.activeByScope))
      for (const [scope, id] of Object.entries(value.activeByScope))
        if (scope && typeof id === 'string' && id !== DEFAULT_TERMINAL_VISIBILITY_GROUP_ID && valid.has(id))
          activeByScope[scope] = id;
    return { groups, activeByScope };
  } catch {
    return initialTerminalVisibilityState();
  }
}

export function activeTerminalVisibilityGroup(state: TerminalVisibilityState, scope: string): TerminalVisibilityGroup {
  const id = state.activeByScope[scope] ?? DEFAULT_TERMINAL_VISIBILITY_GROUP_ID;
  return (
    state.groups.find((group) => group.id === id) ??
    state.groups.find((group) => group.id === DEFAULT_TERMINAL_VISIBILITY_GROUP_ID) ??
    defaultTerminalVisibilityGroup()
  );
}

export function selectTerminalVisibilityGroup(
  state: TerminalVisibilityState,
  scope: string,
  id: string,
): TerminalVisibilityState {
  if (!state.groups.some((group) => group.id === id)) return state;
  const activeByScope =
    id === DEFAULT_TERMINAL_VISIBILITY_GROUP_ID
      ? Object.fromEntries(Object.entries(state.activeByScope).filter(([candidateScope]) => candidateScope !== scope))
      : { ...state.activeByScope, [scope]: id };
  return { ...state, activeByScope };
}

export function addTerminalVisibilityGroup(
  state: TerminalVisibilityState,
  id: string,
  name = 'New group',
): { state: TerminalVisibilityState; group: TerminalVisibilityGroup } {
  const unique = id && !state.groups.some((group) => group.id === id) ? id : `group-${state.groups.length + 1}`;
  const group = { id: unique, name: name.trim() || 'New group', hiddenKeys: [] };
  return { state: { ...state, groups: [...state.groups, group] }, group };
}

export function renameTerminalVisibilityGroup(
  state: TerminalVisibilityState,
  id: string,
  name: string,
): TerminalVisibilityState {
  const trimmed = name.trim();
  if (!trimmed || id === DEFAULT_TERMINAL_VISIBILITY_GROUP_ID) return state;
  return { ...state, groups: state.groups.map((group) => (group.id === id ? { ...group, name: trimmed } : group)) };
}

export function removeTerminalVisibilityGroup(state: TerminalVisibilityState, id: string): TerminalVisibilityState {
  if (id === DEFAULT_TERMINAL_VISIBILITY_GROUP_ID || !state.groups.some((group) => group.id === id)) return state;
  return {
    groups: state.groups.filter((group) => group.id !== id),
    activeByScope: Object.fromEntries(Object.entries(state.activeByScope).filter(([, active]) => active !== id)),
  };
}

export function setTerminalVisibleInGroup(
  state: TerminalVisibilityState,
  groupId: string,
  key: string,
  visible: boolean,
): TerminalVisibilityState {
  return {
    ...state,
    groups: state.groups.map((group) => {
      if (group.id !== groupId) return group;
      const hidden = group.hiddenKeys.includes(key);
      if (hidden === !visible) return group;
      return {
        ...group,
        hiddenKeys: visible ? group.hiddenKeys.filter((item) => item !== key) : [...group.hiddenKeys, key],
      };
    }),
  };
}

export function setAllTerminalsVisibleInGroup(
  state: TerminalVisibilityState,
  groupId: string,
  keys: readonly string[],
  visible: boolean,
): TerminalVisibilityState {
  return keys.reduce((next, key) => setTerminalVisibleInGroup(next, groupId, key, visible), state);
}

/** Turn a workspace's Show minimized choice on or off (HS2-W1XEH7). */
export function setShowMinimizedInGroup(
  state: TerminalVisibilityState,
  groupId: string,
  show: boolean,
): TerminalVisibilityState {
  return {
    ...state,
    groups: state.groups.map((group) => {
      if (group.id !== groupId || Boolean(group.showMinimized) === show) return group;
      if (show) return { ...group, showMinimized: true };
      const rest = { ...group };
      delete rest.showMinimized;
      return rest;
    }),
  };
}

/**
 * The projects a workspace lists and shows (HS2-W1XEH7): minimized projects are left out unless the
 * workspace shows them, so their items are neither listed in the dialog nor shown in the grid.
 */
export function includedTerminalProjectGroups<G extends { projectId: string }>(
  groups: readonly G[],
  group: Pick<TerminalVisibilityGroup, 'showMinimized'>,
  minimizedProjectIds: readonly string[],
): G[] {
  if (group.showMinimized || minimizedProjectIds.length === 0) return [...groups];
  const minimized = new Set(minimizedProjectIds);
  return groups.filter((candidate) => !minimized.has(candidate.projectId));
}

/**
 * A project heading's toggle (HS2-HC67SP): show every listed item when any is hidden, otherwise
 * hide them all. Returns the visibility the action applies.
 */
export function projectVisibilityToggleTarget(keys: readonly string[], hiddenKeys: readonly string[]): boolean {
  const hidden = new Set(hiddenKeys);
  return keys.some((key) => hidden.has(key));
}

const TYPE_NOUNS: Readonly<Record<TerminalVisibilityType, string>> = {
  shell: 'Terminals',
  ai: 'AI Shells',
  chat: 'AI Chats',
};

/** The title-style noun for the listed item types: one type's name, or Items for several (HS2-HC67SP). */
export function terminalVisibilityItemsNoun(kinds: readonly TerminalVisibilityType[]): string {
  const distinct = [...new Set(kinds)];
  const [only] = distinct;
  return distinct.length === 1 && only !== undefined ? TYPE_NOUNS[only] : 'Items';
}

export function hideNewTerminalInNamedGroups(state: TerminalVisibilityState, key: string): TerminalVisibilityState {
  return {
    ...state,
    groups: state.groups.map((group) =>
      group.id === DEFAULT_TERMINAL_VISIBILITY_GROUP_ID || group.hiddenKeys.includes(key)
        ? group
        : { ...group, hiddenKeys: [...group.hiddenKeys, key] },
    ),
  };
}

export function terminalVisibilityTypes(value: readonly string[]): TerminalVisibilityType[] {
  return TERMINAL_VISIBILITY_TYPES.filter((kind) => value.includes(kind));
}

export function visibleTerminalTypes(group: TerminalVisibilityGroup): TerminalVisibilityType[] {
  return TERMINAL_VISIBILITY_TYPES.filter((kind) => !group.hiddenTypes?.includes(kind));
}

/**
 * The item types a workspace's dialog offers (HS2-4TKASN). AI Chats follows the `ai-chat` feature
 * area's convention (HS2-3GJZGG): off, it offers no entry point, but chats that are already open
 * stay, so the segment remains while the listed scope still has a chat to control.
 */
export function availableTerminalVisibilityTypes(chatFeatureOn: boolean, hasChats: boolean): TerminalVisibilityType[] {
  return TERMINAL_VISIBILITY_TYPES.filter((kind) => kind !== 'chat' || chatFeatureOn || hasChats);
}

/**
 * The types a workspace applies: its shown types among the available ones. An unavailable type is
 * never applied; when the stored choice held only unavailable types, the first available one stands
 * in, so a hidden segment never leaves the workspace showing nothing (HS2-4TKASN).
 */
export function effectiveTerminalVisibleTypes(
  group: TerminalVisibilityGroup,
  available: readonly TerminalVisibilityType[] = TERMINAL_VISIBILITY_TYPES,
): TerminalVisibilityType[] {
  const shown = visibleTerminalTypes(group),
    effective = shown.filter((kind) => available.includes(kind));
  const [fallback] = available;
  return effective.length === 0 && shown.length > 0 && fallback !== undefined ? [fallback] : effective;
}

/**
 * Press or release one available type from what the workspace currently applies (HS2-4TKASN). The
 * available types are stored as applied; an unavailable type keeps its stored choice unless the
 * person releases the last applied type, which stores an explicit "nothing shown".
 */
export function toggleEffectiveTerminalTypeInGroup(
  state: TerminalVisibilityState,
  groupId: string,
  type: TerminalVisibilityType,
  available: readonly TerminalVisibilityType[],
): TerminalVisibilityState {
  const group = state.groups.find((candidate) => candidate.id === groupId);
  if (!group || !available.includes(type)) return state;
  const effective = effectiveTerminalVisibleTypes(group, available),
    next = effective.includes(type) ? effective.filter((kind) => kind !== type) : [...effective, type],
    hiddenTypes = TERMINAL_VISIBILITY_TYPES.filter((kind) =>
      available.includes(kind) || next.length === 0
        ? !next.includes(kind)
        : (group.hiddenTypes?.includes(kind) ?? false),
    );
  return {
    ...state,
    groups: state.groups.map((candidate) => (candidate.id === groupId ? { ...candidate, hiddenTypes } : candidate)),
  };
}

export function setTerminalTypeVisibleInGroup(
  state: TerminalVisibilityState,
  groupId: string,
  type: TerminalVisibilityType,
  visible: boolean,
): TerminalVisibilityState {
  return {
    ...state,
    groups: state.groups.map((group) => {
      if (group.id !== groupId) return group;
      const hiddenTypes = group.hiddenTypes ?? [];
      if (hiddenTypes.includes(type) === !visible) return group;
      return {
        ...group,
        hiddenTypes: visible ? hiddenTypes.filter((kind) => kind !== type) : [...hiddenTypes, type],
      };
    }),
  };
}

export function terminalVisibilityItems(
  groups: readonly TerminalDashboardGroup[],
  scope: string,
  types: readonly TerminalVisibilityType[] = TERMINAL_VISIBILITY_TYPES,
) {
  const projectId = scope.startsWith('project:') ? scope.slice('project:'.length) : undefined;
  return groups
    .filter((group) => !projectId || group.projectId === projectId)
    .map((group) => ({
      projectId: group.projectId,
      projectName: group.projectName,
      items: [
        ...group.sessions.map((session) => ({
          key: `${session.projectId}:${session.id}`,
          label: session.title ?? session.id,
          kind: session.kind === 'ai' ? ('ai' as const) : ('shell' as const),
        })),
        ...(group.chats ?? []).map((chat) => ({
          key: `${chat.projectId}:${chat.id}`,
          label: chat.name,
          kind: 'chat' as const,
        })),
      ].filter((item) => types.includes(item.kind)),
    }))
    .filter((group) => group.items.length > 0);
}

/** The types a scope's dialog offers: AI Chats when the feature is on or the scope lists a chat (HS2-4TKASN). */
export function scopeTerminalVisibilityTypes(
  groups: readonly TerminalDashboardGroup[],
  scope: string,
  chatFeatureOn: boolean,
): TerminalVisibilityType[] {
  const hasChats = terminalVisibilityItems(groups, scope, ['chat']).length > 0;
  return availableTerminalVisibilityTypes(chatFeatureOn, hasChats);
}
