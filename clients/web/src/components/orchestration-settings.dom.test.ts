// HS2-Y2H7BP: the project rows keep their nodes while a background read's message comes and goes.
import { morph } from 'kerfjs';
import { afterEach, describe, expect, it } from 'vitest';

import { DEMO_SITE_ROWS } from '../ux-demo/orchestration-settings-fixtures';
import { OrchestrationSettings, type OrchestrationSettingsProps } from './orchestration-settings';

afterEach(() => {
  document.body.replaceChildren();
});

const render = (change: Partial<OrchestrationSettingsProps> = {}) =>
  String(OrchestrationSettings({ rows: DEMO_SITE_ROWS, ownerId: 'demo-sites', ...change }));

describe('HS2-FBX9H8 Projects tree row actions', () => {
  it('renders the group home actions and site actions in their own rows', () => {
    const host = document.createElement('main');
    host.innerHTML = render();
    document.body.append(host);

    const group = host.querySelector('[data-orchestration-project-group="demo-api"]');
    const site = host.querySelector('[data-orchestration-project="demo-api-build"]');
    const groupMenu = group?.querySelector('[role="menu"]');
    const siteMenu = site?.querySelector('[role="menu"]');
    expect(group?.querySelector('button[aria-haspopup="menu"]')).toBeInstanceOf(HTMLButtonElement);
    expect(site?.querySelector('button[aria-haspopup="menu"]')).toBeInstanceOf(HTMLButtonElement);
    expect(groupMenu?.textContent).toContain('Stop Orchestrating');
    expect(groupMenu?.textContent).not.toContain('Make Build Host');
    expect(siteMenu?.textContent).toContain('Make Build Host · API the Home Site');
    expect(host.querySelector('[data-orchestration-project-menu]')).toBeNull();
  });
});

describe('HS2-Y2H7BP project settings messages', () => {
  it('keeps the project rows in place while a read failure message appears and goes, repeatedly', () => {
    const host = document.createElement('main');
    host.innerHTML = render();
    document.body.append(host);
    const row = () => host.querySelector('[data-orchestration-project="demo-docs"]');
    const first = row();
    expect(first).not.toBeNull();
    const slot = (name: string) => host.querySelector(`[data-orchestration-${name}]`);
    expect(slot('message')?.hasAttribute('hidden')).toBe(true);
    expect(slot('unavailable')?.hasAttribute('hidden')).toBe(true);
    for (const change of [
      { message: 'Could not read the orchestration settings. offline' },
      {},
      { unavailableReason: 'The remote server’s open projects could not be read.' },
      { message: 'Could not read the orchestration settings. offline', unavailableReason: 'Unavailable.' },
      {},
    ]) {
      // A move disconnects a node for a moment (outside Chromium's moveBefore()), which closes an open menu:
      // record every node taken out while the morph runs.
      const removed: Node[] = [];
      const observer = new MutationObserver((records) => {
        for (const record of records) removed.push(...record.removedNodes);
      });
      observer.observe(host, { childList: true, subtree: true });
      morph(host, render(change));
      for (const record of observer.takeRecords()) removed.push(...record.removedNodes);
      observer.disconnect();
      // The same row node, never taken out: nothing below the messages was rebuilt or moved.
      expect(row()).toBe(first);
      expect(removed.filter((node) => node.contains(first))).toEqual([]);
      expect(slot('message')?.hasAttribute('hidden')).toBe(!('message' in change));
      expect(slot('unavailable')?.hasAttribute('hidden')).toBe(!('unavailableReason' in change));
      if ('message' in change) expect(slot('message')?.textContent).toContain('Could not read');
    }
  });
});

describe('HS2-H9ZRQM toolbar Add Project… and "…"', () => {
  it('has no in-page Add Project button; its menu waits for the toolbar pill', () => {
    const host = document.createElement('main');
    host.innerHTML = render({ choices: [] });
    document.body.append(host);
    const add = host.querySelector<HTMLElement>('[data-orchestration-add-project]');
    expect(add?.dataset.trigger).toBe('context');
    expect([...host.querySelectorAll('button')].some((button) => button.textContent.includes('Add Project'))).toBe(
      false,
    );
    expect(add?.textContent).toContain('No other projects are open');
    expect(add?.textContent).toContain('Open Another Project…');
  });

  it('lists another server’s open projects in the add menu', () => {
    const markup = render({
      hostedChoices: [{ checkoutId: 'c1', name: 'Remote Web', added: false }],
      hostedServer: 'Build Host',
    });
    expect(markup).toContain('Open on Build Host');
    expect(markup).toContain('Remote Web');
    expect(markup).not.toContain('Open Another Project…');
  });

  it('opens the chosen project’s own actions as the selection menu, only while the menu is open', () => {
    expect(render({ selectedTarget: 'demo-docs' })).not.toContain('data-orchestration-selection-menu');
    expect(render({ selectionMenu: { x: 4, y: 8 } })).not.toContain('data-orchestration-selection-menu');
    const host = document.createElement('main');
    host.innerHTML = render({ selectedTarget: 'demo-api-build', selectionMenu: { x: 4, y: 8 } });
    document.body.append(host);
    const menu = host.querySelector<HTMLElement>('[data-orchestration-selection-menu]');
    expect(menu?.dataset.orchestrationSelectionMenu).toBe('demo-api-build');
    expect(menu?.dataset.contextMenu).toBe('settings-selection');
    // The same entries as the row's own menu in the tree.
    const rowMenu = host.querySelector('[data-orchestration-project="demo-api-build"] [role="menu"]');
    expect(menu?.querySelector('[role="menu"]')?.textContent).toBe(rowMenu?.textContent);
    expect(menu?.textContent).toContain('Make Build Host · API the Home Site');
  });
});
