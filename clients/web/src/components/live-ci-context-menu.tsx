import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuItem } from '@kerfjs/ui/popup-menu';
import { Eraser } from 'lucide';

import { ciClearAttributes, ciClearItemLabel, type CiClearTarget } from '../ci-presentation';
import { contextMenuAnchor } from '../context-menu-position';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';

/** An open Live CI context menu: where, and the shown runs Clear CI Status forgets (HS2-7PSBHQ, HS2-D3JJ49). */
export interface LiveCiMenuState {
  targets: readonly CiClearTarget[];
  x: number;
  y: number;
}

/**
 * The Clear CI Status items for the shown runs (HS2-7PSBHQ, HS2-D3JJ49): one per run, named when there are several.
 * The context menu and the Live line's "…" menu (HS2-CZ0NY7) list the same items.
 */
export function liveCiClearItems(targets: readonly CiClearTarget[]): PopupMenuItem[] {
  const several = targets.length > 1;
  return targets.map((target) => ({
    label: ciClearItemLabel(target, several),
    action: COMMANDS_AND_AI_ACTIONS.clearLiveCi.value,
    icon: <LucideIcon icon={Eraser} name="eraser" />,
    attributes: ciClearAttributes(target),
  }));
}

/**
 * The project sidebar Live section's context menu (HS2-7PSBHQ, docs/34-glance-surfaces.md): **Clear CI Status**
 * forgets a shown CI run. A right-click on one run's chip or row offers that run; elsewhere on the section it
 * offers each shown run, named (HS2-D3JJ49). Same pointer-anchored Kerf `PopupMenu` as the other sidebar context
 * menus.
 */
export function LiveCiContextMenu({ targets, x, y }: LiveCiMenuState) {
  return (
    <PopupMenu
      context
      anchor={contextMenuAnchor(x, y)}
      label="Live Actions"
      rootAttributes={{ 'data-context-menu': 'live-ci' }}
      items={liveCiClearItems(targets)}
    />
  );
}
