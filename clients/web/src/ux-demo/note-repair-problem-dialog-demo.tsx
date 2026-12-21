import { AIConversationDemo, aiConversationScenario, resetAIConversationDemo } from './ai-conversation-demo';
import type { DemoModule } from './demo-module';

/** Reuse the actual conversation demo and its shared wiring for the approved prompt. */
export const demoModule: DemoModule = {
  entries: {
    'note-repair-problem-dialog': {
      catalogExamples: true,
      Demo: AIConversationDemo,
      reset: (root) => {
        resetAIConversationDemo(root);
        aiConversationScenario.value = 'repair-problem-design';
      },
    },
  },
};
