import { BotMessageSquare, Cable, MessageSquareCode } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Observe',
  order: 30,
  items: [
    {
      label: 'AI observability',
      to: '/project/$teamId/ai',
      icon: BotMessageSquare,
      keywords: 'llm traces generations cost tokens models openai anthropic sessions tools',
    },
    {
      label: 'Prompts',
      to: '/project/$teamId/ai/prompts',
      icon: MessageSquareCode,
      keywords: 'ai llm versions labels',
    },
  ],
  commands: [{ label: 'Connect an assistant (MCP)', to: '/project/$teamId/ai/mcp', icon: Cable, keywords: 'claude cursor agent' }],
}
