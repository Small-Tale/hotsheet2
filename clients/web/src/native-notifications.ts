import type { ClientNotification } from './api';
import type { Project } from './interactions/types';

export function shouldUseSystemNotification(visible: boolean, focused: boolean): boolean {
  return !visible || !focused;
}

// HS2-6TR64K: one attempt per page across projects, including while Tauri's prompt is pending.
// An external grant still takes effect on the next permission read.
let permissionRequested = false;

/** Present a background notice through Tauri, or a browser origin that already has permission. */
export async function sendSystemNotification(project: Project, item: ClientNotification): Promise<void> {
  const title = `Hot Sheet · ${project.name}`;
  const body = item.message;
  if ('__TAURI_INTERNALS__' in window) {
    const native = await import('@tauri-apps/plugin-notification');
    let granted = await native.isPermissionGranted();
    if (!granted && !permissionRequested) {
      permissionRequested = true;
      granted = (await native.requestPermission()) === 'granted';
    }
    if (granted) native.sendNotification({ title, body });
    return;
  }
  if (typeof Notification !== 'undefined' && Notification.permission === 'granted')
    new Notification(title, { body, tag: item.id });
}

export interface ClientNotificationPresentation {
  /** Notifications are paused; nothing is shown. */
  paused: boolean;
  visible: boolean;
  focused: boolean;
  sendSystem: (project: Project, item: ClientNotification) => Promise<void>;
  toast: (message: string) => void;
}

/**
 * Show one client notification: a system notice while the page is hidden or unfocused, otherwise
 * an in-app toast. A system notice that fails falls back to the toast, so the person still sees it
 * instead of the failure reaching only the console (HS2-2J1VE6).
 */
export function presentClientNotification(
  project: Project,
  item: ClientNotification,
  presentation: ClientNotificationPresentation,
): void {
  if (presentation.paused) return;
  const text = `${project.name}: ${item.message}`;
  if (!shouldUseSystemNotification(presentation.visible, presentation.focused)) {
    presentation.toast(text);
    return;
  }
  void presentation.sendSystem(project, item).catch(() => {
    presentation.toast(text);
  });
}
