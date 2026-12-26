import { readFileSync } from 'node:fs';

import ts from 'typescript';
import { describe, expect, it, vi } from 'vitest';

import { REGISTERED_PROJECTS_PATH, type RegisteredProject } from '../registered-projects-model';
import { sourceTokens } from '../source-format-matchers';
import { defined } from '../test-defined';
import { createRegisteredProjects } from './registered-projects';

const sample = (): RegisteredProject[] => [
  { id: 'web-2', alias: 'web', root: '/synthetic/web', available: true },
  { id: 'api-1', alias: 'API', root: '/synthetic/api', available: false },
];

/** An in-memory bridge that records every request. `refuse` names an id whose removal 409s. */
function fakeHost(options: { refuse?: string; failList?: number } = {}) {
  let list = sample();
  let failures = options.failList ?? 0;
  const calls: string[] = [];
  let release: (() => void) | undefined;
  const request: typeof fetch = async (input, init) => {
    const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
    const method = init?.method ?? 'GET';
    calls.push(`${method} ${url}`);
    if (method === 'GET') {
      if (failures > 0) {
        failures -= 1;
        return Response.json({ error: 'server down' }, { status: 502 });
      }
      return Response.json(list);
    }
    if (release === undefined && url.endsWith('/hold')) await new Promise<void>((r) => (release = r));
    const id = decodeURIComponent(url.split('/').pop() ?? '');
    if (id === options.refuse) return Response.json({ error: `${id} is open in a window` }, { status: 409 });
    list = list.filter((project) => project.id !== id);
    return Response.json({ removed: true });
  };
  return {
    request,
    calls,
    failNextRead: () => {
      failures += 1;
    },
    unblock: () => release?.(),
  };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

describe('HS2-R806FZ registered projects controller', () => {
  it('loads sorted on start, keeps the list across stop, and reloads on the next start', async () => {
    const host = fakeHost();
    const projects = createRegisteredProjects({ request: host.request });
    expect(projects.state.value).toBe('idle');
    projects.start();
    expect(projects.state.value).toBe('loading');
    await settle();
    expect(projects.state.value).toBe('ready');
    expect(projects.list.value?.map((p) => p.id)).toEqual(['api-1', 'web-2']);
    projects.stop();
    expect(projects.state.value).toBe('ready');
    projects.start();
    expect(projects.state.value).toBe('ready');
    await settle();
    expect(host.calls).toEqual([`GET ${REGISTERED_PROJECTS_PATH}`, `GET ${REGISTERED_PROJECTS_PATH}`]);
  });

  it('HS2-SWDSPZ announces removals once and keeps a refusal inline through refresh', async () => {
    const host = fakeHost({ refuse: 'web-2' });
    const notices: string[] = [];
    const projects = createRegisteredProjects({ request: host.request, notify: (message) => notices.push(message) });
    projects.start();
    await settle();
    expect(await projects.remove('web-2')).toBe(false);
    expect(notices).toEqual(['Could not remove the project. web-2 is open in a window']);
    expect(projects.message.value).toBe('web-2 is open in a window');
    expect(projects.list.value).toHaveLength(2);
    host.failNextRead();
    projects.start();
    await settle();
    expect(projects.message.value).toContain('web-2 is open in a window');
    expect(projects.message.value).toContain('Could not load the project list. server down');
    projects.start();
    await settle();
    expect(projects.message.value).toBe('web-2 is open in a window');
    expect(await projects.remove('api-1')).toBe(true);
    expect(projects.message.value).toBe('');
    expect(projects.list.value?.map((p) => p.id)).toEqual(['web-2']);
    expect(projects.busy.value).toEqual([]);
    expect(host.calls).toContain(`DELETE ${REGISTERED_PROJECTS_PATH}/api-1`);
    expect(notices).toEqual(['Could not remove the project. web-2 is open in a window', 'API removed from Hot Sheet.']);
  });

  it('HS2-SWDSPZ announces success before the later read, whose failure stays inline', async () => {
    const host = fakeHost();
    const notices: { message: string; lastRequest?: string }[] = [];
    const projects = createRegisteredProjects({
      request: host.request,
      notify: (message) => notices.push({ message, lastRequest: host.calls.at(-1) }),
    });
    projects.start();
    await settle();
    host.failNextRead();
    expect(await projects.remove('api-1')).toBe(true);
    expect(notices).toEqual([
      { message: 'API removed from Hot Sheet.', lastRequest: `DELETE ${REGISTERED_PROJECTS_PATH}/api-1` },
    ]);
    expect(projects.message.value).toBe('Could not load the project list. server down');
    expect(projects.list.value).toHaveLength(2);
    projects.start();
    await settle();
    expect(projects.message.value).toBe('');
    expect(projects.list.value?.map((p) => p.id)).toEqual(['web-2']);
  });

  it('reports a load failure, then clears it on a later successful load', async () => {
    const host = fakeHost({ failList: 1 });
    const notices: string[] = [];
    const projects = createRegisteredProjects({ request: host.request, notify: (message) => notices.push(message) });
    projects.start();
    await settle();
    expect(projects.state.value).toBe('idle');
    expect(projects.message.value).toBe('Could not load the project list. server down');
    projects.start();
    await settle();
    expect(projects.state.value).toBe('ready');
    expect(projects.message.value).toBe('');
    expect(notices).toEqual([]);
  });

  it.each([200, 502])('ignores a pre-close %i response after a newer list is shown on reopen', async (status) => {
    vi.useFakeTimers();
    try {
      const replies: Array<(response: Response) => void> = [];
      const request = vi.fn<typeof fetch>(() => new Promise<Response>((resolve) => replies.push(resolve)));
      const notify = vi.fn();
      const projects = createRegisteredProjects({ request, notify });
      projects.start();
      projects.stop();
      projects.start();
      expect(projects.state.value).toBe('loading');
      expect(replies).toHaveLength(2);
      const [old, reopened] = replies;
      defined(reopened)(Response.json(sample()));
      await vi.advanceTimersByTimeAsync(0);
      const fresh = projects.list.value;
      expect(fresh?.map((row) => row.id)).toEqual(['api-1', 'web-2']);
      expect(projects.state.value).toBe('ready');

      defined(old)(Response.json(status === 200 ? [] : { error: 'superseded host read' }, { status }));
      await vi.advanceTimersByTimeAsync(0);
      expect(projects.list.value).toBe(fresh);
      expect(projects.state.value).toBe('ready');
      expect(projects.message.value).toBe('');
      expect(notify).not.toHaveBeenCalled();
      expect(request.mock.calls).toEqual([
        [REGISTERED_PROJECTS_PATH, { credentials: 'same-origin' }],
        [REGISTERED_PROJECTS_PATH, { credentials: 'same-origin' }],
      ]);
    } finally {
      vi.useRealTimers();
    }
  });

  it('ignores a load that finishes after the category closed, and a repeated removal while busy', async () => {
    const host = fakeHost();
    const notices: string[] = [];
    const projects = createRegisteredProjects({ request: host.request, notify: (message) => notices.push(message) });
    projects.start();
    projects.stop();
    await settle();
    expect(projects.list.value).toBeUndefined();
    expect(projects.state.value).toBe('idle');

    const first = projects.remove('hold');
    expect(await projects.remove('hold')).toBe(false);
    expect(notices).toEqual([]);
    host.unblock();
    expect(await first).toBe(true);
    expect(notices).toEqual(['Project removed from Hot Sheet.']);

    projects.reset();
    expect(projects.list.value).toBeUndefined();
    expect(projects.message.value).toBe('');
  });
});

describe('HS2-622N6C removing several selected projects', () => {
  const third: RegisteredProject = { id: 'cli-3', alias: 'cli', root: '/synthetic/cli', available: true };
  function threeProjectHost(refuse?: string) {
    const host = fakeHost(refuse ? { refuse } : {});
    const request: typeof fetch = async (input, init) => {
      const response = await host.request(input, init);
      if ((init?.method ?? 'GET') !== 'GET') return response;
      const listed = (await response.json()) as RegisteredProject[];
      return Response.json(
        host.calls.includes(`DELETE ${REGISTERED_PROJECTS_PATH}/cli-3`) ? listed : [...listed, third],
      );
    };
    return { ...host, request };
  }

  it('removes each, toasts once, and reloads once', async () => {
    const host = threeProjectHost();
    const notices: string[] = [];
    const projects = createRegisteredProjects({ request: host.request, notify: (message) => notices.push(message) });
    projects.start();
    await settle();
    const pending = projects.removeMany(['api-1', 'cli-3', 'api-1']);
    expect(projects.busy.value).toEqual(['api-1', 'cli-3']);
    expect(await pending).toBe(2);
    expect(notices).toEqual(['2 projects removed from Hot Sheet.']);
    expect(projects.busy.value).toEqual([]);
    expect(projects.message.value).toBe('');
    expect(projects.list.value?.map((item) => item.id)).toEqual(['web-2']);
    expect(host.calls).toEqual([
      `GET ${REGISTERED_PROJECTS_PATH}`,
      `DELETE ${REGISTERED_PROJECTS_PATH}/api-1`,
      `DELETE ${REGISTERED_PROJECTS_PATH}/cli-3`,
      `GET ${REGISTERED_PROJECTS_PATH}`,
    ]);
  });

  it('keeps going past a refusal and keeps the refusal inline', async () => {
    const host = threeProjectHost('web-2');
    const notices: string[] = [];
    const projects = createRegisteredProjects({ request: host.request, notify: (message) => notices.push(message) });
    projects.start();
    await settle();
    expect(await projects.removeMany(['web-2', 'api-1'])).toBe(1);
    expect(notices).toEqual(['Removed 1 of 2 projects. web: web-2 is open in a window']);
    expect(projects.message.value).toBe('web: web-2 is open in a window');
    expect(projects.list.value?.map((item) => item.id)).toEqual(['cli-3', 'web-2']);
  });

  it('reloads nothing when every removal is refused, and treats one id as remove', async () => {
    const host = fakeHost({ refuse: 'web-2' });
    const notices: string[] = [];
    const projects = createRegisteredProjects({ request: host.request, notify: (message) => notices.push(message) });
    projects.start();
    await settle();
    expect(await projects.removeMany([])).toBe(0);
    expect(await projects.removeMany(['web-2'])).toBe(0);
    expect(notices).toEqual(['Could not remove the project. web-2 is open in a window']);
    expect(await projects.removeMany(['api-1'])).toBe(1);
    expect(notices.at(-1)).toBe('API removed from Hot Sheet.');
    const before = host.calls.length;
    expect(await projects.removeMany(['web-2', 'web-2', 'missing'])).toBe(1);
    expect(host.calls.slice(before)).toEqual([
      `DELETE ${REGISTERED_PROJECTS_PATH}/web-2`,
      `DELETE ${REGISTERED_PROJECTS_PATH}/missing`,
      `GET ${REGISTERED_PROJECTS_PATH}`,
    ]);
  });
});

describe('registered projects reset ownership (HS2-HZC9Y4, HS2-K40115)', () => {
  function sourceTree(path: string) {
    return ts.createSourceFile(
      path,
      readFileSync(new URL(path, import.meta.url), 'utf8'),
      ts.ScriptTarget.Latest,
      true,
    );
  }

  function functionBody(statements: readonly ts.Statement[], name: string) {
    const declaration = statements.filter(ts.isFunctionDeclaration).find((statement) => statement.name?.text === name);
    if (!declaration?.body) throw new Error(`Missing reset owner ${name}`);
    return declaration.body;
  }

  function variableDeclarations(statements: readonly ts.Statement[]) {
    return statements
      .filter(ts.isVariableStatement)
      .flatMap(({ declarationList }) => [...declarationList.declarations]);
  }

  function objectProperty(object: ts.Expression | undefined, name: string) {
    if (!object || !ts.isObjectLiteralExpression(object)) throw new Error(`Missing object owning ${name}`);
    const property = object.properties
      .filter(ts.isPropertyAssignment)
      .find(({ name: key }) => (ts.isIdentifier(key) || ts.isStringLiteral(key)) && key.text === name);
    if (!property) throw new Error(`Missing property ${name}`);
    return property.initializer;
  }

  function callbackExpressions(callback: ts.Expression) {
    if (!ts.isArrowFunction(callback) || !ts.isBlock(callback.body)) throw new Error('Missing reset callback');
    return directExpressions(callback.body);
  }

  function returnedExpression(block: ts.Block) {
    return block.statements.filter(ts.isReturnStatement).at(-1)?.expression;
  }

  function directExpressions(block: ts.Block) {
    return block.statements
      .filter(ts.isExpressionStatement)
      .map(({ expression }) => sourceTokens(expression.getText()));
  }

  it('restores every writable signal and invalidates pending list reads on explicit reset', () => {
    const controller = functionBody(sourceTree('./registered-projects.ts').statements, 'createRegisteredProjects');
    const reset = directExpressions(functionBody(controller.statements, 'reset'));
    expect(reset).toContain('generation+=1');
    const exposed = returnedExpression(controller);
    if (!exposed || !ts.isObjectLiteralExpression(exposed)) throw new Error('Missing public controller object');
    expect(
      exposed.properties.some(
        (property) => ts.isShorthandPropertyAssignment(property) && property.name.text === 'reset',
      ),
    ).toBe(true);

    const signals = variableDeclarations(controller.statements).flatMap(({ name, initializer }) =>
      ts.isIdentifier(name) &&
      initializer &&
      ts.isCallExpression(initializer) &&
      ts.isIdentifier(initializer.expression) &&
      initializer.expression.text === 'signal'
        ? [{ name: name.text, initial: initializer.arguments.at(0) }]
        : [],
    );
    expect(signals.map(({ name }) => name)).toEqual(
      expect.arrayContaining(['list', 'state', 'readError', 'removalError', 'busy']),
    );
    for (const { name, initial } of signals) {
      if (!initial) throw new Error(`Missing initializer for ${name}`);
      expect(reset, `${name} signal reset`).toContain(`${name}.value=${sourceTokens(initial.getText())}`);
    }
  });

  it('invokes the explicit controller reset before restarting the catalog fixture', () => {
    const { statements } = sourceTree('../ux-demo/registered-projects-settings-demo.tsx');
    const demoHost = functionBody(statements, 'createDemoHost');
    const declaration = (scope: readonly ts.Statement[], name: string) =>
      variableDeclarations(scope).find((item) => ts.isIdentifier(item.name) && item.name.text === name)?.initializer;
    expect(declaration(demoHost.statements, 'projects')?.getText()).toMatch(
      /createRegisteredProjects\s*\(\s*\{\s*request\s*\}\s*\)/u,
    );
    expect(declaration(statements, 'host')?.getText()).toBe('createDemoHost()');
    const hostReset = callbackExpressions(objectProperty(returnedExpression(demoHost), 'reset'));
    // HS2-622N6C: the Interactive example's selection and open menu reset with the fixture.
    expect(hostReset).toEqual([
      'list=fixtureList()',
      'selection.value=EMPTY_SETTINGS_SELECTION',
      'menu.value=undefined',
      'projects.reset()',
      'projects.start()',
    ]);
    const entries = objectProperty(declaration(statements, 'demoModule'), 'entries');
    const catalogEntry = objectProperty(entries, 'registered-projects-settings');
    expect(callbackExpressions(objectProperty(catalogEntry, 'reset'))).toEqual(['host.reset()']);
  });
});
