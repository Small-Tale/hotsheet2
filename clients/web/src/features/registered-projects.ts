import { computed, signal } from 'kerfjs';

import { errorText } from '../json-value';
import { bridgeErrorMessage } from '../local-bridge-client';
import {
  parseRegisteredProjects,
  REGISTERED_PROJECTS_PATH,
  type RegisteredProject,
  registeredProjectName,
  sortRegisteredProjects,
} from '../registered-projects-model';

/** Where App Settings → Projects stands: not shown, loading, or showing the list. */
export type RegisteredProjectsState = 'idle' | 'loading' | 'ready';

/**
 * App Settings → Projects (HS2-R806FZ): the projects registered with Hot Sheet on this computer.
 * The list loads when the category opens and again after each removal; nothing polls. Removing a
 * project unregisters it through the server's removal workflow (HS2-X4RZ73) and never deletes
 * files. The app toast announces the removal outcome, and a refusal also stays inline (HS2-SWDSPZ).
 */
export function createRegisteredProjects(
  dependencies: { request?: typeof fetch; notify?: (message: string) => void } = {},
) {
  const request = dependencies.request ?? ((input, init) => fetch(input, init));
  const list = signal<readonly RegisteredProject[] | undefined>(undefined),
    state = signal<RegisteredProjectsState>('idle'),
    readError = signal(''),
    removalError = signal(''),
    message = computed(() => [removalError.value, readError.value].filter(Boolean).join(' · ')),
    busy = signal<readonly string[]>([]);
  let generation = 0;

  async function load() {
    const current = ++generation;
    try {
      const response = await request(REGISTERED_PROJECTS_PATH, { credentials: 'same-origin' });
      const body: unknown = await response.json().catch(() => undefined);
      if (!response.ok) throw new Error(bridgeErrorMessage(body) ?? 'The Hot Sheet host refused the request.');
      const next = sortRegisteredProjects(parseRegisteredProjects(body));
      if (current !== generation) return;
      list.value = next;
      state.value = 'ready';
      readError.value = '';
    } catch (reason) {
      if (current !== generation) return;
      state.value = list.value ? 'ready' : 'idle';
      readError.value = `Could not load the project list. ${errorText(reason)}`.trim();
    }
  }

  /** Load the list when the category shows. */
  function start() {
    if (!list.value) state.value = 'loading';
    void load();
  }

  /** Forget an in-flight load when the category hides; the last list stays for the next opening. */
  function stop() {
    generation += 1;
    state.value = list.value ? 'ready' : 'idle';
  }

  /** Ask the host to unregister one project; throws the host's reason when it refuses. */
  async function unregister(id: string) {
    const response = await request(`${REGISTERED_PROJECTS_PATH}/${encodeURIComponent(id)}`, {
      method: 'DELETE',
      credentials: 'same-origin',
    });
    if (!response.ok) {
      const answer: unknown = await response.json().catch(() => undefined);
      throw new Error(bridgeErrorMessage(answer) ?? 'The Hot Sheet host refused to remove the project.');
    }
  }

  /** Unregister one project, then reload the list. Returns whether the host removed it. */
  async function remove(id: string) {
    if (busy.value.includes(id)) return false;
    const project = list.value?.find((item) => item.id === id);
    busy.value = [...busy.value, id];
    removalError.value = '';
    try {
      await unregister(id);
      dependencies.notify?.(`${project ? registeredProjectName(project) : 'Project'} removed from Hot Sheet.`);
      await load();
      return true;
    } catch (reason) {
      removalError.value = errorText(reason);
      dependencies.notify?.(`Could not remove the project. ${removalError.value}`.trim());
      return false;
    } finally {
      busy.value = busy.value.filter((item) => item !== id);
    }
  }

  /**
   * Unregister the selected projects (HS2-622N6C): one at a time, so a refusal stops none of the
   * others, then one toast and one reload for all of them. One id is the single-project `remove`.
   * Returns how many the host removed.
   */
  async function removeMany(ids: readonly string[]) {
    const pending = [...new Set(ids)].filter((id) => !busy.value.includes(id));
    const [only] = pending;
    if (only === undefined) return 0;
    if (pending.length === 1) return (await remove(only)) ? 1 : 0;
    busy.value = [...busy.value, ...pending];
    removalError.value = '';
    let removed = 0;
    const refusals: string[] = [];
    try {
      for (const id of pending) {
        try {
          await unregister(id);
          removed += 1;
        } catch (reason) {
          const project = list.value?.find((item) => item.id === id);
          refusals.push(`${project ? registeredProjectName(project) : id}: ${errorText(reason)}`);
        }
      }
      removalError.value = refusals.join(' · ');
      dependencies.notify?.(
        refusals.length === 0
          ? `${removed} projects removed from Hot Sheet.`
          : `Removed ${removed} of ${pending.length} projects. ${removalError.value}`,
      );
      if (removed > 0) await load();
      return removed;
    } finally {
      busy.value = busy.value.filter((item) => !pending.includes(item));
    }
  }

  /** Restore the initial state (tests and the catalog demo). */
  function reset() {
    generation += 1;
    list.value = undefined;
    state.value = 'idle';
    readError.value = '';
    removalError.value = '';
    busy.value = [];
  }

  return { list, state, message, busy, start, stop, remove, removeMany, reset };
}

export type RegisteredProjects = ReturnType<typeof createRegisteredProjects>;
