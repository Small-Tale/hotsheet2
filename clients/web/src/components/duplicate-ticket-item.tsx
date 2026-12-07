import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { CopyX } from 'lucide';

export function DuplicateTicketItem({
  id,
  projectName,
  slug,
  title,
  accessibleLabel,
}: {
  id: string;
  projectName: string;
  slug: string;
  title: string;
  accessibleLabel: string;
}) {
  return (
    <ListItem
      action="open-duplicate-target"
      itemId={id}
      icon={<LucideIcon icon={CopyX} name="copy-x" />}
      label={`${projectName} · ${slug}`}
      description={title}
      accessibleLabel={accessibleLabel}
      multiline
    />
  );
}
