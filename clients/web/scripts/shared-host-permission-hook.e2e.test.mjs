import { execFile } from 'node:child_process';
import { mkdir, writeFile } from 'node:fs/promises';
import { dirname, join } from 'node:path';

import { expect, it } from 'vitest';

import { realTicketServer } from '../tests/real-ticket-server';

// Only the parent's command line stands in for Codex. The OS ancestry lookup, CLI hook,
// loopback server and blocked request/decision use the shipped code.
const fakeHost = `
const { spawnSync } = require('node:child_process');
const hook = spawnSync(process.argv[3], ['permission-hook', '--agent', 'codex'], {
  stdio: 'inherit', timeout: 8000,
});
process.exitCode = hook.status ?? 1;
`;

function runHook(host, mode, cli, cwd, env, action) {
  return new Promise((resolve) => {
    const child = execFile(process.execPath, [host, mode, cli], { cwd, env, timeout: 10_000 }, (error, stdout) => {
      resolve({ exit: error?.code ?? 0, stdout });
    });
    child.stdin.on('error', () => {});
    child.stdin.end(
      JSON.stringify({ hook_event_name: 'PermissionRequest', cwd, tool_name: 'Bash', tool_input: { command: action } }),
    );
  });
}

it.skipIf(process.platform === 'win32')(
  'HS2-04EERS files shared-host native hook asks by cwd',
  async () => {
    const fixture = await realTicketServer({ features: 'defaults', canonicalRoot: true });
    try {
      const scratch = dirname(fixture.root);
      const host = join(scratch, 'fake-host', 'codex');
      const secondRoot = join(scratch, 'second-checkout');
      const nested = join(secondRoot, 'src');
      const outside = join(scratch, 'outside');
      await mkdir(dirname(host));
      await writeFile(host, fakeHost);
      await mkdir(nested, { recursive: true });
      await mkdir(outside);
      const second = await fixture.request('/checkouts', 'POST', { root: secondRoot, stores: [fixture.store] });
      const terminalId = 'fixture-original-terminal';
      await fixture.request('/terminals', 'POST', { id: terminalId, command: '/bin/cat', cwd: fixture.root });
      const env = {
        ...fixture.env,
        HOME: fixture.home,
        USERPROFILE: fixture.home,
        HOTSHEET_SERVER: fixture.url,
        HOTSHEET_SECRET: fixture.secret,
        HOTSHEET_PERMISSION_PROJECT: `checkout:${fixture.checkoutId}`,
        HOTSHEET_TERMINAL_ID: terminalId,
      };

      for (const [mode, cwd, expectedProject, shared] of [
        ['app-server', nested, `checkout:${second.id}`, true],
        ['app-server', outside, fixture.store, true],
        ['--no-daemon', nested, `checkout:${fixture.checkoutId}`, false],
      ]) {
        const action = `echo synthetic-permission-${mode}-${shared && cwd === outside ? 'outside' : 'nested'}`;
        expect(await fixture.request('/permissions', 'GET')).toEqual([]);
        const asking = runHook(host, mode, fixture.cli, cwd, env, action);
        try {
          await expect
            .poll(() => fixture.request('/permissions', 'GET'), { timeout: 5000 })
            .toEqual([expect.objectContaining({ action, project: expectedProject, tool: 'Bash', agent: 'codex' })]);
          const [request] = await fixture.request('/permissions', 'GET');
          const terminals = await fixture.request('/terminals', 'GET');
          const original = terminals.find(({ id }) => id === terminalId);
          expect(original).toBeDefined();
          if (shared) {
            expect(original.ai_connection).toBeUndefined();
            expect(original.last_hook_report).toBeUndefined();
          } else {
            expect(original.ai_connection?.agent).toBe('codex');
            expect(original.last_hook_report?.source).toBe('permission_request');
          }
          await fixture.request(`/permissions/${request.id}`, 'POST', { decision: 'deny', scope: 'once' });
          const result = await asking;
          expect(result.exit).toBe(0);
          expect(JSON.parse(result.stdout)).toMatchObject({
            hookSpecificOutput: { hookEventName: 'PermissionRequest', decision: { behavior: 'deny' } },
          });
        } finally {
          const pending = await fixture.request('/permissions', 'GET');
          for (const request of pending) {
            await fixture.request(`/permissions/${request.id}`, 'POST', { decision: 'deny', scope: 'once' });
          }
          await asking;
        }
      }
    } finally {
      await fixture.stop();
    }
  },
  40_000,
);
