import { isComplete, type PropertyFilter } from './filter'

type Join = 'AND' | 'OR'

export interface FilterGroup {
  type: Join
  values: (PropertyFilter | FilterGroup)[]
}

/** The `properties` of a query: groups of conditions. Older ones have a plain list, which means AND. */
export interface FilterGroups {
  type: Join
  values: FilterGroup[]
}

export const isGroup = (value: PropertyFilter | FilterGroup): value is FilterGroup => 'values' in value

/** What can be in `properties` of a stored query, also when it was not written by this app. */
type StoredGroups = { type?: Join; values?: readonly (PropertyFilter | FilterGroup)[] }

/** Any stored form as groups. Nothing gives no group. */
export function toGroups(properties: readonly PropertyFilter[] | StoredGroups | null | undefined): FilterGroups {
  if (!properties) return { type: 'AND', values: [] }
  const { type = 'AND', values = [] } = 'length' in properties ? { values: properties } : properties
  // Conditions beside the groups become a group of their own, joined in the same way.
  const loose = values.filter((value): value is PropertyFilter => !isGroup(value))
  const groups = values.filter(isGroup)
  return { type, values: loose.length === 0 ? groups : [{ type, values: loose }, ...groups] }
}

function cleanGroup(group: FilterGroup): FilterGroup | null {
  const values = group.values
    .map((value) => (isGroup(value) ? cleanGroup(value) : isComplete(value) ? value : null))
    .filter((value) => value !== null)
  return values.length === 0 ? null : { ...group, values }
}

/** Only what is finished, for sending. `undefined` when nothing is left. */
export function completeGroups(groups: FilterGroups): FilterGroups | undefined {
  const values = groups.values.map(cleanGroup).filter((value) => value !== null)
  return values.length === 0 ? undefined : { ...groups, values }
}
