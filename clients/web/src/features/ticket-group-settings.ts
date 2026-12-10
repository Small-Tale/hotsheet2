import type { Api } from '../api';
import { ticketGroupMergeSources } from '../components/ticket-group-merge-dialog';
import type { ConfirmationOptions } from '../confirmation';
import type { Project } from '../interactions/types';
import type { CheckoutGroupSummary } from '../server-response-parsers';
import {
  ticketGroupMergeDialog,
  ticketGroupOperation,
  ticketGroupSettingsByProject,
  type TicketGroupSettingsState,
} from '../ticket-group-state';

/** Live application bindings the Ticket groups settings page reads (HS2-GXKX1Q). */
export interface TicketGroupSettingsDependencies {
  project: () => Project | undefined;
  api: () => Api;
  confirm: (options: ConfirmationOptions) => Promise<boolean>;
  /** Re-read the project's tickets after members changed group. */
  refreshProject: () => Promise<unknown>;
  /** Re-read the ticket views' group summaries after a registry change. */
  refreshTicketGroups: () => Promise<void>;
  /** Open the shared New Group dialog with no tickets, or Rename Group for one group. */
  openNewGroup: () => void;
  openRenameGroup: (group: string, name: string) => void;
  /** Show the project's tickets in a group (View tickets). */
  viewGroupTickets: (group: CheckoutGroupSummary) => void;
  /** The page's selected group ids in one project (HS2-BR75V8). */
  selectedIds: (projectId: string) => readonly string[];
  /** Keep only the listed groups selected after a read changed the list. */
  pruneSelection: (projectId: string, listed: readonly string[]) => void;
  showToast: (message: string) => void;
}

export type TicketGroupSettingsController = ReturnType<typeof createTicketGroupSettingsController>;

const failureMessage = (reason: unknown) => (reason instanceof Error ? reason.message : String(reason));
const tickets = (count: number) => `${count} ticket${count === 1 ? '' : 's'}`;
const quoted = (names: readonly string[]) => names.map((name) => `“${name}”`).join(', ');

/**
 * Project Settings › Ticket groups (HS2-GXKX1Q): the project's whole group list, and Rename, Merge
 * into…, and Delete group… over it, plus Merge Groups… and Delete Groups… over a multi-selection
 * (HS2-4RBNTY). Merge and delete rewrite every member on the server, in one write per source and
 * group; while one runs, a non-blocking banner says so and its groups' rows are busy. Each read keeps
 * only the newest answer for a project, so a slow earlier read cannot replace it.
 */
