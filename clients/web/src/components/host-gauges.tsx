import { px } from '@kerfjs/ui/css-values';
import { Gauge } from '@kerfjs/ui/gauge';
import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';
import { Text } from '@kerfjs/ui/text';

import type { HostGaugeReading, HostGaugeReadings } from '../host-gauges';
import { CpuCoreMeter } from './cpu-core-meter';
import { GlanceSparkline } from './glance-sparkline';

function hostMeter(label: 'CPU' | 'Memory', reading: HostGaugeReading, compact: boolean) {
  const unit = label === 'Memory' ? '% used' : '%';
  const content = (
    <>
      <Text variant="span" size="compact">
        {label}
      </Text>
      <Text variant="span" size="compact" tone="quiet" wrap="nowrap">
        {reading.status === 'live'
          ? `${Math.round(reading.percent)}${unit}`
          : reading.status === 'stale'
            ? 'Stale'
            : 'Unavailable'}
      </Text>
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
            <CpuCoreMeter cores={readings.cpuCores} />
          ) : readings.cpuTrend.length > 1 ? (
            <GlanceSparkline values={readings.cpuTrend} max={100} tone="brand" label="Recent CPU usage, percent" />
          ) : null)}
      </List>
    </section>
  );
}
