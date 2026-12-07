import { collapsiblePanelToggleIcon } from '@kerfjs/ui/collapsible-panel';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import type { WorkbenchPanelToggle } from '@kerfjs/ui/workbench';

/**
 * The standard collapse control a standalone surface renders while open, mirroring the toggle the
 * Workbench renders for the docked panel (glyph per `side`, `aria-expanded`, "Hide …" label).
 */
export function PanelCollapseControl({ toggle, side }: { toggle: WorkbenchPanelToggle; side: 'left' | 'right' }) {
  return (
    <ToolbarControlGroup appearance="borderless" single label={toggle.name}>
      <button
        type="button"
        data-action={toggle.action}
        aria-expanded="true"
        aria-label={toggle.hideLabel ?? `Hide ${toggle.name}`}
        title={toggle.hideLabel ?? `Hide ${toggle.name}`}
      >
        <LucideIcon {...collapsiblePanelToggleIcon(side, false)} />
      </button>
    </ToolbarControlGroup>
  );
}
