import { BotMessageSquare, Cable, MessageSquareCode } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Analyse',
  order: 35,
  items: [
    {
      label: 'AI observability',
      to: '/project/$teamId/ai',
      icon: BotMessageSquare,
      keywords: 'llm traces generations cost tokens models openai anthropic',
    },
  ],
  commands: [
    { label: 'AI prompts', to: '/project/$teamId/ai/prompts', icon: MessageSquareCode, keywords: 'llm versions' },
    { label: 'Connect an assistant (MCP)', to: '/project/$teamId/ai/mcp', icon: Cable, keywords: 'claude cursor agent' },
  ],
}
