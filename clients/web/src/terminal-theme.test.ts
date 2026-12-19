import { readFileSync } from 'node:fs';

import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  buildTerminalTheme,
  contrastRatio,
  ensureContrast,
  hexColor,
  inverseSearchMatchContrastCss,
  LIGHT_TERMINAL_ANSI,
  parseComputedColor,
  resolveTerminalSearchDecorations,
  terminalSchemeFor,
  terminalSelectionOpaqueColors,
} from './terminal-theme';
import { defined } from './test-defined';

const luminance = (hex: string) => {
  const value = Number.parseInt(hex.slice(1), 16),
    channel = (byte: number) => {
      const srgb = byte / 255;
      return srgb <= 0.03928 ? srgb / 12.92 : ((srgb + 0.055) / 1.055) ** 2.4;
    };
  return 0.2126 * channel(value >> 16) + 0.7152 * channel((value >> 8) & 255) + 0.0722 * channel(value & 255);
};

describe('terminal theme (HS2-QNSS9C)', () => {
  it('parses the computed rgb and rgba forms', () => {
    expect(parseComputedColor('rgb(255, 255, 255)')).toEqual([255, 255, 255, 1]);
    expect(parseComputedColor('rgba(29, 29, 31, 0.5)')).toEqual([29, 29, 31, 0.5]);
    expect(parseComputedColor('rgb(0 0 0 / 40%)')).toEqual([0, 0, 0, 0.4]);
    expect(parseComputedColor('light-dark(#fff, #000)')).toBeUndefined();
  });

  it('classifies the resolved background as the light or dark scheme', () => {
    expect(terminalSchemeFor('rgb(255, 255, 255)')).toBe('light');
    expect(terminalSchemeFor('rgb(0, 0, 0)')).toBe('dark');
    // An unparseable value keeps the original dark terminal.
    expect(terminalSchemeFor('')).toBe('dark');
  });

  it('keeps the dark theme on xterm stock ANSI colors and derives cursor and selection', () => {
    const theme = buildTerminalTheme('rgb(0, 0, 0)', 'rgb(255, 255, 255)');
    expect(theme).toEqual({
      background: 'rgb(0, 0, 0)',
      foreground: 'rgb(255, 255, 255)',
      cursor: 'rgb(255, 255, 255)',
      cursorAccent: 'rgb(0, 0, 0)',
      selectionBackground: 'rgba(255, 255, 255, 0.3)',
    });
  });

  it('gives the light theme a palette that stays legible on white', () => {
    const theme = buildTerminalTheme('rgb(255, 255, 255)', 'rgb(29, 29, 31)');
    expect(theme).toMatchObject({
      background: 'rgb(255, 255, 255)',
      foreground: 'rgb(29, 29, 31)',
      cursor: 'rgb(29, 29, 31)',
      cursorAccent: 'rgb(255, 255, 255)',
      selectionBackground: 'rgba(29, 29, 31, 0.22)',
      ...LIGHT_TERMINAL_ANSI,
    });
    // Every ANSI color except the deliberately pale "white" pair reaches 4.5:1 against white.
    for (const [name, color] of Object.entries(LIGHT_TERMINAL_ANSI)) {
      const ratio = 1.05 / (luminance(color as string) + 0.05);
      expect(ratio, name).toBeGreaterThanOrEqual(name === 'white' || name === 'brightWhite' ? 3 : 4.5);
    }
  });

  it('omits the selection color when the foreground is unparseable', () => {
    expect(buildTerminalTheme('rgb(255, 255, 255)', 'canvastext')).not.toHaveProperty('selectionBackground');
  });
});

describe('terminal search highlight colors (HS2-M5QPED)', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('converts computed colors to the #rrggbb form xterm decorations require', () => {
    expect(hexColor('rgb(253, 230, 138)')).toBe('#fde68a');
    expect(hexColor('rgba(0, 0, 0, 0.5)')).toBe('#000000');
    expect(hexColor('rgb(255.4, 0.6, 16)')).toBe('#ff0110');
    expect(hexColor('canvastext')).toBeUndefined();
  });

  it('resolves both tokens through a probe and falls back when a token is unresolvable', () => {
    const appended: { style: { color: string }; remove: () => void }[] = [];
    const element = {
      ownerDocument: {
        createElement: () => {
          const probe = { hidden: false, style: { color: '' }, remove: vi.fn() };
          return probe;
        },
      },
      append: (probe: { style: { color: string }; remove: () => void }) => appended.push(probe),
    } as unknown as HTMLElement;
    const computed: Record<string, string> = {
      'var(--hs-terminal-search-match, #fde68a)': 'rgb(92, 72, 19)',
      'var(--hs-terminal-search-active-match, #f59e0b)': 'oklch(0.6 0.1 60)',
    };
    vi.stubGlobal('getComputedStyle', (probe: { style: { color: string } }) => ({
      color: computed[probe.style.color] ?? '',
    }));
    expect(resolveTerminalSearchDecorations(element)).toEqual({
      matchBackground: '#5c4813',
      matchOverviewRuler: '#5c4813',
      activeMatchBackground: '#f59e0b',
      activeMatchColorOverviewRuler: '#f59e0b',
    });
    expect(appended).toHaveLength(1);
    expect(appended[0]?.remove).toHaveBeenCalledOnce();
  });

  it('keeps terminal text legible on every highlight in both schemes', () => {
    const tokens = readFileSync(new URL('./hot-sheet-tokens.css', import.meta.url), 'utf8'),
      pair = (name: string) => {
        const match = new RegExp(`${name}: light-dark\\((#[0-9a-f]{6}), (#[0-9a-f]{6})\\);`).exec(tokens);
        expect(match, name).not.toBeNull();
        return { light: match![1], dark: match![2] };
      },
      contrast = (a: string, b: string) => {
        const [high, low] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
        return (high + 0.05) / (low + 0.05);
      };
    for (const name of ['--hs-terminal-search-match', '--hs-terminal-search-active-match']) {
      const { light, dark } = pair(name);
      // Light terminals draw near-black text; dark terminals draw near-white text.
      expect(contrast(defined(light), '#1d1d1f'), `${name} light`).toBeGreaterThanOrEqual(4.5);
      expect(contrast(defined(dark), '#f5f5f7'), `${name} dark`).toBeGreaterThanOrEqual(4.5);
    }
  });
});

