import { afterEach, describe, expect, it, vi } from 'vitest';

import { type JobSelectionBindings, wireJobs } from '../interactions/jobs';
import { findSelectedJob } from '../job-selection';
import { canStopWatching, createJobsResource, type JobsResource } from '../jobs-resource';
import * as external from '../open-external';
import { defined } from '../test-defined';
import { demoJob } from '../ux-demo/jobs-fixtures';
import { jobInspectorPanel } from './job-inspector';
import { JobsList } from './jobs-list';
import { TicketBoard } from './ticket-board';
import { collectionSelectAll } from './ticket-collection-interactions';
import { TicketList } from './ticket-list';
import type { TicketRowProps } from './ticket-row';
import { WorkerColumns } from './worker-columns';

afterEach(() => {
  document.body.replaceChildren();
  vi.restoreAllMocks();
});
const statesOf = (resources: Readonly<Record<string, JobsResource>>) =>
  Object.fromEntries(Object.entries(resources).map(([id, resource]) => [id, resource.state.peek()]));
/** HS2-XNTFMT: the runtime's Job selection, reduced to the projects' resources. */
function selectionFor(resources: Readonly<Record<string, JobsResource>>): JobSelectionBindings {
  return {
    select: (projectId, id) => {
      for (const [other, resource] of Object.entries(resources)) if (other !== projectId) resource.select(undefined);
      defined(resources[projectId]).select(id);
    },
    selected: () => {
      const found = findSelectedJob(statesOf(resources));
      return (
        found && {
          projectId: found.projectId,
          id: found.group.lead.id,
          members: found.group.members.map((member) => member.id),
        }
      );
    },
  };
}
/** Render the selected Job's inspector (toolbar and content) beside the collection, as the shell does. */
function renderInspector(host: HTMLElement, resources: Readonly<Record<string, JobsResource>>, now = 0) {
  const found = findSelectedJob(statesOf(resources));
  const parts = jobInspectorPanel(found?.group, { projectId: found?.projectId ?? '', now, details: found?.details });
  let panel = host.querySelector<HTMLElement>('[data-test-job-inspector]');
  if (!panel) {
    panel = document.createElement('aside');
    panel.dataset.testJobInspector = '';
    host.append(panel);
  }
  panel.innerHTML = String(parts.toolbar.leading ?? '') + String(parts.content);
  return panel;
}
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
    'HS2-XNTFMT selects a %s Job as an option outside ticket selection and shows it in the inspector',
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
        stopWatchingJob: vi.fn(),
        dismissJob: vi.fn().mockResolvedValue(undefined),
      };
      const resource = createJobsResource('project', job.checkout_id, transport);
      const resources = { project: resource };
      await resource.refresh();
      const host = document.createElement('main');
      document.body.append(host);
      const collection = document.createElement('section');
      host.append(collection);
      const render = () => {
        const jobs = { projectId: 'project', state: resource.state.peek(), now: job.created_ms };
        collection.innerHTML = String(
          kind === 'list'
            ? TicketList({ tickets: [ticket], jobs })
            : TicketBoard({ columns: [{ id: 'started', title: 'Started', tickets: [ticket], jobs }] }),
        );
        return renderInspector(host, resources, job.created_ms);
      };
      let inspector = render();
      const stop = wireJobs(host, () => resource, undefined, selectionFor(resources));
      const open = vi.spyOn(external, 'openExternal').mockReturnValue(null);
      const option = () => collection.querySelector<HTMLElement>('[data-action="select-job"]')!;
      const click = (action: string) => {
        inspector.querySelector<HTMLButtonElement>(`[data-action="${action}"]`)!.click();
      };
      // A single-select Jobs listbox, apart from the tickets' multi-select one; no chevron, no drag.
      expect(option().getAttribute('role')).toBe('option');
      expect(option().getAttribute('aria-selected')).toBe('false');
      expect(option().closest('[role="listbox"]')?.getAttribute('aria-label')).toBe('Jobs');
      expect(option().closest('[role="listbox"]')?.hasAttribute('aria-multiselectable')).toBe(false);
      expect(collection.querySelector('[data-component="job-summary"] [draggable="true"]')).toBeNull();
      expect(collection.querySelector('[data-component="job-summary"] button')).toBeNull();
      const selection = collection.querySelector<HTMLElement>('[data-ticket-selection-root]')!;
      expect(collectionSelectAll(selection).keys).toEqual([ticket.slug]);
      expect(inspector.textContent).toContain('Select a Job to See Its Details');
      option().click();
      expect(resource.state.peek().selected).toBe(job.id);
      inspector = render();
      expect(option().getAttribute('aria-selected')).toBe('true');
      expect(inspector.querySelector('h2')?.textContent).toBe(job.title);
      // HS2-JYXWZ1: selecting shows a collapsed, counted Output; opening it reads the feed.
      expect(transport.jobFeed).not.toHaveBeenCalled();
      const output = inspector.querySelector<HTMLDetailsElement>('[data-job-output]')!;
      expect(output.open).toBe(false);
      expect(output.querySelector('summary')?.textContent).toContain('1 line');
      output.open = true;
      output.dispatchEvent(new Event('toggle'));
      await vi.waitFor(() => {
        expect(resource.state.peek().details[job.id]?.feed).toBeDefined();
      });
      inspector = render();
      expect(transport.jobFeed).toHaveBeenCalledOnce();
      expect(inspector.querySelector<HTMLDetailsElement>('[data-job-output]')!.open).toBe(true);
      expect(inspector.textContent).toContain('<script>synthetic output</script>');
      expect(inspector.querySelector('script')).toBeNull();
      click('open-job-url');
      expect(open).toHaveBeenCalledWith(job.url, '_blank', 'noopener,noreferrer');
      click('cancel-job');
      expect(transport.cancelJob).toHaveBeenCalledOnce();
      // Programmatic state, then interaction: deselect, then Enter, Space and a modified click select it.
      resource.select(undefined);
      inspector = render();
      expect(option().getAttribute('aria-selected')).toBe('false');
      expect(inspector.querySelector('[data-job-inspector]')).toBeNull();
      option().dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
      expect(resource.state.peek().selected).toBe(job.id);
      resource.select(undefined);
      const space = new KeyboardEvent('keydown', { key: ' ', bubbles: true, cancelable: true });
      option().dispatchEvent(space);
      expect(space.defaultPrevented).toBe(true);
      expect(resource.state.peek().selected).toBe(job.id);
      resource.select(undefined);
      option().dispatchEvent(new KeyboardEvent('keydown', { key: 'a', bubbles: true }));
      expect(resource.state.peek().selected).toBeUndefined();
      option().dispatchEvent(new MouseEvent('click', { bubbles: true, metaKey: true, shiftKey: true }));
      expect(resource.state.peek().selected).toBe(job.id);
      stop();
      stop();
      resource.select(undefined);
      option().click();
      expect(resource.state.peek().selected).toBeUndefined();
      resource.dispose();
    },
  );
  it('HS2-XNTFMT keeps a ticket linked Job a static row that expands in place and acts on itself', async () => {
    const job = demoJob({ status: 'succeeded', liveness: 'finished' });
    const transport = {
      jobs: vi
        .fn()
        .mockResolvedValue({ checkout_id: job.checkout_id, epoch: 'epoch', cursor: 1, jobs: [job], unreadable: [] }),
      jobFeed: vi.fn().mockResolvedValue({ cursor: 1, entries: [{ seq: 1, at_ms: 1, stream: 'out', text: 'line' }] }),
      cancelJob: vi.fn(),
      stopWatchingJob: vi.fn(),
      dismissJob: vi.fn().mockResolvedValue(undefined),
    };
    const resource = createJobsResource('project', job.checkout_id, transport);
    await resource.refresh();
    const host = document.createElement('main');
    document.body.append(host);
    const render = () => {
      host.innerHTML = String(
        JobsList({ projectId: 'project', state: resource.state.peek(), now: 0, selectable: false }),
      );
      return host.querySelector<HTMLElement>('[data-component="job-summary"]')!;
    };
    let summary = render();
    const stop = wireJobs(host, () => resource, undefined, selectionFor({ project: resource }));
    expect(host.querySelector('[role="listbox"], [role="option"]')).toBeNull();
    expect(summary.querySelector('[role="group"]')).not.toBeNull();
    summary.querySelector<HTMLButtonElement>('[data-action="toggle-job"]')!.click();
    expect(resource.state.peek().details[job.id]?.expanded).toBe(true);
    // Expanding a linked Job never selects it: the ticket stays the inspector's subject.
    expect(resource.state.peek().selected).toBeUndefined();
    summary = render();
    expect(summary.querySelector('[aria-expanded="true"]')).not.toBeNull();
    const output = summary.querySelector<HTMLDetailsElement>('[data-job-output]')!;
    output.open = true;
    output.dispatchEvent(new Event('toggle'));
    await vi.waitFor(() => {
      expect(transport.jobFeed).toHaveBeenCalledOnce();
    });
    summary.querySelector<HTMLButtonElement>('[data-action="dismiss-job"]')!.click();
    await vi.waitFor(() => {
      expect(transport.dismissJob).toHaveBeenCalledWith(job.checkout_id, job.id);
    });
    resource.toggle(job.id);
    expect(render().querySelector('[aria-expanded="false"]')).not.toBeNull();
    stop();
    resource.dispose();
  });
  it('HS2-0NYXW7 shows two CI watches on one run as one Started Job and dismisses both', async () => {
    const now = 1_800_000_000_000;
    const ci = (id: string, sha: string, run: string, hoursAgo: number) =>
      demoJob({
        id,
        title: `CI on main for ${sha}`,
        kind: { family: 'watch', name: 'github-actions' },
        job_key: 'github:synthetic/repo:main:ci.yml',
        status: 'succeeded',
        liveness: 'finished',
        created_ms: now + Number(id.slice(-1)),
        started_ms: now - hoursAgo * 3_600_000,
        latest: { run_id: run, run_attempt: '1' },
      });
    let jobs = [
      ci('01M6FXNGCHPJB35XDTCDS5VSN1', '857dc0c', '4776', 3),
      ci('01M6FXNGCHPJB35XDTCDS5VSN2', '8c88cd7', '4776', 2),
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
      stopWatchingJob: vi.fn(),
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
              jobs: { projectId: 'project', state: resource.state.peek(), now },
            },
          ],
        }),
      );
      return Array.from(host.querySelectorAll<HTMLElement>('[data-component="job-summary"]'));
    };
    const [merged, ...rest] = render();
    expect(rest).toHaveLength(0);
    expect(merged?.querySelector('[data-job-title]')?.textContent).toBe('CI on main for 8c88cd7');
    expect(merged?.querySelector('[data-job-more]')?.textContent.trim()).toBe('+1');
    // HS2-WXRQCX: the displayed lead's recorded start drives the age.
    expect(merged?.querySelector('[data-job-start-age]')?.textContent.trim()).toBe('2h ago');
    // HS2-G7YHVY: the badge follows the title inline, outside its truncating text (HS2-0NYXW7).
    const titleText = defined(merged).querySelector('[data-job-title]')!;
    expect(titleText.nextElementSibling?.matches('[data-job-more]')).toBe(true);
    expect(titleText.querySelector('[data-job-more]')).toBeNull();
    expect(merged?.querySelector('[data-job-title]')?.getAttribute('title')).toBe(
      'CI on main for 8c88cd7, CI on main for 857dc0c',
    );
    expect(merged?.querySelector('[role="option"]')?.getAttribute('aria-label')).toContain(
      'CI on main for 8c88cd7, CI on main for 857dc0c:',
    );
    const resources = { project: resource };
    const stop = wireJobs(host, () => resource, undefined, selectionFor(resources));
    defined(merged).querySelector<HTMLElement>('[data-action="select-job"]')!.click();
    // Selecting an older member still marks the merged row and shows the run's lead (HS2-0NYXW7).
    resource.select('01M6FXNGCHPJB35XDTCDS5VSN1');
    expect(render()[0]?.querySelector('[aria-selected="true"]')).not.toBeNull();
    const inspector = renderInspector(host, resources);
    expect(inspector.querySelector('h2')?.textContent).toBe('CI on main for 8c88cd7');
    expect(inspector.textContent).toContain('Also covers CI on main for 857dc0c');
    inspector.querySelector<HTMLButtonElement>('[data-action="dismiss-job"]')!.click();
    await vi.waitFor(() => {
      expect(transport.dismissJob).toHaveBeenCalledTimes(2);
    });
    await vi.waitFor(() => {
      expect(resource.state.peek().page?.jobs).toEqual([]);
    });
    expect(render()).toHaveLength(0);
    // HS2-XNTFMT: the dismissed Job leaves the selection, as a ticket that leaves the view does.
    expect(resource.state.peek().selected).toBeUndefined();
    expect(renderInspector(host, resources).textContent).toContain('Select a Job to See Its Details');
    stop();
    resource.dispose();
  });
  it('HS2-1ZVWK0 leaves the CI run metadata out of a selected Job inspector and labels other values', () => {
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
    const inspect = (job: typeof watch) => {
      const host = document.createElement('main');
      host.innerHTML = String(
        jobInspectorPanel({ lead: job, members: [job] }, { projectId: 'project', now: 0 }).content,
      );
      return host;
    };
    const [ci, tests] = [inspect(watch), inspect(runner)];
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
        jobInspectorPanel({ lead: job, members: [job] }, { projectId: 'project', now: 0, details: {} }).content,
      );
      return document.querySelector<HTMLElement>('[data-job-inspector]')!;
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
    expect(summary.querySelector('[role="option"]')?.getAttribute('aria-label')).toContain('estimated 40%');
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
      stopWatchingJob: vi.fn(),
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
      stopWatchingJob: vi.fn(),
      dismissJob: () => Promise.resolve(undefined),
    });
    await resource.refresh();
    resource.select(job.id);
    const resources = { project: resource };
    const host = document.createElement('main');
    document.body.append(host);
    host.innerHTML = String(
      TicketList({ tickets: [], jobs: { projectId: 'project', state: resource.state.peek(), now: 0 } }),
    );
    renderInspector(host, resources);
    const showFailure = vi.fn();
    const stop = wireJobs(host, () => resource, showFailure, selectionFor(resources));
    host.querySelector<HTMLButtonElement>('[data-action="cancel-job"]')!.click();
    await vi.waitFor(() => {
      expect(showFailure).toHaveBeenCalledWith('Synthetic permission refusal');
    });
    expect(resource.state.peek().page?.jobs[0]?.status).toBe('running');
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
  it('routes identical Job ids to their host and keeps Job selection outside ticket selection', async () => {
    const job = demoJob();
    const create = (startedMs: number | null) => {
      const cancelJob = vi.fn().mockResolvedValue(job);
      const resource = createJobsResource('project', job.checkout_id, {
        jobs: async () => ({
          checkout_id: job.checkout_id,
          epoch: 'epoch',
          cursor: 1,
          jobs: [{ ...job, started_ms: startedMs }],
          unreadable: [],
        }),
        jobFeed: async () => ({ cursor: 0, entries: [] }),
        cancelJob,
        stopWatchingJob: vi.fn(),
        dismissJob: async () => undefined,
      });
      return { resource, cancelJob };
    };
    const local = create(null),
      remote = create(0);
    await Promise.all([local.resource.refresh(), remote.resource.refresh()]);
    local.resource.select(job.id);
    const resources = { 'local-project': local.resource, 'remote-project': remote.resource };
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
    const stop = wireJobs(
      host,
      (id) => (id === 'local-project' ? local.resource : remote.resource),
      undefined,
      selectionFor(resources),
    );
    const summary = host.querySelector('[data-system-column="remote"] [data-job-id]')!;
    expect(summary.closest('[role="listbox"]')?.getAttribute('aria-label')).toBe('Jobs');
    expect(summary.querySelector('[data-job-start-age]')?.textContent.trim()).toBe('Now');
    expect(host.querySelector('[data-system-column="local"] [data-job-start-age]')).toBeNull();
    // Selecting the remote host's Job clears the local one; the inspector then acts on the remote.
    summary.querySelector<HTMLElement>('[data-action="select-job"]')!.click();
    expect(local.resource.state.peek().selected).toBeUndefined();
    expect(remote.resource.state.peek().selected).toBe(job.id);
    renderInspector(host, resources).querySelector<HTMLButtonElement>('[data-action="cancel-job"]')!.click();
    await Promise.resolve();
    expect(remote.cancelJob).toHaveBeenCalledWith(job.checkout_id, job.id);
    expect(local.cancelJob).not.toHaveBeenCalled();
    expect(host.querySelectorAll('[data-worker-column]')).toHaveLength(0);
    stop();
    local.resource.dispose();
    remote.resource.dispose();
  });
});

