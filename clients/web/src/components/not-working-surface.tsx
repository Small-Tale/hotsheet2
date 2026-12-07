import { NotWorkingDialog } from './not-working-dialog';

type NotWorkingDialogProps = Parameters<typeof NotWorkingDialog>[0];

export function NotWorkingSurface(props: NotWorkingDialogProps) {
  return <NotWorkingDialog {...props} />;
}
