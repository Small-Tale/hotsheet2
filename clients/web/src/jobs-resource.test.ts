import { describe, expect, it, vi } from 'vitest';

import type { ChangeEvent, JobFeedPage, JobsPage } from './api';
import type { ChangeEventKind } from './change-stream-protocol';
import { collectionShowsJobs, createJobsResource } from './jobs-resource';
import { remoteProjectId } from './remote-projects/identity';
import { demoJob } from './ux-demo/jobs-fixtures';

const job = demoJob();
const snapshot = (jobs = [job], epoch = 'epoch'): JobsPage => ({
  checkout_id: job.checkout_id,
  cursor: 2,
  epoch,
  jobs,
  unreadable: [],
});
const event = (cursor: number, store = job.checkout_id, kind: ChangeEventKind = 'jobs_changed'): ChangeEvent => ({
  cursor,
  store,
  kind,
  id: job.id,
  slug: '',
});
const output: JobFeedPage = {
  cursor: 1,
  entries: [{ seq: 1, at_ms: job.created_ms, stream: 'out', text: 'Synthetic output' }],
};
function setup(route?: string) {
  const transport = {
    jobs: vi.fn().mockResolvedValue(snapshot()),
    jobFeed: vi.fn().mockResolvedValue(output),
    cancelJob: vi.fn().mockResolvedValue(job),
    stopWatchingJob: vi.fn(),
    dismissJob: vi.fn().mockResolvedValue(undefined),
  };
  const resource = createJobsResource(route ?? 'browser-project', job.checkout_id, transport, undefined, route);
  return { transport, resource };
}
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((yes) => {
    resolve = yes;
  });
  return { promise, resolve };
}

