import { displayName } from '@/features/auth/api'
import { cx } from '@/lib/cx'

import type { Person } from './api'

const SIZES = { sm: 'size-5 text-[0.625rem]', md: 'size-6 text-xs', lg: 'size-8 text-sm' }

const initials = (name: string) => {
  const words = name.split(/[\s@._-]+/).filter(Boolean)
  return ((words[0]?.charAt(0) ?? '?') + (words.length > 1 ? (words[1]?.charAt(0) ?? '') : '')).toUpperCase()
}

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
