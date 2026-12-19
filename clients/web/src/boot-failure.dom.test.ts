import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import indexHtml from '../index.html?raw';
import { bootFailureMessage, captureBootFailures } from './boot-failure';
import { BOOT_FAILURE_DETAIL, BOOT_FAILURE_TITLE } from './components/boot-failure-screen';
import { showLaunchPhase } from './launch-screen';

/**
 * HS2-C10P75: a start that fails before the first render shows a failure state with Reload, from the
 * shipped document's inline guard (before the bundle runs) and from the entry's capture (after).
 */

const shipped = new DOMParser().parseFromString(indexHtml, 'text/html');
const inlineGuard = [...shipped.querySelectorAll('script:not([src])')].map((script) => script.textContent).join('\n');

const screen = () => document.querySelector<HTMLElement>('[data-launch-screen]');
const status = () => document.querySelector('[data-launch-status]')?.textContent;
const detail = () => document.querySelector<HTMLElement>('[data-launch-detail]');
const reloadButton = () => document.querySelector<HTMLButtonElement>('[data-launch-reload]');
const failureScreen = () => document.querySelector<HTMLElement>('[data-boot-failure]');

/** Paint the shipped body (scripts set by innerHTML never run) and install the inline guard. */
function loadShippedDocument() {
  document.body.innerHTML = shipped.body.innerHTML;
  // eslint-disable-next-line @typescript-eslint/no-implied-eval -- runs the shipped inline guard verbatim (HS2-C10P75)
  new Function(inlineGuard)();
}

function rejection(reason: unknown): Event {
  return Object.assign(new Event('unhandledrejection'), { reason });
}

function scriptLoadFailure(src: string) {
  const script = document.createElement('script');
  script.setAttribute('src', src);
  document.body.append(script);
  script.dispatchEvent(new Event('error'));
}

let consoleError: ReturnType<typeof vi.spyOn>;

beforeEach(() => {
  consoleError = vi.spyOn(console, 'error').mockImplementation(() => undefined);
  loadShippedDocument();
});

afterEach(() => {
  window.__hotsheetBootGuard?.release();
  delete window.__hotsheetBootGuard;
  consoleError.mockRestore();
  document.body.replaceChildren();
});

describe('inline boot guard (HS2-C10P75)', () => {
  it('ships one classic inline guard before the entry module, with its failure parts hidden', () => {
    const scripts = [...shipped.querySelectorAll('script')];
    expect(scripts.map((script) => script.getAttribute('src'))).toEqual([null, '/src/main.tsx']);
    expect(scripts[0]?.getAttribute('type')).toBeNull();
    expect(shipped.querySelector<HTMLElement>('[data-launch-detail]')?.hidden).toBe(true);
    expect(shipped.querySelector<HTMLElement>('[data-launch-reload]')?.hidden).toBe(true);
    expect(shipped.querySelector('[data-launch-reload]')?.getAttribute('type')).toBe('button');
    expect(window.__hotsheetBootGuard).toBeDefined();
  });

  it('turns the launch screen into its failure phase when the entry module cannot load', () => {
    scriptLoadFailure('/src/main.tsx');
    expect(screen()?.dataset.launchPhase).toBe('failed');
    expect(screen()?.getAttribute('role')).toBe('alert');
    expect(status()).toBe('Hot Sheet could not load. Choose Reload to try again.');
    expect(detail()?.hidden).toBe(false);
    expect(detail()?.textContent).toBe('Could not load /src/main.tsx');
    expect(reloadButton()?.hidden).toBe(false);
  });

  it('names an evaluation error and an unhandled rejection', () => {
    window.dispatchEvent(new ErrorEvent('error', { error: new TypeError('x is undefined'), message: 'ignored' }));
    expect(detail()?.textContent).toBe('TypeError: x is undefined');
    window.dispatchEvent(new ErrorEvent('error', { message: 'Script error.' }));
    expect(detail()?.textContent).toBe('Script error.');
    window.dispatchEvent(rejection(undefined));
    expect(detail()?.textContent).toBe('Unknown error');
    window.dispatchEvent(rejection('module fetch stalled'));
    expect(detail()?.textContent).toBe('module fetch stalled');
    expect(screen()?.dataset.launchPhase).toBe('failed');
  });

  it('ignores a resource error other than a script, such as the icon', () => {
    document.querySelector('.launch-screen-icon')!.dispatchEvent(new Event('error'));
    expect(screen()?.dataset.launchPhase).toBe('document');
    expect(detail()?.hidden).toBe(true);
    expect(reloadButton()?.hidden).toBe(true);
  });

  it('does nothing once a mount replaced the launch screen, or after release', () => {
    const guard = window.__hotsheetBootGuard!;
    document.querySelector('#app')!.replaceChildren(document.createElement('div'));
    window.dispatchEvent(rejection(new Error('late')));
    expect(guard.release()).toEqual([]);
    loadShippedDocument();
    const reasons = window.__hotsheetBootGuard!.release();
    window.dispatchEvent(rejection(new Error('after release')));
    expect(reasons).toEqual([]);
    expect(screen()?.dataset.launchPhase).toBe('document');
  });

  it('returns every recorded reason, oldest first, on release', () => {
    const first = new Error('first');
    window.dispatchEvent(rejection(first));
    window.dispatchEvent(rejection('second'));
    expect(window.__hotsheetBootGuard!.release()).toEqual([first, 'second']);
  });
});

