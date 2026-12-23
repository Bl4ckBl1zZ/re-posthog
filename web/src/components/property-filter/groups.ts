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

/** Any stored form as groups. An empty list has no group. */
export function toGroups(properties: readonly PropertyFilter[] | FilterGroups | null | undefined): FilterGroups {
  if (!properties) return { type: 'AND', values: [] }
  if ('type' in properties) return properties
  return { type: 'AND', values: properties.length === 0 ? [] : [{ type: 'AND', values: [...properties] }] }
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
