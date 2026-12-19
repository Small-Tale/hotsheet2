import './host-resource-summary.css';

import { ContentItem } from '@kerfjs/ui/content-item';
import { pct, rem } from '@kerfjs/ui/css-values';
import { Grid } from '@kerfjs/ui/grid';
import { List } from '@kerfjs/ui/list';
import { Skeleton } from '@kerfjs/ui/skeleton';
import { Text } from '@kerfjs/ui/text';

import { aiUsageTrendPolyline } from '../ai-usage-trend';
import type { CpuCoreLayout, HostGaugeReading, HostGaugeReadings } from '../host-gauges';
import type { ProjectLiveSummary } from '../project-live-summary';
import { formatBytes } from '../stats-this-mac';
import { CpuCoreMeter } from './cpu-core-meter';
import { GlanceSparkline, glanceSparklinePoints } from './glance-sparkline';
import { compactHostResourcePlotStyle, HostResourceDial } from './host-resource-dial';

function livePercent(reading: HostGaugeReading | undefined): number | undefined {
  return reading?.status === 'live' ? reading.percent : undefined;
}

function gpuPercent(readings: HostGaugeReadings): number | undefined {
  return readings.hardware?.find((row) => row.kind === 'gpu')?.summary[0]?.raw;
}

/**
 * HS2-AYR4RY: the model name of a host's only GPU, which the gauge carries now that one GPU has no devices
 * card (HS2-Y4ZTZ3). The server's numbered fallback ("GPU 1") names nothing and is left out.
 */
export function singleGpuName(readings: HostGaugeReadings): string | undefined {
  const devices = readings.hardware?.find((row) => row.kind === 'gpu')?.devices;
  const name = devices?.length === 1 ? devices[0]?.name.trim() : undefined;
  return name && !/^GPU \d+$/u.test(name) ? name : undefined;
}

const UNAVAILABLE = 'Unavailable';

function value(reading: number | undefined, suffix = '%'): string {
  return reading === undefined ? UNAVAILABLE : `${Math.round(reading)}${suffix}`;
}

function MetricValue({ text }: { text: string }) {
  return (
    <Text variant="span" size="compact" align="center" wrap="nowrap">
      {text === UNAVAILABLE ? (
        <>
          <span class="host-resource-summary__unavailable-full">{text}</span>
          <span class="host-resource-summary__unavailable-short" title={text} aria-hidden="true">
            N/A
          </span>
        </>
      ) : (
        text
      )}
    </Text>
  );
}

function Memory({
  percent,
  totalBytes,
  compact,
}: {
  percent: number | undefined;
  totalBytes?: number;
  compact: boolean;
}) {
  const level = percent === undefined ? undefined : `--host-memory-level:${Math.max(0, Math.min(100, percent))}%`;
  const style = [compact ? compactHostResourcePlotStyle : undefined, level].filter(Boolean).join(';') || undefined;
  return (
    <section class="host-resource-summary__metric" aria-label={`RAM: ${value(percent)}`}>
      {/* HS2-NX41K9: the Host Stats label names the host's total memory, "RAM (32 GB)". */}
      <Text variant="span" size="compact" tone="quiet" align="center" wrap="nowrap">
        {totalBytes === undefined ? 'RAM' : `RAM (${formatBytes(totalBytes)})`}
      </Text>
      <span
        class="host-resource-summary__memory"
        style={style}
        data-unavailable={String(percent === undefined)}
        aria-hidden="true"
      >
        <span class="host-resource-summary__memory-limit" />
        <span class="host-resource-summary__memory-fill" />
      </span>
      <MetricValue text={value(percent)} />
    </section>
  );
}

const COMPACT_RATE = new Intl.NumberFormat('en', { notation: 'compact', maximumSignificantDigits: 3 });

/** HS2-GM2JXQ: a rate scaled with K, M, B and T suffixes (`141075` → `141K`), so a busy machine's
 * reading fits its quarter of the compact box; the accessible name keeps the exact count. */
export function compactRate(perMinute: number): string {
  return COMPACT_RATE.format(Math.round(perMinute));
}

const TOKEN_UNIT = 'tok/min';

