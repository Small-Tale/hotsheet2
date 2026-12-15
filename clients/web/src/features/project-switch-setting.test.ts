import { readFileSync } from 'node:fs';

import ts from 'typescript';
import { describe, expect, it, vi } from 'vitest';

import { sourceTokens } from '../source-format-matchers';
import { createProjectSwitchSetting } from './project-switch-setting';

const desktop = { id: 'repairs', apiPath: '/projects/repairs' };
const other = { id: 'layout', apiPath: '/projects/layout' };

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}

describe('HS2-Q9PNG0 instant-apply Settings switches', () => {
  it('announces one refused write and keeps it visible across a successful read until a retry', async () => {
    const read = vi.fn<() => Promise<boolean>>().mockResolvedValue(false);
    const write = vi
      .fn<() => Promise<boolean>>()
      .mockRejectedValueOnce(new Error('The setting is locked.'))
      .mockResolvedValueOnce(true);
    const notifyFailure = vi.fn();
    const setting = createProjectSwitchSetting({ defaultChecked: true, read, write, notifyFailure });
    await setting.refresh(desktop);
    const refused = setting.save(desktop, true);
    expect(setting.view(desktop.id).checked).toBe(true);
    await refused;
    expect(setting.view(desktop.id)).toEqual({ checked: false, readError: '', saveError: 'The setting is locked.' });
    expect(notifyFailure).toHaveBeenCalledExactlyOnceWith('The setting is locked.');
    read.mockRejectedValueOnce(new Error('Read unavailable.'));
    await setting.refresh(desktop, true);
    expect(setting.view(desktop.id)).toEqual({
      checked: false,
      readError: 'Read unavailable.',
      saveError: 'The setting is locked.',
    });
    await setting.refresh(desktop, true);
    expect(setting.view(desktop.id).saveError).toBe('The setting is locked.');
    await setting.save(desktop, true);
    expect(setting.view(desktop.id)).toEqual({ checked: true, readError: '', saveError: '' });
    expect(notifyFailure).toHaveBeenCalledTimes(1);
  });

  it('keeps a failed read inline and isolates the other project', async () => {
    const notifyFailure = vi.fn();
    const setting = createProjectSwitchSetting({
      defaultChecked: false,
      read: vi.fn().mockRejectedValueOnce(new Error('Server unreachable.')).mockResolvedValueOnce(true),
      write: vi.fn(),
      notifyFailure,
    });
    await setting.refresh(desktop);
    await setting.refresh(other);
    expect(setting.view(desktop.id)).toEqual({ checked: false, readError: 'Server unreachable.', saveError: '' });
    expect(setting.view(other.id)).toEqual({ checked: true, readError: '', saveError: '' });
    expect(notifyFailure).not.toHaveBeenCalled();
  });

  it('serializes overlapping writes and restores the most recent confirmed choice', async () => {
    const first = deferred<boolean>();
    const second = deferred<boolean>();
    const firstStarted = deferred<undefined>();
    const secondStarted = deferred<undefined>();
    const write = vi
      .fn()
      .mockImplementationOnce(() => {
        firstStarted.resolve(undefined);
        return first.promise;
      })
      .mockImplementationOnce(() => {
        secondStarted.resolve(undefined);
        return second.promise;
      });
    const notifyFailure = vi.fn();
    const setting = createProjectSwitchSetting({
      defaultChecked: false,
      read: vi.fn(),
      write,
      notifyFailure,
    });
    const sent = setting.save(desktop, true);
    await firstStarted.promise;
    const queued = setting.save(desktop, false);
    const superseded = setting.save(desktop, true);
    const latest = setting.save(desktop, false);
    expect(setting.view(desktop.id).checked).toBe(false);
    expect(write).toHaveBeenCalledTimes(1);
    first.resolve(true);
    await secondStarted.promise;
    expect(write.mock.calls).toEqual([
      [desktop, true],
      [desktop, false],
    ]);
    second.reject(new Error('Second write refused.'));
    await Promise.all([sent, queued, superseded, latest]);
    expect(setting.view(desktop.id)).toEqual({ checked: true, readError: '', saveError: 'Second write refused.' });
    expect(notifyFailure).toHaveBeenCalledExactlyOnceWith('Second write refused.');
  });

  it('ignores a read that predates a save and current answers from a disposed app', async () => {
    const read = deferred<boolean>();
    const lateWrite = deferred<boolean>();
    const writeStarted = deferred<undefined>();
    const notifyFailure = vi.fn();
    const setting = createProjectSwitchSetting({
      defaultChecked: false,
      read: () => read.promise,
      write: vi
        .fn()
        .mockResolvedValueOnce(true)
        .mockImplementationOnce(() => {
          writeStarted.resolve(undefined);
          return lateWrite.promise;
        }),
      notifyFailure,
    });
    const initial = setting.refresh(desktop);
    await setting.save(desktop, true);
    read.resolve(false);
    await initial;
    expect(setting.view(desktop.id).checked).toBe(true);
    const obsolete = setting.save(desktop, false);
    await writeStarted.promise;
    setting.reset();
    lateWrite.reject(new Error('Previous app closed.'));
    await obsolete;
    expect(setting.view(desktop.id)).toEqual({ checked: false, readError: '', saveError: '' });
    expect(notifyFailure).not.toHaveBeenCalled();
  });
});

