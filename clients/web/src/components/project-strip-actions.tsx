import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuItem } from '@kerfjs/ui/popup-menu';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { ChartNoAxesCombined, Grid3X3, LayoutDashboard, Server } from 'lucide';

import { featureOn } from '../feature-areas';
import { NAVIGATION_AND_TABS_ACTIONS } from '../interaction-attrs/navigation-and-tabs';

/** The shell mode the project strip's dashboard switcher reflects. */
export type ProjectStripMode = 'project' | 'terminals' | 'stats' | 'systems';

/**
 * The project strip's global dashboard switcher: a borderless compact `ToolbarControlGroup` of native
 * pressed buttons. It is zone content of `ProjectTabBar` (TabBar `leading`, or the phone strip's
 * Toolbar `leading`) and is declared `rendersAs @kerfjs/ui:toolbar-control-group` so Kerf's
 * composition rule checks each placement (HS2-PNCDAE).
 */
export function ProjectDashboardModes({
  mode,
  projectStats = false,
  folded = false,
}: {
  mode: ProjectStripMode;
  projectStats?: boolean;
  /** The desktop strip's tabs overflow: fold the buttons into one menu (HS2-B0RJBY). */
  folded?: boolean;
}) {
  // Each dashboard belongs to a feature area and leaves the strip while it is off (HS2-3GJZGG). Systems
  // is core: it holds the machine facts the core orchestration inspector used to show (HS2-DR0ZSQ).
  const grid = featureOn('workspace-grid'),
    stats = featureOn('cross-project-stats');
  // Folding a lone Systems button into a one-item menu frees no room, so it stays a button.
  if (folded && (grid || stats)) {
    const choice = (shellMode: ProjectStripMode, label: string, icon: PopupMenuItem['icon'], checked: boolean) => ({
      label,
      icon,
      checked,
      action: NAVIGATION_AND_TABS_ACTIONS.setShellMode.value,
      attributes: { 'data-shell-mode': shellMode },
    });
    return (
      <ToolbarControlGroup
        label="Global Dashboards"
        single
        nestedDropdown
        menuInset="default"
        appearance="borderless"
        size="compact"
        content="icon"
      >
        <PopupMenu
          label="Global Dashboards"
          icon={<LucideIcon size="s" icon={LayoutDashboard} name="layout-dashboard" />}
          caret={false}
          rootAttributes={{ 'data-dashboard-menu': mode }}
          items={[
            ...(grid
              ? [
                  choice(
                    'terminals',
                    'Workspace Grid',
                    <LucideIcon icon={Grid3X3} name="grid-3x3" />,
                    mode === 'terminals',
                  ),
                ]
              : []),
            choice('systems', 'Systems', <LucideIcon icon={Server} name="server" />, mode === 'systems'),
            ...(stats
              ? [
                  choice(
                    'stats',
                    'Cross-Project Stats',
                    <LucideIcon icon={ChartNoAxesCombined} name="chart-no-axes-combined" />,
                    mode === 'stats' && !projectStats,
                  ),
                ]
              : []),
          ]}
        />
      </ToolbarControlGroup>
    );
  }
  return (
    <ToolbarControlGroup
      label="Global Dashboards"
      appearance="borderless"
      size="compact"
      content="icon"
      selectedChrome="raised"
      selectedTone="brand"
    >
      {grid && (
        <button
          type="button"
          {...NAVIGATION_AND_TABS_ACTIONS.setShellMode.attrs}
          data-shell-mode="terminals"
          aria-label="Workspace Grid"
          aria-pressed={String(mode === 'terminals')}
          data-feature="workspace-grid"
        >
          <LucideIcon size="s" icon={Grid3X3} name="grid-3x3" />
        </button>
      )}
      {/* Systems sits after Workspace Grid and before Cross-Project Stats, with the maintainer's
          Lucide `server` (HS2-DR0ZSQ). */}
      <button
        type="button"
        {...NAVIGATION_AND_TABS_ACTIONS.setShellMode.attrs}
        data-shell-mode="systems"
        aria-label="Systems"
        aria-pressed={String(mode === 'systems')}
      >
        <LucideIcon size="s" icon={Server} name="server" />
      </button>
      {stats && (
        <button
          type="button"
          {...NAVIGATION_AND_TABS_ACTIONS.setShellMode.attrs}
          data-shell-mode="stats"
          aria-label="Cross-Project Stats"
          aria-pressed={String(mode === 'stats' && !projectStats)}
          data-feature="cross-project-stats"
        >
          <LucideIcon size="s" icon={ChartNoAxesCombined} name="chart-no-axes-combined" />
        </button>
      )}
    </ToolbarControlGroup>
  );
}
