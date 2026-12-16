import { CatalogExample } from '@kerfjs/ui/catalog';

import { McpLaunchNoticeBanner } from '../components/mcp-launch-notice-banner';
import type { DemoModule } from './demo-module';

/** Both MCP launch notices setup reports (HS2-PN848F), as the shell shows them (HS2-CATASJ). */
export function McpLaunchNoticeBannerDemo() {
  return (
    <>
      <CatalogExample label="No Local MCP Layer">
        <McpLaunchNoticeBanner
          notice={{ kind: 'shared_mcp_without_local_layer', tool: 'Codex', path: '.codex/config.toml' }}
        />
      </CatalogExample>
      <CatalogExample label="Local Override Skipped">
        <McpLaunchNoticeBanner
          notice={{
            kind: 'mcp_local_override_skipped',
            tool: 'Claude Code',
            path: '.mcp.json',
            localPath: '~/.claude.json',
            reason: 'its local scope already defines a same-named server',
          }}
        />
      </CatalogExample>
    </>
  );
}

/** The catalog entry this file renders (HS2-CATASJ). */
export const demoModule: DemoModule = {
  entries: {
    'mcp-launch-notice-banner': { catalogExamples: true, Demo: McpLaunchNoticeBannerDemo },
  },
};
