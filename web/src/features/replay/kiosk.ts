import type { PropertyFilter } from '@/components/property-filter'

import type { Filters } from './filters'
import type { KioskSearch } from './routes'

/** The filters of the list that say the same as the form of the kiosk. */
export function kioskFilters({ page, from = '-30d', min = 5, flag, variant }: KioskSearch): Filters {
  const properties: PropertyFilter[] = []
  if (page !== undefined) properties.push({ type: 'event', key: '$current_url', operator: 'icontains', value: page })
  if (flag !== undefined && variant !== undefined) {
    properties.push({ type: 'event', key: `$feature/${flag}`, operator: 'exact', value: [variant] })
  }
  return { from, min, active: true, ...(properties.length > 0 && { properties }) }
}
