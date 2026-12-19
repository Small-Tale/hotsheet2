import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

import { BYTE_RATE_TEMPLATE, type HostHardwareRow } from '../host-hardware-readings';
import { allowanceProviders, allowanceSummary } from '../provider-allowances';
import { defined } from '../test-defined';
import { hostGaugeDemoReadings, unsupportedMemoryBandwidthDemoReadings } from '../ux-demo/host-gauge-fixtures';
import { edgeAllowances, normalAllowances, sessionAllowances } from '../ux-demo/provider-allowance-fixtures';
import { AiAllowanceSummary } from './ai-allowance-summary';
import { activeNetworkDevices, hostReportFreshness, HostStatsPage, NETWORK_KIND_ICONS } from './host-stats-page';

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
            { label: 'RX', value: '0 MB/s', raw: 0 },
            { label: 'TX', value: '0 MB/s', raw: 0 },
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
    // The host header names the machine; its metadata line says whose it is (HS2-NJE8DW).
    expect(markup).toContain('data-host-header="local"');
    expect(markup).toMatch(/data-host-header="local".*Studio.*This computer · updated just now/s);
    expect(markup).toContain('900 GB free');
    expect(markup).toContain('data-component="progress-bar"');
    expect(markup).toContain('42 ops/s');
    expect(markup).toContain('data-lucide="arrow-down"');
    expect(markup).toContain('data-lucide="arrow-up"');
    expect(markup).toContain('Wi-Fi (en0)');
    // Under the Network heading the box is titled only "I/O", and its totals may wrap (HS2-7NM16H).
    expect(markup).toMatch(/aria-label="Active network interfaces".*?>\s*I\/O\s*</s);
    expect(markup).not.toMatch(/>\s*Network I\/O\s*</);
  });

  it('HS2-V16J2X gives the drive name its own line and puts free space beside the usage bar', () => {
    const markup = String(HostStatsPage({ readings: hostGaugeDemoReadings }));
    const card = markup.slice(markup.indexOf('aria-label="External SSD storage statistics"'));
    const name = card.indexOf('data-storage-name'),
      capacity = card.indexOf('host-stats-page__capacity'),
      bar = card.indexOf('data-component="progress-bar"'),
      free = card.indexOf('900 GB free'),
      readings = card.indexOf('host-stats-page__readings');
    expect(name).toBeGreaterThan(-1);
    // The name line holds only the drive icon and name; free space follows on the bar's line.
    expect(card.slice(name, capacity)).toContain('External SSD');
    expect(card.slice(name, capacity)).not.toContain('free');
    expect(capacity).toBeLessThan(bar);
    expect(bar).toBeLessThan(free);
    expect(free).toBeLessThan(readings);
    // Each ops/s reading sits in its own placement cell so a narrow card can move it under its rate.
    expect(card).toMatch(/host-stats-page__operations">\s*<span class="stable-value"[^>]*>.*?>42 ops\/s</s);
    const unknown = String(
      HostStatsPage({
        readings: {
          ...hostGaugeDemoReadings,
          disks: [{ ...defined(hostGaugeDemoReadings.disks![0]), free_bytes: null }],
        },
      }),
    );
    expect(unknown).toContain('Capacity unavailable');
    expect(unknown).not.toContain('host-stats-page__capacity');
  });

  it('HS2-KJH8H0 reserves a max-value template width for every storage and interface rate column', () => {
    const markup = String(HostStatsPage({ readings: hostGaugeDemoReadings }));
    const card = markup.slice(markup.indexOf('aria-label="External SSD storage statistics"'));
    const readings = card.slice(
      card.indexOf('host-stats-page__readings"'),
      card.indexOf('data-host-hardware="network"'),
    );
    // Read and Write each hold a rate cell and an ops/s cell, each sized from its own template.
    expect(readings.match(/data-stable-template="888\.8 MB\/s"/g)).toHaveLength(2);
    expect(readings.match(/data-stable-template="888\.8 ops\/s"/g)).toHaveLength(2);
    const grid = markup.slice(
      markup.indexOf('host-stats-page__network-grid'),
      markup.indexOf('data-host-hardware="memory"'),
    );
    const interfaces = (grid.match(/data-network-interface=/g) ?? []).length;
    expect(interfaces).toBeGreaterThan(0);
    // Down and Up on every interface row; the header cells stay plain labels.
    expect(grid.match(/data-stable-template="888\.8 MB\/s"/g)).toHaveLength(interfaces * 2);
    expect(grid).toMatch(/data-align="end">\s*Down\s*</);
  });

  it('HS2-KJH8H0 leaves the ops/s cell empty when a storage card has no operation readings', () => {
    const markup = String(
      HostStatsPage({
        readings: {
          ...hostGaugeDemoReadings,
          disks: undefined,
          hardware: [
            {
              kind: 'disk',
              name: 'Disk I/O',
              status: 'ready',
              summary: [{ label: 'Read', value: '3.8 MB/s', raw: 3.8e6 }],
              devices: [],
            },
          ],
        },
      }),
    );
    expect(markup).toContain('data-stable-template="888.8 MB/s"');
    expect(markup).not.toContain('data-stable-template="888.8 ops/s"');
    expect(markup).toMatch(/host-stats-page__operations"><\/span>/);
  });

  it("HS2-NKXKVY separates every interface row's Down and Up values by a column gap", () => {
    const markup = String(HostStatsPage({ readings: hostGaugeDemoReadings }));
    // Stop at the next section: Memory Bandwidth reuses the same MB/s slots (HS2-SR9AM4).
    const start = markup.indexOf('host-stats-page__network-grid'),
      end = markup.indexOf('Memory Bandwidth', start);
    expect(end).toBeGreaterThan(start);
    const grid = markup.slice(start, end);
    // Each row is a name cell then two end-aligned template-width value slots, one per column.
    const slots = grid.match(/class="stable-value" data-align="end" data-stable-template="888\.8 MB\/s"/g) ?? [];
    expect(slots).toHaveLength((grid.match(/data-network-interface=/g) ?? []).length * 2);
    const css = readFileSync(resolve(import.meta.dirname, 'host-stats-page.css'), 'utf8');
    const rule = css.slice(
      css.indexOf('.host-stats-page__network-grid {'),
      css.indexOf('}', css.indexOf('.host-stats-page__network-grid {')),
    );
    expect(rule).toContain('grid-template-columns: minmax(0, 1fr) max-content max-content;');
    expect(rule).toMatch(/column-gap: var\(--kui-space-xs\);/);
  });

  it('HS2-1XG2G9 centers the Network I/O down/up totals on their own line under the title', () => {
    const markup = String(HostStatsPage({ readings: hostGaugeDemoReadings }));
    const card = markup.slice(markup.indexOf('aria-label="Active network interfaces"'));
    const title = card.search(/>\s*I\/O\s*</),
      totals = card.indexOf('data-network-totals'),
      table = card.indexOf('host-stats-page__network-grid');
    expect(title).toBeGreaterThan(-1);
    expect(totals).toBeGreaterThan(title);
    expect(table).toBeGreaterThan(totals);
    const row = card.slice(card.lastIndexOf('<', totals), card.indexOf('>', totals));
    expect(row).toContain('data-h-align="center"');
    expect(card.slice(totals, table)).toContain('data-lucide="arrow-down"');
    expect(card.slice(totals, table)).toContain('0.8 MB/s');
  });

  it('HS2-Y824Y2 holds each Network I/O total at the max-value width, left-aligned beside its arrow', () => {
    const markup = String(HostStatsPage({ readings: hostGaugeDemoReadings }));
    const card = markup.slice(markup.indexOf('aria-label="Active network interfaces"'));
    const totals = card.slice(card.indexOf('data-network-totals'), card.indexOf('host-stats-page__network-grid'));
    // Each arrow is followed by a start-aligned slot sized from the numeric columns' own template.
    for (const arrow of ['arrow-down', 'arrow-up']) {
      const after = totals.slice(totals.indexOf(`data-lucide="${arrow}"`));
      const slot = /class="stable-value" data-align="(\w+)" data-stable-template="([^"]+)"/.exec(after);
      expect(slot?.slice(1)).toEqual(['start', BYTE_RATE_TEMPLATE]);
    }
    expect(totals.match(/class="stable-value"/g)).toHaveLength(2);
  });

  it('HS2-R2DEM4 sets interfaces the network total leaves out apart in a quiet tone with a hover reason', () => {
    const markup = String(HostStatsPage({ readings: hostGaugeDemoReadings }));
    const tag = (name: string) => {
      const at = markup.indexOf(`>${name}<`);
      return markup.slice(markup.lastIndexOf('<', at), at);
    };
    expect(tag('Wi-Fi (en0)')).toContain('data-network-counted="true"');
    expect(tag('Wi-Fi (en0)')).not.toContain('not counted');
    expect(tag('utun1')).toContain('data-network-counted="false"');
    expect(tag('utun1')).toContain('title="utun1: not counted in the total"');
    // The tunnel's name and both of its rates share the quiet tone; the counted row keeps the default.
    expect(tag('utun1')).toContain('data-tone="quiet"');
    expect(tag('0.5 MB/s')).toContain('data-tone="quiet"');
    expect(tag('Wi-Fi (en0)')).not.toContain('data-tone="quiet"');
  });

  it('HS2-R5W6CP leads each interface name with a labeled type icon and keeps the excluded reason spoken', () => {
    const markup = String(HostStatsPage({ readings: hostGaugeDemoReadings }));
    const row = (id: string) => {
      const at = markup.indexOf(`data-network-interface="${id}"`);
      return markup.slice(at, markup.indexOf('</div>', at));
    };
    const wifi = row('network-wifi'),
      vpn = row('network-tunnel');
    expect(wifi).toContain('data-lucide="wifi"');
    expect(wifi).toContain('aria-label="Wi-Fi"');
    expect(wifi.indexOf('data-lucide="wifi"')).toBeLessThan(wifi.indexOf('Wi-Fi (en0)<'));
    expect(vpn).toContain('data-lucide="shield"');
    expect(vpn).toContain('aria-label="VPN, not counted in the total"');
    expect(Object.keys(NETWORK_KIND_ICONS)).toEqual(['ethernet', 'wifi', 'cellular', 'vpn', 'virtual', 'other']);
    const legacy = hostGaugeDemoReadings.hardware!.map((item) =>
      item.kind === 'network'
        ? { ...item, devices: item.devices.map((device) => ({ ...device, kind: undefined })) }
        : item,
    );
    const plain = String(HostStatsPage({ readings: { ...hostGaugeDemoReadings, hardware: legacy } }));
    expect(plain).toContain('Wi-Fi (en0)');
    expect(plain).not.toContain('data-lucide="wifi"');
  });

  it('HS2-Y4ZTZ3 shows the GPU devices card only for two or more GPUs', () => {
    const gpuRow = hostGaugeDemoReadings.hardware!.find((row) => row.kind === 'gpu')!;
    const device = (id: string, percent: number) => ({
      id,
      name: id,
      readings: [{ label: 'Activity', value: `${percent}%`, raw: percent }],
    });
    const render = (devices: HostHardwareRow['devices'], status: HostHardwareRow['status'] = 'ready') =>
      String(
        HostStatsPage({
          readings: {
            ...hostGaugeDemoReadings,
            hardware: hostGaugeDemoReadings.hardware!.map((row) =>
              row.kind === 'gpu'
                ? { ...gpuRow, status, summary: devices.length === 1 ? defined(devices[0]).readings : [], devices }
                : row,
            ),
          },
        }),
      );
    for (const [devices, status] of [
      [[], 'unsupported'],
      [[], 'unavailable'],
      [[device('only', 25)], 'ready'],
    ] as const) {
      const markup = render([...devices], status);
      expect(markup).not.toContain('GPU devices');
      expect(markup).not.toContain('data-host-hardware="gpu"');
    }
    expect(render([device('only', 25)])).toContain('aria-label="GPU: 25%"');
    const two = render([device('first', 25), device('second', 70)]);
    expect(two).toContain('GPU devices');
    expect(two).toContain('>first<');
    expect(two).toContain('>second<');
  });

  it('keeps individual measurements with no GPU host total (HS2-GJZWAB)', () => {
    const hardware: HostHardwareRow[] = [
      { kind: 'disk', name: 'Disk I/O', status: 'unavailable', summary: [], devices: [] },
      { kind: 'network', name: 'Network I/O', status: 'unsupported', summary: [], devices: [] },
      {
        kind: 'gpu',
        name: 'GPU',
        status: 'ready',
        summary: [],
        devices: [
          { id: 'zero', name: 'GPU 1', readings: [{ label: 'Activity', value: '0%', raw: 0 }] },
          { id: 'busy', name: 'GPU 2', readings: [{ label: 'Activity', value: '64%', raw: 64 }] },
        ],
      },
    ];
    const markup = String(HostStatsPage({ readings: { ...hostGaugeDemoReadings, hardware } }));
    expect(markup).toContain('GPU: Unavailable');
    // HS2-5KN88Q: each device keeps its own dial; the card no longer says "No host total".
    expect(markup).not.toContain('No host total');
    expect(markup).toContain('aria-label="GPU 1: 0%"');
    expect(markup).toContain('>0%<');
    expect(markup).toContain('aria-label="GPU 2: 64%"');
    expect(markup).toContain('>64%<');
    expect(markup).toContain('data-gpu-vram="false"');
    // A failed reader still says so under the title.
    const failed = hardware.map((row) => (row.kind === 'gpu' ? { ...row, status: 'unavailable' as const } : row));
    expect(String(HostStatsPage({ readings: { ...hostGaugeDemoReadings, hardware: failed } }))).toContain(
      '>Unavailable<',
    );
    expect(markup).toContain('900 GB free');
    expect(markup).toContain('Storage activity: Unavailable');
    expect(markup).toContain('>Unsupported<');
    expect(markup).not.toContain('No active interfaces');
  });

  it('reports warming hardware without hiding available capacity (HS2-GJZWAB)', () => {
    const hardware = hostGaugeDemoReadings.hardware?.map((row): HostHardwareRow => ({
      ...row,
      status: 'warming_up',
      summary: [],
      devices: [],
    }));
    const markup = String(HostStatsPage({ readings: { ...hostGaugeDemoReadings, hardware } }));
    expect(markup).toContain('Storage activity: Warming up');
    expect(markup).toContain('900 GB free');
    expect(markup).not.toContain('No active interfaces');
  });
});

