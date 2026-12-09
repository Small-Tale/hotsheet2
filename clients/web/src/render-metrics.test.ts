import { afterEach, describe, expect, it, vi } from 'vitest';

import { createRenderMetrics, describeMutation, renderPassOrigin } from './render-metrics';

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

// Minimal node shapes for `describeMutation`; the unit project has no DOM (HS2-E86RR6).
function element(
  localName: string,
  attributes: Partial<Record<string, string>> = {},
  parentNode: Node | null = null,
): Node {
  return {
    nodeType: 1,
    nodeName: localName.toUpperCase(),
    localName,
    id: attributes.id ?? '',
    className: attributes.class ?? '',
    getAttribute: (name: string) => attributes[name] ?? null,
    hasAttribute: (name: string) => name in attributes,
    parentNode,
  } as unknown as Node;
}
function text(parentNode: Node): Node {
  return { nodeType: 3, nodeName: '#text', textContent: 'Customer words', parentNode } as unknown as Node;
}
const nodes = (...items: Node[]) => items as unknown as NodeList;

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

  it('names traced mutations by element path, bounded and cleared by a plain reset (HS2-E86RR6)', () => {
    vi.stubGlobal('MutationObserver', FakeMutationObserver);
    const app = element('div', { id: 'app' });
    const list = element('div', { 'data-component': 'list' }, app);
    const span = element('span', { class: 'ticket-row__title extra' }, list);
    const metrics = createRenderMetrics(app as Element);
    const observer = FakeMutationObserver.latest!;
    const record = { type: 'attributes', target: span, attributeName: 'style' } as unknown as MutationRecord;

    observer.records.push(record);
    expect(metrics.mutationTargets()).toEqual([]);

    metrics.reset({ trace: true });
    observer.records.push(record);
    expect(metrics.mutationTargets()).toEqual(['attributes div[data-component=list] > span.ticket-row__title [style]']);
    expect(metrics.snapshot()).toEqual({ passes: 0, mutations: 1 });
    for (let index = 0; index < 30; index += 1) observer.records.push(record);
    expect(metrics.snapshot().mutations).toBe(31);
    expect(metrics.mutationTargets()).toHaveLength(20);

    metrics.reset();
    observer.records.push(record);
    expect(metrics.mutationTargets()).toEqual([]);
  });

  it('describes text and child-list mutations without their content (HS2-E86RR6)', () => {
    const app = element('div', { id: 'app' });
    const paragraph = element('p', {}, app);
    const words = text(paragraph);
    const section = element('section');
    const base = { attributeName: null, addedNodes: nodes(), removedNodes: nodes() };

    const characterData = describeMutation({ ...base, type: 'characterData', target: words });
    expect(characterData).toBe('characterData div#app > p > #text');
    expect(characterData).not.toContain('Customer');
    expect(
      describeMutation({
        ...base,
        type: 'childList',
        target: app,
        addedNodes: nodes(section),
        removedNodes: nodes(words),
      }),
    ).toBe('childList div#app +section -#text');
    expect(describeMutation({ ...base, type: 'childList', target: app })).toBe('childList div#app');
    expect(describeMutation({ ...base, type: 'attributes', target: app, attributeName: null })).toBe(
      'attributes div#app []',
    );
  });
});
