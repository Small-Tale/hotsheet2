import { expect } from '@playwright/test';

import type { FullTicket, ToolConnection } from '../src/api';
import { defined } from '../src/test-defined';
import { manualWebKitTest as test } from './browser-slot';
import { insecureOriginProxy, remoteOrigin } from './insecure-origin';
import { backOnPhone, phoneTicketView } from './phone-stack';
import { proxyFetch, realTicketServer } from './real-ticket-server';

for (const width of [390, 1280]) {
  test(`WebKit LAN identities survive draft, attachment, group and chat transitions at ${width}px (HS2-76ZR5P)`, async ({
    baseURL,
    manualWebKit,
  }, testInfo) => {
    test.setTimeout(120_000);
    const cleanups: Array<() => Promise<unknown>> = [];
    try {
      const server = await realTicketServer();
      cleanups.push(server.stop);
      const proxy = await insecureOriginProxy(baseURL!, server);
      cleanups.push(proxy.close);
      const browser = await manualWebKit.launch();
      cleanups.push(() => browser.close());
      const context = await browser.newContext({
        proxy: { server: proxy.url },
        viewport: { width, height: 844 },
        isMobile: width === 390,
      });
      cleanups.push(() => context.close());
      const page = await context.newPage();
      cleanups.push(() => page.unrouteAll({ behavior: 'ignoreErrors' }));
      let releaseThirdUpload: () => void = () => undefined;
      const thirdUploadGate = new Promise<void>((resolve) => {
        releaseThirdUpload = resolve;
      });
      cleanups.push(async () => {
        releaseThirdUpload();
      });
      const apiPath = `/__hotsheet/project-api/${server.checkoutId}`,
        connections: ToolConnection[] = [],
        uploads: string[] = [],
        // Uploads the real store has committed. `uploads` counts intercepted requests,
        // which run ahead of the forwarded write under load (HS2-MCAKGQ).
        storedUploads: string[] = [],
        consoleErrors: string[] = [],
        turns: string[] = [],
        errors: string[] = [],
        resizeDeferrals: Array<{ message: string; name: string; stack: string }> = [];
      page.on('console', (message) => {
        if (message.type() === 'error') consoleErrors.push(message.text());
      });
      page.on('pageerror', (error) => {
        // WebKit documents this stackless native event as next-frame deferral:
        // https://webkit.org/blog/9997/resizeobserver-in-webkit/
        // Keep real exceptions (including a same-message thrown Error) fatal.
        if (
          error.message === 'ResizeObserver loop completed with undelivered notifications.' &&
          !error.name &&
          !error.stack
        )
          resizeDeferrals.push({ message: error.message, name: error.name, stack: error.stack ?? '' });
        else errors.push(error.message);
      });
      await page.addInitScript((root) => {
        localStorage.setItem('hotsheet.open-projects', JSON.stringify([root]));
      }, server.root);
      await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
        route.fulfill({
          status: 201,
          json: {
            id: server.checkoutId,
            root: server.root,
            name: 'LAN browser identities',
            stores: [server.store],
            apiPath,
          },
        }),
      );
      // Only external AI tool execution is faked. Ticket
      // creation and attachment upload/readback use the real isolated Rust store.
      // A remote client must refuse the saved-conversation dialog before it reaches the bridge.
      let openRequests = 0;
      await page.route('**/__hotsheet/conversation-exports/open', (route) => {
        openRequests++;
        return route.fulfill({ json: {} });
      });
      await page.route(`**${apiPath}/**`, async (route) => {
        const request = route.request(),
          url = new URL(request.url()),
          path = url.pathname.slice(apiPath.length);
        if (path === '/ai-tools')
          return route.fulfill({
            json: [
              {
                id: 'codex',
                display_name: 'Codex',
                models: [{ id: 'test', label: 'Test' }],
                default_model: 'test',
                actions: ['send_turn'],
              },
            ],
          });
        if (path === '/ai-settings') return route.fulfill({ json: { tool: 'codex', model: 'test' } });
        if (path === '/connections') return route.fulfill({ json: connections });
        if (path === '/drive/sessions') return route.fulfill({ json: [] });
        if (path === '/drive/connections' && request.method() === 'POST') {
          const body = request.postDataJSON(),
            connection: ToolConnection = {
              id: body.connection_id,
              // A default launch starts the saved default (HS2-1D2JED).
              tool: body.tool === 'default' ? 'codex' : body.tool,
              project: server.root,
              role: 'main',
              busy: false,
              actions: ['send_turn'],
              model: body.model,
            };
          connections.push(connection);
          return route.fulfill({ status: 201, json: connection });
        }
        if (path.endsWith('/turns')) {
          turns.push(request.postDataJSON().content);
          return route.fulfill({ status: 503, json: { error: 'Test tool is offline' } });
        }
        if (path.endsWith('/attachments') && request.method() === 'POST') {
          uploads.push(decodeURIComponent(defined(request.headers()['x-hotsheet-attachment-batch'])));
          // Hold the first attachment on the second ticket. Ticket creation deliberately
          // projects and opens the ticket before its sequential attachment batch settles,
          // so the visible details editor is not the batch-completion boundary.
          if (uploads.length === 3) await thirdUploadGate;
          // Hold the last forwarded write briefly, as a loaded machine does, so the store
          // readback below must wait for committed uploads, not intercepted ones (HS2-MCAKGQ).
          if (uploads.length === 4) await new Promise((resolve) => setTimeout(resolve, 750));
        }
        const response = await proxyFetch(route, {
          url: `${server.url}${path}${url.search}`,
          headers: { ...request.headers(), 'X-Hotsheet-Secret': server.secret },
        });
        if (path.endsWith('/attachments') && request.method() === 'POST' && response.ok())
          storedUploads.push(decodeURIComponent(defined(request.headers()['x-hotsheet-attachment-batch'])));
        return route.fulfill({ response });
      });
      await page.goto(remoteOrigin);
      expect(
        await page.evaluate(() => ({
          secure: isSecureContext,
          uuid: typeof crypto.randomUUID,
          values: typeof crypto.getRandomValues,
        })),
      ).toEqual({ secure: false, uuid: 'undefined', values: 'function' });
      const newTicket = page.getByRole('button', { name: 'New ticket…' }),
        composer = page.getByRole('dialog', { name: 'Create ticket' });
      const filenames = ['first.txt', 'second.txt'];
      await newTicket.click();
      await composer.getByRole('textbox', { name: 'Ticket Title' }).fill('Cancelled draft');
      await composer
        .getByLabel('Drop or browse attachments for new ticket', { exact: true })
        .setInputFiles({ name: 'discarded.txt', mimeType: 'text/plain', buffer: Buffer.from('discarded') });
      await expect(composer.getByRole('button', { name: 'Remove discarded.txt' })).toBeVisible();
      await composer.getByRole('button', { name: 'Cancel' }).click();
      for (const [index, filename] of filenames.entries()) {
        const title = `LAN attachment ${index + 1}`;
        await newTicket.click();
        await composer.getByRole('textbox', { name: 'Ticket Title' }).fill(title);
        await expect(composer.getByRole('button', { name: 'Remove discarded.txt' })).toHaveCount(0);
        await composer.getByLabel('Drop or browse attachments for new ticket', { exact: true }).setInputFiles(
          [filename, `extra-${filename}`].map((name) => ({
            name,
            mimeType: 'text/plain',
            buffer: Buffer.from(`Payload ${name}`),
          })),
        );
        await expect(composer.getByRole('button', { name: `Remove ${filename}`, exact: true })).toBeVisible();
        if (index === 1) await composer.screenshot({ path: testInfo.outputPath(`LAN-attachment-draft-${width}.png`) });
        await composer.getByRole('button', { name: 'Create ticket' }).click();
        await expect(composer).toBeHidden();
        if (width === 390) {
          // Creating a ticket pushes its open Details editor onto the phone stack (HS2-QFW2A7).
          const reader = phoneTicketView(page);
          await expect(reader.getByRole('heading', { name: title, exact: true })).toBeVisible();
          await expect(reader.getByRole('textbox', { name: 'Ticket details' })).toBeVisible();
          await backOnPhone(page);
          await expect(page.getByRole('option', { name: new RegExp(title) })).toBeVisible();
        } else await expect(page.getByRole('textbox', { name: 'Ticket details' })).toBeVisible();
        if (index === 1) {
          await expect.poll(() => uploads.length).toBe(3);
          releaseThirdUpload();
        }
      }
      await expect.poll(() => uploads.length).toBe(4);
      // Read the store only after every forwarded upload has been committed: the fourth
      // request is intercepted before its write lands, so `uploads` alone races the store.
      await expect.poll(() => storedUploads.length).toBe(4);
      expect(uploads[0]).toBe(uploads[1]);
      expect(uploads[2]).toBe(uploads[3]);
      expect(uploads[0]).not.toBe(uploads[2]);
      const tickets = await server.request<Array<{ id: string }>>(`/checkouts/${server.checkoutId}/tickets`);
      expect(tickets).toHaveLength(2);
      for (const row of tickets) {
        const ticket = await server.request<FullTicket>(`/checkouts/${server.checkoutId}/tickets/${row.id}`);
        expect(ticket.attachments).toHaveLength(2);
        expect(new Set(ticket.attachments.map((item) => item.batch_id)).size).toBe(1);
      }
      await page.screenshot({ path: testInfo.outputPath(`LAN-tickets-${width}.png`), fullPage: true });
      await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
      await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
      const drawer = page.locator('[data-component="terminal-drawer"]'),
        create = drawer.getByRole('button', { name: 'New Drawer Item' });
      for (let index = 0; index < 2; index++) {
        await create.click();
        await drawer.getByRole('menuitem', { name: 'AI Chat' }).click();
        const chat = drawer.locator('[data-component="ai-conversation"]');
        await chat.getByLabel('Message Codex', { exact: true }).fill(`LAN turn ${index + 1}`);
        await chat.getByRole('button', { name: 'Send Message to Codex' }).click();
        await expect(chat).toContainText('Test tool is offline');
        await expect(chat).toContainText(`LAN turn ${index + 1}`);
        const halted = page.getByRole('dialog', { name: 'AI session halted', exact: true });
        await expect(halted).toBeVisible();
        await expect(halted).toContainText('Test tool is offline');
        await halted.getByRole('button', { name: 'Dismiss', exact: true }).click();
        await expect(halted).toBeHidden();
        if (width === 390) {
          // Phone chats use the focused drawer layout (HS2-WANEVV).
          await drawer.getByRole('button', { name: 'Exit chat focus', exact: true }).click();
          await expect(create).toBeVisible();
        }
      }
      expect(new Set(connections.map((connection) => connection.id)).size).toBe(2);
      expect(turns).toEqual(['LAN turn 1', 'LAN turn 2']);
      // Opening a saved conversation shows a native file dialog on the server's machine, so a
      // LAN client sees the menu item disabled with the reason (HS2-F78B1S, HS2-PR6N58,
      // HS2-TYS5SS). The insecure-context saved-chat id path stays covered by browser-id unit tests.
      await create.click();
      const saved = drawer.getByRole('menuitem', { name: 'Saved Conversation…' });
      await expect(saved).toHaveAttribute('aria-disabled', 'true');
      await expect(saved).toHaveAttribute(
        'title',
        "Opening a saved conversation happens on the computer running Hot Sheet, so it isn't available from this device.",
      );
      await saved.click({ force: true });
      await page.keyboard.press('Escape');
      expect(openRequests).toBe(0);
      await expect(drawer.getByRole('tab', { name: 'Codex saved chat' })).toHaveCount(0);
      await drawer
        .locator('[data-component="ai-conversation"]')
        .screenshot({ path: testInfo.outputPath(`LAN-saved-conversation-${width}.png`) });
      await page.getByRole('button', { name: 'Workspace Grid' }).click();
      await page.getByRole('button', { name: 'Manage workspace visibility' }).click();
      const visibility = page.locator('[data-terminal-visibility-dialog]'),
        nameDialog = page.locator('[data-terminal-visibility-name-dialog]');
      for (const name of ['Focus one', 'Focus two']) {
        await visibility.getByRole('button', { name: 'Add Visibility Group' }).click();
        await nameDialog.getByRole('textbox', { name: 'Group Name' }).fill(name);
        await nameDialog.getByRole('button', { name: 'Add', exact: true }).click();
        await expect(visibility.getByRole('tab', { name })).toHaveAttribute('aria-selected', 'true');
      }
      const groupIds = await visibility
        .locator('[data-visibility-group-id]')
        .evaluateAll((nodes) =>
          nodes.map((node) => node.getAttribute('data-visibility-group-id')).filter((id) => id !== 'default'),
        );
      expect(new Set(groupIds).size).toBe(2);
      // The name dialog's exit motion keeps it the top modal briefly; Escape then belongs to the visibility dialog.
      await expect(nameDialog).toHaveJSProperty('open', false);
      await page.keyboard.press('Escape');
      await expect(visibility).toBeHidden();
      await page.reload();
      expect(await page.evaluate(() => localStorage.getItem('hotsheet.terminals.visibility-groups'))).toContain(
        'Focus two',
      );
      await expect(page.getByRole('button', { name: 'Workspace Grid' })).toBeVisible();
      // A continuous layout loop must still fail. At the final stable surface, native resize
      // deferrals must stop instead of recurring on later paints. Kerf 5.0.0-beta.72 applies
      // TabBar snapTabs insets outside its ResizeObserver delivery (KF-BJD03Y), so the baseline
      // is taken as soon as the surface is visible (HS2-XQAQMQ).
      const deferralsBeforePaint = resizeDeferrals.length;
      await page.evaluate(
        () =>
          new Promise<void>((resolve) => {
            const step = (left: number) => {
              if (left === 0) resolve();
              else
                requestAnimationFrame(() => {
                  step(left - 1);
                });
            };
            step(10);
          }),
      );
      await testInfo.attach('native-resize-deferrals', {
        body: JSON.stringify(resizeDeferrals),
        contentType: 'application/json',
      });
      expect(resizeDeferrals).toHaveLength(deferralsBeforePaint);
      expect(errors).toEqual([]);
      // WebKit reports a failed or aborted same-origin fetch as an access-control error
      // (HS2-MCAKGQ); none may occur while the page is live and the test still owns it.
      await testInfo.attach('console-errors', { body: JSON.stringify(consoleErrors), contentType: 'application/json' });
      expect(consoleErrors.filter((text) => text.includes('access control checks'))).toEqual([]);
    } finally {
      const failures: unknown[] = [];
      for (const close of cleanups.reverse()) {
        try {
          await close();
        } catch (error) {
          failures.push(error);
        }
      }
      expect(failures).toEqual([]);
    }
  });
}
