import { signal } from 'kerfjs';

import type { HostCpuFeed } from './host-cpu-feed';
import { type CpuCoreLayout, cpuCoreLayout } from './host-gauges';
import { afterBrowserPaint } from './project-activation';
import { isRemoteProjectId, parseRemoteProjectId } from './remote-projects/identity';

/**
 * HS2-A7E4H1: the machine a project's live CPU feed reads. Local projects share this computer; a remote project's
 * machine is its reviewed binding, so its sibling projects share one layout.
 */
export function sidebarCpuHostKey(projectId: string): string {
  if (!isRemoteProjectId(projectId)) return 'local';
  const remote = parseRemoteProjectId(projectId);
  return remote ? `remote:${remote.bindingId}` : projectId;
}

/**
 * The only fast feed for the shown sidebar. A switch aborts and forgets the previous host's feed, but keeps its
 * per-core layout under its host key (HS2-A7E4H1), so returning to that host, or to another project it serves,
 * draws the per-core meter at once while the new feed waits for its first live frame.
 */
export function createSidebarHostCpu(makeFeed: (apiPath: string) => HostCpuFeed, afterPaint = afterBrowserPaint) {
  const feeds = createSidebarHostFeed(makeFeed, afterPaint);
  const layouts = new Map<string, CpuCoreLayout>();
  let shown: { apiPath: string; hostKey: string } | undefined;

  function select(apiPath: string | undefined, hostKey: string | undefined = apiPath) {
    if (shown && shown.apiPath !== apiPath) {
      const layout = cpuCoreLayout(feeds.peek(shown.apiPath)?.frame);
      if (layout) layouts.set(shown.hostKey, layout);
    }
    shown = apiPath === undefined || hostKey === undefined ? undefined : { apiPath, hostKey };
    feeds.select(apiPath);
  }

  return {
    select,
    reading: feeds.reading,
    /** The last core layout seen for this host before the sidebar left it; never a request. */
    coreLayout: (hostKey: string): CpuCoreLayout | undefined => layouts.get(hostKey),
    dispose: () => {
      select(undefined);
    },
  };
}

export function createSidebarHostFeed<State>(
  makeFeed: (apiPath: string) => { start(): void; stop(): void; state: { value: State; peek?: () => State } },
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

  /** The selected feed's state without subscribing, for bookkeeping inside a caller's effect. */
  function peek(apiPath: string) {
    const selected = active.peek();
    if (selected?.apiPath !== apiPath) return undefined;
    const { state } = selected.feed;
    return state.peek ? state.peek() : state.value;
  }

  return {
    select,
    reading,
    peek,
    dispose: () => {
      select(undefined);
    },
  };
}
