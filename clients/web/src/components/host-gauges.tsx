import { px } from '@kerfjs/ui/css-values';
import { Gauge } from '@kerfjs/ui/gauge';
import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';
import { Text } from '@kerfjs/ui/text';

import type { HostGaugeReading, HostGaugeReadings } from '../host-gauges';
import {
  BYTE_RATE_TEMPLATE,
  HOST_HARDWARE_STATUS_LABELS,
  type HostHardwareRow,
  OPERATION_RATE_TEMPLATE,
} from '../host-hardware-readings';
import { CpuCoreMeter } from './cpu-core-meter';
import { GlanceSparkline } from './glance-sparkline';
import { StableValue } from './stable-value';

function hostMeter(label: 'CPU' | 'Memory', reading: HostGaugeReading, compact: boolean) {
  const unit = label === 'Memory' ? '% used' : '%';
  const content = (
    <>
      <Text variant="span" size="compact">
        {label}
      </Text>
      {/* HS2-JEFJAC: a live percent holds a two-digit `88%` width, so 8% → 88% never moves the next meter. */}
      {reading.status === 'live' ? (
        <StableValue
          value={`${Math.round(reading.percent)}${unit}`}
          template={`88${unit}`}
          align="start"
          tone="quiet"
        />
      ) : (
        <Text variant="span" size="compact" tone="quiet" wrap="nowrap">
          {reading.status === 'stale' ? 'Stale' : 'Unavailable'}
        </Text>
      )}
    </>
  );
  return (
    <Row
      gap="2xs"
      vAlign="middle"
      rootAttributes={{ 'data-host-reading': label, 'data-reading-status': reading.status }}
    >
      {reading.status === 'live' && (
        <Gauge
          variant="bare"
          size={compact ? px(26) : undefined}
          label={label}
          value={reading.percent}
          max={100}
          valueText={reading.valueText}
        />
      )}
      {compact ? (
        <Row gap="2xs" vAlign="baseline">
          {content}
        </Row>
      ) : (
        <List gap="none">{content}</List>
      )}
    </Row>
  );
}

/**
 * HS2-JEFJAC: each reading is its label, then its value left-aligned in a slot as wide as the column's max-value
 * template (HS2-KJH8H0), so labels stay put and neighboring values keep a gap as they change.
 */
function rateValues(readings: HostHardwareRow['summary'], fallback: string, template = BYTE_RATE_TEMPLATE) {
  return (
    <Row gap="xs" wrap>
      {readings.length ? (
        readings.map(({ label, value }) => (
          <Row gap="2xs" vAlign="baseline" rootAttributes={{ 'data-host-rate': label }}>
            <Text variant="span" size="compact" tone="quiet" wrap="nowrap">
              {label}
            </Text>
            <StableValue value={value} template={template} align="start" tone="quiet" />
          </Row>
        ))
      ) : (
        <Text variant="span" size="compact" tone="quiet">
          {fallback}
        </Text>
      )}
    </Row>
  );
}

function hardwareRow(row: HostHardwareRow, compact: boolean) {
  const label = (
    <Text variant="span" size="compact">
      {row.name}
    </Text>
  );
  const attributes = { 'data-host-hardware': row.kind, 'data-reading-status': row.status, 'data-key': row.kind };
  if (compact) {
    return (
      row.summary.length > 0 && (
        <Row gap="xs" vAlign="baseline" wrap rootAttributes={attributes}>
          {label}
          {rateValues(row.summary, '')}
        </Row>
      )
    );
  }
  return (
    <List gap="2xs" rootAttributes={attributes}>
      {label}
      {rateValues(row.summary, HOST_HARDWARE_STATUS_LABELS[row.status])}
      {row.devices.map(({ id, name, readings, operations }) => (
        <List gap="none" rootAttributes={{ 'data-key': id, 'data-host-hardware-device': id }}>
          <Text variant="span" size="compact" wrap="truncate" title={name}>
            {name}
          </Text>
          {(readings.length > 0 || !operations?.length) && rateValues(readings, 'Unavailable')}
          {operations && operations.length > 0 && rateValues(operations, '', OPERATION_RATE_TEMPLATE)}
        </List>
      ))}
    </List>
  );
}

/** The project Live section and the Workspace Grid Gauges page share a host readout (HS2-EQFKM2). */
export function HostGauges({
  readings,
  compact = false,
  showHostName = true,
  showTrend = false,
}: {
  readings: HostGaugeReadings;
  compact?: boolean;
  showHostName?: boolean;
  showTrend?: boolean;
}) {
  return (
    <section data-component="host-gauges" aria-label={`Server Host: ${readings.hostName}`}>
      <List gap="xs">
        {showHostName && (
          <Text variant="span" size="compact" tone="quiet" wrap="truncate" title={readings.hostName}>
            {readings.hostName}
          </Text>
        )}
        <Row gap={compact ? '2xs' : 'm'} vAlign="middle" wrap>
          {hostMeter('CPU', readings.cpu, compact)}
          {hostMeter('Memory', readings.memory, compact)}
        </Row>
        {showTrend &&
          !compact &&
          (readings.cpuCores ? (
            <CpuCoreMeter
              cores={readings.cpuCores}
              kinds={readings.cpuCoreKinds}
              kindNames={readings.cpuCoreKindNames}
            />
          ) : readings.cpuTrend.length > 1 ? (
            <GlanceSparkline values={readings.cpuTrend} max={100} tone="brand" label="Recent CPU usage, percent" />
          ) : null)}
        {readings.hardware?.map((row) => hardwareRow(row, compact))}
      </List>
    </section>
  );
}
