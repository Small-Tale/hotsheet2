import { AppTabContextMenu } from './app-tab-context-menu';

type AppTabContextMenuProps = Parameters<typeof AppTabContextMenu>[0];

export function AppTabMenuSurface({ menu }: { menu?: AppTabContextMenuProps }) {
  return menu ? <AppTabContextMenu {...menu} /> : <></>;
}
