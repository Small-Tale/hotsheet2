import './host-stats-page.css';

import { ContentItem } from '@kerfjs/ui/content-item';
import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';
import { ListInsetText } from '@kerfjs/ui/list-inset-text';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { ProgressBar } from '@kerfjs/ui/progress-bar';
import { Row } from '@kerfjs/ui/row';
import { Text } from '@kerfjs/ui/text';
import { ArrowDown, ArrowUp, EthernetPort, HardDrive } from 'lucide';

import type { HostGaugeReadings } from '../host-gauges';
import type { HostHardwareReading, HostHardwareRow } from '../host-hardware-readings';
import type { ProjectLiveSummary } from '../project-live-summary';
import { formatBytes } from '../stats-this-mac';
import { HostResourceSummary } from './host-resource-summary';

function paired(readings: readonly HostHardwareReading[] | undefined, label: string): HostHardwareReading | undefined {
  return readings?.find((reading) => reading.label === label);
}

function readingGrid(rates: readonly HostHardwareReading[] = [], operations: readonly HostHardwareReading[] = []) {
  const labels = [...new Set([...rates, ...operations].map((reading) => reading.label))];
  return (
    <div class="host-stats-page__readings">
      {labels.flatMap((label) => [
        <Text variant="span" size="compact" tone="quiet">
          {label}
        </Text>,
        <Text variant="span" size="compact" align="end" wrap="nowrap">
          {paired(rates, label)?.value ?? '—'}
        </Text>,
        <Text variant="span" size="compact" tone="quiet" align="end" wrap="nowrap">
          {paired(operations, label)?.value ?? ''}
        </Text>,
      ])}
    </div>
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
        <Row gap="xs" hAlign="full" vAlign="baseline">
          <Row gap="xs" vAlign="middle">
            <LucideIcon icon={HardDrive} name="hard-drive" size="s" />
            <Text variant="span" weight="strong" wrap="truncate">
              {name}
            </Text>
          </Row>
          <Text variant="span" size="compact" tone="quiet" wrap="nowrap">
            {capacityFree !== undefined ? `${formatBytes(capacityFree)} free` : 'Capacity unavailable'}
          </Text>
        </Row>
        {used !== undefined && capacityTotal !== undefined && (
          <ProgressBar
            ariaLabel={`${name} storage used`}
            value={used}
            max={capacityTotal}
            valueText={`${formatBytes(used)} of ${formatBytes(capacityTotal)} used`}
            size="compact"
          />
        )}
        {readingGrid(rates, operations)}
      </List>
    </ContentItem>
  );
}

function storageCards(readings: HostGaugeReadings) {
  const row = readings.hardware?.find((item) => item.kind === 'disk');
  const devices = row?.devices ?? [];
  if (readings.disks?.length)
    return readings.disks.map((disk, index) => {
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
        <Row gap="xs" hAlign="full" vAlign="middle">
          <Row gap="xs" vAlign="middle">
            <LucideIcon icon={EthernetPort} name="ethernet-port" size="s" />
            <Text variant="span" weight="strong">
              Network I/O
            </Text>
          </Row>
          <Row gap="m" vAlign="middle">
            <Row gap="2xs" vAlign="middle">
              <LucideIcon icon={ArrowDown} name="arrow-down" size="s" />
              <Text variant="span" size="compact" wrap="nowrap">
                {paired(row.summary, 'RX')?.value ?? '—'}
              </Text>
            </Row>
            <Row gap="2xs" vAlign="middle">
              <LucideIcon icon={ArrowUp} name="arrow-up" size="s" />
              <Text variant="span" size="compact" wrap="nowrap">
                {paired(row.summary, 'TX')?.value ?? '—'}
              </Text>
            </Row>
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
            {devices.flatMap((device) => [
              <Text variant="span" size="compact" wrap="truncate" title={device.name}>
                {device.name}
              </Text>,
              <Text variant="span" size="compact" align="end" wrap="nowrap">
                {paired(device.readings, 'RX')?.value ?? '—'}
              </Text>,
              <Text variant="span" size="compact" align="end" wrap="nowrap">
                {paired(device.readings, 'TX')?.value ?? '—'}
              </Text>,
            ])}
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

export function HostStatsPage({ readings, summary }: { readings: HostGaugeReadings; summary?: ProjectLiveSummary }) {
  const storage = storageCards(readings);
  const network = readings.hardware?.find((row) => row.kind === 'network');
  return (
    <List gap="l" controlInsets="tb" rootAttributes={{ 'data-host-stats-page': '' }}>
      <List gap="xs">
        <ListHeader label="Resources" headingLevel={2} size="m" />
        <ListInsetText sides="rl">
          <Text variant="span" size="compact" tone="quiet">
            {readings.hostName} · updated just now
          </Text>
        </ListInsetText>
        <HostResourceSummary readings={readings} summary={summary} layout="page" />
      </List>
      <List gap="xs">
        <ListHeader label="Storage" headingLevel={2} size="m" />
        {storage.length ? storage : <ListInsetText sides="rl">Storage statistics unavailable</ListInsetText>}
      </List>
      <List gap="xs">
        <ListHeader label="Network" headingLevel={2} size="m" />
        {network ? (
          <NetworkCard row={network} />
        ) : (
          <ListInsetText sides="rl">Network statistics unavailable</ListInsetText>
        )}
      </List>
    </List>
  );
}
