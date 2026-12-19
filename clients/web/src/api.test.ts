import { describe, expect, it, vi } from 'vitest';

import {
  Api,
  ApiHttpError,
  CHANGE_STREAM_CLIENT_ID,
  encodeAttachmentFilename,
  turnStreamEvents,
  TurnStreamReplayGuard,
  withHumanActor,
} from './api';
import { checkoutTicketCountsFixture } from './checkout-ticket-counts-fixture';
import { RealtimeIncompatibleError } from './realtime-channel';
import { serverInFlightCount } from './server-busy';
import { defined } from './test-defined';

/** A full ticket in the server's `ApiTicket` wire shape (crates/hotsheet-ticketing/src/wire.rs). */
const fullTicket = (overrides: Record<string, unknown> = {}) => ({
  connection_id: 'git',
  native_id: '01M4TICKET',
  qualified_id: 'git:01M4TICKET',
  id: '01M4TICKET',
  slug: 'HS2-ONE',
  title: 'One',
  details: '',
  category: 'task',
  priority: 'default',
  status: 'not_started',
  up_next: false,
  feedback_needed: false,
  tags: [],
  blocked_by: [],
  claim_count: 0,
  notes: [],
  attachments: [],
  ...overrides,
});
const urlOf = (input: RequestInfo | URL) =>
  typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
/** A checkout-scoped ticket response, which also names its source store. */
const storedTicket = (store = 'git', overrides: Record<string, unknown> = {}) => ({ store, ...fullTicket(overrides) });

describe('HS2-M6VHW4 question delivery outcomes', () => {
  const question = { question: 'Synthetic choice?', tool_use_id: 'item', at: 'synthetic-time', agent: 'codex' };
  it('distinguishes final acceptance from unconfirmed and unexpected successful responses', async () => {
    for (const [status, outcome] of [
      [204, 'accepted'],
      [202, 'uncertain'],
      [200, 'uncertain'],
    ] as const) {
      const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response(null, { status }));
      try {
        expect(
          await new Api('/api').answerTerminalQuestion('t/1', question, {
            byTitle: { 'Synthetic choice?': 'Alpha' },
            inOrder: ['Alpha'],
          }),
        ).toBe(outcome);
        expect(fetchMock).toHaveBeenCalledTimes(1);
        expect(urlOf(defined(fetchMock.mock.calls[0])[0])).toBe('/api/terminals/t%2F1/question/answer');
        const body = defined(fetchMock.mock.calls[0])[1]?.body;
        if (typeof body !== 'string') throw new Error('Expected a JSON request body');
        expect(JSON.parse(body)).toEqual({
          tool_use_id: 'item',
          at: 'synthetic-time',
          answers: { 'Synthetic choice?': 'Alpha' },
          // HS2-56T9X6: the ordered answers a Codex question reads by position.
          answer_list: ['Alpha'],
        });
      } finally {
        fetchMock.mockRestore();
      }
    }
  });
  it('preserves the explicit refusal code and never retries an ambiguous network failure', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch');
    try {
      fetchMock.mockResolvedValueOnce(
        new Response(JSON.stringify({ error: 'Synthetic refusal.', code: 'question_delivery_refused' }), {
          status: 502,
        }),
      );
      await expect(new Api('/api').answerTerminalQuestion('t', question)).rejects.toMatchObject({
        status: 502,
        code: 'question_delivery_refused',
      });
      const body = defined(fetchMock.mock.calls[0])[1]?.body;
      if (typeof body !== 'string') throw new Error('Expected a JSON request body');
      expect(JSON.parse(body)).toEqual({
        tool_use_id: 'item',
        at: 'synthetic-time',
        native: true,
      });
      fetchMock.mockRejectedValueOnce(new TypeError('Synthetic disconnected request'));
      await expect(
        new Api('/api').answerTerminalQuestion('t', question, {
          byTitle: { 'Synthetic choice?': 'Alpha' },
          inOrder: ['Alpha'],
        }),
      ).rejects.toThrow('Synthetic disconnected request');
      expect(fetchMock).toHaveBeenCalledTimes(2);
    } finally {
      fetchMock.mockRestore();
    }
  });
});

describe('HS2-NBDXPW development strategy API', () => {
  it('encodes explicit override precedence and saves the shared project policy', async () => {
    const report = {
      policy: { version: 2, default: 'steady-main', green_main_goal_minutes: 360, custom: {} },
      effective: {
        preset: 'risk-guided',
        source: 'ticket',
        integration: 'ci-staged',
        local_gate: 'risk-selected',
        require_green_main_sha: true,
        attribute_red_ci_before_completion: true,
        push_without_receipt: false,
        green_main_goal_minutes: null,
      },
      presets: ['ticket-assured', 'steady-main', 'risk-guided'],
    };
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(async () => new Response(JSON.stringify(report)));
    try {
      const api = new Api('/api');
      expect(
        (await api.developmentStrategy('project 1', { session: 'steady-main', ticket: 'risk-guided' })).effective
          .source,
      ).toBe('ticket');
      await api.saveDevelopmentStrategy('project 1', report.policy as Parameters<Api['saveDevelopmentStrategy']>[1]);
      expect(urlOf(defined(fetchMock.mock.calls[0])[0])).toBe(
        '/api/checkouts/project%201/development-strategy?session=steady-main&ticket=risk-guided',
      );
      expect(urlOf(defined(fetchMock.mock.calls[1])[0])).toBe('/api/checkouts/project%201/development-strategy');
      expect(defined(fetchMock.mock.calls[1])[1]).toEqual(expect.objectContaining({ method: 'PUT' }));
    } finally {
      fetchMock.mockRestore();
    }
  });
});

describe('HS2-TZJYKH Start and Pause call the runtime automatic route', () => {
  it('sends only the switch and a person, and reads saved_default back', async () => {
    const answers = [
      {
        enabled: true,
        revision: '01M8BKVHJ3Z4R8ZZCAP4H63KR2',
        policy: { placement: { automatic: true } },
        saved_default: true,
      },
      {
        enabled: true,
        revision: '01M8BKVHJ3Z4R8ZZCAP4H63KR3',
        policy: { placement: { automatic: false } },
        saved_default: false,
      },
    ];
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(async () => new Response(JSON.stringify(answers.shift())));
    try {
      const api = new Api('/api');
      expect((await api.setOrchestrationAutomatic('orch 1', true)).saved_default).toBe(true);
      expect((await api.setOrchestrationAutomatic('orch 1', false)).saved_default).toBe(false);
      for (const [at, automatic] of [true, false].entries()) {
        expect(urlOf(defined(fetchMock.mock.calls[at])[0])).toBe(
          '/api/checkouts/orch%201/orchestration/policy/automatic',
        );
        const init = defined(fetchMock.mock.calls[at])[1]!;
        expect(init.method).toBe('PUT');
        expect(JSON.parse(init.body as string)).toEqual({ automatic, actor: { role: 'human' } });
      }
    } finally {
      fetchMock.mockRestore();
    }
  });

  it('refuses an answer without saved_default', async () => {
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(async () => new Response(JSON.stringify({ enabled: true, revision: null, policy: null })));
    try {
      await expect(new Api('/api').setOrchestrationAutomatic('orch', true)).rejects.toThrow();
    } finally {
      fetchMock.mockRestore();
    }
  });
});

describe('server-busy tracking option (HS2-AZZ9TF)', () => {
  it('tracks ordinary requests but leaves quiet background clients off the busy indicator', async () => {
    let release: (() => void) | undefined;
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockImplementation(
      () =>
        new Promise<Response>((resolve) => {
          release = () => {
            resolve(new Response('[]', { status: 200 }));
          };
        }),
    );
    try {
      const loud = new Api('/api').aiTools();
      expect(serverInFlightCount()).toBe(1);
      release!();
      await loud;
      expect(serverInFlightCount()).toBe(0);
      const quiet = new Api('/api', '', { trackBusy: false }).terminals();
      expect(fetchMock).toHaveBeenLastCalledWith('/api/terminals', expect.anything());
      expect(serverInFlightCount()).toBe(0);
      release!();
      await expect(quiet).resolves.toEqual([]);
      expect(serverInFlightCount()).toBe(0);
    } finally {
      fetchMock.mockRestore();
    }
  });
});

