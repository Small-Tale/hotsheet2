import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

import { MarkdownEditor } from './components/markdown-editor';

const css = (path: string) => readFileSync(resolve(import.meta.dirname, path), 'utf8');

describe('touch text fields stay at 16px or larger (HS2-8JPRRC)', () => {
  it('defines the iOS zoom threshold as a literal px token', () => {
    expect(css('hot-sheet-tokens.css')).toMatch(/--hs-touch-field-min-font-size:\s*16px;/);
  });

  it('lets EditorFrame apply its coarse-pointer minimum to the app reading size', () => {
    const editor = String(MarkdownEditor({ value: 'Details', mode: 'write', appearance: 'embedded' }));
    expect(editor).toContain('data-source-font="monospace"');
    expect(editor).toContain('var(--markdown-editor-source-font-size)');
    expect(css('components/markdown-editor.css')).toContain(
      'calc(var(--hotsheet-reading-scale, 1) * var(--wa-font-size-s))',
    );
  });

  it.each([
    ['components/quick-ticket-composer.css', '.quick-ticket-composer__details textarea'],
    ['components/not-working-dialog.css', '.not-working-dialog__note textarea'],
    ['components/terminal-clipboard-dialogs.css', '.terminal-clipboard-dialog__text:not([readonly])'],
  ])('%s raises %s to the token on coarse pointers only', (file, selector) => {
    const source = css(file),
      coarse = source.slice(source.lastIndexOf('@media (pointer: coarse)'));
    expect(coarse).toContain(selector);
    expect(coarse).toMatch(/font-size:\s*max\(\s*var\(--hs-touch-field-min-font-size\)/);
  });
});
