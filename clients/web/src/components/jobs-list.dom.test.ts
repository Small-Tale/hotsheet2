import { afterEach, describe, expect, it, vi } from 'vitest';

import { wireJobs } from '../interactions/jobs';
import { createJobsResource } from '../jobs-resource';
import * as external from '../open-external';
import { demoJob } from '../ux-demo/jobs-fixtures';
import { TicketBoard } from './ticket-board';
import { collectionSelectAll } from './ticket-collection-interactions';
import { TicketList } from './ticket-list';
import type { TicketRowProps } from './ticket-row';
import { WorkerColumns } from './worker-columns';

afterEach(() => {
  document.body.replaceChildren();
  vi.restoreAllMocks();
});
const ticket: TicketRowProps = {
  slug: 'HS2-SYNTHETIC',
  title: 'Synthetic ticket',
  status: 'started',
  priority: 'default',
  category: 'task',
  tags: [],
};

describe('HS2-JR20NM Jobs through shipped ticket parents', () => {
  it.each(['list', 'board'])(
    'keeps Job actions out of %s selection and supports programmatic state then interaction',
    async (kind) => {
      const job = demoJob();
      const transport = {
        jobs: vi
          .fn()
          .mockResolvedValue({ checkout_id: job.checkout_id, epoch: 'epoch', cursor: 1, jobs: [job], unreadable: [] }),
        jobFeed: vi.fn().mockResolvedValue({
          cursor: 1,
          entries: [{ seq: 1, at_ms: 123, stream: 'out', text: '<script>synthetic output</script>' }],
        }),
        cancelJob: vi.fn().mockResolvedValue(job),
        dismissJob: vi.fn().mockResolvedValue(undefined),
      };
      const resource = createJobsResource('project', job.checkout_id, transport);
      await resource.refresh();
      const host = document.createElement('main');
      document.body.append(host);
      const render = () => {
        const jobs = { projectId: 'project', state: resource.state.peek(), now: job.created_ms };
        host.innerHTML = String(
          kind === 'list'
            ? TicketList({ tickets: [ticket], jobs })
            : TicketBoard({ columns: [{ id: 'started', title: 'Started', tickets: [ticket], jobs }] }),
        );
      };
      render();
      const stop = wireJobs(host, () => resource);
      const open = vi.spyOn(external, 'openExternal').mockReturnValue(null);
      const summary = () => host.querySelector<HTMLElement>('[data-component="job-summary"]')!;
      const click = (action: string) => {
        summary().querySelector<HTMLButtonElement>(`[data-action="${action}"]`)!.click();
      };
      expect(summary().closest('[role="listbox"]')).toBeNull();
      expect(summary().querySelector('[role="option"], [draggable="true"]')).toBeNull();
      const selection = host.querySelector<HTMLElement>('[data-ticket-selection-root]')!;
      expect(collectionSelectAll(selection).slugs).toEqual([ticket.slug]);
      click('toggle-job');
      await resource.refresh();
      render();
      expect(summary().querySelector('[aria-expanded="true"]')).not.toBeNull();
      // HS2-JYXWZ1: expanding shows a collapsed, counted Output; opening it reads the feed.
      expect(transport.jobFeed).not.toHaveBeenCalled();
      const output = summary().querySelector<HTMLDetailsElement>('[data-job-output]')!;
      expect(output.open).toBe(false);
      expect(output.querySelector('summary')?.textContent).toContain('1 line');
      output.open = true;
      output.dispatchEvent(new Event('toggle'));
      await vi.waitFor(() => {
        expect(resource.state.peek().details[job.id]?.feed).toBeDefined();
      });
      render();
      expect(transport.jobFeed).toHaveBeenCalledOnce();
      expect(summary().querySelector<HTMLDetailsElement>('[data-job-output]')!.open).toBe(true);
      expect(summary().textContent).toContain('<script>synthetic output</script>');
      expect(summary().querySelector('script')).toBeNull();
      click('open-job-url');
      expect(open).toHaveBeenCalledWith(job.url, '_blank', 'noopener,noreferrer');
      click('cancel-job');
      expect(transport.cancelJob).toHaveBeenCalledOnce();
      resource.toggle(job.id);
      render();
      expect(summary().querySelector('[aria-expanded="false"]')).not.toBeNull();
      click('toggle-job');
      render();
      expect(summary().querySelector('[aria-expanded="true"]')).not.toBeNull();
      stop();
      stop();
      click('toggle-job');
      expect(resource.state.peek().details[job.id]?.expanded).toBe(true);
      resource.dispose();
    },
  );
  it('HS2-0NYXW7 shows two CI watches on one run as one Started Job and dismisses both', async () => {
    const ci = (id: string, sha: string, run: string) =>
      demoJob({
        id,
        title: `CI on main for ${sha}`,
        kind: { family: 'watch', name: 'github-actions' },
        job_key: 'github:synthetic/repo:main:ci.yml',
        status: 'succeeded',
        liveness: 'finished',
        created_ms: 1_800_000_000_000 + Number(id.slice(-1)),
        latest: { run_id: run, run_attempt: '1' },
      });
    let jobs = [
      ci('01M6FXNGCHPJB35XDTCDS5VSN1', '857dc0c', '4776'),
      ci('01M6FXNGCHPJB35XDTCDS5VSN2', '8c88cd7', '4776'),
    ];
    const transport = {
      jobs: vi.fn(() =>
        Promise.resolve({
          checkout_id: jobs[0]?.checkout_id ?? 'demo-checkout',
          epoch: 'e',
          cursor: 1,
          jobs,
          unreadable: [],
        }),
      ),
      jobFeed: vi.fn(),
      cancelJob: vi.fn(),
      dismissJob: vi.fn((_checkout: string, id: string) => {
        jobs = jobs.filter((job) => job.id !== id);
        return Promise.resolve(undefined);
      }),
    };
    const resource = createJobsResource('project', 'demo-checkout', transport);
    await resource.refresh();
    const host = document.createElement('main');
    document.body.append(host);
    const render = () => {
      host.innerHTML = String(
        TicketBoard({
          columns: [
            {
              id: 'started',
              title: 'Started',
              tickets: [ticket],
              jobs: { projectId: 'project', state: resource.state.peek(), now: 0 },
            },
          ],
        }),
      );
      return Array.from(host.querySelectorAll<HTMLElement>('[data-component="job-summary"]'));
    };
    const [merged, ...rest] = render();
    expect(rest).toHaveLength(0);
    expect(merged.querySelector('[data-job-title]')?.textContent).toBe('CI on main for 8c88cd7');
    expect(merged.querySelector('[data-job-more]')?.textContent.trim()).toBe('+1');
    expect(merged.querySelector('[data-action="toggle-job"]')?.getAttribute('aria-label')).toBe(
      'Expand CI on main for 8c88cd7 +1',
    );
    expect(merged.querySelector('[data-job-title]')?.getAttribute('title')).toBe(
      'CI on main for 8c88cd7, CI on main for 857dc0c',
    );
    expect(merged.querySelector('[role="group"]')?.getAttribute('aria-label')).toContain(
      'CI on main for 8c88cd7, CI on main for 857dc0c:',
    );
    const stop = wireJobs(host, () => resource);
    resource.toggle('01M6FXNGCHPJB35XDTCDS5VSN2');
    render()[0].querySelector<HTMLButtonElement>('[data-action="dismiss-job"]')!.click();
    await vi.waitFor(() => {
      expect(transport.dismissJob).toHaveBeenCalledTimes(2);
    });
    await vi.waitFor(() => {
      expect(resource.state.peek().page?.jobs).toEqual([]);
    });
    expect(render()).toHaveLength(0);
    stop();
    resource.dispose();
  });
  it('HS2-1ZVWK0 leaves the CI run metadata out of an expanded Started Job and labels other values', () => {
    const watch = demoJob({
      kind: { family: 'watch', name: 'github-actions' },
      latest: {
        current_step: 'Build',
        run_attempt: '1',
        run_head_sha: 'f6c37db',
        run_id: '4776',
        run_status: 'in_progress',
      },
    });
    const runner = demoJob({
      id: '01M6FXNGCHPJB35XDTCDS5VSN8',
      kind: { family: 'owned', name: 'vitest' },
      latest: { passed: '12', failed: '1' },
    });
    document.body.innerHTML = String(
      TicketBoard({
        columns: [
          {
            id: 'started',
            title: 'Started',
            tickets: [ticket],
            jobs: {
              projectId: 'project',
              now: 0,
              state: {
                loading: false,
                details: { [watch.id]: { expanded: true }, [runner.id]: { expanded: true } },
                page: { checkout_id: watch.checkout_id, epoch: 'e', cursor: 1, jobs: [watch, runner], unreadable: [] },
              },
            },
          },
        ],
      }),
    );
    const [ci, tests] = Array.from(document.querySelectorAll<HTMLElement>('[data-component="job-summary"]'));
    for (const raw of ['current_step', 'run_attempt', 'run_head_sha', 'run_id', 'run_status', 'f6c37db', '4776'])
      expect(ci.textContent).not.toContain(raw);
    expect(ci.querySelector('[data-key^="latest:"]')).toBeNull();
    expect(Array.from(tests.querySelectorAll('[data-key^="latest:"]'), (node) => node.textContent.trim())).toEqual([
      'Passed: 12',
      'Failed: 1',
    ]);
  });
  it('HS2-JYXWZ1 shows no Output section for a Job that never wrote output, and counts lines otherwise', () => {
    const render = (next_seq: number) => {
      const job = demoJob({ kind: { family: 'watch', name: 'github-actions' }, feed: { first_seq: 1, next_seq } });
      document.body.innerHTML = String(
        TicketList({
          tickets: [ticket],
          jobs: {
            projectId: 'project',
            now: 0,
            state: {
              loading: false,
              details: { [job.id]: { expanded: true } },
              page: { checkout_id: job.checkout_id, epoch: 'epoch', cursor: 1, jobs: [job], unreadable: [] },
            },
          },
        }),
      );
      return document.querySelector<HTMLElement>('[data-component="job-summary"]')!;
    };
    let summary = render(1);
    expect(summary.querySelector('[data-job-output]')).toBeNull();
    expect(summary.textContent).not.toContain('Output');
    expect(summary.textContent).not.toContain('No output yet');
    summary = render(4);
    const output = summary.querySelector<HTMLDetailsElement>('[data-job-output]')!;
    expect(output.open).toBe(false);
    expect(output.querySelector('summary')?.textContent).toMatch(/Output\s*3 lines/u);
    expect(output.querySelector('[data-key^="feed:"]')).toBeNull();
  });
  it('HS2-GS868H marks an ETA estimate in the Started card text and its accessible names', () => {
    const job = demoJob({
      status: 'waiting',
      progress: { fraction: 0, indeterminate: true },
      eta: { finish_at_ms: 1_800_000_100_000, source: 'producer' },
    });
    const state = {
      loading: false,
      details: {},
      page: { checkout_id: job.checkout_id, epoch: 'epoch', cursor: 1, jobs: [job], unreadable: [] },
    };
    const render = (now: number) => {
      document.body.innerHTML = String(
        TicketBoard({
          columns: [{ id: 'started', title: 'Started', tickets: [ticket], jobs: { projectId: 'project', state, now } }],
        }),
      );
      return document.querySelector<HTMLElement>('[data-component="job-summary"]')!;
    };
    let summary = render(1_800_000_040_000);
    expect(summary.textContent).toContain('Waiting · ~40% · ~1m');
    expect(summary.querySelector('[aria-label]')?.getAttribute('aria-label')).toContain('estimated 40%');
    expect(summary.textContent).not.toContain('estimated');
    // The next render-clock tick moves the estimate with the countdown.
    summary = render(1_800_000_070_000);
    expect(summary.textContent).toContain('Waiting · ~70% · ~1m');
  });
  it('HS2-DYQ20F shows a failed Jobs read as a retryable banner without the raw server message', async () => {
    const job = demoJob();
    const jobs = vi
      .fn()
      .mockRejectedValueOnce(new Error('This tab belongs to a different remote project.'))
      .mockResolvedValue({ checkout_id: job.checkout_id, epoch: 'epoch', cursor: 1, jobs: [job], unreadable: [] });
    const resource = createJobsResource('project', job.checkout_id, {
      jobs,
      jobFeed: () => Promise.resolve({ cursor: 0, entries: [] }),
      cancelJob: () => Promise.resolve(job),
      dismissJob: () => Promise.resolve(undefined),
    });
    await resource.refresh();
    const host = document.createElement('main');
    document.body.append(host);
    const render = () => {
      host.innerHTML = String(
        TicketBoard({
          columns: [
            {
              id: 'started',
              title: 'Started',
              tickets: [ticket],
              jobs: { projectId: 'project', state: resource.state.peek(), now: 0 },
            },
          ],
        }),
      );
    };
    render();
    const banner = host.querySelector<HTMLElement>('[data-jobs-error]')!;
    expect(banner.textContent).toContain('Jobs could not be loaded.');
    expect(host.textContent).not.toContain('different remote project');
    const stop = wireJobs(host, (id) => (id === 'project' ? resource : undefined));
    banner.querySelector<HTMLButtonElement>('[data-action="retry-jobs"]')!.click();
    await vi.waitFor(() => {
      expect(resource.state.peek().page?.jobs).toHaveLength(1);
    });
    render();
    expect(host.querySelector('[data-jobs-error]')).toBeNull();
    expect(host.querySelector('[data-component="job-summary"]')).not.toBeNull();
    expect(jobs).toHaveBeenCalledTimes(2);
    stop();
    resource.dispose();
  });
  it('HS2-JR20NM sends a refused action through the toast callback, not an inline outcome', async () => {
    const job = demoJob();
    const resource = createJobsResource('project', job.checkout_id, {
      jobs: () =>
        Promise.resolve({ checkout_id: job.checkout_id, epoch: 'epoch', cursor: 1, jobs: [job], unreadable: [] }),
      jobFeed: () => Promise.resolve({ cursor: 0, entries: [] }),
      cancelJob: () => Promise.reject(new Error('Synthetic permission refusal')),
      dismissJob: () => Promise.resolve(undefined),
    });
    await resource.refresh();
    resource.toggle(job.id);
    const host = document.createElement('main');
    document.body.append(host);
    host.innerHTML = String(
      TicketList({ tickets: [], jobs: { projectId: 'project', state: resource.state.peek(), now: 0 } }),
    );
    const showFailure = vi.fn();
    const stop = wireJobs(host, () => resource, showFailure);
    host.querySelector<HTMLButtonElement>('[data-action="cancel-job"]')!.click();
    await vi.waitFor(() => {
      expect(showFailure).toHaveBeenCalledWith('Synthetic permission refusal');
    });
    expect(resource.state.peek().page?.jobs[0].status).toBe('running');
    expect(host.querySelector('[role="alert"]')).toBeNull();
    stop();
    resource.dispose();
  });
  it('does not cover a Job-only board with the empty-ticket overlay', () => {
    const job = demoJob();
    const markup = String(
      TicketBoard({
        columns: [
          {
            id: 'started',
            title: 'Started',
            tickets: [],
            jobs: {
              projectId: 'project',
              now: 0,
              state: {
                loading: false,
                details: {},
                page: { checkout_id: job.checkout_id, epoch: 'epoch', cursor: 1, jobs: [job], unreadable: [] },
              },
            },
          },
        ],
        emptyState: { kind: 'project' },
      }),
    );
    expect(markup).not.toContain('ticket-board__empty');
    expect(markup).toContain('data-component="job-summary"');
  });
  it.each([{ loading: true }, { loading: false, error: 'Hosting server unavailable' }])(
    'keeps Job loading and read errors visible on an empty board',
    (state) => {
      const markup = String(
        TicketBoard({
          columns: [
            {
              id: 'started',
              title: 'Started',
              tickets: [],
              jobs: {
                projectId: 'project',
                now: 0,
                state: { ...state, details: {} },
              },
            },
          ],
          emptyState: { kind: 'project' },
        }),
      );
      expect(markup).not.toContain('ticket-board__empty');
      expect(markup).toContain('aria-label="Jobs"');
    },
  );
});