describe('provider rate-limit responses (HS2-P6VGDC)', () => {
  it('retries a coded provider 429 once after a bounded Retry-After delay', async () => {
    vi.useFakeTimers();
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ error: 'slow down', code: 'provider_rate_limited' }), {
          status: 429,
          headers: { 'Retry-After': '60' },
        }),
      )
      .mockResolvedValueOnce(new Response('[]', { status: 200 }));
    try {
      const request = new Api('/api').providers();
      await vi.advanceTimersByTimeAsync(29_999);
      expect(fetchMock).toHaveBeenCalledTimes(1);
      await vi.advanceTimersByTimeAsync(1);
      await expect(request).resolves.toEqual([]);
      expect(fetchMock).toHaveBeenCalledTimes(2);
    } finally {
      fetchMock.mockRestore();
      vi.useRealTimers();
    }
  });

  it('does not retry an unrelated 429 and retains its Retry-After metadata', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValue(
      new Response(JSON.stringify({ error: 'resource throttle', code: 'rate_limited' }), {
        status: 429,
        headers: { 'Retry-After': '12' },
      }),
    );
    try {
      const failure = await new Api('/api')
        .providers()
        .then(() => undefined)
        .catch((reason: unknown) => reason);
      expect(failure).toBeInstanceOf(ApiHttpError);
      expect(failure).toMatchObject({ status: 429, code: 'rate_limited', retryAfterSeconds: 12 });
      expect(fetchMock).toHaveBeenCalledTimes(1);
    } finally {
      fetchMock.mockRestore();
    }
  });

  it('surfaces a provider 503 without retrying an ambiguously completed mutation', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValue(
      new Response(JSON.stringify({ error: 'provider unavailable', code: 'provider_unavailable' }), {
        status: 503,
        headers: { 'Retry-After': '9' },
      }),
    );
    try {
      await expect(new Api('/api').providers()).rejects.toMatchObject({
        status: 503,
        code: 'provider_unavailable',
        retryAfterSeconds: 9,
      });
      expect(fetchMock).toHaveBeenCalledTimes(1);
    } finally {
      fetchMock.mockRestore();
    }
  });
});

describe('qualified checkout ticket routes (HS2-HX0VM9)', () => {
  it('preserves the source and native id on both read and write', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockImplementation(
      async () =>
        new Response(
          JSON.stringify(
            storedTicket('jira-1', {
              connection_id: 'jira-1',
              native_id: 'PROJ-7',
              qualified_id: 'jira-1:PROJ-7',
              id: 'PROJ-7',
              slug: 'PROJ-7',
            }),
          ),
          { status: 200 },
        ),
    );
    try {
      const api = new Api('/api');
      await api.checkoutTicket('mixed', 'jira-1:PROJ-7');
      await api.updateCheckoutTicket('mixed', 'jira-1:PROJ-7', { title: 'Updated' });
      expect(fetchMock).toHaveBeenNthCalledWith(1, '/api/checkouts/mixed/tickets/jira-1%3APROJ-7', expect.any(Object));
      expect(fetchMock).toHaveBeenNthCalledWith(
        2,
        '/api/checkouts/mixed/tickets/jira-1%3APROJ-7',
        // Ticket updates from this client carry the human actor (HS2-XF81CJ).
        expect.objectContaining({
          method: 'PATCH',
          body: JSON.stringify({ title: 'Updated', actor: { role: 'human' } }),
        }),
      );
    } finally {
      fetchMock.mockRestore();
    }
  });
});

describe('Jira outbox client contract (HS2-YSF8TV)', () => {
  it('uses stable operation ids and provider-scoped status, retry, and discard paths', async () => {
    const operation = {
      operation_id: 'op-1',
      connection_id: 'jira eng',
      native_id: 'ENG-9',
      state: 'queued',
      attempts: 0,
      next_attempt_at: 0,
    };
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(
        async (input) =>
          new Response(urlOf(input).endsWith('/op-1') ? JSON.stringify(operation) : '[]', { status: 200 }),
      );
    try {
      const api = new Api('/api');
      await api.queueProviderUpdates('jira eng', [
        { operation_id: 'op-1', native_id: 'ENG-9', patch: { priority: 'high' } },
      ]);
      await api.providerOutbox('jira eng');
      await api.retryProviderOutbox('jira eng', 'op-1');
      await api.discardProviderOutbox('jira eng', 'op-1');
      expect(fetchMock).toHaveBeenNthCalledWith(
        1,
        '/api/providers/jira%20eng/tickets/queued',
        expect.objectContaining({
          method: 'POST',
          body: JSON.stringify({
            operations: [{ operation_id: 'op-1', native_id: 'ENG-9', patch: { priority: 'high' } }],
          }),
        }),
      );
      expect(fetchMock).toHaveBeenNthCalledWith(2, '/api/providers/jira%20eng/outbox', expect.anything());
      expect(fetchMock).toHaveBeenNthCalledWith(
        3,
        '/api/providers/jira%20eng/outbox/op-1',
        expect.objectContaining({ method: 'POST' }),
      );
      expect(fetchMock).toHaveBeenNthCalledWith(
        4,
        '/api/providers/jira%20eng/outbox/op-1',
        expect.objectContaining({ method: 'DELETE' }),
      );
    } finally {
      fetchMock.mockRestore();
    }
  });
});

describe('attachment filename transport', () => {
  it('encodes macOS screenshot names as an ASCII-safe header value', () => {
    const encoded = encodeAttachmentFilename('Screenshot 2026-08-31 at 8.49.09 AM.png');
    expect(encoded).toBe('Screenshot%202026-08-31%20at%208.49.09%E2%80%AFAM.png');
    expect(new TextEncoder().encode(encoded)).toHaveLength(encoded.length);
  });
  it('encodes filename references and host actions on checkout routes', async () => {
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValue(new Response(JSON.stringify({ path: '/store/screen shot.svg' }), { status: 200 }));
    const api = new Api('/api');
    expect(api.checkoutAttachmentByNameUrl('folder one', 'HS2-ONE', 'screen shot.svg')).toBe(
      '/api/checkouts/folder%20one/tickets/HS2-ONE/attachments/by-name/screen%20shot.svg',
    );
    expect(api.checkoutAttachmentThumbnailUrl('folder one', 'HS2-ONE', 'clip id')).toBe(
      '/api/checkouts/folder%20one/tickets/HS2-ONE/attachments/clip%20id/thumbnail',
    );
    await expect(
      api.checkoutAttachmentByNameAction('folder one', 'HS2-ONE', 'screen shot.svg', 'reveal'),
    ).resolves.toEqual({ path: '/store/screen shot.svg' });
    expect(fetchMock).toHaveBeenCalledWith(
      '/api/checkouts/folder%20one/tickets/HS2-ONE/attachments/by-name/screen%20shot.svg/action',
      expect.objectContaining({ method: 'POST', body: '{"action":"reveal"}' }),
    );
    fetchMock.mockRestore();
  });
  it('stores normalized media annotations on the attachment route', async () => {
    const annotation = {
      id: 'annotation-1',
      x: 1000,
      y: 2000,
      width: 3000,
      height: 2500,
      start_ms: 1000,
      end_ms: 2000,
      text: 'Check this',
    };
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValue(new Response(JSON.stringify(storedTicket('git-local')), { status: 200 }));
    await new Api('/api').updateCheckoutAttachmentAnnotations('folder', 'ticket', 'attachment', [annotation]);
    expect(fetchMock).toHaveBeenCalledWith(
      '/api/checkouts/folder/tickets/ticket/attachments/attachment',
      expect.objectContaining({ method: 'PUT', body: JSON.stringify({ annotations: [annotation] }) }),
    );
    fetchMock.mockRestore();
  });
  it('sends one batch identity and actor across uploads and supports regrouping and rename', async () => {
    const response = storedTicket('git');
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(async () => new Response(JSON.stringify(response), { status: 200 }));
    const api = new Api('/api'),
      file = new File(['x'], 'evidence one.png', { type: 'image/png' });
    await api.addCheckoutAttachment('folder', 'git:ticket', file, {
      batch_id: 'gesture 1',
      actor: { identity: 'codex tool', role: 'ai' },
      purpose: 'correctness_evidence',
    });
    const upload = defined(fetchMock.mock.calls[0]);
    expect(upload[0]).toBe('/api/checkouts/folder/tickets/git%3Aticket/attachments');
    expect(new Headers((upload[1] as RequestInit).headers).get('X-Hotsheet-Attachment-Batch')).toBe('gesture%201');
    expect(new Headers((upload[1] as RequestInit).headers).get('X-Hotsheet-Actor-Role')).toBe('ai');
    await api.updateCheckoutAttachmentMetadata('folder', 'git:ticket', ['one', 'two'], {
      batch_id: 'merged',
      purpose: 'reference',
    });
    expect(fetchMock).toHaveBeenNthCalledWith(
      2,
      '/api/checkouts/folder/tickets/git%3Aticket/attachments',
      expect.objectContaining({
        method: 'PATCH',
        body: '{"attachment_ids":["one","two"],"batch_id":"merged","purpose":"reference"}',
      }),
    );
    await api.renameCheckoutAttachment('folder', 'git:ticket', 'one', 'renamed.png');
    expect(fetchMock).toHaveBeenNthCalledWith(
      3,
      '/api/checkouts/folder/tickets/git%3Aticket/attachments/one',
      expect.objectContaining({ method: 'PATCH', body: '{"filename":"renamed.png"}' }),
    );
    fetchMock.mockRestore();
  });
});

