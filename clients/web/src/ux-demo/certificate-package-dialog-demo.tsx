import { CatalogExample } from '@kerfjs/ui/catalog';
import { RadioGroup } from '@kerfjs/ui/radio-group';

import { CertificatePackageDialog } from '../components/certificate-package-dialog';
import type { DemoModule } from './demo-module';

const ACTIONS = { close: 'demo-close-package', confirm: 'demo-confirm-package', copy: 'demo-copy-passphrase' };

/** The shared one-time `.p12` dialog (HS2-KQ8NEP, HS2-9RNVS5): with a choice, downloading, refused, and done. */
export function CertificatePackageDialogDemo() {
  const format = (
    <RadioGroup
      label="Format"
      name="demo-package-format"
      value="p12"
      choices={[
        { value: 'bundle', label: 'Pairing Bundle (.json)' },
        { value: 'p12', label: 'Certificate Package (.p12)' },
      ]}
    />
  );
  return (
    <>
      <CatalogExample label="With a Choice">
        <CertificatePackageDialog
          label="Download Renewal"
          descriptionId="demo-package-choice"
          actions={ACTIONS}
          rootAttributes={{ 'data-key': 'demo-package-choice' }}
          description="The renewed certificate for synthetic-tablet downloads once, in one format."
          choice={format}
          downloading={false}
        />
      </CatalogExample>
      <CatalogExample label="Downloading">
        <CertificatePackageDialog
          label="Download Renewed Certificate"
          descriptionId="demo-package-busy"
          actions={ACTIONS}
          rootAttributes={{ 'data-key': 'demo-package-busy' }}
          description="The renewed certificate for synthetic-browser downloads once."
          downloading
        />
      </CatalogExample>
      <CatalogExample label="Refused">
        <CertificatePackageDialog
          label="Download Renewed Certificate"
          descriptionId="demo-package-refused"
          actions={ACTIONS}
          rootAttributes={{ 'data-key': 'demo-package-refused' }}
          description="The renewed certificate for synthetic-browser downloads once."
          downloading={false}
          error="This renewal was already downloaded."
        />
      </CatalogExample>
      <CatalogExample label="Passphrase">
        <CertificatePackageDialog
          label="Download Renewal"
          descriptionId="demo-package-done"
          actions={ACTIONS}
          rootAttributes={{ 'data-key': 'demo-package-done' }}
          description="The renewed certificate downloads once."
          downloading={false}
          downloaded={{
            message: 'Downloaded synthetic-tablet-renewal.p12. Import it with this passphrase.',
            passphrase: 'demo-only-not-a-real-passphrase',
          }}
        />
      </CatalogExample>
    </>
  );
}

/** The catalog entry this file renders (HS2-KQ8NEP, HS2-9RNVS5). */
export const demoModule: DemoModule = {
  entries: {
    'certificate-package-dialog': { catalogExamples: true, Demo: CertificatePackageDialogDemo },
  },
};
