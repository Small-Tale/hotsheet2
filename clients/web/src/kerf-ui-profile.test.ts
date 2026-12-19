import { existsSync, readdirSync, readFileSync } from 'node:fs';

import ts from 'typescript';
import { describe, expect, it } from 'vitest';

interface KerfProfile {
  scope: string;
  exceptions: Array<{ id: string; rules: string[]; target: string; rationale: string }>;
}

/**
 * HS2-AF1Q16: the exact reviewed profile exceptions, in file order. This list only shrinks: removing
 * a stale entry deletes its id here, and adding one needs a reviewed ticket that names its owner. On
 * 2026-11-26 an analyzer run without exceptions matched only these 17 of the former 48 entries. With
 * Kerf beta.139 (KF-A9H745, KF-R55A9X) the doctor reports 13 of them as suppressing nothing (KUI-P032),
 * so only these 4 remained (HS2-23GC8C). HS2-5FFT4J retired the ticket inspector panel's KUI-L008 entry
 * with a literal-union root class, leaving 3. Kerf beta.140 (KF-F24ZM8, KF-7MBEBY) made the
 * terminal-dashboard KUI-L004 and sidebar-panel KUI-L008 entries suppress nothing, leaving 1 (HS2-KPZY3Y).
 * HS2-CR912H moved the quick ticket composer onto Kerf DialogSurface and retired the last one.
 */
const PROFILE_EXCEPTION_IDS: string[] = [];

/**
 * HS2-AF1Q16: open Kerf tickets (kerf.hs2) whose capability retires an exception. Tests cannot
 * read the Kerf store, so this list is checked in. When a ticket ships or is archived, remove it
 * here; the exceptions that still name it then fail until they are removed or re-owned. KF-A9H745 and
 * KF-R55A9X shipped in beta.139; their remaining exceptions moved to HS2-5FFT4J (HS2-23GC8C), which
 * retired one and re-owned the other two to Kerf: the absolutely positioned chat preview false positive
 * and the typed bare className forward. Both shipped in beta.140 and retired those entries (HS2-KPZY3Y).
 */
const OPEN_KERF_OWNERS: Record<string, string> = {};

/**
 * HS2-AF1Q16: Hot Sheet adoption tickets for exceptions where Kerf already ships the capability, so
 * there is no upstream gap. The rationale names the ticket as `Pending adoption HS2-XXXXXX:`, after
 * any rule-required `Reviewed HS2-XXXXXX:` prefix.
 */
const ADOPTION_OWNERS: Record<string, string> = {};

interface KerfDoctorConfig {
  mode: string;
  stages: Record<string, boolean>;
  cache: boolean;
  failOn?: string;
  suppressions: { id: string; rules: string[]; target: string; rationale: string }[];
}

function sourceFiles(directory: URL): URL[] {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = new URL(`${entry.name}${entry.isDirectory() ? '/' : ''}`, directory);
    return entry.isDirectory()
      ? sourceFiles(path)
      : entry.name.endsWith('.tsx') && !entry.name.includes('.test.')
        ? [path]
        : [];
  });
}

type JsxElementLike = ts.JsxSelfClosingElement | ts.JsxOpeningElement;

function stateBannerElements(includeShell = false): Array<{ file: string; line: number; element: JsxElementLike }> {
  return sourceFiles(new URL('./', import.meta.url)).flatMap((url) => {
    const source = readFileSync(url, 'utf8');
    if (!source.includes('<StateBanner') && !(includeShell && source.includes('<ShellBanner'))) return [];
    const file = url.pathname.split('/src/')[1] ?? url.pathname;
    const tree = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
    const found: Array<{ file: string; line: number; element: JsxElementLike }> = [];
    const visit = (node: ts.Node): void => {
      if (
        (ts.isJsxSelfClosingElement(node) || ts.isJsxOpeningElement(node)) &&
        (node.tagName.getText(tree) === 'StateBanner' || (includeShell && node.tagName.getText(tree) === 'ShellBanner'))
      ) {
        found.push({ file, line: tree.getLineAndCharacterOfPosition(node.getStart(tree)).line + 1, element: node });
      }
      ts.forEachChild(node, visit);
    };
    visit(tree);
    return found;
  });
}

function jsxAttribute(element: JsxElementLike, name: string): ts.JsxAttribute | undefined {
  return element.attributes.properties.find(
    (property): property is ts.JsxAttribute => ts.isJsxAttribute(property) && property.name.getText() === name,
  );
}

