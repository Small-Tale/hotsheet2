import { Text } from '@kerfjs/ui/text';

/** A detected filesystem path shown as a compact code value inside the source ValueTable. */
export function SourcePath({ path }: { path: string }) {
  return (
    <Text variant="span" size="compact" wrap="anywhere">
      <code>{path}</code>
    </Text>
  );
}
