import { afterEach, describe, expect, it, vi } from 'vitest';

import { createRenderMetrics, renderPassOrigin } from './render-metrics';

class FakeMutationObserver {
  static latest?: FakeMutationObserver;
  records: MutationRecord[] = [];
  constructor(callback: MutationCallback) {
    void callback;
    FakeMutationObserver.latest = this;
  }
  disconnect = vi.fn();
  observe = vi.fn();
  takeRecords() {
    return this.records.splice(0);
  }
}

describe('render metrics', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    FakeMutationObserver.latest = undefined;
  });

  it('counts render passes and pending DOM mutations and can reset its budget', () => {
    vi.stubGlobal('MutationObserver', FakeMutationObserver);
    const root = {} as Element;
    const metrics = createRenderMetrics(root);
    const observer = FakeMutationObserver.latest!;

    metrics.recordPass();
    observer.records.push({} as MutationRecord, {} as MutationRecord);
    expect(metrics.snapshot()).toEqual({ passes: 1, mutations: 2 });

    observer.records.push({} as MutationRecord);
    metrics.reset();
    expect(metrics.snapshot()).toEqual({ passes: 0, mutations: 0 });
    metrics.disconnect();
    expect(observer.observe).toHaveBeenCalledWith(root, expect.objectContaining({ subtree: true }));
    expect(observer.disconnect).toHaveBeenCalledOnce();
  });

  it('records pass origins only after a tracing reset, bounded and cleared by a plain reset (HS2-FJG36Y)', () => {
    vi.stubGlobal('MutationObserver', FakeMutationObserver);
    const metrics = createRenderMetrics({} as Element);

    metrics.recordPass();
    expect(metrics.origins()).toEqual([]);

    metrics.reset({ trace: true });
    metrics.recordPass();
    expect(metrics.snapshot()).toEqual({ passes: 1, mutations: 0 });
    expect(metrics.origins()).toHaveLength(1);
    expect(metrics.origins()[0]).toContain('render-metrics.test.ts');
    for (let index = 0; index < 30; index += 1) metrics.recordPass();
    expect(metrics.snapshot().passes).toBe(31);
    expect(metrics.origins()).toHaveLength(20);

    metrics.reset({ trace: true });
    expect(metrics.origins()).toEqual([]);
    metrics.reset();
    metrics.recordPass();
    expect(metrics.origins()).toEqual([]);
  });

  it('reduces a render stack to the app frames that wrote the signal (HS2-FJG36Y)', () => {
    const stack = [
      'Error',
      '    at Object.recordPass (http://127.0.0.1:5173/src/render-metrics.ts:55:7)',
      '    at HotSheetApp (http://127.0.0.1:5173/src/features/hot-sheet-app.tsx:224:20)',
      '    at http://127.0.0.1:5173/src/controlled-open.ts:28:20',
      '    at runRenderPass (http://127.0.0.1:5173/@fs/tmp/vite/deps/chunk-A.js?v=1:1649:14)',
      '    at l.set (http://127.0.0.1:5173/node_modules/.vite/deps/chunk-B.js:188:7)',
      '    at performGalleryReset (http://127.0.0.1:5173/src/features/gallery.tsx:209:5)',
      '    at HTMLButtonElement.<anonymous> (http://127.0.0.1:5173/src/components/attachment-gallery-interactions.ts:64:16)',
    ].join('\n');

    expect(renderPassOrigin(stack)).toBe(
      'HotSheetApp (src/features/hot-sheet-app.tsx:224:20) < src/controlled-open.ts:28:20 < ' +
        'performGalleryReset (src/features/gallery.tsx:209:5) < ' +
        'HTMLButtonElement.<anonymous> (src/components/attachment-gallery-interactions.ts:64:16)',
    );
    expect(renderPassOrigin(stack, 1)).toBe('HotSheetApp (src/features/hot-sheet-app.tsx:224:20)');
    expect(renderPassOrigin(undefined)).toBe('');
  });
});