describe('Memory Bandwidth on Host Stats (HS2-Z6M1W2)', () => {
  const section = (markup: string) => markup.match(/<[^>]*data-host-hardware="memory".*$/s)?.[0] ?? '';

  it('comes after Network with the scope, the measured total and the read/write split', () => {
    const markup = String(HostStatsPage({ readings: hostGaugeDemoReadings }));
    expect(markup.indexOf('Network</')).toBeLessThan(markup.indexOf('Memory Bandwidth</'));
    const memory = section(markup);
    expect(memory).toContain('data-reading-status="ready"');
    expect(memory).toContain('All memory controllers');
    expect(memory).toContain('data-lucide="memory-stick"');
    expect(memory).toMatch(/>Total<.*?>15\.5 GB\/s<.*?>Read<.*?>12\.4 GB\/s<.*?>Write<.*?>3\.1 GB\/s</s);
  });

  it('says Unsupported instead of a zero, and older servers show no section', () => {
    const memory = section(String(HostStatsPage({ readings: unsupportedMemoryBandwidthDemoReadings })));
    expect(memory).toContain('data-reading-status="unsupported"');
    expect(memory).toContain('>Unsupported<');
    expect(memory).not.toMatch(/MB\/s|GB\/s/);
    const older = hostGaugeDemoReadings.hardware?.filter((row) => row.kind !== 'memory');
    expect(String(HostStatsPage({ readings: { ...hostGaugeDemoReadings, hardware: older } }))).not.toContain(
      'Memory Bandwidth',
    );
  });
});