describe('project switch setting reset ownership (HS2-7C4JKK, HS2-K40115)', () => {
  function functionBody(statements: readonly ts.Statement[], name: string): ts.Block {
    const declaration = statements.filter(ts.isFunctionDeclaration).find((statement) => statement.name?.text === name);
    if (!declaration?.body) throw new Error(`Missing reset owner ${name}`);
    return declaration.body;
  }

  function sourceFunction(path: string, name: string): ts.Block {
    const source = readFileSync(new URL(path, import.meta.url), 'utf8');
    const tree = ts.createSourceFile(path, source, ts.ScriptTarget.Latest, true);
    return functionBody(tree.statements, name);
  }

  function callsBoundTo(block: ts.Block, factory: string) {
    return block.statements
      .filter(ts.isVariableStatement)
      .flatMap(({ declarationList }) => [...declarationList.declarations])
      .flatMap(({ name, initializer }) =>
        ts.isIdentifier(name) &&
        initializer &&
        ts.isCallExpression(initializer) &&
        ts.isIdentifier(initializer.expression) &&
        initializer.expression.text === factory
          ? [{ name: name.text, initial: initializer.arguments.at(0) }]
          : [],
      );
  }

  function returnedObject(block: ts.Block): ts.ObjectLiteralExpression {
    const expression = block.statements.filter(ts.isReturnStatement).at(-1)?.expression;
    if (!expression || !ts.isObjectLiteralExpression(expression)) throw new Error('Missing returned reset boundary');
    return expression;
  }

  const expressions = (block: ts.Block) =>
    block.statements.filter(ts.isExpressionStatement).map((statement) => sourceTokens(statement.expression.getText()));

  it('resets every factory signal and invalidates pending writes', () => {
    const owner = sourceFunction('./project-switch-setting.ts', 'createProjectSwitchSetting');
    const signals = callsBoundTo(owner, 'signal');
    expect(signals.map(({ name }) => name)).toContain('views');
    expect(
      returnedObject(owner).properties.some(
        (property) => ts.isShorthandPropertyAssignment(property) && property.name.text === 'reset',
      ),
    ).toBe(true);
    const reset = expressions(functionBody(owner.statements, 'reset'));
    expect(reset).toContain('requests.clear()');
    for (const { name, initial } of signals) {
      if (!initial) throw new Error(`Missing initializer for ${name}`);
      expect(reset, `${name} signal reset`).toContain(`${name}.value=${sourceTokens(initial.getText())}`);
    }
  });

  it('resets every project switch instance through the returned dispose callback', () => {
    const runtime = sourceFunction('../app/runtime.tsx', 'startHotSheetWebClient');
    const instances = callsBoundTo(runtime, 'createProjectSwitchSetting').map(({ name }) => name);
    expect(instances).toEqual(expect.arrayContaining(['terminalHistorySetting', 'autoGroupSetting']));
    const dispose = returnedObject(runtime)
      .properties.filter(ts.isPropertyAssignment)
      .find(({ name }) => ts.isIdentifier(name) && name.text === 'disposeInteractions')?.initializer;
    if (!dispose || !ts.isArrowFunction(dispose) || !ts.isBlock(dispose.body))
      throw new Error('Missing returned application disposal callback');
    const resets = expressions(dispose.body);
    for (const name of instances) expect(resets, `${name} disposal reset`).toContain(`${name}.reset()`);
  });
});
