import { signal } from 'kerfjs';

import type { HostCpuFeed } from './host-cpu-feed';
import { afterBrowserPaint } from './project-activation';

/** The only fast feed for the shown sidebar. A switch aborts and forgets the previous host. */
export function createSidebarHostCpu(makeFeed: (apiPath: string) => HostCpuFeed, afterPaint = afterBrowserPaint) {
  return createSidebarHostFeed(makeFeed, afterPaint);
}

export function createSidebarHostFeed<State>(
  makeFeed: (apiPath: string) => { start(): void; stop(): void; state: { value: State } },
  afterPaint = afterBrowserPaint,
) {
  const active = signal<{ apiPath: string; feed: ReturnType<typeof makeFeed> } | undefined>(undefined);

  function select(apiPath: string | undefined) {
    const previous = active.peek();
    if (previous?.apiPath === apiPath) return;
    previous?.feed.stop();
    if (apiPath === undefined) {
      active.value = undefined;
      return;
    }
    const next = { apiPath, feed: makeFeed(apiPath) };
    active.value = next;
    // HS2-EQFKM2: let the cached project paint before starting its fast feed.
    void afterPaint().then(() => {
      if (active.peek() === next) next.feed.start();
    });
  }

  function reading(apiPath: string) {
    const selected = active.value;
    return selected?.apiPath === apiPath ? selected.feed.state.value : undefined;
  }

  return {
    select,
    reading,
    dispose: () => {
      select(undefined);
    },
  };
}
