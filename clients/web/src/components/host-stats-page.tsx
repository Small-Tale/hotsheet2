import './host-stats-page.css';

import { ContentItem } from '@kerfjs/ui/content-item';
import { uiColor } from '@kerfjs/ui/css-values';
import { Grid } from '@kerfjs/ui/grid';
import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';
import { ListInsetText } from '@kerfjs/ui/list-inset-text';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { ProgressBar } from '@kerfjs/ui/progress-bar';
import { Row } from '@kerfjs/ui/row';
import { Text } from '@kerfjs/ui/text';
import {
  ArrowDown,
  ArrowUp,
  Box,
  EthernetPort,
  HardDrive,
  type IconNode,
  MemoryStick,
  Network,
  Shield,
  Signal,
  Wifi,
} from 'lucide';

import { gpuDeviceGrid } from '../gpu-device-cells';
import type { HostGaugeReadings } from '../host-gauges';
import type { HostNetworkKind } from '../host-hardware-feed';
import {
  BYTE_RATE_TEMPLATE,
  HOST_HARDWARE_STATUS_LABELS,
  type HostHardwareReading,
  type HostHardwareRow,
  OPERATION_RATE_TEMPLATE,
} from '../host-hardware-readings';
import { formatGlanceDuration, type HostCallout, type ProjectLiveSummary } from '../project-live-summary';
import { formatBytes } from '../stats-this-mac';
import { AiAllowanceSummary, type AiAllowanceSummaryProps } from './ai-allowance-summary';
import { HostCallouts } from './host-callouts';
import { HostResourceDial } from './host-resource-dial';
import { HostResourceSummary } from './host-resource-summary';
import { StableValue } from './stable-value';

function paired(readings: readonly HostHardwareReading[] | undefined, label: string): HostHardwareReading | undefined {
  return readings?.find((reading) => reading.label === label);
}

/**
 * HS2-V16J2X: the Read and Write rows own their columns, independent of the drive name above. While
 * the card is wide enough each row reads label, rate, ops/s; a narrow card moves ops/s under its rate.
 * HS2-KJH8H0: each rate and ops/s value is at least as wide as its max-value template, so the columns hold still.
 */
function readingGrid(rates: readonly HostHardwareReading[] = [], operations: readonly HostHardwareReading[] = []) {
  const labels = [...new Set([...rates, ...operations].map((reading) => reading.label))];
  return (
    <div class="host-stats-page__readings-frame">
      <div class="host-stats-page__readings">
        {labels.flatMap((label) => [
          <Text variant="span" size="compact" tone="quiet">
            {label}
          </Text>,
          <StableValue value={paired(rates, label)?.value ?? '—'} template={BYTE_RATE_TEMPLATE} />,
          <span class="host-stats-page__operations">
            {paired(operations, label) && (
              <StableValue
                value={paired(operations, label)?.value ?? ''}
                template={OPERATION_RATE_TEMPLATE}
                tone="quiet"
              />
            )}
          </span>,
        ])}
      </div>
    </div>
  );
}

/**
 * HS2-5KN88Q: two or more GPUs as a two-column grid of cells, the maintainer's choice "Cells: dial over a
 * horizontal VRAM bar, two per row". Each cell is the Resources usage dial, with a compact VRAM bar and
 * `used / total` under it when some device has dedicated VRAM. Identical models are named once under the title.
 */
function GpuDevices({ row }: { row: HostHardwareRow }) {
  const grid = gpuDeviceGrid(row);
  const withVram = grid.cells.some((cell) => cell.vram);
  return (
    <ContentItem
      frame="framed"
      ariaLabel="GPU device activity"
      rootAttributes={{
        'data-host-hardware': 'gpu',
        'data-reading-status': row.status,
        'data-gpu-vram': String(withVram),
      }}
    >
      <List gap="m">
        <List gap="2xs">
          <Text variant="span" weight="strong">
            GPU devices
          </Text>
          {grid.caption !== undefined && (
            <Text variant="span" size="compact" tone="quiet" wrap="truncate" title={grid.caption}>
              {grid.caption}
            </Text>
          )}
          {/* Each device's own dial carries its reading; only a failed reader needs a word here (HS2-GJZWAB). */}
          {row.status !== 'ready' && (
            <Text variant="span" size="compact" tone="quiet">
              {HOST_HARDWARE_STATUS_LABELS[row.status]}
            </Text>
          )}
        </List>
        <Grid columns={2} gap="m">
          {grid.cells.map((cell) => (
            <List gap="2xs" rootAttributes={{ 'data-key': cell.id }}>
              <HostResourceDial
                label={cell.label}
                percent={cell.percent}
                {...(cell.label === cell.name ? { title: cell.name } : { device: cell.name })}
                wrap="truncate"
                scale="page"
              />
              {cell.vram?.kind === 'dedicated' ? (
                <>
                  <ProgressBar
                    ariaLabel={`${cell.label} VRAM used`}
                    value={cell.vram.used}
                    max={cell.vram.total}
                    valueText={cell.vram.valueText}
                    size="compact"
                  />
                  <Text variant="span" size="compact" tone="quiet" align="center" wrap="nowrap">
                    {cell.vram.text}
                  </Text>
                </>
              ) : (
                cell.vram && (
                  <Text variant="span" size="compact" tone="quiet" align="center" wrap="nowrap" title={cell.vram.title}>
                    {cell.vram.text}
                  </Text>
                )
              )}
            </List>
          ))}
        </Grid>
      </List>
    </ContentItem>
  );
}

