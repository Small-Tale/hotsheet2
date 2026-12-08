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
  disconnect(): void;
}

const MAX_TRACED_PASSES = 20;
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

/** Development-only counters used by browser tests to enforce narrow Kerf updates. */
export function createRenderMetrics(root: Element): RenderMetrics {
  let passes = 0;
  let mutations = 0;
  let traced: string[] | undefined;
  const observer = new MutationObserver((records) => {
    mutations += records.length;
  });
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
      traced = options?.trace ? [] : undefined;
      observer.takeRecords();
    },
    snapshot() {
      mutations += observer.takeRecords().length;
      return { passes, mutations };
    },
    origins() {
      return [...(traced ?? [])];
    },
    disconnect() {
      observer.disconnect();
    },
  };
}
