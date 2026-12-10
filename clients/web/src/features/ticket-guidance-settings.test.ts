import { describe, expect, it, vi } from 'vitest';

import type { SettingProvenance, SettingScope } from '../api';
import type { TicketGuidanceEntry } from '../ticket-guidance';
import { createTicketGuidanceSettings } from './ticket-guidance-settings';

const CATEGORIES = [
  { value: 'task', label: 'Task' },
  { value: 'bug', label: 'Bug' },
];
const BUILT_IN: TicketGuidanceEntry[] = [
  { type: 'category', key: 'task', text: 'built-in task' },
  { type: 'category', key: 'bug', text: 'built-in bug' },
];
type Layers = Record<SettingScope, TicketGuidanceEntry[] | null>;

/** An in-memory registry server that records each write, like the HS2-Y3D3SW routes. */
function fakeServer(initial: Partial<Layers> = {}) {
  let layers: Layers = { global: null, shared: null, local: null, ...initial };
  const writes: string[] = [];
  const read = (): SettingProvenance => {
    const source = (['local', 'shared', 'global'] as const).find((scope) => layers[scope] !== null) ?? null;
    return {
      key: 'auto_context',
      scopes: ['global', 'shared', 'local'],
      default_scope: 'shared',
      effective: source ? layers[source] : null,
      source,
      layers: { ...layers },
      built_in: BUILT_IN,
    };
  };
  const client = {
    settingsProvenance: vi.fn(() => Promise.resolve([read()])),
    saveSettingScope: vi.fn((_id: string, _key: string, scope: SettingScope, value: unknown) => {
      writes.push(`set ${scope}`);
      layers = { ...layers, [scope]: value as TicketGuidanceEntry[] };
      return Promise.resolve(read());
    }),
    resetSettingScope: vi.fn((_id: string, _key: string, scope: SettingScope) => {
      writes.push(`unset ${scope}`);
      layers = { ...layers, [scope]: null };
      return Promise.resolve(read());
    }),
  };
  return {
    client,
    writes,
    layers: () => layers,
    change: (next: Partial<Layers>) => {
      layers = { ...layers, ...next };
    },
  };
}

function setup(initial: Partial<Layers> = {}, confirmed = true) {
  const server = fakeServer(initial);
  const sharedWrite = vi.fn();
  const confirm = vi.fn(() => Promise.resolve(confirmed));
  const controller = createTicketGuidanceSettings({
    client: (projectId) => (projectId === 'p' ? server.client : undefined),
    categories: () => CATEGORIES,
    machine: () => 'studio-mac',
    confirm,
    sharedWrite,
  });
  return { server, controller, sharedWrite, confirm };
}

const form = (fields: Record<string, string>) => {
  const data = new FormData();
  for (const [name, value] of Object.entries(fields)) data.set(name, value);
  return data;
};

