import { afterEach, describe, expect, it, vi } from 'vitest';

import { type AiBackupProvidersBindings, wireAiBackupProviders } from './ai-backup-providers-interactions';
import { AiToolSettings } from './ai-tool-settings';

const tool = (id: string, display_name: string) => ({
  id,
  display_name,
  models: [{ id: 'm', label: 'M', effort_levels: ['low'] }],
  default_model: 'm',
  default_effort: 'low',
});
const tools = [tool('claude', 'Claude'), tool('codex', 'Codex'), tool('gemini', 'Gemini'), tool('qwen', 'Qwen')];

function mount(fallback_tools: string[], addBackupDialog?: { choice: string }) {
  const root = document.createElement('div');
  root.innerHTML = String(AiToolSettings({ tools, selection: { tool: 'claude', fallback_tools }, addBackupDialog }));
  document.body.replaceChildren(root);
  const bindings = {
    openAddDialog: vi.fn(),
    choose: vi.fn(),
    add: vi.fn(),
    closeAddDialog: vi.fn(),
    remove: vi.fn(),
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
  it('opens Add Backup Provider from the header "+", chooses, adds, and cancels', () => {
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

  it('removes a backup through its row menu, and the row activation opens that menu', () => {
    const { root, bindings, dispose } = mount(['codex', 'gemini']);
    click(root.querySelector('[data-action="remove-ai-backup"][data-tool="gemini"]'));
    expect(bindings.remove).toHaveBeenCalledWith('gemini');
    const row = root.querySelector('[data-ai-backup="codex"]')!,
      trigger = row.querySelector<HTMLElement>('[aria-haspopup="menu"]');
    expect(trigger).not.toBeNull();
    const opened = vi.fn();
    trigger!.addEventListener('click', opened);
    click(row.querySelector('[data-action="open-ai-backup-menu"]'));
    expect(opened).toHaveBeenCalledOnce();
    dispose();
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
