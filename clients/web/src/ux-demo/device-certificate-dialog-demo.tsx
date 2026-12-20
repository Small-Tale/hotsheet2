import { CatalogExample } from '@kerfjs/ui/catalog';

import { DeviceCertificateDialog } from '../components/device-certificate-dialog';
import type { DemoModule } from './demo-module';

const NAME = 'synthetic-browser';

/** Download Renewed Certificate… before the download, refused, and showing the passphrase once (HS2-9RNVS5). */
export function DeviceCertificateDialogDemo() {
  return (
    <>
      <CatalogExample label="Ready to Download">
        <DeviceCertificateDialog name={NAME} dialog={{}} />
      </CatalogExample>
      <CatalogExample label="Already Downloaded">
        <DeviceCertificateDialog
          name={NAME}
          dialog={{}}
          error="This renewal was already downloaded, so it cannot be downloaded again. Ask the host to renew the certificate again (App Settings → Devices → Renew Certificate), then download the new one here."
        />
      </CatalogExample>
      <CatalogExample label="Passphrase">
        <DeviceCertificateDialog
          name={NAME}
          dialog={{
            downloaded: { fileName: `${NAME}-renewal.p12`, passphrase: 'demo-only-not-a-real-passphrase' },
          }}
        />
      </CatalogExample>
    </>
  );
}

/** The catalog entry this file renders (HS2-9RNVS5). */
export const demoModule: DemoModule = {
  entries: {
    'device-certificate-dialog': { catalogExamples: true, Demo: DeviceCertificateDialogDemo },
  },
};
