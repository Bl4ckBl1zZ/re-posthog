import { WithIcon } from '@/components/value-icon'

import { pictureOf, showValue } from './breakdowns'

/** A value of a breakdown as people read it, with a flag or a logo if it has one. */
export function ValueName({ breakdown, value }: { breakdown: string; value: unknown }) {
  const picture = pictureOf(breakdown, value)
  return (
    <WithIcon kind={picture?.kind} value={picture?.value}>
      {showValue(breakdown, value)}
    </WithIcon>
  )
}
