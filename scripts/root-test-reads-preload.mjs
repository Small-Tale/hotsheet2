// HS2-WC74CR: the tooling stage's preload; see root-test-reads.mjs.
import { install } from './root-test-reads.mjs';

// HS2-KR98YW: a session's development strategy (docs/34) chooses the gate's own checks. The root
// tests resolve strategies from their own fixture settings, so they never inherit it, here or in
// the processes they start.
delete process.env.HOTSHEET_DEVELOPMENT_STRATEGY;

install();