describe('HS2-JR20NM Jobs resource', () => {
  it('reads only on relevant new events and resync, with no idle polling', async () => {
    vi.useFakeTimers();
    try {
      const { transport, resource } = setup();
      await resource.resync();
      await resource.applyEvents([event(10)]);
      await resource.applyEvents([event(10), event(9), event(11, 'other'), event(12, job.checkout_id, 'created')]);
      await vi.advanceTimersByTimeAsync(120_000);
      expect(transport.jobs).toHaveBeenCalledTimes(2);
      expect(transport.jobFeed).not.toHaveBeenCalled();
      await resource.resync();
      await resource.applyEvents([event(1)]);
      expect(transport.jobs).toHaveBeenCalledTimes(4);
      resource.dispose();
    } finally {
      vi.useRealTimers();
    }
  });
  it('uses the browser route and accepts only the native Jobs identity (HS2-DAQW7J)', async () => {
    const route = remoteProjectId('01M6FXNGCHPJB35XDTCDS5VSN5', job.checkout_id);
    const { transport, resource } = setup(route);
    try {
      await resource.refresh();
      expect(transport.jobs).toHaveBeenLastCalledWith(route, expect.any(Function));
      expect(resource.state.value.page?.checkout_id).toBe(job.checkout_id);

      expect(resource.applyEvents([event(3, route)])).toBeUndefined();
      expect(transport.jobs).toHaveBeenCalledTimes(1);
      await resource.applyEvents([event(3)]);
      expect(transport.jobs).toHaveBeenCalledTimes(2);

      const lastValidPage = resource.state.value.page;
      transport.jobs.mockResolvedValueOnce({ ...snapshot([]), checkout_id: route });
      await resource.applyEvents([event(4)]);
      expect(resource.state.value.error).toMatch(/another checkout/u);
      expect(resource.state.value.page).toBe(lastValidPage);

      resource.select(job.id);
      resource.output(job.id, true);
      expect(transport.jobFeed).toHaveBeenCalledExactlyOnceWith(route, job.id, 0);
      resource.output(job.id, false);
      await resource.act(job.id, 'cancel');
      expect(transport.cancelJob).toHaveBeenCalledExactlyOnceWith(route, job.id);
      expect(transport.jobs).toHaveBeenCalledTimes(4);
      expect(transport.jobs).toHaveBeenLastCalledWith(route, expect.any(Function));
      expect(resource.state.value.error).toBeUndefined();
    } finally {
      resource.dispose();
    }
  });
  it('coalesces bursts during a snapshot into one follow-up', async () => {
    const { transport, resource } = setup();
    const first = deferred<JobsPage>();
    transport.jobs.mockReturnValueOnce(first.promise);
    const read = resource.refresh();
    void resource.applyEvents([event(3)]);
    void resource.applyEvents([event(4)]);
    first.resolve(snapshot());
    await read;
    expect(transport.jobs).toHaveBeenCalledTimes(2);
  });
  it('HS2-YT619Z keeps an actual program start receipt through an older in-flight list read', async () => {
    const { transport, resource } = setup();
    await resource.refresh();
    const stale = deferred<JobsPage>();
    const settled = deferred<JobsPage>();
    transport.jobs.mockReturnValueOnce(stale.promise).mockReturnValueOnce(settled.promise);
    const reading = resource.refresh();
    const started = demoJob({ id: '01M6FXNGCHPJB35XDTCDS5VSN6', kind: { family: 'owned', name: 'project-command' } });
    const accepted = resource.recordStarted(started);
    expect(resource.state.value.page?.jobs).toEqual([started, job]);
    resource.select(started.id);
    stale.resolve(snapshot());
    await Promise.resolve();
    expect(resource.state.value.page?.jobs).toContain(started);
    expect(resource.state.value.selected).toBe(started.id);
    const finished = {
      ...started,
      status: 'succeeded' as const,
      liveness: 'finished' as const,
      revision: started.revision + 1,
    };
    settled.resolve(snapshot([finished, job]));
    await Promise.all([reading, accepted]);
    expect(resource.state.value.page?.jobs).toEqual([finished, job]);
    expect(resource.state.value.selected).toBe(started.id);
    expect(transport.jobs).toHaveBeenCalledTimes(3);
    expect(transport.jobFeed).not.toHaveBeenCalled();
    // A later old receipt must not replace the already-settled higher revision.
    transport.jobs.mockResolvedValueOnce(snapshot([finished, job]));
    const late = resource.recordStarted(started);
    expect(resource.state.value.page?.jobs).toEqual([finished, job]);
    await late;
    expect(() => resource.recordStarted({ ...started, checkout_id: 'another-host' })).toThrow(/another checkout/u);
    resource.dispose();
  });
  it('keeps a stale snapshot on error, rejects wrong checkout data, and recovers', async () => {
    const { transport, resource } = setup();
    await resource.refresh();
    transport.jobs.mockRejectedValueOnce(new Error('offline'));
    await resource.refresh();
    expect(resource.state.value.error).toBe('offline');
    expect(resource.state.value.page?.jobs).toEqual([job]);
    transport.jobs.mockResolvedValueOnce({ ...snapshot(), checkout_id: 'other' });
    await resource.refresh();
    expect(resource.state.value.error).toMatch(/another checkout/u);
    await resource.refresh();
    expect(resource.state.value.error).toBeUndefined();
  });
  it('reads bounded output only while selected with Output open; deselect and empty/refill reset it', async () => {
    const { transport, resource } = setup();
    transport.jobs.mockResolvedValue(snapshot([{ ...job, feed: { first_seq: 100, next_seq: 301 } }]));
    await resource.refresh();
    resource.select(job.id);
    expect(resource.state.value.selected).toBe(job.id);
    await resource.refresh();
    // HS2-JYXWZ1: selecting alone reads no feed; opening Output does.
    expect(transport.jobFeed).not.toHaveBeenCalled();
    resource.output(job.id, true);
    await resource.refresh();
    expect(transport.jobFeed).toHaveBeenLastCalledWith(job.checkout_id, job.id, 200);
    expect(resource.state.value.details[job.id]!.feed).toEqual(output);
    resource.select(undefined);
    transport.jobFeed.mockClear();
    await resource.refresh();
    expect(transport.jobFeed).not.toHaveBeenCalled();
    // HS2-XNTFMT: a selected Job the snapshot no longer lists leaves the selection, as a ticket does.
    resource.select(job.id);
    transport.jobFeed.mockClear();
    transport.jobs.mockResolvedValueOnce(snapshot([]));
    await resource.refresh();
    expect(resource.state.value.details).toEqual({});
    expect(resource.state.value.selected).toBeUndefined();
    await resource.refresh();
    expect(resource.state.value.details[job.id]).toEqual({});
    expect(resource.state.value.selected).toBeUndefined();
    // An unlisted Job selects nothing; reselecting the current one changes nothing.
    resource.select('missing');
    expect(resource.state.value.selected).toBeUndefined();
    resource.select(job.id);
    const selected = resource.state.value;
    resource.select(job.id);
    expect(resource.state.value).toBe(selected);
  });
  it('HS2-DNG7BQ keeps a selected merged row selected when its lead splits out', async () => {
    const ci = (id: string, run: string) =>
      demoJob({
        id,
        title: `CI on main for ${id.slice(-3)}`,
        kind: { family: 'watch', name: 'github-actions' },
        job_key: 'github:synthetic/repo:main:ci.yml',
        created_ms: 1_800_000_000_000 + Number(id.slice(-1)) * 1000,
        latest: { run_id: run, run_attempt: '1' },
      });
    const older = '01M6FXNGCHPJB35XDTCDS5VSN1',
      newer = '01M6FXNGCHPJB35XDTCDS5VSN2';
    const { transport, resource } = setup();
    transport.jobs.mockResolvedValueOnce(snapshot([ci(older, '4776'), ci(newer, '4776')]));
    await resource.refresh();
    // A row click selects the lead of the merged row.
    resource.select(newer);
    expect(resource.state.value.selectedRow?.members).toEqual([newer, older]);
    // A newer run covers the lead alone: it splits out, and the merged row stays selected.
    transport.jobs.mockResolvedValueOnce(snapshot([ci(older, '4776'), ci(newer, '4790')]));
    await resource.refresh();
    expect(resource.state.value.selected).toBe(older);
    expect(resource.state.value.selectedRow?.members).toEqual([older]);
    // Deselecting clears the row too.
    resource.select(undefined);
    expect(resource.state.value.selectedRow).toBeUndefined();
  });
  it('drops a pre-epoch feed reply and rereads the selected Job', async () => {
    const { transport, resource } = setup();
    await resource.refresh();
    const old = deferred<JobFeedPage>();
    transport.jobFeed.mockReturnValueOnce(old.promise);
    resource.select(job.id);
    resource.output(job.id, true);
    transport.jobs.mockResolvedValue(snapshot([job], 'restarted'));
    const read = resource.resync();
    await Promise.resolve();
    old.resolve({ cursor: 900, entries: [] });
    await read;
    expect(resource.state.value.details[job.id]!.feed).toEqual(output);
  });
  it('shows feed errors, retries on reselect, and ignores a deselected reply', async () => {
    const { transport, resource } = setup();
    await resource.refresh();
    transport.jobFeed.mockRejectedValueOnce(new Error('feed unavailable'));
    resource.select(job.id);
    resource.output(job.id, true);
    await Promise.resolve();
    await Promise.resolve();
    expect(resource.state.value.details[job.id]!.error).toBe('feed unavailable');
    resource.select(undefined);
    const pending = deferred<JobFeedPage>();
    transport.jobFeed.mockReturnValueOnce(pending.promise);
    resource.select(job.id);
    resource.select(undefined);
    pending.resolve(output);
    await Promise.resolve();
    expect(resource.state.value.details[job.id]!.feed).toBeUndefined();
  });
  it('HS2-JYXWZ1 reads Output only while open, across refreshes, close, reopen and a changed epoch', async () => {
    const { transport, resource } = setup();
    await resource.refresh();
    resource.output(job.id, true);
    expect(transport.jobFeed).not.toHaveBeenCalled();
    expect(resource.state.value.details[job.id]!.outputOpen).toBe(true);
    resource.select(job.id);
    await vi.waitFor(() => {
      expect(resource.state.value.details[job.id]!.feed).toEqual(output);
    });
    expect(transport.jobFeed).toHaveBeenCalledOnce();
    await resource.applyEvents([event(10)]);
    expect(transport.jobFeed).toHaveBeenCalledTimes(2);
    resource.output(job.id, true);
    expect(transport.jobFeed).toHaveBeenCalledTimes(2);
    resource.output(job.id, false);
    await resource.applyEvents([event(11)]);
    expect(transport.jobFeed).toHaveBeenCalledTimes(2);
    transport.jobs.mockResolvedValue(snapshot([job], 'restarted'));
    resource.output(job.id, true);
    await resource.resync();
    expect(resource.state.value.details[job.id]).toMatchObject({ outputOpen: true });
    expect(resource.state.value.selected).toBe(job.id);
    expect(transport.jobFeed).toHaveBeenCalledTimes(4);
    resource.output('missing', true);
    expect(resource.state.value.details.missing).toBeUndefined();
  });
  it('deduplicates actions, exposes server refusals, and never optimistically finishes', async () => {
    const { transport, resource } = setup();
    await resource.refresh();
    const pending = deferred<typeof job>();
    transport.cancelJob.mockReturnValueOnce(pending.promise);
    const action = resource.act(job.id, 'cancel');
    await resource.act(job.id, 'cancel');
    expect(transport.cancelJob).toHaveBeenCalledTimes(1);
    expect(resource.state.value.page?.jobs[0]?.status).toBe('running');
    pending.resolve(job);
    await action;
    transport.cancelJob.mockRejectedValueOnce(new Error('permission denied'));
    expect(await resource.act(job.id, 'cancel')).toBe('permission denied');
    expect(resource.state.value.details[job.id]!.busy).toBe(false);
    await resource.act(job.id, 'dismiss');
    expect(transport.dismissJob).not.toHaveBeenCalled();
  });
  it('dismisses only a terminal Job and takes the server list as authoritative', async () => {
    const { transport, resource } = setup();
    transport.jobs.mockResolvedValueOnce(snapshot([{ ...job, status: 'failed', liveness: 'finished' }]));
    await resource.refresh();
    transport.jobs.mockResolvedValueOnce(snapshot([]));
    await resource.act(job.id, 'dismiss');
    expect(transport.dismissJob).toHaveBeenCalledWith(job.checkout_id, job.id);
    expect(resource.state.value.page?.jobs).toEqual([]);
  });
  it('disposes during a pending read without resurrecting state or starting more work', async () => {
    const { transport, resource } = setup();
    const pending = deferred<JobsPage>();
    transport.jobs.mockReturnValueOnce(pending.promise);
    const read = resource.refresh();
    resource.dispose();
    pending.resolve(snapshot());
    await read;
    await resource.resync();
    expect(resource.state.value).toEqual({ loading: false, details: {} });
    expect(transport.jobs).toHaveBeenCalledTimes(1);
  });
});

