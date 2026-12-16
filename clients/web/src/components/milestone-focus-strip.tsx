import { ChoiceChips } from '@kerfjs/ui/choice-chips';
import { Row } from '@kerfjs/ui/row';

import { MILESTONE_FOCUS_ACTIONS } from '../interaction-attrs/milestone-focus';
import type { MilestoneFocus, MilestoneFocusChoice, MilestoneFocusView } from '../milestone-focus';

export interface MilestoneFocusStripProps {
  /** The project whose pins the strip shows; its change handler ignores a strip from another project. */
  projectId: string;
  /** The ticket view the strip focuses; each view keeps its own choice (HS2-FTX6RC). */
  view: MilestoneFocusView;
  value: MilestoneFocus;
  choices: readonly MilestoneFocusChoice[];
}

/**
 * A ticket view's milestone focus strip (HS2-HC6CVE, HS2-FTX6RC): All, Pinned, and one choice per
 * shown milestone, above the Columns View board or the List View lanes.
 * It is one row that Kerf ChoiceChips scrolls sideways inside itself (`overflow="scroll"`, the house
 * grammar's filter strip); the Row centers it while it fits, and a strip wider than the board starts
 * at its leading edge.
 */
export function MilestoneFocusStrip({ projectId, view, value, choices }: MilestoneFocusStripProps) {
  return (
    <div
      class="milestone-focus-strip"
      data-key="milestone-focus-strip"
      data-component="milestone-focus-strip"
      data-milestone-focus-project={projectId}
      data-milestone-focus-view={view}
    >
      {/* The board's top edge already sits below the work area's inset, so the strip takes no top
          inset and keeps the 8px control inset below it, apart from the column headers (HS2-PNQX7K). */}
      <Row hAlign="center" controlInsets="rbl">
        {ChoiceChips<MilestoneFocus>({
          // One radio group per project, so two strips on one page never share a checked choice. The
          // view stays out of the name: switching views morphs the same inputs, and renaming a still
          // checked radio into the next view's group would uncheck that view's choice (HS2-FTX6RC).
          name: `milestone-focus:${projectId}`,
          label: 'Milestone focus',
          size: 'compact',
          overflow: 'scroll',
          action: MILESTONE_FOCUS_ACTIONS.choose.value,
          value,
          choices,
        })}
      </Row>
    </div>
  );
}
