import { expect, type Locator, type Page, test, type TestInfo } from '@playwright/test';
import WebSocket from 'ws';

import { defined } from '../src/test-defined';
import { desktopApp } from './desktop-draft-files-fixture';
import { openUpstreamSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';
import { startScreenOpenProject, waitForStartScreen } from './start-screen';

async function captureWidths(page: Page, control: Locator, name: string, testInfo: TestInfo) {
  for (const [width, state] of [
    [1440, 'wide'],
    [900, 'medium'],
    [390, 'phone'],
    [1440, 'wide-return'],
  ] as const) {
    await page.setViewportSize({ width, height: 900 });
    await page.emulateMedia({ colorScheme: width === 390 || state === 'wide-return' ? 'dark' : 'light' });
    await expect(control).toBeInViewport();
    await waitForSettledMotion(page);
    await page.screenshot({ path: testInfo.outputPath(`host-permission-${name}-${state}.png`) });
  }
}

test('HS2-5K3XFW replays the checkout permission prompt while hidden and refreshes remembered rules', async ({
  context,
  baseURL,
}, testInfo) => {
  const app = await desktopApp(context, baseURL!);
  const { server } = app;
  let releaseReconnect = () => {};
  const requests: Promise<unknown>[] = [];
  try {
    const page = await app.launch();
    const prefix = `/__hotsheet/project-api/${server.checkoutId}`;
    const wire = new URL('/rt/host/ws', server.url);
    wire.protocol = 'ws:';
    wire.searchParams.set('secret', server.secret);
    wire.searchParams.set('checkout', server.checkoutId);
    let active: WebSocket | undefined;
    let connections = 0;
    let welcomes = 0;
    let reconnectHeld: (() => void) | undefined;
    const reconnect = new Promise<void>((resolve) => {
      releaseReconnect = resolve;
    });
    const held = new Promise<void>((resolve) => {
      reconnectHeld = resolve;
    });
    const received: Array<{ kind: string; id: string; cursor: number; message?: string }> = [];
    await page.route(`**${prefix}/ws/poll*`, async (route) => {
      if (!new URL(route.request().url()).searchParams.has('since'))
        await route.fulfill({ json: { cursor: 0, events: [], overflow: false } });
    });
    await page.routeWebSocket(
      (url) => url.pathname === `${prefix}/rt/host/ws`,
      (browser) => {
        const upstream = openUpstreamSocket(browser, wire);
        if (!upstream) return;
        const reconnecting = ++connections > 1;
        active = upstream;
        const ready = new Promise<void>((resolve) => {
          upstream.once('open', resolve);
          upstream.once('close', resolve);
        });
        browser.onMessage(async (message) => {
          if (reconnecting) {
            reconnectHeld?.();
            await reconnect;
          }
          await ready;
          if (upstream.readyState === WebSocket.OPEN) upstream.send(message);
        });
        upstream.on('message', (message: Buffer, binary) => {
          if (binary) return;
          const frame = JSON.parse(message.toString('utf8')) as {
            type: string;
            topic?: string;
            data?: (typeof received)[number];
          };
          if (frame.type === 'welcome') welcomes++;
          if (frame.topic === 'permissions' && frame.data) received.push(frame.data);
          browser.send(message.toString('utf8'));
        });
      },
    );
    await waitForStartScreen(page);
    await startScreenOpenProject(page).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
    await expect.poll(() => welcomes).toBe(1);
    const setVisibility = (visibility: 'visible' | 'hidden') =>
      page.evaluate((state) => {
        Object.defineProperty(document, 'visibilityState', { value: state, configurable: true });
        document.dispatchEvent(new Event('visibilitychange'));
      }, visibility);
    const ask = (action: string) => {
      const waiting = server.request<{ decision: string }>('/permissions/ask', 'POST', {
        project: `checkout:${server.checkoutId}`,
        connection: 'synthetic-host-permission',
        tool: 'Bash',
        action,
      });
      requests.push(waiting.catch(() => undefined));
      return waiting;
    };
    const pending = () => server.request<{ id: number; action: string }[]>('/permissions');

    await setVisibility('hidden');
    expect(active).toBeDefined();
    active?.close();
    const promptAction = 'echo synthetic checkout prompt';
    const promptAnswer = ask(promptAction);
    await expect.poll(async () => (await pending()).some((item) => item.action === promptAction)).toBe(true);
    await held;
    releaseReconnect();
    await expect.poll(() => welcomes).toBeGreaterThan(1);
    await expect.poll(() => received.filter((event) => event.kind === 'permission_asked').length).toBe(1);
    expect(Object.keys(defined(received[0])).sort()).toEqual(['cursor', 'id', 'kind']);

    await setVisibility('visible');
    const popup = page.locator('[data-component="permission-request-popup"]');
    const allowOnce = popup.getByRole('button', { name: 'Allow Once' });
    await expect(popup).toContainText(promptAction);
    await captureWidths(page, allowOnce, 'prompt', testInfo);
    await allowOnce.click();
    expect(await promptAnswer).toEqual({ decision: 'allow' });
    await expect(popup).toHaveCount(0);
    await expect.poll(() => received.some((event) => event.message === 'allow:once')).toBe(true);

    await page.getByLabel('Settings View').click();
    await page.getByRole('button', { name: 'Permissions', exact: true }).click();
    const rules = page.locator('[data-component="permission-rules-settings"]');
    await expect(rules).toBeVisible();
    const ruleAction = 'echo synthetic remembered answer';
    const terminalsRead = page.waitForRequest((request) => new URL(request.url()).pathname === `${prefix}/terminals`);
    const rememberedAnswer = ask(ruleAction);
    await expect.poll(async () => (await pending()).find((item) => item.action === ruleAction)?.id).toBeDefined();
    await terminalsRead;
    const ruleAsk = (await pending()).find((item) => item.action === ruleAction)!;
    await server.request(`/permissions/${ruleAsk.id}`, 'POST', { decision: 'allow', scope: 'chat' });
    expect(await rememberedAnswer).toEqual({ decision: 'allow' });
    await expect.poll(() => received.some((event) => event.kind === 'permission_rules_changed')).toBe(true);
    const rule = rules.locator('[data-permission-rule-scope="chat"]').filter({ hasText: ruleAction });
    await expect(rule).toBeVisible();
    await captureWidths(page, rule, 'rule', testInfo);
  } finally {
    releaseReconnect();
    await context.unrouteAll({ behavior: 'ignoreErrors' });
    await app.stop();
    await Promise.all(requests);
  }
});

test('HS2-5Z8HY5 a machine-scope permission alias reaches the open project only over the host channel', async ({
  context,
  baseURL,
}) => {
  test.setTimeout(120_000);
  const app = await desktopApp(context, baseURL!);
  const { server } = app;
  const requests: Promise<unknown>[] = [];
  try {
    const page = await app.launch();
    const prefix = `/__hotsheet/project-api/${server.checkoutId}`;
    const wire = new URL('/rt/host/ws', server.url);
    wire.protocol = 'ws:';
    wire.searchParams.set('secret', server.secret);
    wire.searchParams.set('checkout', server.checkoutId);
    let welcomes = 0;
    const machine: Array<{ kind: string; store: string }> = [];
    // The legacy change stream answers its handshake and then holds every later read: only the
    // host channel can deliver the permission events.
    await page.route(`**${prefix}/ws/poll*`, async (route) => {
      if (!new URL(route.request().url()).searchParams.has('since'))
        await route.fulfill({ json: { cursor: 0, events: [], overflow: false } });
    });
    await page.routeWebSocket(
      (url) => url.pathname === `${prefix}/rt/host/ws`,
      (browser) => {
        const upstream = openUpstreamSocket(browser, wire);
        if (!upstream) return;
        const ready = new Promise<void>((resolve) => {
          upstream.once('open', resolve);
          upstream.once('close', resolve);
        });
        browser.onMessage(async (message) => {
          await ready;
          if (upstream.readyState === WebSocket.OPEN) upstream.send(message);
        });
        upstream.on('message', (message: Buffer, binary) => {
          if (binary) return;
          const frame = JSON.parse(message.toString('utf8')) as {
            type: string;
            topic?: string;
            data?: { kind: string; store: string };
          };
          if (frame.type === 'welcome') welcomes++;
          if (frame.topic === 'machine_permissions' && frame.data) machine.push(frame.data);
          browser.send(message.toString('utf8'));
        });
      },
    );
    await waitForStartScreen(page);
    await startScreenOpenProject(page).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
    await expect.poll(() => welcomes).toBe(1);

    const action = 'echo synthetic machine-scope prompt';
    const answer = server.request<{ decision: string }>('/permissions/ask', 'POST', {
      project: 'unregistered:/synthetic/outside-every-checkout',
      connection: '',
      tool: 'Bash',
      action,
    });
    requests.push(answer.catch(() => undefined));
    await expect
      .poll(() => machine.filter((event) => event.kind === 'permission_asked').map((event) => event.store))
      .toEqual(['unregistered:/synthetic/outside-every-checkout']);
    const popup = page.locator('[data-component="permission-request-popup"]');
    await expect(popup).toContainText(action);
    await expect(popup).toContainText('This machine');
    await popup.getByRole('button', { name: 'Deny', exact: true }).click();
    expect(await answer).toEqual({ decision: 'deny' });
    await expect(popup).toHaveCount(0);
    await expect.poll(() => machine.some((event) => event.kind === 'permission_resolved')).toBe(true);
  } finally {
    await context.unrouteAll({ behavior: 'ignoreErrors' });
    await app.stop();
    await Promise.all(requests);
  }
});
