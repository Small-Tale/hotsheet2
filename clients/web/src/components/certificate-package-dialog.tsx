import { Button } from '@kerfjs/ui/button';
import { remify } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { ListInsetText } from '@kerfjs/ui/list-inset-text';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Row } from '@kerfjs/ui/row';
import { Spacer } from '@kerfjs/ui/spacer';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';
import type { SafeHtml } from 'kerfjs';
import { Copy, Download } from 'lucide';

/** The `data-action` values one composing dialog's buttons carry. */
export interface CertificatePackageDialogActions {
  /** Cancel before the download, Done after it; the close button and Escape send `kui-request-close`. */
  close: string;
  confirm: string;
  copy: string;
}

export interface CertificatePackageDialogProps {
  /** The dialog title, naming the task. */
  label: string;
  /** The id of the description element, unique on the page. */
  descriptionId: string;
  actions: CertificatePackageDialogActions;
  /** Application `data-*` metadata for the dialog root: its target attribute, key and names. */
  rootAttributes: Record<string, string>;
  /** Before the download: what downloads, and where it goes. */
  description: string;
  /** An optional choice below the description, such as Download Renewal…'s Format. */
  choice?: SafeHtml;
  downloading: boolean;
  /** A refusal (already downloaded or collected), shown where the person looks. */
  error?: string;
  /** After the download: what to do with the file, and the passphrase shown this once. */
  downloaded?: { message: string; passphrase: string };
}

/**
 * A password-protected `.p12` handed over once (HS2-KQ8NEP, HS2-9RNVS5): before the download it says what
 * downloads, with Cancel leading and Download trailing per Kerf's "Actions, feedback, and dialogs"; after
 * it, the generated passphrase in a read-only field with Copy Passphrase leading and Done trailing. The
 * passphrase lives only in the composing state that renders this dialog; closing it drops it. App
 * Settings → Devices → Download Renewal… and a browser's Download Renewed Certificate… both compose it.
 */
export function CertificatePackageDialog({
  label,
  descriptionId,
  actions,
  rootAttributes,
  description,
  choice,
  downloading,
  error = '',
  downloaded,
}: CertificatePackageDialogProps) {
  return (
    <DialogSurface
      label={label}
      describedBy={descriptionId}
      // The body owns no inset: prose sits on the title's 17px text edge through ListInsetText, and each
      // control's own text column lands there through an 8px control inset, as in ConfirmationDialog.
      bodyInset="none"
      viewportGutter={remify(16)}
      rootAttributes={{
        ...rootAttributes,
        'data-renewal-download-state': downloaded ? 'downloaded' : 'choosing',
        'data-controlled-open': 'true',
      }}
      footer={
        downloaded ? (
          <Row vAlign="middle" gap="xs" flex>
            <Button
              type="button"
              emphasis="secondary"
              icon={<LucideIcon icon={Copy} name="copy" />}
              action={actions.copy}
            >
              Copy Passphrase
            </Button>
            <Spacer flex />
            <Button type="button" tone="brand" action={actions.close}>
              Done
            </Button>
          </Row>
        ) : (
          <Row vAlign="middle" gap="xs" flex>
            <Button type="button" emphasis="secondary" action={actions.close}>
              Cancel
            </Button>
            <Spacer flex />
            <Button
              type="button"
              tone="brand"
              icon={<LucideIcon icon={Download} name="download" />}
              action={actions.confirm}
              loading={downloading}
              disabled={downloading}
            >
              Download
            </Button>
          </Row>
        )
      }
    >
      {downloaded ? (
        <List gap="m">
          <ListInsetText>
            <Text flush id={descriptionId}>
              {downloaded.message}
            </Text>
          </ListInsetText>
          <List controlInsets="rbl">
            <TextField
              label="Passphrase"
              value={downloaded.passphrase}
              readOnly
              autocomplete="off"
              autocapitalize="off"
              autocorrect="off"
              spellcheck={false}
              rootAttributes={{ 'data-renewal-passphrase': '' }}
            />
          </List>
        </List>
      ) : (
        <List gap="m">
          <ListInsetText>
            <Text flush tone="quiet" id={descriptionId}>
              {description}
            </Text>
          </ListInsetText>
          {choice ? <List controlInsets={error ? 'rl' : 'rbl'}>{choice}</List> : null}
          {error ? (
            <ListInsetText sides="rbl">
              <Text flush tone="danger" role="alert">
                {error}
              </Text>
            </ListInsetText>
          ) : null}
        </List>
      )}
    </DialogSurface>
  );
}
