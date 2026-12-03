import { ApiHttpError, type ChangeEvent, type ProviderQueueObservation } from './api';

type ProviderQueueSelection = {
  projectId: string;
  connectionId: string;
  apiPath: string;
  locator: string;
};

export type ProviderQueueState =
  | { kind: 'idle' }
  | { kind: 'loading' }
  | { kind: 'unavailable' | 'disabled' | 'unsupported' }
  | { kind: 'ready'; snapshot: ProviderQueueObservation; stale: boolean };

export function createProviderQueueObservation(options: {
  read(selection: ProviderQueueSelection, signal: AbortSignal): Promise<ProviderQueueObservation>;
  publish(state: ProviderQueueState): void;
}) {
  const offline = new Set<string>();
  let observed:
    | {
        selection: ProviderQueueSelection;
        lifetime: AbortController;
        reading: boolean;
        pending: boolean;
        cursor?: number;
        snapshot?: ProviderQueueObservation;
      }
    | undefined;

  function refresh(current = observed) {
    if (!current) return;
    if (current.reading) {
      current.pending = true;
      return;
    }
    current.reading = true;
    void options
      .read(current.selection, current.lifetime.signal)
      .then(
        (snapshot) => {
          if (observed !== current) return;
          current.snapshot = snapshot;
          options.publish({ kind: 'ready', snapshot, stale: offline.has(current.selection.projectId) });
        },
        (error: unknown) => {
          if (observed !== current) return;
          current.snapshot = undefined;
          const code = error instanceof ApiHttpError ? error.code : undefined;
          if (code === 'provider_queue_disabled') options.publish({ kind: 'disabled' });
          else if (code === 'provider_queue_unsupported') options.publish({ kind: 'unsupported' });
          else options.publish({ kind: 'unavailable' });
        },
      )
      .finally(() => {
        current.reading = false;
        if (observed === current && current.pending) {
          current.pending = false;
          refresh(current);
        }
      });
  }

  return {
    refresh: () => {
      refresh();
    },
    select(selection?: ProviderQueueSelection) {
      if (
        selection &&
        observed?.selection.projectId === selection.projectId &&
        observed.selection.connectionId === selection.connectionId &&
        observed.selection.apiPath === selection.apiPath &&
        observed.selection.locator === selection.locator
      )
        return;
      if (!selection && !observed) return;
      observed?.lifetime.abort();
      observed = selection ? { selection, lifetime: new AbortController(), reading: false, pending: false } : undefined;
      options.publish({ kind: observed ? 'loading' : 'idle' });
      refresh();
    },
    disconnected(projectId: string) {
      offline.add(projectId);
      if (observed?.selection.projectId === projectId && observed.snapshot)
        options.publish({ kind: 'ready', snapshot: observed.snapshot, stale: true });
    },
    forget(projectId: string) {
      offline.delete(projectId);
    },
    resync(projectId: string) {
      offline.delete(projectId);
      if (observed?.selection.projectId !== projectId) return;
      observed.cursor = undefined;
      refresh(observed);
    },
    events(projectId: string, events: readonly ChangeEvent[]) {
      const recovered = offline.delete(projectId);
      if (observed?.selection.projectId !== projectId) return;
      let dirty = recovered;
      for (const event of events) {
        if (event.store !== observed.selection.connectionId || (event.kind !== 'changed' && event.kind !== 'deleted'))
          continue;
        if (event.cursor !== undefined) {
          if (observed.cursor !== undefined && event.cursor <= observed.cursor) continue;
          observed.cursor = event.cursor;
        }
        dirty = true;
      }
      if (dirty) refresh(observed);
    },
  };
}