describe('corrupt ticket transport', () => {
  it('requests the checkout-scoped corrupt ticket collection', async () => {
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(
        async (input) =>
          new Response(
            JSON.stringify(
              urlOf(input).endsWith('/repair')
                ? fullTicket()
                : [{ store: 'local', store_path: '/store', path: '/store/ticket.md', error: 'bad ticket' }],
            ),
            { status: 200 },
          ),
      );
    await expect(new Api('/api').checkoutCorruptTickets('folder with spaces')).resolves.toHaveLength(1);
    expect(fetchMock).toHaveBeenCalledWith('/api/checkouts/folder%20with%20spaces/corrupt-tickets', expect.any(Object));
    await new Api('/api').createCorruptTicketRepair('folder with spaces', '/tmp/broken.md');
    expect(fetchMock).toHaveBeenLastCalledWith(
      '/api/checkouts/folder%20with%20spaces/corrupt-tickets/repair',
      expect.objectContaining({ method: 'POST', body: '{"path":"/tmp/broken.md"}' }),
    );
    fetchMock.mockRestore();
  });
});

describe('custom view transport', () => {
  it('loads and replaces the shared saved-view collection', async () => {
    const views = [{ id: 'needs-docs', name: 'Needs docs', query: 'tag:docs AND NOT is:completed' }];
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(async () => new Response(JSON.stringify(views), { status: 200 }));
    const api = new Api('/api');
    await expect(api.customViews()).resolves.toEqual(views);
    await expect(api.saveCustomViews(views)).resolves.toEqual(views);
    expect(fetchMock).toHaveBeenNthCalledWith(1, '/api/views', expect.any(Object));
    expect(fetchMock).toHaveBeenNthCalledWith(
      2,
      '/api/views',
      expect.objectContaining({ method: 'PUT', body: JSON.stringify(views) }),
    );
    fetchMock.mockRestore();
  });
});

describe('repository setup transport', () => {
  it('initializes the selected checkout and adds origin through checkout-scoped routes', async () => {
    const status = { initialized: true, ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 1, conflicted: 0 };
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(async () => new Response(JSON.stringify(status), { status: 200 }));
    const api = new Api('/api');
    await expect(api.initializeRepository('folder with spaces')).resolves.toEqual(status);
    await expect(
      api.configureRepositoryRemote('folder with spaces', 'git@example.com:team/project.git'),
    ).resolves.toEqual(status);
    expect(fetchMock).toHaveBeenNthCalledWith(
      1,
      '/api/checkouts/folder%20with%20spaces/repository/init',
      expect.objectContaining({ method: 'POST' }),
    );
    expect(fetchMock).toHaveBeenNthCalledWith(
      2,
      '/api/checkouts/folder%20with%20spaces/repository/remote',
      expect.objectContaining({ method: 'POST', body: '{"remote":"git@example.com:team/project.git"}' }),
    );
    fetchMock.mockRestore();
  });
});

describe('change polling transport', () => {
  it('builds a credential-free same-origin WebSocket URL', () => {
    expect(new Api('/__hotsheet/project-api/project%20one').changeWebSocketUrl()).toBe(
      `ws://localhost/__hotsheet/project-api/project%20one/ws/sync?client=${CHANGE_STREAM_CLIENT_ID}`,
    );
  });
  it('requests the secret-hiding project proxy with a cursor and abort signal', async () => {
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValue(new Response(JSON.stringify({ cursor: 8, events: [], overflow: false }), { status: 200 }));
    const controller = new AbortController();
    await expect(new Api('/api').pollEvents(7, controller.signal, 1234)).resolves.toMatchObject({ cursor: 8 });
    expect(fetchMock).toHaveBeenCalledWith(
      `/api/ws/poll?timeout_ms=1234&since=7&client=${CHANGE_STREAM_CLIENT_ID}`,
      expect.objectContaining({ signal: controller.signal }),
    );
    fetchMock.mockRestore();
  });
  it('projects known turn events and safely carries unknown newer event types', () => {
    const response = {
      cursor: 12,
      overflow: false,
      events: [
        {
          cursor: 11,
          store: 's',
          kind: 'turn_event' as const,
          id: 'c',
          slug: 'codex',
          turn: { connection_id: 'c', event: { type: 'output', content: 'hello', truncated: false } },
        },
        {
          cursor: 12,
          store: 's',
          kind: 'turn_event' as const,
          id: 'c',
          slug: 'codex',
          turn: { connection_id: 'c', event: { type: 'future_server_event', value: 1 } },
        },
      ],
    };
    expect(turnStreamEvents(response).map((item) => item.event.type)).toEqual(['output', 'future_server_event']);
  });
  it('delivers each cursor-addressed turn event once across duplicate project poll streams', () => {
    const guard = new TurnStreamReplayGuard(2),
      event = {
        cursor: 11,
        store: 's',
        kind: 'turn_event' as const,
        id: 'c',
        slug: 'codex',
        turn: { connection_id: 'c', event: { type: 'output', content: 'hello', truncated: false } },
      },
      response = { cursor: 11, overflow: false, events: [event, event] };
    expect(guard.events(response)).toHaveLength(1);
    expect(guard.events(response)).toHaveLength(0);
    expect(guard.events({ cursor: 12, overflow: false, events: [{ ...event, cursor: 12 }] })).toHaveLength(1);
    expect(guard.events({ cursor: 13, overflow: false, events: [{ ...event, cursor: 13 }] })).toHaveLength(1);
    expect(guard.events(response)).toHaveLength(1);
    expect(guard.events({ cursor: 14, overflow: false, events: [{ ...event, cursor: undefined }] })).toHaveLength(1);
    // HS2-BMBWF9: a replacement ring can publish another turn event at the same number.
    expect(guard.events({ ...response, epoch: 'first-ring' })).toHaveLength(1);
    expect(guard.events({ ...response, epoch: 'second-ring' })).toHaveLength(1);
    expect(guard.events({ ...response, epoch: 'second-ring' })).toHaveLength(0);
  });
});

