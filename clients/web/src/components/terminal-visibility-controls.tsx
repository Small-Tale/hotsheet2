import '@kerfjs/ui/floating-toolbar.css';
import './terminal-dashboard.css';

import { Badge } from '@kerfjs/ui/badge';
import { px } from '@kerfjs/ui/css-values';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Select } from '@kerfjs/ui/select';
import { Toolbar } from '@kerfjs/ui/toolbar';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { Eye } from 'lucide';

import { TERMINALS_ACTIONS } from '../interaction-attrs/terminals';
import { type TerminalVisibilityGroup } from '../terminal-visibility';

export function TerminalVisibilityControls({
  hiddenCount = 0,
  groups = [],
  activeId = 'default',
  scope = 'dashboard',
}: {
  hiddenCount?: number;
  groups?: readonly TerminalVisibilityGroup[];
  activeId?: string;
  scope?: string;
}) {
  const choices = groups.map((group) => ({ value: group.id, label: group.name }));
  return (
    <div class="terminal-dashboard-controls__visibility-group" data-visibility-scope={scope}>
      <Toolbar
        trailing={
          <>
            <ToolbarControlGroup single>
              <button
                type="button"
                {...TERMINALS_ACTIONS.openTerminalVisibility.attrs}
                aria-label="Manage workspace visibility"
                title="Manage Workspace Visibility"
              >
                <LucideIcon icon={Eye} name="eye" />
                {hiddenCount > 0 && (
                  <Badge placement="corner" tone="warning" appearance="solid" size="compact" ariaHidden>
                    {hiddenCount}
                  </Badge>
                )}
              </button>
            </ToolbarControlGroup>
            <ToolbarControlGroup single>
              <Select
                className="terminal-dashboard-controls__visibility-select"
                name="terminal-visibility-group"
                ariaLabel="Terminal Visibility Group"
                // The control group paints the pill chrome and focus ring around the trigger.
                presentation="toolbar-borderless"
                size="compact"
                focusRingOwner="group"
                value={activeId}
                minTriggerWidth={px(88)}
                maxTriggerWidth={px(160)}
                choices={choices}
                renderSelected={(choice) => <span>{choice.label}</span>}
              />
            </ToolbarControlGroup>
          </>
        }
      />
    </div>
  );
}
