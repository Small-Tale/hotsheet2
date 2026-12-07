import { Badge } from '@kerfjs/ui/badge';

export function DisabledBadge() {
  return (
    <span data-state="disabled">
      <Badge tone="neutral" size="compact">
        Disabled
      </Badge>
    </span>
  );
}
