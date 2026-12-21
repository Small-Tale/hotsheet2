import { Button } from '@kerfjs/ui/button';
import { remify } from '@kerfjs/ui/css-values';
import { Form } from '@kerfjs/ui/form';
import { List } from '@kerfjs/ui/list';
import { ListInsetText } from '@kerfjs/ui/list-inset-text';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { RadioGroup } from '@kerfjs/ui/radio-group';
import { Row } from '@kerfjs/ui/row';
import { Select } from '@kerfjs/ui/select';
import { Spacer } from '@kerfjs/ui/spacer';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { FieldLabel, Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';
import { Copy } from 'lucide';

import type { EnrollmentDialog } from '../features/remote-devices';
import {
  NOTIFICATIONS_AND_LINKS_ACTIONS as ACTIONS,
  NOTIFICATIONS_AND_LINKS_TARGETS as TARGETS,
} from '../interaction-attrs/notifications-and-links';

const FORM_ID = 'device-enrollment-form';
const DESCRIPTION_ID = 'device-enrollment-description';

interface DeviceEnrollmentDialogProps {
  dialog: EnrollmentDialog;
  hosts: readonly string[];
  busy: boolean;
  error: string;
  formatTime: (seconds: number) => string;
}

/** HS2-KQ8NEP: initial certificate enrollment in the existing Devices settings. A separate
 * HTTPS listener accepts one download. Its URL and passphrase exist only in the opening dialog. */
export function DeviceEnrollmentDialog({ dialog, hosts, busy, error, formatTime }: DeviceEnrollmentDialogProps) {
  const { view, draft, url, passphrase, caFingerprint } = dialog,
    canCancel = view?.phase === 'ready' && !dialog.unavailable,
    ready = canCancel && !!url;
  let description = 'Create a one-time certificate package download that expires after 10 minutes.';
  if (dialog.unavailable) {
    description = 'This enrollment is no longer active. Start another enrollment or renew its recorded certificate.';
  } else if (view) {
    switch (view.phase) {
      case 'ready':
        description = ready
          ? `On the new device, establish trust in the host CA, scan this code, and import the package with the passphrase. Link expires ${formatTime(view.expires_at)}.`
          : `Enrollment for ${view.name} is active until ${formatTime(view.expires_at)}. The link was shown only when it started.`;
        break;
      case 'redeeming':
        description = `Preparing the certificate package for ${view.name}…`;
        break;
      case 'downloaded':
        description = `The one-time link for ${view.name} has closed. Import the .p12 package on the new device using the passphrase.`;
        break;
      case 'expired':
        description = 'The enrollment link expired. Start another enrollment to add the device.';
        break;
      case 'cancelled':
        description = 'The enrollment was cancelled.';
        break;
      case 'failed':
        description = 'The host could not issue the certificate package. Start another enrollment.';
        break;
    }
  }
  return (
    <DialogSurface
      label="Add Device"
      describedBy={DESCRIPTION_ID}
      bodyInset="none"
      viewportGutter={remify(16)}
      maxHeight="viewport"
      rootAttributes={{
        ...TARGETS.deviceEnrollmentDialog.attrs,
        'data-key': 'device-enrollment-dialog',
        'data-controlled-open': 'true',
        'data-enrollment-phase': dialog.unavailable ? 'unavailable' : (view?.phase ?? 'form'),
      }}
      footer={
        <Row vAlign="middle" gap="xs" flex>
          {!view || canCancel ? (
            <Button type="button" emphasis="secondary" action={ACTIONS.closeDeviceEnrollment.value}>
              {canCancel ? 'Cancel Enrollment' : 'Cancel'}
            </Button>
          ) : null}
          <Spacer flex />
          {!view ? (
            <Button
              type="submit"
              form={FORM_ID}
              tone="brand"
              loading={busy}
              disabled={busy || !draft.name || !draft.host}
            >
              Create Link
            </Button>
          ) : !canCancel && (view.phase !== 'redeeming' || dialog.unavailable) ? (
            <Button type="button" tone="brand" action={ACTIONS.closeDeviceEnrollment.value}>
              Done
            </Button>
          ) : null}
        </Row>
      }
    >
      <List gap="m">
        <ListInsetText>
          <Text flush id={DESCRIPTION_ID}>
            {description}
          </Text>
        </ListInsetText>
        {!view ? (
          <Form id={FORM_ID} action={ACTIONS.submitDeviceEnrollment.value}>
            <List gap="m" controlInsets="rbl">
              <TextField
                name="name"
                label="Device Name"
                value={draft.name}
                required
                autofocus
                maxLength={64}
                disabled={busy}
                autocomplete="off"
                autocapitalize="off"
                autocorrect="off"
                spellcheck={false}
                hint="Use letters, digits, periods, underscores or hyphens."
              />
              <RadioGroup
                name="role"
                label="Access"
                value={draft.role}
                required
                disabled={busy}
                choices={[
                  { value: 'read_only', label: 'Read-Only', hint: 'View projects and tickets.' },
                  { value: 'read_write', label: 'Read-Write', hint: 'View and change projects and tickets.' },
                ]}
              />
              <Select
                name="host"
                label="Host Address"
                value={draft.host}
                disabled={busy}
                choices={hosts.map((host) => ({ value: host, label: host }))}
                hint="Choose an address on the host certificate that the new device can reach."
              />
            </List>
          </Form>
        ) : null}
        {ready ? (
          <List gap="xs" controlInsets="rl">
            <Row hAlign="center" vAlign="middle">
              <wa-qr-code
                value={url}
                label="One-time device enrollment QR code"
                size="192"
                style="color: #000000; background-color: #ffffff; padding: 1rem"
              />
            </Row>
            <Row hAlign="center" vAlign="middle">
              <Button
                type="button"
                emphasis="secondary"
                icon={<LucideIcon icon={Copy} name="copy" />}
                action={ACTIONS.copyEnrollmentLink.value}
              >
                Copy Link
              </Button>
            </Row>
          </List>
        ) : null}
        {passphrase ? (
          <List controlInsets="rbl" gap="xs">
            <TextField
              label="Passphrase"
              value={passphrase}
              readOnly
              autocomplete="off"
              autocapitalize="off"
              autocorrect="off"
              spellcheck={false}
              rootAttributes={{ 'data-enrollment-passphrase': '' }}
              labelAccessory={
                <Button
                  size="compact"
                  emphasis="plain"
                  ariaLabel="Copy Passphrase"
                  icon={<LucideIcon icon={Copy} name="copy" />}
                  action={ACTIONS.copyEnrollmentPassphrase.value}
                />
              }
            />
            {ready && caFingerprint ? (
              <List
                gap="none"
                rootAttributes={{ role: 'group', 'aria-labelledby': 'device-enrollment-ca-fingerprint' }}
              >
                <FieldLabel id="device-enrollment-ca-fingerprint">CA Fingerprint (SHA-256)</FieldLabel>
                <Text font="monospace" size="compact" wrap="normal">
                  {caFingerprint.match(/.{1,8}/g)?.join(' ')}
                </Text>
              </List>
            ) : null}
          </List>
        ) : null}
        {error ? (
          <ListInsetText sides="rbl">
            <Text flush tone="danger" role="alert">
              {error}
            </Text>
          </ListInsetText>
        ) : null}
      </List>
    </DialogSurface>
  );
}
