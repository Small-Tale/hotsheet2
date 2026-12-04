import type { JobView } from '../api';

/** Synthetic Job data shared by the production-component demo and transition tests. */
export function demoJob(overrides: Partial<JobView> = {}): JobView {
  return {
    version: 1,
    id: '01M6FXNGCHPJB35XDTCDS5VSN5',
    checkout_id: 'demo-checkout',
    kind: { family: 'reported', name: 'demo-checks' },
    job_key: 'demo-checks',
    title: 'Check synthetic workspace',
    capabilities: { cancel: true, retry: false, open_url: true },
    url: 'https://example.com/synthetic-run',
    status: 'running',
    liveness: 'live',
    created_ms: 1_800_000_000_000,
    updated_ms: 1_800_000_010_000,
    started_ms: 1_800_000_000_000,
    revision: 3,
    steps: [
      {
        id: 'checks',
        label: 'Checks',
        status: 'active',
        weight: 1,
        children: [
          {
            id: 'unit',
            label: 'Unit tests',
            status: 'active',
            weight: 1,
            done: 4,
            total: 10,
            unit: 'tests',
            children: [],
          },
        ],
      },
    ],
    latest: { suite: 'Synthetic checks' },
    feed: { first_seq: 1, next_seq: 2 },
    progress: { fraction: 0.4, indeterminate: false },
    eta: { finish_at_ms: 1_800_000_120_000, source: 'producer' },
    ...overrides,
  };
}
