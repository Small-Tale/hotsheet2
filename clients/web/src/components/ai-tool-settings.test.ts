import { existsSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import { defined } from '../test-defined';
import { AiToolSettings } from './ai-tool-settings';

const tools = [
  {
    id: 'claude',
    display_name: 'Claude',
    models: [
      { id: 'sonnet', label: 'Sonnet', effort_levels: ['low', 'high'] },
      { id: 'opus', label: 'Opus', effort_levels: ['high'] },
    ],
    default_model: 'sonnet',
    default_effort: 'low',
  },
  {
    id: 'codex',
    display_name: 'Codex',
    models: [{ id: 'gpt', label: 'GPT', effort_levels: ['low', 'high'] }],
    default_model: 'gpt',
    default_effort: 'high',
  },
];
/** The `value` a named Select renders with. */
const selectValue = (markup: string, name: string) =>
  new RegExp(`name="${name}"[^>]*value="([^"]*)"`).exec(markup)?.[1];

describe('AiToolSettings (HS2-SW5S13, HS2-EK24KF)', () => {
  it('HS2-EK5W6H distinguishes a failed read from an empty tool list and a refused save', () => {
    const failedRead = String(
      AiToolSettings({ tools: [], selection: { tool: '' }, readError: 'The tool list is unavailable.' }),
    );
    expect(failedRead).toContain('role="alert"');
    expect(failedRead).toContain('The tool list is unavailable.');
    expect(failedRead).not.toContain('No AI Tools Detected');
    const refusedSave = String(
      AiToolSettings({ tools, selection: { tool: 'claude' }, saveError: 'The AI defaults are locked.' }),
    );
    expect(refusedSave).toContain('The AI defaults are locked.');
    expect(refusedSave).not.toContain('role="alert"');
    expect(refusedSave).not.toContain('role="status"');
  });

  it('HS2-83KTJF renders backups as ordered, selectable list rows with no "…", Up, Down or inline add (HS2-ZXPBRX)', () => {
    const three = [...tools, { ...defined(tools[1]), id: 'gemini', display_name: 'Gemini' }];
    const markup = String(
      AiToolSettings({ tools: three, selection: { tool: 'claude', fallback_tools: ['gemini', 'codex'] } }),
    );
    expect(markup).toContain('data-list-id="ai-backup-providers"');
    // The order shown is the order tried, and each row is a draggable Kerf list action row.
    expect(markup.indexOf('data-ai-backup="gemini"')).toBeLessThan(markup.indexOf('data-ai-backup="codex"'));
    expect(
      markup.match(/data-component="list-item"[^>]*draggable="true"|draggable="true"[^>]*data-component="list-item"/g)
        ?.length ?? 0,
    ).toBe(2);
    expect(markup.match(/data-settings-page="ai"/g)).toHaveLength(2);
    expect(markup).not.toContain('Actions for Gemini');
    expect(markup).not.toContain('data-action="remove-ai-backup"');
    // HS2-ZXPBRX: the selection menu removes one backup, or several.
    const props = { tools: three, selection: { tool: 'claude', fallback_tools: ['gemini', 'codex'] } };
    const one = String(AiToolSettings({ ...props, selectedIds: ['codex'], menu: { x: 0, y: 0 } }));
    expect(one).toContain('Actions for Codex');
    expect(one).toContain('data-tools="[&quot;codex&quot;]"');
    expect(one.match(/aria-pressed="true"/g)).toHaveLength(1);
    const both = String(AiToolSettings({ ...props, selectedIds: ['codex', 'gemini'], menu: { x: 0, y: 0 } }));
    expect(both).toContain('Remove 2 Backup Providers');
    expect(both).toContain('data-tools="[&quot;gemini&quot;,&quot;codex&quot;]"');
    expect(String(AiToolSettings({ ...props, selectedIds: ['gone'], menu: { x: 0, y: 0 } }))).not.toContain(
      'data-ai-backup-menu',
    );
    for (const gone of ['move-ai-backup-up', 'move-ai-backup-down', 'name="ai-add-backup-tool"']) {
      expect(markup).not.toContain(gone);
    }
    // One backup cannot be reordered.
    const single = String(AiToolSettings({ tools, selection: { tool: 'claude', fallback_tools: ['codex'] } }));
    expect(single).not.toMatch(/draggable="true"/);
  });

  it("HS2-CKEHAW renders the add dialog while a provider is left to add; the pill is the toolbar's (HS2-ZXPBRX)", () => {
    const none = String(AiToolSettings({ tools, selection: { tool: 'claude' } }));
    expect(none).not.toContain('data-action="open-ai-backup-dialog"');
    expect(none).not.toContain('data-list-id="ai-backup-providers"');
    // The dialog is rendered closed until opened, then lists the unused providers with one chosen.
    expect(none).toMatch(
      /data-ai-backup-dialog=""[^>]*data-controlled-open="false"|data-controlled-open="false"[^>]*data-ai-backup-dialog/,
    );
    const open = String(AiToolSettings({ tools, selection: { tool: 'claude' }, addBackupDialog: { choice: 'codex' } }));
    expect(open).toMatch(/data-controlled-open="true"/);
    expect(open).toMatch(/name="ai-backup-choice"[^>]*value="codex"|value="codex"[^>]*name="ai-backup-choice"/);
    expect(open).toMatch(
      /data-action="add-ai-backup"[^>]*data-tool="codex"|data-tool="codex"[^>]*data-action="add-ai-backup"/,
    );
    // A stale choice falls back to the first unused provider.
    const stale = String(AiToolSettings({ tools, selection: { tool: 'claude' }, addBackupDialog: { choice: 'gone' } }));
    expect(stale).toMatch(
      /data-action="add-ai-backup"[^>]*data-tool="codex"|data-tool="codex"[^>]*data-action="add-ai-backup"/,
    );
    // Every installed provider already used: no dialog.
    const full = String(AiToolSettings({ tools, selection: { tool: 'claude', fallback_tools: ['codex'] } }));
    expect(full).toContain('Backup AI Providers');
    expect(full).not.toContain('data-ai-backup-dialog');
    // The header is an inline ListHeader (HS2-Z9X9YQ, KF-D9Q0QY).
    for (const markup of [none, full])
      expect(markup).toMatch(
        /<section aria-label="Backup AI Providers">[\s\S]*?data-component="list-header"[^>]*data-inline="true"|<section aria-label="Backup AI Providers">[\s\S]*?data-inline="true"[^>]*data-component="list-header"/,
      );
  });
  it('renders the default provider, then each provider with its own model, efforts, and Other', () => {
    const markup = String(
      AiToolSettings({
        tools,
        selection: { tool: 'codex', model: 'legacy model', providers: { claude: { model: 'opus', effort: 'high' } } },
      }),
    );
    expect(selectValue(markup, 'ai-default-tool')).toBe('codex');
    expect(markup).toContain('label="Default AI Provider"');
    // The default provider keeps its custom model; Claude shows its own saved choice.
    expect(selectValue(markup, 'ai-provider-model-codex')).toBe('legacy model');
    expect(selectValue(markup, 'ai-provider-model-claude')).toBe('opus');
    expect(selectValue(markup, 'ai-provider-effort-claude')).toBe('high');
    expect(markup).toMatch(/class="kui-select__option"[^>]*data-value="legacy model"/);
    expect(markup).toContain('data-ai-provider="codex" data-ai-provider-default="true"');
    expect(markup).toContain('data-ai-provider="claude" data-ai-provider-default="false"');
    expect(markup).toContain('Codex (default)');
    expect(markup).toContain('data-other-model-value="__hotsheet_other_model__"');
    expect(markup.match(/Other…/g)).toHaveLength(2);
    expect(markup).toContain("this project's AI defaults");
    // An unlisted model has no known efforts, so its effort select is disabled.
    expect(markup).toMatch(/name="ai-provider-effort-codex"[^>]*disabled/);
  });
  it('falls back to the manifest defaults for a provider without a saved choice', () => {
    const markup = String(AiToolSettings({ tools, selection: { tool: 'claude', model: 'sonnet', effort: 'high' } }));
    expect(selectValue(markup, 'ai-provider-model-claude')).toBe('sonnet');
    expect(selectValue(markup, 'ai-provider-effort-claude')).toBe('high');
    expect(selectValue(markup, 'ai-provider-model-codex')).toBe('gpt');
    expect(selectValue(markup, 'ai-provider-effort-codex')).toBe('high');
  });
  it('explains the empty detected-plugin state', () => {
    expect(String(AiToolSettings({ tools: [], selection: { tool: '' } }))).toContain('No AI Tools Detected');
  });
  it('does not carry a stale model across a replaced provider catalog', () => {
    const markup = String(
      AiToolSettings({
        tools: [
          {
            id: 'new',
            display_name: 'New',
            models: [{ id: 'new-default', label: 'New default' }],
            default_model: 'new-default',
          },
        ],
        selection: { tool: 'old', model: 'old-model' },
      }),
    );
    expect(selectValue(markup, 'ai-provider-model-new')).toBe('new-default');
    expect(markup).not.toContain('value="old-model"');
  });
  it('lays fields out with Kerf Grid and List instead of a component stylesheet (HS2-EKH9X7)', () => {
    const markup = String(AiToolSettings({ tools, selection: { tool: 'codex' } }));
    expect(markup).toContain('data-component="grid"');
    expect(markup).toContain('data-min-column-width');
    expect(existsSync(new URL('./ai-tool-settings.css', import.meta.url))).toBe(false);
  });
});

describe('AiToolSettings permission modes (HS2-NHRDMW)', () => {
  const moded = [
    {
      ...defined(tools[0]),
      permission_modes: [
        { id: 'acceptEdits', label: 'Accept edits', description: 'Edits run without asking.' },
        { id: 'bypassPermissions', label: 'Bypass permissions', warning: 'Runs everything without asking.' },
      ],
      default_permission_mode: 'acceptEdits',
    },
    defined(tools[1]),
  ];
  it('offers each declared mode, explains the selected one, and warns for a risky one', () => {
    const plain = String(AiToolSettings({ tools: moded, selection: { tool: 'claude', model: 'sonnet' } }));
    expect(selectValue(plain, 'ai-provider-permission-mode-claude')).toBe('acceptEdits');
    expect(plain).toContain('label="Chat Permissions"');
    expect(plain).toContain('Edits run without asking.');
    expect(plain).toContain('data-permission-mode="acceptEdits"');
    // A provider without declared modes has no permission field.
    expect(plain).not.toContain('ai-provider-permission-mode-codex');
    const risky = String(
      AiToolSettings({
        tools: moded,
        selection: { tool: 'claude', model: 'sonnet', permission_mode: 'bypassPermissions' },
      }),
    );
    expect(selectValue(risky, 'ai-provider-permission-mode-claude')).toBe('bypassPermissions');
    expect(risky).toContain('Warning: Runs everything without asking.');
  });
});
