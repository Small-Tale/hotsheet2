import { describe, expect, it } from 'vitest';

import type { AutomationRule } from '../api';
import { emptyAutomationDraft } from '../automation-rules';
import { AutomationRuleDialog } from './automation-rule-dialog';
import { AutomationSettings } from './automation-settings';

const rules: AutomationRule[] = [
  {
    id: 'ux-a1b2',
    name: 'Split UX review captures',
    enabled: true,
    when: 'tag:ux-review',
    action: { kind: 'session', command_id: 'cmd-ux', mode: 'background' },
  },
  {
    id: 'bugs-c3d4',
    name: 'Triage incoming bugs',
    enabled: false,
    when: '',
    action: { kind: 'instructions', instructions: 'Set priority.', mode: 'background' },
  },
];
const commands = [{ id: 'cmd-ux', title: 'Process UX review intake' }];
const builtIn = { checked: true, readError: '', saveError: '' };

describe('AutomationSettings (HS2-Q60S9A)', () => {
  it('lists the built-in rule first, then each rule as a switch with its hint and a … menu', () => {
    const markup = String(AutomationSettings({ rules, commands, builtIn }));
    const rows = [...markup.matchAll(/data-automation-rule-row="([^"]+)"/g)].map((match) => match[1]);
    expect(rows).toEqual(['group-new-tickets', 'ux-a1b2', 'bugs-c3d4']);
    expect(markup).toContain('Group new tickets');
    expect(markup).toContain('data-action="toggle-auto-group-new-tickets"');
    expect(markup).toContain('When tag:ux-review · Then start “Process UX review intake” in the background');
    expect(markup).toContain('When any ticket is created · Then start an AI session in the background');
    expect(markup).toContain('Split UX review captures Rule Actions');
    for (const action of [
      'toggle-automation-rule',
      'edit-automation-rule',
      'move-automation-rule-up',
      'move-automation-rule-down',
      'delete-automation-rule',
    ])
      expect(markup).toContain(action);
    // The built-in row has no menu: it can only be switched.
    expect(markup).not.toContain('Group new tickets Rule Actions');
    expect(markup).not.toContain('Run on Existing Tickets');
  });

  it('gives every rule its own row of a Kerf grouped List, so separators and the row inset divide them (HS2-ZTCBEY, HS2-5F2DF7)', () => {
    const markup = String(AutomationSettings({ rules, commands, builtIn }));
    const list = /<div [^>]*data-automation-rules[^>]*>/.exec(markup)?.[0];
    expect(list).toContain('data-presentation="grouped"');
    expect(list).toContain('aria-label="Automation Rules"');
    const rows = [...markup.matchAll(/<div [^>]*data-automation-rule-row="([^"]+)"[^>]*>/g)];
    expect(rows.map((match) => match[1])).toEqual(['group-new-tickets', 'ux-a1b2', 'bugs-c3d4']);
    for (const [row] of rows) expect(row).toContain('data-component="list-item"');
  });

  it('shows loading, the built-in rule alone, no list without the feature, and failures', () => {
    expect(String(AutomationSettings({ builtIn }))).toContain('Loading Automation Rules…');
    const builtInOnly = String(AutomationSettings({ rules: [], builtIn }));
    expect(builtInOnly).toContain('data-automation-rule-row="group-new-tickets"');
    expect(builtInOnly).toContain('No other rules yet.');
    expect(String(AutomationSettings({ rules: [] }))).not.toContain('data-automation-rules');
    const readFailed = String(AutomationSettings({ rules, error: 'offline', failed: 'read' }));
    expect(readFailed).toContain('Automation rules could not be loaded');
    expect(readFailed).toContain('retry-automation-rules');
    const writeFailed = String(AutomationSettings({ rules, error: 'refused', failed: 'write' }));
    expect(writeFailed).toContain('Automation rules could not be saved');
    expect(writeFailed).not.toContain('retry-automation-rules');
  });
});

describe('AutomationRuleDialog (HS2-Q60S9A)', () => {
  const tools = [{ id: 'claude', display_name: 'Claude Code' }];

  it('renders a new instructions rule with Instructions, Session and no Delete Rule…', () => {
    const markup = String(
      AutomationRuleDialog({
        state: { projectId: 'p', session: 1, draft: emptyAutomationDraft() },
        commands,
        aiTools: tools,
      }),
    );
    expect(markup).toContain('New Automation Rule');
    expect(markup).toContain('When a New Ticket Matches');
    expect(markup).toContain('name="automation-instructions"');
    expect(markup).toContain('Start an AI Session with Instructions');
    // HS2-V34WMB: an instructions rule's session can run in the background or a new terminal.
    expect(markup).toContain('name="automation-session"');
    expect(markup).not.toContain('Triage with AI');
    expect(markup).not.toContain('name="automation-command"');
    expect(markup).not.toContain('AI May Change');
    expect(markup).toContain('Project Default');
    expect(markup).toContain('Claude Code');
    expect(markup).not.toContain('Delete Rule…');
    expect(markup).toContain('Save Changes');
  });

  it('renders an existing session rule with Command, Session and the server error', () => {
    const markup = String(
      AutomationRuleDialog({
        state: {
          projectId: 'p',
          session: 2,
          ruleId: 'ux-a1b2',
          draft: { ...emptyAutomationDraft(), name: 'UX', kind: 'session', commandId: 'cmd-ux', aiTool: 'gone' },
          error: 'session rule `ux-a1b2` needs a command',
        },
        commands,
        aiTools: tools,
        compact: true,
      }),
    );
    expect(markup).toContain('Edit Automation Rule');
    expect(markup).toContain('name="automation-command"');
    expect(markup).toContain('Process UX review intake');
    expect(markup).toContain('Background');
    expect(markup).toContain('New Terminal');
    // HS2-NEHY0F: New Terminal is selectable, with no reason it is unavailable.
    expect(markup).toMatch(
      /<div class="kui-select__option" role="option" tabindex="-1" data-value="terminal" aria-selected="false">/,
    );
    expect(markup).not.toContain('cannot open a terminal');
    expect(markup).not.toContain('name="automation-instructions"');
    expect(markup).toContain('gone (not installed)');
    expect(markup).toContain('session rule `ux-a1b2` needs a command');
    expect(markup).toContain('Delete Rule…');
    expect(markup).toContain('bottom-sheet');
    expect(String(AutomationRuleDialog({}))).toBe('');
  });
});
