import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import type { PropertyFilter } from '@/components/property-filter'
import { searchFlag, searchJson, searchNumber, searchOneOf, searchText } from '@/lib/search'

export const VIEWS = ['overview', 'traces', 'generations', 'sessions', 'users', 'errors', 'tools', 'feedback'] as const
export type View = (typeof VIEWS)[number]

export interface ListSearch {
  view?: View | undefined
  from?: string | undefined
  to?: string | undefined
  filters?: PropertyFilter[] | undefined
  model?: string | undefined
  user?: string | undefined
  /** As the list of errors writes it. */
  error?: string | undefined
  tool?: string | undefined
  /** What the project says if it is missing. */
  without_tests?: boolean | undefined
  errors?: boolean | undefined
  search?: string | undefined
  /** A column of the list. The usual one of the list if it has no such column. */
  sort?: string | undefined
  asc?: boolean | undefined
  /** The one that is open in the tab "Sessions". */
  session?: string | undefined
  /** The trace that is open next to a list, and the step in it. */
  trace?: string | undefined
  event?: string | undefined
}

/** How a trace is shown. */
export const SHOWS = ['spans', 'thread', 'timeline', 'feedback'] as const
export type Show = (typeof SHOWS)[number]

const isFilters = (value: unknown): value is PropertyFilter[] =>
  Array.isArray(value) &&
  value.length > 0 &&
  value.every((filter: unknown) => typeof filter === 'object' && filter !== null && 'key' in filter && 'type' in filter)

export interface PromptsSearch {
  search?: string | undefined
  /** Id of the user who made the latest version. */
  by?: number | undefined
  archived?: boolean | undefined
}

export const PROMPT_TABS = ['overview', 'code', 'usage', 'history'] as const
export interface PromptSearch {
  version?: number | undefined
  tab?: (typeof PROMPT_TABS)[number] | undefined
  /** The other version, next to the one that is open. */
  compare?: number | undefined
}

const main = createRoute({
  getParentRoute: () => projectRoute,
  path: 'ai',
  component: lazyRouteComponent(() => import('./ai-page'), 'AiPage'),
  validateSearch: (search: Record<string, unknown>): ListSearch => ({
    view: searchOneOf(search.view, VIEWS),
    from: searchText(search.from),
    to: searchText(search.to),
    filters: searchJson(search.filters, isFilters),
    model: searchText(search.model),
    user: searchText(search.user),
    error: searchText(search.error),
    tool: searchText(search.tool),
    without_tests: searchFlag(search.without_tests),
    errors: searchFlag(search.errors),
    search: searchText(search.search),
    sort: searchText(search.sort),
    asc: searchFlag(search.asc),
    session: searchText(search.session),
    trace: searchText(search.trace),
    event: searchText(search.event),
  }),
})

const trace = createRoute({
  getParentRoute: () => projectRoute,
  path: 'ai/traces/$traceId',
  component: lazyRouteComponent(() => import('./trace-page'), 'TracePage'),
  validateSearch: (search: Record<string, unknown>): { event?: string | undefined; show?: Show | undefined } => ({
    event: searchText(search.event),
    show: searchOneOf(search.show, SHOWS),
  }),
})

const prompts = createRoute({
  getParentRoute: () => projectRoute,
  path: 'ai/prompts',
  component: lazyRouteComponent(() => import('./prompts-page'), 'PromptsPage'),
  validateSearch: (search: Record<string, unknown>): PromptsSearch => ({
    search: searchText(search.search),
    by: searchNumber(search.by),
    archived: searchFlag(search.archived),
  }),
})

const newPrompt = createRoute({
  getParentRoute: () => projectRoute,
  path: 'ai/prompts/new',
  component: lazyRouteComponent(() => import('./new-prompt-page'), 'NewPromptPage'),
})

const prompt = createRoute({
  getParentRoute: () => projectRoute,
  path: 'ai/prompts/$name',
  component: lazyRouteComponent(() => import('./prompt-page'), 'PromptPage'),
  validateSearch: (search: Record<string, unknown>): PromptSearch => ({
    version: searchNumber(search.version),
    tab: searchOneOf(search.tab, PROMPT_TABS),
    compare: searchNumber(search.compare),
  }),
})

const mcp = createRoute({
  getParentRoute: () => projectRoute,
  path: 'ai/mcp',
  component: lazyRouteComponent(() => import('./mcp-page'), 'McpPage'),
})

const missing = createRoute({
  getParentRoute: () => projectRoute,
  path: 'missing/$product',
  component: lazyRouteComponent(() => import('./missing-product-page'), 'MissingProductPage'),
})

export const routes = [main, trace, prompts, newPrompt, prompt, mcp, missing] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    ai: typeof routes
  }
}
