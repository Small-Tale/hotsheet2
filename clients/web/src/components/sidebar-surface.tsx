import '@kerfjs/ui/layout.css';

import { NotificationNavigation } from './notification-navigation';
import { ProjectSidebar } from './project-sidebar';
import { SettingsNavigation } from './settings-navigation';
import type { SidebarSurfaceProps } from './workspace-composition-surfaces';

export function SidebarSurface(props: SidebarSurfaceProps) {
  if (props.kind === 'settings')
    return (
      <SettingsNavigation
        selected={props.selected}
        orchestration={props.orchestration}
        pairingRequests={props.pairingRequests}
        collapseControl
      />
    );
  if (props.kind === 'notifications')
    return (
      <NotificationNavigation selected={props.selected} counts={props.counts} paused={props.paused} collapseControl />
    );
  return <ProjectSidebar {...props.sidebar} />;
}
