import { delegate, delegateCapture } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { EnrollmentDraft, RemoteDevices } from '../features/remote-devices';
import {
  NOTIFICATIONS_AND_LINKS_ACTIONS as ACTIONS,
  NOTIFICATIONS_AND_LINKS_TARGETS as TARGETS,
} from '../interaction-attrs/notifications-and-links';
import type { RemoteDeviceRole } from '../remote-devices-model';

const roleOf = (target: Element): RemoteDeviceRole | undefined => {
  const role = target.closest<HTMLElement>('[data-role]')?.dataset.role;
  return role === 'read_only' || role === 'read_write' ? role : undefined;
};

/** The strings a selection menu entry carries in a `data-*` JSON list (HS2-6348BN). */
function listOf(target: Element, attribute: 'data-device-ids' | 'data-certificate-names'): readonly string[] {
  const raw = target.closest(`[${attribute}]`)?.getAttribute(attribute);
  if (!raw) return [];
  try {
    const values: unknown = JSON.parse(raw);
    return Array.isArray(values)
      ? values.filter((value): value is string => typeof value === 'string' && value.length > 0)
      : [];
  } catch {
    return [];
  }
}

/** The pairing request and device ids a Devices selection menu entry acts on. */
export const remoteDeviceIdsOf = (target: Element): readonly string[] => listOf(target, 'data-device-ids');
/** The device certificate names a Devices selection menu entry acts on. */
export const certificateNamesOf = (target: Element): readonly string[] => listOf(target, 'data-certificate-names');

/** The one id of a one-row entry, so a single row runs the single command with its own toast. */
const one = (values: readonly string[]) => (values.length === 1 ? values[0] : undefined);

/**
 * Delegated handlers for App Settings → Devices (HS2-DXM0YN). Row selection and opening the selection
 * menu (right-click, Shift+F10 or the context-menu key, and the workspace toolbar's "…") are the shared
 * `wireSettingsSelection` (HS2-6348BN). Each menu command runs through the controller, for one row or a
 * batch, and the long poll then shows the host's new list. The workspace toolbar's "+ Device…" pill
 * opens Add Device. The application and the catalog demo install the same handlers over the same
 * controller.
 */
