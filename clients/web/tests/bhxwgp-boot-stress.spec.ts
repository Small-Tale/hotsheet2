import { test } from '@playwright/test';

import { waitForStartScreen } from './start-screen';

// DIAGNOSTIC ONLY (HS2-BHXWGP): never merge. One cold boot of the real development client per
// attempt, repeated with --repeat-each, to learn whether boot request volume alone reproduces the
// Windows `net::ERR_NO_BUFFER_SPACE` boot failure. Each attempt records its request count.
test('HS2-BHXWGP boot stress: a fresh page reaches the start screen', async ({ page }) => {
  let requests = 0;
  let failed = 0;
  page.on('request', () => {
    requests += 1;
  });
  page.on('requestfailed', () => {
    failed += 1;
  });
  const started = performance.now();
  await page.goto('/');
  await waitForStartScreen(page);
  test.info().annotations.push({
    type: 'bhxwgp-boot',
    description: JSON.stringify({ requests, failed, ms: Math.round(performance.now() - started) }),
  });
});
