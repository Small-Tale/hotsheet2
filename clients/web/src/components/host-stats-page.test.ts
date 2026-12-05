import { describe, expect, it } from 'vitest';

import type { HostHardwareRow } from '../host-hardware-readings';
import { hostGaugeDemoReadings } from '../ux-demo/host-gauge-fixtures';
import { activeNetworkDevices, HostStatsPage } from './host-stats-page';

describe('HostStatsPage (HS2-36NG1C, HS2-CS9NXD, HS2-TB428B)', () => {
  it('hides only interfaces whose receive and transmit rates are both zero', () => {
    const network = hostGaugeDemoReadings.hardware?.find((row) => row.kind === 'network');
    if (!network) throw new Error('expected a network row');
    const row: HostHardwareRow = {
      ...network,
      devices: [
        ...network.devices,
        {
          id: 'idle',
          name: 'Idle adapter',
          readings: [
            { label: 'RX', value: '0 B/s', raw: 0 },
            { label: 'TX', value: '0 B/s', raw: 0 },
          ],
        },
      ],
    };
    expect(activeNetworkDevices(row).map((device) => device.name)).toEqual(['Wi-Fi (en0)', 'utun1']);
  });

  it('renders aligned metadata, disk capacity, fixed I/O columns, and directional network rates', () => {
    const markup = String(
      HostStatsPage({
        readings: {
          ...hostGaugeDemoReadings,
          disks: [
            {
              id: 'disk-external',
              label: 'External SSD',
              mount: '/synthetic/volumes/external-ssd',
              store: false,
              manual: false,
              decision: 'included',
              present: true,
              status: 'normal',
              reason: null,
              free_bytes: 900 * 1024 ** 3,
              total_bytes: 1863 * 1024 ** 3,
              consumption_bytes_per_hour: 0,
              hours_to_full: null,
            },
          ],
        },
      }),
    );
    expect(markup).toContain('data-component="list-inset-text"');
    expect(markup).toContain('Studio · updated just now');
    expect(markup).toContain('900 GB free');
    expect(markup).toContain('data-component="progress-bar"');
    expect(markup).toContain('42 ops/s');
    expect(markup).toContain('data-lucide="arrow-down"');
    expect(markup).toContain('data-lucide="arrow-up"');
    expect(markup).toContain('Wi-Fi (en0)');
  });
});
