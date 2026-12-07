import { Badge } from '@kerfjs/ui/badge';

/**
 * The solid neutral "Blocked" marker beside a ticket's status. Kerf's `Badge` is the root; its
 * identity is the `data-blocked-badge` root attribute (HS2-PQHN1J), so there is no wrapper.
 */
export function BlockedBadge({ compact = false }: { compact?: boolean }) {
  return (
    <Badge appearance="solid" size={compact ? 'compact' : 'default'} rootAttributes={{ 'data-blocked-badge': 'true' }}>
      Blocked
    </Badge>
  );
}
