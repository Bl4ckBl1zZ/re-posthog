import type { ActivityFilters } from '@/features/discussion/api'
import { searchFlag, searchOneOf, searchText } from '@/lib/search'

/** The filters of the activity logs, as they stand in the address. Lists are separated by commas. */
export interface ActivitySearch {
  view?: 'organization' | undefined
  from?: string | undefined
  to?: string | undefined
  projects?: string | undefined
  user?: string | undefined
  scope?: string | undefined
  activity?: string | undefined
  system?: boolean | undefined
  items?: string | undefined
  field?: string | undefined
  search?: string | undefined
}

export const activitySearch = (search: Record<string, unknown>): ActivitySearch => ({
  view: searchOneOf(search.view, ['organization']),
  from: searchText(search.from),
  to: searchText(search.to),
  projects: searchText(search.projects),
  user: searchText(search.user),
  scope: searchText(search.scope),
  activity: searchText(search.activity),
  system: searchFlag(search.system),
  items: searchText(search.items),
  field: searchText(search.field),
  search: searchText(search.search),
})

/** `a,b` as a list. */
export const listIn = (text: string | undefined): string[] => text?.split(',').filter(Boolean) ?? []
/** Undefined takes the filter out of the address. */
export const toList = (values: readonly string[]): string | undefined => (values.length > 0 ? values.join(',') : undefined)

/** Filters below "More filters" that are set. */
export const countMore = ({ system, items, field, search }: ActivitySearch) => [system, items, field, search].filter((value) => value !== undefined).length

export const hasFilters = (search: ActivitySearch) => Object.entries(search).some(([key, value]) => key !== 'view' && value !== undefined)

/** What the server is asked for. `teamsOf` gives the environments of a project. */
export function toFilters(search: ActivitySearch, timezone: string, teamsOf: (project: string) => number[]): ActivityFilters {
  const isOrganization = search.view === 'organization'
  return {
    scope: search.scope,
    item_ids: search.items,
    user: search.user,
    is_system: search.system,
    activity: search.activity,
    field: search.field,
    search: search.search,
    date_from: search.from,
    date_to: search.to,
    timezone: search.from !== undefined || search.to !== undefined ? timezone : undefined,
    teams: isOrganization ? toList(listIn(search.projects).flatMap(teamsOf).map(String)) : undefined,
  }
}
