import type { WorkspaceViewMode } from './components/workspace-controls';

/**
 * Views a person reaches from the sidebar rather than the view switcher. Re-selecting the current
 * project's tab from one of them returns to the project's home ticket view, like a home affordance:
 * Settings and Notifications (HS2-42T028) and Milestones (HS2-QZZ4JB). Switcher views (List, Columns,
 * Workers, Orchestration) stay where they are.
 */
const RESELECT_RETURNS_HOME: ReadonlySet<WorkspaceViewMode> = new Set(['settings', 'notifications', 'milestones']);

export function reselectReturnsHome(mode: WorkspaceViewMode): boolean {
  return RESELECT_RETURNS_HOME.has(mode);
}
