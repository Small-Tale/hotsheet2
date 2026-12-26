import { describe, expect, it } from 'vitest';

import type { AutomationBuiltInRule, AutomationRule } from './api';
import {
  automationBuiltInHint,
  automationCommandChoices,
  automationDraftFromBuiltIn,
  automationDraftFromForm,
  automationDraftFromRule,
  automationDraftProblem,
  automationRuleFromDraft,
  automationRuleHint,
  automationRuleId,
  BUILT_IN_GROUP_RULE_ID,
  emptyAutomationDraft,
  reorderAutomationRules,
  upsertAutomationRule,
} from './automation-rules';
import { parseAutomationBuiltIns, parseAutomationRules } from './server-response-parsers';

const triage: AutomationRule = {
  id: 'triage-bugs-a1b2',
  name: 'Triage incoming bugs',
  enabled: true,
  when: 'type:bug',
  action: { kind: 'instructions', instructions: 'Set priority.', mode: 'background' },
};
const session: AutomationRule = {
  id: 'ux-intake-c3d4',
  name: 'Split UX review captures',
  enabled: false,
  when: '',
  action: { kind: 'session', command_id: 'cmd-ux', mode: 'background' },
  ai_tool: 'codex',
};
const commands = [{ id: 'cmd-ux', title: 'Process UX review intake' }];

const form = (entries: Record<string, string>) => {
  const data = new FormData();
  for (const [key, value] of Object.entries(entries)) data.set(key, value);
  return data;
};

describe('automation rules (HS2-Q60S9A)', () => {
  it('describes each rule as When … · Then …, naming a session rule command and mode', () => {
    expect(automationRuleHint(triage, commands)).toBe('When type:bug · Then start an AI session in the background');
    // HS2-V34WMB: an instructions rule can run its session in a new terminal too.
    expect(automationRuleHint({ ...triage, action: { ...triage.action, mode: 'terminal' } }, commands)).toBe(
      'When type:bug · Then start an AI session in a new terminal',
    );
    expect(automationRuleHint(session, commands)).toBe(
      'When any ticket is created · Then start “Process UX review intake” in the background',
    );
    expect(
      automationRuleHint({ ...session, action: { kind: 'session', command_id: 'gone', mode: 'terminal' } }, commands),
    ).toBe('When any ticket is created · Then start “a missing command” in a new terminal');
  });

  it('makes unique lowercase ids from the name plus a random suffix, never the built-in id', () => {
    expect(automationRuleId('Triage Incoming Bugs!', [], () => 0)).toBe('triage-incoming-bugs-0000');
    expect(automationRuleId('   ', [], () => 0)).toBe('rule-0000');
    const values = [0, 0, 0.5];
    const id = automationRuleId('Group new tickets', [], () => values.shift() ?? 0.5);
    // `group-new-tickets-0000` is not reserved, only `group-new-tickets` is.
    expect(id).toBe('group-new-tickets-0000');
    const taken = ['a-0000'];
    const seq = [0, 0.5];
    expect(automationRuleId('a', taken, () => seq.shift() ?? 0.5)).not.toBe('a-0000');
    const long = automationRuleId('x'.repeat(200), [], () => 0.99);
    expect(long.length).toBeLessThanOrEqual(64);
    expect(long).toMatch(/^[a-z0-9-]+$/);
    expect(BUILT_IN_GROUP_RULE_ID).toBe('group-new-tickets');
  });

  it('round-trips rules through drafts and drops an empty AI tool', () => {
    expect(automationRuleFromDraft(automationDraftFromRule(triage), triage.id)).toEqual(triage);
    expect(automationRuleFromDraft(automationDraftFromRule(session), session.id, false)).toEqual(session);
    const draft = { ...emptyAutomationDraft(), name: '  Name  ', instructions: ' Do it ', when: ' tag:x ' };
    expect(automationRuleFromDraft(draft, 'name-0000')).toEqual({
      id: 'name-0000',
      name: 'Name',
      enabled: true,
      when: 'tag:x',
      action: { kind: 'instructions', instructions: 'Do it', mode: 'background' },
    });
  });

  it('reads the form, keeping fields the current action does not show', () => {
    const previous = automationDraftFromRule(triage);
    const switched = automationDraftFromForm(
      form({ 'automation-name': 'Renamed', 'automation-then': 'session', 'automation-ai-tool': '' }),
      previous,
    );
    expect(switched).toMatchObject({
      name: 'Renamed',
      kind: 'session',
      instructions: 'Set priority.',
      mode: 'background',
    });
    const back = automationDraftFromForm(
      form({ 'automation-then': 'instructions', 'automation-session': 'terminal', 'automation-command': 'cmd-ux' }),
      switched,
    );
    expect(back).toMatchObject({
      kind: 'instructions',
      instructions: 'Set priority.',
      mode: 'terminal',
      commandId: 'cmd-ux',
    });
  });

  it('names the first problem that would make the server refuse a draft', () => {
    const base = emptyAutomationDraft();
    expect(automationDraftProblem(base)).toBe('Name the rule.');
    expect(automationDraftProblem({ ...base, name: 'x'.repeat(81) })).toMatch(/at most 80/);
    expect(automationDraftProblem({ ...base, name: 'Ok', when: 'a\nb' })).toBe('Use a one-line search.');
    expect(automationDraftProblem({ ...base, name: 'Ok' })).toBe('Write the instructions for the AI.');
    expect(automationDraftProblem({ ...base, name: 'Ok', instructions: 'x'.repeat(4001) })).toMatch(/4000/);
    expect(automationDraftProblem({ ...base, name: 'Ok', instructions: 'Go' })).toBeUndefined();
    expect(automationDraftProblem({ ...base, name: 'Ok', kind: 'session' })).toBe(
      'Choose the command the session starts.',
    );
    expect(automationDraftProblem({ ...base, name: 'Ok', kind: 'session', commandId: 'c' })).toBeUndefined();
  });

  it('reorders, replaces and appends rules without touching the input', () => {
    const rules = [triage, session];
    expect(
      reorderAutomationRules(rules, [session.id], { id: triage.id, position: 'before' }).map((rule) => rule.id),
    ).toEqual([session.id, triage.id]);
    expect(
      reorderAutomationRules(rules, [triage.id], { id: session.id, position: 'after' }).map((rule) => rule.id),
    ).toEqual([session.id, triage.id]);
    expect(reorderAutomationRules(rules, [triage.id], { id: session.id, position: 'before' })).toEqual(rules);
    // A target that is moving, an unknown target, and unknown sources leave the order unchanged.
    expect(reorderAutomationRules(rules, [triage.id], { id: triage.id, position: 'after' })).toEqual(rules);
    expect(reorderAutomationRules(rules, [triage.id], { id: 'missing', position: 'after' })).toEqual(rules);
    expect(reorderAutomationRules(rules, ['missing'], { id: triage.id, position: 'before' })).toEqual(rules);
    // Several moved rules keep their relative order (HS2-6ZC49J).
    const third = { ...session, id: 'third', name: 'Third' };
    expect(
      reorderAutomationRules([triage, session, third], [third.id, triage.id], {
        id: session.id,
        position: 'after',
      }).map((rule) => rule.id),
    ).toEqual([session.id, triage.id, third.id]);
    expect(upsertAutomationRule(rules, { ...triage, name: 'New' })[0]?.name).toBe('New');
    expect(upsertAutomationRule([triage], session)).toEqual(rules);
    expect(rules.map((rule) => rule.id)).toEqual([triage.id, session.id]);
  });

  it('offers only AI commands to session rules (HS2-DFC0T3)', () => {
    expect(
      automationCommandChoices([
        { id: 'intake', title: 'Process intake', kind: 'ai' },
        { id: 'build', title: 'Build', kind: 'program' },
        { id: 'lint', title: 'Lint', kind: 'shell' },
        { id: 'legacy', title: 'Legacy' },
      ]),
    ).toEqual([{ id: 'intake', title: 'Process intake' }]);
    expect(automationCommandChoices([])).toEqual([]);
  });

  it('parses the server list and refuses malformed rules', () => {
    expect(parseAutomationRules({ rules: [triage, session] }).rules).toHaveLength(2);
    expect(parseAutomationRules({ rules: [] }).rules).toEqual([]);
    expect(() => parseAutomationRules({ rules: [{ ...triage, action: { kind: 'group' } }] })).toThrow();
    expect(() =>
      parseAutomationRules({ rules: [{ ...session, action: { kind: 'session', command_id: 'c', mode: 'x' } }] }),
    ).toThrow();
    expect(() => parseAutomationRules({ rules: [{ ...triage, ai_tool: null }] })).toThrow();
    expect(() => parseAutomationRules({})).toThrow();
  });
});

