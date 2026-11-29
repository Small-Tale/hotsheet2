import { appendFileSync, writeFileSync } from 'node:fs';
import { relative, sep } from 'node:path';

/** Record the attempts that reached the runner even if it never finalizes its blob (HS2-BQ86NN). */
export default class ShardProgressReporter {
  #file;
  #root;

  constructor({ outputFile = process.env.HOTSHEET_PLAYWRIGHT_PROGRESS_FILE } = {}) {
    if (!outputFile) throw new Error('HOTSHEET_PLAYWRIGHT_PROGRESS_FILE is required for shard progress');
    this.#file = outputFile;
  }

  printsToStdio() {
    return false;
  }

  onBegin(config, suite) {
    this.#root = config.rootDir;
    writeFileSync(this.#file, `${JSON.stringify({ event: 'run-start', selected: suite.allTests().length })}\n`);
  }

  onTestBegin(test, result) {
    this.#attempt('attempt-start', test, result);
  }

  onTestEnd(test, result) {
    this.#attempt('attempt-end', test, result, { durationMs: result.duration, status: result.status });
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
