import type { ITheme } from '@xterm/xterm';

/**
 * Light and dark xterm themes (HS2-QNSS9C). Terminals follow the app's light/dark appearance: the
 * surface colors come from the `--hs-terminal-background` / `--hs-terminal-foreground` tokens, which
 * are `light-dark()` pairs resolved by the element's color scheme, and the cursor and selection derive
 * from them. The ANSI palette is chosen by the resolved background: the dark scheme keeps xterm's
 * stock palette (unchanged from before), and the light scheme uses a palette whose colors stay legible
 * on a white surface (xterm's stock yellow, cyan, and bright colors nearly vanish there).
 */

export type TerminalScheme = 'light' | 'dark';

/** ANSI colors tuned for a light terminal surface. */
export const LIGHT_TERMINAL_ANSI: Readonly<ITheme> = Object.freeze({
  black: '#000000',
  red: '#c42b1c',
  green: '#0b7a0b',
  yellow: '#7a6400',
  blue: '#0451a5',
  magenta: '#a3139e',
  cyan: '#0a7389',
  white: '#6e6e73',
  brightBlack: '#5a5a5f',
  brightRed: '#d13438',
  brightGreen: '#107c10',
  brightYellow: '#8a6d00',
  brightBlue: '#0f6cbd',
  brightMagenta: '#b4009e',
  brightCyan: '#038387',
  brightWhite: '#8e8e93',
});

type Rgba = readonly [number, number, number, number];

/** Parse a computed `rgb()`/`rgba()` color (the form getComputedStyle returns for sRGB colors). */
export function parseComputedColor(value: string): Rgba | undefined {
  const match = /^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)(?:[\s,/]+([\d.]+%?))?\s*\)$/i.exec(value.trim());
  if (!match) return undefined;
  const alphaText = match[4],
    alpha =
      alphaText === undefined ? 1 : alphaText.endsWith('%') ? Number(alphaText.slice(0, -1)) / 100 : Number(alphaText);
  return [Number(match[1]), Number(match[2]), Number(match[3]), alpha];
}

