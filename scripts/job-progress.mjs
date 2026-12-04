// HS2-YD292M: bounded snapshots, never diagnostics or per-test subprocesses.
import { createHash } from 'node:crypto';
import { writeSync } from 'node:fs';

export const progressId = (value) => `suite-${createHash('sha256').update(value).digest('hex')}`;

export class JobProgress {
  #sequence = new Map();
  #write;

  constructor(write = (line) => writeSync(process.stdout.fd, line)) {
    this.#write = write;
  }

  suite(
    identity,
    label,
    { status = 'active', total = null, passed = 0, failed = 0, skipped = 0, eta_ms, unit = 'tests' } = {},
  ) {
    const id = progressId(identity);
    if (!this.#sequence.has(id) && this.#sequence.size >= 512) return;
    if (![passed, failed, skipped].every((count) => Number.isSafeInteger(count) && count >= 0)) return;
    const done = passed + failed + skipped;
    if (done > 1_000_000 || (total !== null && (!Number.isSafeInteger(total) || total < done || total > 1_000_000)))
      return;
    const seq = (this.#sequence.get(id) ?? 0) + 1;
    this.#sequence.set(id, seq);
    let boundedLabel = '';
    for (const character of Array.from(label).slice(0, 160)) {
      if (Buffer.byteLength(boundedLabel + character) > 160) break;
      boundedLabel += character;
    }
    const record = {
      id,
      label: boundedLabel,
      seq,
      status,
      total,
      passed,
      failed,
      skipped,
      unit,
      ...(Number.isSafeInteger(eta_ms) && eta_ms >= 0 ? { eta_ms } : {}),
    };
    this.#write(`HOTSHEET_JOB_V1 ${JSON.stringify(record)}\n`);
  }
}
