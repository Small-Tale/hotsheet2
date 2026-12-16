import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Unplug } from 'lucide';

import { PROJECT_LIFECYCLE_ACTIONS } from '../interaction-attrs/project-lifecycle';
import { type McpLaunchNotice, mcpLaunchNoticeKey, mcpLaunchNoticeMessage } from '../mcp-launch-notices';
import { ShellBanner } from './shell-banner';

/**
 * An AI tool may not start Hot Sheet's MCP server when it is opened from the Dock or Finder
 * (HS2-PN848F): its shared MCP config holds only the portable `hotsheet-mcp --project .` entry.
 * Setup reports this on every refresh; the shell shows it until it is dismissed once for the
 * project (HS2-CATASJ), in the CLI's wording, with every other application banner's inset
 * (HS2-YCB15Z).
 */
export function McpLaunchNoticeBanner({ notice }: { notice: McpLaunchNotice }) {
  return (
    <ShellBanner
      component="mcp-launch-notice-banner"
      title={`${notice.tool} May Not Start Hot Sheet Outside a Shell`}
      detail={mcpLaunchNoticeMessage(notice)}
      tone="warning"
      actionPlacement="below"
      icon={<LucideIcon icon={Unplug} name="unplug" />}
      action={
        <button
          type="button"
          {...PROJECT_LIFECYCLE_ACTIONS.dismissMcpLaunchNotice.attrs}
          data-notice={mcpLaunchNoticeKey(notice)}
        >
          Dismiss
        </button>
      }
    />
  );
}
