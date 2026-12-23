import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchFlag, searchNumber, searchOneOf, searchText } from '@/lib/search'

export const VIEWS = ['overview', 'traces', 'generations', 'sessions', 'users', 'errors', 'tools', 'feedback'] as const
export type View = (typeof VIEWS)[number]

interface ListSearch {
  view?: View | undefined
  from?: string | undefined
  to?: string | undefined
  model?: string | undefined
  user?: string | undefined
  /** What the project says if it is missing. */
  without_tests?: boolean | undefined
  errors?: boolean | undefined
  search?: string | undefined
  sort?: 'started' | 'cost' | 'latency' | 'tokens' | undefined
}

const main = createRoute({
  getParentRoute: () => projectRoute,
  path: 'ai',
  component: lazyRouteComponent(() => import('./ai-page'), 'AiPage'),
  validateSearch: (search: Record<string, unknown>): ListSearch => ({
    view: searchOneOf(search.view, VIEWS),
    from: searchText(search.from),
    to: searchText(search.to),
    model: searchText(search.model),
    user: searchText(search.user),
    without_tests: searchFlag(search.without_tests),
    errors: searchFlag(search.errors),
    search: searchText(search.search),
    sort: searchOneOf(search.sort, ['started', 'cost', 'latency', 'tokens']),
  }),
})

const trace = createRoute({
  getParentRoute: () => projectRoute,
  path: 'ai/traces/$traceId',
  component: lazyRouteComponent(() => import('./trace-page'), 'TracePage'),
  validateSearch: (search: Record<string, unknown>): { event?: string | undefined } => ({ event: searchText(search.event) }),
})

const prompts = createRoute({
  getParentRoute: () => projectRoute,
  path: 'ai/prompts',
  component: lazyRouteComponent(() => import('./prompts-page'), 'PromptsPage'),
})

const prompt = createRoute({
  getParentRoute: () => projectRoute,
  path: 'ai/prompts/$name',
  component: lazyRouteComponent(() => import('./prompt-page'), 'PromptPage'),
  validateSearch: (search: Record<string, unknown>): { version?: number | undefined } => ({ version: searchNumber(search.version) }),
})

const mcp = createRoute({
  getParentRoute: () => projectRoute,
  path: 'ai/mcp',
  component: lazyRouteComponent(() => import('./mcp-page'), 'McpPage'),
})

export const routes = [main, trace, prompts, prompt, mcp] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    ai: typeof routes
  }
}
