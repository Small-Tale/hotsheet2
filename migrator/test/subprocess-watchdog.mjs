// HS2-C6RZAV: the one watchdog for subprocesses that migrator tests run synchronously.
//
// `spawnSync` and `execFileSync` block the event loop, so Vitest's per-test deadline
// (`testTimeout` in vitest.config.mjs, HS2-J0T5TF) cannot fire while a child runs. A hung
// child would then hold the worker forever, so these calls keep a watchdog. It only stops a
// hang. Work that is merely slow under host load (PGlite WASM, npm startup; HS2-QQ9P0P
// measured 2–27 s at load 23–110) must still finish, so the watchdog equals that per-test
// default and is never a shorter fixed value.
export const TEST_TIMEOUT_MS = 10 * 60_000;
export const SUBPROCESS_WATCHDOG_MS = TEST_TIMEOUT_MS;
