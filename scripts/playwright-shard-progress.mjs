import { appendFileSync, mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { isAbsolute, join, relative, sep } from 'node:path';

const localProgressDirectory = (env) => (env.CI ? undefined : env.HOTSHEET_PLAYWRIGHT_PROGRESS_DIR);

export function withLocalPlaywrightProgress(reporters, env) {
  return localProgressDirectory(env) ? `${reporters},../../scripts/playwright-shard-progress.mjs` : reporters;
}

function firstFailureLocation(root, errors) {
  for (const { location } of errors ?? []) {
    if (!location || typeof location.file !== 'string' || !isAbsolute(location.file)) continue;
    if (!Number.isSafeInteger(location.line) || location.line <= 0) continue;
    const file = relative(root, location.file);
    if (!file || file === '..' || file.startsWith(`..${sep}`) || isAbsolute(file)) continue;
    return { file: file.split(sep).join('/'), line: location.line };
  }
}

/** Record the attempts that reached the runner even if it never finalizes its blob (HS2-BQ86NN). */
export default class ShardProgressReporter {
  #file;
  #directory;
  #root;

  constructor({ outputFile, outputDirectory } = {}) {
    this.#file = outputFile ?? process.env.HOTSHEET_PLAYWRIGHT_PROGRESS_FILE;
    this.#directory = outputDirectory ?? (outputFile ? undefined : localProgressDirectory(process.env));
    if (!this.#directory && !this.#file)
      throw new Error('HOTSHEET_PLAYWRIGHT_PROGRESS_FILE is required for shard progress');
  }

  printsToStdio() {
    return false;
  }

  onBegin(config, suite) {
    this.#root = config.rootDir;
    if (this.#directory) {
      mkdirSync(this.#directory, { recursive: true, mode: 0o700 });
      const run = mkdtempSync(join(this.#directory, 'playwright-'));
      this.#file = join(run, 'progress.jsonl');
    }
    writeFileSync(this.#file, `${JSON.stringify({ event: 'run-start', selected: suite.allTests().length })}\n`, {
      mode: 0o600,
    });
  }

  onTestBegin(test, result) {
    this.#attempt('attempt-start', test, result);
  }

  onTestEnd(test, result) {
    const failed = result.status === 'failed' || result.status === 'timedOut';
    this.#attempt('attempt-end', test, result, {
      durationMs: result.duration,
      status: result.status,
      failureLocation: failed ? firstFailureLocation(this.#root, result.errors) : undefined,
    });
  }

  onEnd(result) {
    this.#write({ event: 'run-end', durationMs: result.duration, status: result.status });
  }

  #attempt(event, test, result, outcome = {}) {
    this.#write({
      event,
      id: test.id,
      file: relative(this.#root, test.location.file).split(sep).join('/'),
      line: test.location.line,
      retry: result.retry,
      worker: result.workerIndex,
      startedAt: result.startTime.toISOString(),
      ...outcome,
    });
  }

  #write(record) {
    appendFileSync(this.#file, `${JSON.stringify(record)}\n`);
  }
}
