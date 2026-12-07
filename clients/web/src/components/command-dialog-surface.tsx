import { CommandRunDialog } from './command-run-dialog';

type CommandRunDialogProps = Parameters<typeof CommandRunDialog>[0];

export function CommandDialogSurface(props: CommandRunDialogProps) {
  return <CommandRunDialog {...props} />;
}
