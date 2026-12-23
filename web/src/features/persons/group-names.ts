import type { GroupType } from '@/components/property-filter/api'

import type { Group } from './api'

export function groupName({ group_properties: properties, group_key: key }: Group): string {
  const { name } = properties
  return typeof name === 'string' && name !== '' ? name : key
}

export const singularOf = (type: GroupType) => type.name_singular ?? type.group_type
export const pluralOf = (type: GroupType) => type.name_plural ?? type.group_type
