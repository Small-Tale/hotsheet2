/**
 * HS2-H9ZRQM: Settings › Orchestration is one selectable settings page (`orchestration`) with two
 * sections. Projects selects one tree row, which also fills the inspector; Templates selects any number
 * of rows. The two exclude each other, so the workspace toolbar's "…" acts on whichever holds a
 * selection and names it.
 */

/** The section of Settings › Orchestration whose selection the toolbar's "…" acts on. */
export type OrchestrationSelectionSection = 'projects' | 'templates';

export interface OrchestrationToolbarSelection {
  /** Undefined while neither section has a selection. */
  readonly section?: OrchestrationSelectionSection;
  /** The selected project target, or the selected template ids. */
  readonly ids: readonly string[];
  /** How the toolbar's "…" names the selection ("More Actions for Selected …"). */
  readonly noun: string;
}

/** The noun while neither section holds a selection, which leaves the toolbar's "…" disabled. */
export const ORCHESTRATION_SELECTION_NOUN = 'Projects and Templates';

/**
 * The selection the toolbar's "…" acts on. A chosen project wins: choosing one clears the Templates
 * selection, so both are set only for the moment between the two writes.
 */
export function orchestrationToolbarSelection(
  projectTarget: string | undefined,
  templateIds: readonly string[],
): OrchestrationToolbarSelection {
  if (projectTarget) return { section: 'projects', ids: [projectTarget], noun: 'Project' };
  if (templateIds.length > 0) return { section: 'templates', ids: templateIds, noun: 'Templates' };
  return { ids: [], noun: ORCHESTRATION_SELECTION_NOUN };
}

/** Why the toolbar's Add Project… pill is disabled, or undefined when it may open the add menu. */
export function orchestrationProjectAddDisabledReason(state: {
  readonly loading?: boolean;
  readonly unavailableReason?: string;
}): string | undefined {
  if (state.unavailableReason) return state.unavailableReason;
  return state.loading ? 'Projects are loading.' : undefined;
}