function StorageCard({
  name,
  free,
  total,
  rates,
  operations,
}: {
  name: string;
  free?: number | null;
  total?: number | null;
  rates?: readonly HostHardwareReading[];
  operations?: readonly HostHardwareReading[];
}) {
  const usable = free != null && total != null && total > 0 && free >= 0 && free <= total;
  const capacityTotal = usable ? total : undefined;
  const capacityFree = usable ? free : undefined;
  const used = capacityTotal !== undefined && capacityFree !== undefined ? capacityTotal - capacityFree : undefined;
  return (
    <ContentItem frame="framed" ariaLabel={`${name} storage statistics`}>
      <List gap="xs">
        {/* HS2-V16J2X: the drive name has its own line; free space sits beside the usage bar. */}
        <Row gap="xs" vAlign="middle" rootAttributes={{ 'data-storage-name': '' }}>
          <LucideIcon icon={HardDrive} name="hard-drive" size="s" />
          <Text variant="span" weight="strong" wrap="truncate" title={name}>
            {name}
          </Text>
        </Row>
        {used !== undefined && capacityTotal !== undefined && capacityFree !== undefined ? (
          <div class="host-stats-page__capacity">
            <ProgressBar
              ariaLabel={`${name} storage used`}
              value={used}
              max={capacityTotal}
              valueText={`${formatBytes(used)} of ${formatBytes(capacityTotal)} used`}
              size="compact"
            />
            <Text variant="span" size="compact" tone="quiet" wrap="nowrap">
              {`${formatBytes(capacityFree)} free`}
            </Text>
          </div>
        ) : (
          <Text variant="span" size="compact" tone="quiet">
            Capacity unavailable
          </Text>
        )}
        {readingGrid(rates, operations)}
      </List>
    </ContentItem>
  );
}

function storageCards(disks: HostGaugeReadings['disks'], row: HostHardwareRow | undefined) {
  const devices = row?.devices ?? [];
  if (disks?.length)
    return disks.map((disk, index) => {
      const device = devices.find((item) => item.id === disk.id || item.name === disk.label) ?? devices.at(index);
      return (
        <StorageCard
          name={disk.label || device?.name || 'Disk'}
          free={disk.free_bytes}
          total={disk.total_bytes}
          rates={device?.readings ?? (index === 0 ? row?.summary : undefined)}
          operations={device?.operations}
        />
      );
    });
  if (devices.length)
    return devices.map((device) => (
      <StorageCard name={device.name} rates={device.readings} operations={device.operations} />
    ));
  return row?.summary.length ? [<StorageCard name="Storage" rates={row.summary} />] : [];
}

/** HS2-R5W6CP: the official Lucide glyph and spoken type for each best-guess interface type. */
export const NETWORK_KIND_ICONS: Record<HostNetworkKind, { icon: IconNode; name: string; label: string }> = {
  ethernet: { icon: EthernetPort, name: 'ethernet-port', label: 'Ethernet' },
  wifi: { icon: Wifi, name: 'wifi', label: 'Wi-Fi' },
  cellular: { icon: Signal, name: 'signal', label: 'Cellular' },
  vpn: { icon: Shield, name: 'shield', label: 'VPN' },
  virtual: { icon: Box, name: 'box', label: 'Virtual' },
  other: { icon: Network, name: 'network', label: 'Other network' },
};

/** HS2-R2DEM4: what an interface row the network total leaves out says on hover. */
export const NOT_COUNTED = 'not counted in the total';

export function activeNetworkDevices(row: HostHardwareRow | undefined): HostHardwareRow['devices'] {
  if (!row) return [];
  return row.devices.filter((device) => {
    const receive = paired(device.readings, 'RX')?.raw;
    const transmit = paired(device.readings, 'TX')?.raw;
    return receive === undefined || transmit === undefined || receive > 0 || transmit > 0;
  });
}

