import { effect } from 'kerfjs';
import { describe, expect, it, vi } from 'vitest';

import { Api, type ChangeEvent } from './api';
import { createProjectJobs } from './project-jobs';
import { remoteCheckoutPath, remoteProjectId } from './remote-projects/identity';
import { defined } from './test-defined';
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
      expect(jobs.resources.value[a.id]?.state.value.page?.jobs[0]?.title).toBe('Host A');
      expect(jobs.resources.value[b.id]?.state.value.page?.jobs[0]?.title).toBe('Host B');
      expect(seen).toContain('Host A');
      // HS2-DYQ20F: the path names the browser project, which the remote bridge translates.
      expect(fetch.mock.calls.map(([input]) => urlOf(input))).toEqual([
        `/host-a/checkouts/${encodeURIComponent(a.id)}/jobs`,
        `/host-b/checkouts/${encodeURIComponent(b.id)}/jobs`,
      ]);
      const old = jobs.resources.peek()[a.id];
      jobs.drop(a.id);
      expect(jobs.resources.peek()[a.id]).toBeUndefined();
      await jobs.resync(a);
      expect(jobs.resources.peek()[a.id]).not.toBe(old);
      await jobs.resync({ ...a, apiPath: '/host-b' });
      expect(jobs.resources.peek()[a.id]?.state.peek().page?.jobs[0]?.title).toBe('Host B');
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
      expect(feed.entries[0]?.stream).toBe('err');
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

describe('HS2-DYQ20F remote project Jobs through the bridge', () => {
  it('routes every request by the browser project id and matches pages and events by the native checkout', async () => {
    const project = { id: remoteProjectId('01M7S5JGSGWFWB3A2WHJ0P2NTC', 'native'), apiPath: '/remote' };
    const job = demoJob({ checkout_id: 'native', status: 'succeeded', liveness: 'finished' });
    let title = 'First read';
    const fetch = vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => {
      const url = urlOf(input);
      // The real bridge's translation refuses any path not naming this tab (the 403 this ticket fixes).
      const [pathname, query] = url.slice('/remote'.length).split('?', 2);
      if (!remoteCheckoutPath(defined(pathname), query, project.id, 'native'))
        return new Response(JSON.stringify({ error: 'This tab belongs to a different remote project.' }), {
          status: 403,
        });
      if (defined(pathname).endsWith('/dismiss')) return new Response(JSON.stringify({ id: job.id, dismissed: true }));
      return new Response(
        JSON.stringify({ checkout_id: 'native', epoch: 'e', cursor: 1, unreadable: [], jobs: [{ ...job, title }] }),
      );
    });
    const jobs = createProjectJobs();
    try {
      await jobs.resync(project);
      const resource = jobs.resources.peek()[project.id]!;
      expect(resource.state.peek().error).toBeUndefined();
      expect(resource.state.peek().page?.jobs[0]?.title).toBe('First read');
      title = 'After event';
      await jobs.events(project, [{ kind: 'jobs_changed', store: 'native', cursor: 2 } as ChangeEvent]);
      expect(resource.state.peek().page?.jobs[0]?.title).toBe('After event');
      await jobs.events(project, [{ kind: 'jobs_changed', store: project.id, cursor: 3 } as ChangeEvent]);
      expect(fetch).toHaveBeenCalledTimes(2);
      expect(await resource.act(job.id, 'dismiss')).toBeUndefined();
      expect(urlOf(defined(fetch.mock.calls[2])[0])).toBe(
        `/remote/checkouts/${encodeURIComponent(project.id)}/jobs/${job.id}/dismiss`,
      );
    } finally {
      jobs.dispose();
      fetch.mockRestore();
    }
  });
});
