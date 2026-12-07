import { AIConversation } from './ai-conversation';

type AIConversationProps = Parameters<typeof AIConversation>[0];

export function AIConversationSurface({ conversation }: { conversation?: AIConversationProps }) {
  return conversation ? <AIConversation {...conversation} /> : null;
}
