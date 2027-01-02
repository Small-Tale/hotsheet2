import { copyFile, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { type AddressInfo, createServer, type Socket } from 'node:net';
import { tmpdir } from 'node:os';
import { delimiter, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';

import { realTicketServer } from '../tests/real-ticket-server';
import {
  permissionBelongsToProject,
  type PermissionRule,
  projectPermissionRules,
  type WirePermissionRequest,
} from './permission-notifications';
import { openReviewedRemoteProject, projectSessionRegistry, proxyProjectRequest } from './project-bridge';
import { discoverRemoteProjects, privateRemoteConnection, type RemoteServerView } from './remote-projects/host';
import { defined } from './test-defined';

// HS2-HSFVHC: remote parity for in-app AI question prompts. A real hosting server owns the
// terminal and its question; this machine's real bridge opens the checkout as a reviewed remote
// project and answers through the same proxied project API the browser uses. Only the two
// credential-store CLI reads (`remote checkouts` and `remote bridge-connection`, backed by the
// OS keychain) are replaced, with the session this test paired over HTTP.
vi.mock('./remote-projects/host', async (importOriginal) => ({
  ...(await importOriginal<typeof import('./remote-projects/host')>()),
  discoverRemoteProjects: vi.fn(),
  privateRemoteConnection: vi.fn(),
}));

const BINDING = '01ARZ3NDEKTSV4RRFFQ69G5FAV';
const PEER_ORIGIN = 'http://127.0.0.1:4999';
const FEEDBACK_DRIVES = ['synthetic-feedback-a', 'synthetic-feedback-b'] as const;

type Host = Awaited<ReturnType<typeof realTicketServer>>;

/**
 * Real client drives with synthetic subprocesses, one log per tool and an event-driven busy turn.
 * A `hold-*` turn stays busy while it holds a loopback connection to the test's {@link holdTurn}
 * listener, whose port sits beside the log. HS2-5K7YMH: the release was a directory `fs.watch`,
 * an FSEvents stream on macOS that a loaded fseventsd delivered late or never, so the queued
 * reply waited out its poll; a socket close reaches the turn without fseventsd.
 */
async function seedFeedbackDrives(home: string) {
  await mkdir(home, { recursive: true });
  const script = join(home, 'feedback-drive-fixture.cjs');
  await writeFile(
    script,
    `const { appendFileSync, readFileSync } = require('node:fs');
const { connect } = require('node:net');
const { dirname, join } = require('node:path');
const [log, prompt] = process.argv.slice(2);
appendFileSync(log, JSON.stringify(prompt) + '\\n');
if (prompt.startsWith('hold-')) {
  const port = Number(readFileSync(join(dirname(log), prompt + '.port'), 'utf8'));
  const held = connect(port, '127.0.0.1');
  held.resume();
  // Released (or the listener is gone): the turn ends.
  held.on('end', () => held.destroy());
  held.on('error', () => held.destroy());
}
`,
  );
  for (const id of FEEDBACK_DRIVES) {
    const plugin = join(home, 'plugins', id);
    const log = join(home, `${id}.jsonl`);
    await mkdir(plugin, { recursive: true });
    await writeFile(log, '');
    await writeFile(join(plugin, 'instructions.md'), 'Synthetic feedback drive\n');
    await writeFile(
      join(plugin, 'manifest.toml'),
      [
        `id = "${id}"`,
        `display_name = "${id}"`,
        `product_name = "${id}"`,
        'tier = "cli-agent"',
        '[detection]',
        'binaries = ["node"]',
        '[drive]',
        'transport = "spawn"',
        `program = ${JSON.stringify(process.execPath)}`,
        `args = ${JSON.stringify([script, log])}`,
        'content = "arg"',
        '[instructions]',
        'target = "AGENTS.md"',
        'section = "instructions.md"',
        '[mcp]',
        'target = ".mcp.json"',
        'format = "claude-json"',
        'server_name = "hotsheet"',
        'command = "hotsheet-mcp"',
        'args = ["--path", "{store}"]',
        '',
      ].join('\n'),
    );
  }
}

/**
 * Listen for one `hold-*` drive turn (HS2-5K7YMH). The turn connects and stays busy until
 * `release()` closes its connection; a turn that connects after the release is refused and ends.
 */
async function holdTurn(home: string, hold: string): Promise<{ release: () => Promise<void> }> {
  const held = new Set<Socket>();
  const server = createServer((socket) => {
    held.add(socket);
  });
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  await writeFile(join(home, `${hold}.port`), String((server.address() as AddressInfo).port));
  let released: Promise<void> | undefined;
  return {
    release: () =>
      (released ??= new Promise<void>((closed) => {
        server.close(() => {
          closed();
        });
        for (const socket of held) socket.destroy();
      })),
  };
}

interface TerminalView {
  id: string;
  launch_cwd?: string;
  question?: { question: string; tool_use_id: string; at: string; questions: unknown; agent?: string };
}

/** Pair a read-write device with the hosting server the way a peer's host does (HS2-AW2AKF). */
async function pairReadWrite(host: Host): Promise<{ token: string; csrf: string }> {
  const pair = (await (
    await fetch(`${host.url}/remote-auth/pair`, {
      method: 'POST',
      headers: { origin: PEER_ORIGIN, 'content-type': 'application/json' },
      body: JSON.stringify({ label: 'Synthetic peer desktop' }),
    })
  ).json()) as { id: string; challenge: string };
  const approved = await fetch(`${host.url}/remote-auth/owner/approve`, {
    method: 'POST',
    headers: { 'x-hotsheet-secret': host.secret, 'content-type': 'application/json' },
    body: JSON.stringify({ id: pair.id, role: 'read_write' }),
  });
  expect(approved.status).toBe(204);
  const redeemed = await fetch(`${host.url}/remote-auth/redeem`, {
    method: 'POST',
    headers: { origin: PEER_ORIGIN, 'content-type': 'application/json' },
    body: JSON.stringify({ id: pair.id, challenge: pair.challenge }),
  });
  expect(redeemed.status).toBe(200);
  const cookies = redeemed.headers.getSetCookie().map((line) => line.split(';')[0]);
  const value = (name: string) =>
    cookies.find((cookie) => defined(cookie).startsWith(`${name}=`))?.slice(name.length + 1) ?? '';
  return { token: value('hs2_remote_session'), csrf: value('hs2_remote_csrf') };
}

describe('HS2-HSFVHC remote project parity through a real hosting server', { timeout: 120_000 }, () => {
  let host: Host;
  let bridgeHome = '';
  let previousHome: string | undefined;
  let previousProbes: string | undefined;
  let remoteId = '';
  let otherRemoteId = '';
  let otherCheckoutId = '';
  let localId = '';
  let feedbackDriveHome = '';
  // A stand-in `codex` on the hosting server's PATH: `codex queue` records its arguments under
  // the session's CODEX_HOME and confirms like codex-cli does (HS2-FKM97G). HS2-86W6R9: it is
  // the cross-platform hs-fake-agent in its Codex mode, copied as `codex[.exe]` and prepended with
  // the platform's PATH delimiter under the inherited PATH key, so it also runs on Windows.
  let fakeCodexBin = '';

  beforeAll(async () => {
    previousProbes = process.env.HOTSHEET_AI_TOOL_PROBES;
    process.env.HOTSHEET_AI_TOOL_PROBES = 'off';
    const suffix = process.platform === 'win32' ? '.exe' : '',
      repo = fileURLToPath(new URL('../../../', import.meta.url)),
      fixture = resolve(repo, process.env.CARGO_TARGET_DIR ?? 'target', `debug/hs-fake-agent${suffix}`);
    fakeCodexBin = await mkdtemp(join(tmpdir(), 'hs2-remote-parity-codex-'));
    await copyFile(fixture, join(fakeCodexBin, `codex${suffix}`));
    host = await realTicketServer({
      canonicalRoot: true,
      terminalBroker: true,
      seed: async ({ env, root, store }) => {
        const pathKey = Object.keys(env).find((key) => key.toLowerCase() === 'path') ?? 'PATH';
        env[pathKey] = `${fakeCodexBin}${delimiter}${env[pathKey] ?? ''}`;
        env.HS_FAKE_AGENT_CODEX = '1';
        feedbackDriveHome = env.HOTSHEET_HOME!;
        await seedFeedbackDrives(feedbackDriveHome);
        await writeFile(
          join(root, '.mcp.json'),
          JSON.stringify({ mcpServers: { hotsheet: { command: 'hotsheet-mcp', args: ['--path', store] } } }),
        );
      },
    });
    // This machine (the bridge) keeps its own home: only its reviewed-server registry lives here.
    previousHome = process.env.HOTSHEET_HOME;
    bridgeHome = await mkdtemp(join(tmpdir(), 'hs2-remote-parity-bridge-'));
    process.env.HOTSHEET_HOME = bridgeHome;
    const { token, csrf } = await pairReadWrite(host);
    const binding: RemoteServerView = {
      id: BINDING,
      label: 'Synthetic host',
      origin: host.url,
      identity: { server_id: 'synthetic-server', ca_fingerprint: null },
      revision: 1,
      revoked: false,
      last_failure: null,
      last_confirmed_checkouts: [],
      stale: false,
    };
    await mkdir(bridgeHome, { recursive: true });
    await writeFile(join(bridgeHome, 'remotes.json'), JSON.stringify({ servers: [binding] }));
    // A second checkout on the same host, open as its own remote tab, for project context.
    const otherRoot = join(dirname(host.root), 'other');
    await mkdir(otherRoot);
    otherCheckoutId = (
      await host.request<{ id: string }>('/checkouts', 'POST', { root: otherRoot, stores: [host.store] })
    ).id;
    vi.mocked(discoverRemoteProjects).mockResolvedValue({
      remote: binding,
      checkouts: [
        { id: host.checkoutId, name: 'Synthetic project', state: 'available', sources: [] },
        { id: otherCheckoutId, name: 'Other project', state: 'available', sources: [] },
      ],
    });
    vi.mocked(privateRemoteConnection).mockResolvedValue({
      binding,
      credentials: { bearer_secret: `session:${token}`, session_origin: PEER_ORIGIN, session_csrf: csrf },
    });
    remoteId = (await openReviewedRemoteProject(BINDING, host.checkoutId)).id;
    otherRemoteId = (await openReviewedRemoteProject(BINDING, otherCheckoutId)).id;
    // The same hosting server opened as a local tab (a local tab's id is its checkout id), so each
    // step runs against both paths.
    localId = host.checkoutId;
    projectSessionRegistry().set(localId, { url: host.url, secret: host.secret, root: host.root });
  });

  afterAll(async () => {
    projectSessionRegistry().delete(remoteId);
    projectSessionRegistry().delete(otherRemoteId);
    projectSessionRegistry().delete(localId);
    await host.stop();
    if (previousHome === undefined) delete process.env.HOTSHEET_HOME;
    else process.env.HOTSHEET_HOME = previousHome;
    if (previousProbes === undefined) delete process.env.HOTSHEET_AI_TOOL_PROBES;
    else process.env.HOTSHEET_AI_TOOL_PROBES = previousProbes;
    await rm(bridgeHome, { recursive: true, force: true, maxRetries: 5 });
    await rm(fakeCodexBin, { recursive: true, force: true, maxRetries: 5 });
  });

  /** A browser request through the bridge's project API, exactly as `Api(apiPath)` sends it. */
  const browser = (projectId: string, path: string, method = 'GET', body?: unknown) =>
    proxyProjectRequest(
      projectId,
      path,
      new Request(`http://bridge.invalid${path}`, {
        method,
        headers: { 'content-type': 'application/json' },
        ...(body === undefined ? {} : { body: JSON.stringify(body) }),
      }),
    );

  /** HS2-WFNQKA: the tab's terminal channel position, read through the same bridge. */
  const terminalChannelMark = async (projectId: string) =>
    (await (await browser(projectId, '/rt/terminal/poll?protocol=1&topic=*&wait_ms=0')).json()) as {
      epoch: string;
      seq: number;
    };

  /** The change events the terminal channel mirrored since `mark`. */
  const terminalChannelSince = async (projectId: string, mark: { epoch: string; seq: number }) =>
    (
      (await (
        await browser(
          projectId,
          `/rt/terminal/poll?protocol=1&topic=*&epoch=${mark.epoch}&after=${String(mark.seq)}&wait_ms=0`,
        )
      ).json()) as { events: Array<{ data: { kind: string; id: string } }> }
    ).events.map((event) => event.data);

  /** The hosting machine's Claude hook, which talks to its own server with the machine secret. */
  const hook = (path: string, method = 'GET', body?: unknown) =>
    fetch(`${host.url}${path}`, {
      method,
      headers: { 'content-type': 'application/json', 'x-hotsheet-secret': host.secret },
      ...(body === undefined ? {} : { body: JSON.stringify(body) }),
    });

  it('HS2-W2BV3V serves attachment media bytes to local and remote tabs, including an image GET', async () => {
    const created = (await (
      await hook(`/checkouts/${host.checkoutId}/tickets`, 'POST', {
        title: 'Synthetic media fixture',
        category: 'task',
      })
    ).json()) as { qualified_id: string };
    const qid = created.qualified_id;
    const png = Buffer.from(
      'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
      'base64',
    );
    const upload = await fetch(
      `${host.url}/checkouts/${host.checkoutId}/tickets/${encodeURIComponent(qid)}/attachments`,
      {
        method: 'POST',
        headers: {
          'x-hotsheet-secret': host.secret,
          'content-type': 'image/png',
          'x-hotsheet-filename': 'dot.png',
          'x-hotsheet-filename-encoding': 'percent',
        },
        body: png,
      },
    );
    expect(upload.status).toBeLessThan(300);
    const uploaded = (await upload.json()) as {
      attachments?: { id: string }[];
      ticket?: { attachments: { id: string }[] };
    };
    const attachment = (uploaded.ticket ?? uploaded).attachments!.at(-1)!;
    const media = (id: string) =>
      `/checkouts/${encodeURIComponent(id)}/tickets/${encodeURIComponent(qid)}/attachments/${encodeURIComponent(attachment.id)}`;
    for (const id of [localId, remoteId]) {
      const response = await browser(id, media(id));
      expect(response.status, id).toBe(200);
      expect(response.headers.get('content-type'), id).toBe('image/png');
      expect(Buffer.from(await response.arrayBuffer()).equals(png), id).toBe(true);
    }
    // The browser's own `<img>` GET through the bridge route: no secret header, only its cookies.
    const { createDevApp } = await import('./dev-server');
    const bridge = createDevApp(true);
    for (const id of [localId, remoteId]) {
      const response = await bridge.request(
        `http://127.0.0.1:5173/__hotsheet/project-api/${encodeURIComponent(id)}${media(id)}`,
        {
          headers: {
            accept: 'image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8',
            'sec-fetch-dest': 'image',
            'sec-fetch-mode': 'no-cors',
            'sec-fetch-site': 'same-origin',
            referer: 'http://127.0.0.1:5173/',
            cookie: 'hotsheet_ui=1',
          },
        },
      );
      expect(response.status, id).toBe(200);
      expect(response.headers.get('content-type'), id).toBe('image/png');
      expect(Buffer.from(await response.arrayBuffer()).equals(png), id).toBe(true);
    }
  });

  // A drive turn spawns a process; under full-suite load it can take seconds, past
  // expect.poll's one-second default (HS2-1T4KGD).
  const DRIVE_POLL = { timeout: 15_000, interval: 50 };

  for (const tab of ['local', 'remote'] as const)
    it(`queues or routes client-drive feedback replies from a ${tab} tab (HS2-2RVHHX)`, async () => {
      const projectId = tab === 'local' ? localId : remoteId;
      const drives = FEEDBACK_DRIVES.map((tool) => ({ tool, id: `${tool}-${tab}` }));
      const first = defined(drives[0]),
        second = defined(drives[1]);
      const hold = `hold-${tab}`;
      const heldTurn = await holdTurn(feedbackDriveHome, hold);
      const hostCheckout = `/checkouts/${encodeURIComponent(host.checkoutId)}`;
      const tabCheckout = `/checkouts/${encodeURIComponent(projectId)}`;
      const turns = async (slug: string) =>
        Promise.all(
          [first, second].map(async ({ tool }) => {
            const log = await readFile(join(feedbackDriveHome, `${tool}.jsonl`), 'utf8');
            return log
              .split('\n')
              .filter(Boolean)
              .map((line) => JSON.parse(line) as string)
              .filter((prompt) => prompt.includes(`answered FEEDBACK NEEDED on ${slug}.`)).length;
          }),
        );
      const ask = async (route: 'queued' | 'choose') => {
        const ticket = await host.request<{ slug: string; connection_id: string; native_id: string }>(
          '/tickets',
          'POST',
          { title: `Synthetic feedback ${route} ${tab}` },
        );
        const ref = encodeURIComponent(`${ticket.connection_id}:${ticket.native_id}`);
        const hostPath = `${hostCheckout}/tickets/${ref}`;
        const tabPath = `${tabCheckout}/tickets/${ref}`;
        const question = await hook(hostPath, 'PATCH', {
          ...(route === 'choose' ? { status: 'started' } : {}),
          note: 'Which synthetic option should the drive take?',
          note_kind: 'feedback_needed',
          actor: { role: 'ai', id: 'synthetic-absent-worker' },
        });
        expect(question.status).toBe(200);
        const { notes } = (await question.json()) as { notes: Array<{ id: string; kind: string }> };
        const requested = notes.find((note) => note.kind === 'feedback_needed')!;
        expect(requested).toBeDefined();
        return { ...ticket, hostPath, tabPath, requestId: requested.id };
      };
      const reply = async (ticket: Awaited<ReturnType<typeof ask>>) => {
        const text = 'Take synthetic option one.';
        const response = await browser(projectId, ticket.tabPath, 'PATCH', {
          note: text,
          response_to: ticket.requestId,
          actor: { role: 'human', id: 'synthetic-person' },
        });
        expect(response.status, await response.clone().text()).toBe(200);
        const result = (await response.json()) as {
          feedback_delivery: { status: string; note_id: string; connection_id?: string; sessions?: unknown[] };
        };
        const delivery = result.feedback_delivery;
        const saved = await hook(ticket.hostPath);
        expect(await saved.json()).toMatchObject({
          notes: expect.arrayContaining([
            expect.objectContaining({ id: delivery.note_id, text, response_to: ticket.requestId }),
          ]),
        });
        return delivery;
      };
      const notify = (ticket: Awaited<ReturnType<typeof ask>>, note: string, connection: string) =>
        browser(projectId, `${ticket.tabPath}/notes/${note}/notify`, 'POST', { connection_id: connection });
      const isBusy = async (id: string) => {
        const response = await browser(projectId, '/connections');
        expect(response.status).toBe(200);
        const items = (await response.json()) as Array<{ id: string; busy: boolean }>;
        return items.find((item) => item.id === id)?.busy;
      };
      try {
        for (const drive of [first, second]) {
          const created = await browser(projectId, '/drive/connections', 'POST', {
            checkout: projectId,
            tool: defined(drive).tool,
            connection_id: defined(drive).id,
          });
          expect(created.status, await created.clone().text()).toBe(201);
          expect(await created.json()).toMatchObject({ id: defined(drive).id, busy: false });
        }

        const queued = await ask('queued');
        const worker = `${defined(first).tool}-${defined(first).id}`;
        const claimed = await hook(`${queued.hostPath}/claim`, 'POST', { worker });
        expect(await claimed.json()).toMatchObject({ claimed_by: worker });
        const holding = await browser(projectId, `/drive/connections/${defined(first).id}/turns`, 'POST', {
          content: hold,
        });
        expect(holding.status, await holding.clone().text()).toBe(202);
        await expect.poll(() => isBusy(defined(first).id), DRIVE_POLL).toBe(true);
        const queuedDelivery = await reply(queued);
        // HS2-XG3RP6: the delivery names why this session received it and who it is.
        expect(queuedDelivery).toEqual({
          status: 'queued',
          note_id: expect.any(String),
          connection_id: defined(first).id,
          route: 'live_claim',
          tool: defined(first).tool,
          worker: `${defined(first).tool}-${defined(first).id}`,
        });
        expect(await turns(queued.slug)).toEqual([0, 0]);
        await heldTurn.release();
        await expect.poll(() => turns(queued.slug), DRIVE_POLL).toEqual([1, 0]);
        await expect.poll(() => isBusy(defined(first).id), DRIVE_POLL).toBe(false);
        expect((await notify(queued, queuedDelivery.note_id, defined(second).id)).status).toBe(409);
        expect(await turns(queued.slug)).toEqual([1, 0]);

        const choose = await ask('choose');
        const chooser = await reply(choose);
        expect(chooser.status).toBe('choose');
        expect(chooser.sessions).toHaveLength(2);
        expect(chooser.sessions).toEqual(
          expect.arrayContaining([first, second].map(({ id, tool }) => ({ id, tool, worker: `${tool}-${id}` }))),
        );
        expect(await turns(choose.slug)).toEqual([0, 0]);
        const selected = await notify(choose, chooser.note_id, defined(second).id);
        expect(selected.status, await selected.clone().text()).toBe(200);
        expect(await selected.json()).toEqual({
          status: 'sent',
          note_id: chooser.note_id,
          connection_id: defined(second).id,
          route: 'person_chose',
          tool: defined(second).tool,
          worker: `${defined(second).tool}-${defined(second).id}`,
        });
        await expect.poll(() => turns(choose.slug), DRIVE_POLL).toEqual([0, 1]);
        await expect.poll(() => isBusy(defined(second).id), DRIVE_POLL).toBe(false);
        expect((await notify(choose, chooser.note_id, defined(first).id)).status).toBe(409);
        expect(await turns(choose.slug)).toEqual([0, 1]);
      } finally {
        await heldTurn.release();
        // A busy drive refuses removal; let a released turn finish so a failed case
        // never leaks a session into the next tab's chooser (HS2-1T4KGD).
        for (const { id } of [first, second]) {
          const deadline = Date.now() + DRIVE_POLL.timeout;
          while ((await isBusy(id)) && Date.now() < deadline) await new Promise((done) => setTimeout(done, 50));
          await browser(projectId, `${tabCheckout}/drive/connections/${id}`, 'DELETE');
        }
      }
    });

  for (const tab of ['local', 'remote'] as const)
    it(`delivers an in-app question answer to the hosting server's hook from a ${tab} tab`, async () => {
      const projectId = tab === 'local' ? localId : remoteId,
        terminal = `question-${tab}`,
        toolUse = `tool-${tab}`,
        session = `session-${tab}`;
      const launched = await browser(projectId, '/terminals', 'POST', {
        id: terminal,
        command: 'cat',
        ...(tab === 'remote' ? { cwd: projectId } : { cwd: host.root }),
      });
      expect(launched.status).toBe(200);
      // The tab's change stream (through the same bridge) is what makes the prompt appear.
      const mark = await terminalChannelMark(projectId);
      const questions = [
        { question: 'Which path?', options: [{ label: 'Left' }, { label: 'Right' }] },
        { question: 'Why?', options: [] },
      ];
      expect(
        (
          await hook(`/terminals/${terminal}/question`, 'POST', {
            question: 'Which path?',
            tool_use_id: toolUse,
            session_id: session,
            questions,
          })
        ).status,
      ).toBe(204);

      expect(await terminalChannelSince(projectId, mark)).toContainEqual(
        expect.objectContaining({ kind: 'terminal_question', id: terminal }),
      );

      // What the tab displays: its own terminal, addressed by the tab's root, with the live question.
      const listed = (await (await browser(projectId, '/terminals')).json()) as TerminalView[];
      const shown = listed.find((item) => item.id === terminal);
      expect(shown?.launch_cwd).toBe(tab === 'remote' ? remoteId : host.root);
      expect(shown?.question).toMatchObject({ question: 'Which path?', tool_use_id: toolUse, questions });
      const at = shown?.question?.at ?? '';

      const answers = { 'Which path?': 'Left', 'Why?': 'Shorter' };
      const answered = await browser(projectId, `/terminals/${encodeURIComponent(terminal)}/question/answer`, 'POST', {
        tool_use_id: toolUse,
        at,
        answers,
      });
      expect(answered.status, await answered.clone().text()).toBe(204);

      // The hook waiting on the hosting machine receives exactly the answer the tab sent.
      const polled = await hook(`/terminals/${terminal}/question?tool_use_id=${toolUse}&session_id=${session}`);
      expect(polled.status).toBe(200);
      expect(await polled.json()).toEqual({ answers });

      // "Answer in terminal" releases the hook to the native prompt from either tab too.
      expect(
        (
          await hook(`/terminals/${terminal}/question`, 'POST', {
            question: 'Again?',
            tool_use_id: `${toolUse}-2`,
            session_id: session,
            questions: [{ question: 'Again?', options: [] }],
          })
        ).status,
      ).toBe(204);
      const again = (
        (await (await browser(projectId, `/terminals/${encodeURIComponent(terminal)}`)).json()) as TerminalView
      ).question;
      expect(again?.tool_use_id).toBe(`${toolUse}-2`);
      const native = await browser(projectId, `/terminals/${encodeURIComponent(terminal)}/question/answer`, 'POST', {
        tool_use_id: `${toolUse}-2`,
        at: again?.at,
        native: true,
      });
      expect(native.status).toBe(204);
      expect(
        (await hook(`/terminals/${terminal}/question?tool_use_id=${toolUse}-2&session_id=${session}`)).status,
      ).toBe(409);
      expect((await browser(projectId, `/terminals/${encodeURIComponent(terminal)}`, 'DELETE')).ok).toBe(true);
    });

  /** A Codex PermissionRequest hook in `terminal`, answered on the hosting machine. */
  const answeredPermissionAsk = async (terminal: string, session: string, action: string) => {
    const asked = hook('/permissions/ask', 'POST', {
      project: `checkout:${host.checkoutId}`,
      connection: '',
      tool: 'Bash',
      action,
      agent: 'codex',
      terminal_id: terminal,
      session_id: session,
    });
    let pending: WirePermissionRequest | undefined;
    await expect
      .poll(async () => {
        pending = ((await (await hook('/permissions')).json()) as WirePermissionRequest[]).find(
          (item) => item.action === action,
        );
        return pending !== undefined;
      })
      .toBe(true);
    expect((await hook(`/permissions/${pending!.id}`, 'POST', { decision: 'allow', scope: 'once' })).status).toBe(200);
    expect((await asked).status).toBe(200);
  };

  for (const [index, tab] of (['local', 'remote'] as const).entries())
    it(`shows a Codex request_user_input_async question in a ${tab} tab and queues its answer`, async () => {
      const projectId = tab === 'local' ? localId : remoteId,
        terminal = `codex-question-${tab}`,
        session = `01a20000-0000-7000-8000-00000000000${index + 1}`,
        itemId = `msg_synthetic${index + 1}`;
      const codexHome = await mkdtemp(join(tmpdir(), 'hs2-remote-parity-codex-home-'));
      try {
        const launched = await browser(projectId, '/terminals', 'POST', {
          id: terminal,
          command: 'cat',
          ...(tab === 'remote' ? { cwd: projectId } : { cwd: host.root }),
        });
        expect(launched.status).toBe(200);
        // The Hot Sheet-launched Codex TUI's SessionStart hook, on the hosting machine.
        expect(
          (
            await hook(`/terminals/${terminal}/ai-connection`, 'POST', {
              agent: 'codex',
              session_id: session,
              codex_home: codexHome,
            })
          ).status,
        ).toBe(204);
        // The live repro: a permission hook run by hand inside the Codex terminal (it inherits the
        // terminal id) named another session id. That ask must not replace the session the TUI's
        // SessionStart reported, or its rollout watch stops and the question never appears.
        await answeredPermissionAsk(terminal, 'synthetic-hand-run-session', `echo replaced-${tab}`);
        const mark = await terminalChannelMark(projectId);
        // Cover the legacy and native reply encodings through the same rollout and answer routes.
        const day = join(codexHome, 'sessions', '2026', '11', '25');
        await mkdir(day, { recursive: true });
        const later = new Date(Date.now() + 2_000).toISOString();
        const rollout = join(day, `rollout-2026-11-25T06-00-00-${session}.jsonl`);
        const record = (value: unknown) => `${JSON.stringify(value)}\n`;
        await writeFile(
          rollout,
          record({
            timestamp: later,
            ordinal: 0,
            type: 'session_meta',
            payload: {
              id: session,
              session_id: session,
              originator: 'codex-tui',
              cli_version: tab === 'local' ? '0.171.0' : '0.177.0',
              source: 'cli',
            },
          }) +
            record({
              timestamp: later,
              ordinal: 1,
              type: 'event_msg',
              payload: {
                type: 'item_completed',
                thread_id: session,
                turn_id: '01a20000-0000-7000-8000-0000000000aa',
                item: {
                  type: 'AgentMessage',
                  id: itemId,
                  content: [{ type: 'text', text: 'Synthetic question text.' }],
                  phase: 'final_answer',
                  delivery: 'async',
                  questions: [{ title: 'Synthetic choice?', options: ['Alpha', 'Beta'] }],
                },
                started_at_ms: 1,
                completed_at_ms: 1,
              },
            }),
        );

        // What the tab displays: the question in Claude's AskUserQuestion shape, marked Codex.
        await expect
          .poll(
            async () =>
              ((await (await browser(projectId, '/terminals')).json()) as TerminalView[]).find(
                (item) => item.id === terminal,
              )?.question?.tool_use_id,
            { timeout: 20_000 },
          )
          .toBe(itemId);
        const shown = ((await (await browser(projectId, '/terminals')).json()) as TerminalView[]).find(
          (item) => item.id === terminal,
        );
        expect(shown?.question).toMatchObject({
          question: 'Synthetic choice?',
          agent: 'codex',
          questions: [{ question: 'Synthetic choice?', options: [{ label: 'Alpha' }, { label: 'Beta' }] }],
        });
        expect(await terminalChannelSince(projectId, mark)).toContainEqual(
          expect.objectContaining({ kind: 'terminal_question', id: terminal }),
        );
        // The asynchronous question leaves the turn running; a permission ask the same session
        // raises meanwhile keeps the question open.
        await answeredPermissionAsk(terminal, session, `echo still-asking-${tab}`);
        expect(
          ((await (await browser(projectId, `/terminals/${encodeURIComponent(terminal)}`)).json()) as TerminalView)
            .question?.tool_use_id,
        ).toBe(itemId);

        // The tab's answer is queued to the Codex session as user input.
        const answered = await browser(
          projectId,
          `/terminals/${encodeURIComponent(terminal)}/question/answer`,
          'POST',
          {
            tool_use_id: itemId,
            at: shown?.question?.at,
            answers: { 'Synthetic choice?': 'Beta' },
          },
        );
        expect(answered.status, await answered.clone().text()).toBe(204);
        const queued = await readFile(join(codexHome, 'queued.txt'), 'utf8');
        const prefix = `queue\n--thread=${session}\n--message=`;
        expect(queued.startsWith(prefix)).toBe(true);
        const reply = queued.slice(prefix.length);
        if (tab === 'local') {
          expect(reply).toBe('Answer from Hot Sheet to your question:\n- Synthetic choice?: Beta\n');
        } else {
          const opening = '<send_user_message_question_reply>\n';
          const closing = '\n</send_user_message_question_reply>\n';
          expect(reply.startsWith(opening) && reply.endsWith(closing)).toBe(true);
          expect(JSON.parse(reply.slice(opening.length, -closing.length))).toEqual([
            {
              answer: 'Beta',
              question: 'Synthetic choice?',
              questionItemId: JSON.stringify(['request_user_input_async', itemId, 0]),
            },
          ]);
        }
        const after = (await (
          await browser(projectId, `/terminals/${encodeURIComponent(terminal)}`)
        ).json()) as TerminalView;
        expect(after.question).toBeUndefined();
      } finally {
        await browser(projectId, `/terminals/${encodeURIComponent(terminal)}`, 'DELETE');
        await rm(codexHome, { recursive: true, force: true, maxRetries: 5 });
      }
    });

  for (const tab of ['local', 'remote'] as const)
    it(`shows a host permission request only in its own ${tab} project and returns the answer`, async () => {
      const projectId = tab === 'local' ? localId : remoteId,
        action = `echo synthetic-${tab}`;
      // The hosting machine's permission hook blocks on this request until someone answers.
      const asked = hook('/permissions/ask', 'POST', {
        project: `checkout:${host.checkoutId}`,
        connection: '',
        tool: 'Bash',
        action,
        agent: 'claude',
      }).then(async (response) => (await response.json()) as { decision: string });
      await expect
        .poll(async () =>
          ((await (await hook('/permissions')).json()) as WirePermissionRequest[]).some(
            (item) => item.action === action,
          ),
        )
        .toBe(true);

      // Every tab of this machine, in browser terms, as the app's permission inbox sees them.
      const tabProject = (id: string, root = id) => ({ id, root, name: id, apiPath: `/__hotsheet/project-api/${id}` });
      const projects =
        tab === 'local' ? [tabProject(localId, host.root)] : [tabProject(remoteId), tabProject(otherRemoteId)];
      for (const viewer of projects) {
        const listed = (await (await browser(viewer.id, '/permissions')).json()) as WirePermissionRequest[];
        const request = listed.find((item) => item.action === action);
        expect(request, viewer.id).toBeDefined();
        expect(permissionBelongsToProject(request!, [], projects, viewer.id), viewer.id).toBe(viewer.id === projectId);
      }

      const request = ((await (await browser(projectId, '/permissions')).json()) as WirePermissionRequest[]).find(
        (item) => item.action === action,
      )!;
      const resolved = await browser(projectId, `/permissions/${request.id}`, 'POST', {
        decision: 'allow',
        scope: 'once',
      });
      expect(resolved.status, await resolved.clone().text()).toBe(200);
      expect(await asked).toEqual({ decision: 'allow' });
    });
  for (const [index, tab] of (['local', 'remote'] as const).entries())
    it(`delivers a FEEDBACK NEEDED reply from a ${tab} tab to the claiming session (HS2-35G9QN)`, async () => {
      const projectId = tab === 'local' ? localId : remoteId;
      const claimant = `feedback-claim-${tab}`;
      const primary = `feedback-primary-${tab}`;
      const worker = `codex-${claimant}`;
      const homes = await mkdtemp(join(tmpdir(), 'hs2-parity-feedback-'));
      try {
        // The original primary must not receive a reply meant for the later claimant.
        for (const [offset, terminal] of [primary, claimant].entries()) {
          const home = join(homes, terminal);
          await mkdir(home);
          const session = `01a20000-0000-7000-8000-0000000000b${index * 2 + offset}`;
          const launched = await browser(projectId, '/terminals', 'POST', {
            id: terminal,
            connect: 'codex',
            cwd: tab === 'remote' ? projectId : host.root,
          });
          expect(launched.status, await launched.clone().text()).toBe(200);
          expect(
            (
              await hook(`/terminals/${terminal}/ai-connection`, 'POST', {
                agent: 'codex',
                session_id: session,
                codex_home: home,
              })
            ).status,
          ).toBe(204);
        }

        const ticket = await host.request<{ slug: string; connection_id: string; native_id: string }>(
          '/tickets',
          'POST',
          { title: `Synthetic feedback parity ${tab}`, category: 'task' },
        );
        const ref = encodeURIComponent(`${ticket.connection_id}:${ticket.native_id}`);
        const hostTicketPath = `/checkouts/${encodeURIComponent(host.checkoutId)}/tickets/${ref}`;
        const tabTicketPath = `/checkouts/${encodeURIComponent(projectId)}/tickets/${ref}`;
        const question = 'Which synthetic option should the claimant take?';
        const asked = await hook(hostTicketPath, 'PATCH', {
          note: question,
          note_kind: 'feedback_needed',
          actor: { role: 'ai', id: `codex-${primary}` },
        });
        expect(asked.status).toBe(200);
        const { notes } = (await asked.json()) as { notes: Array<{ id: string; kind: string; text: string }> };
        const questionNote = notes.find((note) => note.kind === 'feedback_needed' && note.text === question);
        expect(questionNote).toBeDefined();
        // The later claim takes precedence over the AI that asked the question.
        const claimed = await hook(`${hostTicketPath}/claim`, 'POST', { worker });
        expect(claimed.status).toBe(200);
        expect(await claimed.json()).toMatchObject({ claimed_by: worker });
        const reply = 'Take synthetic option one.';
        const response = await browser(projectId, tabTicketPath, 'PATCH', {
          note: reply,
          response_to: questionNote!.id,
          actor: { role: 'human', id: 'synthetic-person' },
        });
        expect(response.status, await response.clone().text()).toBe(200);
        expect(await response.json()).toMatchObject({
          feedback_delivery: { status: 'sent', connection_id: claimant },
        });
        const saved = await hook(hostTicketPath);
        expect(await saved.json()).toMatchObject({
          notes: expect.arrayContaining([expect.objectContaining({ text: reply, response_to: questionNote!.id })]),
        });
        const delivered = await readFile(join(homes, claimant, 'queued.txt'), 'utf8');
        expect(delivered).toContain('Hot Sheet notice: a person answered FEEDBACK NEEDED on');
        expect(delivered).toContain(ticket.slug);
        await expect(readFile(join(homes, primary, 'queued.txt'), 'utf8')).rejects.toMatchObject({ code: 'ENOENT' });
      } finally {
        for (const terminal of [claimant, primary]) await browser(projectId, `/terminals/${terminal}`, 'DELETE');
        await rm(homes, { recursive: true, force: true, maxRetries: 5 });
      }
    });

  for (const tab of ['local', 'remote'] as const)
    it(`lists and edits remembered rules in their owning ${tab} tab (HS2-35G9QN)`, async () => {
      const projectId = tab === 'local' ? localId : remoteId;
      const checkout = `checkout:${host.checkoutId}`;
      const action = `echo synthetic-remembered-${tab}`;
      const ask = () =>
        hook('/permissions/ask', 'POST', { project: checkout, connection: '', tool: 'Bash', action, agent: 'claude' });
      const asked = ask();
      let pending: WirePermissionRequest | undefined;
      await expect
        .poll(async () => {
          pending = ((await (await hook('/permissions')).json()) as WirePermissionRequest[]).find(
            (item) => item.action === action,
          );
          return pending !== undefined;
        })
        .toBe(true);
      expect(
        (await browser(projectId, `/permissions/${pending!.id}`, 'POST', { decision: 'allow', scope: 'session' }))
          .status,
      ).toBe(200);
      expect(await (await asked).json()).toMatchObject({ decision: 'allow' });

      const readRules = async (id: string) => {
        const response = await browser(id, '/permissions/rules');
        expect(response.status).toBe(200);
        return (await response.json()) as PermissionRule[];
      };
      const ownProject = { id: projectId, root: tab === 'local' ? host.root : projectId };
      const listed = projectPermissionRules(await readRules(projectId), ownProject);
      const rule = listed.find((item) => item.exact_action === action);
      expect(rule).toMatchObject({ project: checkout, tool: 'Bash', decision: 'allow', scope: 'session' });
      const otherProject = { id: otherRemoteId, root: otherRemoteId };
      expect(projectPermissionRules(await readRules(otherRemoteId), otherProject)).not.toContainEqual(
        expect.objectContaining({ exact_action: action }),
      );

      const slot = { project: rule!.project, connection: rule!.connection, tool: rule!.tool, action: rule!.action };
      const edited = await browser(projectId, '/permissions/rules', 'PATCH', { ...slot, decision: 'deny' });
      expect(edited.status, await edited.clone().text()).toBe(204);
      const updated = projectPermissionRules(await readRules(projectId), ownProject);
      expect(updated.find((item) => item.exact_action === action)).toMatchObject({
        project: checkout,
        decision: 'deny',
      });
      expect(await (await ask()).json()).toMatchObject({ decision: 'deny' });
      expect((await browser(projectId, '/permissions/rules', 'DELETE', slot)).status).toBe(204);
      expect(projectPermissionRules(await readRules(projectId), ownProject)).not.toContainEqual(
        expect.objectContaining({ exact_action: action }),
      );
    });
});
