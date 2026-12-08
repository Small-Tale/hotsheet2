import { expect, it } from 'vitest';

import { tabClippedByStrip } from './snap-tab-reveal';

const strip = { left: 100, right: 400 };

it('HS2-R7ATJS treats a tab as clipped only when part of it is outside the strip', () => {
  expect(tabClippedByStrip({ left: 100, right: 400 }, strip)).toBe(false);
  expect(tabClippedByStrip({ left: 99.6, right: 400.4 }, strip)).toBe(false);
  expect(tabClippedByStrip({ left: 300, right: 401 }, strip)).toBe(true);
  expect(tabClippedByStrip({ left: 99, right: 200 }, strip)).toBe(true);
  expect(tabClippedByStrip({ left: 50, right: 450 }, strip)).toBe(true);
});
