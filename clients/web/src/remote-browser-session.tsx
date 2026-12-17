import { mount, signal } from 'kerfjs';

import { stampedBrowserAuthMode } from './client-origin';
import { RemoteAuthScreen } from './components/remote-auth-screen';
import { browserSelfDescription, defaultDeviceName } from './device-name';
import {
  type BrowserPairing,
  readRemoteSession,
  redeemBrowserPairing,
  type RemoteAuthMode,
  requestBrowserPairing,
  requestBrowserRenewal,
} from './remote-auth-client';

/**
 * Make sure this remote browser holds a usable session before the application mounts (HS2-7DBJMS,
 * HS2-4B0KSD). A local host needs none. Otherwise the pairing screen stays until a session works.
 * The challenge stays in this page's memory only; a reload starts a new request.
 *
 * Every request goes through `remote-auth-client` (HS2-D2J7X7). Finishing aborts any request still in
 * flight, and an answer that arrives afterwards never writes to the unmounted screen.
 */
export async function ensureRemoteBrowserSession(): Promise<boolean> {
  // The serving host stamps this into the document. A separate mode request can be intercepted by
  // project API fixtures and would leave an otherwise local application blank (HS2-7DBJMS).
  const mode = stampedBrowserAuthMode();
  if (!mode) throw new Error('Could not determine browser authentication mode.');
  if (mode === 'local') return false;
  const first = await readRemoteSession();
  if (first === 'ok') return true;
  const root = document.querySelector<HTMLElement>('#app');
  if (!root) throw new Error('Hot Sheet application root is missing.');

  const label = signal(defaultDeviceName(browserSelfDescription()));
  const pairing = signal<BrowserPairing | undefined>(undefined);
  const message = signal('');
  const busy = signal(false);
  const screen = signal<RemoteAuthMode>(first);
  const lifetime = new AbortController();
  const transport = { signal: lifetime.signal };
  await new Promise<void>((resolve) => {
    const unmount = mount(root, () => (
      <RemoteAuthScreen
        label={label.value}
        pairing={pairing.value}
        message={message.value}
        busy={busy.value}
        mode={screen.value}
      />
    ));
    const finish = () => {
      if (lifetime.signal.aborted) return;
      lifetime.abort();
      root.removeEventListener('click', clickEvent);
      root.removeEventListener('input', input);
      window.removeEventListener('focus', recheck);
      window.removeEventListener('online', recheck);
      unmount();
      resolve();
    };
    /** Check the session again: a renewed or reachable session opens the application. */
    const check = async () => {
      const next = await readRemoteSession(transport);
      if (lifetime.signal.aborted) return;
      if (next === 'ok') {
        finish();
        return;
      }
      // A requested renewal stays requested until the host renews it or it is refused.
      if (!(screen.value === 'renewal-requested' && next === 'expired')) screen.value = next;
      message.value = next === 'expired' && screen.value === 'renewal-requested' ? 'Not renewed yet.' : '';
    };
    // Returning to the page or regaining the network checks once; nothing polls.
    const recheck = () => {
      if (!busy.value && !pairing.value && screen.value !== 'pair' && screen.value !== 'revoked') void check();
    };
    window.addEventListener('focus', recheck);
    window.addEventListener('online', recheck);
    const input = (event: Event) => {
      const target = event.target;
      if (target instanceof HTMLInputElement && target.name === 'device-label') label.value = target.value;
    };
    const click = async (event: Event) => {
      const target = event.target;
      if (!(target instanceof Element)) return;
      const action = target.closest<HTMLElement>('[data-remote-action]')?.dataset.remoteAction;
      if (!action || busy.value) return;
      if (action === 'restart') {
        pairing.value = undefined;
        message.value = '';
        return;
      }
      if (action === 'pair-new') {
        screen.value = 'pair';
        message.value = '';
        return;
      }
      busy.value = true;
      message.value = '';
      try {
        if (action === 'check') {
          await check();
        } else if (action === 'renew') {
          const renewal = await requestBrowserRenewal(transport);
          if (lifetime.signal.aborted) return;
          if (renewal.ok) screen.value = 'renewal-requested';
          else if (renewal.mode) screen.value = renewal.mode;
          else throw new Error('The host did not answer. Try again.');
        } else if (action === 'request') {
          const next = await requestBrowserPairing(label.value.trim(), transport);
          if (lifetime.signal.aborted) return;
          pairing.value = next;
        } else if (action === 'continue' && pairing.value) {
          await redeemBrowserPairing(pairing.value, transport);
          finish();
        }
      } catch (error) {
        if (!lifetime.signal.aborted)
          message.value = error instanceof Error ? error.message : 'Could not pair this browser.';
      } finally {
        if (!lifetime.signal.aborted) busy.value = false;
      }
    };
    const clickEvent = (event: Event) => {
      void click(event);
    };
    root.addEventListener('click', clickEvent);
    root.addEventListener('input', input);
  });
  return true;
}