describe('HostStatsPage host header (HS2-NJE8DW)', () => {
  it('names a remote host and shows its callouts above Resources', () => {
    const markup = String(
      HostStatsPage({
        readings: { ...hostGaugeDemoReadings, hostName: 'Build host' },
        hostIsRemote: true,
        callouts: [
          { signal: 'power', level: 'warning', text: 'On battery · 49%' },
          { signal: 'disk', level: 'critical', text: 'Disk almost full' },
        ],
      }),
    );
    const header = markup.indexOf('data-host-header="remote"'),
      resources = markup.indexOf('Resources');
    expect(header).toBeGreaterThan(-1);
    expect(markup.slice(header, resources)).toContain('Build host');
    expect(markup.slice(header, resources)).toContain('Remote server · updated just now');
    const battery = markup.indexOf('data-host-callout="power"'),
      disk = markup.indexOf('data-host-callout="disk"');
    expect(battery).toBeGreaterThan(header);
    expect(battery).toBeLessThan(resources);
    expect(disk).toBeGreaterThan(battery);
    expect(disk).toBeLessThan(resources);
  });

  it('shows no callout list when nothing is past a threshold', () => {
    const markup = String(HostStatsPage({ readings: hostGaugeDemoReadings }));
    expect(markup).not.toContain('data-host-callouts');
    expect(markup).toContain('This computer · updated just now');
  });

  it('HS2-34KY0D states the selected host report freshness instead of always claiming it is current', () => {
    expect(hostReportFreshness(undefined)).toBe('no report yet');
    expect(hostReportFreshness({ ageMs: 59_999, current: true })).toBe('updated just now');
    expect(hostReportFreshness({ current: true })).toBe('updated just now');
    expect(hostReportFreshness({ ageMs: 3 * 60_000, current: true })).toBe('updated 3m ago');
    expect(hostReportFreshness({ ageMs: 5_000, current: false })).toBe('not updating · last report <1m ago');
    expect(hostReportFreshness({ ageMs: 90 * 60_000, current: false })).toBe('not updating · last report 1h 30m ago');
    expect(hostReportFreshness({ current: false })).toBe('not updating');
    const stale = String(
      HostStatsPage({ readings: { ...hostGaugeDemoReadings, report: { ageMs: 12 * 60_000, current: false } } }),
    );
    expect(stale).toContain('This computer · not updating · last report 12m ago');
    expect(stale).not.toContain('updated just now');
    const none = String(HostStatsPage({ readings: { ...hostGaugeDemoReadings, report: undefined } }));
    expect(none).toContain('This computer · no report yet');
  });
});

