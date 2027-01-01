import { describe, expect, it } from 'vitest';

import type { AutomationBuiltInRule, AutomationRule } from '../api';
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
  /** Each row root's opening tag, by `data-automation-rule-row`, in order (div for Group new tickets, button for rules). */
  const rowTags = (markup: string) =>
    [...markup.matchAll(/<(?:div|button) [^>]*data-automation-rule-row="([^"]+)"[^>]*>/g)].map(
      (match) => [match[1], match[0]] as const,
    );
  /** One row's markup, from its root to the next row. */
  const rowMarkup = (markup: string, id: string) => {
    const start = markup.indexOf(`data-automation-rule-row="${id}"`),
      next = markup.indexOf('data-automation-rule-row="', start + 1);
    return markup.slice(start, next < 0 ? undefined : next);
  };

  it('lists Group new tickets with its Switch, then each rule as a selectable row with its hint and state (HS2-549969)', () => {
    const markup = String(AutomationSettings({ rules, commands, builtIn }));
    expect(rowTags(markup).map(([id]) => id)).toEqual(['group-new-tickets', 'ux-a1b2', 'bugs-c3d4']);
    expect(markup).toContain('Group new tickets');
    expect(markup).toContain('data-action="toggle-auto-group-new-tickets"');
    expect(markup).toContain('When tag:ux-review · Then start “Process UX review intake” in the background');
    expect(markup).toContain('When any ticket is created · Then start an AI session in the background');
    // HS2-549969: rule rows hold no Switch and no "…" menu; their verbs are in the selection menu.
    expect(markup).not.toContain('Rule Actions');
    expect(markup).not.toContain('toggle-automation-rule');
    for (const id of ['ux-a1b2', 'bugs-c3d4']) expect(rowMarkup(markup, id)).not.toContain('data-component="switch"');
    expect(rowMarkup(markup, 'group-new-tickets')).toContain('data-component="switch"');
    for (const [id, tag] of rowTags(markup).slice(1)) {
      expect(tag).toContain('data-action="select-settings-item"');
      expect(tag).toContain('data-settings-selectable="true"');
      expect(tag).toContain('data-settings-page="automation"');
      expect(tag).toContain(`data-settings-item-id="rule:${id}"`);
      expect(tag).toContain('aria-pressed="false"');
    }
    // The on/off state is a Badge in the row: On for an enabled rule, Off for a disabled one.
    expect(rowMarkup(markup, 'ux-a1b2')).toMatch(/data-component="badge"[^>]*>\s*On\s*</);
    expect(rowMarkup(markup, 'bugs-c3d4')).toMatch(/data-component="badge"[^>]*>\s*Off\s*</);
    expect(rowTags(markup)[1]?.[1]).toContain('data-automation-enabled="true"');
    expect(rowTags(markup)[2]?.[1]).toContain('data-automation-enabled="false"');
    // The Group new tickets row is a setting, not selectable.
    expect(rowTags(markup)[0]?.[1]).not.toContain('data-settings-selectable');
    expect(markup).not.toContain('Run on Existing Tickets');
  });

  it('marks the selected rows pressed and opens the selection menu only for a selection', () => {
    const markup = String(AutomationSettings({ rules, commands, builtIn, selectedIds: ['rule:bugs-c3d4'] }));
    expect(rowTags(markup)[2]?.[1]).toContain('aria-pressed="true"');
    expect(rowTags(markup)[1]?.[1]).toContain('aria-pressed="false"');
    expect(markup).not.toContain('data-automation-settings-menu');
    const open = String(
      AutomationSettings({ rules, commands, builtIn, selectedIds: ['rule:bugs-c3d4'], menu: { x: 10, y: 20 } }),
    );
    expect(open).toContain('data-automation-settings-menu');
    expect(open).toContain('Actions for Triage incoming bugs');
    // A stale selection of a rule no longer listed opens nothing.
    expect(
      String(AutomationSettings({ rules, commands, selectedIds: ['rule:gone'], menu: { x: 0, y: 0 } })),
    ).not.toContain('data-automation-settings-menu');
  });

  it('gives every rule its own row of a Kerf grouped List, so separators and the row inset divide them (HS2-ZTCBEY, HS2-5F2DF7)', () => {
    const markup = String(AutomationSettings({ rules, commands, builtIn }));
    const list = /<div [^>]*data-automation-rules[^>]*>/.exec(markup)?.[0];
    expect(list).toContain('data-presentation="grouped"');
    expect(list).toContain('aria-label="Automation Rules"');
    const rows = rowTags(markup);
    expect(rows.map(([id]) => id)).toEqual(['group-new-tickets', 'ux-a1b2', 'bugs-c3d4']);
    for (const [, row] of rows) expect(row).toContain('data-component="list-item"');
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

  const builtInRules: AutomationBuiltInRule[] = [
    {
      id: 'built-in-choose-milestone',
      name: 'Choose a milestone',
      then: 'choose an open milestone whose goals fit',
      when: 'NOT has:milestone',
      instructions: 'Set it.',
      enabled: true,
    },
    {
      id: 'built-in-investigate',
      name: 'Investigate right away',
      then: 'do the investigation and file follow-up tickets',
      caution: 'This does the actual work, so it costs more than the other rules.',
      when: 'category:investigation',
      instructions: 'Investigate.',
      enabled: false,
    },
  ];

  it('lists the built-in rules after Group new tickets and before the project rules (HS2-FK6PBA)', () => {
    const markup = String(AutomationSettings({ rules, commands, builtIn, builtInRules }));
    const rows = rowTags(markup);
    expect(rows.map(([id]) => id)).toEqual([
      'group-new-tickets',
      'built-in-choose-milestone',
      'built-in-investigate',
      'ux-a1b2',
      'bugs-c3d4',
    ]);
    // Built-ins are not reordered: only the project's rules drag, reporting their own ids.
    const draggable = rows.filter(([, row]) => row.includes('draggable="true"')).map(([id]) => id);
    expect(draggable).toEqual(['ux-a1b2', 'bugs-c3d4']);
    expect(rows[3]?.[1]).toContain('data-item-id="ux-a1b2"');
    expect(rows[1]?.[1]).toContain('data-settings-item-id="built-in:built-in-choose-milestone"');
    expect(markup).toContain('When NOT has:milestone · Then choose an open milestone whose goals fit');
    expect(markup).toContain('This does the actual work, so it costs more than the other rules.');
    expect(rowMarkup(markup, 'built-in-choose-milestone')).toMatch(/data-component="badge"[^>]*>\s*On\s*</);
    expect(rowMarkup(markup, 'built-in-investigate')).toMatch(/data-component="badge"[^>]*>\s*Off\s*</);
    // The built-ins alone still show the list, without the grouping feature.
    expect(String(AutomationSettings({ rules: [], builtInRules }))).toContain('data-automation-rules');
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
