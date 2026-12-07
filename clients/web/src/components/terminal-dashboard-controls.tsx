import '@kerfjs/ui/floating-toolbar.css';
import './terminal-dashboard.css';

import { Row } from '@kerfjs/ui/row';

import { type TerminalVisibilityGroup } from '../terminal-visibility';
import { TerminalVisibilityControls } from './terminal-visibility-controls';

export function TerminalDashboardControls({
  hiddenCount = 0,
  visibilityGroups = [],
  activeVisibilityGroupId = 'default',
  visibilityScope = 'dashboard',
}: {
  hiddenCount?: number;
  visibilityGroups?: readonly TerminalVisibilityGroup[];
  activeVisibilityGroupId?: string;
  visibilityScope?: string;
}) {
  return (
    // Kerf Row hosts the visibility controls beside workspace header actions (HS2-1Q6GER).
    <Row vAlign="middle" gap="xs" rootAttributes={{ 'data-terminal-dashboard-controls': 'true' }}>
      <TerminalVisibilityControls
        hiddenCount={hiddenCount}
        groups={visibilityGroups}
        activeId={activeVisibilityGroupId}
        scope={visibilityScope}
      />
    </Row>
  );
}
