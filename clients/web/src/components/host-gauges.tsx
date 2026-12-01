import { Gauge } from '@kerfjs/ui/gauge';
import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';
import { Text } from '@kerfjs/ui/text';

import type { HostGaugeReading, HostGaugeReadings } from '../host-gauges';
import { GlanceSparkline } from './glance-sparkline';

function hostMeter(label: 'CPU' | 'Memory', reading: HostGaugeReading) {
  const unit = label === 'Memory' ? '% used' : '%';
  return (
    <Row
      gap="2xs"
      vAlign="middle"
      rootAttributes={{ 'data-host-reading': label, 'data-reading-status': reading.status }}
    >
      {reading.status === 'live' && (
        <Gauge variant="bare" label={label} value={reading.percent} max={100} valueText={reading.valueText} />
      )}
      <List gap="none">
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
      </List>
    </Row>
  );
}

/** The project Live section and the Workspace Grid Gauges page share a host readout (HS2-EQFKM2). */
export function HostGauges({ readings, showTrend = false }: { readings: HostGaugeReadings; showTrend?: boolean }) {
  return (
    <section data-component="host-gauges" aria-label={`Server Host: ${readings.hostName}`}>
      <List gap="xs">
        <Text variant="span" size="compact" tone="quiet" wrap="truncate" title={readings.hostName}>
          {readings.hostName}
        </Text>
        <Row gap="m" vAlign="middle" wrap>
          {hostMeter('CPU', readings.cpu)}
          {hostMeter('Memory', readings.memory)}
        </Row>
        {showTrend && readings.cpuTrend.length > 1 && (
          <GlanceSparkline values={readings.cpuTrend} max={100} tone="brand" label="Recent CPU usage, percent" />
        )}
      </List>
    </section>
  );
}
