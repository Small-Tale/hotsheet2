import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { ClipboardPaste, Copy, TextSelect } from 'lucide';

import { contextMenuAnchor } from '../context-menu-position';
import { TERMINALS_ACTIONS } from '../interaction-attrs/terminals';

/** Where a touch long-press opened the terminal edit menu, in viewport coordinates (HS2-KKP8YJ). */
export interface TerminalEditMenuState {
  x: number;
  y: number;
  /** A long-press selection exists, so the menu leads with Copy (HS2-EYR96N). */
  selection?: boolean;
}

/**
 * A context-mode Kerf PopupMenu at the long-press or right-click point (HS2-KKP8YJ, HS2-RJRRSF).
 * When the terminal has selected text, Copy writes that selection to the viewing device. The
 * interaction layer remembers the selection and the terminal that opened the menu.
 */
export function TerminalEditMenu({ state }: { state?: TerminalEditMenuState }) {
  if (!state) return null;
  return (
    <PopupMenu
      context
      anchor={contextMenuAnchor(state.x, state.y)}
      label="Terminal Edit Actions"
      rootAttributes={{ 'data-context-menu': 'terminal-edit' }}
      items={[
        ...(state.selection
          ? [
              {
                label: 'Copy',
                action: TERMINALS_ACTIONS.copyTerminalSelection.value,
                icon: <LucideIcon icon={Copy} name="copy" />,
              },
            ]
          : []),
        {
          label: 'Copy Text…',
          action: TERMINALS_ACTIONS.copyTerminalText.value,
          // Selecting text in a sheet, so the plain `copy` icon stays with Copy (HS2-EYR96N).
          icon: <LucideIcon icon={TextSelect} name="text-select" />,
        },
        {
          label: 'Paste',
          action: TERMINALS_ACTIONS.pasteTerminalText.value,
          icon: <LucideIcon icon={ClipboardPaste} name="clipboard-paste" />,
        },
      ]}
    />
  );
}
