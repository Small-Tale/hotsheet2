import { delegate } from 'kerfjs';

import { MILESTONE_FOCUS_ACTIONS } from '../interaction-attrs/milestone-focus';
import { type MilestoneFocus, type MilestoneFocusView, parseMilestoneFocus } from '../milestone-focus';

interface Bindings {
  /** The project whose board rendered the strip; a stale strip from another project is ignored. */
  projectId: () => string | undefined;
  /** The view now shown; a stale strip from another view is ignored too (HS2-FTX6RC). */
  view: () => string | undefined;
  choose: (focus: MilestoneFocus, view: MilestoneFocusView) => void;
}

/** The focus strip's native radios report each choice through `change` (HS2-HC6CVE). */
export function wireMilestoneFocus(root: HTMLElement, bindings: Bindings): () => void {
  return delegate(root, 'change', MILESTONE_FOCUS_ACTIONS.choose.selector, (_event, target) => {
    if (!(target instanceof HTMLInputElement) || !target.checked) return;
    const owner = target.closest<HTMLElement>('[data-milestone-focus-project]'),
      project = owner?.dataset.milestoneFocusProject,
      view = owner?.dataset.milestoneFocusView;
    const focus = parseMilestoneFocus(target.value);
    if (focus && project !== undefined && project === bindings.projectId() && view && view === bindings.view())
      bindings.choose(focus, view as MilestoneFocusView);
  });
}