function AiUsage({ summary, nowMs, compact }: { summary?: ProjectLiveSummary; nowMs?: number; compact: boolean }) {
  const values = summary?.tokenTrend ?? [],
    // On the gauges' tick, the line slides on a continuous six-minute axis (HS2-RV6YTR); without a
    // tick time (a static demo), it shows the whole minutes evenly spaced.
    points =
      summary && nowMs !== undefined ? aiUsageTrendPolyline(summary.tokenSeries, nowMs) : glanceSparklinePoints(values);
  // The accessible name says the rate counts fresh tokens, cache reads excluded (HS2-ZBP3G1).
  const rate = summary ? `${Math.round(summary.tokensPerMinute)} fresh ${TOKEN_UNIT}` : UNAVAILABLE;
  const label = summary
    ? `AI usage over the last ${values.length} minutes: ${values.join(', ')}`
    : 'AI usage unavailable';
  return (
    <section class="host-resource-summary__metric" aria-label={`AI: ${rate}`}>
      <Text variant="span" size="compact" tone="quiet" align="center">
        AI
      </Text>
      <svg
        class="host-resource-summary__ai"
        viewBox="0 0 120 28"
        preserveAspectRatio="none"
        style={compact ? compactHostResourcePlotStyle : undefined}
        role="img"
        aria-label={label}
      >
        <path d="M2 26H118" />
        {points && <polyline points={points} />}
      </svg>
      {summary ? (
        // The unit wraps under the scaled value (HS2-GM2JXQ); the section's name reads the exact rate.
        <span class="host-resource-summary__rate" aria-hidden="true">
          <Text variant="span" size="compact" align="center" wrap="nowrap" data-ai-rate-value="">
            {compactRate(summary.tokensPerMinute)}
          </Text>
          <Text variant="span" size="compact" tone="quiet" align="center" wrap="nowrap">
            {TOKEN_UNIT}
          </Text>
        </span>
      ) : (
        <MetricValue text={rate} />
      )}
    </section>
  );
}

/** HS2-A7E4H1: the full-width per-core meter, unlit, when the layout is known; else a skeleton of its height. */
function CpuCorePlaceholder({ layout }: { layout: CpuCoreLayout }) {
  return layout.count ? (
    <CpuCoreMeter
      cores={Array.from({ length: layout.count }, () => 0)}
      kinds={layout.kinds}
      kindNames={layout.kindNames}
      width="fill"
      pending
    />
  ) : (
    <Skeleton
      width={pct(100)}
      height={rem(19 / 16)}
      block
      label="Per-core CPU meter: waiting for a reading"
      rootAttributes={{ 'data-cpu-core-placeholder': '' }}
    />
  );
}

export function HostResourceSummary({
  readings,
  summary,
  layout = 'compact',
}: {
  readings: HostGaugeReadings;
  summary?: ProjectLiveSummary;
  layout?: 'compact' | 'page';
}) {
  const compact = layout === 'compact';
  const metrics = (
    <Grid columns={compact ? 4 : 2} gap={compact ? '2xs' : 'm'}>
      <HostResourceDial
        label="CPU"
        percent={livePercent(readings.cpu)}
        scale={layout}
        {...(compact || readings.cpuCoreCount === undefined ? {} : { caption: `CPU (${readings.cpuCoreCount} core)` })}
      />
      <HostResourceDial label="GPU" percent={gpuPercent(readings)} device={singleGpuName(readings)} scale={layout} />
      <Memory
        compact={compact}
        percent={livePercent(readings.memory)}
        {...(compact || readings.memoryTotalBytes === undefined ? {} : { totalBytes: readings.memoryTotalBytes })}
      />
      <AiUsage
        compact={compact}
        summary={summary}
        {...(readings.nowMs === undefined ? {} : { nowMs: readings.nowMs })}
      />
    </Grid>
  );
  return (
    <ContentItem
      frame="framed"
      ariaLabel="Current host resources"
      rootAttributes={{ 'data-host-resource-summary': layout }}
    >
      {compact ? (
        metrics
      ) : (
        // The CPU visualization leads the box at its full width, right above the CPU percentage it
        // details (HS2-MKCJZN, reviewer's choice).
        <List gap="m">
          {readings.cpuCores?.length ? (
            <CpuCoreMeter
              cores={readings.cpuCores}
              kinds={readings.cpuCoreKinds}
              kindNames={readings.cpuCoreKindNames}
              width="fill"
            />
          ) : readings.cpuCoresPending ? (
            // HS2-A7E4H1: while a newly selected host's first live frame is on its way, hold the meter's place
            // instead of showing the history chart for a moment.
            <CpuCorePlaceholder layout={readings.cpuCoresPending} />
          ) : readings.cpuTrend.length > 1 ? (
            <GlanceSparkline values={readings.cpuTrend} max={100} tone="brand" label="Recent CPU usage, percent" />
          ) : null}
          {metrics}
        </List>
      )}
    </ContentItem>
  );
}
