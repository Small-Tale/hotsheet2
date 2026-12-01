import { signal } from 'kerfjs';

import type { HostCpuFeed } from './host-cpu-feed';

/** The only fast feed for the shown sidebar. A switch aborts and forgets the previous host. */
export function createSidebarHostCpu(makeFeed: (apiPath: string) => HostCpuFeed) {
  const active = signal<{ apiPath: string; feed: HostCpuFeed } | undefined>(undefined);

  function select(apiPath: string | undefined) {
    const previous = active.peek();
    if (previous?.apiPath === apiPath) return;
    previous?.feed.stop();
    if (apiPath === undefined) {
      active.value = undefined;
      return;
    }
    const feed = makeFeed(apiPath);
    active.value = { apiPath, feed };
    feed.start();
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
