import { describe, expect, it } from 'vitest';

import indexHtml from '../index.html?raw';
import { LAUNCH_PHASES, LAUNCH_STEPS, showLaunchPhase } from './launch-screen';

/** The shipped document's body, so the tests exercise the markup the browser paints first. */
function shippedDocument(): Document {
  return new DOMParser().parseFromString(indexHtml, 'text/html');
}

const screenOf = (doc: ParentNode) => doc.querySelector<HTMLElement>('[data-launch-screen]')!;
const progressOf = (doc: ParentNode) => doc.querySelector('[data-launch-progress]')!;
const statusOf = (doc: ParentNode) => doc.querySelector('[data-launch-status]')!;

describe('launch screen (HS2-EXADES)', () => {
  it('paints the document phase inside the application root before any script runs', () => {
    const doc = shippedDocument();
    const screen = screenOf(doc);
    // Inside #app, so the first mount (the application or the pairing screen) replaces it.
    expect(screen.closest('#app')).not.toBeNull();
    expect(screen.dataset.launchPhase).toBe('document');
    expect(screen.getAttribute('role')).toBe('status');
    expect(statusOf(doc).textContent).toBe(LAUNCH_PHASES.document.status);
    expect(progressOf(doc).getAttribute('role')).toBe('progressbar');
    expect(progressOf(doc).getAttribute('aria-valuenow')).toBe(String(LAUNCH_PHASES.document.step));
    expect(progressOf(doc).getAttribute('aria-valuemax')).toBe(String(LAUNCH_STEPS));
    // The icon is decorative; the title and status carry the meaning.
    expect(doc.querySelector('.launch-screen-icon')?.getAttribute('alt')).toBe('');
    // Its rules ship in the document itself: no stylesheet has loaded when it first paints.
    expect(doc.head.querySelector('style')?.textContent).toContain('.launch-screen {');
  });

  it('moves to the server phase, and back, keeping status and progress in step', () => {
    const doc = shippedDocument();
    showLaunchPhase(doc, 'server');
    expect(screenOf(doc).dataset.launchPhase).toBe('server');
    expect(statusOf(doc).textContent).toBe(LAUNCH_PHASES.server.status);
    expect(progressOf(doc).getAttribute('aria-valuenow')).toBe(String(LAUNCH_PHASES.server.step));
    showLaunchPhase(doc, 'server');
    expect(statusOf(doc).textContent).toBe(LAUNCH_PHASES.server.status);
    showLaunchPhase(doc, 'document');
    expect(screenOf(doc).dataset.launchPhase).toBe('document');
    expect(statusOf(doc).textContent).toBe(LAUNCH_PHASES.document.status);
    expect(progressOf(doc).getAttribute('aria-valuenow')).toBe(String(LAUNCH_PHASES.document.step));
  });

  it('orders the phases before the final mount step', () => {
    const steps = Object.values(LAUNCH_PHASES).map((phase) => phase.step);
    expect(steps).toEqual([...steps].sort((a, b) => a - b));
    expect(Math.max(...steps)).toBeLessThan(LAUNCH_STEPS);
  });

  it('does nothing once a mount has replaced the screen', () => {
    const doc = shippedDocument();
    doc.querySelector('#app')!.replaceChildren(doc.createElement('div'));
    expect(() => {
      showLaunchPhase(doc, 'server');
    }).not.toThrow();
    expect(doc.querySelector('[data-launch-screen]')).toBeNull();
  });
});
