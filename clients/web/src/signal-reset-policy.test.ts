import { readdirSync, readFileSync } from 'node:fs';
import { extname, join, relative, resolve } from 'node:path';

import ts from 'typescript';
import { describe, expect, it } from 'vitest';

/**
 * Every signal has a reset (HS2-K40115, Conventions as Code: "every signal has a reset").
 *
 * A signal declared at module scope is created once at import and outlives every mount, project
 * switch and test. This test finds each top-level `signal(...)` declaration in non-test source and
 * requires the module's exported `reset*` functions, taken together, to assign that signal's
 * `.value`. A test (or a client that lost its server) can then return the module to its initial
 * state without reaching into private bindings.
 *
 * Signals declared inside a function (the application runtime in `app/runtime.tsx` and each feature
 * controller factory) are reset by construction: every mount builds fresh signals, and project
 * switches restore them through `activateOpenProject` and `createProjectTeardown`.
 *
 * Exempt files, each with its reason:
 * - `entry`: an application entry module that tests never import; its state lives exactly as long
 *   as the page.
 * - `demo`: the `/ux-demo` route's fixture state, as in the `each()` collection policy.
 */
const SOURCE_ROOT = resolve(import.meta.dirname);

const EXEMPT_FILES: Readonly<Record<string, 'entry'>> = {
  'standby-saver/main.tsx': 'entry',
};
const EXEMPT_DIRECTORIES: Readonly<Record<string, 'demo'>> = {
  'ux-demo/': 'demo',
};

function sourceFiles(directory: string): string[] {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) return sourceFiles(path);
    const extension = extname(entry.name);
    if (extension !== '.ts' && extension !== '.tsx') return [];
    if (/\.(test|spec)\.tsx?$/.test(entry.name) || entry.name.endsWith('.d.ts')) return [];
    return [path];
  });
}

function isSignalCall(node: ts.Expression | undefined): boolean {
  return (
    node !== undefined &&
    ts.isCallExpression(node) &&
    ts.isIdentifier(node.expression) &&
    node.expression.text === 'signal'
  );
}

/** Names of signals declared by a top-level `const`/`let` statement. */
function moduleSignals(source: ts.SourceFile): string[] {
  const names: string[] = [];
  for (const statement of source.statements) {
    if (!ts.isVariableStatement(statement)) continue;
    for (const declaration of statement.declarationList.declarations)
      if (ts.isIdentifier(declaration.name) && isSignalCall(declaration.initializer)) names.push(declaration.name.text);
  }
  return names;
}

function isExported(node: ts.Node): boolean {
  return (
    ts.canHaveModifiers(node) &&
    (ts.getModifiers(node) ?? []).some((modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword)
  );
}

/** Signals whose `.value` an exported top-level `reset*` function assigns. */
function resetSignals(source: ts.SourceFile): Set<string> {
  const reset = new Set<string>();
  const visit = (node: ts.Node) => {
    if (
      ts.isBinaryExpression(node) &&
      node.operatorToken.kind === ts.SyntaxKind.EqualsToken &&
      ts.isPropertyAccessExpression(node.left) &&
      node.left.name.text === 'value' &&
      ts.isIdentifier(node.left.expression)
    )
      reset.add(node.left.expression.text);
    ts.forEachChild(node, visit);
  };
  for (const statement of source.statements)
    if (
      ts.isFunctionDeclaration(statement) &&
      isExported(statement) &&
      statement.name?.text.startsWith('reset') &&
      statement.body
    )
      visit(statement.body);
  return reset;
}

function parse(path: string): ts.SourceFile {
  return ts.createSourceFile(path, readFileSync(path, 'utf8'), ts.ScriptTarget.Latest, true);
}

function exempt(file: string): boolean {
  return file in EXEMPT_FILES || Object.keys(EXEMPT_DIRECTORIES).some((directory) => file.startsWith(directory));
}

describe('every module-scope signal has a reset (HS2-K40115)', () => {
  const modules = sourceFiles(SOURCE_ROOT)
    .map((path) => ({ file: relative(SOURCE_ROOT, path).split('\\').join('/'), source: parse(path) }))
    .map(({ file, source }) => ({ file, signals: moduleSignals(source), reset: resetSignals(source) }))
    .filter(({ signals }) => signals.length > 0);

  it('finds the module-scope signals it polices', () => {
    expect(modules.filter(({ file }) => !exempt(file)).length).toBeGreaterThan(10);
  });

  it('resets every module-scope signal from an exported reset* function', () => {
    const missing = modules
      .filter(({ file }) => !exempt(file))
      .flatMap(({ file, signals, reset }) =>
        signals.filter((name) => !reset.has(name)).map((name) => `${file}: ${name}`),
      );
    expect(missing).toEqual([]);
  });

  it('keeps every exemption current', () => {
    const declaring = new Set(modules.map(({ file }) => file));
    expect(Object.keys(EXEMPT_FILES).filter((file) => !declaring.has(file))).toEqual([]);
    expect(
      Object.keys(EXEMPT_DIRECTORIES).filter((directory) => ![...declaring].some((file) => file.startsWith(directory))),
    ).toEqual([]);
  });

  it('recognizes declarations and resets structurally', () => {
    const source = ts.createSourceFile(
      'fixture.ts',
      [
        "import { signal } from 'kerfjs';",
        'export const kept = signal(0);',
        'const hidden = signal<string | undefined>(undefined), other = 1;',
        'let loose = signal(false);',
        'function helper() { const inner = signal(1); return inner; }',
        'export function resetFixtureState(): void { kept.value = 0; if (loose.value) loose.value = false; }',
        'function resetPrivate(): void { hidden.value = undefined; }',
      ].join('\n'),
      ts.ScriptTarget.Latest,
      true,
    );
    expect(moduleSignals(source)).toEqual(['kept', 'hidden', 'loose']);
    expect([...resetSignals(source)].sort()).toEqual(['kept', 'loose']);
  });
});