function NetworkCard({ row }: { row: HostHardwareRow }) {
  const devices = activeNetworkDevices(row);
  return (
    <ContentItem frame="framed" ariaLabel="Active network interfaces">
      <List gap="xs">
        <Row gap="xs" vAlign="middle">
          <LucideIcon icon={EthernetPort} name="ethernet-port" size="s" />
          {/* Under the Network heading, the box names only what it measures (HS2-7NM16H). */}
          <Text variant="span" weight="strong">
            I/O
          </Text>
        </Row>
        {/* HS2-1XG2G9: the down/up totals are centered on their own line under the title. HS2-Y824Y2: each
            total holds the numeric columns' max-value width, its text left-aligned beside its arrow, so
            neither the arrows nor the centered line move as the values change. */}
        <Row gap="m" hAlign="center" vAlign="middle" wrap rootAttributes={{ 'data-network-totals': '' }}>
          <Row gap="2xs" vAlign="middle">
            <LucideIcon icon={ArrowDown} name="arrow-down" size="s" />
            <StableValue value={paired(row.summary, 'RX')?.value ?? '—'} template={BYTE_RATE_TEMPLATE} align="start" />
          </Row>
          <Row gap="2xs" vAlign="middle">
            <LucideIcon icon={ArrowUp} name="arrow-up" size="s" />
            <StableValue value={paired(row.summary, 'TX')?.value ?? '—'} template={BYTE_RATE_TEMPLATE} align="start" />
          </Row>
        </Row>
        {devices.length > 0 ? (
          <div class="host-stats-page__network-grid">
            <Text variant="span" size="compact" tone="quiet">
              Interface
            </Text>
            <Text variant="span" size="compact" tone="quiet" align="end">
              Down
            </Text>
            <Text variant="span" size="compact" tone="quiet" align="end">
              Up
            </Text>
            {devices.flatMap((device) => {
              // HS2-R2DEM4: a row the total leaves out (a tunnel or virtual link whose traffic a physical
              // interface already carries) reads quieter and says so on hover.
              const excluded = device.counted === false;
              const tone = excluded ? 'quiet' : 'default';
              return [
                <Row gap="2xs" vAlign="middle" rootAttributes={{ 'data-network-interface': device.id }}>
                  {/* HS2-R5W6CP: a best-guess type icon leads the name; its label also says when the
                      total leaves the row out. Older servers send no type and show the name alone. */}
                  {device.kind && (
                    <LucideIcon
                      icon={NETWORK_KIND_ICONS[device.kind].icon}
                      name={NETWORK_KIND_ICONS[device.kind].name}
                      label={
                        excluded
                          ? `${NETWORK_KIND_ICONS[device.kind].label}, ${NOT_COUNTED}`
                          : NETWORK_KIND_ICONS[device.kind].label
                      }
                      title={NETWORK_KIND_ICONS[device.kind].label}
                      size="s"
                      {...(excluded ? { color: uiColor('text-quiet') } : {})}
                    />
                  )}
                  <Text
                    variant="span"
                    size="compact"
                    tone={tone}
                    wrap="truncate"
                    title={excluded ? `${device.name}: ${NOT_COUNTED}` : device.name}
                    data-network-counted={String(!excluded)}
                  >
                    {device.name}
                  </Text>
                </Row>,
                <StableValue
                  value={paired(device.readings, 'RX')?.value ?? '—'}
                  template={BYTE_RATE_TEMPLATE}
                  tone={tone}
                />,
                <StableValue
                  value={paired(device.readings, 'TX')?.value ?? '—'}
                  template={BYTE_RATE_TEMPLATE}
                  tone={tone}
                />,
              ];
            })}
          </div>
        ) : (
          <Text variant="p" size="compact" tone="quiet" flush>
            No active interfaces
          </Text>
        )}
      </List>
    </ContentItem>
  );
}

/**
 * HS2-Z6M1W2: measured memory-controller traffic. The card names the counters' scope, leads with the total and
 * lists the read/write split in the storage cards' reading grid. No CPU/GPU/media split is published.
 */
function MemoryBandwidthCard({ row }: { row: HostHardwareRow }) {
  const scope = row.devices.at(0);
  return (
    <ContentItem frame="framed" ariaLabel="Memory bandwidth">
      <List gap="xs">
        <Row gap="xs" vAlign="middle">
          <LucideIcon icon={MemoryStick} name="memory-stick" size="s" />
          <Text variant="span" weight="strong" wrap="truncate" title={scope?.name}>
            {scope?.name}
          </Text>
        </Row>
        {readingGrid([...row.summary, ...(scope?.readings ?? [])])}
      </List>
    </ContentItem>
  );
}