export function createTicketGroupSettingsController(dependencies: TicketGroupSettingsDependencies) {
  const { project, api, confirm, refreshProject, refreshTicketGroups, showToast } = dependencies;
  const latestRead = new Map<string, number>();
  let session = 0;

  function store(projectId: string, next: TicketGroupSettingsState): void {
    ticketGroupSettingsByProject.value = { ...ticketGroupSettingsByProject.value, [projectId]: next };
  }
  function listed(projectId: string): readonly CheckoutGroupSummary[] {
    return ticketGroupSettingsByProject.value[projectId]?.groups ?? [];
  }
  const find = (projectId: string, id: string) => listed(projectId).find((group) => group.id === id);
  /** The selected groups the page still lists, in display order. */
  const selectedGroups = (projectId: string) => {
    const ids = new Set(dependencies.selectedIds(projectId));
    return listed(projectId).filter((group) => ids.has(group.id));
  };

  /** Read every group of the shown project; a failed read keeps the last list with its message. */
  function refresh(current = project()): Promise<void> {
    if (!current) return Promise.resolve();
    const read = (latestRead.get(current.id) ?? 0) + 1;
    latestRead.set(current.id, read);
    return api()
      .allCheckoutGroups(current.id)
      .then((result) => {
        if (latestRead.get(current.id) !== read) return;
        store(current.id, { groups: result.groups });
        dependencies.pruneSelection(
          current.id,
          result.groups.map((group) => group.id),
        );
      })
      .catch((reason: unknown) => {
        if (latestRead.get(current.id) !== read) return;
        store(current.id, { ...ticketGroupSettingsByProject.value[current.id], error: failureMessage(reason) });
      });
  }

  /** Run one member-rewriting operation with the banner up, then re-read everything it changed. */
  async function run(current: Project, groupIds: readonly string[], title: string, operation: () => Promise<string>) {
    if (ticketGroupOperation.value) return false;
    ticketGroupOperation.value = { projectId: current.id, projectName: current.name, groupIds, title };
    try {
      showToast(await operation());
      return true;
    } catch (reason) {
      showToast(`${title} failed: ${failureMessage(reason)}`);
      return false;
    } finally {
      ticketGroupOperation.value = undefined;
      await Promise.all([refresh(current), refreshTicketGroups(), refreshProject()]);
    }
  }

  function viewTickets(id: string): void {
    const current = project(),
      group = current && find(current.id, id);
    if (group) dependencies.viewGroupTickets(group);
  }

  function rename(id: string): void {
    const current = project(),
      group = current && find(current.id, id);
    if (group) dependencies.openRenameGroup(group.id, group.name);
  }

  const summary = ({ id, name, count }: CheckoutGroupSummary) => ({ id, name, count });
  const destination = ({ id, name, duplicate }: CheckoutGroupSummary) => ({ id, name, duplicate });

  /** Merge into…: move one group's members into any other group. */
  function openMerge(id: string): void {
    const current = project(),
      group = current && find(current.id, id);
    if (!current || !group || ticketGroupOperation.value) return;
    const destinations = listed(current.id)
      .filter((other) => other.id !== group.id && !other.legacy)
      .map(destination);
    if (destinations.length === 0) return;
    ticketGroupMergeDialog.value = {
      projectId: current.id,
      groups: [summary(group)],
      destinations,
      into: destinations[0].id,
      session: ++session,
    };
  }
  /** Merge Groups… (HS2-4RBNTY): merge every selected group into the one chosen among them. */
  function openMergeSelected(): void {
    const current = project();
    if (!current || ticketGroupOperation.value) return;
    const groups = selectedGroups(current.id),
      destinations = groups.filter((group) => !group.legacy).map(destination);
    if (groups.length < 2 || destinations.length === 0) return;
    ticketGroupMergeDialog.value = {
      projectId: current.id,
      groups: groups.map(summary),
      destinations,
      into: destinations[0].id,
      session: ++session,
    };
  }
  function chooseMergeDestination(into: string): void {
    const dialog = ticketGroupMergeDialog.value;
    if (dialog && !dialog.busy && dialog.destinations.some((group) => group.id === into))
      ticketGroupMergeDialog.value = { ...dialog, into, error: undefined };
  }
  function cancelMerge(): void {
    if (!ticketGroupMergeDialog.value?.busy) ticketGroupMergeDialog.value = undefined;
  }
  async function submitMerge(): Promise<void> {
    const dialog = ticketGroupMergeDialog.value,
      current = project();
    if (!dialog || dialog.busy || current?.id !== dialog.projectId) return;
    const into = dialog.destinations.find((group) => group.id === dialog.into),
      sources = ticketGroupMergeSources(dialog);
    if (!into || sources.length === 0) return;
    // The dialog closes at once; the banner carries the running merge, so the page stays usable.
    ticketGroupMergeDialog.value = undefined;
    const title =
      sources.length === 1
        ? `Merging ${sources[0].name} into ${into.name}`
        : `Merging ${sources.length} groups into ${into.name}`;
    await run(
      current,
      dialog.groups.map((group) => group.id),
      title,
      async () => {
        let moved = 0,
          merged = 0;
        try {
          // One group at a time, so a failure leaves the rest untouched and says how far it got.
          for (const source of sources) {
            moved += (await api().mergeCheckoutGroups(current.id, source.id, into.id, true)).updated;
            merged++;
          }
        } catch (reason) {
          throw new Error(
            merged > 0
              ? `${failureMessage(reason)} (${merged} of ${sources.length} groups were merged first)`
              : failureMessage(reason),
            { cause: reason },
          );
        }
        const removed = quoted(sources.map((source) => source.name));
        return moved > 0
          ? `Moved ${tickets(moved)} into “${into.name}” and removed ${removed}.`
          : `Removed ${removed}; ${sources.length === 1 ? 'it had' : 'they had'} no tickets to move into “${into.name}”.`;
      },
    );
  }

  async function remove(id: string): Promise<void> {
    const current = project(),
      group = current && find(current.id, id);
    if (!current || !group || ticketGroupOperation.value) return;
    const confirmed = await confirm({
      title: `Delete “${group.name}”?`,
      message:
        group.count > 0
          ? `${tickets(group.count)} will stay in their sources without a group.`
          : 'No tickets are in this group.',
      confirmLabel: 'Delete group',
      tone: 'danger',
    });
    if (!confirmed) return;
    await run(current, [group.id], `Deleting ${group.name}`, async () => {
      const result = await api().deleteCheckoutGroup(current.id, group.id);
      return result.updated > 0
        ? `Deleted “${result.name}”; ${tickets(result.updated)} no longer have a group.`
        : `Deleted “${result.name}”.`;
    });
  }

  /** Delete Groups… (HS2-4RBNTY): one confirmation, then every selected group, one at a time. */
  async function removeSelected(): Promise<void> {
    const current = project();
    if (!current || ticketGroupOperation.value) return;
    const groups = selectedGroups(current.id);
    if (groups.length < 2) {
      if (groups.length === 1) await remove(groups[0].id);
      return;
    }
    const members = groups.reduce((sum, group) => sum + group.count, 0);
    const confirmed = await confirm({
      title: `Delete ${groups.length} groups?`,
      message:
        members > 0
          ? `${quoted(groups.map((group) => group.name))} will be deleted. ${tickets(members)} will stay in their sources without a group.`
          : `${quoted(groups.map((group) => group.name))} will be deleted. No tickets are in these groups.`,
      confirmLabel: 'Delete groups',
      tone: 'danger',
    });
    if (!confirmed) return;
    await run(
      current,
      groups.map((group) => group.id),
      `Deleting ${groups.length} groups`,
      async () => {
        let updated = 0,
          deleted = 0;
        try {
          for (const group of groups) {
            updated += (await api().deleteCheckoutGroup(current.id, group.id)).updated;
            deleted++;
          }
        } catch (reason) {
          throw new Error(
            deleted > 0
              ? `${failureMessage(reason)} (${deleted} of ${groups.length} groups were deleted first)`
              : failureMessage(reason),
            { cause: reason },
          );
        }
        return updated > 0
          ? `Deleted ${groups.length} groups; ${tickets(updated)} no longer have a group.`
          : `Deleted ${groups.length} groups.`;
      },
    );
  }

  return {
    refresh,
    newGroup: () => {
      dependencies.openNewGroup();
    },
    viewTickets,
    rename,
    openMerge,
    openMergeSelected,
    chooseMergeDestination,
    cancelMerge,
    submitMerge,
    remove,
    removeSelected,
    /** The listed group ids in display order, for the page's selection (HS2-BR75V8). */
    listedIds: (projectId: string) => listed(projectId).map((group) => group.id),
  };
}
