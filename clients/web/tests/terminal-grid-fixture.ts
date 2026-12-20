import type { Page } from '@playwright/test';

import { appRequests } from './app-requests';
import { mockProjectChannels } from './project-channels-fixture';
import { ticketsJson } from './ticket-page-fixture';

/** A fake terminal I/O socket the page records, so a spec can count attaches and closes. */
export interface GridSocketRecord {
  url: string;
  readyState: number;
}

/**
 * Opens a one-project workspace whose drawer shows its terminal grid, with every terminal I/O socket
 * replaced by a recorded fake that answers with `output of <id>` (HS2-AMNNBR, HS2-3Z0TNH).
 */
export async function openGridWorkspace(
  page: Page,
  terminals: readonly string[],
  viewport = { width: 1440, height: 900 },
) {
  await page.setViewportSize(viewport);
  await page.addInitScript(() => {
    localStorage.setItem('hotsheet.open-projects', JSON.stringify(['/work/demo']));
    localStorage.setItem('hotsheet.workspace.active-project-root.v1', '/work/demo');
    localStorage.setItem('hotsheet.terminals.drawer-open', 'true');
    localStorage.setItem('hotsheet.project.demo-checkout.terminal-drawer-selection', 'grid');
    class FakeSocket extends EventTarget {
      static CONNECTING = 0;
      static OPEN = 1;
      static CLOSING = 2;
      static CLOSED = 3;
      readyState = 0;
      binaryType = 'blob';
      sent: unknown[] = [];
      constructor(public url: string) {
        super();
        const owner = window as unknown as { __gridSockets?: FakeSocket[] };
        owner.__gridSockets ??= [];
        owner.__gridSockets.push(this);
        setTimeout(() => {
          this.readyState = 1;
          this.dispatchEvent(new Event('open'));
          const id = decodeURIComponent(url.split('/terminals/')[1]!.split('/')[0]!);
          this.dispatchEvent(
            new MessageEvent('message', { data: new TextEncoder().encode(`output of ${id}\r\n% `).buffer }),
          );
        });
      }
      send(value: unknown) {
        this.sent.push(value);
      }
      close() {
        this.readyState = 3;
        this.dispatchEvent(new CloseEvent('close'));
      }
    }
    Object.assign(window, { WebSocket: FakeSocket });
  });
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname;
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path))
      return route.fulfill({
        status: 201,
        json: {
          id: 'demo-checkout',
          root: '/work/demo',
          name: 'demo',
          stores: ['/work/demo.hs2'],
          apiPath: '/__hotsheet/project-api/demo-checkout',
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
            capabilities: { create: true, update: true, query_fields: [] },
          },
        ],
      });
    if (path.endsWith('/tickets')) return route.fulfill({ json: ticketsJson(request, []) });
    if (path.endsWith('/terminals'))
      return route.fulfill({ json: terminals.map((id) => ({ id, alive: true, busy: false, cwd: '/work/demo' })) });
    if (
      path.endsWith('/permissions') ||
      path.endsWith('/connections') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    return route.continue();
  });
  // HS2-SEZK6F: the project's change events arrive on its mocked channels.
  await mockProjectChannels(page, { project: 'demo-checkout', sockets: false });
  await page.goto('/');
}

export const gridSockets = (page: Page) =>
  page.evaluate(() =>
    ((window as unknown as { __gridSockets?: GridSocketRecord[] }).__gridSockets ?? [])
      .filter((socket) => socket.url.includes('/terminals/'))
      .map(({ url, readyState }) => ({ url, readyState })),
  );