describe('client-owned AI drive transport', () => {
  it('messages a terminal connection through the shipped session-push route', async () => {
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValue(
        new Response(JSON.stringify({ delivered: true, mechanism: 'claude-inbox', confirmed: false }), { status: 200 }),
      );
    const receipt = await new Api('/api').messageToolConnection('terminal/1', 'Continue this ticket');
    expect(receipt).toEqual({ delivered: true, mechanism: 'claude-inbox', confirmed: false });
    expect(fetchMock).toHaveBeenCalledWith(
      '/api/connections/terminal%2F1/message',
      expect.objectContaining({ method: 'POST', body: '{"text":"Continue this ticket"}' }),
    );
    fetchMock.mockRestore();
  });
  it('starts, drives, interrupts, and closes a checkout-scoped connection', async () => {
    const connection = {
      id: 'main/1',
      tool: 'codex',
      project: '/project',
      role: 'main',
      busy: false,
      actions: ['send_turn', 'interrupt', 'close'],
    };
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => {
      const url = urlOf(input),
        body =
          url.endsWith('/drive/sessions') || url.includes('/ai-tools')
            ? []
            : url.endsWith('/ai-settings')
              ? { tool: 'codex', model: 'gpt-5.4', effort: 'high' }
              : connection;
      return new Response(JSON.stringify(body), { status: 202 });
    });
    const api = new Api('/api');
    await api.toolSessions();
    await api.aiTools();
    await api.aiTools(true);
    await api.aiSettings();
    await api.saveAiSettings({ tool: 'codex', model: 'gpt-5.4', effort: 'high' });
    await api.createToolConnection({
      tool: 'codex',
      checkout: 'checkout-1',
      source: 'git-main',
      connection_id: 'main/1',
      model: 'gpt-5.4',
      effort: 'high',
    });
    await api.sendToolTurn('main/1', 'Continue this work', 'thread/1', { model: 'gpt-5.4', effort: 'xhigh' }, 'turn-1');
    await api.interruptToolTurn('main/1');
    await api.deleteToolConnection('checkout/1', 'main/1');
    expect(fetchMock).toHaveBeenNthCalledWith(1, '/api/drive/sessions', expect.any(Object));
    expect(fetchMock).toHaveBeenNthCalledWith(2, '/api/ai-tools', expect.any(Object));
    expect(fetchMock).toHaveBeenNthCalledWith(3, '/api/ai-tools?refresh=true', expect.any(Object));
    expect(fetchMock).toHaveBeenNthCalledWith(4, '/api/ai-settings', expect.any(Object));
    expect(fetchMock).toHaveBeenNthCalledWith(
      5,
      '/api/ai-settings',
      expect.objectContaining({ method: 'PUT', body: '{"tool":"codex","model":"gpt-5.4","effort":"high"}' }),
    );
    expect(fetchMock).toHaveBeenNthCalledWith(
      6,
      '/api/drive/connections',
      expect.objectContaining({
        method: 'POST',
        body: '{"tool":"codex","checkout":"checkout-1","source":"git-main","connection_id":"main/1","model":"gpt-5.4","effort":"high"}',
      }),
    );
    expect(fetchMock).toHaveBeenNthCalledWith(
      7,
      '/api/drive/connections/main%2F1/turns',
      expect.objectContaining({
        method: 'POST',
        body: '{"content":"Continue this work","session_id":"thread/1","model":"gpt-5.4","effort":"xhigh","turn_id":"turn-1"}',
      }),
    );
    expect(fetchMock).toHaveBeenNthCalledWith(
      8,
      '/api/drive/connections/main%2F1/interrupt',
      expect.objectContaining({ method: 'POST' }),
    );
    expect(fetchMock).toHaveBeenNthCalledWith(
      9,
      '/api/checkouts/checkout%2F1/drive/connections/main%2F1',
      expect.objectContaining({ method: 'DELETE' }),
    );
    fetchMock.mockRestore();
  });
});

describe('provider onboarding transport', () => {
  it('creates a project-owned connection in one request and can link a git source', async () => {
    const connection = {
      id: '',
      provider: 'github',
      locator: 'small-tale/hotsheet2',
      name: 'GitHub Issues',
      default: false,
      settings: { credential: { secret: 'github-small-tale' } },
    };
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({ ...connection, id: 'github-main', projects: [{ id: 'checkout', alias: 'work' }] }),
          { status: 201 },
        ),
      )
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ id: 'checkout', root: '/work', alias: 'work', stores: [] }), { status: 200 }),
      );
    const api = new Api('/api');
    // The server writes the record and this project's link together (HS2-SM9PM8).
    const created = await api.createConnection(connection, true);
    expect(created.projects).toEqual([{ id: 'checkout', alias: 'work' }]);
    await api.addCheckoutSource('folder with spaces', { ...connection, id: 'github-main' }, true);
    expect(fetchMock).toHaveBeenNthCalledWith(
      1,
      '/api/provider-connections',
      expect.objectContaining({
        method: 'POST',
        body: JSON.stringify({ ...connection, make_default: true, infer_site: false }),
      }),
    );
    expect(fetchMock).toHaveBeenNthCalledWith(
      2,
      '/api/checkouts/folder%20with%20spaces/sources/github-main',
      expect.objectContaining({
        method: 'PUT',
        body: '{"provider":"github","locator":"small-tale/hotsheet2","make_default":true}',
      }),
    );
    fetchMock.mockRestore();
  });
  it('keeps GitHub device credentials on the server while starting, waiting, and cancelling', async () => {
    const started = {
      session_id: 'auth-1',
      user_code: 'ABCD-EFGH',
      verification_uri: 'https://github.test/login/device',
      expires_in: 900,
    };
    const authorized = { state: 'authorized', credential_reference: 'github-app-auth-1' };
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(new Response(JSON.stringify(started), { status: 202 }))
      .mockResolvedValueOnce(new Response(JSON.stringify(authorized), { status: 200 }))
      .mockResolvedValueOnce(new Response(JSON.stringify({ repositories: ['small-tale/hotsheet2'] }), { status: 200 }))
      .mockResolvedValueOnce(new Response(null, { status: 204 }));
    const api = new Api('/api');
    await expect(api.startGitHubAuth('https://github.test')).resolves.toEqual(started);
    await expect(api.waitGitHubAuth('auth-1')).resolves.toEqual(authorized);
    await expect(api.githubAuthRepositories('auth-1')).resolves.toEqual({ repositories: ['small-tale/hotsheet2'] });
    await expect(api.cancelGitHubAuth('auth-1')).resolves.toBeUndefined();
    expect(fetchMock).toHaveBeenNthCalledWith(
      1,
      '/api/github-auth/device',
      expect.objectContaining({ method: 'POST', body: '{"web_base":"https://github.test"}' }),
    );
    expect(fetchMock).toHaveBeenNthCalledWith(2, '/api/github-auth/device/auth-1', expect.any(Object));
    expect(fetchMock).toHaveBeenNthCalledWith(3, '/api/github-auth/device/auth-1/repositories', expect.any(Object));
    expect(fetchMock).toHaveBeenNthCalledWith(
      4,
      '/api/github-auth/device/auth-1',
      expect.objectContaining({ method: 'DELETE' }),
    );
    expect(JSON.stringify(fetchMock.mock.calls)).not.toContain('access_token');
    fetchMock.mockRestore();
  });
});