/**
 * Whether a JSX element is what a `.map()` or `.flatMap()` callback returns: the arrow body or a
 * `return` operand, through parentheses, `cond ? a : b`, and `cond && a` (HS2-3TNEJF).
 */
function isMapCallbackResult(element: ts.Node): boolean {
  let node = element;
  for (;;) {
    const parent = node.parent;
    if (
      ts.isParenthesizedExpression(parent) ||
      (ts.isConditionalExpression(parent) && parent.condition !== node) ||
      (ts.isBinaryExpression(parent) &&
        parent.right === node &&
        [
          ts.SyntaxKind.AmpersandAmpersandToken,
          ts.SyntaxKind.BarBarToken,
          ts.SyntaxKind.QuestionQuestionToken,
        ].includes(parent.operatorToken.kind))
    ) {
      node = parent;
      continue;
    }
    let callback: ts.Node | undefined;
    if (ts.isArrowFunction(parent) && parent.body === node) callback = parent;
    else if (ts.isReturnStatement(parent)) callback = ts.findAncestor(parent, ts.isFunctionLike);
    if (callback === undefined || !ts.isCallExpression(callback.parent)) return false;
    const call = callback.parent;
    return (
      call.arguments[0] === callback &&
      ts.isPropertyAccessExpression(call.expression) &&
      ['map', 'flatMap'].includes(call.expression.name.text)
    );
  }
}

/** The text of a `"literal"`, `{'literal'}`, or substitution-free template initializer; otherwise undefined. */
function constantString(initializer: ts.JsxAttributeValue): string | undefined {
  const value = ts.isJsxExpression(initializer) ? initializer.expression : initializer;
  return value !== undefined && (ts.isStringLiteral(value) || ts.isNoSubstitutionTemplateLiteral(value))
    ? value.text
    : undefined;
}

