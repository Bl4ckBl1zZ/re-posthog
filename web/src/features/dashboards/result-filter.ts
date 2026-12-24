import type { PropertyFilter } from '@/components/property-filter'

/** One result that the whole dashboard is filtered by. It is in the address, and never saved. */
export interface ResultFilter {
  /** The tile it was picked in, which stays as it is. */
  tile: number
  title: string
  properties: PropertyFilter[]
}

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value)
export const isResultFilter = (value: unknown): value is ResultFilter =>
  isObject(value) &&
  typeof value.tile === 'number' &&
  typeof value.title === 'string' &&
  Array.isArray(value.properties) &&
  value.properties.every((item) => isObject(item) && typeof item.key === 'string' && typeof item.type === 'string')
