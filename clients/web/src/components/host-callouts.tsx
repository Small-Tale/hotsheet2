import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { BatteryWarning, Cpu, HardDrive, type IconNode, MemoryStick, Thermometer, WifiOff } from 'lucide';

import type { HostHealthSignalId } from '../host-health';
import type { HostCallout } from '../project-live-summary';

const CALLOUT_ICONS: Readonly<Record<HostHealthSignalId, { icon: IconNode; name: string }>> = {
  disk: { icon: HardDrive, name: 'hard-drive' },
  memory: { icon: MemoryStick, name: 'memory-stick' },
  cpu: { icon: Cpu, name: 'cpu' },
  power: { icon: BatteryWarning, name: 'battery-warning' },
  network: { icon: WifiOff, name: 'wifi-off' },
  thermal: { icon: Thermometer, name: 'thermometer' },
};

/**
 * Host conditions past a threshold (§34.1), one full-width StateBanner each, 8px apart: a critical one is a danger
 * alert, a warning a status. The Host Stats page shows them under its host header (HS2-NJE8DW).
 */
export function HostCallouts({ callouts }: { callouts: readonly HostCallout[] }) {
  if (callouts.length === 0) return <></>;
  return (
    <List gap="xs" rootAttributes={{ 'data-host-callouts': '' }}>
      {callouts.map((callout) => (
        <StateBanner
          title={callout.text}
          tone={callout.level === 'critical' ? 'danger' : 'warning'}
          urgency={callout.level === 'critical' ? 'alert' : 'status'}
          icon={<LucideIcon icon={CALLOUT_ICONS[callout.signal].icon} name={CALLOUT_ICONS[callout.signal].name} />}
          rootAttributes={{ 'data-key': `host-callout:${callout.signal}`, 'data-host-callout': callout.signal }}
        />
      ))}
    </List>
  );
}
