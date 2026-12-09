import { describe, expect, it } from 'vitest';

import { hostGaugeDemoReadings, remoteHostGaugeDemoReadings } from '../ux-demo/host-gauge-fixtures';
import { HostGauges } from './host-gauges';

describe('HostGauges stable numeric widths (HS2-JEFJAC)', () => {
  it('gives each rate its own label and a start-aligned value slot as wide as its max-value template', () => {
    for (const compact of [false, true]) {
      const markup = String(HostGauges({ readings: hostGaugeDemoReadings, compact }));
      // Disk Read/Write and network RX/TX summaries: label first, then the value slot beside it.
      for (const label of ['Read', 'Write', 'RX', 'TX'])
        expect(markup, `${label} compact=${compact}`).toMatch(
          new RegExp(
            `data-host-rate="${label}"[^>]*>\\s*<span class="kui-text"[^>]*>${label}</span>\\s*<span class="stable-value" data-align="start" data-stable-template="888\\.8 MB/s">`,
          ),
        );
      // The old run-together "Read 2 MB/s" text is gone.
      expect(markup).not.toMatch(/>Read 2 MB\/s</);
    }
    const expanded = String(HostGauges({ readings: hostGaugeDemoReadings }));
    // Each device's operations row sizes from the ops/s template.
    expect(expanded).toContain('data-stable-template="888.8 ops/s"');
    expect(expanded).toMatch(/data-stable-template="888\.8 ops\/s">.*?>42 ops\/s</s);
  });

  it('holds a live CPU and Memory percent at a two-digit 88% width and leaves stale or missing words plain', () => {
    const live = String(HostGauges({ readings: hostGaugeDemoReadings, compact: true }));
    expect(live).toMatch(/data-host-reading="CPU".*?data-stable-template="88%"/s);
    expect(live).toMatch(/data-host-reading="Memory".*?data-stable-template="88% used"/s);
    const missing = String(HostGauges({ readings: remoteHostGaugeDemoReadings }));
    expect(missing).not.toContain('data-stable-template="88%');
    expect(missing).toMatch(/>(Stale|Unavailable)</);
  });
});
