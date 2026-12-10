import './permission-request-popup.css';

import { TOP_LAYER_OVERLAY_ATTRIBUTE } from '../top-layer-overlay';
import type { PermissionRequestCardProps } from './permission-request-card';
import { PermissionRequestCard } from './permission-request-card';

export interface PermissionRequestPopupProps extends Omit<PermissionRequestCardProps, 'presentation' | 'popupShadow'> {
  /**
   * Where the popup paints. `inline` (default) anchors it to its positioned host's top-right corner.
   * `flow` places it in its host's layout, so the host positions it, as the AI conversation's
   * foreground does (HS2-M2W2DP). `top` renders a manual-popover `<dialog>` that `wireTopLayerOverlays`
   * lifts into the browser top layer, so the shell's popup sits above the Workbench's main-pane clip,
   * the terminal drawer, and the rails instead of being covered by them (HS2-ZESCM2), and stays
   * interactive above an open modal dialog (HS2-MAE27T). `docked` is the content of a Kerf DialogSurface
   * `companion`, which places and frames it, so the popup adds neither placement nor a frame (HS2-AP142N).
   */
  layer?: 'inline' | 'flow' | 'top' | 'docked';
}

export function PermissionRequestPopup({ layer = 'inline', ...props }: PermissionRequestPopupProps) {
  const card = (
    <PermissionRequestCard
      {...props}
      presentation="popup"
      popupShadow={layer === 'top' ? 'container' : layer === 'docked' ? 'docked' : 'card'}
    />
  );
  // The shell's popup is a `<dialog>` so `wireTopLayerOverlays` can lift it with `showModal()` above an
  // open modal dialog, which would otherwise leave it painted on top but inert (HS2-MAE27T). `tabindex`
  // lets the watcher focus the popup itself on a lift, so Enter is never armed on a decision button.
  return layer === 'top' ? (
    <dialog
      class="permission-request-popup"
      data-component="permission-request-popup"
      data-layer={layer}
      popover="manual"
      {...{ [TOP_LAYER_OVERLAY_ATTRIBUTE]: '' }}
      tabindex={-1}
      aria-label="Permission Request"
    >
      {card}
    </dialog>
  ) : (
    <aside
      class="permission-request-popup"
      data-component="permission-request-popup"
      data-layer={layer}
      aria-label="Permission Request"
    >
      {card}
    </aside>
  );
}
