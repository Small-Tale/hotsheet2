import { expect, it } from 'vitest';

import { loadTerminalBulkDraft, storeTerminalBulkDraft, terminalBulkDraftKey } from './terminal-bulk-input';

it('keeps terminal input drafts scoped to the checkout and terminal (HS2-HT9ESB)', () => {
  const entries = new Map<string, string>();
  const storage = {
    getItem: (key: string) => entries.get(key) ?? null,
    setItem: (key: string, text: string) => void entries.set(key, text),
    removeItem: (key: string) => void entries.delete(key),
  };
  const first = terminalBulkDraftKey('checkout:one', 'terminal'),
    neighboringTerminal = terminalBulkDraftKey('checkout:one', 'terminal-2'),
    neighboringCheckout = terminalBulkDraftKey('checkout', 'one:terminal');
  const text = '  first\n\nsecond\n';
  expect(loadTerminalBulkDraft(storage, first)).toBe('');
  expect(storeTerminalBulkDraft(storage, first, text)).toBe(true);
  expect(storeTerminalBulkDraft(storage, neighboringTerminal, 'other terminal')).toBe(true);
  expect(loadTerminalBulkDraft(storage, first)).toBe(text);
  expect(loadTerminalBulkDraft(storage, neighboringCheckout)).toBe('');
  expect(storeTerminalBulkDraft(storage, first, '')).toBe(true);
  expect(loadTerminalBulkDraft(storage, first)).toBe('');
  expect(loadTerminalBulkDraft(storage, neighboringTerminal)).toBe('other terminal');
});

it('reports unavailable storage and keeps failed draft operations observable (HS2-HT9ESB)', () => {
  const refused = () => {
    throw new Error('Synthetic storage refusal');
  };
  const storage = { getItem: refused, setItem: refused, removeItem: refused };
  const key = terminalBulkDraftKey('checkout', 'terminal');
  expect(loadTerminalBulkDraft(storage, key)).toBe('');
  expect(loadTerminalBulkDraft(undefined, key)).toBe('');
  expect(storeTerminalBulkDraft(undefined, key, 'draft')).toBe(false);
  expect(storeTerminalBulkDraft(storage, key, 'draft')).toBe(false);
  expect(storeTerminalBulkDraft(storage, key, '')).toBe(false);
});