/** The host header's freshness phrase (HS2-34KY0D): never claims a stale or absent report is current. */
export function hostReportFreshness(report: HostGaugeReadings['report']): string {
  if (!report) return 'no report yet';
  const { ageMs, current } = report;
  if (current)
    return ageMs === undefined || ageMs < 60_000 ? 'updated just now' : `updated ${formatGlanceDuration(ageMs)} ago`;
  return ageMs === undefined ? 'not updating' : `not updating · last report ${formatGlanceDuration(ageMs)} ago`;
}

export interface HostStatsPageProps {
  readings: HostGaugeReadings;
  summary?: ProjectLiveSummary;
  /** Host conditions past a threshold, shown under the host header (HS2-NJE8DW). */
  callouts?: readonly HostCallout[];
  /** The project's server runs on another machine. */
  hostIsRemote?: boolean;
  /** The host's AI provider allowances (HS2-DWH09K); the header above already names the host. */
  allowances?: AiAllowanceSummaryProps;
}

/**
 * The project sidebar's second page (HS2-NJE8DW, Design v3): a host header naming the machine that serves the
 * project, its threshold callouts, then Resources, Storage, Network and Memory Bandwidth with each device's
 * readings.
 */
export function HostStatsPage({
  readings,
  summary,
  callouts = [],
  hostIsRemote = false,
  allowances,
}: HostStatsPageProps) {
  const gpu = readings.hardware?.find((row) => row.kind === 'gpu');
  const disk = readings.hardware?.find((row) => row.kind === 'disk');
  const storage = storageCards(readings.disks, disk);
  const network = readings.hardware?.find((row) => row.kind === 'network');
  const memory = readings.hardware?.find((row) => row.kind === 'memory');
  return (
    <List gap="l" controlInsets="tb" rootAttributes={{ 'data-host-stats-page': '' }}>
      <List gap="xs" rootAttributes={{ 'data-host-header': hostIsRemote ? 'remote' : 'local' }}>
        <List gap="none" textInsets="trl">
          <Text variant="h2" size="medium" color={uiColor('neutral-on-quiet')} flush>
            {readings.hostName}
          </Text>
          <ListInsetText sides="">
            <Text variant="span" size="compact" tone="quiet">
              {hostIsRemote ? 'Remote server' : 'This computer'} · {hostReportFreshness(readings.report)}
            </Text>
          </ListInsetText>
        </List>
        <HostCallouts callouts={callouts} />
      </List>
      <List gap="xs">
        <ListHeader label="Resources" headingLevel={2} size="m" />
        <HostResourceSummary readings={readings} summary={summary} layout="page" />
        {/* HS2-Y4ZTZ3: one GPU (or none) is already the Resources GPU gauge; list devices only when there are several. */}
        {gpu && gpu.devices.length > 1 && <GpuDevices row={gpu} />}
      </List>
      {allowances && (
        // HS2-DWH09K: with the CPU and memory gauges, as the ticket asked; the maintainer put the detail here.
        <List gap="xs" rootAttributes={{ 'data-host-allowances': '' }}>
          <ListHeader label="AI Allowances" headingLevel={2} size="m" />
          <AiAllowanceSummary {...allowances} />
        </List>
      )}
      <List gap="xs" rootAttributes={{ 'data-host-hardware': 'disk', 'data-reading-status': disk?.status }}>
        <ListHeader label="Storage" headingLevel={2} size="m" />
        {disk && disk.status !== 'ready' ? (
          <ListInsetText sides="rl">{`Storage activity: ${HOST_HARDWARE_STATUS_LABELS[disk.status]}`}</ListInsetText>
        ) : (
          storage.length === 0 && <ListInsetText sides="rl">Storage statistics unavailable</ListInsetText>
        )}
        {storage}
      </List>
      <List gap="xs" rootAttributes={{ 'data-host-hardware': 'network', 'data-reading-status': network?.status }}>
        <ListHeader label="Network" headingLevel={2} size="m" />
        {network?.status === 'ready' ? (
          <NetworkCard row={network} />
        ) : (
          <ListInsetText sides="rl">
            {network ? HOST_HARDWARE_STATUS_LABELS[network.status] : 'Network statistics unavailable'}
          </ListInsetText>
        )}
      </List>
      {/* HS2-Z6M1W2: servers older than the reading send no row, so the section stays away. */}
      {memory && (
        <List gap="xs" rootAttributes={{ 'data-host-hardware': 'memory', 'data-reading-status': memory.status }}>
          <ListHeader label="Memory Bandwidth" headingLevel={2} size="m" />
          {memory.status === 'ready' ? (
            <MemoryBandwidthCard row={memory} />
          ) : (
            <ListInsetText sides="rl">{HOST_HARDWARE_STATUS_LABELS[memory.status]}</ListInsetText>
          )}
        </List>
      )}
    </List>
  );
}
