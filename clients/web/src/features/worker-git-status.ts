import { signal } from 'kerfjs';

import type { WorkerGitStatusDialogState } from '../components/worker-git-status-dialog';
import type { WorkerGitStatus } from '../worker-location';
import { workerLocationSource } from '../worker-location';
import type { WorkerView } from '../worker-view-model';

/** What the Worker Git Status flow reads from the application (HS2-F27PB6). */
export interface WorkerGitStatusDependencies {
  /** The open project's id, or undefined. */
  projectId: () => string | undefined;
  /** The open project's source-scoped worker views, keyed by source id. */
  workerViews: () => Readonly<Record<string, WorkerView>>;
  read: (projectId: string, sourceId: string, worker: string, signal: AbortSignal) => Promise<WorkerGitStatus>;
  errorText: (reason: unknown) => string;
}

/**
 * HS2-F27PB6: owns the Worker Git Status dialog. Opening reads the worker's validated checkout once;
 * a pushed change to that worker's source view reads it again (no polling); Refresh reads on demand.
 * A read that a newer read, a close or a project switch supersedes is dropped.
 */
export function createWorkerGitStatusController(dependencies: WorkerGitStatusDependencies) {
  const dialog = signal<WorkerGitStatusDialogState | undefined>(undefined);
  let inFlight: AbortController | undefined;
  // A read: the dialog may close or change while a request is pending.
  const live = (): WorkerGitStatusDialogState | undefined => dialog.value;

  function rowOf(sourceId: string, worker: string) {
    const view = dependencies.workerViews()[sourceId] as WorkerView | undefined;
    return view?.workers.find((row) => row.id === worker);
  }

  async function load() {
    const current = dialog.value;
    if (!current) return;
    inFlight?.abort();
    const controller = new AbortController();
    inFlight = controller;
    dialog.value = { ...current, loading: true, error: '' };
    try {
      const report = await dependencies.read(current.projectId, current.sourceId, current.worker, controller.signal);
      const latest = live();
      if (inFlight !== controller || latest?.worker !== current.worker) return;
      dialog.value = { ...latest, report, location: report.location, loading: false, error: '' };
    } catch (reason) {
      const latest = live();
      if (inFlight !== controller || latest?.worker !== current.worker) return;
      dialog.value = { ...latest, loading: false, error: dependencies.errorText(reason) };
    } finally {
      if (inFlight === controller) inFlight = undefined;
    }
  }

  function open(worker: string) {
    const projectId = dependencies.projectId();
    if (!projectId) return;
    const sourceId = workerLocationSource(dependencies.workerViews(), worker);
    if (!sourceId) return;
    const row = rowOf(sourceId, worker);
    dialog.value = {
      projectId,
      sourceId,
      worker,
      label: row?.label ?? worker,
      location: row?.location ?? null,
      loading: true,
      error: '',
    };
    void load();
  }

  function refresh() {
    void load();
  }

  function close() {
    inFlight?.abort();
    inFlight = undefined;
    dialog.value = undefined;
  }

  /** A pushed view of `sourceId` arrived: re-read the open dialog's worker, or close it on a project switch. */
  function viewChanged(sourceId: string) {
    const current = dialog.value;
    if (!current) return;
    if (current.projectId !== dependencies.projectId()) {
      close();
      return;
    }
    if (current.sourceId === sourceId) void load();
  }

  return { dialog, open, refresh, close, viewChanged };
}