describe('AI allowances on Host Stats (HS2-DWH09K)', () => {
  const now = new Date(2026, 11, 8, 12).getTime();
  it('adds the section after Resources only when allowances are given', () => {
    const without = String(HostStatsPage({ readings: hostGaugeDemoReadings }));
    expect(without).not.toContain('data-host-allowances');
    const markup = String(
      HostStatsPage({
        readings: hostGaugeDemoReadings,
        allowances: { providers: allowanceProviders(normalAllowances(now), now, 'en-US') },
      }),
    );
    expect(markup).toContain('AI Allowances');
    expect(markup.indexOf('AI Allowances')).toBeGreaterThan(markup.indexOf('Resources'));
    expect(markup.indexOf('AI Allowances')).toBeLessThan(markup.indexOf('Storage'));
  });

  it('shows each window as a labelled bar and each percentless reading as a quiet value', () => {
    const markup = String(AiAllowanceSummary({ providers: allowanceProviders(normalAllowances(now), now, 'en-US') }));
    expect(markup).toContain('data-ai-allowance-summary=""');
    expect(markup).toContain('5h · resets 2:00\u00a0PM');
    expect(markup).toContain('Weekly · limit until Thu');
    expect(markup).toContain('62% left');
    expect(markup).toContain('data-allowance-window="codex/secondary"');
    expect(markup).toContain('aria-label="Antigravity: 3785 credits"');
    const edge = String(AiAllowanceSummary({ providers: allowanceProviders(edgeAllowances(now), now, 'en-US') }));
    expect(edge).toContain('Claude Code · personal');
    expect(edge).toContain('data-allowance-stale="true"');
    expect(edge).toContain('aria-label="Codex: Unavailable"');
    expect(edge).toContain('aria-label="Gemini CLI: Not reported"');
    // HS2-BQCQ7V: Antigravity's unnamed window reads as its reset, not the server's `reported` key.
    expect(edge).toContain('data-allowance-window="antigravity/reported"');
    expect(edge).toContain('Resets Dec 16');
    expect(edge).not.toMatch(/>reported|reported ·/u);
  });

  it('shows each window as its bar, a fixed-width percent, and a name and reset row (HS2-Q41CVA)', () => {
    const markup = String(AiAllowanceSummary({ providers: allowanceProviders(normalAllowances(now), now, 'en-US') }));
    // The bar is named by window and reset and draws no label row of its own; the percent sits beside it.
    expect(markup).toContain('aria-label="Weekly · limit until Thu"');
    expect(markup.match(/data-stable-template="100% left"/gu)).toHaveLength(5);
    expect(markup.match(/data-allowance-name=""/gu)).toHaveLength(5);
    expect(markup).toContain('Limit until Thu');
    const edge = String(AiAllowanceSummary({ providers: allowanceProviders(edgeAllowances(now), now, 'en-US') }));
    // An unnamed window shows only its reset.
    expect(edge.match(/data-allowance-name=""/gu)).toHaveLength(2);
    expect(edge.match(/data-allowance-when=""/gu)).toHaveLength(3);
  });

  it('shows the newest Claude Code session windows as their own card, and "Not reported" before one (HS2-6Q98HJ)', () => {
    const markup = String(AiAllowanceSummary(allowanceSummary(sessionAllowances(now), now, 'en-US')));
    expect(markup).toContain('aria-label="Claude Code · latest session"');
    expect(markup).toContain('data-allowance-window="claude_code/five_hour"');
    expect(markup).toContain('aria-label="5h · resets 2:00 PM"');
    expect(markup).toContain('data-allowance-window="claude_code/seven_day"');
    expect(markup).not.toContain('data-allowance-unsupported');
    const none = String(AiAllowanceSummary(allowanceSummary(sessionAllowances(now, false), now, 'en-US')));
    expect(none).toContain('aria-label="Claude Code · latest session: Not reported"');
    expect(none).not.toContain('claude_code/');
    expect(none).not.toMatch(/[^0-9]0% left/u);
  });

  it('frames each provider account as its own named card, with no shared frame (HS2-SV0JQ9)', () => {
    const markup = String(AiAllowanceSummary(allowanceSummary(edgeAllowances(now), now, 'en-US')));
    const cards = [...markup.matchAll(/<[^>]*data-allowance-provider="[^"]*"[^>]*>/gu)].map(([tag]) => tag);
    expect(cards).toHaveLength(5);
    for (const tag of cards) expect(tag).toMatch(/role="region"/u);
    expect(cards.map((tag) => /aria-label="([^"]*)"/u.exec(tag)?.[1])).toEqual([
      'Claude Code · work',
      'Claude Code · personal',
      'Codex',
      'Gemini CLI',
      'Antigravity',
    ]);
    // The summary root is a plain list, not a region or frame around the cards.
    const root = /<[^>]*data-ai-allowance-summary=""[^>]*>/u.exec(markup)![0];
    expect(root).not.toMatch(/role="region"|aria-label=/u);
    // The footer follows the last card, outside it.
    expect(markup.indexOf('data-allowance-unsupported')).toBeGreaterThan(markup.lastIndexOf('Resets Dec 16'));
  });

  it('lists unsupported providers in one footer after the rows, not a row each (HS2-1QZ8BK)', () => {
    const edge = String(AiAllowanceSummary(allowanceSummary(edgeAllowances(now), now, 'en-US')));
    expect(edge).toContain('data-allowance-unsupported=""');
    expect(edge).toContain('Not supported: Claude Code and Opencode');
    expect(edge).not.toContain('aria-label="Opencode: Not supported"');
    expect(edge).not.toContain('data-allowance-provider="[&quot;opencode&quot;');
    expect(edge.indexOf('Not supported:')).toBeGreaterThan(edge.indexOf('Gemini CLI'));
    // No unsupported providers, no footer.
    const plain = String(AiAllowanceSummary({ providers: allowanceProviders(edgeAllowances(now), now, 'en-US') }));
    expect(plain).not.toContain('data-allowance-unsupported');
    expect(String(AiAllowanceSummary({ providers: [], unsupported: [] }))).toContain('No AI allowance readings');
    // Every account unsupported: the frame shows only the footer, not "no readings".
    const only = String(AiAllowanceSummary({ providers: [], unsupported: ['Claude Code', 'Opencode', 'Grok'] }));
    expect(only).toContain('Not supported: Claude Code, Opencode, and Grok');
    expect(only).not.toContain('No AI allowance readings');
  });

  it('says when there is nothing to show yet, none, or the read failed', () => {
    expect(String(AiAllowanceSummary({}))).toContain('Reading AI allowances');
    expect(String(AiAllowanceSummary({ providers: [] }))).toContain('No AI allowance readings');
    expect(String(AiAllowanceSummary({ error: 'offline' }))).toContain('AI allowances unavailable');
  });
});
