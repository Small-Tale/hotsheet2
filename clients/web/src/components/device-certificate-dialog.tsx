import { renewalPackageName } from '../device-certificate-model';
import type { DeviceCertificateDialog as DialogState } from '../features/device-certificate-renewal';
import {
  NOTIFICATIONS_AND_LINKS_ACTIONS as ACTIONS,
  NOTIFICATIONS_AND_LINKS_TARGETS as TARGETS,
} from '../interaction-attrs/notifications-and-links';
import { CertificatePackageDialog } from './certificate-package-dialog';

export interface DeviceCertificateDialogProps {
  /** This browser's certificate name. */
  name: string;
  dialog: DialogState;
  downloading?: boolean;
  /** The server's refusal (already collected, not approved), shown in the dialog. */
  error?: string;
}

/**
 * Download Renewed Certificate… (HS2-9RNVS5): this browser collects its approved renewal once as a
 * password-protected `.p12`, then reads the generated passphrase here, the only place it shows, with
 * what to do next: import the file into the system or browser certificate store and restart the browser.
 */
export function DeviceCertificateDialog({
  name,
  dialog,
  downloading = false,
  error = '',
}: DeviceCertificateDialogProps) {
  const done = dialog.downloaded;
  return (
    <CertificatePackageDialog
      label="Download Renewed Certificate"
      descriptionId="device-certificate-dialog-description"
      actions={{
        close: ACTIONS.closeDeviceCertificateDownload.value,
        confirm: ACTIONS.confirmDeviceCertificateDownload.value,
        copy: ACTIONS.copyDeviceCertificatePassphrase.value,
      }}
      rootAttributes={{
        ...TARGETS.deviceCertificateDialog.attrs,
        'data-key': 'device-certificate-dialog',
        'data-certificate-name': name,
      }}
      description={`The renewed certificate for ${name} downloads once, as ${renewalPackageName(name)}. A passphrase protects it; it shows once after the download.`}
      downloading={downloading}
      error={error}
      downloaded={
        done && {
          message: `Downloaded ${done.fileName}. Open it to import it into this computer’s or browser’s certificate store with this passphrase, then restart the browser. The passphrase shows only now and is not saved, so copy it before you close this dialog.`,
          passphrase: done.passphrase,
        }
      }
    />
  );
}
