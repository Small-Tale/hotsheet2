import { Badge } from '@kerfjs/ui/badge';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Text } from '@kerfjs/ui/text';
import { Folder, FolderX } from 'lucide';

import type { ContextMenuPosition } from '../context-menu-position';
import type { RegisteredProjectsState } from '../features/registered-projects';
import { SETTINGS_SELECTION_ACTIONS } from '../interaction-attrs/settings-selection';
import { type RegisteredProject, registeredProjectName } from '../registered-projects-model';
import { RegisteredProjectsSettingsMenu } from './registered-projects-settings-menu';
import { SettingsItemList } from './settings-item-list';

/** The settings page id App Settings › Projects' selection is kept under (HS2-622N6C). */
export const REGISTERED_PROJECTS_SETTINGS_PAGE = 'projects';

export interface RegisteredProjectsSettingsProps {
  state?: RegisteredProjectsState;
  /** The host's answer, already sorted; absent while loading. */
  list?: readonly RegisteredProject[];
  /** The last failure or refusal, shown until the next change or successful load. */
  message?: string;
  /** Projects with a removal in flight. */
  busy?: readonly string[];
  /** The selected projects' ids (HS2-622N6C). */
  selectedIds?: readonly string[];
  /** The open selection menu's anchor; absent while it is closed. */
  menu?: ContextMenuPosition;
}

/**
 * App Settings → Projects (HS2-R806FZ): every project registered with Hot Sheet on this computer, in the
 * shared settings list (HS2-JK2XD0). Rows select like any desktop list: click, Cmd/Ctrl-click,
 * Shift-click (HS2-622N6C). The selection's one action, Remove from Hot Sheet, opens from right-click,
 * the keyboard menu key, and the workspace toolbar's "…"; it unregisters the projects and never deletes
 * their files. A folder that is gone, or on a volume that is not mounted, shows a Folder Missing badge.
 * The delegated handlers live in `registered-projects-settings-interactions.ts`.
 */
export function RegisteredProjectsSettings({
  state = 'idle',
  list,
  message = '',
  busy = [],
  selectedIds = [],
  menu,
}: RegisteredProjectsSettingsProps) {
  const loading = !list && state === 'loading',
    projects = list ?? [],
    selected = new Set(selectedIds),
    selectedProjects = projects.filter((project) => selected.has(project.id));
  return (
    <div data-component="registered-projects-settings">
      <List gap="l">
        <List gap="xs">
          <Text variant="h2">Projects</Text>
          <Text tone="quiet">
            Projects registered with Hot Sheet on this computer. Removing one never deletes its files or ticket store.
          </Text>
          {message ? (
            <Text tone="danger" size="compact" role="alert">
              {message}
            </Text>
          ) : null}
        </List>
        {loading ? (
          <SettingsItemList>
            <ListItem label="Loading" placeholder />
          </SettingsItemList>
        ) : !list ? null : projects.length === 0 ? (
          <EmptyState
            icon={<LucideIcon icon={Folder} name="folder" />}
            title="No projects are registered."
            detail="Opening a project folder in Hot Sheet registers it here."
          />
        ) : (
          <SettingsItemList rootAttributes={{ 'data-registered-project-list': '' }}>
            {projects.map((project) => (
              <ListItem
                action={SETTINGS_SELECTION_ACTIONS.selectSettingsItem.value}
                itemId={project.id}
                label={registeredProjectName(project)}
                description={project.root}
                pressed={selected.has(project.id)}
                busy={busy.includes(project.id)}
                status={
                  project.available ? undefined : (
                    <Badge tone="warning" appearance="quiet" size="compact">
                      Folder Missing
                    </Badge>
                  )
                }
                icon={
                  project.available ? (
                    <LucideIcon icon={Folder} name="folder" />
                  ) : (
                    <LucideIcon icon={FolderX} name="folder-x" />
                  )
                }
                iconTile="neutral"
                rootAttributes={{
                  'data-registered-project': project.id,
                  'data-project-available': String(project.available),
                  'data-settings-selectable': 'true',
                  'data-settings-page': REGISTERED_PROJECTS_SETTINGS_PAGE,
                  'data-settings-item-id': project.id,
                }}
              />
            ))}
          </SettingsItemList>
        )}
      </List>
      {menu && selectedProjects.length > 0 ? (
        <RegisteredProjectsSettingsMenu x={menu.x} y={menu.y} selected={selectedProjects} />
      ) : (
        <></>
      )}
    </div>
  );
}
