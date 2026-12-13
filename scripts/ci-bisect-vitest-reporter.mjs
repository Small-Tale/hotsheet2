// HS2-9PHHHS: Vitest's JSON reporter omits the number of attempts per case.
import { writeFileSync } from 'node:fs';

export function bisectVitestReport(modules, errors, reason) {
  const cases = [];
  for (const module of modules) {
    for (const test of module.children.allTests()) {
      const names = [test.name];
      for (let parent = test.parent; parent.type === 'suite'; parent = parent.parent) names.unshift(parent.name);
      const diagnostic = test.diagnostic();
      const state = test.result().state;
      let outcome = 'unknown';
      if (state === 'skipped') outcome = 'skip';
      else if (diagnostic?.retryCount === 0 && diagnostic?.repeatCount === 0) {
        if (state === 'passed') outcome = 'pass';
        else if (state === 'failed') outcome = 'fail';
      }
      cases.push({ name: names.join(' '), file: module.moduleId, outcome });
    }
  }
  return { cases, complete: reason !== 'interrupted' && errors.length === 0 };
}

export default class BisectVitestReporter {
  onTestRunEnd(modules, errors, reason) {
    writeFileSync(
      process.env.HOTSHEET_BISECT_VITEST_REPORT,
      JSON.stringify(bisectVitestReport(modules, errors, reason)),
    );
  }
}
