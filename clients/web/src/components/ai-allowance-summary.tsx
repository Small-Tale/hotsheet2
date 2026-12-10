import { ContentItem } from '@kerfjs/ui/content-item';
import { List } from '@kerfjs/ui/list';
import { ListInsetText } from '@kerfjs/ui/list-inset-text';
import { ProgressBar } from '@kerfjs/ui/progress-bar';
import { Row } from '@kerfjs/ui/row';
import { Text } from '@kerfjs/ui/text';

import { type AllowanceProviderView, unsupportedFooter } from '../provider-allowances';
import { StableValue } from './stable-value';

/** HS2-Q41CVA: the widest percent a window shows, so every bar ends at the same place whatever its value. */
const PERCENT_TEMPLATE = '100% left';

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
 * header. Each provider account is its own framed card (HS2-SV0JQ9), led by a strong line. Each
 * allowance window is a compact Kerf ProgressBar, named by its window and reset, with the percent left
 * beside it at one fixed width so every bar ends at the same place whatever its value; under it, one
 * row names the window and, right-aligned and quiet, its reset (HS2-Q41CVA). A reading without a
 * percent (unavailable, not reported, or a credit balance) is a quiet value on the line. Providers
 * that do not support usage reading get no card; one quiet footer under the cards lists them
 * (HS2-1QZ8BK).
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
    <List gap="xs" rootAttributes={{ 'data-ai-allowance-summary': '' }}>
      {providers.map((provider) => (
        // HS2-SV0JQ9: each provider account is its own framed card, like each drive under Storage. HS2-MW1QXE:
        // the card owns the text inset, so its rows add none and share the Storage cards' text edges.
        <ContentItem
          frame="framed"
          ariaLabel={provider.name}
          rootAttributes={{ 'data-allowance-provider': provider.key }}
        >
          <List gap="xs">
            <Row
              hAlign="full"
              gap="xs"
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
              <List
                gap="none"
                rootAttributes={{
                  'data-allowance-window': window.key,
                  'data-allowance-stale': window.stale ? 'true' : undefined,
                }}
              >
                <Row gap="none" vAlign="middle">
                  <List flex rootAttributes={{ 'data-allowance-track': '' }}>
                    <ProgressBar
                      ariaLabel={window.label}
                      value={window.percent}
                      max={100}
                      valueText={window.valueText}
                      size="compact"
                      tone={window.tone}
                    />
                  </List>
                  <span data-allowance-value="">
                    <StableValue value={window.valueText} template={PERCENT_TEMPLATE} />
                  </span>
                </Row>
                <Row hAlign={window.name ? 'full' : 'right'} gap="xs">
                  {window.name ? (
                    <Text variant="span" size="compact" rootAttributes={{ 'data-allowance-name': '' }}>
                      {window.name}
                    </Text>
                  ) : null}
                  {window.when ? (
                    <Text variant="span" size="compact" tone="quiet" rootAttributes={{ 'data-allowance-when': '' }}>
                      {window.when}
                    </Text>
                  ) : null}
                </Row>
              </List>
            ))}
          </List>
        </ContentItem>
      ))}
      {footer ? (
        <ListInsetText sides="rl" rootAttributes={{ 'data-allowance-unsupported': '' }}>
          <Text variant="span" size="compact" tone="quiet">
            {footer}
          </Text>
        </ListInsetText>
      ) : null}
    </List>
  );
}
