import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import { StableValue } from './stable-value';

describe('StableValue (HS2-KJH8H0)', () => {
  it('draws the max-value template hidden from assistive technology in the same type as the value', () => {
    const markup = String(StableValue({ value: '36.1 MB/s', template: '888.8 MB/s' }));
    expect(markup).toContain('data-stable-template="888.8 MB/s"');
    expect(markup).toMatch(
      /class="stable-value__template" aria-hidden="true"><span class="kui-text"[^>]*data-size="compact"[^>]*>888\.8 MB\/s</,
    );
    expect(markup).toMatch(
      /class="stable-value__value"><span class="kui-text"[^>]*data-size="compact"[^>]*>36\.1 MB\/s</,
    );
    // A numeric column's value sits at the reserved width's end by default.
    expect(markup).toContain('data-align="end"');
    expect(markup.indexOf('stable-value__template')).toBeLessThan(markup.indexOf('stable-value__value'));
  });

  it('passes tone, start alignment and title to the value only', () => {
    const markup = String(
      StableValue({ value: '<0.1 MB/s', template: '888.8 MB/s', tone: 'quiet', align: 'start', title: 'Down' }),
    );
    expect(markup).toContain('class="stable-value" data-align="start"');
    const value = markup.slice(markup.indexOf('stable-value__value'));
    const template = markup.slice(0, markup.indexOf('stable-value__value'));
    expect(value).toMatch(/title="Down"[^>]*data-tone="quiet"/);
    expect(value).not.toContain('data-align="end"');
    expect(value).toContain('&lt;0.1 MB/s');
    expect(template).not.toContain('data-tone="quiet"');
    expect(template).not.toContain('title=');
  });

  it('stacks value and template in one cell with tabular digits, never restyling Kerf Text', () => {
    const css = readFileSync(new URL('./stable-value.css', import.meta.url), 'utf8');
    expect(css).toMatch(/\.stable-value \{[^}]*display: inline-grid;[^}]*font-variant-numeric: tabular-nums;/s);
    expect(css).toMatch(/\.stable-value__template,\s*\.stable-value__value \{[^}]*grid-area: 1 \/ 1;/s);
    expect(css).toMatch(/\.stable-value__template \{[^}]*visibility: hidden;/s);
    expect(css).not.toContain('.kui-');
  });
});
