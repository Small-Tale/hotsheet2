import { signal } from 'kerfjs';

import type {
  AttachmentRepairPlan,
  AttachmentRepairRequest,
  AttachmentRepairResponse,
  TicketStoreSyncReport,
} from '../api';
import { hostActionsAvailableHere } from '../host-only-actions';
import type { Project } from '../interactions/types';
import { isRemoteProjectId } from '../remote-projects/identity';

interface RepairSource {
  id: string;
  label: string;
  recover: boolean;
}

export interface AttachmentRepairDialogState {
  target: Project;
  sources: RepairSource[];
  source: RepairSource;
  backup: string;
  plan?: AttachmentRepairPlan;
  busy?: 'preview' | 'apply' | 'recover';
  success?: 'applied' | 'recovered';
  error?: string;
}

export function attachmentRepairSources(report: TicketStoreSyncReport | undefined): RepairSource[] {
  return (report?.stores ?? [])
    .filter(
      ({ health }) =>
        health.attachment_repair_pending || (health.state === 'rejected' && Boolean(health.oversized?.length)),
    )
    .map(({ connection_id, label, health }) => ({
      id: connection_id,
      label,
      recover: Boolean(health.attachment_repair_pending),
    }));
}

export function attachmentRepairAvailable(target: Project): boolean {
  return hostActionsAvailableHere() && !target.remoteHost && !isRemoteProjectId(target.id);
}

export function createAttachmentRepairController(dependencies: {
  active: () => Project | undefined;
  request: (target: Project, request: AttachmentRepairRequest) => Promise<AttachmentRepairResponse>;
  refresh: (target: Project) => void;
}) {
  const state = signal<AttachmentRepairDialogState | undefined>(undefined);

  function open(target: Project, report: TicketStoreSyncReport | undefined): void {
    const sources = attachmentRepairSources(report);
    const source = sources.at(0);
    if (!source || state.peek()?.busy === 'apply' || state.peek()?.busy === 'recover') return;
    state.value = { target, sources, source, backup: '' };
  }

  function close(): void {
    const current = state.peek();
    if (current?.busy === 'apply' || current?.busy === 'recover') return;
    state.value = undefined;
  }

  function select(sourceId: string, backup: string): void {
    const current = state.peek();
    const source = current?.sources.find((entry) => entry.id === sourceId);
    if (!current || !source || current.busy || current.source === source) return;
    state.value = { target: current.target, sources: current.sources, source, backup };
  }

  async function submit(backup: string, lfsReady: boolean): Promise<void> {
    const current = state.peek();
    if (!current || current.busy || current.success || !isActive(current.target)) return;
    const source = current.source.id;
    let request: AttachmentRepairRequest;
    if (current.source.recover) request = { action: 'recover', source };
    else if (!current.plan) {
      if (!backup.trim()) return;
      request = { action: 'preview', backup: backup.trim(), source };
    } else {
      if (!lfsReady) return;
      request = {
        action: 'apply',
        backup: current.backup,
        source,
        confirmation: current.plan.confirmation,
        collaborators_can_use_lfs: true,
      };
    }
    const pending = {
      ...current,
      backup: 'backup' in request ? request.backup : current.backup,
      error: undefined,
      busy: request.action,
    };
    state.value = pending;
    try {
      const answer = await dependencies.request(current.target, request);
      if (state.peek() !== pending) return;
      if (!isActive(current.target)) {
        state.value = undefined;
        return;
      }
      if (answer.status === 'preview' && request.action === 'preview')
        state.value = { ...pending, busy: undefined, plan: answer.plan };
      else if (
        (answer.status === 'applied' && request.action === 'apply') ||
        (answer.status === 'recovered' && request.action === 'recover')
      ) {
        state.value = { ...pending, busy: undefined, success: answer.status };
      } else throw new Error('Hot Sheet returned an unexpected repair response.');
    } catch (error) {
      if (state.peek() !== pending) return;
      state.value = isActive(current.target)
        ? {
            ...pending,
            busy: undefined,
            plan: undefined,
            error: error instanceof Error ? error.message : 'Attachment repair could not finish.',
          }
        : undefined;
    } finally {
      if (request.action !== 'preview') dependencies.refresh(current.target);
    }
  }

  function isActive(target: Project): boolean {
    const active = dependencies.active();
    return active?.id === target.id && active.apiPath === target.apiPath;
  }

  function closeForProjectChange(): void {
    const current = state.peek();
    if (current && !isActive(current.target)) close();
  }

  function presentation(): AttachmentRepairDialogState | undefined {
    const current = state.value;
    return current && isActive(current.target) ? current : undefined;
  }

  function reset(): void {
    state.value = undefined;
  }

  return { state, open, close, select, submit, closeForProjectChange, presentation, reset };
}