function relativeLuminance([red, green, blue]: Rgba): number {
  const channel = (value: number) => {
    const srgb = value / 255;
    return srgb <= 0.03928 ? srgb / 12.92 : ((srgb + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * channel(red) + 0.7152 * channel(green) + 0.0722 * channel(blue);
}

/** Parse `#rrggbb` (the form xterm decorations take). */
function parseHexColor(value: string): Rgba | undefined {
  const match = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(value.trim());
  if (!match) return undefined;
  const [, red = '', green = '', blue = ''] = match;
  return [Number.parseInt(red, 16), Number.parseInt(green, 16), Number.parseInt(blue, 16), 1];
}

/** WCAG contrast ratio of two opaque colors. */
export function contrastRatio(first: Rgba, second: Rgba): number {
  const firstLuminance = relativeLuminance(first),
    secondLuminance = relativeLuminance(second),
    light = Math.max(firstLuminance, secondLuminance),
    dark = Math.min(firstLuminance, secondLuminance);
  return (light + 0.05) / (dark + 0.05);
}

/**
 * `foreground`, moved toward black or white in xterm's 10% steps until it reaches `ratio` against
 * `background`: first the way it already differs, then the other way; failing both, the closer
 * attempt. The same adjustment xterm's `minimumContrastRatio` makes, so corrected cells match it.
 */
export function ensureContrast(background: Rgba, foreground: Rgba, ratio: number): Rgba {
  if (contrastRatio(background, foreground) >= ratio) return foreground;
  const step = (color: Rgba, darken: boolean): Rgba => {
    let next: Rgba = color;
    for (let index = 0; index < 64 && contrastRatio(background, next) < ratio; index += 1) {
      const move = (channel: number) =>
          darken ? channel - Math.max(0, Math.ceil(channel * 0.1)) : channel + Math.ceil((255 - channel) * 0.1),
        [red, green, blue] = next,
        moved: Rgba = [move(red), move(green), move(blue), 1];
      if (moved[0] === red && moved[1] === green && moved[2] === blue) break;
      next = moved;
    }
    return next;
  };
  const darkenFirst = relativeLuminance(foreground) <= relativeLuminance(background),
    first = step(foreground, darkenFirst);
  if (contrastRatio(background, first) >= ratio) return first;
  const second = step(foreground, !darkenFirst);
  return contrastRatio(background, second) > contrastRatio(background, first) ? second : first;
}

const hex = (color: Rgba) =>
  `#${color
    .slice(0, 3)
    .map((channel) => Math.round(channel).toString(16).padStart(2, '0'))
    .join('')}`;

/** xterm's DOM-renderer class for text drawn in the inverted default foreground (the theme background). */
const XTERM_INVERSE_DEFAULT_FOREGROUND_CLASS = 'xterm-fg-257';

/**
 * HS2-1930X3: rules that keep inverse-video default-color text legible on a search highlight in
 * xterm's DOM renderer (the renderer Chromium and WebKit use, `terminalShouldUseWebgl`).
 *
 * That renderer checks the minimum contrast of such text against the theme foreground, not the
 * swapped one it draws (the theme background), so it never adjusts it: nano's bars kept pale text on
 * a pale highlight in the light scheme and dark on dark in the dark scheme. A highlighted cell carries
 * the match color as an inline `background-color`, so each rule selects that text on one highlight
 * color and gives it the theme background adjusted to `ratio`, as xterm would. Any other cell with
 * the same inline background and class is the same case (inverse text on that color) and is drawn
 * correctly too. Dim text needs half the ratio, as in xterm. Returns no rules when a color does not
 * parse. Retired once xterm fixes the check upstream (HS2-8EVWBP).
 */
export function inverseSearchMatchContrastCss(
  scope: string,
  highlights: readonly string[],
  themeBackground: string,
  ratio: number,
): string {
  const background = parseComputedColor(themeBackground) ?? parseHexColor(themeBackground);
  if (!background) return '';
  const opaque: Rgba = [background[0], background[1], background[2], 1];
  return [...new Set(highlights.map((value) => value.toLowerCase()))]
    .flatMap((value) => {
      const highlight = parseHexColor(value);
      if (!highlight) return [];
      const cell = `${scope} .xterm-rows span.${XTERM_INVERSE_DEFAULT_FOREGROUND_CLASS}[style*="background-color:${value}"]`;
      return [
        `${cell} { color: ${hex(ensureContrast(highlight, opaque, ratio))}; }`,
        `${cell}.xterm-dim { color: ${hex(ensureContrast(highlight, opaque, ratio / 2))}; }`,
      ];
    })
    .join('\n');
}

/**
 * The opaque selection colors xterm's DOM renderer paints under selected text (the active search match
 * is selected): the theme's selection colors blended over its background, exactly as xterm blends them
 * (alpha rounded to a byte, each channel rounded), as `#rrggbb`.
 */
export function terminalSelectionOpaqueColors(
  theme: Pick<ITheme, 'background' | 'selectionBackground' | 'selectionInactiveBackground'>,
): string[] {
  const background = theme.background
    ? (parseComputedColor(theme.background) ?? parseHexColor(theme.background))
    : undefined;
  if (!background) return [];
  return [theme.selectionBackground, theme.selectionInactiveBackground ?? theme.selectionBackground].flatMap(
    (value) => {
      const selection = value ? (parseComputedColor(value) ?? parseHexColor(value)) : undefined;
      if (!selection) return [];
      const alpha = Math.round(selection[3] * 255) / 255,
        blend = (channel: number, selected: number) =>
          alpha === 1 ? selected : channel + Math.round((selected - channel) * alpha);
      return [
        hex([
          blend(background[0], selection[0]),
          blend(background[1], selection[1]),
          blend(background[2], selection[2]),
          1,
        ]),
      ];
    },
  );
}

/** The scheme a resolved terminal background belongs to. */
export function terminalSchemeFor(background: string): TerminalScheme {
  const rgba = parseComputedColor(background);
  return rgba && relativeLuminance(rgba) > 0.5 ? 'light' : 'dark';
}

/** Build the xterm theme from the resolved surface colors. */
export function buildTerminalTheme(background: string, foreground: string): ITheme {
  const scheme = terminalSchemeFor(background),
    rgba = parseComputedColor(foreground),
    selectionBackground = rgba
      ? `rgba(${rgba[0]}, ${rgba[1]}, ${rgba[2]}, ${scheme === 'light' ? 0.22 : 0.3})`
      : undefined;
  return {
    background,
    foreground,
    cursor: foreground,
    cursorAccent: background,
    ...(selectionBackground ? { selectionBackground } : {}),
    ...(scheme === 'light' ? LIGHT_TERMINAL_ANSI : {}),
  };
}

/**
 * Resolve the terminal tokens for `element`. Custom properties report their specified `light-dark()`
 * text, so each token is resolved through a probe's computed `color`, which applies the scheme.
 */
export function resolveTerminalTheme(element: HTMLElement): ITheme {
  const probe = element.ownerDocument.createElement('span');
  probe.hidden = true;
  element.append(probe);
  try {
    const resolve = (token: string, fallback: string) => {
      probe.style.color = `var(${token}, ${fallback})`;
      return getComputedStyle(probe).color || fallback;
    };
    return buildTerminalTheme(resolve('--hs-terminal-background', '#000'), resolve('--hs-terminal-foreground', '#fff'));
  } finally {
    probe.remove();
  }
}

/** A computed sRGB color as `#rrggbb` (xterm decorations take only that form); alpha is dropped. */
export function hexColor(value: string): string | undefined {
  const rgba = parseComputedColor(value);
  if (!rgba) return undefined;
  const channel = (component: number) =>
    Math.round(Math.min(255, Math.max(0, component)))
      .toString(16)
      .padStart(2, '0');
  return `#${channel(rgba[0])}${channel(rgba[1])}${channel(rgba[2])}`;
}

/** The highlight colors of terminal search matches (HS2-M5QPED), in xterm's decoration shape. */
export interface TerminalSearchDecorationColors {
  matchBackground: string;
  matchOverviewRuler: string;
  activeMatchBackground: string;
  activeMatchColorOverviewRuler: string;
}

/** Light-scheme fallbacks, used when a token does not resolve to an sRGB color. */
const SEARCH_MATCH_FALLBACK = '#fde68a',
  SEARCH_ACTIVE_MATCH_FALLBACK = '#f59e0b';

/**
 * Resolve the search highlight tokens (`--hs-terminal-search-match`, `--hs-terminal-search-active-match`)
 * for `element`'s color scheme, as {@link resolveTerminalTheme} resolves the surface tokens.
 */
export function resolveTerminalSearchDecorations(element: HTMLElement): TerminalSearchDecorationColors {
  const probe = element.ownerDocument.createElement('span');
  probe.hidden = true;
  element.append(probe);
  try {
    const resolve = (token: string, fallback: string) => {
      probe.style.color = `var(${token}, ${fallback})`;
      return hexColor(getComputedStyle(probe).color) ?? fallback;
    };
    const match = resolve('--hs-terminal-search-match', SEARCH_MATCH_FALLBACK),
      active = resolve('--hs-terminal-search-active-match', SEARCH_ACTIVE_MATCH_FALLBACK);
    return {
      matchBackground: match,
      matchOverviewRuler: match,
      activeMatchBackground: active,
      activeMatchColorOverviewRuler: active,
    };
  } finally {
    probe.remove();
  }
}

/**
 * Call `apply` whenever the app's light/dark appearance may have changed: the system preference, or the
 * root's theme attribute/class (the explicit `data-theme` choice and Web Awesome's `wa-dark`). Returns
 * a disposer.
 */
export function watchTerminalScheme(apply: () => void, root: HTMLElement = document.documentElement): () => void {
  const media = window.matchMedia('(prefers-color-scheme: dark)'),
    observer = new MutationObserver(apply);
  media.addEventListener('change', apply);
  observer.observe(root, { attributes: true, attributeFilter: ['class', 'data-theme', 'style'] });
  return () => {
    media.removeEventListener('change', apply);
    observer.disconnect();
  };
}

/** Theme a mounted terminal now and keep it following the app's appearance until disposed. */
export function followTerminalTheme(element: HTMLElement, terminal: { options: { theme?: ITheme } }): () => void {
  let current = JSON.stringify(terminal.options.theme ?? {});
  return watchTerminalScheme(() => {
    if (!element.isConnected) return;
    const next = resolveTerminalTheme(element),
      serialized = JSON.stringify(next);
    if (serialized === current) return;
    current = serialized;
    terminal.options.theme = next;
  });
}