describe('terminal dashboard transport', () => {
  it('lists terminals, reads a safely encoded snapshot, and creates a project terminal', async () => {
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(
        new Response(JSON.stringify([{ id: 'agent/1', alive: true, busy: false }]), { status: 200 }),
      )
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ id: 'agent/1', alive: true, busy: false, scrollback: 'ready' }), { status: 200 }),
      )
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ id: 'terminal-2', alive: true, busy: false }), { status: 200 }),
      )
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ id: 'terminal-3', alive: true, busy: false }), { status: 200 }),
      )
      .mockResolvedValueOnce(new Response(null, { status: 204 }))
      .mockResolvedValueOnce(new Response(null, { status: 204 }));
    const api = new Api('/api');
    await expect(api.terminals()).resolves.toHaveLength(1);
    await expect(api.terminal('agent/1')).resolves.toMatchObject({ scrollback: 'ready' });
    await expect(
      api.createTerminal({ cwd: '/project root', connect: 'codex', model: 'gpt-5.4', effort: 'high' }),
    ).resolves.toMatchObject({ id: 'terminal-2' });
    await expect(api.createTerminal({ cwd: '/project root', shell_command: 'npm run lint' })).resolves.toMatchObject({
      id: 'terminal-3',
    });
    await expect(api.deleteTerminal('agent/1')).resolves.toBeUndefined();
    await expect(api.clearTerminalHalt('agent/1', '2026-10-06T01:00:00Z')).resolves.toBeUndefined();
    expect(fetchMock).toHaveBeenNthCalledWith(1, '/api/terminals', expect.any(Object));
    expect(fetchMock).toHaveBeenNthCalledWith(2, '/api/terminals/agent%2F1', expect.any(Object));
    expect(fetchMock).toHaveBeenNthCalledWith(
      3,
      '/api/terminals',
      expect.objectContaining({
        method: 'POST',
        body: '{"cwd":"/project root","connect":"codex","model":"gpt-5.4","effort":"high"}',
      }),
    );
    expect(fetchMock).toHaveBeenNthCalledWith(
      4,
      '/api/terminals',
      expect.objectContaining({ method: 'POST', body: '{"cwd":"/project root","shell_command":"npm run lint"}' }),
    );
    expect(fetchMock).toHaveBeenNthCalledWith(
      5,
      '/api/terminals/agent%2F1',
      expect.objectContaining({ method: 'DELETE' }),
    );
    expect(fetchMock).toHaveBeenNthCalledWith(
      6,
      '/api/terminals/agent%2F1/halt?at=2026-10-06T01%3A00%3A00Z',
      expect.objectContaining({ method: 'DELETE' }),
    );
    fetchMock.mockRestore();
  });

  it('posts a shared clear and surfaces an older broker as unsupported (HS2-HA0Z3A)', async () => {
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(new Response(null, { status: 204 }))
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ error: 'the running terminal broker predates the shared clear' }), {
          status: 501,
        }),
      );
    const api = new Api('/api');
    await expect(api.clearTerminal('agent/1')).resolves.toBeUndefined();
    expect(fetchMock).toHaveBeenNthCalledWith(
      1,
      '/api/terminals/agent%2F1/clear',
      expect.objectContaining({ method: 'POST' }),
    );
    await expect(api.clearTerminal('agent/1')).rejects.toThrow();
    fetchMock.mockRestore();
  });
});

describe('terminal settings transport', () => {
  it('keeps the global-history opt-out behind a machine-local host API', async () => {
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(async () => new Response('{"inherit_global_shell_history":true}', { status: 200 }));
    const api = new Api('/api');
    await expect(api.terminalSettings()).resolves.toEqual({ inherit_global_shell_history: true });
    await api.saveTerminalSettings({ inherit_global_shell_history: false });
    expect(fetchMock).toHaveBeenNthCalledWith(1, '/api/terminal-settings', expect.any(Object));
    expect(fetchMock).toHaveBeenNthCalledWith(
      2,
      '/api/terminal-settings',
      expect.objectContaining({ method: 'PUT', body: '{"inherit_global_shell_history":false}' }),
    );
    fetchMock.mockRestore();
  });
});

describe('ticket search transport', () => {
  it('requests a bounded checkout page with an opaque cursor', async () => {
    const page = {
      items: [],
      counts: {
        total: 0,
        queued: 0,
        backlog: 0,
        archive: 0,
        open: 0,
        up_next: 0,
        active: 0,
        started: 0,
        completed_today: 0,
      },
    };
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValue(new Response(JSON.stringify(page), { status: 200 }));
    await expect(
      new Api('/api').checkoutTicketPage('folder with spaces', 200, '0.01ARZ3NDEKTSV4RRFFQ69G5FAV', {
        open: true,
        sort: 'updated',
        direction: 'descending',
      }),
    ).resolves.toEqual(page);
    const target = defined(fetchMock.mock.calls[0])[0];
    expect(typeof target).toBe('string');
    if (typeof target !== 'string') throw new Error('expected a string request target');
    const requested = new URL(target, 'https://hotsheet.test');
    expect(requested.pathname).toBe('/api/checkouts/folder%20with%20spaces/tickets');
    expect(requested.searchParams.get('page_size')).toBe('200');
    expect(requested.searchParams.get('cursor')).toBe('0.01ARZ3NDEKTSV4RRFFQ69G5FAV');
    expect(requested.searchParams.get('open')).toBe('true');
    expect(requested.searchParams.get('sort')).toBe('updated');
    expect(requested.searchParams.get('direction')).toBe('descending');
    expect(requested.searchParams.get('summary_days')?.split(',')).toHaveLength(8);
    fetchMock.mockRestore();
  });
  it('sends trimmed text through the comprehensive checkout query', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response('[]', { status: 200 }));
    await new Api('/api').checkoutTickets('folder with spaces', '  HS2-QQRY00  ');
    expect(fetchMock).toHaveBeenCalledWith(
      '/api/checkouts/folder%20with%20spaces/tickets?text=HS2-QQRY00',
      expect.any(Object),
    );
    fetchMock.mockRestore();
  });
  it('requests non-compact provider-indexed rows for advanced search', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response('[]', { status: 200 }));
    await new Api('/api').checkoutTickets('demo', { text: ' referenced ticket ', compact: false, up_next: true });
    expect(fetchMock).toHaveBeenCalledWith(
      '/api/checkouts/demo/tickets?text=referenced+ticket&compact=false&up_next=true',
      expect.any(Object),
    );
    fetchMock.mockRestore();
  });
  it('encodes inline attachment and lifecycle filters as structured query fields', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response('[]', { status: 200 }));
    await new Api('/api').checkoutTickets('demo', {
      tags: 'client,needs design',
      has_attachment: true,
      has_media_annotation: true,
      has_commit: true,
      attachment: '*.png',
      completed_after: '2026-09-01T03:05:00.000Z',
    });
    expect(fetchMock).toHaveBeenCalledWith(
      '/api/checkouts/demo/tickets?tags=client%2Cneeds+design&has_attachment=true&has_media_annotation=true&has_commit=true&attachment=*.png&completed_after=2026-09-01T03%3A05%3A00.000Z',
      expect.any(Object),
    );
    fetchMock.mockRestore();
  });
  it('sends the lone AI creator filter to the bounded checkout API (HS2-18QFJ5)', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response('[]', { status: 200 }));
    await new Api('/api').checkoutTickets('demo', { ai_created: true });
    expect(fetchMock).toHaveBeenCalledWith('/api/checkouts/demo/tickets?ai_created=true', expect.any(Object));
    fetchMock.mockRestore();
  });
});