describe('HS2-3Y8HQF System Jobs through the Workers parent', () => {
  it('routes identical Job ids to their host and keeps actions outside ticket selection', async () => {
    const job = demoJob();
    const create = () => {
      const cancelJob = vi.fn().mockResolvedValue(job);
      const resource = createJobsResource('project', job.checkout_id, {
        jobs: async () => ({ checkout_id: job.checkout_id, epoch: 'epoch', cursor: 1, jobs: [job], unreadable: [] }),
        jobFeed: async () => ({ cursor: 0, entries: [] }),
        cancelJob,
        dismissJob: async () => undefined,
      });
      return { resource, cancelJob };
    };
    const local = create(),
      remote = create();
    await Promise.all([local.resource.refresh(), remote.resource.refresh()]);
    remote.resource.toggle(job.id);
    const host = document.createElement('main');
    document.body.append(host);
    host.innerHTML = String(
      WorkerColumns({
        views: [],
        details: {},
        ticketRow: () => ticket,
        loading: false,
        sourceErrors: [],
        sources: [],
        layout: 'grid',
        systems: [
          {
            id: 'local',
            label: 'Local',
            projects: [{ name: 'Project', projectId: 'local-project', state: local.resource.state.peek(), now: 0 }],
          },
          {
            id: 'remote',
            label: 'Remote',
            projects: [{ name: 'Project', projectId: 'remote-project', state: remote.resource.state.peek(), now: 0 }],
          },
        ],
      }),
    );
    const stop = wireJobs(host, (id) => (id === 'local-project' ? local.resource : remote.resource));
    const summary = host.querySelector('[data-system-column="remote"] [data-job-id]')!;
    expect(summary.closest('[role="listbox"]')).toBeNull();
    summary.querySelector<HTMLButtonElement>('[data-action="cancel-job"]')!.click();
    await Promise.resolve();
    expect(remote.cancelJob).toHaveBeenCalledWith(job.checkout_id, job.id);
    expect(local.cancelJob).not.toHaveBeenCalled();
    expect(host.querySelectorAll('[data-worker-column]')).toHaveLength(0);
    stop();
    local.resource.dispose();
    remote.resource.dispose();
  });
});
