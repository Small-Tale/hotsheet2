import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { test } from '@playwright/test';

import { waitForStartScreen } from './start-screen';

// DIAGNOSTIC ONLY (HS2-BHXWGP): never merge. One cold boot of the real development client per
// attempt in a browser launched with a Chromium net log, repeated with --repeat-each, so an
// ERR_NO_BUFFER_SPACE attempt names the failing socket operation and its OS error.
test('HS2-BHXWGP boot stress: a fresh page reaches the start screen', async ({ playwright, baseURL }) => {
  const directory = mkdtempSync(join(tmpdir(), 'bhxwgp-netlog-'));
  const netLog = join(directory, 'net-log.json');
  const browser = await playwright.chromium.launch({
    args: [`--log-net-log=${netLog}`, '--net-log-capture-mode=Default'],
  });
  let requests = 0;
  let failed = 0;
  let passed = false;
  const started = performance.now();
  try {
    const page = await browser.newPage();
    page.on('request', () => {
      requests += 1;
    });
    page.on('requestfailed', () => {
      failed += 1;
    });
    await page.goto(baseURL ?? '/');
    await waitForStartScreen(page);
    passed = true;
  } finally {
    await browser.close();
    test.info().annotations.push({
      type: 'bhxwgp-boot',
      description: JSON.stringify({ requests, failed, ms: Math.round(performance.now() - started) }),
    });
    if (!passed) {
      try {
        const text = readFileSync(netLog, 'utf8');
        const errors = text.split('\n').filter((line) => /"net_error":-|"os_error":/.test(line));
        await test.info().attach('bhxwgp-net-log-errors.txt', { body: errors.join('\n').slice(0, 200_000) });
        await test.info().attach('bhxwgp-net-log.json', { body: text.slice(0, 8_000_000) });
      } catch (error) {
        await test.info().attach('bhxwgp-net-log-missing.txt', { body: String(error) });
      }
    }
    rmSync(directory, { recursive: true, force: true });
  }
});