describe('bounded whole-checkout reads', () => {
  function fullRow(slug: string) {
    return {
      connection_id: 'git',
      native_id: slug,
      qualified_id: `git:${slug}`,
      id: slug,
      slug,
      title: slug,
      up_next: false,
      feedback_needed: false,
      tags: [],
      blocked_by: [],
      claim_count: 0,
    };
  }

  it('pages every row through cursors with a projection instead of one unpaged response', async () => {
    const pages = [
      { items: [{ slug: 'A-1', title: 'One' }], next_cursor: 'v2.first', counts: null },
      { items: [{ slug: 'A-2', title: 'Two' }], counts: null },
    ];
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(() => Promise.resolve(new Response(JSON.stringify(pages.shift()), { status: 200 })));
    const rows = await new Api('/api').checkoutTicketRowsPaged('demo', { fields: 'title' });
    expect(rows.items.map((row) => row.title)).toEqual(['One', 'Two']);
    expect(rows.sourceErrors).toEqual([]);
    const urls = fetchMock.mock.calls.map(([url]) => new URL(url as string, 'http://host'));
    expect(urls).toHaveLength(2);
    for (const url of urls) {
      expect(url.pathname).toBe('/api/checkouts/demo/tickets');
      expect(url.searchParams.get('page_size')).toBe('500');
      expect(url.searchParams.get('fields')).toBe('title');
      // Counts are ignored by the walk, so every page opts out of them (HS2-VPEAM4).
      expect(url.searchParams.get('counts')).toBe('false');
      expect(url.searchParams.has('summary_days')).toBe(false);
    }
    expect(urls[0]?.searchParams.has('cursor')).toBe(false);
    expect(urls[1]?.searchParams.get('cursor')).toBe('v2.first');
    fetchMock.mockRestore();
  });
  it('rejects a server that repeats a cursor instead of looping forever', async () => {
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(() =>
        Promise.resolve(
          new Response(JSON.stringify({ items: [], next_cursor: 'v2.same', counts: null }), { status: 200 }),
        ),
      );
    await expect(new Api('/api').checkoutTicketRowsPaged('demo')).rejects.toThrow('repeated cursor');
    expect(fetchMock).toHaveBeenCalledTimes(2);
    fetchMock.mockRestore();
  });
  it('aggregates partial-source errors across bounded pages', async () => {
    const pages = [
      { items: [fullRow('HS2-ONE')], next_cursor: 'next', counts: null, source_errors: ['source unavailable'] },
      { items: [fullRow('HS2-TWO')], counts: null },
    ];
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(() => Promise.resolve(new Response(JSON.stringify(pages.shift()), { status: 200 })));
    await expect(new Api('/api').checkoutTicketRowsPaged('demo')).resolves.toMatchObject({
      items: [{ slug: 'HS2-ONE' }, { slug: 'HS2-TWO' }],
      sourceErrors: ['source unavailable'],
    });
    fetchMock.mockRestore();
  });
  it('keeps counts and summary days on ordinary checkout pages', async () => {
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValue(
        new Response(JSON.stringify({ items: [], counts: checkoutTicketCountsFixture() }), { status: 200 }),
      );
    await new Api('/api').checkoutTicketPage('demo', 50, 'v2.next', { sort: 'title' });
    const url = new URL(defined(fetchMock.mock.calls[0])[0] as string, 'http://host');
    expect(url.searchParams.get('page_size')).toBe('50');
    expect(url.searchParams.get('cursor')).toBe('v2.next');
    expect(url.searchParams.get('sort')).toBe('title');
    expect(url.searchParams.get('summary_days')?.split(',')).toHaveLength(8);
    expect(url.searchParams.has('counts')).toBe(false);
    fetchMock.mockRestore();
  });
  it('sends an explicit unpaged limit that accepts truncation', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response('[]', { status: 200 }));
    await new Api('/api').checkoutTickets('demo', { text: 'HS2-QQRY00', compact: true, limit: 500 });
    expect(fetchMock).toHaveBeenCalledWith(
      '/api/checkouts/demo/tickets?text=HS2-QQRY00&compact=true&limit=500',
      expect.any(Object),
    );
    fetchMock.mockRestore();
  });
  it('retains partial and truncated flags on unpaged checkout rows', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValue(
      new Response(JSON.stringify([fullRow('HS2-ONE')]), {
        status: 200,
        headers: { 'x-hotsheet-partial': 'true', 'x-hotsheet-truncated': 'true' },
      }),
    );
    await expect(new Api('/api').checkoutTickets('demo', { limit: 1 })).resolves.toMatchObject({
      items: [{ slug: 'HS2-ONE' }],
      partial: true,
      truncated: true,
    });
    fetchMock.mockRestore();
  });
});

describe('checkout bulk update transport', () => {
  it('sends every selected ticket through one batch request', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response('[]', { status: 200 }));
    await new Api('/api').batchUpdateCheckoutTickets('folder with spaces', [
      { id: 'one', patch: { status: 'verified', expected_token: 'token-1' } },
      { id: 'two', patch: { priority: 'urgent', expected_token: 'token-2' } },
    ]);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(fetchMock).toHaveBeenCalledWith(
      '/api/checkouts/folder%20with%20spaces/batch',
      expect.objectContaining({
        method: 'POST',
        body: '{"updates":[{"id":"one","status":"verified","expected_token":"token-1"},{"id":"two","priority":"highest","expected_token":"token-2"}],"actor":{"role":"human"}}',
      }),
    );
    fetchMock.mockRestore();
  });
});

describe('checkout Trash transport', () => {
  it('empties Trash through the checkout-scoped capability route', async () => {
    const payload = { purged: 2, tickets: ['HS2-ONE', 'HS2-TWO'] };
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValue(new Response(JSON.stringify(payload), { status: 200 }));
    await expect(new Api('/api').emptyCheckoutTrash('folder with spaces')).resolves.toEqual(payload);
    expect(fetchMock).toHaveBeenCalledWith(
      '/api/checkouts/folder%20with%20spaces/trash/empty',
      expect.objectContaining({ method: 'POST' }),
    );
    fetchMock.mockRestore();
  });
  it('previews how many Trash tickets a retention would purge (HS2-KPD942)', async () => {
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(async () => new Response('{"trash_cleanup_days":7,"purge_count":3}', { status: 200 }));
    await expect(new Api('/api').trashPurgePreview('folder with spaces', 7)).resolves.toEqual({
      trash_cleanup_days: 7,
      purge_count: 3,
    });
    expect(fetchMock).toHaveBeenCalledWith(
      '/api/checkouts/folder%20with%20spaces/trash/purge-preview?days=7',
      expect.any(Object),
    );
    fetchMock.mockRestore();
  });
  it('reads and writes the shared project time zone (HS2-SZF152)', async () => {
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(async () => new Response('{"time_zone":"Europe/Berlin"}', { status: 200 }));
    const api = new Api('/api');
    await expect(api.timeZoneSettings('folder with spaces')).resolves.toEqual({ time_zone: 'Europe/Berlin' });
    await expect(api.saveTimeZoneSettings('folder with spaces', 'Europe/Berlin')).resolves.toEqual({
      time_zone: 'Europe/Berlin',
    });
    expect(fetchMock).toHaveBeenNthCalledWith(
      1,
      '/api/checkouts/folder%20with%20spaces/time-zone-settings',
      expect.any(Object),
    );
    expect(fetchMock).toHaveBeenNthCalledWith(
      2,
      '/api/checkouts/folder%20with%20spaces/time-zone-settings',
      expect.objectContaining({ method: 'PUT', body: '{"time_zone":"Europe/Berlin"}' }),
    );
    fetchMock.mockRestore();
  });
  it('reads and writes the shared Trash retention setting', async () => {
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(async () => new Response('{"trash_cleanup_days":14}', { status: 200 }));
    const api = new Api('/api');
    await expect(api.trashSettings('folder with spaces')).resolves.toEqual({ trash_cleanup_days: 14 });
    await expect(api.saveTrashSettings('folder with spaces', { trash_cleanup_days: 21 })).resolves.toEqual({
      trash_cleanup_days: 14,
    });
    expect(fetchMock).toHaveBeenNthCalledWith(
      1,
      '/api/checkouts/folder%20with%20spaces/trash-settings',
      expect.any(Object),
    );
    expect(fetchMock).toHaveBeenNthCalledWith(
      2,
      '/api/checkouts/folder%20with%20spaces/trash-settings',
      expect.objectContaining({ method: 'PUT', body: '{"trash_cleanup_days":21}' }),
    );
    fetchMock.mockRestore();
  });
});

