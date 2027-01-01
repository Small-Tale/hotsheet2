import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import type { AutomationRule } from '../api';
import { AUTOMATION_SETTINGS_PAGE } from '../automation-selection';
import { EMPTY_SETTINGS_SELECTION, type SettingsSelection } from '../settings-selection';
import { AutomationSettings } from './automation-settings';
import { type AutomationSettingsBindings, wireAutomationSettings } from './automation-settings-interactions';
import { wireSettingsSelection } from './settings-selection-interactions';

const rules: AutomationRule[] = [
  {
    id: 'a',
    name: 'Rule A',
    enabled: true,
    when: '',
    action: { kind: 'instructions', instructions: 'Triage.', mode: 'background' },
  },
  {
    id: 'b',
    name: 'Rule B',
    enabled: false,
    when: '',
    action: { kind: 'instructions', instructions: 'Triage.', mode: 'background' },
  },
];
const builtInRules = [{ id: 'x', name: 'Built-in X', then: 'do it', when: '', instructions: 'Do it.', enabled: false }];

let root: HTMLElement;
beforeEach(() => {
  root = document.createElement('div');
  document.body.append(root);
});
afterEach(() => {
  document.body.replaceChildren();
});

/** The page over the production wiring, with recorded bindings and a local selection. */
function mount() {
  const calls: unknown[][] = [];
  const record =
    (name: string) =>
    (...args: unknown[]) => {
      calls.push([name, ...args]);
    };
  let selection: SettingsSelection = EMPTY_SETTINGS_SELECTION,
    menu: { x: number; y: number } | undefined;
  const paint = () => {
    root.innerHTML = String(
      AutomationSettings({ rules, builtInRules, selectedIds: selection.ids, ...(menu ? { menu } : {}) }),
    );
  };
  const bindings = Object.fromEntries(
    [
      'newRule',
      'setEnabled',
      'edit',
      'reorder',
      'remove',
      'changeDraft',
      'submit',
      'cancel',
      'removeFromDialog',
      'retry',
      'customize',
    ].map((name) => [name, record(name)]),
  ) as unknown as AutomationSettingsBindings;
  const disposers = [
    wireAutomationSettings(root, bindings),
    wireSettingsSelection(root, {
      items: () => ['built-in:x', 'rule:a', 'rule:b'],
      selection: () => selection,
      select: (_page, next) => {
        selection = next;
        paint();
      },
      openMenu: (_page, at) => {
        menu = at;
        paint();
      },
      currentPage: () => AUTOMATION_SETTINGS_PAGE,
      open: record('open'),
    }),
  ];
  paint();
  const row = (id: string) => root.querySelector<HTMLElement>(`[data-settings-item-id="${id}"]`)!;
  const item = (label: string) =>
    [...root.querySelectorAll<HTMLElement>('[role="menuitem"]')].find(
      (element) => element.textContent.trim() === label,
    );
  return {
    calls,
    row,
    item,
    selection: () => selection,
    dispose: () => {
      for (const dispose of disposers) dispose();
    },
  };
}

describe('Automation selection wiring (HS2-549969)', () => {
  it('selects rows, opens the menu on a row, and turns the chosen rules on or off', () => {
    const page = mount();
    page.row('rule:a').click();
    expect(page.selection().ids).toEqual(['rule:a']);
    expect(page.row('rule:a').getAttribute('aria-pressed')).toBe('true');
    page.row('rule:b').dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 5, clientY: 6 }));
    // A menu opened outside the selection selects just that row.
    expect(page.selection().ids).toEqual(['rule:b']);
    page.item('Turn On')!.click();
    expect(page.calls).toContainEqual(['setEnabled', ['rule:b'], true]);
    // Cmd/Ctrl adds the built-in rule; the menu keeps the group.
    page.row('built-in:x').dispatchEvent(new MouseEvent('click', { bubbles: true, metaKey: true, ctrlKey: true }));
    expect(page.selection().ids).toEqual(['built-in:x', 'rule:b']);
    page.row('rule:b').dispatchEvent(new MouseEvent('contextmenu', { bubbles: true }));
    expect(page.selection().ids).toEqual(['built-in:x', 'rule:b']);
    page.item('Turn On 2 Rules')!.click();
    expect(page.calls).toContainEqual(['setEnabled', ['built-in:x', 'rule:b'], true]);
    page.dispose();
  });

  it('edits, customizes and deletes one rule from the menu, and double-click opens', () => {
    const page = mount();
    page.row('rule:a').dispatchEvent(new MouseEvent('contextmenu', { bubbles: true }));
    page.item('Edit…')!.click();
    page.item('Delete…')!.click();
    expect(page.calls).toContainEqual(['edit', 'a']);
    expect(page.calls).toContainEqual(['remove', 'a']);
    page.row('built-in:x').dispatchEvent(new MouseEvent('contextmenu', { bubbles: true }));
    page.item('Customize…')!.click();
    expect(page.calls).toContainEqual(['customize', 'x']);
    page.row('rule:a').dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    expect(page.calls).toContainEqual(['open', AUTOMATION_SETTINGS_PAGE, 'rule:a']);
    page.dispose();
  });

  it('ignores a Turn On with a missing or malformed selection', () => {
    const page = mount();
    for (const value of ['', 'not json', '{"a":1}']) {
      const button = document.createElement('button');
      button.dataset.action = 'turn-on-automation-rules';
      if (value) button.dataset.automationSelection = value;
      root.append(button);
      button.click();
    }
    expect(page.calls.filter(([name]) => name === 'setEnabled')).toEqual([]);
    page.dispose();
  });
});
