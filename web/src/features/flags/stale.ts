import type { FeatureFlag } from './api'
import { variantsOf } from './model'

/** Why a flag counts as stale, in the words of its page. */
export function staleReason(flag: FeatureFlag): string {
  const open = (flag.filters?.groups ?? []).find(({ properties, rollout_percentage: share }) => properties.length === 0 && (share ?? 100) >= 100)
  const full = open?.variant ?? variantsOf(flag.filters).find(({ rollout_percentage: share }) => share === 100)?.key
  const result = full ? `gets the variant “${full}”` : 'gets it'
  return `It is enabled for over 30 days, and everybody ${result}. Code that asks for it can take that as given.`
}
