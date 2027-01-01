import { describe, expect, it } from 'vitest';

import type { AutomationSelectedRule } from '../automation-selection';
import { SELECTABLE_SETTINGS_PAGES, settingsPageSelection } from '../settings-selection-state';
import { AutomationSettingsMenu } from './automation-settings-menu';

const own = (id: string, enabled: boolean): AutomationSelectedRule => ({ kind: 'rule', id, name: id, enabled });
const builtIn = (id: string, enabled: boolean): AutomationSelectedRule => ({
  kind: 'built-in',
  id,
  name: id,
  enabled,
});

/** Each menu item as [label, opening tag], in order. */
function items(markup: string): [string, string][] {
  return [...markup.matchAll(/(<button [^>]*role="menuitem"[^>]*>)([\s\S]*?)<\/button>/g)].map((match) => [
    match[2]!
      .replace(/<[^>]+>/g, '')
      .replace(/\s+/g, ' ')
      .trim(),
    match[1]!,
  ]);
}
const labels = (markup: string) => items(markup).map(([label]) => label);
const tag = (markup: string, label: string) => items(markup).find(([item]) => item === label)?.[1] ?? '';
const selection = (markup: string, label: string) =>
  JSON.parse(/data-automation-selection="([^"]*)"/.exec(tag(markup, label))?.[1]?.replaceAll('&quot;', '"') ?? '[]');

describe('Automation selection menu (HS2-549969)', () => {
  it('joins the selectable settings pages as Rules', () => {
    expect(SELECTABLE_SETTINGS_PAGES.automation).toBe('Rules');
    expect(settingsPageSelection('demo', 'automation')).toEqual({ noun: 'Rules', count: 0 });
  });

  it('offers Edit…, the one switch verb that applies, and Delete… for one own rule', () => {
    const on = String(AutomationSettingsMenu({ x: 10, y: 20, selected: [own('a', true)] }));
    expect(on).toContain('data-context-menu="settings-selection"');
    expect(on).toContain('Actions for a');
    expect(labels(on)).toEqual(['Edit…', 'Turn Off', 'Delete…']);
    expect(tag(on, 'Edit…')).toContain('data-automation-rule="a"');
    expect(tag(on, 'Delete…')).toContain('data-automation-rule="a"');
    expect(tag(on, 'Turn Off')).toContain('data-action="turn-off-automation-rules"');
    expect(selection(on, 'Turn Off')).toEqual(['rule:a']);
    expect(on).not.toMatch(/aria-disabled="true"/);
    const off = String(AutomationSettingsMenu({ x: 0, y: 0, selected: [own('a', false)] }));
    expect(labels(off)).toEqual(['Edit…', 'Turn On', 'Delete…']);
    expect(tag(off, 'Turn On')).toContain('data-action="turn-on-automation-rules"');
    expect(selection(off, 'Turn On')).toEqual(['rule:a']);
  });

  it('offers Customize… and the switch verb for one built-in rule, never Edit… or Delete…', () => {
    const markup = String(AutomationSettingsMenu({ x: 0, y: 0, selected: [builtIn('b', false)] }));
    expect(labels(markup)).toEqual(['Customize…', 'Turn On']);
    expect(tag(markup, 'Customize…')).toContain('data-automation-built-in="b"');
    expect(selection(markup, 'Turn On')).toEqual(['built-in:b']);
  });

  it('turns several on or off by what each verb changes, and disables the one-rule verbs', () => {
    const markup = String(
      AutomationSettingsMenu({
        x: 0,
        y: 0,
        selected: [builtIn('b', true), own('a', false), own('c', false), own('d', true)],
      }),
    );
    expect(markup).toContain('Actions for 4 Selected Rules');
    expect(labels(markup)).toEqual(['Edit…', 'Customize…', 'Turn On 2 Rules', 'Turn Off 2 Rules', 'Delete…']);
    expect(selection(markup, 'Turn On 2 Rules')).toEqual(['rule:a', 'rule:c']);
    expect(selection(markup, 'Turn Off 2 Rules')).toEqual(['built-in:b', 'rule:d']);
    for (const label of ['Edit…', 'Customize…', 'Delete…']) {
      expect(tag(markup, label)).toMatch(/aria-disabled="true"/);
      expect(tag(markup, label)).not.toContain('data-automation-rule=');
      expect(tag(markup, label)).not.toContain('data-automation-built-in=');
    }
    const allOn = String(AutomationSettingsMenu({ x: 0, y: 0, selected: [own('a', true), own('c', true)] }));
    expect(labels(allOn)).toEqual(['Edit…', 'Turn Off 2 Rules', 'Delete…']);
    const oneOff = String(AutomationSettingsMenu({ x: 0, y: 0, selected: [own('a', true), own('c', false)] }));
    expect(labels(oneOff)).toEqual(['Edit…', 'Turn On 1 Rule', 'Turn Off 1 Rule', 'Delete…']);
  });

  it('waits to write while a write of the selected kind runs', () => {
    const savingOwn = String(AutomationSettingsMenu({ x: 0, y: 0, selected: [own('a', true)], saving: true }));
    expect(tag(savingOwn, 'Turn Off')).toMatch(/aria-disabled="true"/);
    expect(tag(savingOwn, 'Delete…')).toMatch(/aria-disabled="true"/);
    expect(tag(savingOwn, 'Edit…')).not.toMatch(/aria-disabled="true"/);
    // A built-in write does not hold back an own rule's verbs, and the other way round.
    const otherKind = String(AutomationSettingsMenu({ x: 0, y: 0, selected: [own('a', true)], builtInsSaving: true }));
    expect(tag(otherKind, 'Turn Off')).not.toMatch(/aria-disabled="true"/);
    const builtInSaving = String(
      AutomationSettingsMenu({ x: 0, y: 0, selected: [builtIn('b', true)], builtInsSaving: true }),
    );
    expect(tag(builtInSaving, 'Turn Off')).toMatch(/aria-disabled="true"/);
  });
});
