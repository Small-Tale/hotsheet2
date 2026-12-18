// Kerf's overlay toast look (docs/overlay-toast.md), imported once with the toast it styles.
import '@kerfjs/ui/overlay-toast.css';

import { Button } from '@kerfjs/ui/button';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { toast } from 'kerfjs/overlay';
import { X } from 'lucide';

import type { PresentedToast } from './toast-presentation';

/** Marks the application toast's banner; its text is exactly the message (HS2-E4F1WM). */
export const APP_TOAST_ATTRIBUTE = 'data-app-toast';
/** Marks the toast's Close button. */
export const APP_TOAST_CLOSE_ATTRIBUTE = 'data-app-toast-close';
/** How long Kerf's `kui-toast-exit` transition runs before the toast leaves the document. */
export const APP_TOAST_EXIT_MS = 200;

/**
 * The application toast's content: Kerf's StateBanner-only toast, with the message as its title and
 * one icon-only Close button, so the banner's text stays exactly the message (HS2-E4F1WM).
 */
export function AppToast({ message }: { message: string }) {
  return (
    <StateBanner
      title={message}
      tone="neutral"
      rootAttributes={{ [APP_TOAST_ATTRIBUTE]: 'true' }}
      action={
        <Button
          size="compact"
          shape="pill"
          ariaLabel="Close"
          icon={<LucideIcon icon={X} name="x" />}
          rootAttributes={{ [APP_TOAST_CLOSE_ATTRIBUTE]: 'true' }}
        />
      }
    />
  );
}

/** One shown application toast: Kerf's toast element and its dismissal. */
export interface AppToastItem extends PresentedToast {
  /** The Kerf toast element, for measuring where it sits on screen. */
  readonly element: HTMLElement;
}

/**
 * Show `message` through Kerf's overlay `toast()` (HS2-E4F1WM). The app owns the lifetime
 * (`toast-lifetime.ts`), so the toast never dismisses itself; Kerf places it, hosts it over an open
 * modal dialog, and runs its exit. `onClose` runs once the person presses Close.
 */
export function showAppToast(
  message: string,
  onClose: (item: AppToastItem) => void,
  wait: (ms: number) => Promise<void> = (ms) =>
    new Promise((resolve) => {
      setTimeout(resolve, ms);
    }),
): AppToastItem {
  const handle = toast(<AppToast message={message} />, {
    duration: 0,
    exitClass: 'kui-toast-exit',
    exitDuration: APP_TOAST_EXIT_MS,
  });
  const item: AppToastItem = {
    element: handle.el,
    get isConnected() {
      return handle.el.isConnected;
    },
    hide: () => {
      handle.dismiss();
      return wait(APP_TOAST_EXIT_MS);
    },
    remove: () => {
      handle.dismiss({ instant: true });
    },
  };
  handle.el.addEventListener('click', (event) => {
    if (!(event.target instanceof Element) || !event.target.closest(`[${APP_TOAST_CLOSE_ATTRIBUTE}]`)) return;
    handle.dismiss();
    onClose(item);
  });
  return item;
}
