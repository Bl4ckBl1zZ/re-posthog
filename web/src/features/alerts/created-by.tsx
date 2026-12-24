import { useQuery } from '@tanstack/react-query'
import { Search } from 'lucide-react'
import type { ReactNode } from 'react'

import { useCurrentProject } from '@/app/session'
import { Combobox } from '@/components/combobox'
import { TextField } from '@/components/field'
import { membersQuery } from '@/features/settings/api'

const ANY = ''

/** Filters a list by the person who made its entries. */
export function CreatedBy({ value, onChange }: { value: string | undefined; onChange: (uuid: string | undefined) => void }) {
  const { organization } = useCurrentProject()
  const members = useQuery(membersQuery(organization.id))
  return (
    <div className="flex items-center gap-2">
      <span className="whitespace-nowrap">Created by:</span>
      <Combobox
        inline
        aria-label="Created by"
        options={[
          { value: ANY, label: 'Any user' },
          ...(members.data ?? []).map(({ user: { uuid, name, email } }) => ({ value: uuid, label: name || email, description: email })),
        ]}
        value={value ?? ANY}
        onChange={(uuid) => onChange(uuid === ANY ? undefined : uuid)}
        loading={members.isPending}
        searchPlaceholder="Search members…"
      />
    </div>
  )
}

/** Search at the left, filters at the right, as above all lists of messages. */
export function ListFilters({ search, onSearch, placeholder, children }: {
  search: string
  onSearch: (search: string | undefined) => void
  placeholder: string
  children: ReactNode
}) {
  return (
    <div className="mb-4 flex flex-wrap items-center justify-between gap-2">
      <div className="relative w-64 max-w-full">
        <TextField
          hideLabel
          type="search"
          label={placeholder}
          placeholder={placeholder}
          value={search}
          onValueChange={(next) => onSearch(next === '' ? undefined : next)}
        />
        {search === '' && <Search size={14} aria-hidden className="pointer-events-none absolute top-2.25 right-2.5 text-muted" />}
      </div>
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2">{children}</div>
    </div>
  )
}
