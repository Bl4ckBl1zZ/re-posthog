import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  ['llm-analytics', 'ai'],
  ['llm-observability', 'ai'],
  ['ai-observability', 'ai'],
  ['ai-observability/dashboard', 'ai'],
  ['ai-observability/traces', 'ai'],
  ['ai-observability/traces/:id', 'ai/traces/:id'],
  ['llm-analytics/traces', 'ai'],
  ['llm-analytics/traces/:id', 'ai/traces/:id'],
  ['ai-observability/prompts', 'ai/prompts'],
  ['ai-observability/prompts/:name', 'ai/prompts/:name'],
  ['llm-analytics/prompts', 'ai/prompts'],
  ['llm-analytics/prompts/:name', 'ai/prompts/:name'],
]
