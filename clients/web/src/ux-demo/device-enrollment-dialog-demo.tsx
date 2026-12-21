import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';
import { delegate } from 'kerfjs';

import { DeviceEnrollmentDialog } from '../components/device-enrollment-dialog';
import { DEVICE_ENROLLMENT_ID } from '../features/remote-devices';
import { NOTIFICATIONS_AND_LINKS_ACTIONS as ACTIONS } from '../interaction-attrs/notifications-and-links';
import type { EnrollmentPhase } from '../remote-devices-model';
import type { DemoModule } from './demo-module';
import { remoteDevicesDemoHost as host } from './remote-devices-settings-demo';

const phases = ['redeeming', 'downloaded', 'expired', 'failed'] as const;

/** Production dialog and controller with a synthetic one-time host. The fixture response has no
 * credentials usable anywhere; the phase controls model events arriving from the host. */
export function DeviceEnrollmentDialogDemo() {
  const dialog = host.devices.enrollment.value;
  return (
    <CatalogExample label="Create, Redeem, Expire or Cancel">
      <List gap="m">
        <Row wrap gap="xs">
          <Button action={ACTIONS.openDeviceEnrollment.value} disabled={!host.devices.list.value}>
            Add Device…
          </Button>
          {phases.map((phase) => (
            <Button
              emphasis="secondary"
              action="demo-enrollment-phase"
              disabled={!host.devices.list.value || !!dialog}
              rootAttributes={{ 'data-demo-enrollment-phase': phase }}
            >
              {phase === 'redeeming'
                ? 'Redeeming'
                : phase === 'downloaded'
                  ? 'Downloaded'
                  : phase === 'expired'
                    ? 'Expired'
                    : 'Failed'}
            </Button>
          ))}
        </Row>
        {dialog ? (
          <DeviceEnrollmentDialog
            dialog={dialog}
            hosts={host.devices.list.value?.enrollment_hosts ?? []}
            busy={host.devices.busy.value.includes(DEVICE_ENROLLMENT_ID)}
            error={host.devices.writeError.value}
            formatTime={(seconds) => new Date(seconds * 1000).toLocaleTimeString()}
          />
        ) : null}
      </List>
    </CatalogExample>
  );
}

export const demoModule: DemoModule = {
  entries: {
    'device-enrollment-dialog': {
      catalogExamples: true,
      Demo: DeviceEnrollmentDialogDemo,
      reset: () => {
        host.devices.closeEnrollment(false);
        host.reset();
      },
    },
  },
  wire: (root) =>
    delegate(root, 'click', '[data-demo-enrollment-phase]', (_event, target) => {
      const phase = target.getAttribute('data-demo-enrollment-phase') as EnrollmentPhase;
      if (!phases.some((value) => value === phase)) return;
      host.devices.openEnrollment();
      const current = host.devices.enrollment.value;
      if (!current || current.view) return;
      const draft = { ...current.draft, name: 'synthetic-phone' };
      host.devices.editEnrollment(draft);
      void host.devices.confirmEnrollment(draft).then((created) => {
        if (created) host.enrollmentPhase(phase);
      });
    }),
};
