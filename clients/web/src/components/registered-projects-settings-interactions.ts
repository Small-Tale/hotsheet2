import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { RegisteredProjects } from '../features/registered-projects';
import { NOTIFICATIONS_AND_LINKS_ACTIONS as ACTIONS } from '../interaction-attrs/notifications-and-links';

/** The project ids a Remove from Hot Sheet entry acts on, from its `data-project-ids` JSON list. */
export function registeredProjectIdsOf(target: Element): readonly string[] {
  const raw = target.closest<HTMLElement>('[data-project-ids]')?.dataset.projectIds;
  if (!raw) return [];
  try {
    const ids: unknown = JSON.parse(raw);
    return Array.isArray(ids) ? ids.filter((id): id is string => typeof id === 'string' && id.length > 0) : [];
  } catch {
    return [];
  }
}

/**
 * Delegated handlers for App Settings → Projects (HS2-R806FZ). Row selection and opening the selection
 * menu (right-click, Shift+F10 or the context-menu key, and the workspace toolbar's "…") are the shared
 * `wireSettingsSelection` (HS2-622N6C). Remove from Hot Sheet unregisters the selected projects through
 * the controller, which then reloads the list. The application and the catalog demo install the same
 * handlers over the same controller.
 */
export function wireRegisteredProjectsSettings(root: HTMLElement, projects: RegisteredProjects): () => void {
  const lifetime = createScope();
  lifetime.add(
    delegate(root, 'click', ACTIONS.removeRegisteredProject.selector, (_event, target) => {
      const ids = registeredProjectIdsOf(target);
      if (ids.length > 0) void projects.removeMany(ids);
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
