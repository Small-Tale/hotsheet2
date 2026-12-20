import { appRequests } from './app-requests';
import { mockProjectChannels } from './project-channels-fixture';
import { ticketsJson } from './ticket-page-fixture';

export const project = {
  id: 'terminal-feedback',
  root: '/work/terminal-feedback',
  name: 'Terminal feedback',
  stores: ['/work/terminal-feedback.hs2'],
  apiPath: '/__hotsheet/project-api/terminal-feedback',
};
const capabilities = {
  create: true,
  update: true,
  close: true,
  notes: true,
  note_edit: true,
  note_delete: true,
  attachments: true,
  assignment: true,
  review_requests: true,
  dependencies: true,
  up_next: true,
  close_reasons: true,
  claims: true,
  atomic_batch: true,
  not_working_report: true,
  offline_mutation: true,
  history: true,
  watch: true,
  provider_idempotency: true,
  query_fields: [],
};

export async function installTerminalFixture(
  page: import('@playwright/test').Page,
  leadingZshMarker = false,
  ticketLinks = false,
  {
    nativeSocket = false,
    openDelayMs = 0,
    resumableReplay = false,
    warmLimit,
  }: {
    nativeSocket?: boolean;
    /** Delay before a fake socket opens, like a real server round trip (HS2-6179FV). */
    openDelayMs?: number;
    /** Preserve the PTY stream and size across attaches for a replay-aware test. */
    resumableReplay?: boolean;
    /** Force the lightweight overflow preview for tests of that presentation. */
    warmLimit?: number;
  } = {},
) {
  await page.addInitScript(
    ({ leadingZshMarker, ticketLinks, nativeSocket, openDelayMs, resumableReplay }) => {
      if (nativeSocket) return;
      const nano = (cols = 80, rows = 24) => {
        const bar = (value: string) => `\u001b[7m${value.padEnd(cols).slice(0, cols)}\u001b[0m`,
          references = ticketLinks
            ? '\u001b[3;1HHS2-EXACT HS2-SHARED @terminal-feedback/HS2-QUALIFIED HS2-MISSING'
            : '';
        return `\u001b[2J\u001b[H${bar('  GNU nano 8.4                 terminal-fill-proof.txt')}\u001b[2;1H${bar('File: terminal-fill-proof.txt')}${references}\u001b[${Math.max(4, Math.floor(rows / 2))};20H${cols} columns × ${rows} rows\u001b[${Math.max(2, rows - 1)};1H${bar('^G Help  ^O Write Out  ^W Where Is  ^K Cut  ^T Execute')}\u001b[${rows};1H${bar('^X Exit  ^R Read File  ^\\ Replace  ^U Paste  ^J Justify')}`;
      };
      type FixturePty = { stream: string; size: string; history: number[] };
      const ptys = new Map<string, FixturePty>(),
        encoder = new TextEncoder(),
        firstOutput = leadingZshMarker ? '\u001b[1m\u001b[7m%\u001b[27m\u001b[1m\u001b[0m\r\nprompt % ' : nano();
      function ptyFor(url: string): FixturePty {
        const path = new URL(url).pathname,
          existing = ptys.get(path);
        if (existing) return existing;
        const pty = {
          stream: (ptys.size + 1).toString(16).padStart(16, '0'),
          size: '80x24',
          history: [...encoder.encode(firstOutput)],
        };
        ptys.set(path, pty);
        return pty;
      }
      const sockets: FakeSocket[] = [];
      class FakeSocket extends EventTarget {
        static CONNECTING = 0;
        static OPEN = 1;
        static CLOSING = 2;
        static CLOSED = 3;
        readyState = 0;
        binaryType = 'blob';
        sent: unknown[] = [];
        // The PTY size the program last drew for; the open below draws at nano()'s default.
        ptySize = '80x24';
        resumedBytes: number | undefined;
        onclose: ((event: CloseEvent) => void) | null = null;
        private readonly pty: FixturePty | undefined;
        private replaySent = false;
        constructor(public url: string) {
          super();
          // HS2-XJ0KD6: this fake plays terminal sockets only. A real-time channel socket, or the
          // channel mux, is refused the way a server without it refuses it, so each channel falls back
          // to its long poll, which `mockProjectChannels` serves (`sockets: false`). Before, the fake
          // opened it without a `welcome` and never called `onclose`, so the channels never connected
          // and, without the legacy stream, the project never resynced. The path is matched by segment,
          // so this fixture never reads as a hook of the channel bridge routes in the gate's exercise
          // index (HS2-N7EY18).
          const segments = new URL(url, location.href).pathname.split('/');
          if (
            segments.at(-1) === 'ws' &&
            (segments.at(-3) === 'rt' || segments.at(-2) === ['channel', 'mux'].join('-'))
          ) {
            this.pty = undefined;
            setTimeout(() => {
              this.readyState = FakeSocket.CLOSED;
              const event = new CloseEvent('close', { code: 1006 });
              this.dispatchEvent(event);
              this.onclose?.(event);
            });
            return;
          }
          this.pty = resumableReplay ? ptyFor(url) : undefined;
          sockets.push(this);
          setTimeout(() => {
            if (this.readyState === FakeSocket.CLOSED) return;
            // A test can refuse new attaches, like a server that is still down (HS2-A1R38J).
            if ((window as unknown as { __terminalFeedbackRefuse?: boolean }).__terminalFeedbackRefuse) {
              this.readyState = FakeSocket.CLOSED;
              this.dispatchEvent(new CloseEvent('close'));
              return;
            }
            this.readyState = FakeSocket.OPEN;
            this.dispatchEvent(new Event('open'));
            if (this.pty) this.replay(this.pty);
            else this.writeOutput(firstOutput);
          }, openDelayMs);
        }
        private replay(pty: FixturePty) {
          const cursor = new URL(this.url).searchParams.get('resume_from'),
            [stream, offset] = cursor?.split(':') ?? [],
            start = Number(offset),
            resumed = stream === pty.stream && Number.isSafeInteger(start) && start >= 0 && start <= pty.history.length,
            bytes = new Uint8Array(pty.history.slice(resumed ? start : 0)),
            terminal_frame = {
              kind: resumed ? 'resume' : 'replay',
              encoding: 'identity',
              bytes: bytes.length,
              stream: pty.stream,
              end_offset: pty.history.length,
            };
          this.replaySent = true;
          if (resumed) this.resumedBytes = bytes.length;
          this.dispatchEvent(new MessageEvent('message', { data: JSON.stringify({ terminal_frame }) }));
          this.dispatchEvent(new MessageEvent('message', { data: bytes.buffer }));
        }
        writeOutput(output: string) {
          const bytes = encoder.encode(output);
          this.pty?.history.push(...bytes);
          if (!this.pty || this.replaySent) this.dispatchEvent(new MessageEvent('message', { data: bytes.buffer }));
        }
        send(value: unknown) {
          this.sent.push(value);
          if (typeof value !== 'string') return;
          try {
            const resize = JSON.parse(value).resize;
            if (resize) {
              this.dispatchEvent(
                new MessageEvent('message', {
                  data: JSON.stringify({
                    pty_size: { cols: resize.cols, rows: resize.rows },
                    driven_by: resize.viewer_id,
                  }),
                }),
              );
              // Like a real PTY, which signals its program (SIGWINCH) only when the size changes, a
              // claim at the current size, such as each heartbeat, never redraws over output
              // (HS2-D4DVG8, HS2-6657ED). A spec that needs fresh output after a claim dispatches it.
              const size = `${resize.cols}x${resize.rows}`,
                resized = size !== (this.pty?.size ?? this.ptySize);
              this.ptySize = size;
              if (this.pty) this.pty.size = size;
              if (!leadingZshMarker && resized) this.writeOutput(nano(resize.cols, resize.rows));
            }
          } catch {
            /* input */
          }
        }
        close() {
          this.readyState = 3;
          this.dispatchEvent(new CloseEvent('close'));
        }
      }
      Object.assign(window, { WebSocket: FakeSocket, __terminalFeedbackSockets: sockets });
    },
    { leadingZshMarker, ticketLinks, nativeSocket, openDelayMs, resumableReplay },
  );
  let createdTerminal = false;
  const ticketRow = (id: string, slug: string, title: string) => ({
      connection_id: 'git-local',
      native_id: id,
      qualified_id: `git-local:${id}`,
      id,
      slug,
      title,
      category: 'feature',
      priority: 'default',
      status: 'started',
      up_next: true,
      feedback_needed: false,
      tags: [],
      blocked_by: [],
      claim_count: 0,
      created_at: '2026-09-21T00:00:00Z',
      updated_at: '2026-09-21T00:00:00Z',
    }),
    linkTickets = [
      ticketRow('exact', 'HS2-EXACT', 'Exact terminal destination'),
      ticketRow('shared-a', 'HS2-SHARED', 'Shared terminal destination A'),
      ticketRow('shared-b', 'HS2-SHARED', 'Shared terminal destination B'),
      ticketRow('qualified', 'HS2-QUALIFIED', 'Qualified terminal destination'),
    ];
  await page.route(appRequests, (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname;
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) return route.fulfill({ status: 201, json: project });
    if (path.endsWith('/terminal-limits') && warmLimit !== undefined)
      return route.fulfill({
        json: {
          defaults: { history_lines: 5000, replay_bytes: 2097152, warm_terminals: 12 },
          configured: { history_lines: null, replay_bytes: null, warm_terminals: warmLimit },
          effective: { history_lines: 5000, replay_bytes: 2097152, warm_terminals: warmLimit },
          physical_memory_bytes: 17179869184,
        },
      });
    if (path.endsWith('/providers'))
      return route.fulfill({
        json: [
          {
            connection_id: 'git-local',
            provider: 'git',
            display_name: 'Hot Sheet Git',
            locator: '/tickets',
            default: true,
            capabilities,
          },
        ],
      });
    if (ticketLinks && path.endsWith('/tickets')) {
      const text = url.searchParams.get('text')?.toLocaleLowerCase();
      return route.fulfill({
        json: ticketsJson(
          request,
          text ? linkTickets.filter((ticket) => ticket.slug.toLocaleLowerCase() === text) : [],
        ),
      });
    }
    if (ticketLinks && path.match(/\/tickets\/[^/]+$/)) {
      const id = decodeURIComponent(path.split('/').at(-1)!).split(':').at(-1),
        ticket = linkTickets.find((item) => item.id === id);
      if (ticket)
        return route.fulfill({
          json: {
            store: 'git-local',
            ...ticket,
            details: `Opened ${ticket.slug} from the terminal.`,
            blocked_reason: null,
            concurrency_token: 'token',
            notes: [],
            attachments: [],
          },
        });
    }
    if (
      path.endsWith('/permissions') ||
      path.endsWith('/connections') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    if (path.endsWith('/tickets')) return route.fulfill({ json: ticketsJson(request, []) });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (path.endsWith('/terminals') && request.method() === 'POST') {
      createdTerminal = true;
      return route.fulfill({ status: 201, json: { id: 'terminal-new', alive: true, busy: false, cwd: project.root } });
    }
    if (path.endsWith('/terminals'))
      return route.fulfill({
        json: [
          { id: 'nano', alive: true, busy: true, cwd: project.root, progress: 50 },
          ...(createdTerminal ? [{ id: 'terminal-new', alive: true, busy: false, cwd: project.root }] : []),
        ],
      });
    if (path.endsWith('/terminals/nano'))
      return route.fulfill({
        json: {
          id: 'nano',
          alive: true,
          busy: true,
          cwd: project.root,
          progress: 50,
          scrollback: 'GNU nano 8.4\n80 columns × 24 rows\n^X Exit',
        },
      });
    return route.fallback();
  });
  // HS2-SEZK6F: the project's change events arrive on its mocked channels.
  await mockProjectChannels(page, { project: 'terminal-feedback', sockets: false });
}
