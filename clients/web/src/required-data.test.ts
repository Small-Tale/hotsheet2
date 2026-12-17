import { describe, expect, it } from 'vitest';

import { MissingDataAttributeError, requireData } from './required-data';

// HS2-YASXJT: the Node unit environment has no DOM globals, and handler tests pass plain fakes.
describe('requireData without DOM globals (HS2-YASXJT)', () => {
  it('reads a fake host’s dataset', () => {
    expect(typeof globalThis.HTMLElement).toBe('undefined');
    expect(requireData({ dataset: { contextAction: 'archive' } } as unknown as Element, 'contextAction')).toBe(
      'archive',
    );
  });

  it('throws the named error for a fake host without the key or without a dataset', () => {
    expect(() => requireData({ dataset: {} } as unknown as Element, 'itemId')).toThrow(MissingDataAttributeError);
    expect(() => requireData({} as Element, 'itemId')).toThrow(MissingDataAttributeError);
    expect(() => requireData(null, 'itemId')).toThrow(MissingDataAttributeError);
  });
});