describe('HS2-SWRKDM ticket collection Jobs region', () => {
  it('mounts only after the first read settles, then stays through refreshes, errors, empty and refill', async () => {
    const { transport, resource } = setup();
    const shown = () => collectionShowsJobs(resource.state.value);
    expect(shown()).toBe(false);
    const first = deferred<JobsPage>();
    transport.jobs.mockReturnValueOnce(first.promise);
    const read = resource.refresh();
    expect(resource.state.value.loading).toBe(true);
    expect(shown()).toBe(false);
    first.resolve(snapshot([]));
    await read;
    expect(shown()).toBe(true);
    const again = deferred<JobsPage>();
    transport.jobs.mockReturnValueOnce(again.promise);
    const refresh = resource.refresh();
    expect(resource.state.value.loading).toBe(true);
    expect(shown()).toBe(true);
    again.resolve(snapshot());
    await refresh;
    expect(shown()).toBe(true);
    resource.dispose();
    expect(shown()).toBe(false);
  });
  it('mounts for a first-read error so the failure stays visible', async () => {
    const { transport, resource } = setup();
    transport.jobs.mockRejectedValueOnce(new Error('offline'));
    await resource.refresh();
    expect(resource.state.value.page).toBeUndefined();
    expect(collectionShowsJobs(resource.state.value)).toBe(true);
  });
});
