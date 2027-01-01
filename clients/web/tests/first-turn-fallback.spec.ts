import { execFile } from 'node:child_process';
import { mkdir, realpath, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { promisify } from 'node:util';

import { expect, type Page, test } from '@playwright/test';

import { defined } from '../src/test-defined';
import { openMockedProject } from './open-mocked-project';
import { nodeScriptProgram } from './orchestration-real-fixtures';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

/**
 * HS2-E0QB55: a default chat whose first turn the provider refused at its limit moves to the next
 * provider, and Drive passes over a limited default, through a real server and two synthetic tools
 * in the fixture home (no real AI tool runs). The limited tool speaks Claude's stream-json on the
 * `claude-channel` transport: a typed limit record and a failed result with no work before them,
 * the shape the transport reads as a refusal before execution. The backup is a spawn tool. All
 * data is synthetic.
 */
const execute = promisify(execFile);
const LIMITED = 'hs-refusing-agent',
  BACKUP = 'hs-backup-agent';

/** A stream-json speaker that refuses every turn at a usage limit before doing any work. */
const REFUSING_STREAM = `
const out = (record) => process.stdout.write(JSON.stringify(record) + '\\n');
const session = 'synthetic-refusing-session';
let answered = false;
process.stdin.setEncoding('utf8');
process.stdin.on('data', () => {
  if (answered) return;
  answered = true;
  out({ type: 'system', subtype: 'init', session_id: session, tools: [] });
  out({
    type: 'assistant',
    error: 'rate_limit',
    apiError: 'usage_limit_reached',
    message: { model: '<synthetic>', content: [{ type: 'text', text: 'Synthetic usage limit reached.' }] },
    parent_tool_use_id: null,
    session_id: session,
  });
  out({
    type: 'result',
    subtype: 'success',
    is_error: true,
    result: 'Synthetic usage limit reached.',
    usage: { input_tokens: 0, output_tokens: 0 },
    session_id: session,
  });
});
process.stdin.on('end', () => process.exit(0));
setTimeout(() => process.exit(0), 60000);
`;

async function writePlugin(home: string, id: string, name: string, drive: string[], capacity: boolean) {
  const plugin = join(home, 'plugins', id);
  await mkdir(plugin, { recursive: true });
  await writeFile(join(plugin, 'instructions.md'), 'Synthetic agent\n');
  await writeFile(
    join(plugin, 'manifest.toml'),
    [
      `id = "${id}"`,
      `display_name = "${name}"`,
      `product_name = "${name}"`,
      'tier = "cli-agent"',
      '[detection]',
      'binaries = ["node"]',
      '[drive]',
      ...drive,
      '[instructions]',
      'target = "AGENTS.md"',
      'section = "instructions.md"',
      '[mcp]',
      'target = ".mcp.json"',
      'format = "claude-json"',
      'server_name = "hotsheet"',
      'command = "hotsheet-mcp"',
      'args = ["--path", "{store}"]',
      '[launch]',
      `program = ${JSON.stringify(process.execPath)}`,
      `args = ["-e", "setInterval(() => {}, 1000000)"]`,
      ...(capacity
        ? [
            '[capacity]',
            'rate_limit_errors = "reported"',
            'usage_limit_errors = "reported"',
            'reset_times = "unknown"',
            'usage_events = "unknown"',
            'cost = "unknown"',
          ]
        : []),
      '',
    ].join('\n'),
  );
  return plugin;
}

async function openRealProject(page: Page, server: Awaited<ReturnType<typeof realTicketServer>>) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  await page.route(`**${apiPath}/**`, async (route) => {
    const incoming = new URL(route.request().url());
    try {
      const response = await proxyFetch(route, {
        url: `${server.url}${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      await route.fulfill({ response });
    } catch {
      await route.abort().catch(() => undefined);
    }
  });
  await routeProjectChangeSocket(page, server, server.checkoutId);
  // The server names a chat's project by its canonical path (macOS temp roots sit under /private).
  const root = await realpath(server.root);
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root, name: 'Synthetic', stores: [server.store], apiPath },
    }),
  );
  await page.goto('/');
  await openMockedProject(page);
}

test('HS2-E0QB55 a refused first turn moves to the next provider, and Drive passes over the limited default', async ({
  page,
}, testInfo) => {
  test.setTimeout(180_000);
  const server = await realTicketServer({
    seed: async ({ env }) => {
      const home = env.HOTSHEET_HOME!;
      const plugin = join(home, 'plugins', LIMITED);
      await mkdir(plugin, { recursive: true });
      // HS2-Q5BQZR: the channel starts its program with only its own arguments, so the script runs through a
      // program file of its own: Windows cannot start a `.js` file, even one with a shebang.
      const script = join(plugin, 'synthetic-stream.cjs');
      await writeFile(script, REFUSING_STREAM);
      const refusing = await nodeScriptProgram(join(plugin, 'synthetic-stream'), script);
      await writePlugin(
        home,
        LIMITED,
        'Refusing Agent',
        ['transport = "claude-channel"', `program = ${JSON.stringify(refusing)}`, 'content = "stdin"'],
        true,
      );
      await writePlugin(
        home,
        BACKUP,
        'Backup Agent',
        [
          'transport = "spawn"',
          `program = ${JSON.stringify(process.execPath)}`,
          `args = ["-e", ${JSON.stringify("process.stdout.write('Backup answer.');")}]`,
          'content = "arg"',
        ],
        false,
      );
    },
  });
  try {
    // A driven chat needs the project set up for its tool (HS2-103 MCP isolation), headless as a person would.
    for (const tool of [LIMITED, BACKUP])
      await execute(server.cli, ['-C', server.store, 'setup', tool, '--project', server.root], {
        cwd: server.root,
        env: server.env,
        timeout: 60_000,
      });
    await server.request('/ai-settings', 'PUT', { tool: LIMITED, fallback_tools: [BACKUP] });
    const turns: { path: string; content: string }[] = [];
    page.on('request', (request) => {
      const path = new URL(request.url()).pathname;
      if (request.method() === 'POST' && /\/drive\/connections\/[^/]+\/turns$/.test(path))
        turns.push({ path, content: String((request.postDataJSON() as { content?: string }).content) });
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await openRealProject(page, server);

    // A new default chat starts on the default: nothing reads limited yet.
    await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
    await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
    const drawer = page.locator('[data-component="terminal-drawer"]');
    await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
    await drawer.locator('[data-terminal-drawer-create]').getByText('AI Chat', { exact: true }).click();
    await expect(drawer.getByRole('tab', { name: 'Refusing Agent chat' })).toHaveAttribute('aria-selected', 'true');
    const chat = drawer.locator('[data-component="ai-conversation"]');
    await chat.getByLabel('Message Refusing Agent', { exact: true }).fill('Summarize the synthetic plan.');
    await chat.getByRole('button', { name: 'Send Message to Refusing Agent' }).click();

    // The provider refused the first turn before any work: the same message moves to the backup,
    // whose tab replaces the empty original, and one toast says why.
    const moved = drawer.getByRole('tab', { name: 'Backup Agent chat' });
    await expect(moved).toHaveAttribute('aria-selected', 'true');
    await expect(drawer.getByRole('tab', { name: 'Refusing Agent chat' })).toHaveCount(0);
    await expect(page.locator('[data-app-toast]').last()).toContainText(
      'Started on Backup Agent. Refusing Agent is at its usage limit',
    );
    await expect.poll(() => turns.length).toBe(2);
    expect(turns.map((turn) => turn.content)).toEqual([
      'Summarize the synthetic plan.',
      'Summarize the synthetic plan.',
    ]);
    expect(turns[1]?.path).not.toBe(defined(turns[0]).path);
    // The backup's turn ran to completion (a spawn tool streams no output, so the chat says so).
    await expect(chat.getByText('Summarize the synthetic plan.')).toBeVisible();
    await expect(chat.getByText('The turn ended without output.')).toBeVisible();
    await expect(chat.locator('.ai-conversation__error')).toHaveCount(0);
    // Nothing is left unread behind the moved turn.
    await expect(page.getByRole('button', { name: /Conversation, \d+ unread/ })).toHaveCount(0);
    // No halt popup: the move already answered the refusal.
    await expect(page.getByRole('dialog', { name: 'AI session halted', exact: true })).toBeHidden();
    // Visual QA captures of the moved chat and its toast: wide, medium, narrow and back, both schemes.
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of [1440, 900, 390, 1440].entries()) {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
        await waitForSettledMotion(page);
        await page.screenshot({ path: testInfo.outputPath(`first-turn-moved-${scheme}-${step}-${width}.png`) });
      }
    }
    await page.emulateMedia({ colorScheme: 'light' });

    // Drive with no provider override now passes over the limited default to the backup's Drive chat,
    // and the button already names it before the press (HS2-99S0ME, option B).
    turns.length = 0;
    const drive = page.locator('#app-left-rail [data-action="toggle-drive"]');
    await expect(drive).toHaveAccessibleName('Drive with Backup Agent');
    await expect(drive).toHaveAttribute('title', /^Drive with Backup Agent\. Refusing Agent is at its usage limit/u);
    await drive.click();
    await expect(drawer.getByRole('tab', { name: 'Backup Agent Drive' })).toHaveAttribute('aria-selected', 'true');
    await expect.poll(() => turns.length).toBe(1);
    expect(turns[0]?.path).toContain(`hotsheet-sidebar-${BACKUP}-`);
    await expect(page.locator('[data-app-toast]').last()).toContainText(
      'Started on Backup Agent. Refusing Agent is at its usage limit',
    );

    // The limited default stays a named pick: retrying it is never blocked.
    await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
    await expect(
      drawer.locator('[data-terminal-drawer-create]').getByText('Refusing Agent', { exact: false }),
    ).not.toHaveCount(0);
  } finally {
    await server.stop(page);
  }
});
