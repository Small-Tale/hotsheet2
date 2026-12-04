import { basename } from 'node:path';
import { JobProgress } from './job-progress.mjs';

/** Vitest 4 reporter: complete module snapshots also handle reordered case callbacks. */
export default class JobVitestReporter {
  #progress;

  constructor({ write } = {}) {
    this.#progress = new JobProgress(write);
  }

  onTestRunStart(specifications) {
    for (const spec of specifications) {
      this.#progress.suite(spec.taskId, basename(spec.moduleId), { status: 'pending' });
    }
  }

  onTestModuleCollected(module) {
    this.#snapshot(module);
  }
  onTestModuleStart(module) {
    this.#snapshot(module);
  }
  onTestCaseResult(test) {
    this.#snapshot(test.module);
  }
  onTestModuleEnd(module) {
    this.#snapshot(module, true);
  }

  #snapshot(module, finished = false) {
    const counts = { passed: 0, failed: 0, skipped: 0 };
    let total = 0;
    for (const test of module.children.allTests()) {
      total += 1;
      const state = test.result().state;
      if (Object.hasOwn(counts, state)) counts[state] += 1;
    }
    const complete = counts.passed + counts.failed + counts.skipped === total;
    const status = !finished
      ? 'active'
      : module.state() === 'skipped'
        ? 'skipped'
        : module.state() === 'failed' || !complete
          ? 'failed'
          : 'succeeded';
    this.#progress.suite(module.id, module.relativeModuleId, { ...counts, total, status });
  }
}
