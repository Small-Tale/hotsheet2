import type { CommandDefinition } from './api';

/** Whether a dropped row lands before or after the row it was dropped onto. */
export type CommandDropPosition = 'before' | 'after';

/** A drag drop target: onto another row (relative position) or into a group's open area. */
export type CommandDropTarget =
  { kind: 'row'; id: string; position: CommandDropPosition } | { kind: 'group'; group: string };

/** The normalized group key of a command; blank means ungrouped. */
export function commandGroupKey(command: Pick<CommandDefinition, 'group'>): string {
  return command.group?.trim() || '';
}

function withGroup(command: CommandDefinition, group: string): CommandDefinition {
  return { ...command, group: group || undefined };
}

/**
 * Move `sourceId` to a drop target, updating both its order in the flat definition list and its
 * group. Dropping onto a row places the source before/after it and adopts that row's group; dropping
 * into a group's area appends it after that group's last command (or last overall when empty).
 */
export function reorderCommands(
  commands: readonly CommandDefinition[],
  sourceId: string,
  target: CommandDropTarget,
): CommandDefinition[] {
  const source = commands.find((command) => command.id === sourceId);
  if (!source) return [...commands];
  const targetGroup =
    target.kind === 'row'
      ? commandGroupKey(commands.find((command) => command.id === target.id) ?? source)
      : target.group;
  const moved = withGroup(source, targetGroup);
  const remaining = commands.filter((command) => command.id !== sourceId);
  if (target.kind === 'row') {
    if (target.id === sourceId) return [...commands];
    const index = remaining.findIndex((command) => command.id === target.id);
    if (index < 0) return [...commands];
    remaining.splice(index + (target.position === 'after' ? 1 : 0), 0, moved);
    return remaining;
  }
  let lastIndex = -1;
  remaining.forEach((command, index) => {
    if (commandGroupKey(command) === targetGroup) lastIndex = index;
  });
  if (lastIndex >= 0) remaining.splice(lastIndex + 1, 0, moved);
  else remaining.push(moved);
  return remaining;
}

/**
 * Move several commands (`sourceIds`) to a drop target as one block, preserving their existing
 * relative order and adopting the target's group. Dropping onto a row that is itself part of the
 * moved selection is a no-op. Single-id moves defer to {@link reorderCommands}.
 */
export function reorderCommandsMultiple(
  commands: readonly CommandDefinition[],
  sourceIds: readonly string[],
  target: CommandDropTarget,
): CommandDefinition[] {
  const ids = new Set(sourceIds);
  const moved = commands.filter((command) => ids.has(command.id));
  const [first] = moved;
  if (!first) return [...commands];
  if (moved.length === 1) return reorderCommands(commands, first.id, target);
  const targetGroup =
    target.kind === 'row'
      ? commandGroupKey(commands.find((command) => command.id === target.id) ?? first)
      : target.group;
  const regrouped = moved.map((command) => withGroup(command, targetGroup));
  const remaining = commands.filter((command) => !ids.has(command.id));
  if (target.kind === 'row') {
    if (ids.has(target.id)) return [...commands];
    const index = remaining.findIndex((command) => command.id === target.id);
    if (index < 0) return [...commands];
    remaining.splice(index + (target.position === 'after' ? 1 : 0), 0, ...regrouped);
    return remaining;
  }
  let lastIndex = -1;
  remaining.forEach((command, index) => {
    if (commandGroupKey(command) === targetGroup) lastIndex = index;
  });
  if (lastIndex >= 0) remaining.splice(lastIndex + 1, 0, ...regrouped);
  else remaining.push(...regrouped);
  return remaining;
}

/** One rendered section of the editor list: the ungrouped section (blank group) or a named group. */
export interface CommandGroupSection<T = CommandDefinition> {
  group: string;
  commands: T[];
}

/**
 * Group commands for display: the ungrouped section first (only when non-empty), then named groups in
 * first-seen order, then any still-empty `extraGroups` (added via "Add group") appended at the end.
 */
export function commandGroupSections<T extends Pick<CommandDefinition, 'group'>>(
  commands: readonly T[],
  extraGroups: readonly string[] = [],
): CommandGroupSection<T>[] {
  const order: string[] = [];
  const buckets = new Map<string, T[]>();
  const ensure = (group: string): T[] => {
    let bucket = buckets.get(group);
    if (!bucket) {
      bucket = [];
      buckets.set(group, bucket);
      if (group !== '') order.push(group);
    }
    return bucket;
  };
  for (const command of commands) ensure(commandGroupKey(command)).push(command);
  for (const group of extraGroups) {
    const key = group.trim();
    if (key) ensure(key);
  }
  const sections: CommandGroupSection<T>[] = [];
  const ungrouped = buckets.get('');
  if (ungrouped?.length) sections.push({ group: '', commands: ungrouped });
  for (const group of order) sections.push({ group, commands: buckets.get(group) ?? [] });
  return sections;
}

/** Trim, drop blank names, and de-duplicate group names, keeping the first occurrence's order. */
export function normalizeCommandGroups(groups: readonly string[]): string[] {
  const seen = new Set<string>();
  const result: string[] = [];
  for (const group of groups) {
    const key = group.trim();
    if (key && !seen.has(key)) {
      seen.add(key);
      result.push(key);
    }
  }
  return result;
}

/**
 * The project's kept command groups after an edit turns `before` into `after` (HS2-EZ5KMC). A kept
 * group stays until the user deletes it, whether or not commands currently sit in it, so an "Add
 * group" group survives gaining and then losing its last command. Any named group that the edit
 * emptied (its last command deleted or dragged elsewhere) joins the kept list, so emptying a group
 * behaves the same whether it was added explicitly or only existed through its commands.
 */
export function keptCommandGroups(
  before: readonly CommandDefinition[],
  after: readonly CommandDefinition[],
  kept: readonly string[],
): string[] {
  const remaining = new Set(after.map(commandGroupKey));
  const emptied = before.map(commandGroupKey).filter((group) => group && !remaining.has(group));
  return normalizeCommandGroups([...kept, ...emptied]);
}