describe('HS2-1930X3 inverse-video text on search highlights', () => {
  const rgb = (hex: string) =>
    [
      Number.parseInt(hex.slice(1, 3), 16),
      Number.parseInt(hex.slice(3, 5), 16),
      Number.parseInt(hex.slice(5, 7), 16),
      1,
    ] as const;
  const ruleColors = (css: string) => [...css.matchAll(/color: (#[0-9a-f]{6});/g)].map((match) => match[1]);

  it('keeps a color that already contrasts and moves one that does not until it does', () => {
    expect(ensureContrast(rgb('#ffffff'), rgb('#000000'), 4.5)).toEqual(rgb('#000000'));
    for (const [background, foreground, ratio] of [
      ['#fde68a', '#ffffff', 4.5],
      ['#f59e0b', '#ffffff', 4.5],
      ['#4a4a4b', '#000000', 4.5],
      ['#7a5c00', '#000000', 4.5],
      ['#fde68a', '#ffffff', 2.25],
    ] as const) {
      const adjusted = ensureContrast(rgb(background), rgb(foreground), ratio);
      expect(contrastRatio(rgb(background), adjusted), `${foreground} on ${background}`).toBeGreaterThanOrEqual(ratio);
    }
    // A mid-gray highlight cannot reach 21:1 either way: the closer attempt (black here) is returned.
    expect(ensureContrast(rgb('#777777'), rgb('#ffffff'), 21)).toEqual([0, 0, 0, 1]);
  });

  it('writes one legible rule per highlight color, plus a dim rule, scoped to one terminal', () => {
    for (const [scheme, background] of [
      ['light', 'rgb(255, 255, 255)'],
      ['dark', 'rgb(0, 0, 0)'],
    ] as const) {
      const css = inverseSearchMatchContrastCss('[data-scope="1"]', ['#FDE68A', '#fde68a', '#f59e0b'], background, 4.5),
        lines = css.split('\n');
      expect(lines, scheme).toHaveLength(4);
      expect(lines.every((line) => line.startsWith('[data-scope="1"] .xterm-rows span.xterm-fg-257[style*='))).toBe(
        true,
      );
      expect(lines[0]).toContain('[style*="background-color:#fde68a"] {');
      expect(lines[1]).toContain('[style*="background-color:#fde68a"].xterm-dim {');
      expect(lines[2]).toContain('[style*="background-color:#f59e0b"] {');
      const [match, matchDim, active, activeDim] = ruleColors(css);
      expect(contrastRatio(rgb('#fde68a'), rgb(defined(match))), scheme).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(rgb('#fde68a'), rgb(defined(matchDim))), scheme).toBeGreaterThanOrEqual(2.25);
      expect(contrastRatio(rgb('#f59e0b'), rgb(defined(active))), scheme).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(rgb('#f59e0b'), rgb(defined(activeDim))), scheme).toBeGreaterThanOrEqual(2.25);
    }
    // A hex theme background works too; colors that do not parse produce no rules.
    expect(inverseSearchMatchContrastCss('[x]', ['#fde68a'], '#ffffff', 4.5)).not.toBe('');
    expect(inverseSearchMatchContrastCss('[x]', ['#fde68a'], 'not a color', 4.5)).toBe('');
    expect(inverseSearchMatchContrastCss('[x]', ['yellow', 'rgb(1, 2, 3)'], '#ffffff', 4.5)).toBe('');
  });

  it('blends the selection colors over the background as xterm paints a selected cell', () => {
    const light = buildTerminalTheme('rgb(255, 255, 255)', 'rgb(29, 29, 31)'),
      dark = buildTerminalTheme('rgb(0, 0, 0)', 'rgb(245, 245, 247)');
    // The colors the DOM renderer painted under a selected match in Chromium (HS2-1930X3 spec).
    expect(terminalSelectionOpaqueColors(light)).toEqual(['#cdcdce', '#cdcdce']);
    expect(terminalSelectionOpaqueColors(dark)).toEqual(['#4a4a4b', '#4a4a4b']);
    expect(
      terminalSelectionOpaqueColors({
        background: '#000000',
        selectionBackground: '#336699',
        selectionInactiveBackground: 'rgba(255, 255, 255, 0.5)',
      }),
    ).toEqual(['#336699', '#808080']);
    expect(terminalSelectionOpaqueColors({ selectionBackground: '#336699' })).toEqual([]);
    expect(terminalSelectionOpaqueColors({ background: '#000000' })).toEqual([]);
  });
});
