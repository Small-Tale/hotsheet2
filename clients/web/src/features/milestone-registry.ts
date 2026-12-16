import { signal } from 'kerfjs';

import type { Api, MilestoneListing } from '../api';
import type { Project } from '../interactions/types';
import { errorText } from '../json-value';

type RegistryState = {
  listing?: MilestoneListing;
  error?: string;
};

export function createMilestoneRegistry(client: (project: Project) => Pick<Api, 'checkoutMilestones'>) {
  const states = signal<Partial<Record<string, RegistryState>>>({});
  const loading = new Map<string, Promise<void>>();
  const invalidated = new Set<string>();
  const listing = (projectId: string) => states.value[projectId]?.listing;
  const error = (projectId: string) => states.value[projectId]?.error;
  // Ticket change events reread the registry while a milestone surface is open. An answer equal to the
  // stored state (the same listing, or the same failure) keeps it, so open popups and the composer do
  // not re-render (HS2-N21NBG).
  const save = (projectId: string, state: RegistryState) => {
    if (JSON.stringify(states.peek()[projectId]) === JSON.stringify(state)) return;
    states.value = { ...states.peek(), [projectId]: state };
  };

  function refresh(project: Project): Promise<void> {
    const active = loading.get(project.id);
    // A burst during a read requests one more read after the in-flight answer.
    if (active) {
      invalidated.add(project.id);
      return active;
    }
    const pending = Promise.resolve().then(async () => {
      try {
        do {
          invalidated.delete(project.id);
          try {
            const result = await client(project).checkoutMilestones(project.id);
            if (!invalidated.has(project.id)) save(project.id, { listing: result });
          } catch (reason) {
            if (!invalidated.has(project.id))
              save(project.id, {
                ...states.peek()[project.id],
                error: errorText(reason),
              });
          }
        } while (invalidated.has(project.id));
      } finally {
        loading.delete(project.id);
      }
    });
    loading.set(project.id, pending);
    return pending;
  }

  return { listing, error, refresh };
}
