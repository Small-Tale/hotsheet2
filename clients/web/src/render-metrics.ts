export interface RenderMetricsSnapshot {
  passes: number;
  mutations: number;
}
export interface RenderMetricsResetOptions {
  /** Also record where each later pass came from, readable through `origins()` (HS2-FJG36Y). */
  trace?: boolean;
}
export interface RenderMetrics {
  recordPass(): void;
  reset(options?: RenderMetricsResetOptions): void;
  snapshot(): RenderMetricsSnapshot;
  /** The call-site origin of each pass since the last tracing reset; empty when not tracing. */
  origins(): string[];
  /**
   * The DOM mutations observed since the last tracing reset, each named by its target's element path
   * (HS2-E86RR6); empty when not tracing. Mutations made outside a render pass have no pass origin,
   * so this names the nodes an idle timer or a library wrote.
   */
  mutationTargets(): string[];
  disconnect(): void;
}

const MAX_TRACED_PASSES = 20;
const MAX_TRACED_MUTATIONS = 20;
const PATH_DEPTH = 4;
const ORIGIN_FRAMES = 8;

/**
 * Reduce a stack captured inside a render pass to the app frames that triggered it (HS2-FJG36Y).
 * Kerf runs a pass synchronously inside the signal write, so the writer is on the stack. Framework,
 * dependency and metrics frames are dropped, and the dev server origin is stripped, so a failing
 * zero-render assertion can name the write that caused an unexpected pass.
 */
export function renderPassOrigin(stack: string | undefined, frames = ORIGIN_FRAMES): string {
  return (stack ?? '')
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => line.startsWith('at '))
    .map((line) => line.slice(3).replace(/https?:\/\/[^/\s)]+\//g, ''))
    .filter((line) => !/node_modules|\/deps\/|render-metrics\.ts/.test(line))
    .slice(0, frames)
    .join(' < ');
}

function elementLabel(node: Node): string {
  if (node.nodeType !== 1) return node.nodeType === 3 ? '#text' : node.nodeName.toLowerCase();
  const element = node as Element;
  const component = element.getAttribute('data-component');
  const id = element.id ? `#${element.id}` : '';
  const className = typeof element.className === 'string' ? element.className.trim().split(/\s+/)[0] : '';
  return `${element.localName}${id}${component ? `[data-component=${component}]` : className ? `.${className}` : ''}`;
}

/**
 * Name a mutation by its target's nearest element path and what changed (HS2-E86RR6), without the
 * text or attribute values, which can hold ticket content.
 */
export function describeMutation(
  record: Pick<MutationRecord, 'type' | 'target' | 'attributeName' | 'addedNodes' | 'removedNodes'>,
): string {
  const labels: string[] = [];
  let node: Node | null = record.target;
  while (node && labels.length < PATH_DEPTH && node.nodeType !== 9) {
    labels.unshift(elementLabel(node));
    if (node.nodeType === 1 && ((node as Element).id === 'app' || (node as Element).hasAttribute('data-component')))
      break;
    node = node.parentNode;
  }
  const path = labels.join(' > ');
  if (record.type === 'attributes') return `attributes ${path} [${record.attributeName ?? ''}]`;
  if (record.type === 'characterData') return `characterData ${path}`;
  const added = Array.from(record.addedNodes, elementLabel);
  const removed = Array.from(record.removedNodes, elementLabel);
  return `childList ${path}${added.length ? ` +${added.join(',')}` : ''}${removed.length ? ` -${removed.join(',')}` : ''}`;
}

/** Development-only counters used by browser tests to enforce narrow Kerf updates. */
export function createRenderMetrics(root: Element): RenderMetrics {
  let passes = 0;
  let mutations = 0;
  let traced: string[] | undefined;
  let tracedMutations: string[] | undefined;
  const count = (records: MutationRecord[]) => {
    mutations += records.length;
    if (!tracedMutations) return;
    for (const record of records) {
      if (tracedMutations.length >= MAX_TRACED_MUTATIONS) return;
      tracedMutations.push(describeMutation(record));
    }
  };
  const observer = new MutationObserver(count);
  observer.observe(root, {
    attributes: true,
    characterData: true,
    childList: true,
    subtree: true,
  });

  return {
    recordPass() {
      passes += 1;
      if (!traced || traced.length >= MAX_TRACED_PASSES) return;
      // V8 keeps 10 frames by default, which ends inside Kerf's render before the signal writer.
      const limit = Error.stackTraceLimit;
      Error.stackTraceLimit = 40;
      const stack = new Error().stack;
      Error.stackTraceLimit = limit;
      traced.push(renderPassOrigin(stack));
    },
    reset(options) {
      passes = 0;
      mutations = 0;
      observer.takeRecords();
      traced = options?.trace ? [] : undefined;
      tracedMutations = options?.trace ? [] : undefined;
    },
    snapshot() {
      count(observer.takeRecords());
      return { passes, mutations };
    },
    origins() {
      return [...(traced ?? [])];
    },
    mutationTargets() {
      count(observer.takeRecords());
      return [...(tracedMutations ?? [])];
    },
    disconnect() {
      observer.disconnect();
    },
  };
}
