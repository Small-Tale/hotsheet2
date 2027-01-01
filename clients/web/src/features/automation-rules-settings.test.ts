import { describe, expect, it, vi } from 'vitest';

import type { AutomationRule } from '../api';
import { AUTOMATION_RULE_DELETED, createAutomationRulesSettings } from './automation-rules-settings';

const rule = (id: string, extra: Partial<AutomationRule> = {}): AutomationRule => ({
  id,
  name: id,
  enabled: true,
  when: '',
  action: { kind: 'instructions', instructions: 'Triage.', mode: 'background' },
  ...extra,
});
const form = (entries: Record<string, string>) => {
  const data = new FormData();
  for (const [key, value] of Object.entries(entries)) data.set(key, value);
  return data;
};

function setup(initial: AutomationRule[] = [rule('a'), rule('b')]) {
  let server = initial;
  const project = { id: 'p' };
  const writes: AutomationRule[][] = [];
  const failNext: string[] = [];
  const confirm = vi.fn(() => Promise.resolve(true));
  const controller = createAutomationRulesSettings({
    project: () => project,
    read: () => Promise.resolve(server),
    write: (_project, rules) => {
      writes.push([...rules]);
      const error = failNext.shift();
      if (error) return Promise.reject(new Error(error));
      server = [...rules];
      return Promise.resolve(server);
    },
    confirm,
    random: () => 0,
  });
  return { controller, writes, failNext, confirm, server: () => server };
}

