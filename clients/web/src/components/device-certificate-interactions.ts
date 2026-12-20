import { delegate, delegateCapture } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { DeviceCertificateRenewal } from '../features/device-certificate-renewal';
import {
  NOTIFICATIONS_AND_LINKS_ACTIONS as ACTIONS,
  NOTIFICATIONS_AND_LINKS_TARGETS as TARGETS,
} from '../interaction-attrs/notifications-and-links';

/**
 * Delegated handlers for this browser's certificate banner and its Download Renewed Certificate… dialog
 * (HS2-9RNVS5). The application and the catalog demo install the same handlers over the same controller.
 */
export function wireDeviceCertificateRenewal(root: HTMLElement, renewal: DeviceCertificateRenewal): () => void {
  const lifetime = createScope();
  lifetime.add(
    delegate(root, 'click', ACTIONS.requestDeviceCertificateRenewal.selector, () => {
      void renewal.requestRenewal();
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.openDeviceCertificateDownload.selector, () => {
      renewal.openDownload();
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.confirmDeviceCertificateDownload.selector, () => {
      void renewal.confirmDownload();
    }),
  );
  lifetime.add(
    delegate(root, 'click', ACTIONS.closeDeviceCertificateDownload.selector, () => {
      renewal.closeDownload();
    }),
  );
  // Copy runs inside the click, before any await, so Safari allows it (HS2-1A2BQR).
  lifetime.add(
    delegate(root, 'click', ACTIONS.copyDeviceCertificatePassphrase.selector, () => {
      void renewal.copyPassphrase();
    }),
  );
  // The close button and Escape clear the state in the same turn, or the next render reopens it.
  lifetime.add(
    delegateCapture(root, 'kui-request-close', TARGETS.deviceCertificateDialog.selector, () => {
      renewal.closeDownload();
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