describe('structured ticket close transport', () => {
  it('sends duplicate outcomes and canonical target identity through the checkout route', async () => {
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValue(new Response(JSON.stringify(storedTicket('git')), { status: 200 }));
    await new Api('/api').closeCheckoutTicket('folder with spaces', 'source/1', 'duplicate', {
      project_id: 'other-project',
      connection_id: 'git-other',
      native_id: 'target-1',
    });
    expect(fetchMock).toHaveBeenCalledWith(
      '/api/checkouts/folder%20with%20spaces/tickets/source%2F1/close',
      expect.objectContaining({
        method: 'POST',
        body: '{"reason":"duplicate","duplicate_of":{"project_id":"other-project","connection_id":"git-other","native_id":"target-1"},"actor":{"role":"human"}}',
      }),
    );
    fetchMock.mockRestore();
  });
  it('reads provider-aware reverse duplicate backlinks through the exact ticket route', async () => {
    const payload = {
        backlinks: [
          {
            reference: '@alpha/git:one',
            project_id: 'alpha',
            project_name: 'Alpha',
            connection_id: 'git',
            native_id: 'one',
            qualified_id: 'git:one',
            slug: 'HS2-ONE',
            title: 'Duplicate',
          },
        ],
        inaccessible_projects: [{ project_id: 'offline', project_name: 'Offline' }],
      },
      fetchMock = vi
        .spyOn(globalThis, 'fetch')
        .mockResolvedValue(new Response(JSON.stringify(payload), { status: 200 }));
    await expect(
      new Api('/api').checkoutTicketDuplicateBacklinks('folder with spaces', 'git:target/1'),
    ).resolves.toEqual(payload);
    expect(fetchMock).toHaveBeenCalledWith(
      '/api/checkouts/folder%20with%20spaces/tickets/git%3Atarget%2F1/duplicate-backlinks',
      expect.anything(),
    );
    fetchMock.mockRestore();
  });
});

describe('ticket code review transport', () => {
  it('reads review targets and accepts an empty successful launch response', async () => {
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ commits: [], ranges: [], truncated: false }), { status: 200 }),
      )
      .mockResolvedValueOnce(new Response(null, { status: 204 }))
      .mockResolvedValueOnce(new Response(null, { status: 204 }));
    const api = new Api('/api');
    await api.codeReview('folder with spaces', 'ticket/1');
    await expect(
      api.openCodeReview('folder with spaces', 'ticket/1', { mode: 'commit', commit: 'abc' }),
    ).resolves.toBeUndefined();
    await expect(
      api.openCodeReview('folder with spaces', 'ticket/1', { mode: 'ticket_file', paths: ['src/a b.ts'] }),
    ).resolves.toBeUndefined();
    expect(fetchMock).toHaveBeenNthCalledWith(
      1,
      '/api/checkouts/folder%20with%20spaces/tickets/ticket%2F1/code-review',
      expect.any(Object),
    );
    expect(fetchMock).toHaveBeenNthCalledWith(
      2,
      '/api/checkouts/folder%20with%20spaces/tickets/ticket%2F1/code-review',
      expect.objectContaining({ method: 'POST', body: '{"mode":"commit","commit":"abc"}' }),
    );
    expect(fetchMock).toHaveBeenNthCalledWith(
      3,
      '/api/checkouts/folder%20with%20spaces/tickets/ticket%2F1/code-review',
      expect.objectContaining({ method: 'POST', body: '{"mode":"ticket_file","paths":["src/a b.ts"]}' }),
    );
    fetchMock.mockRestore();
  });
});

describe('repository browser transport', () => {
  it('sends host file and review actions through checkout routes', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response(null, { status: 204 }));
    const api = new Api('/api');
    await api.repositoryFileAction('folder with spaces', 'src/a b.ts', 'reveal');
    await api.openRepositoryReview('folder with spaces', { mode: 'range', from: 'aaa', to: 'bbb' });
    await api.openRepositoryReview('folder with spaces', {
      mode: 'worktree_file',
      paths: ['src/a b.ts', 'README.md'],
      area: 'staged',
    });
    expect(fetchMock).toHaveBeenNthCalledWith(
      1,
      '/api/checkouts/folder%20with%20spaces/repository/files/action',
      expect.objectContaining({ method: 'POST', body: '{"path":"src/a b.ts","action":"reveal"}' }),
    );
    expect(fetchMock).toHaveBeenNthCalledWith(
      2,
      '/api/checkouts/folder%20with%20spaces/repository/review',
      expect.objectContaining({ method: 'POST', body: '{"mode":"range","from":"aaa","to":"bbb"}' }),
    );
    expect(fetchMock).toHaveBeenNthCalledWith(
      3,
      '/api/checkouts/folder%20with%20spaces/repository/review',
      expect.objectContaining({
        method: 'POST',
        body: '{"mode":"worktree_file","paths":["src/a b.ts","README.md"],"area":"staged"}',
      }),
    );
    fetchMock.mockRestore();
  });
});

describe('atomic Not Working transport', () => {
  it('sends note, evidence, and concurrency token in one multipart request', async () => {
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValue(
        new Response(JSON.stringify(fullTicket({ status: 'not_started', up_next: true })), { status: 200 }),
      );
    const proof = new File(['proof'], 'proof ünicode.txt', { type: 'text/plain' });
    await new Api('/api').reportNotWorking('git local', 'ticket/1', ' regressed ', [proof], 'token-1');
    const [url, init] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(url).toBe('/api/providers/git%20local/tickets/ticket%2F1/not-working');
    expect(init.method).toBe('POST');
    expect(init.body).toBeInstanceOf(FormData);
    const body = init.body as FormData;
    expect(body.get('note')).toBe('regressed');
    expect(body.get('expected_token')).toBe('token-1');
    expect((body.get('evidence') as File).name).toBe('proof ünicode.txt');
    expect((init.headers as Headers).has('Content-Type')).toBe(false);
    fetchMock.mockRestore();
  });
});

it('allocates distinct transfer operation IDs on LAN HTTP, including failure then retry (HS2-76ZR5P)', async () => {
  const getRandomValues = crypto.getRandomValues.bind(crypto),
    source = { connection_id: 'git-source', native_id: 'ticket-one' } as Parameters<Api['transfer']>[1],
    fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValueOnce(Response.json({ error: 'Rejected' }, { status: 409 }))
      .mockImplementation(async () => Response.json({ status: 'completed' }));
  vi.stubGlobal('crypto', { getRandomValues });
  try {
    const api = new Api('/api');
    await expect(api.transfer('copy', source, 'git-destination')).rejects.toThrow('Rejected');
    await api.transfer('copy', source, 'git-destination');
    await api.transfer('move', source, 'git-destination');
    const requests = fetchMock.mock.calls.map(([, init]) => JSON.parse(init!.body as string));
    expect(new Set(requests.map((body) => body.operation_id)).size).toBe(3);
    for (const body of requests) {
      expect(body.operation_id).toMatch(/^[\da-f]{8}-[\da-f]{4}-4[\da-f]{3}-[89ab][\da-f]{3}-[\da-f]{12}$/);
      expect(body.source).toEqual(source);
      expect(body.destination_connection).toBe('git-destination');
    }
    expect(requests.map((body) => body.confirm)).toEqual([false, false, true]);
  } finally {
    fetchMock.mockRestore();
    vi.unstubAllGlobals();
  }
});

