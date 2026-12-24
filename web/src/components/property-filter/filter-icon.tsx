import type { ReactNode } from 'react'

import { iconKindOf, ValueIcon } from '../value-icon'
import { isEditable, operatorOf, type PropertyFilter } from './filter'

/** The flags or logos of the values that a condition asks for, at most three. Null if it has none. */
export function filterIcon(filter: PropertyFilter, size = 14): ReactNode {
  if (!isEditable(filter) || filter.type === 'cohort' || filter.type === 'flag' || !['exact', 'is_not'].includes(operatorOf(filter))) return null
  const kind = iconKindOf(filter.key)
  const values = [filter.value].flat().filter((value) => typeof value === 'string' && value !== '')
  if (!kind || values.length === 0 || values.length > 3) return null
  return (
    <span className="inline-flex shrink-0 gap-0.5">
      {values.map((value) => (
        <ValueIcon key={String(value)} kind={kind} value={value} size={size} />
      ))}
    </span>
  )
}
