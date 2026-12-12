// HS2-WVN2R3: Node's CLI timeout also limits the whole test file. Supply the
// default at each native declaration to keep isolated files and reporter locations.
export const ROOT_TEST_TIMEOUT_MS = 10 * 60_000;
export const ROOT_TEST_OPTIONS = Object.freeze({ timeout: ROOT_TEST_TIMEOUT_MS });
