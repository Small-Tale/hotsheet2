import '@kerfjs/ui/badge.css';
import '@kerfjs/ui/empty-state.css';
import '@kerfjs/ui/layout.css';
import '@kerfjs/ui/list-action-row.css';
import '@kerfjs/ui/nav-stack.css';
import '@kerfjs/ui/split-view.css';
import '@kerfjs/ui/state-banner.css';
import '@kerfjs/ui/surface-scaffold.css';

import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuItem } from '@kerfjs/ui/popup-menu';
import { Clipboard, Copy, ExternalLink, FolderOpen, GitCompare } from 'lucide';

import type { RepositoryStatus } from '../api';
import { contextMenuAnchor } from '../context-menu-position';
import { hostOnlyDisabledReason } from '../host-only-actions';
import type { RepositoryFileMenu } from './repository-status-popover';

const fileMenuItem = (
  action: string,
  path: string,
  label: string,
  icon: Parameters<typeof LucideIcon>[0]['icon'],
  iconName: string,
  disabled = false,
  disabledReason?: string,
): PopupMenuItem => ({
  label,
  disabled: disabled || Boolean(disabledReason),
  ...(disabledReason ? { disabledReason } : {}),
  icon: <LucideIcon size="s" icon={icon} name={iconName} />,
  attributes: { 'data-repository-file-action': action, 'data-repository-file-path': path },
});

export function RepositoryFileContextMenu({
  menu,
  platform,
  hostActionsAvailable,
}: {
  menu: RepositoryFileMenu;
  platform?: RepositoryStatus['platform'];
  hostActionsAvailable: boolean;
}) {
  const multiple = (menu.paths?.length ?? 1) > 1;
  const reveal =
    platform === 'macos' ? 'Show in Finder' : platform === 'windows' ? 'Show in File Explorer' : 'Show in file manager';
  return (
    <PopupMenu
      context
      anchor={contextMenuAnchor(menu.x, menu.y)}
      label="File Actions"
      rootAttributes={{ 'data-context-menu': 'repository-file' }}
      items={[
        fileMenuItem('show-diff', menu.path, 'Show Diff', GitCompare, 'git-compare', !menu.diff),
        fileMenuItem(
          'open',
          menu.path,
          'Open',
          ExternalLink,
          'external-link',
          multiple,
          hostOnlyDisabledReason('open-file', hostActionsAvailable),
        ),
        fileMenuItem(
          'reveal',
          menu.path,
          reveal,
          FolderOpen,
          'folder-open',
          multiple,
          hostOnlyDisabledReason('reveal-file', hostActionsAvailable),
        ),
        { kind: 'divider' },
        fileMenuItem('copy-path', menu.path, 'Copy Relative Path', Clipboard, 'clipboard'),
        ...(menu.absolutePath
          ? [fileMenuItem('copy-absolute-path', menu.absolutePath, 'Copy Absolute Path', Copy, 'copy')]
          : []),
      ]}
    />
  );
}
