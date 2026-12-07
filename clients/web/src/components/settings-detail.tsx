import { Text, type TextContent } from '@kerfjs/ui/text';

/** One quiet, wrapping secondary line of a source or account (HS2-8JY7J2). */
export function Detail({ children }: { children: TextContent }) {
  return (
    <Text variant="span" tone="quiet" size="compact" wrap="anywhere">
      {children}
    </Text>
  );
}