describe('HS2-R31A38 Stop Watching on watch Jobs', () => {
  it('offers Stop Watching only on unfinished watch Jobs, whatever their cancel capability, and stops each merged member', async () => {
    const watch = (id: string, title: string) =>
      demoJob({
        id,
        title,
        kind: { family: 'watch', name: 'github-actions' },
        // The failure scenario: a watch started with --no-cancel has no cancel capability.
        capabilities: { cancel: false, retry: false, open_url: true },
        job_key: 'github:synthetic/repo:main:ci.yml',
        latest: { run_id: '4242', run_attempt: '1' },
      });
    let jobs = [
      watch('01M6FXNGCHPJB35XDTCDS5VSW1', 'CI for 1111111'),
      watch('01M6FXNGCHPJB35XDTCDS5VSW2', 'CI for 2222222'),
    ];
    const reported = demoJob();
    const stopWatchingJob = vi.fn((_checkout: string, id: string) => {
      jobs = jobs.map((job) =>
        job.id === id
          ? { ...job, status: 'cancelled' as const, liveness: 'finished' as const, stop_watching_requested_ms: 1 }
          : job,
      );
      return Promise.resolve(jobs.find((job) => job.id === id)!);
    });
    const transport = {
      jobs: vi.fn(() =>
        Promise.resolve({
          checkout_id: reported.checkout_id,
          epoch: 'epoch',
          cursor: 1,
          jobs: [...jobs, reported],
          unreadable: [],
        }),
      ),
      jobFeed: vi.fn().mockResolvedValue({ cursor: 1, entries: [] }),
      cancelJob: vi.fn(),
      stopWatchingJob,
      dismissJob: vi.fn(),
    };
    const resource = createJobsResource('project', reported.checkout_id, transport);
    const resources = { project: resource };
    await resource.refresh();
    const host = document.createElement('main');
    document.body.append(host);
    const stop = wireJobs(host, () => resource, undefined, selectionFor(resources));
    const button = (inspector: HTMLElement, action: string) =>
      inspector.querySelector<HTMLButtonElement>(`[data-action="${action}"]`);

    // The reported Job has no watch to stop; its Cancel stays.
    resource.select(reported.id);
    let inspector = renderInspector(host, resources);
    expect(button(inspector, 'stop-watching-job')).toBeNull();
    expect(button(inspector, 'cancel-job')).not.toBeNull();

    // The merged watch row: Stop Watching without Cancel, named for the row.
    resource.select(defined(jobs[0]).id);
    inspector = renderInspector(host, resources);
    const stopWatching = button(inspector, 'stop-watching-job')!;
    expect(stopWatching.getAttribute('aria-label')).toMatch(/^Stop Watching /);
    expect(stopWatching.disabled).toBe(false);
    expect(button(inspector, 'cancel-job')).toBeNull();
    stopWatching.click();
    await vi.waitFor(() => {
      expect(stopWatchingJob).toHaveBeenCalledTimes(2);
    });
    expect(stopWatchingJob.mock.calls.map(([, id]) => id).sort()).toEqual(jobs.map((job) => job.id).sort());
    expect(transport.cancelJob).not.toHaveBeenCalled();
    await vi.waitFor(() => {
      expect(resource.state.peek().page?.jobs.find((job) => job.id === defined(jobs[0]).id)?.liveness).toBe('finished');
    });
    // Finished: no Stop Watching, and Dismiss takes its place.
    inspector = renderInspector(host, resources);
    expect(button(inspector, 'stop-watching-job')).toBeNull();
    expect(button(inspector, 'dismiss-job')).not.toBeNull();

    // A request the monitor has not confirmed yet keeps the control mounted and disabled.
    const pending = { ...watch('01M6FXNGCHPJB35XDTCDS5VSW3', 'CI for 3333333'), stop_watching_requested_ms: 5 };
    const pendingPanel = jobInspectorPanel({ lead: pending, members: [pending] }, { projectId: 'project', now: 0 });
    const holder = document.createElement('div');
    holder.innerHTML = String(pendingPanel.toolbar.leading);
    expect(button(holder, 'stop-watching-job')?.disabled).toBe(true);
    stop();
    resource.dispose();
  });

  it('gates the resource request to unfinished watch Jobs', async () => {
    const watch = demoJob({
      kind: { family: 'watch', name: 'github-actions' },
      capabilities: { cancel: false, retry: false, open_url: false },
    });
    const done = demoJob({
      id: '01M6FXNGCHPJB35XDTCDS5VSD1',
      status: 'succeeded',
      liveness: 'finished',
      kind: { family: 'watch', name: 'github-actions' },
    });
    const owned = demoJob({ id: '01M6FXNGCHPJB35XDTCDS5VSO1' });
    const stopWatchingJob = vi.fn().mockResolvedValue(watch);
    const resource = createJobsResource('project', watch.checkout_id, {
      jobs: vi.fn().mockResolvedValue({
        checkout_id: watch.checkout_id,
        epoch: 'e',
        cursor: 1,
        jobs: [watch, done, owned],
        unreadable: [],
      }),
      jobFeed: vi.fn(),
      cancelJob: vi.fn(),
      stopWatchingJob,
      dismissJob: vi.fn(),
    });
    await resource.refresh();
    expect(canStopWatching(watch)).toBe(true);
    expect(canStopWatching(done)).toBe(false);
    expect(canStopWatching(owned)).toBe(false);
    await resource.act(done.id, 'stopWatching');
    await resource.act(owned.id, 'stopWatching');
    expect(stopWatchingJob).not.toHaveBeenCalled();
    await resource.act(watch.id, 'stopWatching');
    expect(stopWatchingJob).toHaveBeenCalledWith(watch.checkout_id, watch.id);
    resource.dispose();
  });
});
