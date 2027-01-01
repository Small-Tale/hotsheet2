import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import type { CommandDefinition } from '../api';
import { defined } from '../test-defined';
import { CommandNavigation } from './command-navigation';
import { COMMAND_EDITOR_DIALOG_ID, CommandSettingsEditor } from './command-settings-editor';

const css = readFileSync(new URL('./command-settings-editor.css', import.meta.url), 'utf8');

describe('CommandSettingsEditor', () => {
  it('uses the same command order as the sidebar for mixed stored group order (HS2-K1PXHX)', () => {
    const stored: CommandDefinition[] = [
      { id: 'check', title: 'Run checks', kind: 'shell', command: 'check', group: 'Quality' },
      { id: 'build', title: 'Run build', kind: 'shell', command: 'build', group: 'Release' },
      { id: 'cleanup', title: 'Run cleanup', kind: 'shell', command: 'cleanup' },
      { id: 'report', title: 'Run report', kind: 'shell', command: 'report', group: ' Quality ' },
    ];
    for (const [commands, expected] of [
      [stored, ['cleanup', 'check', 'report', 'build']],
      [
        [defined(stored[1]), defined(stored[3]), defined(stored[2]), defined(stored[0])],
        ['cleanup', 'build', 'report', 'check'],
      ],
    ] as const) {
      const editor = String(CommandSettingsEditor({ commands: [...commands] })),
        sidebar = String(
          CommandNavigation({
            label: 'Project Commands',
            expanded: true,
            commands: commands.map(({ id, title, group }) => ({ id, label: title, group, color: '', icon: '' })),
          }),
        );
      for (const [markup, attribute] of [
        [editor, 'data-command-id'],
        [sidebar, 'data-item-id'],
      ]) {
        const offsets = expected.map((id) => defined(markup).indexOf(`${attribute}="${id}"`));
        expect(offsets.every((offset) => offset >= 0)).toBe(true);
        expect(offsets).toEqual([...offsets].sort((a, b) => a - b));
      }
    }
  });

  it('puts the description, group headers, and row grips on one text edge (HS2-1711Z5)', () => {
    // Rows are Kerf ListActionRows that own their item geometry; no app row rule remains (HS2-7BBRJT).
    expect(css).not.toMatch(/\.command-settings-editor__row[ ,:[{]/);
    const markup = String(
      CommandSettingsEditor({
        commands: [{ id: 'a', title: 'Lint', group: 'Quality', kind: 'shell', command: 'npm run lint' }],
      }),
    );
    expect(markup.match(/<p[^>]*>\s*Create the buttons/)?.[0]).not.toContain('data-flush');
    expect(markup).not.toContain('data-text-insets');
  });
  it('uses the kerf semantic spacing scale for app-owned separation (HS2-4Y6SM9)', () => {
    expect(css).not.toContain('--wa-space-');
    expect(css).toContainSource('gap:var(--kui-space-l)');
    expect(css).toContainSource('gap:var(--kui-space-none)');
  });
  it('renders draggable grouped rows, selectable with no row "…", arrows or Save button (HS2-D9JBXT, HS2-8VAEM7)', () => {
    const markup = String(
      CommandSettingsEditor({
        commands: [
          { id: 'a', title: 'Run tests', kind: 'shell', command: 'npm test', group: 'Quality' },
          { id: 'b', title: 'Build', kind: 'program', program: 'npm', args: ['run', 'build'], group: 'Quality' },
        ],
      }),
    );
    expect(markup).toContain('data-component="command-settings-editor"');
    // Rows are draggable and carry their id; the group header renders once.
    expect(markup).toMatch(
      /data-component="list-item"[^>]*data-command-id="a"|data-command-id="a"[^>]*data-component="list-item"/,
    );
    expect(markup).toMatch(
      /class="[^"]*command-settings-editor__row[^"]*"[^>]*draggable="true"|draggable="true"[^>]*class="[^"]*command-settings-editor__row/,
    );
    expect(markup).toMatch(/data-component="list-header"[^]*Quality/);
    // HS2-8VAEM7: rows join the shared settings selection; the actions live in its selection menu, not in a
    // per-row "…" or inline arrow/delete icons.
    expect(markup).not.toContain('Actions for Run tests');
    expect(markup).not.toContain('data-action="edit-command-setting"');
    expect(markup.match(/data-settings-page="commands"/g)).toHaveLength(2);
    expect(markup.match(/data-action="select-settings-item"/g)).toHaveLength(2);
    expect(markup).not.toContain('data-action="move-command-setting"');
    // Add group… / Add command… live in the workspace toolbar (HS2-YKB7HS); the list autosaves
    // (no explicit Save button).
    expect(markup).not.toContain('data-action="add-command-group"');
    expect(markup).not.toContain('data-action="add-command-setting"');
    expect(markup).not.toContain('data-action="save-command-settings"');
    expect(markup).toContain('save automatically');
    // The workspace toolbar titles the page, so no in-page "Custom commands" heading repeats it
    // (HS2-QEQ1YB).
    expect(markup).not.toContain('aria-level="2"');
    expect(markup).not.toContain('command-settings-editor__heading');
    expect(css).not.toContain('__heading');
    expect(css).not.toContain('@container');
  });

  it('marks the multi-selected rows as selected for drag-together reordering (HS2-VJYQHG)', () => {
    const markup = String(
      CommandSettingsEditor({
        commands: [
          { id: 'a', title: 'A', kind: 'shell', command: 'x' },
          { id: 'b', title: 'B', kind: 'shell', command: 'y' },
          { id: 'c', title: 'C', kind: 'shell', command: 'z' },
        ],
        selectedIds: ['a', 'c'],
      }),
    );
    // Each selected row, a Kerf ListItem button, is pressed (HS2-7BBRJT, HS2-8VAEM7).
    const row = (id: string) => new RegExp(`<button[^>]*data-command-id="${id}"[^>]*>`).exec(markup)?.[0] ?? '';
    const pressed = (id: string) => row(id).includes('aria-pressed="true"');
    expect(pressed('a')).toBe(true);
    expect(pressed('c')).toBe(true);
    expect(pressed('b')).toBe(false);
    expect(markup).toContain('aria-multiselectable="true"');
  });

  it('renders an empty added group with a droppable area and a delete button (HS2-D9JBXT)', () => {
    const markup = String(
      CommandSettingsEditor({
        commands: [{ id: 'a', title: 'A', kind: 'shell', command: 'x' }],
        extraGroups: ['Ideas'],
      }),
    );
    // The empty group's header is a Kerf ListHeader whose logical-end action deletes it (HS2-7BBRJT).
    expect(markup).toMatch(/data-component="list-header"[^]*Ideas/);
    expect(markup).toMatch(/<button[^>]*data-action="delete-command-group"[^>]*>/);
    expect(markup).toMatch(/data-group="Ideas"/);
    expect(markup).toContain('aria-label="Delete empty group Ideas"');
    expect(markup).toContain('Drag commands here');
    // Ungrouped command 'a' has a drop container keyed to the blank group.
    expect(markup).toContain('data-command-group-drop=""');
  });

  it('renders each row icon in a Kerf filled color tile, neutral for a transparent command (HS2-RDX8ZY)', () => {
    const markup = String(
      CommandSettingsEditor({
        commands: [
          { id: 'c', title: 'Verify', kind: 'shell' as const, command: 'npm test', color: '#22c55e', icon: 'test' },
          { id: 't', title: 'Plain', kind: 'shell' as const, command: 'true', color: 'transparent', icon: 'test' },
        ],
      }),
    );
    expect(markup).toContain('data-icon-tile');
    expect(markup).toMatch(/icon-tile-fill:\s*#22c55e/);
    expect(markup).toContain('data-icon-tile-tone="neutral"');
  });

  it('opens a details dialog only for the edited command, marking its row', () => {
    const props = {
      commands: [
        { id: 'c', title: 'Verify', kind: 'shell' as const, command: 'npm test', color: '#22c55e', icon: 'test' },
      ],
    };
    const closed = String(CommandSettingsEditor(props));
    expect(closed).toContain(`id="${COMMAND_EDITOR_DIALOG_ID}"`);
    // A second editor on one page names its own dialog (HS2-CP5F46).
    const second = String(CommandSettingsEditor({ ...props, dialogId: 'command-editor-dialog-second' }));
    expect(second).toContain('id="command-editor-dialog-second"');
    expect(second).not.toContain(`id="${COMMAND_EDITOR_DIALOG_ID}"`);
    expect(closed).not.toContain('name="command"');
    expect(closed).not.toContain('data-editing="true"');

    const open = String(CommandSettingsEditor({ ...props, editingId: 'c' }));
    expect(open).toContain('data-editing="true"');
    expect(open).toContain('Edit Command');
    expect(open).toMatch(/data-appearance="borderless"[^>]*><span class="command-settings-editor__dialog-icon"/);
    expect(css).toMatch(/\.command-settings-editor__dialog-icon\s*\{[^}]*margin-inline:\s*auto;/);
    expect(open).toContain('data-action="close-command-editor"');
    expect(open).toMatch(/data-command-id="c"[^]*name="command"/);
  });

  it('offers color swatches and a searchable Lucide icon picker reflecting the edited command values (HS2-5VSNV3)', () => {
    const markup = String(
      CommandSettingsEditor({
        commands: [{ id: 'c', title: 'Verify', kind: 'shell', command: 'npm test', color: '#22c55e', icon: 'test' }],
        editingId: 'c',
      }),
    );
    expect(markup).toContain('name="color"');
    // Kerf ChoiceChips renders the wrapping color-dot radios (KF-EJPYWD, HS2-EBY4E3).
    expect(markup).toContain('data-component="choice-chips"');
    expect(markup).toContain('data-action="select-command-color"');
    expect(markup).toMatch(/value="#22c55e"[^>]*checked|checked[^>]*value="#22c55e"/);
    // The icon field is the reusable searchable picker, not a fixed radio grid.
    expect(markup).toContain('data-component="lucide-icon-picker"');
    expect(markup).toContain('name="command-icon-search"');
    expect(markup).toContain('data-action="select-command-icon"');
    // Legacy alias `test` resolves to the Lucide id `test-tube-2` and shows as selected.
    expect(markup).toMatch(/type="radio" name="command-icon-choice" value="test-tube-2"[^>]*checked/);
    expect(markup).not.toContain('name="icon"');
  });

  it('drops the identifier/group/working-directory fields and offers a Transparent color (HS2-ZQWQCM)', () => {
    const markup = String(
      CommandSettingsEditor({
        commands: [{ id: 'c', title: 'Verify', kind: 'shell', command: 'npm test' }],
        editingId: 'c',
      }),
    );
    expect(markup).not.toContain('name="id"');
    expect(markup).not.toContain('name="group"');
    expect(markup).not.toContain('name="cwd"');
    expect(markup).toMatch(/name="color"[^>]*value="transparent"/);
    expect(markup).toContain('Transparent');
    // An uncolored command selects Transparent by default.
    expect(markup).toMatch(/name="color"[^>]*value="transparent"[^>]*checked/);
  });
  it('shows type-specific shell and AI fields in the dialog', () => {
    expect(
      String(
        CommandSettingsEditor({
          commands: [{ id: 'shell', title: 'Shell', kind: 'shell', command: 'npm test' }],
          editingId: 'shell',
        }),
      ),
    ).toContain('name="command"');
    const tools = [
      {
        id: 'codex',
        display_name: 'Codex',
        models: [{ id: 'gpt-6', label: 'GPT-6', effort_levels: ['low', 'high'] }],
        default_model: 'gpt-6',
        default_effort: 'low',
        actions: [],
      },
      {
        id: 'claude',
        display_name: 'Claude',
        models: [{ id: 'sonnet', label: 'Sonnet', effort_levels: ['medium', 'high'] }],
        default_model: 'sonnet',
        default_effort: 'medium',
        actions: [],
      },
    ];
    const inherited = String(
      CommandSettingsEditor({
        commands: [{ id: 'review', title: 'Review', kind: 'ai', prompt: 'Review this' }],
        editingId: 'review',
        aiTools: tools,
        aiDefaults: { tool: 'codex', model: 'gpt-6', effort: 'high' },
      }),
    );
    // The menu trigger's visible summary text (Kerf PopupMenu `text`).
    expect(inherited).toContain('<span class="kui-popup-menu__text">Project Default</span>');
    expect(inherited).toContain('data-action="select-command-ai-default"');
    const ai = String(
      CommandSettingsEditor({
        commands: [
          {
            id: 'review',
            title: 'Review',
            kind: 'ai',
            prompt: 'Review this',
            tool: 'claude',
            model: 'sonnet',
            effort: 'high',
          },
        ],
        editingId: 'review',
        aiTools: tools,
        aiDefaults: { tool: 'codex' },
      }),
    );
    expect(ai).toContain('name="prompt"');
    expect(ai).toContain('<span class="kui-popup-menu__text">Claude · Sonnet · high</span>');
    expect(ai).toContain('data-action="select-command-ai-tool"');
    expect(ai).toContain('data-action="select-command-ai-model"');
    expect(ai).toContain('data-action="select-command-ai-effort"');
    expect(ai).toContain('data-action="open-command-manual-model"');
    expect(ai).not.toContain('name="tool"');
    expect(ai).not.toContain('name="program"');
  });

  it('composes the edit fields from Web Awesome inputs and Kerf Select, Grid, and List (HS2-WNXRG3)', () => {
    const program = String(
      CommandSettingsEditor({
        commands: [{ id: 'p', title: 'Build', kind: 'program', program: 'npm', args: ['run', 'build'] }],
        editingId: 'p',
      }),
    );
    expect(program).toMatch(/<label[^>]*data-command-field=""[^>]*><span[^>]*>Button Label/);
    expect(program).toMatch(/<input[^>]*name="title"[^>]*value="Build"/);
    expect(program).toMatch(/<input[^>]*name="program"/);
    expect(program).toMatch(/<textarea[^>]*name="args"[^>]*aria-description="One exact argument per line\."/);
    expect(program).toMatch(/<input[^>]*name="confirmation"/);
    expect(program).toMatch(/<kui-select[^>]*name="kind"/);
    expect(program).toContain('data-component="grid"');
    // Kerf TextField owns native command inputs and textareas; ChoiceChips owns the color radios.
    const nativeFields = [...program.matchAll(/<(input|textarea|select)[\s>][^>]*/g)]
      .map((match) => match[0])
      .filter((field) => !field.includes('type="radio"'));
    expect(nativeFields.some((field) => field.includes('name="title"'))).toBe(true);
    expect(nativeFields.some((field) => field.includes('name="args"'))).toBe(true);
    for (const removed of ['__control', '__field', '__hint', '__grid', '__wide'])
      expect(css).not.toContain(`.command-settings-editor${removed}`);
    expect(css).not.toContain('@media (max-width');
    const shell = String(
      CommandSettingsEditor({
        commands: [{ id: 's', title: 'Test', kind: 'shell', command: 'npm test' }],
        editingId: 's',
      }),
    );
    expect(shell).toMatch(/<textarea[^>]*name="command"[^>]*aria-description="Runs in the project root/);
  });

  it('composes Kerf PopoverDialogSurface instead of app popover chrome (HS2-T1MVPV, HS2-D9JBXT)', () => {
    // Kerf lays the surface out only while open, so the closed dialog stays UA-hidden; the app styles only
    // its own content stack, never the popover root.
    const markup = String(CommandSettingsEditor({ commands: [] }));
    expect(markup).toMatch(
      /<section[^>]*id="command-editor-dialog"[^>]*data-component="popover-dialog-surface"[^>]*popover="auto"[^>]*role="dialog"[^>]*aria-label="Edit Command"/,
    );
    expect(markup).toContain('data-command-editor-dialog="true"');
    expect(markup).not.toContain('dialog-surface command-settings-editor__dialog');
    expect(css).not.toMatch(/\.command-settings-editor__dialog(\s|:|\{)/);
    expect(css).toMatch(/\.command-settings-editor__dialog-content\s*\{[^}]*grid-template-rows: auto minmax\(0, 1fr\)/);
  });
  it('provides a useful empty state pointing at the toolbar Add command… action', () => {
    const markup = String(CommandSettingsEditor({ commands: [] }));
    expect(markup).toContain('No custom commands yet');
    expect(markup).not.toContain('data-action="save-command-settings"');
  });
  it('shows a busy loading state, never the empty state, before the first read lands (HS2-BZKTDC)', () => {
    const markup = String(CommandSettingsEditor({ commands: [], loadState: 'loading' }));
    expect(markup).toContain('data-load-state="loading"');
    expect(markup).toMatch(
      /data-component="empty-state"[^>]*aria-busy="true"|aria-busy="true"[^>]*data-component="empty-state"/,
    );
    expect(markup).toContain('Loading Commands');
    expect(markup).not.toContain('No custom commands yet');
    expect(markup).not.toContain('data-action="retry-command-settings-load"');
  });
  it('shows a danger banner with Retry when the first read failed (HS2-BZKTDC)', () => {
    const markup = String(CommandSettingsEditor({ commands: [], loadState: 'failed', loadError: 'offline' }));
    expect(markup).toContain('data-load-state="failed"');
    expect(markup).toMatch(/data-component="state-banner"/);
    expect(markup).toContain('data-tone="danger"');
    expect(markup).toContain('Commands could not be loaded.');
    expect(markup).toContain('offline');
    expect(markup).toContain('data-action="retry-command-settings-load"');
    expect(markup).not.toContain('No custom commands yet');
    // Without a reason the banner still explains the failure.
    expect(String(CommandSettingsEditor({ commands: [], loadState: 'failed' }))).toContain(
      "could not read this project's command settings",
    );
  });
  it('renders loaded commands once ready, the default for existing callers (HS2-BZKTDC)', () => {
    const markup = String(CommandSettingsEditor({ commands: [{ id: 'one', title: 'One', command: 'echo' }] }));
    expect(markup).toContain('data-load-state="ready"');
    expect(markup).toContain('aria-label="Custom commands"');
    expect(markup).not.toContain('Loading Commands');
  });
  it('edits an AI command run action, defaulting to the legacy click (HS2-17Y2EC)', () => {
    const legacy = String(
      CommandSettingsEditor({
        commands: [{ id: 'r', title: 'Review', kind: 'ai', prompt: 'Review it' }],
        editingId: 'r',
      }),
    );
    expect(legacy).toMatch(/<kui-select[^>]*name="action"/);
    expect(legacy).toContain('Create Ticket and Notify an Idle AI Session');
    expect(legacy).toContain('Auto-Start in a New AI Session');
    expect(legacy).toContain('Schedules use it unless they override it.');
    const explicit = String(
      CommandSettingsEditor({
        commands: [{ id: 'r', title: 'Review', kind: 'ai', prompt: 'Review it', action: 'new_ai_session' }],
        editingId: 'r',
      }),
    );
    expect(explicit.match(/<kui-select[^>]*name="action"[^>]*>/)?.[0]).toMatch(/new_ai_session/);
    // Program and shell commands have no run action.
    const shell = String(
      CommandSettingsEditor({
        commands: [{ id: 's', title: 'Lint', kind: 'shell', command: 'npm run lint' }],
        editingId: 's',
      }),
    );
    expect(shell).not.toMatch(/<kui-select[^>]*name="action"/);
  });
  it('gives the Schedule… menu item a calendar-clock Lucide icon beside Edit and Delete (HS2-W3ZXHK)', () => {
    const markup = String(
      CommandSettingsEditor({
        commands: [{ id: 'r', title: 'Review', kind: 'ai', prompt: 'Review it' }],
        scheduleDialog: {},
        selectedIds: ['r'],
        menu: { x: 0, y: 0 },
      }),
    );
    const item = markup.match(/<[^>]*data-action="open-command-schedule"[^]*?Schedule…/)?.[0] ?? '';
    expect(item).toContain('data-lucide="calendar-clock"');
    expect(markup).toContain('data-lucide="pencil"');
    expect(markup).toContain('data-lucide="trash-2"');
  });
  it('edits whether a scheduled AI command stays in the sidebar, off by default (HS2-MA31ZN)', () => {
    const render = (command: Record<string, unknown>) =>
      String(
        CommandSettingsEditor({
          commands: [{ id: 'r', title: 'Review', kind: 'ai', prompt: 'Review it', ...command }],
          editingId: 'r',
        }),
      );
    const off = render({});
    const toggle = off.match(/<input[^>]*name="show_when_scheduled"[^>]*>/)?.[0] ?? '';
    expect(toggle).toContain('role="switch"');
    expect(toggle).toContain('data-action="toggle-command-show-when-scheduled"');
    expect(toggle).not.toMatch(/\schecked/);
    expect(off).toContain('Show in sidebar while scheduled');
    expect(off).toContain('runs it once now');
    expect(render({ show_when_scheduled: true }).match(/<input[^>]*name="show_when_scheduled"[^>]*>/)?.[0]).toMatch(
      /\schecked/,
    );
    const shell = String(
      CommandSettingsEditor({
        commands: [{ id: 's', title: 'Lint', kind: 'shell', command: 'npm run lint' }],
        editingId: 's',
      }),
    );
    expect(shell).not.toContain('name="show_when_scheduled"');
  });
  it('edits an AI command auto-cleanup, defaulting to None (HS2-27C161)', () => {
    const render = (command: Record<string, unknown>) =>
      String(
        CommandSettingsEditor({
          commands: [{ id: 'r', title: 'Review', kind: 'ai', prompt: 'Review it', ...command }],
          editingId: 'r',
        }),
      );
    const none = render({});
    const select = none.match(/<kui-select[^>]*name="cleanup"[^>]*>/)?.[0] ?? '';
    expect(select).toMatch(/value="none"/);
    expect(none).toContain('Auto-Cleanup');
    for (const label of ['None', 'Archive', 'Delete']) expect(none).toContain(`>${label}<`);
    expect(none).toContain('completed or verified, archive it or move it to Trash');
    expect(render({ cleanup: 'delete' }).match(/<kui-select[^>]*name="cleanup"[^>]*>/)?.[0]).toMatch(/value="delete"/);
    const shell = String(
      CommandSettingsEditor({
        commands: [{ id: 's', title: 'Lint', kind: 'shell', command: 'npm run lint' }],
        editingId: 's',
      }),
    );
    expect(shell).not.toContain('name="cleanup"');
  });
});

describe('HS2-8VAEM7 Commands selection menu', () => {
  const commands = [
    { id: 'a', title: 'Run tests', kind: 'shell' as const, command: 'npm test' },
    { id: 'b', title: 'Review', kind: 'ai' as const, prompt: 'Review it' },
    { id: 'c', title: '', kind: 'shell' as const, command: 'x' },
  ];
  const render = (props: Partial<Parameters<typeof CommandSettingsEditor>[0]>) =>
    String(CommandSettingsEditor({ commands, ...props }));

  it('opens only while a listed command is selected', () => {
    expect(render({ selectedIds: ['a'] })).not.toContain('data-command-settings-menu');
    expect(render({ selectedIds: ['gone'], menu: { x: 0, y: 0 } })).not.toContain('data-command-settings-menu');
    expect(render({ selectedIds: ['a'], menu: { x: 0, y: 0 } })).toContain('data-command-settings-menu');
  });

  it('holds Edit and Delete for one command, and Schedule… for any command kind with scheduling (HS2-8J7ZRF)', () => {
    const shell = render({ selectedIds: ['a'], menu: { x: 0, y: 0 }, scheduleDialog: {} });
    expect(shell).toContain('Actions for Run tests');
    expect(shell).toContain('data-action="edit-command-setting"');
    expect(shell).toContain('data-command-ids="[&quot;a&quot;]"');
    expect(shell).toContain('data-action="open-command-schedule"');
    expect(render({ selectedIds: ['a'], menu: { x: 0, y: 0 } })).not.toContain('data-action="open-command-schedule"');
    const ai = render({ selectedIds: ['b'], menu: { x: 0, y: 0 } });
    expect(ai).not.toContain('data-action="open-command-schedule"');
    expect(render({ selectedIds: ['b'], menu: { x: 0, y: 0 }, scheduleDialog: {} })).toContain('Schedule…');
    expect(render({ selectedIds: ['c'], menu: { x: 0, y: 0 } })).toContain('Actions for Untitled command');
  });

  it('holds Delete N Commands for several', () => {
    const several = render({ selectedIds: ['a', 'c'], menu: { x: 0, y: 0 } });
    expect(several).toContain('Actions for 2 Selected Commands');
    expect(several).toContain('Delete 2 Commands');
    expect(several).toContain('data-command-ids="[&quot;a&quot;,&quot;c&quot;]"');
    expect(several).not.toContain('data-action="edit-command-setting"');
  });
});