describe('built-in automation rules (HS2-FK6PBA)', () => {
  const milestone: AutomationBuiltInRule = {
    id: 'built-in-choose-milestone',
    name: 'Choose a milestone',
    then: 'choose an open milestone whose goals fit',
    when: 'NOT has:milestone',
    instructions: 'Set the milestone.',
    enabled: false,
  };
  const related: AutomationBuiltInRule = {
    ...milestone,
    id: 'built-in-find-related',
    name: 'Find duplicates and related tickets',
    then: 'list them in a note',
    when: ' ',
    caution: 'Costs more.',
  };

  it('describes each built-in as When … · Then … like a project rule', () => {
    expect(automationBuiltInHint(milestone)).toBe(
      'When NOT has:milestone · Then choose an open milestone whose goals fit',
    );
    expect(automationBuiltInHint(related)).toBe('When any ticket is created · Then list them in a note');
  });

  it('copies a built-in into a background instructions draft that saves as an ordinary rule (Customize…)', () => {
    const draft = automationDraftFromBuiltIn(milestone);
    expect(draft).toEqual({
      ...emptyAutomationDraft(),
      name: 'Choose a milestone',
      when: 'NOT has:milestone',
      instructions: 'Set the milestone.',
    });
    expect(automationDraftProblem(draft)).toBeUndefined();
    const rule = automationRuleFromDraft(
      draft,
      automationRuleId(draft.name, [], () => 0),
    );
    expect(rule).toEqual({
      id: 'choose-a-milestone-0000',
      name: 'Choose a milestone',
      enabled: true,
      when: 'NOT has:milestone',
      action: { kind: 'instructions', instructions: 'Set the milestone.', mode: 'background' },
    });
    expect(rule.id).not.toBe(milestone.id);
  });

  it('parses the server list and refuses malformed built-ins', () => {
    expect(parseAutomationBuiltIns({ rules: [milestone, related] }).rules).toHaveLength(2);
    expect(() => parseAutomationBuiltIns({ rules: [{ ...milestone, enabled: 'yes' }] })).toThrow();
    expect(() => parseAutomationBuiltIns({ rules: [{ ...milestone, caution: 1 }] })).toThrow();
    expect(() => parseAutomationBuiltIns({ rules: [{ ...milestone, then: undefined }] })).toThrow();
    expect(() => parseAutomationBuiltIns({ enabled: [] })).toThrow();
  });
});
