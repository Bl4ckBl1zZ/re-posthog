import { useQueries } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { ExternalLink, X } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { Input } from '@/components/field'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { PickBox } from '@/components/switch'
import { type Person, usePersons } from '@/features/persons/api'
import { useSettled } from '@/lib/use-settled'

import { amongQuery } from './api'

/** Names of the chosen persons, by uuid. */
export type Chosen = ReadonlyMap<string, string>

interface PersonPickerProps {
  chosen: Chosen
  onChange: (chosen: Chosen) => void
  /** A static cohort. Who is in it already cannot be chosen. */
  cohortId?: number
}

/** The server takes so many at once. */
export const MOST = 1000

/** The ids are part of an address, which must not get too long. What was asked for before stays as it is. */
const partsOf = (ids: readonly string[]) => Array.from({ length: Math.ceil(ids.length / 100) }, (_, part) => ids.slice(part * 100, (part + 1) * 100))

/** Finds persons and ticks them. They stay ticked while the search changes. */
export function PersonPicker({ chosen, onChange, cohortId }: PersonPickerProps) {
  const teamId = useTeamId()
  const [search, setSearch] = useState('')
  const persons = usePersons(teamId, useSettled(search.trim()), [])
  const { rows, more } = persons
  const ids = rows?.map(({ uuid }) => uuid) ?? []
  const members = useQueries({
    queries: cohortId === undefined ? [] : partsOf(ids).map((part) => amongQuery(teamId, cohortId, part)),
    combine: (parts) => new Set(parts.flatMap(({ data }) => data ?? [])),
  })
  const toggle = ({ uuid, name }: Person, isOn: boolean) => {
    const next = new Map(chosen)
    if (isOn) next.set(uuid, name)
    else next.delete(uuid)
    onChange(next)
  }
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <Input
        type="search"
        aria-label="Search persons"
        placeholder="Search by name, email, Person ID or Distinct ID"
        value={search}
        onValueChange={setSearch}
      />
      {persons.error ? (
        <ErrorState error={persons.error} onRetry={persons.refetch} />
      ) : rows === undefined ? (
        <LoadingState />
      ) : rows.length === 0 ? (
        <EmptyState title="No persons found" />
      ) : (
        <div className="max-h-96 overflow-y-auto rounded-md border border-line">
          <ul aria-label="Persons to choose from" className="divide-y divide-line">
            {rows.map((person) => {
              const isMember = members.has(person.uuid)
              const isFull = chosen.size >= MOST && !chosen.has(person.uuid)
              return (
                <li key={person.uuid} className="flex min-h-11 items-center gap-3 px-3 py-1.5">
                  {isMember ? (
                    <span className="size-4 shrink-0" />
                  ) : (
                    <PickBox
                      label={`Choose ${person.name}`}
                      checked={chosen.has(person.uuid)}
                      onChange={(isOn) => (!isOn || !isFull) && toggle(person, isOn)}
                    />
                  )}
                  <span className="min-w-0 flex-1">
                    <span className="block truncate font-medium">{person.name}</span>
                    <span className="block truncate font-mono text-xs text-muted">{person.distinct_ids[0]}</span>
                  </span>
                  {isMember && <Badge>In cohort</Badge>}
                  <Link
                    to="/project/$teamId/persons/$personId"
                    params={{ teamId, personId: person.uuid }}
                    target="_blank"
                    aria-label={`Open ${person.name} in a new tab`}
                    className="shrink-0 rounded-sm p-1 text-muted hover:text-text"
                  >
                    <ExternalLink size={14} aria-hidden />
                  </Link>
                </li>
              )
            })}
          </ul>
          {(more.hasMore || more.error) && (
            <div className="flex items-center justify-center gap-3 border-t border-line p-2">
              {more.error && <span className="text-danger">{more.error.message}</span>}
              <Button size="sm" loading={more.isLoading} onClick={more.load}>
                Load more
              </Button>
            </div>
          )}
        </div>
      )}
      {chosen.size >= MOST && <p className="text-muted">At most 1,000 persons can be added at once. Use a CSV file for more.</p>}
      {chosen.size > 0 && (
        <section aria-label="Selected people" className="flex flex-col gap-1">
          <h3 className="text-xs font-semibold text-muted uppercase">Selected people ({chosen.size})</h3>
          <ul className="flex max-h-32 flex-wrap gap-1 overflow-y-auto">
            {[...chosen].map(([uuid, name]) => (
              <li key={uuid} className="flex max-w-full items-center gap-1 rounded-sm border border-line bg-sunken pl-1.5">
                <span className="truncate">{name || uuid}</span>
                <button
                  type="button"
                  aria-label={`Do not add ${name || uuid}`}
                  className="flex size-6 shrink-0 items-center justify-center rounded-sm text-muted hover:text-text"
                  onClick={() => {
                    const next = new Map(chosen)
                    next.delete(uuid)
                    onChange(next)
                  }}
                >
                  <X size={12} aria-hidden />
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  )
}
