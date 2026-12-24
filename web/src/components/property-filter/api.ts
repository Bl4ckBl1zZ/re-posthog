import { keepPreviousData, useQuery } from '@tanstack/react-query'

import { api, unwrap } from '@/api/client'
import { type Page, projectPath, request } from '@/api/request'
import type { components } from '@/api/schema'

import type { FilterType } from './filter'
import type { PropertyKind } from './operators'

export interface PropertyDefinition {
  id: string
  name: string
  property_type: PropertyKind | null
}

export type GroupType = components['schemas']['GroupType']

interface Named {
  id: number
  name: string
}
interface FlagSummary {
  id: number
  key: string
}

const MINUTE = 60_000
const CHOICES = 50

export function useGroupTypes(teamId: number) {
  return useQuery({
    queryKey: ['group-types', teamId],
    queryFn: ({ signal }) =>
      unwrap(api.GET('/api/projects/{team_id}/groups_types', { params: { path: { team_id: teamId } }, signal })),
    staleTime: 5 * MINUTE,
  })
}

/** Properties whose name contains `search`, the most used first. */
export function usePropertyDefinitions(
  teamId: number,
  type: 'event' | 'person' | 'session' | 'group',
  search: string,
  groupTypeIndex: number | null = null,
  enabled = true,
) {
  return useQuery({
    queryKey: ['property-definitions', teamId, type, groupTypeIndex, search],
    queryFn: ({ signal }) =>
      request<Page<PropertyDefinition>>('GET', projectPath(teamId, 'property_definitions/'), {
        query: { type, search, group_type_index: groupTypeIndex, limit: CHOICES, exclude_hidden: true },
        signal,
      }),
    select: (page) => page.results,
    placeholderData: keepPreviousData,
    staleTime: MINUTE,
    enabled,
  })
}

const VALUE_PATHS: Partial<Record<FilterType, string>> = {
  event: 'events/values/',
  feature: 'events/values/',
  event_metadata: 'events/values/',
  element: 'events/values/',
  person: 'persons/values/',
  group: 'groups/property_values/',
}
/** The only part of a clicked element whose values the server can list, and its name there. */
const ELEMENT_VALUES: Record<string, string> = { text: '$el_text' }
/** Every event has another time, so a list of them helps nobody. */
export const hasValues = (type: FilterType, key: string) =>
  type === 'element' ? key in ELEMENT_VALUES : type === 'event_metadata' ? key === 'distinct_id' : type in VALUE_PATHS

/** Values that were seen for a property, to pick from while typing. */
export function usePropertyValues(
  teamId: number,
  { type, key, groupTypeIndex }: { type: FilterType; key: string; groupTypeIndex: number | null },
  search: string,
  enabled: boolean,
  /** Only values that these events had. */
  eventNames: readonly string[] = [],
) {
  const isOfEvent = type === 'event' || type === 'feature'
  const events = type === 'element' ? ['$autocapture'] : isOfEvent ? eventNames : []
  return useQuery({
    queryKey: ['property-values', teamId, type, groupTypeIndex, key, search, events],
    queryFn: ({ signal }) =>
      request<{ results: { name: string | number | boolean | null }[] }>(
        'GET',
        projectPath(teamId, VALUE_PATHS[type]),
        {
          query: {
            key: type === 'element' ? ELEMENT_VALUES[key] : key,
            value: search,
            group_type_index: groupTypeIndex,
            event_names: events.length > 0 ? JSON.stringify(events) : null,
          },
          signal,
        },
      ),
    select: ({ results }) => results.map(({ name }) => String(name)),
    placeholderData: keepPreviousData,
    staleTime: MINUTE,
    enabled: enabled && hasValues(type, key) && key !== '',
  })
}

export function useCohortChoices(teamId: number, search: string, enabled = true) {
  return useQuery({
    queryKey: ['cohort-choices', teamId, search],
    queryFn: ({ signal }) =>
      request<Page<Named>>('GET', projectPath(teamId, 'cohorts/'), { query: { search, limit: CHOICES }, signal }),
    select: (page) => page.results,
    placeholderData: keepPreviousData,
    staleTime: MINUTE,
    enabled,
  })
}

export function useFlagChoices(teamId: number, search: string, enabled = true) {
  return useQuery({
    queryKey: ['flag-choices', teamId, search],
    queryFn: ({ signal }) =>
      request<Page<FlagSummary>>('GET', projectPath(teamId, 'feature_flags/'), {
        query: { search, limit: CHOICES },
        signal,
      }),
    select: (page) => page.results,
    placeholderData: keepPreviousData,
    staleTime: MINUTE,
    enabled,
  })
}
