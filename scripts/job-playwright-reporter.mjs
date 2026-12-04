import { basename } from 'node:path';
import { JobProgress } from './job-progress.mjs';

/** Playwright reporter: retries replace a case result instead of inflating its count. */
export default class JobPlaywrightReporter {
  #progress;
  #suites = new Map();
  #cases = new Map();

  constructor({ write } = {}) {
    this.#progress = new JobProgress(write);
  }

  printsToStdio() {
    return true;
  }

  onBegin(_config, suite) {
    for (const test of suite.allTests()) {
      if (this.#cases.size >= 65_536) break;
      const project = test.parent.project()?.name ?? '';
      const identity = `${project}:${test.location.file}`;
      if (!this.#suites.has(identity)) {
        if (this.#suites.size >= 512) continue;
        this.#suites.set(identity, {
          label: `${project ? `${project}: ` : ''}${basename(test.location.file)}`,
          total: 0,
          passed: 0,
          failed: 0,
          skipped: 0,
        });
      }
      this.#suites.get(identity).total += 1;
      this.#cases.set(test.id, { identity, state: null, retry: -1 });
    }
    for (const [identity, value] of this.#suites)
      this.#progress.suite(identity, value.label, { ...value, status: 'pending' });
  }

  onTestEnd(test, result) {
    const entry = this.#cases.get(test.id);
    if (!entry || result.retry < entry.retry) return;
    const suite = this.#suites.get(entry.identity);
    const state = result.status === 'skipped' ? 'skipped' : result.status === test.expectedStatus ? 'passed' : 'failed';
    if (entry.state) suite[entry.state] -= 1;
    suite[state] += 1;
    entry.state = state;
    entry.retry = result.retry;
    this.#progress.suite(entry.identity, suite.label, suite);
  }

  onEnd(result) {
    for (const [identity, suite] of this.#suites) {
      const complete = suite.passed + suite.failed + suite.skipped === suite.total;
      const status = result.status === 'interrupted' ? 'cancelled' : suite.failed || !complete ? 'failed' : 'succeeded';
      this.#progress.suite(identity, suite.label, { ...suite, status });
    }
  }
}
