import { uiColor } from '@kerfjs/ui/css-values';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { Archive, Pencil } from 'lucide';

import { contextMenuAnchor } from '../context-menu-position';
import { ORCHESTRATION_SETTINGS_ACTIONS as ACTIONS } from '../interaction-attrs/orchestration-settings';
import { SETTINGS_SELECTION_MENU_SURFACE } from '../settings-selection-state';

/**
 * The settings page id Settings › Orchestration's Templates selection is kept under (HS2-0HST1D): the
 * page's category, whose workspace toolbar "…" acts on the selected templates.
 */
export const ORCHESTRATION_TEMPLATES_SETTINGS_PAGE = 'orchestration';

/** One selected template as the menu needs it. */
export interface OrchestrationTemplateMenuItem {
  readonly templateId: string;
  readonly name: string;
  readonly retired: boolean;
  /** A retire is on its way. */
  readonly busy: boolean;
}

/**
 * The Templates selection menu (HS2-0HST1D), opened by right-click, the keyboard menu key, or the
 * workspace toolbar's "…". One template gets Edit Template… (Show Template for a retired one) and
 * Retire Template…, the row menu's entries before rows became selectable. Both act on one template,
 * so several selected templates see them disabled.
 */
export function OrchestrationTemplateSettingsMenu({
  x,
  y,
  selected,
}: {
  x: number;
  y: number;
  /** The selected templates, in display order. */
  selected: readonly OrchestrationTemplateMenuItem[];
}) {
  const [only] = selected,
    single = selected.length === 1 && only !== undefined,
    attributes = single ? { 'data-template-id': only.templateId } : {};
  return (
    <PopupMenu
      context
      anchor={contextMenuAnchor(x, y)}
      label={single ? `Actions for ${only.name}` : `Actions for ${String(selected.length)} Selected Templates`}
      // The shell reveals and dismisses this menu as its settings selection surface.
      rootAttributes={{ 'data-context-menu': SETTINGS_SELECTION_MENU_SURFACE, 'data-orchestration-template-menu': '' }}
      items={[
        {
          label: single && only.retired ? 'Show Template' : 'Edit Template…',
          action: ACTIONS.editTemplate.value,
          icon: <LucideIcon icon={Pencil} name="pencil" />,
          disabled: !single,
          attributes,
        },
        { kind: 'divider' },
        {
          label: 'Retire Template…',
          action: ACTIONS.retireTemplate.value,
          tone: 'danger',
          icon: <LucideIcon icon={Archive} name="archive" color={uiColor('danger-on-quiet')} />,
          disabled: !single || only.retired || only.busy,
          disabledReason: single && only.retired ? 'This template is already retired.' : undefined,
          attributes,
        },
      ]}
    />
  );
}
