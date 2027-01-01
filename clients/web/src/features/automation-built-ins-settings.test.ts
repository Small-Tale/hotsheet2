import { describe, expect, it } from 'vitest';

import type { AutomationBuiltInRule } from '../api';
import { createAutomationBuiltInsSettings, enabledBuiltIns } from './automation-built-ins-settings';

const builtIn = (id: string, enabled = false): AutomationBuiltInRule => ({
  id,
  name: id,
  then: 'do it',
  when: '',
  instructions: `Do ${id}.`,
  enabled,
});

function setup(initial = [builtIn('a'), builtIn('b', true), builtIn('c')]) {
  let server = initial;
  const writes: string[][] = [];
  const failNext: string[] = [];
  let project: { id: string } | undefined = { id: 'p' };
  const controller = createAutomationBuiltInsSettings({
    project: () => project,
    read: () => Promise.resolve(server),
    write: (_project, enabled) => {
      writes.push([...enabled]);
      const error = failNext.shift();
      if (error) return Promise.reject(new Error(error));
      server = server.map((rule) => ({ ...rule, enabled: enabled.includes(rule.id) }));
      return Promise.resolve(server);
    },
  });
  return {
    controller,
    writes,
    failNext,
    setProject: (next?: { id: string }) => {
      project = next;
    },
  };
}

const on = (rules?: readonly AutomationBuiltInRule[]) => rules?.filter((rule) => rule.enabled).map((rule) => rule.id);

describe('Built-in automation rules settings controller (HS2-FK6PBA)', () => {
  it('lists the enabled ids after Turn On or Turn Off, in list order', () => {
    const rules = [builtIn('a'), builtIn('b', true), builtIn('c')];
    expect(enabledBuiltIns(rules, ['c'], true)).toEqual(['b', 'c']);
    expect(enabledBuiltIns(rules, ['b'], false)).toEqual([]);
    expect(enabledBuiltIns(rules, ['a'], true)).toEqual(['a', 'b']);
    // Turning an already-on rule on again lists the same ids.
    expect(enabledBuiltIns(rules, ['b'], true)).toEqual(['b']);
    // HS2-549969: several rules at once, from a selection of several.
    expect(enabledBuiltIns(rules, ['c', 'a'], true)).toEqual(['a', 'b', 'c']);
    expect(enabledBuiltIns(rules, ['a', 'b', 'c'], false)).toEqual([]);
    expect(enabledBuiltIns(rules, [], true)).toEqual(['b']);
  });

  it('turns several selected rules on or off in one write (HS2-549969)', async () => {
    let server = [builtIn('a'), builtIn('b', true), builtIn('c')];
    const writes: string[][] = [];
    const controller = createAutomationBuiltInsSettings({
      project: () => ({ id: 'p' }),
      read: () => Promise.resolve(server),
      write: (_project, enabled) => {
        writes.push([...enabled]);
        server = server.map((rule) => ({ ...rule, enabled: enabled.includes(rule.id) }));
        return Promise.resolve(server);
      },
    });
    await controller.refresh();
    await controller.setEnabled(['a', 'c'], true);
    expect(writes).toEqual([['a', 'b', 'c']]);
    await controller.setEnabled(['a', 'b', 'missing'], false);
    expect(writes.at(-1)).toEqual(['c']);
    expect(controller.view('p').rules?.map((rule) => rule.enabled)).toEqual([false, false, true]);
    // Nothing listed: no write.
    await controller.setEnabled(['missing'], true);
    expect(writes).toHaveLength(2);
  });

  it('reads the list, then each switch writes every enabled id and keeps the server answer', async () => {
    const { controller, writes } = setup();
    expect(controller.view('p').rules).toBeUndefined();
    await controller.refresh();
    expect(on(controller.view('p').rules)).toEqual(['b']);
    await controller.setEnabled(['a'], true);
    expect(writes).toEqual([['a', 'b']]);
    expect(on(controller.view('p').rules)).toEqual(['a', 'b']);
    expect(controller.view('p').saving).toBeUndefined();
    await controller.setEnabled(['b'], false);
    await controller.setEnabled(['a'], false);
    expect(writes.at(-1)).toEqual([]);
    expect(on(controller.view('p').rules)).toEqual([]);
    // Off, then on again.
    await controller.setEnabled(['c'], true);
    expect(on(controller.view('p').rules)).toEqual(['c']);
    // An unknown rule writes nothing.
    await controller.setEnabled(['missing'], true);
    expect(writes).toHaveLength(4);
  });

  it('shows the switch at once while saving, then restores the list and the reason on a refusal', async () => {
    const { controller, failNext } = setup();
    await controller.refresh();
    failNext.push('refused');
    const pending = controller.setEnabled(['a'], true);
    // The write starts after the writes queued before it, on the next microtask.
    await Promise.resolve();
    expect(on(controller.view('p').rules)).toEqual(['a', 'b']);
    expect(controller.view('p').saving).toBe(true);
    await pending;
    expect(on(controller.view('p').rules)).toEqual(['b']);
    expect(controller.view('p')).toMatchObject({ error: 'refused', failed: 'write' });
    // The next switch clears the failure.
    await controller.setEnabled(['a'], true);
    expect(controller.view('p').error).toBeUndefined();
  });

  it('runs rapid switches one after another, so the last one wins', async () => {
    const { controller, writes } = setup();
    await controller.refresh();
    const first = controller.setEnabled(['a'], true),
      second = controller.setEnabled(['c'], true),
      third = controller.setEnabled(['a'], false);
    await Promise.all([first, second, third]);
    expect(writes).toEqual([
      ['a', 'b'],
      ['a', 'b', 'c'],
      ['b', 'c'],
    ]);
    expect(on(controller.view('p').rules)).toEqual(['b', 'c']);
  });

  it('keeps a list being written when a read answers meanwhile, and only the newest read', async () => {
    const reads: ((rules: AutomationBuiltInRule[]) => void)[] = [];
    const controller = createAutomationBuiltInsSettings({
      project: () => ({ id: 'p' }),
      read: () =>
        new Promise((resolve) => {
          reads.push(resolve);
        }),
      write: (_project, enabled) => Promise.resolve([builtIn('a', enabled.includes('a'))]),
    });
    const older = controller.refresh(),
      newer = controller.refresh();
    reads[1]?.([builtIn('a', true)]);
    reads[0]?.([builtIn('a')]);
    await Promise.all([older, newer]);
    expect(on(controller.view('p').rules)).toEqual(['a']);
    const reread = controller.refresh();
    const writing = controller.setEnabled(['a'], false);
    reads[2]?.([builtIn('a', true)]);
    await Promise.all([reread, writing]);
    expect(on(controller.view('p').rules)).toEqual([]);
  });

  it('reports a failed read with the last list, finds a rule for Customize…, and resets', async () => {
    const { controller, setProject } = setup();
    await controller.refresh();
    expect(controller.rule('c')?.instructions).toBe('Do c.');
    expect(controller.rule('missing')).toBeUndefined();
    const failing = createAutomationBuiltInsSettings({
      project: () => ({ id: 'p' }),
      read: () => Promise.reject(new Error('offline')),
      write: () => Promise.resolve([]),
    });
    await failing.refresh();
    expect(failing.view('p')).toMatchObject({ error: 'offline', failed: 'read' });
    controller.reset();
    expect(controller.view('p').rules).toBeUndefined();
    setProject(undefined);
    await controller.refresh();
    await controller.setEnabled(['a'], true);
    expect(controller.rule('a')).toBeUndefined();
  });
});