describe('Ticket guidance settings controller (HS2-6HNKGA)', () => {
  it('reads the rows, ignores a project that is not open, and reports a failed read', async () => {
    const { controller, server } = setup({ shared: [{ type: 'tag', key: 'ux', text: 'review' }] });
    expect(controller.rows('p')).toBeUndefined();
    await controller.refresh('p');
    expect(controller.rows('p')?.tags.map((row) => row.key)).toEqual(['ux']);
    await controller.refresh('other');
    expect(controller.view('other')).toEqual({});
    server.client.settingsProvenance.mockRejectedValueOnce(new Error('offline'));
    await controller.refresh('p');
    expect(controller.view('p')).toMatchObject({ error: 'offline', failed: 'read' });
    expect(controller.rows('p')?.tags).toHaveLength(1);
  });

  it('edits a built-in category: the dialog writes only on Save, to Shared, and toasts', async () => {
    const { controller, server, sharedWrite } = setup();
    await controller.refresh('p');
    controller.edit('p', 'category', 'bug');
    expect(controller.dialog.value).toMatchObject({
      label: 'Bug',
      draft: { text: 'built-in bug', scope: 'shared' },
      builtIn: 'built-in bug',
    });
    expect(controller.dialog.value?.resetTo).toBeUndefined();
    // Typing only changes the draft.
    controller.changeDraft(form({ 'ticket-guidance-text': 'typed', 'ticket-guidance-scope': 'shared' }));
    expect(server.writes).toEqual([]);
    expect(controller.dialog.value?.draft.text).toBe('typed');
    await controller.submit(form({ 'ticket-guidance-text': 'mine', 'ticket-guidance-scope': 'shared' }));
    expect(server.layers().shared).toEqual([{ type: 'category', key: 'bug', text: 'mine' }]);
    expect(controller.dialog.value).toBeUndefined();
    expect(sharedWrite).toHaveBeenCalledTimes(1);
    expect(controller.rows('p')?.categories[1]).toMatchObject({ source: 'shared', text: 'mine', overrides: 'builtin' });
  });

  it('saving what already applies writes nothing, and a local save does not toast', async () => {
    const { controller, server, sharedWrite } = setup();
    await controller.refresh('p');
    controller.edit('p', 'category', 'task');
    await controller.submit(form({ 'ticket-guidance-text': 'built-in task', 'ticket-guidance-scope': 'local' }));
    expect(server.writes).toEqual([]);
    controller.edit('p', 'category', 'task');
    await controller.submit(form({ 'ticket-guidance-text': 'here', 'ticket-guidance-scope': 'local' }));
    expect(server.writes).toEqual(['set local']);
    expect(sharedWrite).not.toHaveBeenCalled();
    // Edit again: Save To starts at the entry's own scope and offers Reset to Built-in.
    controller.edit('p', 'category', 'task');
    expect(controller.dialog.value).toMatchObject({ draft: { scope: 'local', text: 'here' }, resetTo: 'Built-in' });
    await controller.submit(form({ 'ticket-guidance-text': 'here', 'ticket-guidance-scope': 'local' }));
    expect(server.writes).toEqual(['set local']);
  });

  it('moving an edit to a wider scope removes the narrower override', async () => {
    const { controller, server } = setup({ local: [{ type: 'category', key: 'bug', text: 'local' }] });
    await controller.refresh('p');
    controller.edit('p', 'category', 'bug');
    await controller.submit(form({ 'ticket-guidance-text': 'everyone', 'ticket-guidance-scope': 'shared' }));
    expect(server.writes).toEqual(['set shared', 'unset local']);
    expect(controller.rows('p')?.categories[1]).toMatchObject({ source: 'shared', text: 'everyone' });
  });

  it('adds tag guidance, refusing a blank tag, empty guidance and a duplicate in any case', async () => {
    const { controller, server } = setup({ shared: [{ type: 'tag', key: 'security', text: 'threats' }] });
    await controller.refresh('p');
    controller.addTag('p');
    expect(controller.dialog.value).toMatchObject({ kind: 'tag', draft: { tag: '', scope: 'shared' } });
    controller.changeDraft(form({ 'ticket-guidance-tag': 'Security', 'ticket-guidance-text': '' }));
    expect(controller.dialog.value?.problem).toBe(
      'security already has guidance, shared with the project. Edit that entry instead.',
    );
    await controller.submit(form({ 'ticket-guidance-tag': 'Security', 'ticket-guidance-text': 'x' }));
    expect(controller.dialog.value?.error).toContain('already has guidance');
    await controller.submit(form({ 'ticket-guidance-tag': ' ', 'ticket-guidance-text': 'x' }));
    expect(controller.dialog.value?.error).toBe('Enter a tag.');
    await controller.submit(form({ 'ticket-guidance-tag': 'perf', 'ticket-guidance-text': ' ' }));
    expect(controller.dialog.value?.error).toBe('Enter the guidance for this tag.');
    expect(server.writes).toEqual([]);
    controller.changeDraft(form({ 'ticket-guidance-tag': 'perf', 'ticket-guidance-text': 'measure' }));
    expect(controller.dialog.value?.problem).toBeUndefined();
    await controller.submit(
      form({ 'ticket-guidance-tag': ' perf ', 'ticket-guidance-text': 'measure', 'ticket-guidance-scope': 'local' }),
    );
    expect(server.layers().local).toEqual([{ type: 'tag', key: 'perf', text: 'measure' }]);
    expect(controller.dialog.value).toBeUndefined();
  });

  it('refuses a tag another client added meanwhile, from the fresh read', async () => {
    const { controller, server } = setup();
    await controller.refresh('p');
    controller.addTag('p');
    server.change({ global: [{ type: 'tag', key: 'perf', text: 'other client' }] });
    await controller.submit(form({ 'ticket-guidance-tag': 'PERF', 'ticket-guidance-text': 'mine' }));
    expect(controller.dialog.value?.error).toContain('for all projects on studio-mac');
    expect(server.writes).toEqual([]);
  });

  it('turns off, resets and deletes from the row menu, keeping entries another client wrote', async () => {
    const { controller, server, confirm } = setup({ global: [{ type: 'tag', key: 'migration', text: 'g' }] });
    await controller.refresh('p');
    await controller.turnOff('p', 'category', 'bug');
    expect(server.layers().shared).toEqual([{ type: 'category', key: 'bug', text: '' }]);
    expect(controller.rows('p')?.categories[1]).toMatchObject({ off: true, source: 'shared' });
    // Already off: nothing more is written.
    await controller.turnOff('p', 'category', 'bug');
    expect(server.writes).toEqual(['set shared']);
    // A machine-wide tag turns off for this project only.
    await controller.turnOff('p', 'tag', 'migration');
    expect(server.layers().global).toEqual([{ type: 'tag', key: 'migration', text: 'g' }]);
    server.change({ shared: [...(server.layers().shared ?? []), { type: 'tag', key: 'ux', text: 'other' }] });
    await controller.reset('p', 'category', 'bug');
    expect(server.layers().shared).toEqual([
      { type: 'tag', key: 'migration', text: '' },
      { type: 'tag', key: 'ux', text: 'other' },
    ]);
    await controller.remove('p', 'ux');
    expect(confirm).toHaveBeenCalledWith(expect.objectContaining({ confirmLabel: 'Delete Guidance', tone: 'danger' }));
    expect(server.layers().shared).toEqual([{ type: 'tag', key: 'migration', text: '' }]);
    await controller.reset('p', 'tag', 'migration');
    expect(server.layers().shared).toBeNull();
  });

  it('keeps a declined delete, and shows a failed row write on the page', async () => {
    const { controller, server } = setup({ shared: [{ type: 'tag', key: 'ux', text: 'r' }] }, false);
    await controller.refresh('p');
    await controller.remove('p', 'ux');
    expect(server.writes).toEqual([]);
    server.client.saveSettingScope.mockRejectedValueOnce(new Error('refused'));
    await controller.turnOff('p', 'tag', 'ux');
    expect(controller.view('p')).toMatchObject({ error: 'refused', failed: 'write' });
  });

  it('keeps the dialog and draft when the server refuses a save, then Reset from the dialog closes it', async () => {
    const { controller, server } = setup({ shared: [{ type: 'category', key: 'bug', text: 'shared' }] });
    await controller.refresh('p');
    controller.edit('p', 'category', 'bug');
    expect(controller.dialog.value?.resetTo).toBe('Built-in');
    server.client.saveSettingScope.mockRejectedValueOnce(new Error('invalid'));
    await controller.submit(form({ 'ticket-guidance-text': 'kept', 'ticket-guidance-scope': 'shared' }));
    expect(controller.dialog.value).toMatchObject({ busy: false, error: 'invalid', draft: { text: 'kept' } });
    await controller.resetFromDialog();
    expect(server.layers().shared).toBeNull();
    expect(controller.dialog.value).toBeUndefined();
  });

  it('cancel closes the dialog, and clear forgets every project', async () => {
    const { controller } = setup();
    await controller.refresh('p');
    controller.addTag('p');
    controller.cancel();
    expect(controller.dialog.value).toBeUndefined();
    controller.edit('p', 'tag', 'missing');
    expect(controller.dialog.value).toBeUndefined();
    controller.addTag('p');
    controller.clear();
    expect(controller.dialog.value).toBeUndefined();
    expect(controller.view('p')).toEqual({});
  });
});
