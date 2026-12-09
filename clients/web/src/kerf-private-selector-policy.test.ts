import { readdirSync, readFileSync } from 'node:fs';
import { extname, join, relative, resolve } from 'node:path';

import ts from 'typescript';
import { describe, expect, it } from 'vitest';

/**
 * Runtime code never queries Kerf's private `.kui-*` anatomy classes (HS2-HJNN9T, AGENTS.md Kerf UI
 * Usage). The Kerf doctor checks stylesheets but not DOM query strings, so this test reads every string
 * and template literal in non-test `src` TypeScript and fails on a `.kui-<name>` selector. Reach parts
 * through public hooks instead: the exported helpers (`isPopupMenuOpen`, `closedPopupMenuRoot`), a
 * documented `[data-component]` root, documented ARIA roles, or the app's own `data-action`s.
 *
 * The allowlist holds only the call sites Kerf gives no public way to reach, each tied to the upstream
 * gap that will retire it. It is exact: a new selector fails, and a removed one fails until its entry
 * is deleted, so the count can only shrink.
 */
const KERF_PUBLIC_HOOKS_GAP = 'KF-MWMMTW';

const ALLOWED_PRIVATE_SELECTORS: Readonly<Record<string, readonly string[]>> = {
  // DialogSurface bottom-sheet resize handle, replaced after a morph strips its live aria-value* state.
  'controlled-open.ts': ['.kui-dialog-surface__sheet-handle'],
  // Toolbar zones and ToolbarText title text, measured to fit the workspace search field.
  'workspace-toolbar-visibility.ts': ['.kui-toolbar-text__text', '.kui-toolbar__trailing', '.kui-toolbar__leading'],
  // Workbench panel content > Pane header, the inspector rail's drop-target check.
  'interactions/attachments-and-gallery.ts': ['.kui-workbench__panel-content', '.kui-pane', '.kui-pane__header'],
};

/** The allowlist size this change left; lower it as KF gaps ship, never raise it. */
const ALLOWLIST_CEILING = 7;

const SOURCE_ROOT = resolve(import.meta.dirname);
const PRIVATE_SELECTOR = /\.kui-[a-z][a-z0-9-]*(?:__[a-z0-9-]+)?/g;

function sourceFiles(root: string): string[] {
  return readdirSync(root, { withFileTypes: true }).flatMap((entry) => {
    const path = join(root, entry.name);
    if (entry.isDirectory()) return sourceFiles(path);
    const extension = extname(path);
    if (extension !== '.ts' && extension !== '.tsx') return [];
    return /\.(?:test|spec)\.tsx?$/.test(path) || path.endsWith('.d.ts') ? [] : [path];
  });
}

/** Every string literal's text in a source file; comments and identifiers are skipped. */
function literalTexts(fileName: string, text: string): string[] {
  const kind = fileName.endsWith('.tsx') ? ts.ScriptKind.TSX : ts.ScriptKind.TS;
  const source = ts.createSourceFile(fileName, text, ts.ScriptTarget.Latest, false, kind);
  const texts: string[] = [];
  const visit = (node: ts.Node): void => {
    if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) texts.push(node.text);
    else if (ts.isTemplateExpression(node))
      texts.push(node.head.text, ...node.templateSpans.map((span) => span.literal.text));
    ts.forEachChild(node, visit);
  };
  visit(source);
  return texts;
}

function privateSelectors(fileName: string, text: string): string[] {
  return literalTexts(fileName, text).flatMap((literal) => literal.match(PRIVATE_SELECTOR) ?? []);
}

describe('Kerf private selector policy (HS2-HJNN9T)', () => {
  it('finds private selectors only in string literals, not comments or custom properties', () => {
    const sample = [
      "// never reach into Kerf's `.kui-search-field`",
      '/** root appearance scope classes (`.kui-light` / `.kui-dark`) */',
      "const token = 'var(--kui-color-text)';",
      'const tag = \'kui-select[name="sort"]\';',
      'const menu = \'[data-component="popup-menu"]\';',
      "const panel = document.querySelector('.kui-popup-menu__menu');",
      'const scoped = `${scope} dialog.kui-dialog-surface`;',
    ].join('\n');
    expect(privateSelectors('sample.ts', sample)).toEqual(['.kui-popup-menu__menu', '.kui-dialog-surface']);
  });

  it('allows private .kui- selectors in runtime source only where a Kerf gap is open', () => {
    const found: Record<string, string[]> = {};
    for (const path of sourceFiles(SOURCE_ROOT)) {
      const selectors = privateSelectors(path, readFileSync(path, 'utf8'));
      if (selectors.length > 0) found[relative(SOURCE_ROOT, path).split('\\').join('/')] = selectors;
    }
    expect(found).toEqual(ALLOWED_PRIVATE_SELECTORS);
  });

  it('keeps the allowlist at or under its ceiling, each entry citing the Kerf gap at its call site', () => {
    const entries = Object.values(ALLOWED_PRIVATE_SELECTORS).flat();
    expect(entries.length).toBeLessThanOrEqual(ALLOWLIST_CEILING);
    for (const file of Object.keys(ALLOWED_PRIVATE_SELECTORS))
      expect(readFileSync(join(SOURCE_ROOT, file), 'utf8'), file).toContain(KERF_PUBLIC_HOOKS_GAP);
  });
});
