import './host-resource-dial.css';

import { px } from '@kerfjs/ui/css-values';
import { Gauge } from '@kerfjs/ui/gauge';
import { Text } from '@kerfjs/ui/text';

// HS2-M3BXRE: the public 44 px bare Gauge renders a 33.44 px lane. App-owned compact plots and
// unavailable placeholders share that lane so their values stay on the same baseline.
export const compactHostResourcePlotStyle = `--host-compact-resource-plot-height:${px(33.44)}`;

export interface HostResourceDialProps {
  /** The metric's name, which starts the section's accessible name ("CPU: 42%"). */
  label: string;
  /** Busy percent; absent draws a placeholder line and "Unavailable" (or "N/A" when compact). */
  percent: number | undefined;
  /** A device model; it names the meter ("Apple M5 Pro GPU utilization") and is the hover title by default. */
  device?: string;
  /** The visible label when it says more than the metric's name, "CPU (10 core)" (HS2-D2TY03). */
  caption?: string;
  /** Hover text; the device's model by default. */
  title?: string;
  /** `truncate` for a caption that can be longer than its cell, such as a GPU model (HS2-5KN88Q). */
  wrap?: 'nowrap' | 'truncate';
  /** `compact` for the Project page's quarter-width card; `page` for the roomier Host Stats page. */
  scale: 'compact' | 'page';
}

/**
 * One usage dial: a caption, a Kerf `Gauge`, and the percent under it. The Resources box draws CPU and GPU with
 * it, and the Host Stats GPU devices card draws one per device (HS2-5KN88Q), so both read alike.
 */
export function HostResourceDial({
  label,
  percent,
  device,
  caption = label,
  title = device,
  wrap = 'nowrap',
  scale,
}: HostResourceDialProps) {
  const reading = percent === undefined ? 'Unavailable' : `${Math.round(percent)}%`;
  return (
    <section class="host-resource-dial" aria-label={`${label}: ${reading}`} title={title} data-scale={scale}>
      <Text
        variant="span"
        size="compact"
        tone="quiet"
        align="center"
        wrap={wrap}
        title={wrap === 'truncate' ? title : undefined}
      >
        {caption}
      </Text>
      {percent === undefined ? (
        <span
          class="host-resource-dial__placeholder"
          style={scale === 'compact' ? compactHostResourcePlotStyle : undefined}
          aria-hidden="true"
        />
      ) : (
        <Gauge
          variant="bare"
          size={px(44)}
          label={device ? `${device} ${label} utilization` : `${label} utilization`}
          value={percent}
          max={100}
        />
      )}
      <Text variant="span" size="compact" align="center" wrap="nowrap">
        {percent === undefined && scale === 'compact' ? (
          <span title={reading} aria-hidden="true">
            N/A
          </span>
        ) : (
          reading
        )}
      </Text>
    </section>
  );
}