export function wireRemoteDevicesSettings(root: HTMLElement, devices: RemoteDevices): () => void {
  const lifetime = createScope();
  const device = (id: string) => devices.list.value?.devices.find((entry) => entry.id === id);
  lifetime.add(
    delegate(root, 'click', ACTIONS.approveRemoteDevice.selector, (_event, target) => {
      const ids = remoteDeviceIdsOf(target),
        role = roleOf(target),
        id = one(ids);
      if (!role) return;
      if (id) void devices.approve(id, role);
      else if (ids.length > 0) void devices.approveMany(ids, role);
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.rejectRemoteDevice.selector, (_event, target) => {
      const ids = remoteDeviceIdsOf(target),
        id = one(ids);
      if (id) void devices.reject(id);
      else if (ids.length > 0) void devices.rejectMany(ids);
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.setRemoteDeviceRole.selector, (_event, target) => {
      const id = one(remoteDeviceIdsOf(target)),
        role = roleOf(target);
      if (id && role) void devices.update(id, { role });
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.toggleRemoteDeviceAdmin.selector, (_event, target) => {
      const id = one(remoteDeviceIdsOf(target)),
        current = id ? device(id) : undefined;
      if (id && current) void devices.update(id, { admin: !current.admin });
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.toggleRemoteDeviceHostAccess.selector, (_event, target) => {
      const id = one(remoteDeviceIdsOf(target)),
        current = id ? device(id) : undefined;
      if (id && current) void devices.update(id, { local: !current.local });
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.renewRemoteDevice.selector, (_event, target) => {
      const ids = remoteDeviceIdsOf(target),
        id = one(ids);
      if (id) void devices.renew(id);
      else if (ids.length > 0) void devices.renewMany(ids);
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.revokeRemoteDevice.selector, (_event, target) => {
      const ids = remoteDeviceIdsOf(target),
        id = one(ids);
      if (id) void devices.revoke(id);
      else if (ids.length > 0) void devices.revokeMany(ids);
    }),
  );
  // HS2-MSXYJN: certificate rows.
  lifetime.add(
    delegate(root, 'click', ACTIONS.renewClientCertificate.selector, (_event, target) => {
      const names = certificateNamesOf(target),
        name = one(names);
      if (name) void devices.renewCertificate(name);
      else if (names.length > 0) void devices.renewCertificates(names);
    }),
  );
  // HS2-6GZ1XX: Download Renewal… on an Export Needed row; HS2-KQ8NEP: it opens the format choice.
  lifetime.add(
    delegate(root, 'click', ACTIONS.downloadClientCertificateRenewal.selector, (_event, target) => {
      const name = one(certificateNamesOf(target));
      if (name) devices.openRenewalDownload(name);
    }),
  );
  lifetime.add(
    delegate(root, 'change', ACTIONS.chooseRenewalDownloadFormat.selector, (_event, target) => {
      const value = target instanceof HTMLInputElement ? target.value : undefined;
      if (value === 'bundle' || value === 'p12') devices.chooseRenewalDownloadFormat(value);
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.confirmRenewalDownload.selector, () => {
      void devices.confirmRenewalDownload();
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.closeRenewalDownload.selector, () => {
      devices.closeRenewalDownload();
    }),
  );
  // Copy runs inside the click, before any await, so Safari allows it (HS2-1A2BQR).
  lifetime.add(
    delegate(root, 'click', ACTIONS.copyRenewalPassphrase.selector, () => {
      void devices.copyRenewalPassphrase();
    }),
  );
  // The close button and Escape clear the state in the same turn, or the next render reopens it.
  lifetime.add(
    delegateCapture(root, 'kui-request-close', TARGETS.renewalDownloadDialog.selector, () => {
      devices.closeRenewalDownload();
    }),
  );
  function enrollmentDraft(target: Element): EnrollmentDraft | undefined {
    if (!(target instanceof HTMLFormElement)) return undefined;
    const fields = new FormData(target),
      name = fields.get('name'),
      role = fields.get('role'),
      host = fields.get('host');
    return typeof name === 'string' && (role === 'read_only' || role === 'read_write') && typeof host === 'string'
      ? { name, role, host }
      : undefined;
  }
  // HS2-6348BN: the workspace toolbar's "+ Device…" pill.
  lifetime.add(
    delegate(root, 'click', ACTIONS.openDeviceEnrollment.selector, () => {
      devices.openEnrollment();
    }),
  );
  for (const event of ['input', 'change'] as const) {
    lifetime.add(
      delegate(root, event, ACTIONS.submitDeviceEnrollment.selector, (_event, target) => {
        const draft = enrollmentDraft(target);
        if (draft) devices.editEnrollment(draft);
      }),
    );
  }
  lifetime.add(
    delegate(root, 'submit', ACTIONS.submitDeviceEnrollment.selector, (event, target) => {
      event.preventDefault();
      const draft = enrollmentDraft(target);
      if (draft) void devices.confirmEnrollment(draft);
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.closeDeviceEnrollment.selector, () => {
      devices.closeEnrollment();
    }),
  );
  lifetime.add(
    delegateCapture(root, 'kui-request-close', TARGETS.deviceEnrollmentDialog.selector, () => {
      devices.closeEnrollment(false);
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.copyEnrollmentLink.selector, () => {
      void devices.copyEnrollmentValue('url');
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.copyEnrollmentPassphrase.selector, () => {
      void devices.copyEnrollmentValue('passphrase');
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.setClientCertificateRole.selector, (_event, target) => {
      const name = one(certificateNamesOf(target)),
        role = roleOf(target);
      if (name && role) void devices.setCertificateRole(name, role);
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.revokeClientCertificate.selector, (_event, target) => {
      const names = certificateNamesOf(target),
        name = one(names);
      if (name) void devices.revokeCertificate(name);
      else if (names.length > 0) void devices.revokeCertificates(names);
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.renewHostCertificate.selector, () => {
      void devices.renewHostCertificate();
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