describe('Kerf application UI profile', () => {
  it('HS2-AF1Q16 and HS2-YQB6PT pin exact exception targets and owners', () => {
    const profile = JSON.parse(
      readFileSync(new URL('../.kerf-ui-profile.json', import.meta.url), 'utf8'),
    ) as KerfProfile;
    expect(profile.scope).toBe('workspace');
    // The count only decreases (AGENTS.md "Doctor and profile exceptions"): pin the exact ids.
    expect(profile.exceptions.map((exception) => exception.id)).toEqual(PROFILE_EXCEPTION_IDS);
    const targets = new Set<string>(),
      problems: string[] = [],
      usedOwners = new Set<string>();
    for (const exception of profile.exceptions) {
      const [rule] = exception.rules;
      expect(exception.rules, exception.id).toHaveLength(1);
      expect(exception.target).toMatch(/^src\/(?:components|ux-demo)\/[a-z0-9-]+\.(?:css|tsx)$/);
      targets.add(`${rule} ${exception.target}`);
      expect(existsSync(new URL(`../${exception.target}`, import.meta.url)), exception.target).toBe(true);
      // The full doctor fails on KUI-P032 when an exception suppresses no finding (HS2-YQB6PT).
      // Every exception names its removal owner: an open Kerf gap, or a Hot Sheet adoption ticket when
      // Kerf already ships the capability. Archived or unknown KF slugs (e.g. KF-E2J9ND) fail.
      const kerfSlugs = [...exception.rationale.matchAll(/\bKF-[0-9A-Z]{6}\b/g)].map(([slug]) => slug);
      for (const slug of kerfSlugs)
        if (slug in OPEN_KERF_OWNERS) usedOwners.add(slug);
        else problems.push(`${exception.id}: ${slug} is not an open Kerf owner`);
      const adoption = /(?:^|\. )Pending adoption (HS2-[0-9A-Z]{6}):/.exec(exception.rationale)?.[1];
      if (adoption !== undefined) {
        if (adoption in ADOPTION_OWNERS) usedOwners.add(adoption);
        else problems.push(`${exception.id}: ${adoption} is not a listed adoption owner`);
      }
      if (kerfSlugs.length === 0 && adoption === undefined) problems.push(`${exception.id}: names no owner`);
    }
    expect(problems).toEqual([]);
    expect(targets.size).toBe(profile.exceptions.length);
    // An owner whose exceptions are all gone is removed from its list too.
    expect([...usedOwners].sort()).toEqual([...Object.keys(OPEN_KERF_OWNERS), ...Object.keys(ADOPTION_OWNERS)].sort());
    // Kerf's corrected MessageComposer catalog (KF-Z00DKT) retired the false KUI-L203 exception (HS2-T8SPNP).
    expect(profile.exceptions.some((exception) => exception.rules.includes('KUI-L203'))).toBe(false);
  });

  it('avoids the discouraged raw fields after TextField, Checkbox, and ProgressRing adoption', () => {
    const profile = JSON.parse(readFileSync(new URL('../.kerf-ui-profile.json', import.meta.url), 'utf8')) as {
      preferences: Record<string, { preferred: string; avoid: string[]; rationale: string }>;
    };
    expect(Object.keys(profile.preferences).sort()).toEqual(['boolean-option', 'compact-progress', 'text-entry']);
    expect(profile.preferences['text-entry']?.rationale).toContain('HS2-CQ1TZN');
    expect(profile.preferences['text-entry']?.avoid).toEqual(['@kerfjs/ui:wa-input', '@kerfjs/ui:wa-textarea']);
    expect(profile.preferences['boolean-option']?.avoid).toEqual(['@kerfjs/ui:wa-checkbox']);
    expect(profile.preferences['compact-progress']?.avoid).toEqual(['@kerfjs/ui:wa-progress-ring']);
  });

  it('uses Kerf Button for standalone actions rather than raw Web Awesome buttons', () => {
    const root = new URL('./', import.meta.url);
    const files = (directory: URL): URL[] =>
      readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
        const path = new URL(`${entry.name}${entry.isDirectory() ? '/' : ''}`, directory);
        return entry.isDirectory()
          ? files(path)
          : entry.name.endsWith('.tsx') && !entry.name.includes('.test.')
            ? [path]
            : [];
      });
    const usages = files(root)
      .map((file) => ({
        file: file.pathname.split('/src/')[1],
        count: [...readFileSync(file, 'utf8').matchAll(/<wa-button\b/g)].length,
      }))
      .filter(({ count }) => count > 0);
    expect(usages).toEqual([]);
  });

  it('HS2-CR912H keeps the remaining raw Web Awesome dialogs to a shrinking list', () => {
    // Each move onto Kerf DialogSurface removed its file here; a new raw wa-dialog fails.
    const raw = sourceFiles(new URL('./', import.meta.url))
      .filter((url) => /<wa-dialog\b/.test(readFileSync(url, 'utf8')))
      .map((url) => url.pathname.split('/src/')[1])
      .sort();
    // HS2-9HDSJB moved the last four (HS1 import, Not Working, terminal rename, ticket source setup).
    expect(raw).toEqual([]);
  });

  it('HS2-GPAHY2 highlights matched spans with Kerf Mark, never a raw or app-styled mark element', () => {
    const raw = sourceFiles(new URL('./', import.meta.url))
      .filter((url) => /<mark\b/.test(readFileSync(url, 'utf8')))
      .map((url) => url.pathname.split('/src/')[1]);
    expect(raw).toEqual([]);
    const styled = readdirSync(new URL('./components/', import.meta.url))
      .filter((name) => name.endsWith('.css'))
      .filter((name) =>
        /(?:^|[\s,>+~(])mark\b/m.test(
          readFileSync(new URL(`./components/${name}`, import.meta.url), 'utf8').replace(/\/\*[\s\S]*?\*\//g, ''),
        ),
      );
    expect(styled).toEqual([]);
  });

  it('HS2-W77711 passes StateBanner action controls directly, never wrapped in a Row (KF-8TF7Y8)', () => {
    // The banner's action zone lays several controls out itself; a Row there duplicates that layout.
    // HS2-S2T4VJ: inspect only StateBanner action trees; another component in the same file may
    // legitimately use a Row in its action, as the drawer's EmptyState does.
    const wrapped = stateBannerElements(true).flatMap(({ file, line, element }) => {
      const action = jsxAttribute(element, 'action')?.initializer;
      if (!action || !ts.isJsxExpression(action) || !action.expression) return [];
      const rows: string[] = [];
      const visit = (node: ts.Node): void => {
        if ((ts.isJsxOpeningElement(node) || ts.isJsxSelfClosingElement(node)) && node.tagName.getText() === 'Row')
          rows.push(`${file}:${line}`);
        ts.forEachChild(node, visit);
      };
      visit(action.expression);
      return rows;
    });
    expect(wrapped).toEqual([]);
  });

  it('HS2-NRDDPY stacks a StateBanner whose detail is not a constant string', () => {
    // Kerf's default inline copy layout keeps the detail on one ellipsized line, so a server or validation
    // message is cut off at phone width. A computed detail must use copyLayout="stacked", which wraps it.
    const inlineComputed = stateBannerElements().flatMap(({ file, line, element }) => {
      const detail = jsxAttribute(element, 'detail');
      if (detail?.initializer === undefined || constantString(detail.initializer) !== undefined) return [];
      const layout = jsxAttribute(element, 'copyLayout')?.initializer;
      return layout !== undefined && constantString(layout) === 'stacked' ? [] : [`${file}:${line}`];
    });
    expect(inlineComputed).toEqual([]);
  });

  it('HS2-MDJCV9 never ellipsizes a project tab or terminal drawer tab', () => {
    // Maintainer decision: each project and drawer tab takes the width its name and icons need and the
    // strip scrolls. Every TabBarItem in those two strips sets nameOverflow="visible" and no label cap or
    // truncation policy (both strips' content allocation is pinned by HS2-RDF0YF and HS2-JS47HP below).
    const offenders = ['components/project-tab.tsx', 'components/terminal-drawer.tsx'].flatMap((file) => {
      const source = readFileSync(new URL(`./${file}`, import.meta.url), 'utf8');
      const tree = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
      const found: string[] = [];
      const visit = (node: ts.Node): void => {
        if (
          (ts.isJsxSelfClosingElement(node) || ts.isJsxOpeningElement(node)) &&
          node.tagName.getText(tree) === 'TabBarItem'
        ) {
          const line = tree.getLineAndCharacterOfPosition(node.getStart(tree)).line + 1;
          const overflow = jsxAttribute(node, 'nameOverflow')?.initializer;
          if (overflow === undefined || constantString(overflow) !== 'visible')
            found.push(`${file}:${line} nameOverflow`);
          for (const name of ['labelMaxWidth', 'nameTruncate', 'nameTruncateKeep', 'nameTruncatePriority'])
            if (jsxAttribute(node, name)) found.push(`${file}:${line} ${name}`);
        }
        ts.forEachChild(node, visit);
      };
      visit(tree);
      return found;
    });
    expect(offenders).toEqual([]);
  });

  it.each([
    ['HS2-RDF0YF', 'components/terminal-drawer.tsx'],
    ['HS2-JS47HP', 'components/project-tab-bar.tsx'],
  ])('%s gives the %s TabBar content allocation', (_slug, file) => {
    // A tab wider than its whole strip (a phone chat beside its model control, Save and Hide; a long
    // project name at 1024px) keeps its natural width and pans, instead of being fit to the strip until
    // its name is cut. Kerf grammar "Responsive, platform, and roles": protect readable text and
    // recognizable icons.
    const source = readFileSync(new URL(`./${file}`, import.meta.url), 'utf8');
    const tree = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
    const allocations: (string | undefined)[] = [];
    const visit = (node: ts.Node): void => {
      if (
        (ts.isJsxSelfClosingElement(node) || ts.isJsxOpeningElement(node)) &&
        node.tagName.getText(tree) === 'TabBar'
      ) {
        const allocation = jsxAttribute(node, 'allocation')?.initializer;
        allocations.push(allocation === undefined ? undefined : constantString(allocation));
      }
      ts.forEachChild(node, visit);
    };
    visit(tree);
    expect(allocations).toEqual(['content']);
  });

  it('HS2-QCVKZ5 passes StateBanner data attributes through rootAttributes, never as bare props', () => {
    // TypeScript does not check hyphenated JSX attributes, and StateBanner renders only its named props,
    // so a bare data-key silently disappears and conditional sibling banners lose their diff identity.
    const bare = stateBannerElements().flatMap(({ file, line, element }) =>
      element.attributes.properties
        .filter(ts.isJsxAttribute)
        .map((property) => property.name.getText())
        .filter((name) => name.startsWith('data-'))
        .map((name) => `${file}:${line} ${name}`),
    );
    expect(bare).toEqual([]);
  });

  it('HS2-3TNEJF keys every StateBanner that a .map() callback returns through rootAttributes data-key', () => {
    // Kerf diffs list items by id, then data-key; an unkeyed mapped banner is matched by position when an
    // item is added or removed. Only the callback's returned root needs the key: a banner nested inside
    // another element of the item is keyed by that element.
    const unkeyed = stateBannerElements().flatMap(({ file, line, element }) => {
      if (!isMapCallbackResult(ts.isJsxOpeningElement(element) ? element.parent : element)) return [];
      const attributes = jsxAttribute(element, 'rootAttributes')?.initializer;
      const object = attributes !== undefined && ts.isJsxExpression(attributes) ? attributes.expression : undefined;
      const keyed =
        object !== undefined &&
        ts.isObjectLiteralExpression(object) &&
        object.properties.some(
          (property) =>
            ts.isPropertyAssignment(property) && ts.isStringLiteral(property.name) && property.name.text === 'data-key',
        );
      return keyed ? [] : [`${file}:${line}`];
    });
    expect(unkeyed).toEqual([]);
  });

  it('HS2-3TNEJF recognizes only the returned root of a .map() or .flatMap() callback', () => {
    const banners = (source: string) => {
      const tree = ts.createSourceFile('probe.tsx', source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
      const results: boolean[] = [];
      const visit = (node: ts.Node): void => {
        if (ts.isJsxSelfClosingElement(node)) results.push(isMapCallbackResult(node));
        ts.forEachChild(node, visit);
      };
      visit(tree);
      return results;
    };
    expect(banners('xs.map((x) => <StateBanner />)')).toEqual([true]);
    expect(banners('xs.flatMap((x) => (x ? <StateBanner /> : []))')).toEqual([true]);
    expect(banners('xs.map(function (x) { return <StateBanner />; })')).toEqual([true]);
    expect(banners('xs.map((x) => <div data-key={x}><StateBanner /></div>)')).toEqual([false]);
    expect(banners('const f = () => <StateBanner />; xs.filter((x) => <StateBanner />)')).toEqual([false, false]);
  });

  it('runs every static doctor stage while keeping browser execution opt-in', () => {
    const config = JSON.parse(
      readFileSync(new URL('../.kerf-ui-doctor.json', import.meta.url), 'utf8'),
    ) as KerfDoctorConfig;
    expect(config).toEqual(
      expect.objectContaining({
        mode: 'full',
        cache: true,
        stages: {
          catalog: true,
          typescript: true,
          eslint: true,
          analyzer: true,
          browser: false,
        },
      }),
    );
    // The doctor itself is the CI gate: any active error, review finding, or warning fails it
    // (beta.69 `failOn`, KF-6S5EKX; HS2-Z44YPD retired the wrapper script).
    expect(config.failOn).toBe('warning');
    // Strict component ownership replaces the app CSS ownership check (HS2-R9GQJE): Kerf judges
    // uncataloged CSS-importing modules, the three shell stylesheets as ownership groups, and other
    // packages' classes used as selector context.
    expect(config).toEqual(
      expect.objectContaining({
        ownership: 'component',
        ownershipContext: 'any-package',
        implicitComponentOwnership: true,
        ownershipGroups: [
          { styleSources: ['src/style.css'], sources: ['src/main.tsx', 'src/app/'] },
          { styleSources: ['src/ux-demo/style.css'], sources: ['src/ux-demo/'] },
        ],
      }),
    );
    // The Catalog headerActions gap closed once the demo renders its tool group only with settings (HS2-HMVBZW).
    expect(config.suppressions).toEqual([]);
    for (const suppression of config.suppressions)
      expect(suppression.rationale).toContain(suppression.id.slice(0, 9).replace('kf-', 'KF-').toUpperCase());
    // The doctor replaced the app CSS ownership check, so `npm run lint` ends with it (HS2-R9GQJE).
    const scripts = (
      JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8')) as {
        scripts: Record<string, string>;
      }
    ).scripts;
    expect(scripts.lint?.split('&&').map((step) => step.trim())).toEqual(['npm run format:check', 'npm run lint:web']);
    // HS2-9N8ZMD observes this ordered lint route; its focused helper tests verify
    // ESLint, catalog and doctor commands plus first-failure exit behavior.
    expect(scripts['lint:web']).toBe('node scripts/lint-web-observations.mjs');
    expect(scripts['format:sources:check']).toBe('node scripts/format-sources.mjs --check');
    // HS2-TY5JHN: the doctor runs through node with an explicit heap bound.
    expect(scripts['ui:doctor']).toBe('node --max-old-space-size=4096 node_modules/@kerfjs/ui/doctor/cli.mjs --full');
    expect(scripts).not.toHaveProperty('css:ownership');
  });
});
