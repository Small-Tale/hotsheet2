import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuItem } from '@kerfjs/ui/popup-menu';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { Folder, ListChevronsUpDown, Plus } from 'lucide';

import { PROJECT_LIFECYCLE_ACTIONS } from '../interaction-attrs/project-lifecycle';
import { TERMINALS_ACTIONS } from '../interaction-attrs/terminals';
import { projectLocationIcon, projectStatusIndicators, type ProjectStatusProps } from './project-tab';

/**
 * A minimized project in the Restore Project menu: the same status fields its tab draws (location,
 * counts, attention, disconnected, notifications, operation) plus a disambiguating description
 * (HS2-R64JXA).
 */
export interface MinimizedProjectChoice extends ProjectStatusProps {
  id: string;
  name: string;
  description?: string;
}

/**
 * One Restore Project row. It reuses the project tab's own presentation: the tab's name, its location
 * icon (the cloud for a remote project; a folder keeps a local row's icon column), and its trailing
 * status indicators as the item's details, so a row and a tab cannot drift apart (HS2-R64JXA).
 */
export function minimizedProjectMenuItem(item: MinimizedProjectChoice): PopupMenuItem {
  return {
    label: item.name,
    description: item.description,
    icon: projectLocationIcon(item.location) ?? <LucideIcon icon={Folder} name="folder" />,
    details: projectStatusIndicators(item),
    action: TERMINALS_ACTIONS.restoreMinimizedProject.value,
    attributes: { 'data-project-id': item.id, 'data-location': item.location },
  };
}

/**
 * The strip's Add-project action: one native button in a single borderless compact
 * `ToolbarControlGroup` (declared `rendersAs @kerfjs/ui:toolbar-control-group`, HS2-PNCDAE), with
 * the Restore Project menu beside it while any project is minimized.
 */
export function AddProjectAction({
  minimizedProjects = [],
}: { minimizedProjects?: readonly MinimizedProjectChoice[] } = {}) {
  return (
    // The Restore Project menu keeps Kerf's default PopupMenu inset (the shared popup-choice inset,
    // row padding, and current-row fill) like the app's other menus; `menuInset="none"` ran its rows
    // and highlight edge to edge (HS2-7DWS3S).
    <ToolbarControlGroup
      single={minimizedProjects.length === 0}
      nestedDropdown={minimizedProjects.length > 0}
      menuInset="default"
      appearance="borderless"
      size="compact"
      content="icon"
    >
      {minimizedProjects.length > 0 && (
        <PopupMenu
          label="Minimized Projects"
          icon={<LucideIcon size="s" icon={ListChevronsUpDown} name="list-chevrons-up-down" />}
          caret={false}
          rootAttributes={{ 'data-minimized-projects': 'true' }}
          items={[{ kind: 'heading', label: 'Restore Project' }, ...minimizedProjects.map(minimizedProjectMenuItem)]}
        />
      )}
      <button type="button" {...PROJECT_LIFECYCLE_ACTIONS.chooseProject.attrs} aria-label="Add Project">
        <LucideIcon size="s" icon={Plus} name="plus" />
      </button>
    </ToolbarControlGroup>
  );
}
