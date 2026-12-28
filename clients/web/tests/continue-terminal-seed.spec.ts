import { appendFile, copyFile, mkdir, writeFile } from 'node:fs/promises';
import { delimiter, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { expect, test } from '@playwright/test';

import { desktopApp } from './desktop-draft-files-fixture';
import { openMockedProject } from './open-mocked-project';
import { waitForSettledMotion } from './settled-motion';

/**
 * HS2-7NSYRN: "Continue with" on a terminal's limit halt opens the next provider's AI shell, and the
 * real server seeds its session with the halted terminal's transcript, read from the tool's own
 * session record (a Codex rollout here). One toast says the new shell was seeded. The `codex` and
 * `claude` programs are the workspace's portable fake agent; the rollout is synthetic.
 */
test('HS2-7NSYRN Continue on a terminal limit halt seeds the next shell and says so', async ({
  context,
  baseURL,
  browserName,
}) => {
  test.setTimeout(180_000);
  const terminal = 'synthetic-halted-codex',
    session = '00000000-0000-7000-8000-0000000007e2',
    suffix = process.platform === 'win32' ? '.exe' : '',
    repo = fileURLToPath(new URL('../../../', import.meta.url)),
    fixture = resolve(repo, process.env.CARGO_TARGET_DIR ?? 'target', `debug/hs-fake-agent${suffix}`);
  const app = await desktopApp(context, baseURL!, {
    seed: async ({ root, env }) => {
      const bin = join(root, 'synthetic-tools');
      await mkdir(bin);
      for (const tool of ['codex', 'claude']) await copyFile(fixture, join(bin, `${tool}${suffix}`));
      const pathKey = Object.keys(env).find((key) => key.toLowerCase() === 'path') ?? 'PATH';
      env[pathKey] = `${bin}${delimiter}${env[pathKey] ?? ''}`;
      // Each fake TUI ignores its launch line and stays open (HS2-8Q4K4S).
      env.HS_FAKE_AGENT_SCRIPT = '--hold-ms 120000';
    },
  });
  try {
    await app.server.request('/ai-settings', 'PUT', { tool: 'codex', fallback_tools: ['claude'] });
    const home = join(app.server.root, 'synthetic-codex-home'),
      day = join(home, 'sessions/2026/12/20'),
      rollout = join(day, `rollout-2026-12-20T11-00-00-${session}.jsonl`),
      line = (value: unknown) => `${JSON.stringify(value)}\n`,
      event = (timestamp: string, payload: unknown) => line({ timestamp, type: 'event_msg', payload });
    await mkdir(day, { recursive: true });
    await writeFile(
      rollout,
      [
        line({ timestamp: '2026-12-20T11:00:00.000Z', type: 'session_meta', payload: { id: session } }),
        event('2026-12-20T11:00:01.000Z', { type: 'user_message', message: 'Plan the synthetic migration.' }),
        event('2026-12-20T11:00:02.000Z', { type: 'agent_message', message: 'Synthetic plan: three steps.' }),
      ].join(''),
    );
    // A real Codex launch, so the terminal names its tool as a shipped one does.
    await app.server.request('/terminals', 'POST', { id: terminal, connect: 'codex', cwd: app.server.root });
    const report = await fetch(`${app.server.url}/terminals/${terminal}/ai-connection`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'X-Hotsheet-Secret': app.server.secret },
      body: JSON.stringify({ agent: 'codex', session_id: session, codex_home: home }),
    });
    expect(report.status).toBe(204);
    // The toast's 2.5-second reading time (HS2-PC7VRA) ends during the eight-capture visual pass on
    // slower runners, Windows among them (HS2-J1BPTC). Stretch only its lifetime timer, scheduled
    // from toast-lifetime.ts, so the pass resizes around the one toast Continue showed.
    await context.addInitScript(() => {
      const original = window.setTimeout.bind(window);
      window.setTimeout = ((handler: TimerHandler, delay?: number, ...rest: unknown[]) =>
        original(
          handler,
          new Error().stack?.includes('toast-lifetime') ? 600_000 : delay,
          ...rest,
        )) as typeof window.setTimeout;
    });
    const page = await app.launch();
    await openMockedProject(page);
    // The session's next turn ends on its usage limit, after the session reported.
    const now = new Date().toISOString();
    await appendFile(
      rollout,
      event(now, { type: 'task_started', turn_id: 't2' }) +
        event(now, {
          type: 'task_complete',
          turn_id: 't2',
          error: { codex_error_info: 'usage_limit_exceeded', message: 'Synthetic usage limit reached.' },
        }),
    );
    const popup = page.getByRole('dialog', { name: 'AI session halted', exact: true });
    await expect(popup).toBeVisible({ timeout: 30_000 });
    const continueButton = popup.getByRole('button', { name: /^Continue with /u });
    await expect(continueButton).toBeVisible({ timeout: 30_000 });
    const target = (await continueButton.textContent())!.replace(/^Continue with /u, '').trim();
    const opened = page.waitForRequest(
      (request) => request.method() === 'POST' && new URL(request.url()).pathname.endsWith('/terminals'),
    );
    await continueButton.click();
    const body = JSON.parse((await opened).postData() ?? '{}') as Record<string, unknown>;
    expect(body).toMatchObject({ connect: 'claude', continue_from: terminal });
    const toast = page.locator('[data-app-toast]');
    await expect(toast).toContainText(`Continued on ${target} with the Codex transcript.`, { timeout: 30_000 });
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme });
      for (const [label, width] of [
        ['wide', 1440],
        ['medium', 900],
        ['narrow', 390],
        ['wide-return', 1440],
      ] as const) {
        await page.setViewportSize({ width, height: 844 });
        await expect(toast).toBeInViewport();
        await waitForSettledMotion(page);
        await page.screenshot({ path: `target/visual-captures/hs2-7nsyrn-${browserName}-${colorScheme}-${label}.png` });
      }
    }
  } finally {
    await app.stop();
  }
});
