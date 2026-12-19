import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import {
  ACTION_LOG_TOGGLE_ACTION,
  actionLog,
  actionLogOpen,
  DEMO_STAGE_ATTRIBUTE,
  resetActionLog,
  resetActionLogOpen,
  wireActionLog,
} from './action-log';
import { selectDemo } from './components/demo-state';

let dispose: (() => void) | undefined;
let root: HTMLElement;

/** Let the MutationObserver deliver, then run the log's after-dispatch flush. */
const settle = async () => {
  await Promise.resolve();
  vi.runOnlyPendingTimers();
};
const texts = () => actionLog.value.map((entry) => `${entry.kind}: ${entry.text}`);
const button = (selector: string) => root.querySelector<HTMLElement>(selector)!;
const report = () => root.querySelector<HTMLElement>('[data-demo-event]')!;

beforeEach(() => {
  vi.useFakeTimers();
  resetActionLog();
  root = document.createElement('div');
  root.innerHTML = `
    <section ${DEMO_STAGE_ATTRIBUTE}>
      <button type="button" data-action="remove-tag" aria-label="Remove needs-design"></button>
      <button type="button" data-action="archive"><span>Archive</span></button>
      <p data-demo-event>No actions yet</p>
      <section data-action-log>
        <details data-action="${ACTION_LOG_TOGGLE_ACTION}"><summary>Entries</summary></details>
      </section>
    </section>
    <form data-settings="demo"><button type="button" data-action="reset-settings">Reset</button></form>
    <button type="button" data-action="outside">Outside</button>`;
  document.body.append(root);
  dispose = wireActionLog(root);
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  document.body.replaceChildren();
  resetActionLog();
  resetActionLogOpen();
  vi.useRealTimers();
});

describe('wireActionLog (HS2-89692E)', () => {
  it('logs stage actions before the report they cause, and repeats', async () => {
    button('[data-action="remove-tag"]').click();
    report().textContent = 'Remove requested for demo-tag';
    await settle();
    expect(texts()).toEqual(['report: Remove requested for demo-tag', 'action: Remove needs-design (remove-tag)']);

    button('[data-action="remove-tag"]').click();
    await settle();
    button('[data-action="archive"] span').click();
    report().firstChild!.nodeValue = 'Archived';
    await settle();
    expect(texts()).toEqual([
      'report: Archived',
      'action: Archive (archive)',
      'action: Remove needs-design (remove-tag)',
      'report: Remove requested for demo-tag',
      'action: Remove needs-design (remove-tag)',
    ]);
  });

  it('ignores actions outside the stage, blank reports, and newly rendered reports', async () => {
    button('[data-action="outside"]').click();
    report().textContent = ' ';
    const added = document.createElement('p');
    added.dataset.demoEvent = '';
    added.textContent = 'Initial text of a new entry';
    root.querySelector(`[${DEMO_STAGE_ATTRIBUTE}]`)!.append(added);
    await settle();
    expect(actionLog.value).toEqual([]);
    added.textContent = 'Changed';
    await settle();
    expect(texts()).toEqual(['report: Changed']);
  });

  it('clears on Reset without logging the restored report, then logs edits again', async () => {
    button('[data-action="archive"]').click();
    report().textContent = 'Archived';
    await settle();
    expect(actionLog.value).toHaveLength(2);

    button('[data-action="reset-settings"]').click();
    report().textContent = 'No actions yet';
    await settle();
    expect(actionLog.value).toEqual([]);

    button('[data-action="archive"]').click();
    report().textContent = 'Archived';
    await settle();
    expect(texts()).toEqual(['report: Archived', 'action: Archive (archive)']);
    expect(actionLog.value[1]?.sequence).toBe(1);
  });

  it('clears when another entry is selected', async () => {
    button('[data-action="archive"]').click();
    await settle();
    expect(actionLog.value).toHaveLength(1);
    selectDemo('tag-chip');
    report().textContent = 'Entry rendered';
    await settle();
    expect(actionLog.value).toEqual([]);
  });

  it('follows the log disclosure without logging its own toggle (HS2-ADB6HX)', async () => {
    const details = root.querySelector('details')!;
    const toggle = (open: boolean) => {
      details.open = open;
      details.dispatchEvent(new Event('toggle'));
    };
    button('summary').click();
    toggle(true);
    await settle();
    expect(actionLogOpen.value).toBe(true);
    expect(actionLog.value).toEqual([]);
    toggle(false);
    expect(actionLogOpen.value).toBe(false);
    toggle(true);
    expect(actionLogOpen.value).toBe(true);
  });

  it('stops observing once disposed', async () => {
    dispose?.();
    dispose = undefined;
    button('[data-action="archive"]').click();
    report().textContent = 'Archived';
    await settle();
    expect(actionLog.value).toEqual([]);
  });
});
