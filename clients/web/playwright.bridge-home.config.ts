import { defineConfig } from '@playwright/test';

import config from './playwright.config';

// Keep the nested fixture outside the ordinary browser shard inventory.
export default defineConfig(config, {
  testDir: './scripts/playwright-fixtures',
  testMatch: 'bridge-home.spec.ts',
});
