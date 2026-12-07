import '@kerfjs/ui/layout.css';

import { TerminalDrawer, type TerminalDrawerProps } from './terminal-drawer';

export interface ProjectTerminalDrawerSurfaceProps {
  drawer?: TerminalDrawerProps;
}

export function ProjectTerminalDrawerSurface({ drawer }: ProjectTerminalDrawerSurfaceProps) {
  return drawer ? <TerminalDrawer {...drawer} /> : <></>;
}
