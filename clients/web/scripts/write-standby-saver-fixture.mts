// Writes a synthetic standby snapshot for the screen saver hosting check (HS2-MZM988): two stores, one
// stalled, in the exact shape the server leaves for the saver. No customer content.
import { writeFileSync } from 'node:fs';

import { DEMO_LIVE_NOW_MS, demoLiveState } from '../src/ux-demo/live-section-fixtures.ts';

const [, , out] = process.argv;
if (!out) throw new Error('usage: write-standby-saver-fixture <file>');
const now = Date.now();
// Keep the synthetic counters within the real render-time windows (HS2-5MV3PJ).
const minuteOffset = Math.floor(now / 60_000) * 60_000 - DEMO_LIVE_NOW_MS;
const stores = [
  demoLiveState('attention'),
  { ...demoLiveState('stalled'), store: 'second-store', name: 'Second project' },
].map((store) => {
  const { tokens, tickets_updated } = store.rates;
  return {
    ...store,
    rates: {
      tokens: {
        ...tokens,
        minutes: tokens.minutes.map((minute) => ({ ...minute, start_ms: minute.start_ms + minuteOffset })),
      },
      tickets_updated: {
        ...tickets_updated,
        at_ms: tickets_updated.at_ms.map((at) => at + minuteOffset),
      },
    },
  };
});
writeFileSync(
  out,
  JSON.stringify({ version: 1, written_at_ms: now, valid_until_ms: now + 60 * 60_000, live: { epoch_ms: 1, stores } }),
);
