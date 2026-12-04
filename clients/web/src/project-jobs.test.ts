import { effect } from 'kerfjs';
import { describe, expect, it, vi } from 'vitest';

import { Api } from './api';
import { createProjectJobs } from './project-jobs';
import { remoteProjectId } from './remote-projects/identity';
import { demoJob } from './ux-demo/jobs-fixtures';

const urlOf = (input: RequestInfo | URL) =>
  typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;

describe('HS2-JR20NM hosting-project Job routing', () => {
  it('isolates equal checkout ids on different hosts, refills closed tabs and resets on a changed route', async () => {
    const fetch = vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => {
      const url = urlOf(input);
      return new Response(
        JSON.stringify({
          checkout_id: 'same',
          epoch: 'epoch',
          cursor: 1,
          unreadable: [],
          jobs: [demoJob({ checkout_id: 'same', title: url.startsWith('/host-a/') ? 'Host A' : 'Host B' })],
        }),
      );
    });
    const jobs = createProjectJobs();
    const a = { id: remoteProjectId('01M7S5JGSGWFWB3A2WHJ0P2NTC', 'same'), apiPath: '/host-a' };
    const b = { id: remoteProjectId('01M7S5JH74D4GDMHHFPTRD300Q', 'same'), apiPath: '/host-b' };
    const seen: Array<string | undefined> = [];
    const stop = effect(() => {
      seen.push(jobs.resources.value[a.id]?.state.value.page?.jobs[0]?.title);
    });
    try {
      await jobs.resync(a);
      await jobs.resync(b);
      expect(jobs.resources.value[a.id]?.state.value.page?.jobs[0].title).toBe('Host A');
      expect(jobs.resources.value[b.id]?.state.value.page?.jobs[0].title).toBe('Host B');
      expect(seen).toContain('Host A');
      expect(fetch.mock.calls.map(([input]) => urlOf(input))).toEqual([
        '/host-a/checkouts/same/jobs',
        '/host-b/checkouts/same/jobs',
      ]);
      const old = jobs.resources.peek()[a.id];
      jobs.drop(a.id);
      expect(jobs.resources.peek()[a.id]).toBeUndefined();
      await jobs.resync(a);
      expect(jobs.resources.peek()[a.id]).not.toBe(old);
      await jobs.resync({ ...a, apiPath: '/host-b' });
      expect(jobs.resources.peek()[a.id]?.state.peek().page?.jobs[0].title).toBe('Host B');
      jobs.dispose();
      await jobs.resync(a);
      expect(jobs.resources.value).toEqual({});
    } finally {
      stop();
      jobs.dispose();
      fetch.mockRestore();
    }
  });
  it('encodes checkout and Job ids, reports server time and parses feed/action responses', async () => {
    const job = demoJob();
    const replies = [
      { checkout_id: 'project / name', cursor: 1, epoch: 'epoch', jobs: [], unreadable: [] },
      {
        cursor: 8,
        entries: [{ seq: 8, at_ms: 123, stream: 'err', text: '<script>literal</script>' }],
        gap: { from_seq: 1, to_seq: 7 },
      },
      job,
      { id: job.id, dismissed: true },
    ];
    const fetch = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(
        async () =>
          new Response(JSON.stringify(replies.shift()), { headers: { date: 'Tue, 01 Dec 2026 12:00:00 GMT' } }),
      );
    try {
      const api = new Api('/host');
      const observed = vi.fn();
      await api.jobs('project / name', observed);
      const feed = await api.jobFeed('project / name', job.id, 7);
      expect(feed.entries[0].stream).toBe('err');
      await api.cancelJob('project / name', job.id);
      await api.dismissJob('project / name', job.id);
      expect(observed).toHaveBeenCalledOnce();
      expect(fetch.mock.calls.map(([input]) => urlOf(input))).toEqual([
        '/host/checkouts/project%20%2F%20name/jobs',
        `/host/checkouts/project%20%2F%20name/jobs/${job.id}/feed?after=7&limit=100`,
        `/host/checkouts/project%20%2F%20name/jobs/${job.id}/cancel`,
        `/host/checkouts/project%20%2F%20name/jobs/${job.id}/dismiss`,
      ]);
      expect(fetch.mock.calls.slice(2).map(([, init]) => init?.method)).toEqual(['POST', 'POST']);
    } finally {
      fetch.mockRestore();
    }
  });
});
