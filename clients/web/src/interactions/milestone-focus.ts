import { delegate } from 'kerfjs';

import { MILESTONE_FOCUS_ACTIONS } from '../interaction-attrs/milestone-focus';
import { type MilestoneFocus, parseMilestoneFocus } from '../milestone-focus';

interface Bindings {
  /** The project whose board rendered the strip; a stale strip from another project is ignored. */
  projectId: () => string | undefined;
  choose: (focus: MilestoneFocus) => void;
}

/** The focus strip's native radios report each choice through `change` (HS2-HC6CVE). */
export function wireMilestoneFocus(root: HTMLElement, bindings: Bindings): () => void {
  return delegate(root, 'change', MILESTONE_FOCUS_ACTIONS.choose.selector, (_event, target) => {
    if (!(target instanceof HTMLInputElement) || !target.checked) return;
    const owner = target.closest<HTMLElement>('[data-milestone-focus-project]')?.dataset.milestoneFocusProject;
    const focus = parseMilestoneFocus(target.value);
    if (focus && owner !== undefined && owner === bindings.projectId()) bindings.choose(focus);
  });
}
