import { ContentItem } from '@kerfjs/ui/content-item';
import { List } from '@kerfjs/ui/list';
import { ProgressBar } from '@kerfjs/ui/progress-bar';
import { Row } from '@kerfjs/ui/row';
import { Text } from '@kerfjs/ui/text';

import { type AllowanceProviderView, unsupportedFooter } from '../provider-allowances';

export interface AiAllowanceSummaryProps {
  /** One row per provider account; `undefined` before the first reading. */
  providers?: readonly AllowanceProviderView[];
  /** The last read failed; any earlier providers stay shown. */
  error?: string;
  /** Providers that do not support usage reading: one footer names them all (HS2-1QZ8BK). */
  unsupported?: readonly string[];
}

/**
 * HS2-DWH09K: how much of each AI provider's allowance is left, on the Host Stats page under its own
 * header. Each provider is a strong line; each allowance window is a compact Kerf ProgressBar whose
 * label names the window and its reset and whose value is the percent left. A reading without a
 * percent (unavailable, not reported, or a credit balance) is a quiet value on the line. Providers
 * that do not support usage reading get no line; one quiet footer lists them (HS2-1QZ8BK).
 */
export function AiAllowanceSummary({ providers, error, unsupported }: AiAllowanceSummaryProps) {
  const footer = unsupportedFooter(unsupported);
  if (!providers || (providers.length === 0 && !footer))
    return (
      <ContentItem frame="framed" ariaLabel="AI allowances" rootAttributes={{ 'data-ai-allowance-summary': 'empty' }}>
        <Text variant="span" size="compact" tone="quiet">
          {error ? 'AI allowances unavailable' : providers ? 'No AI allowance readings' : 'Reading AI allowances'}
        </Text>
      </ContentItem>
    );
  return (
    <ContentItem frame="framed" ariaLabel="AI allowances" rootAttributes={{ 'data-ai-allowance-summary': '' }}>
      <List gap="xs">
        {providers.map((provider) => (
          <List gap="none" rootAttributes={{ 'data-allowance-provider': provider.key }}>
            <Row
              hAlign="full"
              gap="xs"
              controlInsets="rl"
              ariaLabel={provider.detail ? `${provider.name}: ${provider.detail}` : undefined}
            >
              <Text variant="span" weight="strong">
                {provider.name}
              </Text>
              {provider.detail ? (
                <Text variant="span" size="compact" tone="quiet" wrap="nowrap">
                  {provider.detail}
                </Text>
              ) : null}
            </Row>
            {provider.windows.map((window) => (
              <ProgressBar
                label={window.label}
                value={window.percent}
                max={100}
                valueText={window.valueText}
                showValue
                size="compact"
                tone={window.tone}
                rootAttributes={{
                  'data-allowance-window': window.key,
                  'data-allowance-stale': window.stale ? 'true' : undefined,
                }}
              />
            ))}
          </List>
        ))}
        {footer ? (
          <Row controlInsets="rl" rootAttributes={{ 'data-allowance-unsupported': '' }}>
            <Text variant="span" size="compact" tone="quiet">
              {footer}
            </Text>
          </Row>
        ) : null}
      </List>
    </ContentItem>
  );
}
