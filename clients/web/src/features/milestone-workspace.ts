import { signal } from 'kerfjs';

import type { Api, MilestoneCloseReason, MilestoneDraft, MilestoneListing, MilestoneSummary } from '../api';
import type { Project } from '../interactions/types';

export type MilestoneDialogKind = 'new' | 'edit' | 'due' | 'close' | 'move' | 'delete';

export type MilestoneDialogState = {
  projectId: string;
  session: number;
  kind: MilestoneDialogKind;
  milestone?: MilestoneSummary;
  busy?: boolean;
  error?: string;
  dueReset?: number;
};

type MilestoneMutationClient = Pick<
  Api,
  | 'createMilestone'
  | 'editMilestone'
  | 'closeMilestone'
  | 'reopenMilestone'
  | 'moveOpenMilestoneTickets'
  | 'deleteMilestone'
>;

type Dependencies = {
  project: () => Project | undefined;
  client: (project: Project) => MilestoneMutationClient;
  listing: (projectId: string) => MilestoneListing | undefined;
  refresh: (project: Project) => Promise<void>;
};

function value(form: FormData, key: string): string {
  const field = form.get(key);
  return typeof field === 'string' ? field.trim() : '';
}

function draft(form: FormData): MilestoneDraft {
  return {
    title: value(form, 'title'),
    description: value(form, 'description') || null,
    due_on: value(form, 'due_on') || null,
    integration_branch: value(form, 'integration_branch') || null,
  };
}

export function createMilestoneWorkspace({ project, client, listing, refresh }: Dependencies) {
  const contextMenu = signal<{ id: string; x: number; y: number } | undefined>(undefined);
  const selected = signal<{ projectId: string; id: string } | undefined>(undefined);
  const closedExpanded = signal(false);
  const dialog = signal<MilestoneDialogState | undefined>(undefined);
  const operationError = signal<string | undefined>(undefined);
  let session = 0;
  const find = (projectId: string, id: string) => listing(projectId)?.milestones.find((item) => item.id === id);
  const selectedMilestone = (projectId: string) => {
    const current = selected.value;
    return current?.projectId === projectId ? find(projectId, current.id) : undefined;
  };
  function select(id: string) {
    const current = project();
    if (current) selected.value = { projectId: current.id, id };
  }
  function open(kind: MilestoneDialogKind, id?: string) {
    const current = project();
    if (!current || dialog.peek()?.busy) return;
    operationError.value = undefined;
    if (kind === 'new') {
      dialog.value = { projectId: current.id, kind, session: ++session };
      return;
    }
    const milestone = id && find(current.id, id);
    if (milestone && (milestone.state === 'open' || milestone.state === 'closed'))
      dialog.value = { projectId: current.id, kind, session: ++session, milestone };
  }
  function cancel() {
    if (!dialog.peek()?.busy) dialog.value = undefined;
  }
  async function submit(form: FormData) {
    const current = project(),
      state = dialog.peek();
    if (!current || !state || state.busy || state.projectId !== current.id) return;
    dialog.value = { ...state, busy: true };
    const api = client(current);
    try {
      const id = state.milestone?.id ?? '';
      switch (state.kind) {
        case 'new': {
          const result = await api.createMilestone(current.id, draft(form));
          if (dialog.peek()?.session === state.session && project()?.id === current.id) select(result.milestone.id);
          break;
        }
        case 'edit':
          await api.editMilestone(current.id, id, draft(form));
          break;
        case 'due':
          await api.editMilestone(current.id, id, { due_on: value(form, 'due_on') || null });
          break;
        case 'close': {
          const reason: MilestoneCloseReason = value(form, 'reason') === 'not_planned' ? 'not_planned' : 'completed';
          const result = await api.closeMilestone(current.id, id, reason);
          if (result.open_members.length && dialog.peek()?.session === state.session && project()?.id === current.id) {
            dialog.value = {
              projectId: current.id,
              kind: 'move',
              session: ++session,
              milestone: result.milestone,
            };
          }
          break;
        }
        case 'move':
          await api.moveOpenMilestoneTickets(current.id, id, value(form, 'to'));
          break;
        case 'delete':
          await api.deleteMilestone(current.id, id);
          break;
      }
      if (dialog.peek()?.session === state.session) dialog.value = undefined;
    } catch (reason) {
      if (dialog.peek()?.session === state.session)
        dialog.value = { ...state, error: reason instanceof Error ? reason.message : String(reason) };
    } finally {
      await refresh(current);
    }
  }
  async function reopen(id: string) {
    const current = project();
    if (!current || find(current.id, id)?.state !== 'closed') return;
    operationError.value = undefined;
    try {
      await client(current).reopenMilestone(current.id, id);
      await refresh(current);
    } catch (reason) {
      if (project()?.id === current.id)
        operationError.value = reason instanceof Error ? reason.message : String(reason);
    }
  }
  function reset() {
    selected.value = undefined;
    closedExpanded.value = false;
    contextMenu.value = undefined;
    operationError.value = undefined;
    dialog.value = undefined;
  }
  function canEdit(id: string) {
    const current = project();
    const milestone = current && find(current.id, id);
    return milestone && (milestone.state === 'open' || milestone.state === 'closed');
  }
  return {
    selectedMilestone,
    select,
    closedExpanded,
    contextMenu,
    dialog,
    operationError,
    open,
    cancel,
    submit,
    reopen,
    reset,
    canEdit,
  };
}
