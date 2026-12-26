import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  type AiBackupProvidersBindings,
  backupToolsOf,
  wireAiBackupProviders,
} from './ai-backup-providers-interactions';
import { AiToolSettings } from './ai-tool-settings';
import { TicketViewAction } from './ticket-view-action';

const tool = (id: string, display_name: string) => ({
  id,
  display_name,
  models: [{ id: 'm', label: 'M', effort_levels: ['low'] }],
  default_model: 'm',
  default_effort: 'low',
});
const tools = [tool('claude', 'Claude'), tool('codex', 'Codex'), tool('gemini', 'Gemini'), tool('qwen', 'Qwen')];

function mount(fallback_tools: string[], addBackupDialog?: { choice: string }, menuIds?: string[]) {
  const root = document.createElement('div');
  // HS2-ZXPBRX: the workspace toolbar's Add Backup Provider… pill, beside the page it opens the dialog of.
  root.innerHTML =
    String(TicketViewAction({ action: { kind: 'add-backup-provider' } })) +
    String(
      AiToolSettings({
        tools,
        selection: { tool: 'claude', fallback_tools },
        addBackupDialog,
        selectedIds: menuIds,
        menu: menuIds ? { x: 0, y: 0 } : undefined,
      }),
    );
  document.body.replaceChildren(root);
  const bindings = {
    openAddDialog: vi.fn(),
    choose: vi.fn(),
    add: vi.fn(),
    closeAddDialog: vi.fn(),
    remove: vi.fn(),
    removeMany: vi.fn(),
    place: vi.fn(),
  } satisfies AiBackupProvidersBindings;
  const dispose = wireAiBackupProviders(root, bindings);
  return { root, bindings, dispose };
}
const click = (element: Element | null) => {
  expect(element).not.toBeNull();
  (element as HTMLElement).click();
};

afterEach(() => {
  document.body.replaceChildren();
});

describe('Backup AI Providers wiring (HS2-83KTJF, HS2-CKEHAW)', () => {
  it('opens Add Backup Provider from the toolbar pill, chooses, adds, and cancels', () => {
    const { root, bindings, dispose } = mount(['codex'], { choice: 'gemini' });
    click(root.querySelector('[data-action="open-ai-backup-dialog"]'));
    expect(bindings.openAddDialog).toHaveBeenCalledOnce();
    const qwen = root.querySelector<HTMLInputElement>('input[name="ai-backup-choice"][value="qwen"]')!;
    qwen.checked = true;
    qwen.dispatchEvent(new Event('change', { bubbles: true }));
    expect(bindings.choose).toHaveBeenLastCalledWith('qwen');
    click(root.querySelector('[data-action="add-ai-backup"]'));
    expect(bindings.add).toHaveBeenLastCalledWith('gemini');
    click(root.querySelector('[data-action="close-ai-backup-dialog"]'));
    root.querySelector('[data-ai-backup-dialog]')!.dispatchEvent(new Event('kui-request-close', { bubbles: true }));
    expect(bindings.closeAddDialog).toHaveBeenCalledTimes(2);
    dispose();
    click(root.querySelector('[data-action="open-ai-backup-dialog"]'));
    expect(bindings.openAddDialog).toHaveBeenCalledOnce();
  });

  it('HS2-ZXPBRX removes one selected backup or several from the selection menu', () => {
    const one = mount(['codex', 'gemini'], undefined, ['gemini']);
    click(one.root.querySelector('[data-action="remove-ai-backup"]'));
    expect(one.bindings.remove).toHaveBeenCalledWith('gemini');
    expect(one.bindings.removeMany).not.toHaveBeenCalled();
    one.dispose();
    const two = mount(['codex', 'gemini'], undefined, ['codex', 'gemini']);
    click(two.root.querySelector('[data-action="remove-ai-backup"]'));
    expect(two.bindings.removeMany).toHaveBeenCalledWith(['codex', 'gemini']);
    expect(two.bindings.remove).not.toHaveBeenCalled();
    two.dispose();
  });

  it('HS2-ZXPBRX reads only non-empty string tool ids', () => {
    const entry = document.createElement('button');
    entry.dataset.tools = JSON.stringify(['a', 2, '', 'b']);
    expect(backupToolsOf(entry)).toEqual(['a', 'b']);
    entry.dataset.tools = 'nope';
    expect(backupToolsOf(entry)).toEqual([]);
  });

  it('reorders with Alt+Shift+Arrow through the list, again after another move', () => {
    const { root, bindings, dispose } = mount(['codex', 'gemini', 'qwen']);
    const row = (id: string) =>
      root.querySelector<HTMLElement>(
        `[data-ai-backup="${id}"] [draggable="true"], [data-ai-backup="${id}"][draggable="true"]`,
      )!;
    expect(row('qwen')).not.toBeNull();
    row('qwen').dispatchEvent(
      new KeyboardEvent('keydown', { key: 'ArrowUp', altKey: true, shiftKey: true, bubbles: true, cancelable: true }),
    );
    expect(bindings.place).toHaveBeenLastCalledWith(['qwen'], { id: 'gemini', position: 'before' });
    row('codex').dispatchEvent(
      new KeyboardEvent('keydown', { key: 'ArrowDown', altKey: true, shiftKey: true, bubbles: true, cancelable: true }),
    );
    expect(bindings.place).toHaveBeenLastCalledWith(['codex'], { id: 'gemini', position: 'after' });
    expect(bindings.place).toHaveBeenCalledTimes(2);
    dispose();
    row('qwen').dispatchEvent(
      new KeyboardEvent('keydown', { key: 'ArrowUp', altKey: true, shiftKey: true, bubbles: true, cancelable: true }),
    );
    expect(bindings.place).toHaveBeenCalledTimes(2);
  });
});
