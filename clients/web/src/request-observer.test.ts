import { expect, test, vi } from 'vitest';

import { observeRequest, setRequestObserver } from './request-observer';

test('HS2-PTM6FW keeps request completions and the active observer across replacement', () => {
  expect(observeRequest('GET', '/tickets')).toBeUndefined();
  const finishFirst = vi.fn();
  const finishNext = vi.fn();
  const first = vi.fn(() => finishFirst);
  const next = vi.fn(() => finishNext);
  const removeFirst = setRequestObserver(first);

  try {
    const finishInFlight = observeRequest('GET', '/tickets');
    expect(first).toHaveBeenCalledExactlyOnceWith('GET', '/tickets');
    expect(finishInFlight).toBe(finishFirst);

    const removeNext = setRequestObserver(next);
    try {
      removeFirst();
      expect(observeRequest('PATCH', '/tickets/fixture')).toBe(finishNext);
      expect(next).toHaveBeenCalledExactlyOnceWith('PATCH', '/tickets/fixture');
    } finally {
      removeNext();
    }

    expect(observeRequest('GET', '/tickets')).toBeUndefined();
    finishInFlight?.(undefined, { headers_ms: 3 });
    expect(finishFirst).toHaveBeenCalledExactlyOnceWith(undefined, { headers_ms: 3 });
    expect(finishNext).not.toHaveBeenCalled();
  } finally {
    removeFirst();
  }
});
