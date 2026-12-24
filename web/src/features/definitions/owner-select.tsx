import { useQuery } from '@tanstack/react-query'

import { useCurrentProject } from '@/app/session'
import { Combobox } from '@/components/combobox'
import { displayName } from '@/features/auth/api'
import { membersQuery } from '@/features/settings/api'

import { type Author, authorName } from './api'

const NOBODY = 'none'

interface OwnerSelectProps {
  /** Id of a member. */
  value: number | null
  /** Who it is now, also if they have left. */
  current: Author | null
  onChange: (value: number | null) => void
}

/** One of the members of the organisation, or nobody. */
export function OwnerSelect({ value, current, onChange }: OwnerSelectProps) {
  const { organization } = useCurrentProject()
  const members = useQuery(membersQuery(organization.id))
  const people = (members.data ?? []).map(({ user_id: id, user }) => ({ value: String(id), label: displayName(user), description: user.email }))
  return (
    <Combobox
      aria-label="Owner"
      placeholder="No owner"
      searchPlaceholder="Search members"
      options={[{ value: NOBODY, label: 'No owner' }, ...people]}
      value={value === null ? NOBODY : String(value)}
      {...(current && current.id === value && { valueLabel: authorName(current) })}
      onChange={(next) => onChange(next === NOBODY ? null : Number(next))}
      loading={members.isPending}
      {...(members.error && { empty: members.error.message })}
    />
  )
}
