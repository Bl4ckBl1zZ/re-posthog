import { useQuery } from '@tanstack/react-query'

import { useCurrentProject } from '@/app/session'
import { Combobox } from '@/components/combobox'
import { displayName } from '@/features/auth/api'
import { membersQuery } from '@/features/settings/api'

const NOBODY = 'nobody'

interface AssigneeProps {
  /** Id of the user. */
  value: number | null
  onChange: (value: number | null) => void
  label?: string
  disabled?: boolean
  inline?: boolean
}

/** Who takes care of something. */
export function AssigneeSelect({ value, onChange, label = 'Assignee', disabled = false, inline = false }: AssigneeProps) {
  const { organization } = useCurrentProject()
  const members = useQuery(membersQuery(organization.id))
  const people = (members.data ?? []).map(({ user, user_id: id }) => ({ value: String(id), label: displayName(user), description: user.email }))
  return (
    <Combobox
      aria-label={label}
      inline={inline}
      disabled={disabled}
      options={[{ value: NOBODY, label: 'Unassigned' }, ...people]}
      value={value === null ? NOBODY : String(value)}
      {...(value !== null && { valueLabel: members.isPending ? 'Loading…' : 'Former member' })}
      onChange={(next) => onChange(next === NOBODY ? null : Number(next))}
    />
  )
}
