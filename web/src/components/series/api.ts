import { keepPreviousData, useQuery } from '@tanstack/react-query'

import { type Page, projectPath, request } from '@/api/request'

export interface EventDefinition {
  id: string
  name: string
}
export interface ActionSummary {
  id: number
  name: string
}

const useChoices = <T>(teamId: number, path: 'event_definitions/' | 'actions/', search: string, enabled = true) =>
  useQuery({
    queryKey: ['choices', teamId, path, search],
    queryFn: ({ signal }) => request<Page<T>>('GET', projectPath(teamId, path), { query: { search, limit: 50, exclude_hidden: path === 'event_definitions/' || null }, signal }),
    select: (page) => page.results,
    placeholderData: keepPreviousData,
    staleTime: 60_000,
    enabled,
  })

/** Events whose name contains `search`, the most used first. */
export const useEventChoices = (teamId: number, search: string) =>
  useChoices<EventDefinition>(teamId, 'event_definitions/', search)

export const useActionChoices = (teamId: number, search: string, enabled = true) =>
  useChoices<ActionSummary>(teamId, 'actions/', search, enabled)
