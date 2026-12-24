import { displayName } from '@/features/auth/api'
import { cx } from '@/lib/cx'
import { initials } from '@/lib/initials'

import type { Person } from './api'

const SIZES = { sm: 'size-5 text-[0.625rem]', md: 'size-6 text-xs', lg: 'size-8 text-sm' }

/** The picture of a person, or their initials. The name stands next to it, so it is hidden from screen readers. */
export function Avatar({ person, size = 'md' }: { person: Person | null; size?: keyof typeof SIZES }) {
  const shape = cx(SIZES[size], 'shrink-0 rounded-full')
  if (person?.picture) {
    return <img src={`/api/users/${person.uuid}/picture/?v=${person.picture}`} alt="" className={cx(shape, 'object-cover')} />
  }
  return (
    <span aria-hidden className={cx(shape, 'inline-flex items-center justify-center bg-accent-soft font-medium text-accent select-none')}>
      {person ? initials(displayName(person)) : '–'}
    </span>
  )
}
