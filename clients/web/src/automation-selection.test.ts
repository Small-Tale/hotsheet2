import { describe, expect, it } from 'vitest';

import type { AutomationBuiltInRule, AutomationRule } from './api';
import {
  automationIdsByKind,
  automationSelectedRules,
  automationSelectionId,
  automationSelectionIds,
  automationSelectionItem,
} from './automation-selection';

const builtIn = (id: string, enabled = false): AutomationBuiltInRule => ({
  id,
  name: `Built-in ${id}`,
  then: 'do it',
  when: '',
  instructions: 'Do it.',
  enabled,
});
const rule = (id: string, enabled = true): AutomationRule => ({
  id,
  name: `Rule ${id}`,
  enabled,
  when: '',
  action: { kind: 'instructions', instructions: 'Triage.', mode: 'background' },
});

describe('Automation selection ids (HS2-549969)', () => {
  it('prefixes each id with its kind and reads it back', () => {
    expect(automationSelectionId('built-in', 'x')).toBe('built-in:x');
    expect(automationSelectionId('rule', 'a:b')).toBe('rule:a:b');
    expect(automationSelectionItem('rule:a:b')).toEqual({ kind: 'rule', id: 'a:b' });
    expect(automationSelectionItem('built-in:x')).toEqual({ kind: 'built-in', id: 'x' });
    for (const bad of ['', 'rule', 'rule:', 'group:x', 'x']) expect(automationSelectionItem(bad)).toBeUndefined();
  });

  it('lists the built-in rules, then the project rules, and nothing before the first read', () => {
    expect(automationSelectionIds([builtIn('x'), builtIn('y')], [rule('a')])).toEqual([
      'built-in:x',
      'built-in:y',
      'rule:a',
    ]);
    expect(automationSelectionIds(undefined, undefined)).toEqual([]);
  });

  it('resolves a selection to its listed rules in display order, dropping ones no longer listed', () => {
    expect(
      automationSelectedRules(['rule:a', 'built-in:y', 'rule:gone'], [builtIn('x'), builtIn('y', true)], [rule('a')]),
    ).toEqual([
      { kind: 'built-in', id: 'y', name: 'Built-in y', enabled: true },
      { kind: 'rule', id: 'a', name: 'Rule a', enabled: true },
    ]);
    // A built-in and an own rule with the same id stay apart.
    expect(automationSelectedRules(['rule:x'], [builtIn('x')], [rule('x')])).toEqual([
      { kind: 'rule', id: 'x', name: 'Rule x', enabled: true },
    ]);
  });

  it('splits selection ids by kind for Turn On and Turn Off', () => {
    expect(automationIdsByKind(['rule:a', 'built-in:x', 'bad', 'rule:b'])).toEqual({
      builtIns: ['x'],
      rules: ['a', 'b'],
    });
    expect(automationIdsByKind([])).toEqual({ builtIns: [], rules: [] });
  });
});
