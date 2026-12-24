import type { ReactNode } from 'react'

import { type BreakdownFilter, breakdownsOf } from '@/components/series/breakdown'
import { iconKindOf, WithIcon } from '@/components/value-icon'

/** Gives the pictures for a value of this breakdown, such as flags. Null if its properties have none. */
export function breakdownIcons(filter: BreakdownFilter | null | undefined): ((value: unknown) => ReactNode) | null {
  const kinds = breakdownsOf(filter ?? {}).map(({ property }) => iconKindOf(property))
  if (kinds.every((kind) => kind === null)) return null
  return (value) =>
    [value].flat().map((part, index) =>
      kinds[index] ? (
        <WithIcon key={index} kind={kinds[index]} value={part}>
          {null}
        </WithIcon>
      ) : null,
    )
}
