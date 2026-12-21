import { isPopupMenuOpen, openPopupMenu } from '@kerfjs/ui/popup-menu';
import { delegate, delegateCapture } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { openContextPopupMenu } from '../context-menu-position';
import type { EnrollmentDraft, RemoteDevices } from '../features/remote-devices';
import {
  NOTIFICATIONS_AND_LINKS_ACTIONS as ACTIONS,
  NOTIFICATIONS_AND_LINKS_TARGETS as TARGETS,
} from '../interaction-attrs/notifications-and-links';
import { keyboardMenuTrigger, wireKeyboardContextMenu } from '../keyboard-context-menu';
import type { RemoteDeviceRole } from '../remote-devices-model';

const ROW = '[data-remote-device],[data-remote-pending],[data-client-certificate],[data-host-certificate]';
const ROW_MENU = '[data-component="popup-menu"]';

const roleOf = (target: Element): RemoteDeviceRole | undefined => {
  const role = target.getAttribute('data-role');
  return role === 'read_only' || role === 'read_write' ? role : undefined;
};

/**
 * Delegated handlers for App Settings → Devices (HS2-DXM0YN). A row's primary button, a
 * right-click, and Shift+F10 or the context-menu key (HS2-JJQNTW) open the row's "…" menu; each
 * menu command runs one change through the controller, whose long poll then shows the host's new
 * list. The application and the catalog demo install the same handlers over the same controller.
 */
export function wireRemoteDevicesSettings(root: HTMLElement, devices: RemoteDevices): () => void {
  const lifetime = createScope();
  const deviceOf = (target: Element) => target.getAttribute('data-device-id') ?? undefined;
  const device = (id: string) => devices.list.value?.devices.find((entry) => entry.id === id);
  const openRowMenu = (row: Element | null) => {
    const menu = row?.querySelector<HTMLElement>(ROW_MENU);
    if (!menu) return false;
    openPopupMenu(menu);
    return true;
  };
  lifetime.add(
    delegate(root, 'click', ACTIONS.openRemoteDeviceActions.selector, (_event, target) => {
      openRowMenu(target.closest(ROW));
    }),
  );
  lifetime.add(
    delegate(root, 'contextmenu', ROW, (event, target) => {
      if (openRowMenu(target)) event.preventDefault();
    }),
  );
  // HS2-JJQNTW: Shift+F10 or the context-menu key opens the same menu below the focused row control,
  // which gets focus back on dismissal. WebKit sends no keyboard `contextmenu` to the path above.
  lifetime.add(
    wireKeyboardContextMenu(root, ROW, (row, keyboard) => {
      const menu = row.querySelector<HTMLElement>(ROW_MENU);
      if (!menu || isPopupMenuOpen(menu)) return false;
      openContextPopupMenu(menu, keyboardMenuTrigger(row, keyboard));
      return true;
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.approveRemoteDevice.selector, (_event, target) => {
      const id = deviceOf(target),
        role = roleOf(target);
      if (id && role) void devices.approve(id, role);
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.rejectRemoteDevice.selector, (_event, target) => {
      const id = deviceOf(target);
      if (id) void devices.reject(id);
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.setRemoteDeviceRole.selector, (_event, target) => {
      const id = deviceOf(target),
        role = roleOf(target);
      if (id && role) void devices.update(id, { role });
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.toggleRemoteDeviceAdmin.selector, (_event, target) => {
      const id = deviceOf(target),
        current = id ? device(id) : undefined;
      if (id && current) void devices.update(id, { admin: !current.admin });
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.toggleRemoteDeviceHostAccess.selector, (_event, target) => {
      const id = deviceOf(target),
        current = id ? device(id) : undefined;
      if (id && current) void devices.update(id, { local: !current.local });
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.renewRemoteDevice.selector, (_event, target) => {
      const id = deviceOf(target);
      if (id) void devices.renew(id);
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.revokeRemoteDevice.selector, (_event, target) => {
      const id = deviceOf(target);
      if (id) void devices.revoke(id);
    }),
  );
  // HS2-MSXYJN: certificate rows.
  const certificateOf = (target: Element) => target.getAttribute('data-certificate-name') ?? undefined;
  lifetime.add(
    delegate(root, 'click', ACTIONS.renewClientCertificate.selector, (_event, target) => {
      const name = certificateOf(target);
      if (name) void devices.renewCertificate(name);
    }),
  );
  // HS2-6GZ1XX: Download Renewal… on an Export Needed row; HS2-KQ8NEP: it opens the format choice.
  lifetime.add(
    delegate(root, 'click', ACTIONS.downloadClientCertificateRenewal.selector, (_event, target) => {
      const name = certificateOf(target);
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
      const name = certificateOf(target),
        role = roleOf(target);
      if (name && role) void devices.setCertificateRole(name, role);
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.revokeClientCertificate.selector, (_event, target) => {
      const name = certificateOf(target);
      if (name) void devices.revokeCertificate(name);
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