describe('real-time channel transport (HS2-5K3XFW)', () => {
  it('builds the channel socket URL under the same project path', () => {
    expect(new Api('/__hotsheet/project-api/p').realtimeWebSocketUrl('host')).toBe(
      'ws://localhost/__hotsheet/project-api/p/rt/host/ws',
    );
  });
  it('long-polls the channel and maps a protocol mismatch to RealtimeIncompatibleError', async () => {
    const reply = { protocol: 1, epoch: 'e', seq: 3, events: [], latest: [], reset: false };
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(new Response(JSON.stringify(reply), { status: 200 }))
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ error: 'other protocol', code: 'realtime_protocol_mismatch', protocol: 2 }), {
          status: 409,
        }),
      )
      .mockResolvedValueOnce(new Response(JSON.stringify({ error: 'busy', code: 'other' }), { status: 409 }));
    vi.stubGlobal('fetch', fetchMock);
    try {
      const api = new Api('/api'),
        query = new URLSearchParams({ topics: 'host_cpu' }),
        abort = new AbortController();
      await expect(api.realtimePoll('host', query, abort.signal)).resolves.toMatchObject({ seq: 3 });
      expect(fetchMock).toHaveBeenLastCalledWith(
        '/api/rt/host/poll?topics=host_cpu',
        expect.objectContaining({ signal: abort.signal }),
      );
      await expect(api.realtimePoll('host', query, abort.signal)).rejects.toBeInstanceOf(RealtimeIncompatibleError);
      const other = api.realtimePoll('host', query, abort.signal);
      await expect(other).rejects.toBeInstanceOf(ApiHttpError);
      await expect(other).rejects.not.toBeInstanceOf(RealtimeIncompatibleError);
    } finally {
      vi.unstubAllGlobals();
    }
  });
  it('names the tab on the tickets channel only, for the bridge to bind the checkout scope (HS2-44YMZ1)', async () => {
    const socket = new URL(new Api('/__hotsheet/project-api/p').realtimeWebSocketUrl('tickets'));
    expect(socket.pathname).toBe('/__hotsheet/project-api/p/rt/tickets/ws');
    expect(socket.searchParams.getAll('client')).toEqual([CHANGE_STREAM_CLIENT_ID]);
    const reply = { protocol: 1, epoch: 'e', seq: 3, events: [], latest: [], reset: false };
    const fetchMock = vi.fn(async () => new Response(JSON.stringify(reply), { status: 200 }));
    vi.stubGlobal('fetch', fetchMock);
    try {
      const api = new Api('/api'),
        query = new URLSearchParams({ topic: 'store:*', client: 'forged' });
      await api.realtimePoll('tickets', query, new AbortController().signal);
      const url = new URL(String((fetchMock.mock.calls[0] as unknown[])[0]), 'http://localhost');
      expect(url.searchParams.getAll('client')).toEqual([CHANGE_STREAM_CLIENT_ID]);
      // The caller's query is left as it was.
      expect(query.get('client')).toBe('forged');
      await api.realtimePoll('host', new URLSearchParams({ topic: 'x' }), new AbortController().signal);
      expect(String((fetchMock.mock.calls[1] as unknown[])[0])).toBe('/api/rt/host/poll?topic=x');
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

describe('project session close (HS2-ARJ9J1)', () => {
  it('tells the server this tab closed the project', async () => {
    const fetchMock = vi.fn(async () => new Response(null, { status: 204 }));
    vi.stubGlobal('fetch', fetchMock);
    await new Api('/api', 'secret').closeProjectSession();
    expect(fetchMock).toHaveBeenCalledWith(
      `/api/close?client=${encodeURIComponent(CHANGE_STREAM_CLIENT_ID)}`,
      expect.objectContaining({ method: 'POST' }),
    );
    vi.unstubAllGlobals();
  });
});

describe('withHumanActor (HS2-XF81CJ, HS2-9FPHWY)', () => {
  it('adds the human actor only to actor-aware ticket mutations', () => {
    const body = JSON.stringify({ status: 'completed' });
    const human = (path: string, method: string) =>
      JSON.parse(withHumanActor(path, { method, body }).body as string) as Record<string, unknown>;
    expect(human('/checkouts/c/tickets/HS2-1', 'PATCH').actor).toEqual({ role: 'human' });
    expect(human('/checkouts/c/tickets/HS2-1/close', 'POST').actor).toEqual({ role: 'human' });
    expect(human('/checkouts/c/batch', 'POST').actor).toEqual({ role: 'human' });
    expect(human('/tickets/HS2-1?store=x', 'PATCH').actor).toEqual({ role: 'human' });
    // A create records its creator (HS2-9FPHWY) on every create route.
    expect(human('/checkouts/c/tickets', 'POST').actor).toEqual({ role: 'human' });
    expect(human('/checkouts/c/tickets?source=local', 'POST').actor).toEqual({ role: 'human' });
    expect(human('/providers/p/tickets', 'POST').actor).toEqual({ role: 'human' });
    for (const [path, method] of [
      ['/checkouts/c/tickets/HS2-1/attachments/a', 'PUT'],
      ['/checkouts/c/tickets/HS2-1/notes/n', 'PATCH'],
      ['/checkouts/c/tickets', 'GET'],
      ['/checkouts/c/settings', 'PATCH'],
    ] as const)
      expect(human(path, method).actor, `${method} ${path}`).toBeUndefined();
  });

  it('keeps an explicit actor, null authorship, and non-object bodies unchanged', () => {
    for (const body of [
      JSON.stringify({ note: 'x', actor: { role: 'ai', id: 'codex-1' } }),
      JSON.stringify({ note: 'x', actor: null }),
      JSON.stringify(['a']),
      'not json',
    ])
      expect(withHumanActor('/checkouts/c/tickets/HS2-1', { method: 'PATCH', body }).body).toBe(body);
    const form = new FormData();
    expect(withHumanActor('/checkouts/c/tickets/HS2-1', { method: 'PATCH', body: form }).body).toBe(form);
  });
});

describe('command launch records (HS2-PWNPM2)', () => {
  it('posts a shell or AI launch to the command history and parses the recorded run', async () => {
    const run = {
      id: 'r1',
      command_id: 'everything',
      state: 'completed',
      exit_code: null,
      output: [],
      started_at: '2026-10-28T10:00:00Z',
      launch: { kind: 'ai', ticket_slug: 'HS2-AAAAAA' },
    };
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(async () => new Response(JSON.stringify(run), { status: 201 }));
    try {
      const recorded = await new Api('/api').recordCommandLaunch('every thing', {
        kind: 'ai',
        ticket_slug: 'HS2-AAAAAA',
      });
      expect(recorded.launch?.ticket_slug).toBe('HS2-AAAAAA');
      expect(fetchMock).toHaveBeenLastCalledWith(
        '/api/commands/every%20thing/launches',
        expect.objectContaining({ method: 'POST', body: JSON.stringify({ kind: 'ai', ticket_slug: 'HS2-AAAAAA' }) }),
      );
    } finally {
      fetchMock.mockRestore();
    }
  });
});

describe('HS2-P2TCQS Systems asks a machine to re-check sign-in when it opens', () => {
  it('sends sign_in_recheck=now on a stream’s first read and never on its long polls', async () => {
    const capacity = {
      sampled_at_ms: null,
      memory: { free_mb: null, total_mb: null },
      cpu: { load_percent: null, logical_cpus: null },
      disk: { free_mb: null, total_mb: null },
      tools: null,
      sessions: null,
      claims: null,
      claim_namespaces: [],
      version: 'v1',
    };
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(async () => new Response(JSON.stringify(capacity)));
    try {
      const api = new Api('/api');
      await api.machineCapacity('project 1', undefined);
      await api.machineCapacity('project 1', 'v1');
      await api.machineCapacity('project 1', undefined);
      expect(fetchMock.mock.calls.map(([url]) => urlOf(url))).toEqual([
        '/api/checkouts/project%201/target-capacity?sign_in_recheck=now',
        '/api/checkouts/project%201/target-capacity?after=v1&wait_ms=8000',
        '/api/checkouts/project%201/target-capacity?sign_in_recheck=now',
      ]);
    } finally {
      fetchMock.mockRestore();
    }
  });
});
