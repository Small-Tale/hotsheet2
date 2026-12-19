import { readdirSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

import { defined } from './test-defined';

const sourceRoot = import.meta.dirname;
const tokenPath = resolve(sourceRoot, 'hot-sheet-tokens.css');
const productionCss = [
  resolve(sourceRoot, 'style.css'),
  ...readdirSync(resolve(sourceRoot, 'components'))
    .filter((file) => file.endsWith('.css'))
    .map((file) => resolve(sourceRoot, 'components', file)),
];
const auxiliaryClientCss = [resolve(sourceRoot, 'ux-demo/style.css')];
const clientCss = [...productionCss, ...auxiliaryClientCss];
const kerfSpacingMigratedComponents = [
  'ai-content-label.css',
  'app-error.css',
  'app-shell.css',
  'attachment-gallery.css',
  'command-navigation.css',
  'command-run-dialog.css',
  'command-settings-editor.css',
  'connection-details-dialog.css',
  'conversation-export-dialog.css',
  'corrupt-ticket-row.css',
  'keyboard-settings.css',
  'markdown-preview.css',
  'note-card.css',
  'not-working-dialog.css',
  'pending-attachment-picker.css',
  'quick-ticket-composer.css',
  'project-close-dialog.css',
  'project-dialog.css',
  'project-tab-bar.css',
  'repository-setup.css',
  'terminal-drawer.css',
  'terminal-ticket-rail.css',
  'ticket-board-column.css',
  'ticket-close-dialog.css',
  'ticket-field-conflict.css',
  'ticket-list.css',
  'ticket-code-review.css',
  'ticket-attachments.css',
  'ticket-info-panel.css',
  'ticket-inspector-panel.css',
  'ticket-inspector.css',
  'ticket-timeline.css',
  'ticket-row.css',
  'ticket-tag-editor.css',
  'view-navigation.css',
].map((file) => resolve(sourceRoot, 'components', file));

function css(path: string): string {
  return readFileSync(path, 'utf8');
}

describe('shared client theme', () => {
  it('loads Kerf Web Awesome theming before product-only tokens in both entry points', () => {
    for (const entry of ['main.tsx', 'ux-demo/main.tsx']) {
      const source = css(resolve(sourceRoot, entry));
      const expectedImport =
        entry === 'main.tsx' ? "import './hot-sheet-tokens.css';" : "import '../hot-sheet-tokens.css';";
      expect(source).toContain(expectedImport);
      expect(source.indexOf("import '@kerfjs/ui/webawesome.css';")).toBeLessThan(source.indexOf(expectedImport));
      expect(source).not.toContain("import '@awesome.me/webawesome/dist/styles/webawesome.css';");
    }
  });

  it('defines every required and referenced Hot Sheet semantic alias at its intended scope', () => {
    const allCss = [tokenPath, ...clientCss].map(css).join('\n');
    const definitions = [...allCss.matchAll(/(--hs-[\w-]+)\s*:/g)].map((match) => match[1]);
    const references = [...allCss.matchAll(/var\((--hs-[\w-]+)\)/g)].map((match) => match[1]);
    const required = [
      '--hs-terminal-background',
      '--hs-terminal-foreground',
      '--hs-terminal-control-border',
      '--hs-terminal-search-match',
      '--hs-terminal-search-active-match',
      '--hs-floating-control-surface',
      '--hs-ticket-state-needs-review',
      '--hs-ticket-state-up-next',
      '--hs-ticket-state-up-next-on',
      '--hs-priority-urgent',
      '--hs-priority-high',
      '--hs-priority-default',
      '--hs-priority-low',
      '--hs-category-task',
      '--hs-category-feature',
      '--hs-category-bug',
      '--hs-category-investigation',
      '--hs-category-requirement-change',
      '--hs-category-issue',
      '--hs-category-fallback',
      '--hs-command-on',
      '--hs-command-blue',
      '--hs-command-green',
      '--hs-command-orange',
      '--hs-command-red',
      '--hs-command-purple',
      '--hs-command-pink',
      '--hs-command-teal',
      '--hs-command-gray',
      '--hs-annotation-blue',
      '--hs-annotation-red',
      '--hs-annotation-orange',
      '--hs-annotation-green',
      '--hs-annotation-purple',
      '--hs-annotation-teal',
      '--hs-annotation-yellow',
      '--hs-annotation-neutral',
      '--hs-annotation-halo',
      '--hs-reader-text-scale',
      '--hs-selected-row-overlap',
      // The strip's height, which the phone permission popup opens below (HS2-5FNTY7).
      '--hs-project-strip-height',
      '--hs-touch-field-min-font-size',
      '--hs-standby-background',
      '--hs-standby-text',
      '--hs-standby-text-quiet',
      '--hs-standby-gauge-track',
      '--hs-standby-gauge-fill',
      '--hs-standby-gauge-tick',
      '--hs-standby-gauge-needle',
      '--hs-standby-text-faint',
      '--hs-standby-alert',
      '--hs-standby-alert-quiet',
    ];
    // CommandNavigation sets its palette color inline (`--command-color: var(--hs-command-<palette>)`),
    // so the palette tokens are referenced from TSX rather than CSS (HS2-SAXCMZ).
    const inlineCommandPalette = (token: string) => token.startsWith('--hs-command-') && token !== '--hs-command-on';
    // The terminal search highlights are resolved for xterm in terminal-theme.ts, not CSS (HS2-M5QPED).
    const cssReferences = required.filter(
      (token) =>
        !token.startsWith('--hs-priority-') &&
        !inlineCommandPalette(token) &&
        token !== '--hs-category-fallback' &&
        !token.startsWith('--hs-terminal-search-'),
    );

    expect(new Set(definitions)).toEqual(new Set(required));
    for (const token of required) expect(definitions.filter((definition) => definition === token)).toHaveLength(1);
    expect(new Set(references.filter((token) => !inlineCommandPalette(defined(token))))).toEqual(
      new Set(cssReferences),
    );
    // Rows always render; WebKit painted content-visibility rows late while scrolling (HS2-S3RGM8).
    expect(allCss).not.toContain('content-visibility');
  });

  it('keeps terminal initialization errors readable on the light and dark terminal surfaces (HS2-QNSS9C)', () => {
    expect(css(tokenPath)).toContain('--hs-terminal-background: light-dark(var(--wa-color-surface-default), #000);');
    expect(css(tokenPath)).toContain('--hs-terminal-foreground: var(--wa-color-text-normal);');
    expect(css(tokenPath)).toContain('--hs-command-on: #fff;');
    // The start-failure message is Kerf Text colored with the terminal foreground (HS2-JEJTAD).
    expect(css(resolve(sourceRoot, 'terminal-viewport.ts'))).toContain(
      "color: foregroundColorVar('--hs-terminal-foreground')",
    );
  });

  it('keeps every client-owned stylesheet on the shared semantic color palette', () => {
    for (const path of productionCss) {
      const source = css(path);
      expect(source, `${path} contains a color literal outside hot-sheet-tokens.css`).not.toMatch(
        /#[\da-f]{3,8}\b|(?:rgb|hsl)a?\([^)]*\)/i,
      );
    }
    for (const path of auxiliaryClientCss) {
      expect(css(path), `${path} contains a color literal outside hot-sheet-tokens.css`).not.toMatch(
        /#[\da-f]{3,8}\b|(?:rgb|hsl)a?\([^)]*\)/i,
      );
    }
    for (const token of [
      '--wa-color-surface-default',
      '--wa-color-surface-lowered',
      '--wa-color-text-normal',
      '--wa-color-text-quiet',
      '--wa-color-brand-fill-quiet',
      '--wa-color-brand-border-quiet',
      '--wa-color-danger-fill-quiet',
      '--wa-color-neutral-fill-quiet',
      '--wa-color-neutral-border-normal',
      '--wa-color-neutral-on-quiet',
      '--wa-color-focus',
      '--wa-shadow-l',
    ]) {
      expect(clientCss.map(css).join('\n'), `client CSS does not consume ${token}`).toContain(`var(${token})`);
    }
    const themeLiterals = [...css(tokenPath).matchAll(/#[\da-f]{3,8}\b|(?:rgb|hsl)a?\([^)]*\)/gi)].map((match) =>
      match[0].toLocaleLowerCase(),
    );
    expect(
      new Set(themeLiterals).size,
      'hot-sheet-tokens.css repeats a palette literal instead of aliasing its semantic source',
    ).toBe(themeLiterals.length);
  });

  it('leaves generic palette ownership to Kerf and defines only product semantics locally', () => {
    const source = css(tokenPath);
    for (const declaration of [
      '--hs-priority-high: #ff8d28',
      '--hs-priority-default: #8e8e93',
      // Foreground aliases for Kerf's CssForegroundColor-only SelectChoice.color (KF-CW8DVX).
      '--hs-priority-urgent: var(--wa-color-danger-fill-loud)',
      '--hs-priority-low: var(--wa-color-brand-fill-loud)',
      '--hs-ticket-state-needs-review: #cb30e0',
    ])
      expect(source).toContain(declaration);
    // The body font stack is the one Web Awesome token the product configures (HS2-85H820).
    expect([...source.matchAll(/(--wa-[\w-]+)\s*:/g)].map((match) => match[1])).toEqual(['--wa-font-family-body']);
  });

  it('puts each platform UI font before metric-narrower Linux fonts and the generic fallback (HS2-85H820)', () => {
    // Linux resolves `system-ui` to DejaVu Sans, about 15% wider than the fonts the layout is calibrated
    // against; the maintainer chose this stack over refitting each surface to DejaVu widths.
    const stack = /--wa-font-family-body:\s*([^;]+);/.exec(css(tokenPath))?.[1];
    expect(
      stack
        ?.split(',')
        .map((family) => family.trim().replace(/^['"]|['"]$/g, ''))
        .filter(Boolean),
    ).toEqual([
      '-apple-system',
      'BlinkMacSystemFont',
      'Segoe UI',
      'Ubuntu',
      'Cantarell',
      'Noto Sans',
      'Liberation Sans',
      'system-ui',
      'sans-serif',
    ]);
    // No client stylesheet sets its own sans-serif stack; every surface reads the token through Kerf's
    // `--kui-font-sans` and the document baseline's body font.
    for (const path of productionCss) {
      for (const match of css(path).matchAll(/font-family:\s*([^;]+);/g)) {
        expect(match[1], `${path} declares its own font stack`).not.toMatch(/sans-serif|system-ui/);
      }
    }
  });

  it('takes the Kerf spacing scale from Kerf foundation instead of mirroring it (HS2-4Y6SM9, HS2-0HT772)', () => {
    expect(css(tokenPath)).not.toMatch(/--kui-[\w-]+\s*:/);
    expect(readFileSync(resolve(sourceRoot, 'main.tsx'), 'utf8')).toContain("import '@kerfjs/ui/foundation.css';");
    // Components consume the scale for real semantic separation.
    const consumers = clientCss.map(css).join('\n');
    expect(consumers).toContain('var(--kui-space-xs)');
    expect(consumers).toContain('var(--kui-space-m)');
    for (const path of kerfSpacingMigratedComponents) {
      expect(css(path), `${path} regressed to Web Awesome spacing instead of the Kerf semantic scale`).not.toContain(
        '--wa-space-',
      );
    }
  });

  it('uses the Web Awesome typography scale instead of one-off font sizes', () => {
    const typeToken = 'var\\(--wa-font-size-(?:3xs|2xs|xs|s|m|l|xl|2xl|3xl|4xl|5xl|smaller|larger)\\)';
    // Reading scale (HS2-MGVE50): a reading surface multiplies a typography step (or the inherited size).
    const readingToken = `calc\\(var\\(--hotsheet-reading-scale, 1\\) \\* (?:${typeToken}|1em)\\)`;
    // Touch floor (HS2-8JPRRC): a native text field on a coarse pointer never drops below the 16px
    // iOS zoom threshold, otherwise it keeps its typography step.
    const touchFloor = `max\\(var\\(--hs-touch-field-min-font-size\\), (?:${typeToken}|${readingToken}|1em)\\)`;
    const allowedSize = new RegExp(
      `^(?:${typeToken}|${readingToken}|${touchFloor}|clamp\\(${typeToken}, \\d*\\.?\\d+vw, ${typeToken}\\))$`,
    );
    for (const path of clientCss) {
      const source = css(path);
      for (const match of source.matchAll(/font-size:\s*([^;}]+)/g)) {
        const value = defined(match[1])
          .trim()
          .replace(/\s*!important$/, '');
        expect(value, `${path} contains arbitrary font-size ${defined(match[1]).trim()}`).toMatch(allowedSize);
      }
      expect(source, `${path} contains an arbitrary size in a font shorthand`).not.toMatch(
        /font:\s*(?:\d+\s+)?\d*\.?\d+(?:px|rem|em)\b/,
      );
    }
    expect(css(resolve(sourceRoot, 'components/workspace-controls.css'))).toMatch(
      /view-mode-switcher__badge[^}]*font-size: var\(--wa-font-size-3xs\)/,
    );
    expect(css(tokenPath)).toContain('--hs-reader-text-scale: 1.5;');
  });
});