describe('Automation rules settings controller (HS2-Q60S9A)', () => {
  it('reads the list, then toggles, reorders and deletes by writing the whole list', async () => {
    const { controller, writes, confirm } = setup();
    expect(controller.view('p').rules).toBeUndefined();
    await controller.refresh();
    expect(controller.view('p').rules?.map((entry) => entry.id)).toEqual(['a', 'b']);
    await controller.setEnabled(['b'], false);
    expect(writes.at(-1)?.map((entry) => entry.enabled)).toEqual([true, false]);
    await controller.reorder(['b'], { id: 'a', position: 'before' });
    expect(controller.view('p').rules?.map((entry) => entry.id)).toEqual(['b', 'a']);
    // A drop that changes nothing writes nothing (HS2-6ZC49J).
    await controller.reorder(['b'], { id: 'a', position: 'before' });
    expect(writes).toHaveLength(2);
    await controller.remove('a');
    expect(confirm).toHaveBeenCalledWith(expect.objectContaining({ title: 'Delete “a”?', tone: 'danger' }));
    expect(controller.view('p').rules?.map((entry) => entry.id)).toEqual(['b']);
    // An unknown rule writes nothing.
    await controller.setEnabled(['missing'], true);
    expect(writes).toHaveLength(3);
  });

  it('turns several selected rules on or off in one whole-list write (HS2-549969)', async () => {
    const { controller, writes } = setup([rule('a'), rule('b', { enabled: false }), rule('c', { enabled: false })]);
    await controller.refresh();
    await controller.setEnabled(['c', 'b'], true);
    expect(writes).toHaveLength(1);
    expect(writes.at(-1)?.map((entry) => entry.enabled)).toEqual([true, true, true]);
    await controller.setEnabled(['a', 'missing'], false);
    expect(writes.at(-1)?.map((entry) => [entry.id, entry.enabled])).toEqual([
      ['a', false],
      ['b', true],
      ['c', true],
    ]);
    // Rapid Turn Off then Turn On run in order, so the last one wins.
    const off = controller.setEnabled(['b'], false),
      on = controller.setEnabled(['b'], true);
    await Promise.all([off, on]);
    expect(controller.view('p').rules?.find((entry) => entry.id === 'b')?.enabled).toBe(true);
    expect(writes).toHaveLength(4);
    // None listed: no write.
    await controller.setEnabled(['missing'], true);
    expect(writes).toHaveLength(4);
  });

  it('applies a change announced by another client, but never over its own write in progress (HS2-PV2F9H)', async () => {
    let server = [rule('a')];
    let finishWrite: (() => void) | undefined;
    const project = { id: 'p' };
    const controller = createAutomationRulesSettings({
      project: () => project,
      read: () => Promise.resolve(server),
      write: (_project, rules) =>
        new Promise((resolve) => {
          finishWrite = () => {
            server = [...rules];
            resolve(server);
          };
        }),
      confirm: () => Promise.resolve(true),
      random: () => 0,
    });
    await controller.refresh();
    // Another client adds a rule: the announced refresh shows it.
    server = [rule('a'), rule('b')];
    await controller.refresh();
    expect(controller.view('p').rules?.map((entry) => entry.id)).toEqual(['a', 'b']);
    // This client's own write is in progress when an announcement's read answers with the old list.
    const toggling = controller.setEnabled(['b'], false);
    await Promise.resolve();
    await controller.refresh();
    expect(controller.view('p').rules?.map((entry) => entry.enabled)).toEqual([true, false]);
    expect(controller.view('p').saving).toBe(true);
    finishWrite?.();
    await toggling;
    expect(controller.view('p').rules?.map((entry) => entry.enabled)).toEqual([true, false]);
    expect(controller.view('p').saving).toBeUndefined();
  });

  it('keeps the list and shows a refused list write as a write failure', async () => {
    const { controller, failNext } = setup();
    await controller.refresh();
    failNext.push('at most 20 automation rules are allowed');
    await controller.setEnabled(['a'], false);
    expect(controller.view('p')).toMatchObject({ failed: 'write', error: 'at most 20 automation rules are allowed' });
    expect(controller.view('p').rules?.[0]?.enabled).toBe(true);
    await controller.setEnabled(['a'], false);
    expect(controller.view('p').error).toBeUndefined();
  });

  it('creates a rule only on Save Changes, keeping typed fields while Then switches', async () => {
    const { controller, writes } = setup([]);
    await controller.refresh();
    controller.openNew();
    expect(controller.dialog.value).toMatchObject({ projectId: 'p' });
    expect(controller.dialog.value?.ruleId).toBeUndefined();
    controller.changeDraft(form({ 'automation-name': 'Start UX', 'automation-then': 'session' }));
    expect(controller.dialog.value?.draft).toMatchObject({ name: 'Start UX', kind: 'session', mode: 'background' });
    expect(writes).toHaveLength(0);
    // The dialog's own check refuses an incomplete draft without writing.
    await controller.submit(form({ 'automation-name': 'Start UX', 'automation-then': 'session' }));
    expect(controller.dialog.value?.error).toBe('Choose the command the session starts.');
    expect(writes).toHaveLength(0);
    await controller.submit(
      form({
        'automation-name': 'Start UX',
        'automation-when': 'tag:ux',
        'automation-then': 'session',
        'automation-command': 'cmd',
        'automation-session': 'terminal',
        'automation-ai-tool': 'claude',
      }),
    );
    expect(controller.dialog.value).toBeUndefined();
    expect(writes.at(-1)).toEqual([
      {
        id: 'start-ux-0000',
        name: 'Start UX',
        enabled: true,
        when: 'tag:ux',
        action: { kind: 'session', command_id: 'cmd', mode: 'terminal' },
        ai_tool: 'claude',
      },
    ]);
  });

  it('shows the server refusal in the dialog and keeps the fields and the saved list', async () => {
    const { controller, failNext } = setup();
    await controller.refresh();
    controller.edit('a');
    failNext.push('rule `a` instructions exceed 4000 characters');
    await controller.submit(form({ 'automation-name': 'Renamed', 'automation-instructions': 'More.' }));
    expect(controller.dialog.value).toMatchObject({
      ruleId: 'a',
      busy: false,
      error: 'rule `a` instructions exceed 4000 characters',
      draft: { name: 'Renamed', instructions: 'More.' },
    });
    expect(controller.view('p').rules?.[0]?.name).toBe('a');
    expect(controller.view('p').error).toBeUndefined();
    await controller.submit(form({ 'automation-name': 'Renamed', 'automation-instructions': 'More.' }));
    expect(controller.dialog.value).toBeUndefined();
    expect(controller.view('p').rules?.[0]).toMatchObject({ id: 'a', name: 'Renamed', enabled: true });
  });

  it('HS2-QRQ3JJ refuses to save an edit of a rule deleted elsewhere instead of re-adding it', async () => {
    let server = [rule('a'), rule('b', { enabled: false })];
    const writes: AutomationRule[][] = [];
    const project = { id: 'p' };
    const controller = createAutomationRulesSettings({
      project: () => project,
      read: () => Promise.resolve(server),
      write: (_project, rules) => {
        writes.push([...rules]);
        server = [...rules];
        return Promise.resolve(server);
      },
      confirm: () => Promise.resolve(true),
      random: () => 0,
    });
    await controller.refresh();
    controller.edit('b');
    // Another client (or the CLI) deletes the disabled rule; the announced reread drops it.
    server = [rule('a')];
    await controller.refresh();
    await controller.submit(form({ 'automation-name': 'Renamed', 'automation-instructions': 'More.' }));
    expect(writes).toEqual([]);
    expect(controller.dialog.value).toMatchObject({
      ruleId: 'b',
      error: AUTOMATION_RULE_DELETED,
      draft: { name: 'Renamed', instructions: 'More.' },
    });
    expect(controller.view('p').rules?.map((entry) => entry.id)).toEqual(['a']);
    // Cancel closes without writing; a new rule still saves.
    controller.cancel();
    expect(controller.dialog.value).toBeUndefined();
    controller.openNew();
    await controller.submit(form({ 'automation-name': 'Fresh', 'automation-instructions': 'Go.' }));
    expect(writes).toHaveLength(1);
    expect(server.map((entry) => entry.name)).toEqual(['a', 'Fresh']);
  });

  it('HS2-QRQ3JJ an edit replaces its rule in place and never appends it', async () => {
    const { controller, writes } = setup();
    await controller.refresh();
    controller.edit('b');
    await controller.submit(form({ 'automation-name': 'Renamed', 'automation-instructions': 'More.' }));
    // The edit replaced `b` in place; it never appends.
    expect(writes.at(-1)?.map((entry) => entry.id)).toEqual(['a', 'b']);
  });

  it('deletes from the dialog after confirmation, and Cancel closes without writing', async () => {
    const { controller, confirm, writes } = setup();
    await controller.refresh();
    controller.edit('b');
    controller.cancel();
    expect(controller.dialog.value).toBeUndefined();
    controller.edit('b');
    confirm.mockResolvedValueOnce(false);
    await controller.removeFromDialog();
    expect(controller.dialog.value?.ruleId).toBe('b');
    expect(writes).toHaveLength(0);
    await controller.removeFromDialog();
    expect(controller.dialog.value).toBeUndefined();
    expect(controller.view('p').rules?.map((entry) => entry.id)).toEqual(['a']);
  });

  it('keeps only the newest read and reports a failed read with the last list', async () => {
    let resolveFirst: (rules: AutomationRule[]) => void = () => undefined;
    let call = 0;
    let fail = false;
    const controller = createAutomationRulesSettings({
      project: () => ({ id: 'p' }),
      read: () => {
        call += 1;
        if (fail) return Promise.reject(new Error('offline'));
        return call === 1
          ? new Promise<AutomationRule[]>((resolve) => {
              resolveFirst = resolve;
            })
          : Promise.resolve([rule('new')]);
      },
      write: (_project, rules) => Promise.resolve(rules),
      confirm: () => Promise.resolve(true),
    });
    const first = controller.refresh();
    await controller.refresh();
    resolveFirst([rule('old')]);
    await first;
    expect(controller.view('p').rules?.map((entry) => entry.id)).toEqual(['new']);
    fail = true;
    await controller.refresh();
    expect(controller.view('p')).toMatchObject({ failed: 'read', error: 'offline' });
    expect(controller.view('p').rules?.map((entry) => entry.id)).toEqual(['new']);
    controller.reset();
    expect(controller.view('p')).toEqual({});
  });

  it('opens New Rule with the limit message once a project has 20 rules', async () => {
    const { controller } = setup(Array.from({ length: 20 }, (_, index) => rule(`r${String(index)}`)));
    await controller.refresh();
    controller.openNew();
    expect(controller.dialog.value?.error).toBe('A project can have at most 20 automation rules.');
  });

  it('HS2-HZ8RV3 clears the draft and populated views and ignores a read pending at disposal', async () => {
    const first = { id: 'p' };
    const second = { id: 'q' };
    const read = vi.fn(({ id }: { id: string }) => Promise.resolve([rule(id)]));
    const write = vi.fn((_project: { id: string }, rules: readonly AutomationRule[]) => Promise.resolve(rules));
    const controller = createAutomationRulesSettings({
      project: () => first,
      read,
      write,
      confirm: () => Promise.resolve(true),
    });
    await controller.refresh(first);
    await controller.refresh(second);
    controller.edit('p');
    expect(controller.dialog.value?.ruleId).toBe('p');
    expect(Object.keys(controller.views.value).sort()).toEqual(['p', 'q']);

    let finishRead: (rules: AutomationRule[]) => void = () => undefined;
    read.mockReturnValueOnce(new Promise((resolve) => (finishRead = resolve)));
    const pending = controller.refresh(first);
    expect(read).toHaveBeenLastCalledWith(first);
    controller.reset();
    expect(controller.views.value).toEqual({});
    expect(controller.dialog.value).toBeUndefined();

    finishRead([rule('late')]);
    await pending;
    expect(controller.views.value).toEqual({});
    expect(controller.dialog.value).toBeUndefined();
    expect(write).not.toHaveBeenCalled();
  });
});