describe('captureBootFailures (HS2-C10P75)', () => {
  it('releases the inline guard and shows the failure screen for a rejected start', () => {
    const reload = vi.fn();
    const capture = captureBootFailures(window, reload);
    expect(window.__hotsheetBootGuard).toBeUndefined();
    showLaunchPhase(document, 'starting');
    capture.fail(new Error('Server answered 500'));

    expect(screen()).toBeNull();
    const failure = failureScreen()!;
    expect(failure.closest('#app')).not.toBeNull();
    expect(failure.textContent).toContain(BOOT_FAILURE_TITLE);
    expect(failure.textContent).toContain(BOOT_FAILURE_DETAIL);
    expect(failure.querySelector('[data-boot-failure-details]')?.textContent).toContain('Error: Server answered 500');
    expect(consoleError).toHaveBeenCalledWith('Hot Sheet could not start (HS2-C10P75):', expect.any(Error));

    const button = failure.querySelector<HTMLElement>('[data-action="reload-after-boot-failure"]')!;
    expect(button.textContent.trim()).toBe('Reload');
    button.click();
    expect(reload).toHaveBeenCalledTimes(1);
    // A second failure replaces the screen without stacking another Reload listener.
    capture.fail('again');
    failureScreen()!.querySelector<HTMLElement>('[data-action="reload-after-boot-failure"]')!.click();
    expect(reload).toHaveBeenCalledTimes(2);
    capture.dispose();
  });

  it('shows an early error or rejection only while the launch screen is shown, until disposed', () => {
    const capture = captureBootFailures(window, vi.fn());
    window.dispatchEvent(new ErrorEvent('error', { error: new RangeError('bad size') }));
    expect(failureScreen()?.textContent).toContain('RangeError: bad size');

    // The application's first render replaces the failure screen; later errors are its own.
    document.querySelector('#app')!.replaceChildren(document.createElement('div'));
    window.dispatchEvent(rejection(new Error('after mount')));
    expect(failureScreen()).toBeNull();

    loadShippedDocument();
    window.__hotsheetBootGuard!.release();
    capture.dispose();
    window.dispatchEvent(rejection(new Error('after dispose')));
    expect(screen()?.dataset.launchPhase).toBe('document');
    expect(failureScreen()).toBeNull();
  });

  it('upgrades a failure the inline guard already showed to the full screen', () => {
    scriptLoadFailure('/src/vendor.js');
    expect(screen()?.dataset.launchPhase).toBe('failed');
    const capture = captureBootFailures(window, vi.fn());
    expect(screen()).toBeNull();
    expect(failureScreen()?.textContent).toContain('Could not load /src/vendor.js');
    capture.dispose();
  });

  it('works without an inline guard', () => {
    window.__hotsheetBootGuard!.release();
    delete window.__hotsheetBootGuard;
    const capture = captureBootFailures(window, vi.fn());
    expect(failureScreen()).toBeNull();
    capture.dispose();
  });
});

describe('bootFailureMessage (HS2-C10P75)', () => {
  it('describes errors, strings, empty values and objects on one line', () => {
    expect(bootFailureMessage(new TypeError('Failed to fetch'))).toBe('TypeError: Failed to fetch');
    expect(bootFailureMessage(new Error(''))).toBe('Error');
    expect(bootFailureMessage('  stalled  ')).toBe('stalled');
    expect(bootFailureMessage('')).toBe('Unknown error');
    expect(bootFailureMessage(undefined)).toBe('Unknown error');
    expect(bootFailureMessage(null)).toBe('Unknown error');
    expect(bootFailureMessage({ status: 503 })).toBe('{"status":503}');
    const cyclic: Record<string, unknown> = {};
    cyclic.self = cyclic;
    expect(bootFailureMessage(cyclic)).toBe('[object Object]');
    expect(bootFailureMessage(Symbol('x'))).toBe('[object Symbol]');
  });
});
