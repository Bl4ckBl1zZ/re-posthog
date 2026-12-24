import type { InsightQuery, UsualEvent } from './query'
import { newQuery } from './query'

/** Forms of trends that a new insight can start with, by their place in the menu. */
export const PRESETS = ['BoldNumber', 'ActionsTable', 'ActionsPie', 'WorldMap'] as const

/** A new insight of a kind, or trends in one of these forms, which count people. */
export function presetQuery(display: string | undefined, withoutTests: boolean, event: UsualEvent): InsightQuery | null {
  if (!PRESETS.some((preset) => preset === display)) return null
  const query = newQuery('TrendsQuery', withoutTests, event)
  const breakdownFilter = {
    ActionsPie: { breakdown: '$device_type', breakdown_type: 'event' as const },
    WorldMap: { breakdown: '$geoip_country_code', breakdown_type: 'person' as const },
  }[display as string]
  return {
    ...query,
    series: (query.series ?? []).map((node) => ({ ...node, math: 'dau' })) as NonNullable<InsightQuery['series']>,
    trendsFilter: { display },
    ...(breakdownFilter && { breakdownFilter }),
  }
}
