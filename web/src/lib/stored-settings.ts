import type { PropertyFilter } from '@/components/property-filter'

export type Fields = Record<string, unknown>
export const isFields = (value: unknown): value is Fields => typeof value === 'object' && value !== null && !Array.isArray(value)
export const isText = (value: unknown): value is string => typeof value === 'string' && value !== ''

/**
 * Reads stored settings of a widget or a filter, which come from PostHog and maybe from a newer one. What
 * is not understood is noted and never left out in silence: a list without one of its filters
 * would show the wrong things.
 */
export class Reader {
  readonly unknown: string[] = []
  private readonly left: Map<string, unknown>

  constructor(
    settings: unknown,
    private readonly prefix = '',
  ) {
    this.left = new Map(Object.entries(isFields(settings) ? settings : {}).filter(([, value]) => value !== null && value !== undefined))
  }

  note(name: string) {
    this.unknown.push(this.prefix + name)
  }

  take(key: string): unknown {
    const value = this.left.get(key)
    this.left.delete(key)
    return value
  }

  /** `undefined` if it is not set or not understood. */
  as<T>(key: string, read: (value: unknown) => T | undefined): T | undefined {
    const value = this.take(key)
    if (value === undefined) return undefined
    const found = read(value)
    if (found === undefined) this.note(key)
    return found
  }

  text = (key: string) => this.as(key, (value) => (isText(value) ? value : undefined))
  flag = (key: string) => this.as(key, (value) => (typeof value === 'boolean' ? value : undefined))
  oneOf = <T extends string>(key: string, all: readonly T[]) => this.as(key, (value) => all.find((item) => item === value))
  texts = (key: string) => this.as(key, (value) => (Array.isArray(value) && value.every(isText) ? value : undefined)) ?? []
  /** `most` is that of PostHog, but no more than one page of ours. */
  limit = (usual: number, most: number) =>
    this.as('limit', (value) => (typeof value === 'number' && Number.isInteger(value) && value >= 1 ? Math.min(value, most) : undefined)) ?? usual

  isDescending() {
    return this.oneOf('orderDirection', ['ASC', 'DESC']) !== 'ASC'
  }

  /** PostHog has only the start of the time, and it never uses that of the dashboard. */
  dateFrom(usual: string): string {
    const range = this.as('dateRange', (value) => (isFields(value) ? value : undefined))
    if (!range) return usual
    const inside = new Reader(range, 'dateRange.')
    const from = inside.as('date_from', (value) => (isText(value) && (value === 'all' || /^-\d{1,4}[Mhdwmqy]$/.test(value)) ? value : undefined))
    this.unknown.push(...inside.rest())
    return from ?? usual
  }

  /** Conditions on properties of events, by the id of the filter that made them. */
  widgetFilters(): PropertyFilter[] {
    const filters = this.as('widgetFilters', (value) => (isFields(value) ? Object.values(value) : undefined)) ?? []
    return filters.flatMap((filter) => {
      if (!isFields(filter) || !isText(filter.propertyName) || !isText(filter.operator)) {
        this.note('widgetFilters')
        return []
      }
      const { propertyName: key, operator, value } = filter
      const values = value === null || value === undefined ? undefined : Array.isArray(value) ? value : [value]
      return [{ type: 'event', key, operator, ...(values && { value: values }) } as PropertyFilter]
    })
  }

  /** Everything that nobody has asked for, together with what was not understood. */
  rest(): string[] {
    for (const key of this.left.keys()) this.note(key)
    this.left.clear()
    return this.unknown
  }
}

export interface Settings<T> {
  value: T
  /** Names of settings that this server cannot apply. */
  unknown: string[]
}
export const done = <T>(reader: Reader, value: T): Settings<T> => ({ value, unknown: reader.rest() })
